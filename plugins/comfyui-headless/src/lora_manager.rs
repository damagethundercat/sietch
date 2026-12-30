use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{
    collections::BTreeSet,
    io::{Read, Seek},
    process::{Command, Stdio},
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use url::Url;

const IMAGES: &[&str] = &["webp", "png", "jpg", "jpeg"];
const SIDECARS: &[&str] = &[
    "metadata.json",
    "civitai.info",
    "json",
    "txt",
    "jpeg",
    "jpg",
    "png",
    "webp",
    "preview.png",
    "preview.jpg",
    "preview.webp",
    "preview.jpeg",
];
const MIB: u64 = 1024 * 1024;
static EDIT: Mutex<()> = Mutex::new(());

fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}
fn text<'a>(v: &'a V, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn number(v: &V) -> Option<u64> {
    v.as_u64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| *n > 0)
}
fn words(v: &V) -> Result<Vec<String>> {
    let values = match v {
        V::Array(a) => a
            .iter()
            .map(|s| s.as_str().context("Expected strings"))
            .collect::<Result<Vec<_>>>()?,
        V::String(s) => s.split(',').collect(),
        _ => bail!("Expected array or comma-separated text"),
    };
    Ok(values
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect())
}
fn component(s: &str) -> Result<()> {
    ensure!(
        !s.is_empty()
            && !s.ends_with(['.', ' '])
            && !s.contains(['/', '\\', ':', '\0'])
            && !s.chars().any(char::is_control),
        "Invalid path component"
    );
    let device = s.split('.').next().unwrap().trim_end().to_ascii_uppercase();
    ensure!(
        !matches!(
            device.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) && !["COM", "LPT"].iter().any(|prefix| device
            .strip_prefix(prefix)
            .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())),
        "Reserved filename"
    );
    Ok(())
}
fn link(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    m.file_type().is_symlink()
}
// Inspect each component before traversing it, including dangling links and junctions.
fn check(path: &Path, dir: bool) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(m) => {
            ensure!(
                !link(&m) && if dir { m.is_dir() } else { m.is_file() },
                "Unsafe LoRA path"
            );
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}
fn subdir(parent: &Path, part: &str, create: bool) -> Result<PathBuf> {
    component(part)?;
    let path = parent.join(part);
    if !check(&path, true)? && create {
        fs::create_dir_all(&path)?;
        ensure!(check(&path, true)?, "Invalid folder");
    }
    Ok(path)
}
fn folder(root: &Path, name: &str, create: bool) -> Result<PathBuf> {
    let name = name.replace('\\', "/");
    let mut dir = root.to_owned();
    if !name.is_empty() {
        // Reject malformed destinations before creating any intermediate directory.
        if create {
            folder(root, &name, false)?;
        }
        for part in name.split('/') {
            ensure!(
                !part.eq_ignore_ascii_case("recipes"),
                "Reserved recipes folder"
            );
            dir = subdir(&dir, part, create)?;
        }
    }
    Ok(dir)
}
fn local(root: &Path, name: &str) -> Result<PathBuf> {
    let name = name.replace('\\', "/");
    ensure!(!name.contains("//"), "Invalid LoRA path");
    let (parent, file) = name.rsplit_once('/').unwrap_or(("", &name));
    ensure!(!name.starts_with('/'), "Absolute path");
    component(file)?;
    let path = folder(root, parent, false)?.join(file);
    ensure!(
        discovery::is_lora(&path) && check(&path, false)?,
        "LoRA not found"
    );
    Ok(path)
}
fn read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    ensure!(check(path, false)?, "File not found");
    let mut data = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= limit, "File too large");
    Ok(data)
}
fn object(path: &Path) -> Result<V> {
    let v: V = serde_json::from_slice(&read(path, 16 * MIB)?)?;
    ensure!(v.is_object(), "Invalid JSON object");
    Ok(v)
}
fn existing(path: &Path) -> Result<V> {
    if check(path, false)? {
        object(path)
    } else {
        Ok(json!({}))
    }
}
fn save(path: &Path, v: &V) -> Result<()> {
    check(path, false)?;
    recipes::write_atomic(path, &serde_json::to_vec_pretty(v)?)
}
pub(super) fn resolve_key(
    c: &V,
    dir: &Path,
    env: Option<&str>,
    settings: Option<PathBuf>,
) -> (Option<String>, &'static str) {
    for (value, source) in [(field(c, "civitaiApiKey"), "plugin"), (env, "env")] {
        if let Some(key) = value.map(str::trim).filter(|k| !k.is_empty()) {
            return (Some(key.into()), source);
        }
    }
    for path in [
        dir.join("custom_nodes/comfyui-lora-manager/settings.json"),
        dir.join("user/default/comfyui-lora-manager/settings.json"),
    ]
    .into_iter()
    .chain(settings)
    {
        if let Ok(v) = object(&path) {
            if let Some(k) = field(&v, "civitai_api_key") {
                return (Some(k.trim().into()), "lora-manager");
            }
        }
    }
    (None, "none")
}
fn key(c: &V, dir: &Path) -> (Option<String>, &'static str) {
    #[cfg(windows)]
    let config = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let config = std::env::home_dir().map(|h| h.join(".config"));
    resolve_key(
        c,
        dir,
        std::env::var("CIVITAI_API_KEY").ok().as_deref(),
        config.map(|p| p.join("ComfyUI-LoRA-Manager/settings.json")),
    )
}

fn scan(root: &Path, files: bool) -> Result<(Vec<String>, Vec<V>)> {
    let mut dirs = vec![String::new()];
    let mut items = vec![];
    let mut at = 0;
    while at < dirs.len() {
        let dir = root.join(&dirs[at]);
        at += 1;
        if !check(&dir, true)? {
            continue;
        }
        for entry in fs::read_dir(dir)?.flatten() {
            let path = entry.path();
            if component(&entry.file_name().to_string_lossy()).is_err() {
                continue;
            }
            let Ok(meta) = path.symlink_metadata() else {
                continue;
            };
            if link(&meta) {
                continue;
            }
            if meta.is_dir() {
                if !entry.file_name().eq_ignore_ascii_case("recipes") {
                    dirs.push(slash(path.strip_prefix(root)?))
                }
            } else if files && meta.is_file() && discovery::is_lora(&path) {
                items.push(item(root, &path)?);
            }
        }
    }
    dirs.sort();
    items.sort_by(|a, b| text(a, "name").cmp(text(b, "name")));
    Ok((dirs, items))
}
fn timestamp(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn fallback(file: &Path) -> V {
    let info = object(&file.with_extension("civitai.info")).unwrap_or_default();
    if info["civitai"].is_object() {
        info["civitai"].clone()
    } else {
        info
    }
}
fn item(root: &Path, path: &Path) -> Result<V> {
    let file = path.metadata()?;
    let rel = path.strip_prefix(root)?;
    let name = slash(rel);
    let folder = slash(rel.parent().unwrap());
    let stem = path.file_stem().unwrap().to_string_lossy();
    let m = object(&path.with_extension("metadata.json")).unwrap_or_default();
    let mut cv = fallback(path);
    if let Some(values) = m["civitai"].as_object() {
        if !cv.is_object() {
            cv = json!({})
        }
        cv.as_object_mut().unwrap().extend(values.clone());
    }
    let mid = number(&cv["modelId"]);
    let vid = number(&cv["id"]);
    let site = if m["civitai_site"] == RED { RED } else { COM };
    let url = mid.map(|id| {
        format!(
            "{site}/models/{id}{}",
            vid.map(|v| format!("?modelVersionId={v}"))
                .unwrap_or_default()
        )
    });
    let title = field(&m, "model_name")
        .or_else(|| field(&cv["model"], "name"))
        .unwrap_or(&stem);
    let base = resolve_base_model(&[field(&m, "base_model"), field(&cv, "baseModel")], &folder)
        .unwrap_or_default();
    let preview = SIDECARS[4..].iter().find_map(|ext| {
        let p = path.with_extension(ext);
        check(&p, false).ok().filter(|&ok| ok).map(|_| p)
    });
    let preview_modified = preview
        .as_ref()
        .and_then(|p| p.metadata().ok())
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let hash = field(&m, "sha256")
        .or_else(|| primary(&cv).ok().and_then(hash))
        .unwrap_or_default();
    Ok(
        json!({"name":name,"fileName":stem,"folder":folder,"folderBaseModel":normalize_base_model(None,&folder),"title":title,"baseModel":base,"sizeBytes":file.len(),
 "modified":file.modified().map(timestamp).unwrap_or(0),"sha256":hash,"trainedWords":words(&cv["trainedWords"]).unwrap_or_default(),
 "notes":text(&m,"notes"),"hasPreview":preview.is_some(),"previewModified":preview_modified,"civitai":{"modelId":mid,"versionId":vid,"versionName":text(&cv,"name"),"url":url}}),
    )
}
fn bases(items: &[V]) -> BTreeSet<&str> {
    items.iter().filter_map(|i| field(i, "baseModel")).collect()
}
fn matches_base(p: &V, i: &V) -> bool {
    matches_base_model(field(p, "baseModel"), field(i, "baseModel"))
}
fn contains(v: &V, q: &str) -> bool {
    match v {
        V::Array(a) => a.iter().any(|i| contains(i, q)),
        V::String(s) => s.to_lowercase().contains(q),
        _ => false,
    }
}
fn library(root: &Path, p: &V) -> Result<V> {
    let (folders, items) = scan(root, true)?;
    let q = text(p, "query").trim().to_lowercase();
    let normalized = p["folder"].as_str().map(|s| s.replace('\\', "/"));
    let filter = normalized.as_deref().filter(|s| *s != "__all__");
    if let Some(f) = filter {
        folder(root, f, false)?;
    }
    let matched: Vec<_> = items
        .iter()
        .filter(|i| {
            matches_base(p, i)
                && filter.is_none_or(|s| s == i["folder"])
                && [
                    "name",
                    "fileName",
                    "title",
                    "baseModel",
                    "notes",
                    "trainedWords",
                ]
                .iter()
                .any(|k| contains(&i[*k], &q))
        })
        .collect();
    let total = matched.len();
    let offset = p["offset"].as_u64().unwrap_or(0) as usize;
    let limit = p["limit"].as_i64().unwrap_or(200).clamp(1, 1000) as usize;
    Ok(
        json!({"items":matched.into_iter().skip(offset).take(limit).collect::<Vec<_>>(),"total":total,"folders":folders,"baseModels":bases(&items)}),
    )
}
fn update(root: &Path, p: &V) -> Result<V> {
    let name = text(p, "name");
    let file = local(root, name)?;
    let path = file.with_extension("metadata.json");
    let mut m = existing(&path)?;
    for (from, to) in [
        ("title", "model_name"),
        ("notes", "notes"),
        ("baseModel", "base_model"),
    ] {
        if let Some(value) = p.get(from) {
            m[to] = json!(value.as_str().context("Expected text")?)
        }
    }
    if let Some(v) = p.get("trainedWords") {
        if m["civitai"].is_null() {
            m["civitai"] = fallback(&file);
        }
        ensure!(
            m["civitai"].is_null() || m["civitai"].is_object(),
            "Invalid civitai metadata"
        );
        m["civitai"]["trainedWords"] = json!(words(v)?);
    }
    save(&path, &m)?;
    progress("", "loras_changed", None, name, None);
    Ok(json!({"ok":true,"item":item(root,&file)?}))
}
fn decode_preview(raw: &str) -> Result<(&'static str, Vec<u8>)> {
    let (ext, data) = match raw.split_once(',') {
        Some((head, s)) => match head.trim().to_ascii_lowercase().as_str() {
            "data:image/png;base64" => ("png", s),
            "data:image/webp;base64" => ("webp", s),
            "data:image/jpeg;base64" | "data:image/jpg;base64" => ("jpg", s),
            _ => bail!("Unsupported preview format"),
        },
        None => ("jpg", raw),
    };
    ensure!(!data.is_empty(), "Unsupported preview format");
    ensure!(data.len() <= 5_592_408, "Preview too large");
    let bytes = STANDARD.decode(data)?;
    ensure!(
        !bytes.is_empty() && bytes.len() as u64 <= 4 * MIB,
        "Preview too large"
    );
    Ok((ext, bytes))
}
fn set_preview(root: &Path, p: &V) -> Result<V> {
    let name = text(p, "name");
    let file = local(root, name)?;
    let mut existing_previews = Vec::new();
    for ext in &SIDECARS[4..] {
        let path = file.with_extension(ext);
        if check(&path, false)? {
            existing_previews.push((*ext, path));
        }
    }
    let meta_path = file.with_extension("metadata.json");
    let metadata = if check(&meta_path, false)? {
        Some(object(&meta_path)?)
    } else {
        None
    };
    if let Some(raw) = field(p, "previewBase64") {
        let (ext, bytes) = decode_preview(raw)?;
        let target = file.with_extension(ext);
        check(&target, false)?;
        recipes::write_atomic(&target, &bytes)?;
        for (other_ext, other_path) in existing_previews {
            if other_ext != ext {
                fs::remove_file(other_path)?;
            }
        }
        if let Some(mut m) = metadata {
            m["preview_url"] = json!(slash(&target));
            save(&meta_path, &m)?;
        }
    } else if p["clearPreview"] == true && p["previewBase64"].is_null() {
        for (_, other_path) in existing_previews {
            fs::remove_file(other_path)?;
        }
        if let Some(mut m) = metadata {
            if m.get("preview_url").is_some() {
                m["preview_url"] = V::Null;
                save(&meta_path, &m)?;
            }
        }
    } else {
        bail!("Missing previewBase64 or clearPreview");
    }
    progress("", "loras_changed", None, name, None);
    Ok(json!({"ok":true,"item":item(root,&file)?}))
}
fn filename(s: &str, ext: &str) -> Result<String> {
    component(s)?;
    let clean = s.replace(['<', '>', '"', '|', '?', '*'], "_");
    let path = Path::new(&clean);
    let stem = if discovery::is_lora(path) {
        path.file_stem().unwrap().to_str().unwrap()
    } else {
        &clean
    };
    component(stem)?;
    Ok(format!("{stem}.{ext}"))
}
fn manage(root: &Path, p: &V) -> Result<V> {
    let name = text(p, "name");
    let file = local(root, name)?;
    let mut sources = vec![(file.clone(), "")];
    for ext in SIDECARS {
        let path = file.with_extension(ext);
        if check(&path, false)? {
            sources.push((path, *ext))
        }
    }
    let dest = match text(p, "op") {
        "delete" => {
            let mut deleted = vec![];
            for (src, _) in sources {
                fs::remove_file(&src)?;
                deleted.push(slash(src.strip_prefix(root)?))
            }
            progress("", "loras_changed", None, name, None);
            return Ok(json!({"ok":true,"deleted":deleted}));
        }
        "move" => folder(
            root,
            p["targetFolder"].as_str().context("Missing targetFolder")?,
            true,
        )?
        .join(file.file_name().unwrap()),
        "rename" => file.with_file_name(filename(
            text(p, "newName"),
            file.extension().unwrap().to_str().unwrap(),
        )?),
        _ => bail!("Unknown LoRA operation"),
    };
    let mut moves = vec![];
    let mut metadata = None;
    let mut preview = None;
    for (src, ext) in sources {
        let dst = if ext.is_empty() {
            dest.clone()
        } else {
            dest.with_extension(ext)
        };
        ensure!(!check(&dst, false)?, "Destination already exists");
        if ext == "metadata.json" {
            metadata = Some(object(&src)?);
        }
        if SIDECARS[4..].contains(&ext) {
            preview = Some(slash(&dst));
        }
        moves.push((src, dst));
    }
    let mut done = 0;
    let result = (|| -> Result<()> {
        for (src, dst) in &moves {
            fs::rename(src, dst)?;
            done += 1;
        }
        if let Some(mut m) = metadata {
            m["file_path"] = json!(slash(&dest));
            if text(p, "op") == "rename" {
                m["file_name"] = json!(dest.file_stem().unwrap().to_string_lossy());
            }
            if preview.is_some() || m.get("preview_url").is_some() {
                m["preview_url"] = json!(preview);
            }
            save(&dest.with_extension("metadata.json"), &m)?;
        }
        Ok(())
    })();
    if let Err(err) = result {
        for (src, dst) in moves[..done].iter().rev() {
            let _ = fs::rename(dst, src);
        }
        return Err(err);
    }
    let rel = slash(dest.strip_prefix(root)?);
    progress("", "loras_changed", None, &rel, None);
    Ok(json!({"ok":true,"newName":rel}))
}

#[derive(Default)]
struct Index<'a> {
    hashes: HashMap<String, &'a V>,
    versions: HashMap<u64, &'a V>,
    names: HashMap<String, &'a V>,
}
fn stem(name: &str) -> &str {
    let name = name.rsplit(['/', '\\']).next().unwrap();
    if discovery::is_lora(Path::new(name)) {
        name.rsplit_once('.').unwrap().0
    } else {
        name
    }
}
impl<'a> Index<'a> {
    fn new(items: &'a [V]) -> Self {
        let mut index = Self::default();
        for i in items {
            if let Some(h) = field(i, "sha256") {
                index.hashes.entry(h.to_ascii_lowercase()).or_insert(i);
            }
            if let Some(id) = number(&i["civitai"]["versionId"]) {
                index.versions.entry(id).or_insert(i);
            }
            index
                .names
                .entry(text(i, "fileName").to_lowercase())
                .or_insert(i);
        }
        index
    }
    fn find(&self, hash: &str, id: Option<u64>, name: &str) -> Option<&str> {
        self.hashes
            .get(&hash.to_ascii_lowercase())
            .or_else(|| self.versions.get(&id?))
            .or_else(|| self.names.get(&stem(name).to_lowercase()))
            .map(|i| text(i, "name"))
    }
}
fn valid_id(id: &str) -> Result<()> {
    ensure!(
        !id.is_empty()
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
        "Invalid recipe ID"
    );
    component(id)
}
fn recipe(id: &str, r: &V, index: &Index) -> Result<V> {
    let mut loras = vec![];
    for l in r["loras"].as_array().context("Invalid recipe stack")? {
        let file = text(l, "file_name");
        let path = index.find(text(l, "hash"), number(&l["modelVersionId"]), file);
        loras.push(json!({"fileName":file,"hash":l["hash"],"strength":l["strength"],"modelVersionId":l["modelVersionId"],
 "modelName":l["modelName"],"modelVersionName":l["modelVersionName"],"isDeleted":l["isDeleted"]==true,
 "exclude":l["exclude"]==true,"localPath":path,"missing":path.is_none()}))
    }
    Ok(
        json!({"id":id,"title":r["title"],"modified":r["modified"],"createdDate":r["created_date"],"baseModel":normalize_base_model(field(r,"base_model"),"").unwrap_or_default(),"tags":words(&r["tags"]).unwrap_or_default(),
 "prompt":text(&r["gen_params"],"prompt"),"negativePrompt":text(&r["gen_params"],"negative_prompt"),"loras":loras,"hasPreview":field(r,"file_path").is_some()}),
    )
}
fn list_recipes(root: &Path, dir: &Path, p: &V) -> Result<V> {
    let mut items = vec![];
    if dir.is_dir() {
        let (_, files) = scan(root, true)?;
        let index = Index::new(&files);
        for entry in fs::read_dir(dir)?.flatten() {
            let file = entry.file_name();
            let Some(id) = file.to_str().and_then(|s| s.strip_suffix(".recipe.json")) else {
                continue;
            };
            if valid_id(id).is_err() {
                continue;
            }
            if let Ok(mut i) = object(&entry.path()).and_then(|v| recipe(id, &v, &index)) {
                if i["hasPreview"] != true {
                    i["hasPreview"] = json!(IMAGES.iter().any(|ext| check(
                        &dir.join(format!("{id}.{ext}")),
                        false
                    )
                    .unwrap_or(false)));
                }
                items.push(i)
            }
        }
    }
    items.sort_by(|a, b| {
        b["modified"]
            .as_f64()
            .unwrap_or_default()
            .total_cmp(&a["modified"].as_f64().unwrap_or_default())
    });
    let base_models = json!(bases(&items));
    let q = text(p, "query").trim().to_lowercase();
    items.retain(|i| {
        matches_base(p, i)
            && (q.is_empty()
                || contains(&i["title"], &q)
                || contains(&i["tags"], &q)
                || i["loras"].as_array().unwrap().iter().any(|l| {
                    ["fileName", "modelName", "modelVersionName"]
                        .iter()
                        .any(|k| contains(&l[*k], &q))
                }))
    });
    Ok(json!({"items":items,"baseModels":base_models}))
}
fn recipe_preview(dir: &Path, id: &str) -> Result<V> {
    valid_id(id)?;
    let mut paths = Vec::new();
    if let Ok(r) = object(&dir.join(format!("{id}.recipe.json"))) {
        if let Some(file) = field(&r, "file_path") {
            let path = Path::new(file);
            let path = if path.is_absolute() {
                path.to_owned()
            } else {
                dir.join(path)
            };
            if let Ok(rel) = path.strip_prefix(dir) {
                if let (Some(parent), Some(file)) =
                    (rel.parent(), rel.file_name().and_then(|n| n.to_str()))
                {
                    if component(file).is_ok() {
                        if let Ok(parent) = folder(dir, &slash(parent), false) {
                            paths.push(parent.join(file))
                        }
                    }
                }
            }
        }
    }
    paths.extend(IMAGES.iter().map(|ext| dir.join(format!("{id}.{ext}"))));
    for path in paths {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if IMAGES.contains(&ext.as_str()) {
            if let Ok(data) = read(&path, 2 * MIB) {
                let mime = mime_guess::from_path(&path).first_or_octet_stream();
                return Ok(
                    json!({"dataUrl":format!("data:{mime};base64,{}",STANDARD.encode(data))}),
                );
            }
        }
    }
    Ok(json!({"dataUrl":null}))
}
fn encode_entry(root: &Path, l: &V) -> Result<V> {
    ensure!(l.is_object(), "Invalid recipe LoRA");
    let i = if let Some(path) = field(l, "localPath") {
        item(root, &local(root, path)?)?
    } else {
        V::Null
    };
    let file = field(l, "fileName")
        .or_else(|| field(l, "file_name"))
        .or_else(|| field(&i, "fileName"))
        .unwrap_or_default();
    let hash = field(l, "hash")
        .or_else(|| field(&i, "sha256"))
        .unwrap_or_default();
    let version = number(&l["modelVersionId"]).or_else(|| number(&i["civitai"]["versionId"]));
    let model = field(l, "modelName").or_else(|| field(&i, "title"));
    ensure!(
        !file.is_empty() || !hash.is_empty() || version.is_some() || model.is_some(),
        "Missing LoRA identity"
    );
    Ok(
        json!({"file_name":file,"hash":hash,"strength":l["strength"].as_f64().unwrap_or(1.0),"modelVersionId":version,
 "modelName":model,"modelVersionName":field(l,"modelVersionName").or_else(||field(&i["civitai"],"versionName")),
 "isDeleted":false,"exclude":l["exclude"]==true}),
    )
}
fn save_recipe(root: &Path, dir: &Path, p: &V) -> Result<V> {
    let title = field(p, "title").context("Missing title")?.trim();
    let id = if p["id"].is_null() {
        format!("{:032x}", rand::random::<u128>())
    } else {
        text(p, "id").to_owned()
    };
    valid_id(&id)?;
    let path = dir.join(format!("{id}.recipe.json"));
    let mut r = existing(&path)?;
    let stack = json_param(&p["loras"])?;
    let entries = stack
        .as_array()
        .filter(|a| !a.is_empty())
        .context("Missing LoRAs")?
        .iter()
        .map(|l| encode_entry(root, l))
        .collect::<Result<Vec<_>>>()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs_f64();
    r["id"] = json!(id);
    r["title"] = json!(title);
    r["modified"] = json!(now);
    if r["created_date"].is_null() {
        r["created_date"] = json!(now);
    }
    r["loras"] = json!(entries);
    if r["gen_params"].is_null() {
        r["gen_params"] = json!({})
    }
    ensure!(r["gen_params"].is_object(), "Invalid gen_params");
    for (key, target) in [("prompt", "prompt"), ("negativePrompt", "negative_prompt")] {
        if p.get(key).is_some() || r["gen_params"][target].is_null() {
            r["gen_params"][target] = json!(text(p, key));
        }
    }
    if p.get("baseModel").is_some() || r["base_model"].is_null() {
        r["base_model"] = json!(text(p, "baseModel"));
    }
    if !p["tags"].is_null() {
        r["tags"] = json!(words(&p["tags"])?);
    }
    if r["tags"].is_null() {
        r["tags"] = json!([])
    }
    if r["file_path"].is_null() {
        r["file_path"] = json!("");
    }
    if let Some(raw) = field(p, "previewBase64") {
        let (ext, bytes) = decode_preview(raw)?;
        let image = dir.join(format!("{id}.{ext}"));
        check(&image, false)?;
        recipes::write_atomic(&image, &bytes)?;
        r["file_path"] = json!(slash(&image));
    } else if p["clearPreview"] == true && p["previewBase64"].is_null() {
        r["file_path"] = json!("");
        remove_recipe_files(dir, &id, IMAGES.iter().copied())?;
    }
    let (_, files) = scan(root, true)?;
    let result = recipe(&id, &r, &Index::new(&files))?;
    save(&path, &r)?;
    progress("", "lora_recipes_changed", None, &id, None);
    Ok(json!({"ok":true,"recipe":result}))
}
fn remove_recipe_files<'a>(
    dir: &Path,
    id: &str,
    extensions: impl Iterator<Item = &'a str>,
) -> Result<()> {
    let mut files = vec![];
    for ext in extensions {
        let path = dir.join(format!("{id}.{ext}"));
        if check(&path, false)? {
            files.push(path)
        }
    }
    for path in files {
        fs::remove_file(path)?;
    }
    Ok(())
}
fn delete_recipe(dir: &Path, id: &str) -> Result<V> {
    valid_id(id)?;
    remove_recipe_files(
        dir,
        id,
        std::iter::once("recipe.json").chain(IMAGES.iter().copied()),
    )?;
    progress("", "lora_recipes_changed", None, id, None);
    Ok(json!({"ok":true}))
}

const COM: &str = "https://civitai.com";
const RED: &str = "https://civitai.red";

// CDN subdomains can serve images, but only these API origins receive credentials.
pub(super) fn api_site(url: &Url) -> Option<&'static str> {
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    match url.host_str()? {
        "civitai.com" | "www.civitai.com" => Some(COM),
        "civitai.red" | "www.civitai.red" => Some(RED),
        _ => None,
    }
}

pub(super) fn authorize_asset(url: &Url) -> Result<bool> {
    if api_site(url).is_some() {
        return Ok(true);
    }
    ensure!(
        url.scheme() == "https"
            && url.host_str().is_some_and(
                |host| host.ends_with(".civitai.com") || host.ends_with(".civitai.red")
            ),
        "Invalid Civitai asset URL"
    );
    Ok(false)
}

fn red_url(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw).ok()?;
    if api_site(&url) != Some(COM) {
        return None;
    }
    url.set_host(Some("civitai.red")).ok()?;
    Some(url.into())
}

// Only retry requests to the primary API. Never redirect mock or CDN failures.
pub(super) fn with_red_fallback<T>(
    url: &str,
    mut request: impl FnMut(&str) -> Result<T>,
) -> Result<T> {
    match request(url) {
        Err(err) => match red_url(url) {
            Some(red) => request(&red),
            None => Err(err),
        },
        ok => ok,
    }
}

pub(super) fn parse_id(raw: &str) -> Result<(Option<u64>, Option<u64>)> {
    fn id(s: &str) -> Result<u64> {
        s.parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .context("Invalid Civitai ID")
    }
    let raw = raw.trim();
    if let Some(version) = raw.strip_prefix("version:") {
        return Ok((None, Some(id(version)?)));
    }
    if raw.bytes().all(|b| b.is_ascii_digit()) {
        return Ok((Some(id(raw)?), None));
    }
    let url = Url::parse(raw)?;
    ensure!(api_site(&url).is_some(), "Expected Civitai URL");
    let parts: Vec<_> = url.path().trim_matches('/').split('/').collect();
    match parts.as_slice() {
        ["models", model, ..] => Ok((
            Some(id(model)?),
            url.query_pairs()
                .find(|(k, _)| k == "modelVersionId")
                .map(|(_, v)| id(&v))
                .transpose()?,
        )),
        ["api", "download", "models", version] => Ok((None, Some(id(version)?))),
        _ => bail!("Invalid Civitai URL"),
    }
}
pub(super) fn preferred_site(params: &V) -> &'static str {
    field(params, "urlOrId")
        .or_else(|| field(params, "site"))
        .and_then(|raw| Url::parse(raw.trim()).ok())
        .and_then(|url| api_site(&url))
        .unwrap_or(COM)
}

struct Civitai {
    base: String,
    key: Option<String>,
}
impl Civitai {
    fn new(c: &V, dir: &Path, params: &V) -> Self {
        let base = preferred_site(params);
        #[cfg(test)]
        let base = field(c, "civitaiApiBase")
            .filter(|s| {
                s.strip_prefix("http://127.0.0.1:")
                    .is_some_and(|port| port.parse::<u16>().is_ok())
            })
            .unwrap_or(base);
        Self {
            base: base.to_owned(),
            key: key(c, dir).0,
        }
    }
    // Use stdout as a binary stream so curl never opens a path supplied by a model.
    fn fetch(
        &self,
        url: &str,
        output: &mut impl Write,
        max: u64,
        timeout_secs: u64,
        job: Option<(&str, &str, u64)>,
    ) -> Result<()> {
        let parsed = Url::parse(url)?;
        let mock = cfg!(test)
            && self.base.starts_with("http://")
            && parsed.origin() == Url::parse(&self.base)?.origin();
        ensure!(
            !cfg!(test) || !self.base.starts_with("http://") || mock,
            "Unexpected mock origin"
        );
        let auth = if mock || authorize_asset(&parsed)? {
            self.key.as_deref()
        } else {
            None
        };
        if let Some(k) = auth {
            ensure!(
                k.bytes()
                    .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\')),
                "Invalid Civitai key"
            );
        }
        #[cfg(windows)]
        let curl = PathBuf::from(std::env::var_os("SystemRoot").context("Missing SystemRoot")?)
            .join("System32/curl.exe");
        #[cfg(not(windows))]
        let curl = "/usr/bin/curl";
        let mut cmd = Command::new(curl);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd.env_remove("CIVITAI_API_KEY").args([
            "-q",
            "-fsSL",
            "--globoff",
            "--proto",
            if mock { "=http" } else { "=https" },
            "--connect-timeout",
            "15",
            "--max-time",
            &timeout_secs.to_string(),
            "-A",
            "Sietch/1.0",
            "-K",
            "-",
        ]);
        if mock {
            cmd.args(["--noproxy", "*", "--max-redirs", "0"]);
        }
        let mut child = cmd
            .arg("--url")
            .arg(parsed.as_str())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("Start system curl")?;
        let result = (|| -> Result<()> {
            let mut stdin = child.stdin.take().unwrap();
            if let Some(k) = auth {
                writeln!(stdin, "header = \"Authorization: Bearer {k}\"")?;
            }
            drop(stdin);
            let mut stream = child.stdout.take().unwrap();
            let mut buf = vec![0u8; 65536];
            let mut received = 0;
            let mut last = Instant::now();
            loop {
                let len = stream.read(&mut buf)?;
                if len == 0 {
                    break;
                }
                received += len as u64;
                ensure!(received <= max, "Civitai response too large");
                output.write_all(&buf[..len])?;
                if let Some((id, name, size)) = job {
                    if last.elapsed().as_millis() >= 250 {
                        let pct = (received as f64 * 100.0 / size.max(1) as f64).min(99.);
                        progress(
                            id,
                            "civitai_download",
                            Some(pct),
                            &format!("{name} ({} KiB)", received / 1024),
                            None,
                        );
                        last = Instant::now();
                    }
                }
            }
            ensure!(received > 0, "Empty Civitai response");
            Ok(())
        })();
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait()?;
        result?;
        ensure!(status.success(), "Civitai transfer failed ({status})");
        Ok(())
    }
    fn api(&mut self, kind: &str, id: u64) -> Result<V> {
        let url = format!("{}/api/v1/{kind}/{id}", self.base);
        with_red_fallback(&url, |endpoint| {
            let value = self.api_at(endpoint, id)?;
            // Keep parent lookups and download links on the successful site.
            if endpoint != url {
                self.base = RED.to_owned();
            }
            Ok(value)
        })
    }
    fn api_at(&self, endpoint: &str, id: u64) -> Result<V> {
        let mut bytes = vec![];
        self.fetch(endpoint, &mut bytes, 16 * MIB, 45, None)?;
        let value: V = serde_json::from_slice(&bytes)
            .map_err(|_| anyhow::anyhow!("Invalid Civitai response"))?;
        ensure!(
            value.is_object() && number(&value["id"]) == Some(id),
            "Unexpected Civitai response"
        );
        if let Some(k) = &self.key {
            ensure!(
                !value.to_string().contains(k),
                "Unexpected credential in response"
            );
        }
        Ok(value)
    }
    fn download_url(&self, v: &V, file: &V, id: u64) -> String {
        field(file, "downloadUrl")
            .or_else(|| field(v, "downloadUrl"))
            .map(|raw| {
                if self.base == RED {
                    red_url(raw).unwrap_or_else(|| raw.to_owned())
                } else {
                    raw.to_owned()
                }
            })
            .unwrap_or_else(|| format!("{}/api/download/models/{id}", self.base))
    }
    fn image(
        &self,
        preview: &Preview,
        limit: u64,
        timeout_secs: u64,
    ) -> Option<(String, String, Vec<u8>)> {
        preview.candidates().find_map(|url| {
            with_red_fallback(url, |endpoint| {
                let mut data = Vec::new();
                self.fetch(endpoint, &mut data, limit, timeout_secs, None)?;
                let ext = image_extension(endpoint, &data).context("Unsupported preview image")?;
                Ok((endpoint.to_owned(), ext, data))
            })
            .ok()
        })
    }
    fn lookup(&mut self, root: &Path, p: &V) -> Result<V> {
        let (mut mid, selected) = if let Some(n) = number(&p["urlOrId"]) {
            (Some(n), None)
        } else {
            parse_id(text(p, "urlOrId"))?
        };
        let specific = if mid.is_none() {
            let v = self.api("model-versions", selected.context("Missing version ID")?)?;
            mid = number(&v["modelId"]);
            Some(v)
        } else {
            None
        };
        let mid = mid.context("Missing model ID")?;
        let model = self.api("models", mid)?;
        let (_, items) = scan(root, true)?;
        let index = Index::new(&items);
        let mut versions = vec![];
        for v in specific
            .iter()
            .chain(model["modelVersions"].as_array().into_iter().flatten())
        {
            let Some(id) = number(&v["id"]) else { continue };
            if versions.iter().any(|x: &V| x["versionId"] == id) {
                continue;
            }
            let Ok(file) = primary(v) else { continue };
            let hash = hash(file).unwrap_or_default();
            let preview = preview_url(v);
            let mut entry = json!({
                "versionId":id,"name":v["name"],"baseModel":normalize_base_model(field(v,"baseModel"),""),
                "trainedWords":words(&v["trainedWords"]).unwrap_or_default(),
                "fileName":file["name"],"sizeBytes":size(file),"sha256":hash,
                "downloadUrl":self.download_url(v,file,id),
                "previewUrl":preview.as_ref().map(|p| &p.url),
                "installedPath":index.find(hash,Some(id),"")
            });
            if selected == Some(id) || (selected.is_none() && versions.is_empty()) {
                if let Some((url, ext, data)) =
                    preview.as_ref().and_then(|p| self.image(p, 1536 * 1024, 5))
                {
                    let mime = mime_guess::from_ext(&ext).first_or_octet_stream();
                    entry["previewUrl"] = json!(url);
                    entry["previewDataUrl"] =
                        json!(format!("data:{mime};base64,{}", STANDARD.encode(data)));
                }
            }
            versions.push(entry);
        }
        let selected = selected.or_else(|| number(&versions.first()?["versionId"]));
        Ok(
            json!({"site":self.base,"modelId":mid,"modelName":model["name"],"modelType":model["type"],"description":model["description"],"selectedVersionId":selected,"versions":versions}),
        )
    }
    fn download(&mut self, root: &Path, p: &V) -> Result<V> {
        let job = text(p, "jobId");
        let mut rel = String::new();
        let result = self.download_file(root, p, &mut rel);
        if result.is_err() && !job.is_empty() {
            progress(job, "error", None, &rel, None);
        }
        result
    }
    fn download_file(&mut self, root: &Path, p: &V, rel: &mut String) -> Result<V> {
        let id = number(&p["versionId"]).context("Missing versionId")?;
        folder(root, text(p, "folder"), false)?;
        if let Some(name) = field(p, "fileName") {
            component(name)?;
        }
        let version = self.api("model-versions", id)?;
        let file = primary(&version)?;
        let model = if let Some(s) =
            field(&version["model"], "name").or_else(|| field(&version, "modelName"))
        {
            s.to_owned()
        } else {
            let parent = self.api(
                "models",
                number(&version["modelId"]).context("Missing modelId")?,
            )?;
            text(&parent, "name").to_owned()
        };
        let original = field(file, "name").context("Missing filename")?;
        ensure!(
            discovery::is_lora(Path::new(original)),
            "Unsupported LoRA extension"
        );
        let ext = original.rsplit_once('.').unwrap().1;
        let name = filename(field(p, "fileName").unwrap_or(original), ext)?;
        let dir = folder(root, text(p, "folder"), true)?;
        let target = dir.join(&name);
        *rel = slash(target.strip_prefix(root)?);
        let rel = rel.as_str();
        let metadata = target.with_extension("metadata.json");
        let overwrite = p["overwrite"] == true;
        ensure!(!check(&target, false)? || overwrite, "LoRA already exists");
        ensure!(
            !check(&metadata, false)? || overwrite,
            "Metadata already exists"
        );
        let job = text(p, "jobId");
        let part = dir.join(format!("{name}.part"));
        let mut out = fs::File::create_new(&part)?;
        progress(job, "civitai_download", Some(0.), rel, None);
        let result = (|| -> Result<()> {
            let url = self.download_url(&version, file, id);
            let site = with_red_fallback(&url, |endpoint| {
                if endpoint != url {
                    out.set_len(0)?;
                    out.rewind()?;
                }
                self.fetch(
                    endpoint,
                    &mut out,
                    u64::MAX,
                    3600,
                    Some((job, rel, size(file))),
                )?;
                Ok(
                    if self.base == RED
                        || Url::parse(endpoint).ok().and_then(|u| api_site(&u)) == Some(RED)
                    {
                        RED
                    } else {
                        COM
                    },
                )
            })?;
            out.sync_all()?;
            drop(out);
            let preview = preview_url(&version)
                .and_then(|p| self.image(&p, 16 * MIB, 45))
                .map(|(_, ext, bytes)| (target.with_extension(ext), bytes));
            let _lock = EDIT.lock().unwrap();
            folder(root, text(p, "folder"), false)?;
            ensure!(!check(&target, false)? || overwrite, "LoRA already exists");
            ensure!(
                !check(&metadata, false)? || overwrite,
                "Metadata already exists"
            );
            ensure!(check(&part, false)?, "Missing download");
            if overwrite {
                recipes::replace(&part, &target)?;
            } else {
                fs::rename(&part, &target)?;
            }
            let image = preview.and_then(|(path, data)| {
                if check(&path, false).ok()? && !overwrite {
                    return None;
                }
                recipes::write_atomic(&path, &data).ok()?;
                Some(slash(&path))
            });
            let stat = target.metadata()?;
            save(
                &metadata,
                &json!({"file_name":target.file_stem().unwrap().to_string_lossy(),"model_name":model,"file_path":slash(&target),"size":stat.len(),"modified":timestamp(stat.modified()?),"sha256":hash(file).unwrap_or_default(),"base_model":version["baseModel"],"preview_url":image,"notes":"","from_civitai":true,"civitai_site":site,"civitai":version}),
            )?;
            Ok(())
        })();
        if let Err(err) = result {
            let _ = fs::remove_file(&part);
            return Err(err);
        }
        let updated = item(root, &target)?;
        progress(job, "civitai_download", Some(100.), rel, None);
        if !job.is_empty() {
            progress(job, "done", Some(100.), rel, None);
        }
        progress("", "loras_changed", None, rel, None);
        Ok(json!({"ok":true,"name":rel,"item":updated}))
    }
}
fn primary(version: &V) -> Result<&V> {
    version["files"]
        .as_array()
        .context("Missing Civitai files")?
        .iter()
        .filter(|f| field(f, "name").is_some())
        .min_by_key(|f| {
            let safe = text(f, "name")
                .to_ascii_lowercase()
                .ends_with(".safetensors");
            (!safe, f["primary"] != true)
        })
        .context("No downloadable model")
}
fn hash(file: &V) -> Option<&str> {
    field(&file["hashes"], "SHA256").or_else(|| field(&file["hashes"], "sha256"))
}
fn size(file: &V) -> u64 {
    number(&file["sizeBytes"])
        .unwrap_or_else(|| (file["sizeKB"].as_f64().unwrap_or_default() * 1024.).round() as u64)
}
pub(super) fn civitai_thumb_url(raw: &str, is_video: bool) -> String {
    let Ok(mut url) = Url::parse(raw) else {
        return raw.to_owned();
    };
    if url.scheme() != "https"
        || !matches!(
            url.host_str(),
            Some("image.civitai.com" | "image.civitai.red")
        )
    {
        return raw.to_owned();
    }
    let Some((dir, file)) = url.path().rsplit_once('/') else {
        return raw.to_owned();
    };
    if file.is_empty() {
        return raw.to_owned();
    }
    // The CDN's transform segment is immediately before the filename.
    let prefix = match dir.rsplit_once('/') {
        Some((prefix, options))
            if options.split(',').any(|s| {
                s.starts_with("original=")
                    || s.starts_with("width=")
                    || s.starts_with("anim=")
                    || s.starts_with("transcode=")
            }) =>
        {
            prefix
        }
        _ => dir,
    };
    let path = if is_video {
        let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
        format!("{prefix}/anim=false,transcode=true,width=450/{stem}.jpeg")
    } else {
        format!("{prefix}/width=450/{file}")
    };
    url.set_path(&path);
    url.into()
}

pub(super) struct Preview<'a> {
    url: String,
    original: Option<&'a str>,
}
impl Preview<'_> {
    pub(super) fn candidates(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.url.as_str()).chain(self.original)
    }
}

pub(super) fn preview_url(v: &V) -> Option<Preview<'_>> {
    let mut video = None;
    for image in v["images"].as_array()? {
        let Some(raw) = field(image, "url") else {
            continue;
        };
        let path = raw.split(['?', '#']).next().unwrap_or_default();
        let ext = path
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let is_video = text(image, "type").eq_ignore_ascii_case("video")
            || matches!(ext.as_str(), "mp4" | "webm" | "mov");
        if is_video {
            // A failed frame request must never fall back to downloading the video.
            if video.is_none() {
                let url = civitai_thumb_url(raw, true);
                if url != raw || IMAGES.contains(&ext.as_str()) {
                    video = Some(Preview {
                        url,
                        original: None,
                    })
                }
            }
            continue;
        }
        let url = civitai_thumb_url(raw, false);
        let original = (url != raw).then_some(raw);
        return Some(Preview { url, original });
    }
    video
}

pub(super) fn image_extension(url: &str, data: &[u8]) -> Option<String> {
    // Some CDN errors and redirects return HTML with a successful HTTP status.
    if data.trim_ascii_start().starts_with(b"<") || data.get(4..8) == Some(b"ftyp") {
        return None;
    }
    // A resized image can be served as JPEG even when the source path ends in .png.
    if data.starts_with(b"\xff\xd8\xff") {
        return Some("jpeg".into());
    }
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("png".into());
    }
    if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        return Some("webp".into());
    }
    let parsed = Url::parse(url).ok()?;
    let ext = Path::new(parsed.path())
        .extension()?
        .to_str()?
        .to_ascii_lowercase();
    IMAGES.contains(&ext.as_str()).then_some(ext)
}

pub fn query(c: &V, action: &str, p: &V) -> Result<V> {
    let dir = std::path::absolute(
        field(c, "comfyDir")
            .map(PathBuf::from)
            .or_else(|| discovery::dir(c))
            .context("ComfyUI directory missing")?,
    )?;
    ensure!(dir.is_dir(), "Invalid ComfyUI directory");
    let create = matches!(action, "save_lora_recipe" | "civitai_download");
    let root = subdir(&subdir(&dir, "models", create)?, "loras", create)?;
    match action {
        "lora_manager_info" => {
            let (key, source) = key(c, &dir);
            Ok(
                json!({"lorasDir":slash(&root),"folders":scan(&root,false)?.0,"hasApiKey":key.is_some(),"apiKeySource":source,"civitaiHost":"civitai.com"}),
            )
        }
        "list_lora_library" => library(&root, p),
        "civitai_lookup" => Civitai::new(c, &dir, p).lookup(&root, p),
        "civitai_download" => Civitai::new(c, &dir, p).download(&root, p),
        "update_lora_metadata" | "set_lora_preview" | "manage_lora" => {
            let _lock = EDIT.lock().unwrap();
            match action {
                "manage_lora" => manage(&root, p),
                "set_lora_preview" => set_preview(&root, p),
                _ => update(&root, p),
            }
        }
        _ => {
            let recipes = subdir(&root, "recipes", create)?;
            let id = text(p, "id");
            match action {
                "list_lora_recipes" => list_recipes(&root, &recipes, p),
                "lora_recipe_preview" => recipe_preview(&recipes, id),
                "save_lora_recipe" | "delete_lora_recipe" => {
                    let _lock = EDIT.lock().unwrap();
                    if action == "save_lora_recipe" {
                        save_recipe(&root, &recipes, p)
                    } else {
                        delete_recipe(&recipes, id)
                    }
                }
                _ => bail!("Unknown LoRA action"),
            }
        }
    }
}
