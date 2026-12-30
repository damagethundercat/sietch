use super::*;
use std::{
    collections::{HashSet, VecDeque},
    env,
};

fn configured(c: &V, key: &str, var: &str) -> Option<PathBuf> {
    field(c, key).map(PathBuf::from).or_else(|| {
        env::var_os(var)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    })
}
fn valid(p: &Path) -> bool {
    p.join("main.py").is_file() && p.join("comfy").is_dir() && p.join("custom_nodes").is_dir()
}

fn scan(roots: Vec<PathBuf>) -> Option<PathBuf> {
    let mut seen = HashSet::new();
    let mut queue: VecDeque<_> = roots.into_iter().map(|p| (p, 0)).collect();
    for _ in 0..6000 {
        let (p, d) = queue.pop_front()?;
        if !seen.insert(p.clone()) {
            continue;
        }
        if valid(&p) {
            return Some(p);
        }
        if d < 4 && p.join("python_embeded/python.exe").is_file() {
            for entry in fs::read_dir(&p).into_iter().flatten().flatten().take(128) {
                if valid(&entry.path()) {
                    return Some(entry.path());
                }
            }
        }
        if d == 4 {
            continue;
        }
        if let Ok(entries) = fs::read_dir(&p) {
            for e in entries.flatten().take(1024) {
                if queue.len() >= 12000 {
                    break;
                }
                let name = e.file_name();
                let s = name.to_string_lossy();
                if !s.starts_with('.')
                    && !matches!(
                        s.as_ref(),
                        "target" | "node_modules" | "venv" | "__pycache__"
                    )
                    && e.file_type().is_ok_and(|t| t.is_dir())
                {
                    queue.push_back((e.path(), d + 1))
                }
            }
        }
    }
    None
}
pub fn models_dir(root: &Path) -> Option<PathBuf> {
    let models = std::path::absolute(root.join("models")).ok()?;
    models.is_dir().then_some(models)
}

pub fn dir(c: &V) -> Option<PathBuf> {
    if let Some(p) = configured(c, "comfyDir", "COMFYUI_DIR") {
        return valid(&p).then_some(p);
    }
    static FOUND: Mutex<Option<PathBuf>> = Mutex::new(None);
    let mut cached = FOUND.lock().unwrap();
    if let Some(p) = cached.as_ref().filter(|p| valid(p)) {
        return Some(p.clone());
    }
    let mut roots = vec![];
    for p in [
        env::current_dir().ok(),
        env::current_exe().ok(),
        env::home_dir(),
    ]
    .into_iter()
    .flatten()
    {
        roots.extend(
            p.ancestors()
                .take(7)
                .filter(|a| a.parent().is_some())
                .map(Path::to_owned),
        )
    }
    *cached = scan(roots);
    cached.clone()
}
pub fn python(c: &V, dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = configured(c, "pythonPath", "COMFYUI_PYTHON") {
        return p.is_file().then_some(p);
    }
    if let Some(dir) = dir {
        for a in dir.ancestors().take(4) {
            for rel in [
                "python_embeded/python.exe",
                ".venv/Scripts/python.exe",
                "venv/Scripts/python.exe",
                ".venv/bin/python",
                "venv/bin/python",
            ] {
                let p = a.join(rel);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    for p in env::split_paths(&env::var_os("PATH")?) {
        for exe in ["python", "python3"] {
            let candidate = p.join(format!("{exe}{}", env::consts::EXE_SUFFIX));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}
pub fn count(dir: &Path) -> Result<usize> {
    Ok(fs::read_dir(dir.join("custom_nodes"))?
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            !n.starts_with('.')
                && !n.ends_with(".disabled")
                && n != "__pycache__"
                && e.path().is_dir()
        })
        .count())
}

pub fn is_lora(path: &Path) -> bool {
    path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
        matches!(
            s.to_ascii_lowercase().as_str(),
            "safetensors" | "pt" | "ckpt"
        )
    })
}

fn files(root: &Path, accept: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut pending = vec![PathBuf::new()];
    let mut remaining = 50_000;
    let mut paths = vec![];
    while let Some(folder) = pending.pop() {
        if remaining == 0 {
            break;
        }
        let Ok(entries) = fs::read_dir(root.join(&folder)) else {
            continue;
        };
        let mut entries: Vec<_> = entries.take(remaining).flatten().collect();
        remaining -= entries.len();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let Ok(kind) = e.file_type() else { continue };
            let rel = folder.join(e.file_name());
            if kind.is_dir() && rel.components().count() <= 32 {
                pending.push(rel)
            } else if kind.is_file() && accept(&rel) && rel.to_str().is_some() {
                paths.push(rel)
            }
        }
    }
    paths.sort();

    paths
}

pub fn loras(dir: &Path) -> Vec<V> {
    files(&dir.join("models/loras"),is_lora).into_iter().map(|p|json!({"name":p,"label":p.file_name().unwrap().to_string_lossy(),"folder":p.parent()})).collect()
}

pub(super) fn sibling(root: &Path, file: &Path, extensions: &[&str]) -> Option<PathBuf> {
    extensions
        .iter()
        .map(|ext| file.with_extension(ext))
        .find(|p| p.is_file() && p.canonicalize().is_ok_and(|v| v.starts_with(root)))
}
const IMAGES: &[&str] = &[
    "jpeg",
    "jpg",
    "png",
    "webp",
    "preview.png",
    "preview.jpg",
    "preview.webp",
    "preview.jpeg",
];
fn lora_path(root: &Path, name: &str) -> Result<PathBuf> {
    let rel = Path::new(name);
    ensure!(
        is_lora(rel)
            && !name.contains(':')
            && !name.split(['\\', '/']).any(|s| s == "..")
            && rel
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_))),
        "Invalid LoRA path"
    );
    let file = root.join(rel);
    if file.is_file() {
        ensure!(
            file.canonicalize().is_ok_and(|p| p.starts_with(root)),
            "Outside LoRA folder"
        );
    }
    Ok(file)
}
fn preview(root: &Path, name: &str) -> Result<V> {
    use base64::Engine;
    use io::Read;
    const MAX_PREVIEW: u64 = 4 * 1024 * 1024;
    let file = lora_path(root, name)?;
    if file.is_file() {
        if let Some(path) = sibling(root, &file, IMAGES) {
            let mut data = vec![];
            fs::File::open(&path)?
                .take(MAX_PREVIEW + 1)
                .read_to_end(&mut data)?;
            if !data.is_empty() && data.len() as u64 <= MAX_PREVIEW {
                let mime = mime_guess::from_path(path).first().unwrap();
                let b64 = base64::engine::general_purpose::STANDARD.encode(data);
                return Ok(json!({"dataUrl":format!("data:{mime};base64,{b64}")}));
            }
        }
    }
    Ok(json!({"dataUrl":null}))
}
fn enrich(root: &Path, rel: PathBuf) -> V {
    let path = root.join(&rel);
    let info = sibling(root, &path, &["metadata.json", "civitai.info"])
        .and_then(|p| fs::File::open(p).ok())
        .and_then(|f| serde_json::from_reader::<_, V>(io::BufReader::new(f)).ok())
        .unwrap_or_default();
    let civ = info
        .get("civitai")
        .filter(|v| v.is_object())
        .unwrap_or(&info);
    let words = civ["trainedWords"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(V::as_str)
        .filter(|w| !w.trim().is_empty())
        .take(12)
        .collect::<Vec<_>>();
    let folder = rel
        .parent()
        .and_then(|p| p.iter().next())
        .and_then(|s| s.to_str())
        .unwrap_or("");
    json!({"name":rel,"label":rel.file_name().unwrap().to_string_lossy(),"folder":folder,
 "folderBaseModel":normalize_base_model(None,folder),
 "baseModel":resolve_base_model(&[field(&info,"base_model"),field(civ,"baseModel")],folder),
 "modelName":field(&info,"model_name").or_else(||field(&civ["model"],"name")),
 "trainedWords":words,"hasPreview":sibling(root,&path,IMAGES).is_some()})
}
pub fn local(c: &V, action: &str, p: &V) -> Result<V> {
    use std::collections::BTreeSet;
    let dir = dir(c);
    let q = field(p, "query").unwrap_or("").trim().to_lowercase();
    let limit = p["limit"]
        .as_i64()
        .unwrap_or(if action == "list_loras" { 50 } else { 200 })
        .clamp(1, 200) as usize;
    if matches!(action, "lora_detail" | "list_loras" | "lora_preview") {
        let root = dir
            .as_ref()
            .and_then(|d| d.join("models/loras").canonicalize().ok());
        if action == "lora_detail" {
            let root = root.context("Missing LoRA folder")?;
            let file =
                lora_path(&root, field(p, "name").context("Missing name")?)?.canonicalize()?;
            ensure!(
                file.starts_with(&root) && file.is_file() && is_lora(&file),
                "Invalid LoRA file"
            );
            return lora::detail(
                &dir.context("Missing ComfyUI directory")?,
                &root,
                &file,
                p["fetchCivitai"].as_bool().unwrap_or(false),
            );
        }
        if action == "lora_preview" {
            return match root {
                Some(root) => preview(&root, field(p, "name").context("Missing name")?),
                None => Ok(json!({"dataUrl":null})),
            };
        }
        let mut folders = BTreeSet::new();
        let mut bases = BTreeSet::new();
        let mut items = vec![];
        let mut total = 0;
        if let Some(root) = root {
            for rel in files(&root, is_lora) {
                let item = enrich(&root, rel);
                if let Some(f) = field(&item, "folder") {
                    folders.insert(f.to_owned());
                }
                if field(p, "folder").is_some_and(|s| {
                    field(&item, "folder").unwrap_or("").to_lowercase() != s.to_lowercase()
                }) {
                    continue;
                }
                // Only the families inside the selected folder are useful as a second filter.
                if let Some(b) = field(&item, "baseModel") {
                    bases.insert(b.to_owned());
                }
                if !matches_base_model(field(p, "baseModel"), field(&item, "baseModel")) {
                    continue;
                }
                if !["name", "label", "modelName"]
                    .iter()
                    .filter_map(|k| field(&item, k))
                    .chain(
                        item["trainedWords"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter_map(V::as_str),
                    )
                    .any(|s| s.to_lowercase().contains(&q))
                {
                    continue;
                }
                total += 1;
                if items.len() < limit {
                    items.push(item)
                }
            }
        }
        return Ok(
            json!({"items":items,"folders":folders,"baseModels":bases,"total":total,"returned":items.len(),"truncated":total>items.len()}),
        );
    }
    let list = |folder: &str, extensions: &[&str]| -> Vec<V> {
        let Some(root) = dir.as_ref().map(|d| d.join(folder)) else {
            return vec![];
        };
        files(&root, |p| {
            p.extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| extensions.contains(&s.to_ascii_lowercase().as_str()))
        })
        .into_iter()
        .filter(|p| p.to_string_lossy().to_lowercase().contains(&q))
        .take(limit)
        .map(|p| {
            if action == "list_workflows" {
                json!({"name":p.to_string_lossy().replace('\\',"/"),"path":root.join(&p)})
            } else {
                json!(p)
            }
        })
        .collect()
    };
    if action == "list_workflows" {
        return Ok(json!({"items":list("user/default/workflows",&["json"])}));
    }
    let extensions = ["safetensors", "gguf", "ckpt"];
    Ok(
        json!({"diffusionModels":list("models/diffusion_models",&extensions),"checkpoints":list("models/checkpoints",&extensions)}),
    )
}

pub fn model_names(dir: Option<&Path>, folders: &[&str]) -> Vec<String> {
    let Some(dir) = dir else { return vec![] };
    folders
        .iter()
        .flat_map(|folder| {
            files(&dir.join("models").join(folder), |p| {
                matches!(
                    p.extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                        .as_str(),
                    "gguf" | "ckpt" | "safetensors" | "pt" | "pth" | "bin" | "sft" | "onnx"
                )
            })
        })
        .map(|p| p.to_string_lossy().into_owned())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub const CHECKPOINTS: &[&str] = &["checkpoints"];
pub const UNETS: &[&str] = &["diffusion_models", "unet"];
fn safe_name(name: &str) -> bool {
    !name.contains(':')
        && !name
            .split(['\\', '/'])
            .any(|s| matches!(s, ".." | "." | ""))
}

fn model_info(dir: Option<&Path>, folders: &[&str], name: &str) -> (V, Option<PathBuf>) {
    use io::Read;
    let normalized = name.replace('\\', "/");
    let rel = Path::new(&normalized);
    let label = rel.file_stem().unwrap_or_default().to_string_lossy();
    let upper = rel
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_uppercase();
    let mut item = json!({"name":name,"label":label,"folder":rel.parent().unwrap_or(Path::new("")),"hasPreview":false});
    if let Some(precision) = ["GGUF", "FP8", "FP16", "BF16", "INT8"]
        .iter()
        .find(|p| upper.contains(**p))
    {
        item["precision"] = json!(precision);
    }
    if !safe_name(name) {
        return (item, None);
    }
    for dir in dir
        .into_iter()
        .flat_map(|d| folders.iter().map(move |f| d.join("models").join(f)))
    {
        let Ok(root) = dir.canonicalize() else {
            continue;
        };
        let file = root.join(rel);
        if !file.is_file() || !file.canonicalize().is_ok_and(|p| p.starts_with(&root)) {
            continue;
        }
        let meta = sibling(&root, &file, &["metadata.json", "civitai.info"])
            .and_then(|p| fs::File::open(p).ok())
            .and_then(|f| {
                serde_json::from_reader::<_, V>(io::BufReader::new(f.take(1024 * 1024))).ok()
            })
            .unwrap_or_default();
        if let Some(base) = field(&meta, "base_model")
            .or_else(|| field(&meta, "baseModel"))
            .or_else(|| field(&meta["civitai"], "baseModel"))
        {
            item["baseModel"] = json!(base);
        }
        let preview = sibling(&root, &file, IMAGES).or_else(|| {
            let url = field(&meta, "preview_url")?;
            let path = if url.starts_with("file:") {
                let parsed = url::Url::parse(url).ok()?;
                if parsed.host_str().is_some() {
                    return None;
                }
                parsed.to_file_path().ok()?
            } else {
                if url.contains("://") || url.starts_with(r"\\") || url.starts_with("//") {
                    return None;
                }
                file.parent()?.join(url)
            };
            let ext = path.extension()?.to_str()?.to_ascii_lowercase();
            if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
                return None;
            }
            let path = path.canonicalize().ok()?;
            (path.is_file()
                && path.starts_with(&root)
                && path.extension()?.to_str()?.eq_ignore_ascii_case(&ext))
            .then_some(path)
        });
        item["hasPreview"] = json!(preview.is_some());
        return (item, preview);
    }
    (item, None)
}

pub fn model_preview(c: &V, p: &V) -> Result<V> {
    use base64::Engine;
    use io::Read;
    let name = field(p, "name").context("Missing model name")?;
    ensure!(safe_name(name), "Invalid model path");
    let folders: &[&str] = match field(p, "kind") {
        Some("checkpoint") => CHECKPOINTS,
        Some("unet") => UNETS,
        None => &["checkpoints", "diffusion_models", "unet"],
        _ => bail!("Invalid model kind"),
    };
    if let Some(path) = model_info(dir(c).as_deref(), folders, name).1 {
        let mut data = vec![];
        const MAX: u64 = 4 * 1024 * 1024;
        fs::File::open(&path)?
            .take(MAX + 1)
            .read_to_end(&mut data)?;
        if !data.is_empty() && data.len() <= MAX as usize {
            let mime = mime_guess::from_path(path).first_or_octet_stream();
            let b64 = base64::engine::general_purpose::STANDARD.encode(data);
            return Ok(json!({"dataUrl":format!("data:{mime};base64,{b64}")}));
        }
    }
    Ok(json!({"dataUrl":null}))
}

pub fn node_options(c: &V, p: &V, only_upscalers: bool) -> Result<V> {
    let info = client::object_info(c).unwrap_or_default();
    let dir = dir(c);
    let up = client::options(&info, "UpscaleModelLoader", "model_name");
    let mut result = json!({"source":if up.is_some(){"live"}else{"fallback"},"upscalers":up.unwrap_or_else(||model_names(dir.as_deref(),&["upscale_models"]))});
    if only_upscalers {
        return Ok(result);
    }
    let store = recipes::load(&recipes::store_path(c))?;
    let name = field(p, "recipe").or(store.default.as_deref());
    let sockets = match name {
        Some(n) => recipes::socket_nodes(store.recipes.get(n).context("Unknown recipe")?),
        None => json!({}),
    };
    let get = |key: &str, class: &str, input: &str| {
        let socket = &sockets[key];
        client::options(
            &info,
            field(socket, "classType").unwrap_or(class),
            field(socket, "input").unwrap_or(input),
        )
    };
    let models = get("checkpoint", "CheckpointLoaderSimple", "ckpt_name");
    let samplers = get("sampler", "KSampler", "sampler_name");
    let schedulers = get("scheduler", "KSampler", "scheduler");
    if models.is_some() || samplers.is_some() || schedulers.is_some() {
        result["source"] = json!("live");
    }
    let folders: &[&str] = match field(&sockets["checkpoint"], "input") {
        Some("ckpt_name") => CHECKPOINTS,
        Some("unet_name" | "diffusion_model") => UNETS,
        _ => &["checkpoints", "diffusion_models", "unet"],
    };
    let models = models.unwrap_or_else(|| model_names(dir.as_deref(), folders));
    result["models"] = V::Array(
        models
            .iter()
            .map(|n| model_info(dir.as_deref(), folders, n).0)
            .collect(),
    );
    let mut fallback = client::fallback();
    result["samplers"] = samplers
        .map(|v| json!(v))
        .unwrap_or_else(|| fallback["samplers"].take());
    result["schedulers"] = schedulers
        .map(|v| json!(v))
        .unwrap_or_else(|| fallback["schedulers"].take());
    Ok(result)
}
