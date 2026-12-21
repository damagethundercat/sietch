use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub name: String,
    pub generator_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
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

pub fn load(path: &Path) -> Result<ProfileStore> {
    if !path.is_file() {
        return Ok(ProfileStore::default());
    }
    let bytes = fs::read(path)?;
    Ok(serde_json::from_slice(&bytes)?)
}

pub fn write_atomic(path: &Path, store: &ProfileStore) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    let data = serde_json::to_vec_pretty(store)?;
    fs::write(&tmp, data)?;
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp, path)?;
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

    let mut store = load(path)?;
    let profile = Profile {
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
        "saved": profile,
        "defaults": store.defaults,
        "profilesPath": path,
    }))
}

pub fn delete(path: &Path, params: &V) -> Result<V> {
    let name = field(params, "name").context("Missing profile name")?;
    let mut store = load(path)?;
    let removed = store.profiles.remove(name).is_some();
    ensure!(removed, "Unknown profile '{name}'");
    store.defaults.retain(|_, v| v != name);
    write_atomic(path, &store)?;
    Ok(json!({
        "deleted": name,
        "defaults": store.defaults,
    }))
}

pub fn list(path: &Path) -> Result<V> {
    let store = load(path)?;
    Ok(json!({
        "defaults": store.defaults,
        "profiles": store.profiles.values().collect::<Vec<_>>(),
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
    let store = load(path).unwrap_or_default();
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
            if k == "profile" || v.is_null() {
                continue;
            }
            if v.as_str().is_some_and(|s| s.trim().is_empty()) {
                continue;
            }
            // Empty loras array from UI default should not erase a profile's loras unless explicit.
            if k == "loras" && v.as_array().is_some_and(|a| a.is_empty()) && merged.contains_key(k)
            {
                continue;
            }
            merged.insert(k.clone(), v.clone());
        }
    }
    Ok((V::Object(merged), chosen_name))
}
