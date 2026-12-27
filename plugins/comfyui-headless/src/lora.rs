use super::*;
use std::{
    io::Read,
    time::{Duration, Instant, UNIX_EPOCH},
};

fn header(file: &Path) -> Option<V> {
    if !file.extension()?.eq_ignore_ascii_case("safetensors") {
        return None;
    }
    let mut f = fs::File::open(file).ok()?;
    let mut len = [0; 8];
    f.read_exact(&mut len).ok()?;
    let len = u64::from_le_bytes(len);
    if len > 16 * 1024 * 1024 || len + 8 > f.metadata().ok()?.len() {
        return None;
    }
    let mut bytes = vec![0; len as usize];
    f.read_exact(&mut bytes).ok()?;
    #[derive(Deserialize)]
    struct Header {
        #[serde(rename = "__metadata__")]
        metadata: V,
    }
    Some(serde_json::from_slice::<Header>(&bytes).ok()?.metadata)
}

fn tags(value: &V) -> Vec<String> {
    let parsed;
    let freq = if let Some(text) = value.as_str() {
        parsed = serde_json::from_str(text).unwrap_or(V::Null);
        &parsed
    } else {
        value
    };
    let mut counts = HashMap::<&str, u64>::new();
    fn collect<'a>(v: &'a V, counts: &mut HashMap<&'a str, u64>) {
        if let Some(group) = v.as_object() {
            for (name, n) in group {
                if let Some(n) = n.as_u64() {
                    let total = counts.entry(name.trim()).or_default();
                    *total = total.saturating_add(n);
                } else if n.is_object() {
                    collect(n, counts)
                }
            }
        }
    }
    collect(freq, &mut counts);
    let mut sorted: Vec<_> = counts.into_iter().collect();
    sorted.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    sorted
        .into_iter()
        .take(20)
        .map(|(s, _)| s.to_owned())
        .collect()
}

fn words(v: &V) -> Vec<String> {
    let mut out = Vec::new();
    let mut add = |s: &str| {
        let s = s.trim();
        if !s.is_empty() && out.len() < 128 && !out.iter().any(|w| w == s) {
            out.push(s.to_owned())
        }
    };
    if let Some(a) = v.as_array() {
        for s in a.iter().filter_map(V::as_str) {
            add(s)
        }
    } else if let Some(s) = v.as_str() {
        if let Ok(a) = serde_json::from_str::<Vec<String>>(s) {
            return words(&json!(a));
        }
        for item in s.split([',', '\n']) {
            add(item)
        }
    }
    out
}

fn civitai(v: &V) -> V {
    let id = |key: &str| v[key].as_u64().or_else(|| v[key].as_str()?.parse().ok());
    let model = id("modelId");
    let version = id("id").or_else(|| id("versionId"));
    let url = model.map(|m| {
        format!(
            "https://civitai.com/models/{m}{}",
            version
                .map(|n| format!("?modelVersionId={n}"))
                .unwrap_or_default()
        )
    });
    let preview = field(&v["images"][0], "url")
        .or_else(|| field(v, "previewUrl"))
        .filter(|s| s.starts_with("https://"));
    json!({"modelId":model,"versionId":version,"modelName":field(&v["model"],"name").or_else(||field(v,"modelName")),
    "versionName":field(v,"name").or_else(||field(v,"versionName")),"baseModel":field(v,"baseModel"),
    "trainedWords":words(&v["trainedWords"]),"url":url,"previewUrl":preview})
}

const UA: &str = "Sietch-ComfyUI-Plugin";
fn lookup(hash: &str) -> Result<Option<V>> {
    let url = format!("https://civitai.com/api/v1/model-versions/by-hash/{hash}");
    let limit = Duration::from_secs(5);
    let start = Instant::now();
    let response = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(limit)
        .build()
        .get(&url)
        .set("User-Agent", UA)
        .call();
    match response {
        Ok(r) if r.status() == 200 => Ok(Some(r.into_json()?)),
        Ok(r) => bail!("Civitai HTTP {}", r.status()),
        Err(ureq::Error::Status(404, _)) => Ok(None),
        // This package builds ureq without a TLS provider.
        Err(ureq::Error::Transport(t)) if t.kind() == ureq::ErrorKind::UnknownScheme => {
            let left = limit.saturating_sub(start.elapsed());
            ensure!(left.as_millis() > 0, "Civitai timeout");
            #[cfg(windows)]
            let curl = PathBuf::from(std::env::var_os("SystemRoot").context("Missing SystemRoot")?)
                .join("System32/curl.exe");
            #[cfg(not(windows))]
            let curl = "/usr/bin/curl";
            let mut cmd = std::process::Command::new(curl);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x08000000);
            }
            let output = cmd
                .args([
                    "-q",
                    "-sS",
                    "--max-time",
                    &format!("{:.3}", left.as_secs_f64()),
                    "--max-filesize",
                    "8388608",
                    "-A",
                    UA,
                    "-w",
                    "\n%{http_code}",
                    &url,
                ])
                .output()
                .context("Civitai HTTPS requires curl")?;
            ensure!(
                output.status.success(),
                "Civitai: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
            let text = std::str::from_utf8(&output.stdout)?;
            let (body, status) = text.rsplit_once('\n').context("Invalid Civitai response")?;
            match status {
                "200" => Ok(Some(serde_json::from_str(body)?)),
                "404" => Ok(None),
                _ => bail!("Civitai HTTP {status}"),
            }
        }
        Err(e) => Err(e.into()),
    }
}

fn cache_path(comfy: &Path, root: &Path) -> Result<PathBuf> {
    let home = std::env::home_dir()
        .context("Missing home directory")?
        .canonicalize()?;
    let dir = home.join(".sietch");
    let dir = if dir.try_exists()? {
        dir.canonicalize()?
    } else {
        dir
    };
    ensure!(
        !dir.starts_with(root) && !dir.starts_with(comfy.canonicalize()?),
        "Cache directory overlaps ComfyUI or LoRA directory"
    );
    let path = dir.join("comfyui-lora-cache.json");
    ensure!(!path.is_symlink(), "Invalid cache path");
    Ok(path)
}

pub(super) fn cached(
    path: &Path,
    key: &str,
    file: &Path,
    hash: &mut Option<String>,
    fetch: impl FnOnce(&str) -> Result<Option<V>>,
) -> Result<V> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap();
    let mut cache: HashMap<String, V> = fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    if let Some(entry) = cache.get(key) {
        *hash = field(entry, "sha256").map(String::from);
        if entry["notFound"] == true || entry["data"].is_object() {
            return Ok(entry["data"].clone());
        }
    }
    let digest = sha256::digest(fs::File::open(file)?)?;
    *hash = Some(digest.clone());
    let data = fetch(&digest)?;
    if let Some(v) = &data {
        ensure!(
            v.is_object() && v["modelId"].is_number(),
            "Invalid Civitai metadata"
        )
    }
    cache.insert(
        key.to_owned(),
        json!({"sha256":digest,"notFound":data.is_none(),"data":data}),
    );
    recipes::write_atomic(path, &serde_json::to_vec(&cache)?)?;
    Ok(data.unwrap_or_default())
}

fn sidecar(root: &Path, file: &Path, ext: &str) -> Option<V> {
    let path = discovery::sibling(root, file, &[ext])?
        .canonicalize()
        .ok()?;
    if !path.starts_with(root) {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(4194305)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 4194304 {
        return None;
    }
    let text = std::str::from_utf8(&bytes)
        .ok()?
        .trim_start_matches('\u{feff}')
        .trim();
    if ext == "txt" && !text.starts_with('{') {
        return Some(json!({"description":text,"trainedWords":words(&json!(text))}));
    }
    let mut v: V = serde_json::from_str(text).ok()?;
    if v["civitai"].is_object() {
        return Some(v["civitai"].take());
    }
    Some(v)
}

pub fn detail(comfy: &Path, root: &Path, file: &Path, fetch: bool) -> Result<V> {
    let rel = file.strip_prefix(root)?;
    let metadata = file.metadata()?;
    let size = metadata.len();
    let meta = header(file).unwrap_or_default();
    let mut local = json!({});
    for ext in ["civitai.info", "json", "txt"] {
        if let Some(V::Object(map)) = sidecar(root, file, ext) {
            for (key, value) in map {
                if local[&key].is_null() {
                    local[key] = value
                }
            }
        }
    }
    let mut hash = None;
    let mut error = None;
    let mut remote = V::Null;
    if fetch {
        let result = (|| -> Result<V> {
            let mtime = metadata.modified()?.duration_since(UNIX_EPOCH)?.as_secs();
            let key = serde_json::to_string(&(root, rel, size, mtime))?;
            cached(&cache_path(comfy, root)?, &key, file, &mut hash, lookup)
        })();
        match result {
            Ok(data) => remote = data,
            Err(e) => error = Some(e.to_string()),
        }
    }
    let mut trained = words(&local["trainedWords"]);
    for word in words(&meta["ss_trained_words"])
        .into_iter()
        .chain(words(&remote["trainedWords"]))
    {
        if !trained.contains(&word) {
            trained.push(word)
        }
    }
    let base = resolve_base_model(
        &[
            field(&meta, "ss_base_model_version"),
            field(&meta, "modelspec.architecture"),
            field(&local, "baseModel"),
            field(&remote, "baseModel"),
        ],
        &rel.parent().unwrap_or(Path::new("")).to_string_lossy(),
    );
    let title = field(&meta, "ss_output_name")
        .or_else(|| field(&meta, "modelspec.title"))
        .or_else(|| field(&local["model"], "name"))
        .or_else(|| field(&local, "name"))
        .or_else(|| field(&remote["model"], "name"));
    let description = field(&meta, "modelspec.description")
        .or_else(|| field(&local, "description"))
        .or_else(|| field(&remote, "description"));
    let civ = if remote.is_object() {
        civitai(&remote)
    } else if error.is_none() && (!local["modelId"].is_null() || !local["id"].is_null()) {
        civitai(&local)
    } else {
        V::Null
    };
    Ok(
        json!({"name":rel,"fileName":file.file_name().unwrap().to_string_lossy(),"folder":rel.parent(),"sizeBytes":size,
    "sha256":hash,"baseModel":base,"title":title,"trainedWords":trained,"topTags":tags(&meta["ss_tag_frequency"]),
    "description":description,"civitai":civ,"civitaiError":error}),
    )
}
