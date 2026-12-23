use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub name: String,
    pub generator_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_guide: Option<V>,
    #[serde(default)]
    pub params: V,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProfileStore {
    #[serde(default)]
    pub defaults: BTreeMap<String, String>,
    #[serde(default)]
    pub profiles: BTreeMap<String, Profile>,
}

pub fn store_path(config: &V) -> PathBuf {
    if let Some(p) = field(config, "profilesPath") {
        return PathBuf::from(p);
    }
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        return PathBuf::from(home)
            .join(".sietch")
            .join("plugins-data")
            .join("local-inference")
            .join("profiles.json");
    }
    PathBuf::from("profiles.json")
}

static STORE_LOCK: Mutex<()> = Mutex::new(());
static NEXT_TEMP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn load(path: &Path) -> Result<ProfileStore> {
    let _guard = STORE_LOCK.lock().unwrap();
    read_store(path)
}

fn read_store(path: &Path) -> Result<ProfileStore> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(ProfileStore::default()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(windows)]
fn replace(tmp: &Path, path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (from, to) = (wide(tmp), wide(path));
    // SAFETY: both buffers are live, nul-terminated UTF-16 paths.
    if unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn replace(tmp: &Path, path: &Path) -> io::Result<()> {
    fs::rename(tmp, path)
}

fn write_atomic(path: &Path, store: &ProfileStore) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let data = serde_json::to_vec_pretty(store)?;
    let (tmp, mut file) = loop {
        let seq = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".tmp.{}.{seq}", std::process::id()));
        let tmp = PathBuf::from(name);
        match fs::File::create_new(&tmp) {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    };
    let written = file.write_all(&data).and_then(|_| file.sync_all());
    drop(file);
    if let Err(e) = written.and_then(|_| replace(&tmp, path)) {
        let _ = fs::remove_file(tmp);
        return Err(e.into());
    }
    Ok(())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub fn save(path: &Path, params: &V) -> Result<V> {
    let name = field(params, "name").context("Missing profile name")?;
    ensure!(
        valid_name(name),
        "Profile name must use ASCII letters, digits, '-', '_', '.' (max 64 chars)"
    );
    let generator_id = field(params, "generatorId").context("Missing generatorId")?;
    ensure!(
        matches!(generator_id, "h3-ref2va" | "sd-cpp"),
        "Unknown generatorId '{generator_id}'"
    );
    let profile_params = params.get("params").cloned().unwrap_or_else(|| json!({}));
    ensure!(
        profile_params.is_object(),
        "Profile params must be a JSON object"
    );
    let description = field(params, "description").map(str::to_owned);
    let set_default = params["setDefault"] == true;

    let _guard = STORE_LOCK.lock().unwrap();
    let mut store = read_store(path)?;
    let prompt_style = match params.get("promptStyle") {
        None | Some(V::Null) => None,
        Some(V::String(s)) if matches!(s.as_str(), "tags" | "natural") => Some(s.clone()),
        _ => bail!("Invalid promptStyle"),
    };
    let profile = Profile {
        prompt_style,
        prompt_guide: params.get("promptGuide").filter(|v| !v.is_null()).cloned(),
        name: name.to_owned(),
        generator_id: generator_id.to_owned(),
        description,
        params: profile_params,
    };
    store.profiles.insert(name.to_owned(), profile.clone());
    if set_default {
        store
            .defaults
            .insert(generator_id.to_owned(), name.to_owned());
    }
    write_atomic(path, &store)?;
    Ok(json!({
        "refreshDescribe": true,
        "saved": profile,
        "defaults": store.defaults,
        "profilesPath": path,
    }))
}

pub fn delete(path: &Path, params: &V) -> Result<V> {
    let name = field(params, "name").context("Missing profile name")?;
    let _guard = STORE_LOCK.lock().unwrap();
    let mut store = read_store(path)?;
    let removed = store.profiles.remove(name).is_some();
    ensure!(removed, "Unknown profile '{name}'");
    store.defaults.retain(|_, v| v != name);
    write_atomic(path, &store)?;
    Ok(json!({
        "refreshDescribe": true,
        "deleted": name,
        "defaults": store.defaults,
    }))
}

pub fn effective_prompt_style(profile: &Profile) -> &'static str {
    match profile.prompt_style.as_deref() {
        Some("tags") => "tags",
        Some("natural") => "natural",
        _ => {
            let text = format!(
                "{} {}",
                profile.description.as_deref().unwrap_or_default(),
                json!(profile.prompt_guide)
            )
            .to_lowercase();
            if ["danbooru", "1girl", "태그", "comma-separated tags"]
                .iter()
                .any(|k| text.contains(k))
            {
                "tags"
            } else {
                "natural"
            }
        }
    }
}

pub fn list(path: &Path) -> Result<V> {
    let store = load(path)?;
    Ok(json!({
        "defaults": store.defaults,
        "profiles": store.profiles.values().map(|p|{
            let mut item=json!(p);
            item["effectivePromptStyle"]=json!(effective_prompt_style(p));
            item
        }).collect::<Vec<_>>(),
        "profilesPath": path,
    }))
}

pub fn options_for(store: &ProfileStore, generator_id: &str) -> (Vec<V>, Option<String>) {
    let opts = store
        .profiles
        .values()
        .filter(|p| p.generator_id == generator_id)
        .map(|p| {
            let mut item = json!({"value": p.name, "label": p.name});
            if let Some(desc) = &p.description {
                item["hint"] = json!(desc);
            }
            item
        })
        .collect();
    let default = store
        .defaults
        .get(generator_id)
        .filter(|name| {
            store
                .profiles
                .get(*name)
                .is_some_and(|p| p.generator_id == generator_id)
        })
        .cloned();
    (opts, default)
}

/// Merge saved profile params underneath explicit per-request params.
pub fn resolve_params(
    path: &Path,
    generator_id: &str,
    request_params: &V,
) -> Result<(V, Option<String>)> {
    let store = load(path)?;
    let requested = field(request_params, "profile");
    let chosen_name = match requested {
        Some(name) => {
            let prof = store
                .profiles
                .get(name)
                .with_context(|| format!("Unknown profile '{name}'"))?;
            ensure!(
                prof.generator_id == generator_id,
                "Profile '{name}' belongs to '{}', not '{generator_id}'",
                prof.generator_id
            );
            Some(name.to_owned())
        }
        None => store
            .defaults
            .get(generator_id)
            .filter(|name| {
                store
                    .profiles
                    .get(*name)
                    .is_some_and(|p| p.generator_id == generator_id)
            })
            .cloned(),
    };

    let mut merged = serde_json::Map::new();
    if let Some(name) = &chosen_name {
        if let Some(obj) = store.profiles.get(name).and_then(|p| p.params.as_object()) {
            for (k, v) in obj {
                merged.insert(k.clone(), v.clone());
            }
        }
    }
    if let Some(obj) = request_params.as_object() {
        for (k, v) in obj {
            if k == "profile" {
                continue;
            }
            merged.insert(k.clone(), v.clone());
        }
    }
    Ok((V::Object(merged), chosen_name))
}
