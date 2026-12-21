use super::*;
use std::collections::BTreeMap;
pub fn store_path(config: &V) -> PathBuf {
    if let Some(p) = field(config, "recipesPath") {
        return PathBuf::from(p);
    }
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        return PathBuf::from(home)
            .join(".sietch")
            .join("plugins-data")
            .join("comfyui-headless")
            .join("recipes.json");
    }
    PathBuf::from("recipes.json")
}

static STORE_LOCK: Mutex<()> = Mutex::new(());
static NEXT_TEMP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn load(path: &Path) -> Result<Store> {
    let _guard = STORE_LOCK.lock().unwrap();
    read_store(path)
}

fn read_store(path: &Path) -> Result<Store> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Store::default()),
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

pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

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
    let written = file.write_all(data).and_then(|_| file.sync_all());
    drop(file);
    if let Err(e) = written.and_then(|_| replace(&tmp, path)) {
        let _ = fs::remove_file(tmp);
        return Err(e.into());
    }
    Ok(())
}
#[derive(Default, Serialize, Deserialize)]
pub struct Store {
    pub recipes: BTreeMap<String, Recipe>,
    pub default: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recipe {
    pub name: String,
    description: Option<String>,
    pub media_kind: String,
    workflow: V,
    bindings: BTreeMap<String, Binding>,
    #[serde(default)]
    pub defaults: serde_json::Map<String, V>,
}
#[derive(Serialize, Deserialize)]
struct Binding {
    node: String,
    input: String,
}

pub fn validate_graph(graph: &V) -> Result<()> {
    let nodes = graph.as_object().context("Expected API graph")?;
    ensure!(!nodes.is_empty(), "Empty workflow");
    for (id, node) in nodes {
        ensure!(
            field(node, "class_type").is_some() && node["inputs"].is_object(),
            "Invalid API node {id}"
        )
    }
    Ok(())
}
pub fn apply_bindings(r: &Recipe, prompt: &str, params: &V, refs: &V, seed: i64) -> Result<V> {
    let mut graph = r.workflow.clone();
    validate_graph(&graph)?;
    let mut values = V::Object(r.defaults.clone());
    if let Some(obj) = params.as_object() {
        values.as_object_mut().unwrap().extend(obj.clone())
    }
    values["prompt"] = json!(prompt);
    values["seed"] = json!(seed);
    if let Some(obj) = refs.as_object() {
        values.as_object_mut().unwrap().extend(obj.clone())
    }
    let overrides = match &values["overrides"] {
        V::Null => json!({}),
        V::String(s) if s.trim().is_empty() => json!({}),
        V::String(s) => serde_json::from_str(s)?,
        v => v.clone(),
    };
    for (k, v) in overrides.as_object().context("Expected overrides object")? {
        ensure!(r.bindings.contains_key(k), "Unknown binding {k}");
        ensure!(k != "seed", "Use params.seed for seed");
        values[k] = v.clone()
    }
    if let Some(v) = values.get("batchCount") {
        ensure!(
            v.as_u64().is_some_and(|n| (1..=8).contains(&n)),
            "Invalid batchCount"
        )
    }
    for (key, b) in &r.bindings {
        let node = graph
            .get_mut(&b.node)
            .with_context(|| format!("Missing node {}", b.node))?;
        ensure!(!b.input.is_empty(), "Empty input");
        if let Some(v) = values.get(key) {
            node["inputs"][&b.input] = v.clone()
        }
    }
    Ok(graph)
}
pub fn action(path: &Path, action: &str, p: &V) -> Result<V> {
    let _guard = STORE_LOCK.lock().unwrap();
    let mut store = read_store(path)?;
    let name = match action {
        "list_recipes" => {
            return Ok(
                json!({"default":store.default,"recipes":store.recipes.values().collect::<Vec<_>>()}),
            )
        }
        "save_recipe" => {
            let raw = p.get("recipe").unwrap_or(p);
            let r: Recipe = if let Some(s) = raw.as_str() {
                serde_json::from_str(s)?
            } else {
                serde_json::from_value(raw.clone())?
            };
            ensure!(
                !r.name.trim().is_empty() && matches!(r.media_kind.as_str(), "image" | "video"),
                "Invalid recipe name or mediaKind"
            );
            apply_bindings(&r, "", &V::Null, &V::Null, 0)?;
            let name = r.name.clone();
            if store.default.is_none() || p["setDefault"] == true {
                store.default = Some(name.clone())
            }
            store.recipes.insert(name.clone(), r);
            name
        }
        "delete_recipe" => {
            let name = field(p, "name").context("Missing name")?;
            ensure!(store.recipes.remove(name).is_some(), "Unknown recipe");
            if store.default.as_deref() == Some(name) {
                store.default = store.recipes.keys().next().cloned()
            }
            name.to_owned()
        }
        _ => bail!("Unknown action"),
    };
    write_atomic(path, &serde_json::to_vec_pretty(&store)?)?;
    Ok(json!({"name":name,"default":store.default,"count":store.recipes.len()}))
}
