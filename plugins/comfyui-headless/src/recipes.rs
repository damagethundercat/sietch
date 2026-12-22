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
pub struct Guide {
    pub id: Option<String>,
    pub revision: Option<String>,
    pub summary: String,
    pub content: String,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recipe {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_guide: Option<Guide>,
    pub name: String,
    description: Option<String>,
    pub media_kind: String,
    workflow: V,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lora_hook: Option<LoraHook>,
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

// Keep introspection and application on exactly the same input sockets.
fn sockets(r: &Recipe) -> BTreeMap<&'static str, (&str, &str)> {
    let mut out = BTreeMap::new();
    let Some(nodes) = r.workflow.as_object() else {
        return out;
    };
    for (id, node) in nodes {
        let inputs = &node["inputs"];
        for k in ["unet_name", "ckpt_name", "diffusion_model"] {
            if field(inputs, k).is_some() {
                out.entry("checkpoint").or_insert((id.as_str(), k));
            }
        }
    }
    if let Some((id, node)) = nodes.iter().find(|(_, n)| {
        let i = &n["inputs"];
        i.get("steps").is_some() && (i.get("sampler_name").is_some() || i.get("cfg").is_some())
    }) {
        for (key, k) in [
            ("steps", "steps"),
            ("cfg", "cfg"),
            ("sampler", "sampler_name"),
            ("scheduler", "scheduler"),
        ] {
            if node["inputs"][k].is_number() || node["inputs"][k].is_string() {
                out.insert(key, (id, k));
            }
        }
    }
    let latent = nodes.iter().find(|(_, n)| {
        let i = &n["inputs"];
        i["width"].is_number()
            && i["height"].is_number()
            && (i["batch_size"].is_number()
                || field(n, "class_type")
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .contains("latent"))
    });
    for (key, k) in [
        ("width", "width"),
        ("height", "height"),
        ("batchCount", "batch_size"),
    ] {
        if let Some((id, n)) = latent {
            if n["inputs"][k].is_number() {
                out.insert(key, (id, k));
            }
        }
    }
    for key in [
        "width",
        "height",
        "batchCount",
        "steps",
        "cfg",
        "sampler",
        "scheduler",
        "checkpoint",
    ] {
        if let Some(b) = r.bindings.get(key) {
            out.insert(key, (&b.node, &b.input));
        }
    }
    out
}
fn source(link: &V) -> Option<&str> {
    let a = link.as_array()?;
    if a.len() != 2 || !a[1].is_u64() {
        return None;
    }
    a[0].as_str()
}
fn upscales(graph: &V) -> Vec<(String, String, V)> {
    graph
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, n)| {
            if !matches!(
                field(n, "class_type"),
                Some("SaveImage" | "PreviewImage" | "VHS_VideoCombine")
            ) {
                return None;
            }
            let from = source(&n["inputs"]["images"])?;
            let up = &graph[from];
            let kind = field(up, "class_type")?.to_ascii_lowercase();
            if !kind.contains("upscale") && !kind.contains("imagescale") {
                return None;
            }
            let link = ["image", "images"]
                .iter()
                .map(|k| &up["inputs"][k])
                .find(|l| source(l).is_some())?;
            Some((id.clone(), from.to_owned(), link.clone()))
        })
        .collect()
}
fn controls(r: &Recipe) -> V {
    let mut c = json!({"hasUpscale":!upscales(&r.workflow).is_empty()});
    for (key, (node, input)) in sockets(r) {
        let value = &r.workflow[node]["inputs"][input];
        c[key] = r
            .defaults
            .get(key)
            .filter(|_| r.bindings.contains_key(key))
            .unwrap_or(value)
            .clone();
        if key == "checkpoint" {
            c["checkpointKind"] = json!(if input == "ckpt_name" {
                "checkpoint"
            } else {
                "unet"
            });
        }
    }
    c
}
pub fn apply_bindings(
    r: &Recipe,
    prompt: &str,
    params: &V,
    refs: &V,
    seed: i64,
) -> Result<(V, Vec<LoraSpec>)> {
    let mut graph = r.workflow.clone();
    validate_graph(&graph)?;
    let mut values = V::Object(r.defaults.clone());
    if let Some(obj) = params.as_object() {
        values
            .as_object_mut()
            .unwrap()
            .extend(obj.clone().into_iter().filter(|(_, v)| !v.is_null()))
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
        // Never let a workflow override undo the per-prompt batch size.
        if k != "batchCount" {
            values[k] = v.clone()
        }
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

    for (key, (node, input)) in sockets(r) {
        if !params[key].is_null() && !r.bindings.contains_key(key) {
            graph[node]["inputs"][input] = params[key].clone();
        }
    }
    if params["upscaleEnabled"] == false {
        for (id, from, link) in upscales(&graph) {
            graph[id]["inputs"]["images"] = link;
            let nodes = graph.as_object_mut().unwrap();
            if !nodes.values().any(|n| {
                n["inputs"]
                    .as_object()
                    .unwrap()
                    .values()
                    .any(|v| source(v) == Some(&from))
            }) {
                nodes.remove(&from);
            }
        }
    }
    let loras = effective_loras(r, params)?;
    if !loras.is_empty() {
        splice(&mut graph, r.lora_hook.clone(), &loras)?
    }
    Ok((graph, loras))
}
pub fn action(path: &Path, action: &str, p: &V) -> Result<V> {
    let _guard = STORE_LOCK.lock().unwrap();
    let mut store = read_store(path)?;
    let name = match action {
        "list_recipes" => {
            return Ok(
                json!({"default":store.default,"recipes":store.recipes.values().map(list_entry).collect::<Vec<_>>()}),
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
    Ok(
        json!({"refreshDescribe":true,"name":name,"default":store.default,"count":store.recipes.len()}),
    )
}

#[derive(Clone, Serialize, Deserialize)]
pub struct LoraHook {
    pub model: (String, u32),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<(String, u32)>,
}

#[derive(Clone, Serialize, PartialEq)]
pub struct LoraSpec {
    pub name: String,
    pub strength: f64,
}

pub fn effective_loras(recipe: &Recipe, params: &V) -> Result<Vec<LoraSpec>> {
    let Some(raw) = params.get("loras").or_else(|| recipe.defaults.get("loras")) else {
        return Ok(vec![]);
    };
    let mut stack = vec![];
    for item in raw.as_array().context("Expected loras array")? {
        if let Some(enabled) = item.get("enabled") {
            if !enabled
                .as_bool()
                .context("Expected boolean loras.enabled")?
            {
                continue;
            }
        }
        let name = field(item, "name").context("Missing LoRA name")?.to_owned();
        let strength = item["strength"]
            .as_f64()
            .filter(|v| (-5.0..=5.0).contains(v))
            .context("Expected LoRA strength between -5 and 5")?;
        stack.push(LoraSpec { name, strength });
    }
    Ok(stack)
}

fn detect(graph: &V) -> Result<LoraHook> {
    let unique = |classes: &[&str]| {
        let mut found = graph
            .as_object()
            .unwrap()
            .iter()
            .filter(|(_, n)| classes.contains(&field(n, "class_type").unwrap_or_default()));
        let first = found.next()?;
        found.next().is_none().then_some(first)
    };
    let (id, node) = unique(&[
        "UNETLoader",
        "CheckpointLoaderSimple",
        "CheckpointLoader",
        "DiffusionModelLoader",
    ])
    .context("No unique model loader. Set recipe.loraHook to inject LoRAs")?;
    let clip = if matches!(
        field(node, "class_type"),
        Some("CheckpointLoaderSimple" | "CheckpointLoader")
    ) {
        Some((id.clone(), 1))
    } else {
        unique(&["CLIPLoader", "DualCLIPLoader", "TripleCLIPLoader"]).map(|(id, _)| (id.clone(), 0))
    };
    Ok(LoraHook {
        model: (id.clone(), 0),
        clip,
    })
}

fn splice(graph: &mut V, hook: Option<LoraHook>, stack: &[LoraSpec]) -> Result<()> {
    let hook = match hook {
        Some(h) => h,
        None => detect(graph)?,
    };
    ensure!(
        hook.clip.as_ref() != Some(&hook.model),
        "Identical model and clip hooks"
    );
    for (source, _) in std::iter::once(&hook.model).chain(&hook.clip) {
        ensure!(
            graph.get(source).is_some(),
            "Unknown loraHook node {source}"
        );
    }
    let nodes = graph.as_object_mut().unwrap();
    let mut next = nodes
        .keys()
        .filter_map(|s| s.parse::<u64>().ok())
        .max()
        .unwrap_or_default();
    let original = json!(hook.model);
    let original_clip = hook.clip.map(|c| json!(c));
    let mut model = original.clone();
    let mut clip = original_clip.clone();
    let mut chain = vec![];
    for lora in stack {
        next = next.checked_add(1).context("No free numeric node IDs")?;
        let id = next.to_string();
        let mut inputs =
            json!({"model":model,"lora_name":lora.name,"strength_model":lora.strength});
        let class = if let Some(source) = clip.take() {
            inputs["clip"] = source;
            inputs["strength_clip"] = json!(lora.strength);
            clip = Some(json!([id, 1]));
            "LoraLoader"
        } else {
            "LoraLoaderModelOnly"
        };
        model = json!([id, 0]);
        chain.push((id, json!({"class_type":class,"inputs":inputs})));
    }
    // Add the chain after rewiring so its first input still points at the source.
    for node in nodes.values_mut() {
        for input in node["inputs"].as_object_mut().unwrap().values_mut() {
            if *input == original {
                *input = model.clone()
            } else if original_clip.as_ref() == Some(input) {
                *input = clip.clone().unwrap()
            }
        }
    }
    nodes.extend(chain);
    Ok(())
}

fn list_entry(recipe: &Recipe) -> V {
    use std::collections::BTreeSet;
    fn collect(value: &V, names: &mut BTreeSet<String>) {
        match value {
            V::String(s) if discovery::is_lora(Path::new(s)) => {
                names.insert(s.clone());
            }
            V::Array(a) => a.iter().for_each(|v| collect(v, names)),
            V::Object(o) => o.values().for_each(|v| collect(v, names)),
            _ => {}
        }
    }
    let mut names = BTreeSet::new();
    for node in recipe
        .workflow
        .as_object()
        .into_iter()
        .flat_map(|o| o.values())
    {
        for (key, value) in node["inputs"].as_object().into_iter().flatten() {
            if key == "lora_name" {
                collect(value, &mut names)
            }
            if let Some(s) = value.as_str() {
                if let Ok(parsed) = serde_json::from_str::<V>(s) {
                    collect(&parsed, &mut names)
                }
            }
        }
    }
    let mut entry = json!(recipe);
    entry["controls"] = controls(recipe);
    entry["embeddedLoras"] = json!(names);
    entry["defaultLoras"] = recipe.defaults.get("loras").cloned().unwrap_or(json!([]));
    entry
}
