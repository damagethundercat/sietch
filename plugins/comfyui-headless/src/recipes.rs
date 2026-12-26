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
pub(super) fn replace(tmp: &Path, path: &Path) -> io::Result<()> {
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
pub(super) fn replace(tmp: &Path, path: &Path) -> io::Result<()> {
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
    #[serde(default)]
    pub space_active: BTreeMap<String, String>,
}
/// Accepts a guide object or plain text, which is summarized by its first line.
fn guide<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Guide>, D::Error> {
    let content = match V::deserialize(d)? {
        V::Null => return Ok(None),
        V::String(s) => s,
        v => {
            return serde_json::from_value(v)
                .map(Some)
                .map_err(|e| serde::de::Error::custom(format!("Invalid promptGuide: {e}")))
        }
    };
    let Some(line) = content.lines().map(str::trim).find(|l| !l.is_empty()) else {
        return Ok(None);
    };
    let mut summary: String = line.chars().take(120).collect();
    if summary.len() < line.len() {
        summary.pop();
        summary.push('…');
    }
    Ok(Some(Guide {
        id: None,
        revision: None,
        summary,
        content,
    }))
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
pub struct OutputHook {
    node: String,
    input: String,
    upscale_node: Option<String>,
    pre_upscale: Option<(String, u32)>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recipe {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sizes: Option<Vec<[u32; 2]>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exposed_controls: Option<Vec<V>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output_hook: Option<OutputHook>,

    #[serde(
        default,
        deserialize_with = "guide",
        skip_serializing_if = "Option::is_none"
    )]
    pub prompt_guide: Option<Guide>,
    pub name: String,
    description: Option<String>,
    pub media_kind: String,
    workflow: V,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lora_hook: Option<LoraHook>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_hook: Option<RefHook>,
    bindings: BTreeMap<String, Binding>,
    #[serde(default)]
    pub defaults: serde_json::Map<String, V>,
}
#[derive(Serialize, Deserialize)]
struct Binding {
    node: String,
    input: String,
}

/// How prompts for this recipe are written: its own setting, else what its guide asks for.
/// Recipes without either predate the field and were all tag based.
pub fn effective_prompt_style(recipe: &Recipe) -> &'static str {
    match recipe.prompt_style.as_deref() {
        Some("tags") => return "tags",
        Some("natural") => return "natural",
        _ => {}
    }
    let Some(guide) = &recipe.prompt_guide else {
        return "tags";
    };
    let text = format!("{}\n{}", guide.summary, guide.content).to_lowercase();
    // A prose guide may still mention tags, so these cues win.
    let natural = [
        "natural language",
        "자연어",
        "prose",
        "describe one scene",
        "describe the subject",
        "sentence",
        "문장",
    ];
    if natural.iter().any(|cue| text.contains(cue)) {
        "natural"
    } else {
        "tags"
    }
}
/// Reports the style in use, and the saved one only when the recipe sets it.
fn put_prompt_style(out: &mut V, recipe: &Recipe) {
    let style = effective_prompt_style(recipe);
    out["promptStyle"] = json!(style);
    if recipe.prompt_style.as_deref() == Some(style) {
        out["explicitPromptStyle"] = json!(style);
    }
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
    for (id, node) in nodes {
        for (key, k) in [
            ("sampler", "sampler_name"),
            ("scheduler", "scheduler"),
            ("steps", "steps"),
            ("cfg", "cfg"),
        ] {
            let v = &node["inputs"][k];
            if v.is_number() || v.is_string() {
                out.entry(key).or_insert((id, k));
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
mod onboarding;
mod upscale;
mod validation;
pub use onboarding::{import, last_run, starter};
pub use validation::validate;

pub fn socket_nodes(r: &Recipe) -> V {
    let mut out = json!({});
    for (key, (id, input)) in sockets(r) {
        if matches!(key, "checkpoint" | "sampler" | "scheduler") {
            out[key] = json!({"classType":r.workflow[id]["class_type"],"input":input});
        }
    }
    out
}
fn controls(r: &Recipe) -> V {
    let mut c = json!({"hasUpscale":upscale::capabilities(r).0});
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
    let (graph, loras, _) = prepare_run(r, prompt, params, refs, seed)?;
    Ok((graph, loras))
}

pub(super) fn prepare_run(
    r: &Recipe,
    prompt: &str,
    params: &V,
    refs: &V,
    seed: i64,
) -> Result<(V, Vec<LoraSpec>, V)> {
    let mut graph = r.workflow.clone();
    validate_graph(&graph)?;
    let mut values = V::Object(r.defaults.clone());
    if let Some(obj) = params.as_object() {
        // Both aliases describe one setting. An explicit null selects native scale.
        if obj.contains_key("upscaleTargetScale") || obj.contains_key("upscaleScale") {
            values["upscaleTargetScale"] = V::Null;
            values["upscaleScale"] = V::Null;
        }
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
        ensure!(
            r.bindings.contains_key(k)
                || r.ref_hook
                    .as_ref()
                    .is_some_and(|h| h.param_map.contains_key(k)),
            "Unknown binding {k}"
        );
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
    upscale::apply(r, &mut graph, &values)?;
    let loras = effective_loras(r, params)?;
    // Detect base loaders before optional helper nodes can make them ambiguous.
    let lora_hook = match (&r.lora_hook, loras.is_empty()) {
        (_, true) => None,
        (Some(hook), false) => Some(hook.clone()),
        (None, false) => Some(detect(&graph)?),
    };
    splice_ref(&mut graph, r.ref_hook.as_ref(), refs, &values)?;
    if let Some(hook) = lora_hook {
        splice(&mut graph, hook, &loras)?
    }
    let settings = run_settings(r, &graph, &values, refs);
    Ok((graph, loras, settings))
}

fn run_settings(r: &Recipe, graph: &V, values: &V, refs: &V) -> V {
    let mode = match field(values, "upscaleMode") {
        Some("model") => "model",
        Some("off") => "off",
        None if values["upscaleEnabled"] == false => "off",
        _ if upscale::capabilities(r).0 => "workflow",
        _ => "off",
    };
    let mut out = json!({"recipe":r.name,"upscaleMode":mode});
    if let Some(binding) = r.bindings.get("negativePrompt") {
        if let Some(text) = graph[&binding.node]["inputs"][&binding.input]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            out["negativePrompt"] = json!(text);
        }
    }
    let inputs = sockets(r);
    for (key, name) in [("width", "genWidth"), ("height", "genHeight")] {
        if let Some(n) = inputs
            .get(key)
            .and_then(|&(node, input)| graph[node]["inputs"][input].as_u64())
            .or_else(|| values[key].as_u64())
            .filter(|n| *n > 0)
        {
            out[name] = json!(n);
        }
    }
    if mode == "model" {
        if let Some(model) = field(values, "upscaleModel").filter(|s| !s.trim().is_empty()) {
            out["upscaleModel"] = json!(model);
        }
        // The upscale pass has already validated the selected scale.
        if let Some(scale) = values["upscaleTargetScale"]
            .as_f64()
            .or_else(|| values["upscaleScale"].as_f64())
        {
            out["upscaleTargetScale"] = json!(scale);
        }
    }
    if let Some(hook) = r
        .ref_hook
        .as_ref()
        .filter(|h| h.images(refs).next().is_some())
    {
        for key in hook.param_map.keys() {
            if !values[key].is_null() && out.get(key).is_none() {
                out[key] = values[key].clone();
            }
        }
    }
    out
}
fn normalized(path: &Path) -> String {
    // Resolve symlinks on the existing portion even before the job folder exists.
    let mut tail = Vec::new();
    let mut root = path;
    let mut resolved = loop {
        if let Ok(real) = root.canonicalize() {
            break real;
        }
        let Some(parent) = root.parent() else {
            break root.to_owned();
        };
        if let Some(name) = root.file_name() {
            tail.push(name)
        } else {
            break root.to_owned();
        }
        root = parent;
    };
    resolved.extend(tail.into_iter().rev());
    let value = resolved.to_string_lossy().into_owned();
    #[cfg(windows)]
    let value = value
        .trim_start_matches(r"\\?\")
        .replace('/', r"\")
        .to_lowercase();
    value
}
impl Store {
    pub fn resolve<'a>(&'a self, params: &'a V, output: &Path) -> Result<&'a Recipe> {
        let dir = normalized(output);
        let name = field(params, "recipe")
            .or_else(|| {
                self.space_active
                    .iter()
                    .filter(|(root, name)| {
                        !root.is_empty()
                            && Path::new(&dir).starts_with(root)
                            && self.recipes.contains_key(*name)
                    })
                    .max_by_key(|(root, _)| root.len())
                    .map(|(_, name)| name.as_str())
            })
            .or(self.default.as_deref())
            .context("Save a recipe first")?;
        self.recipes.get(name).context("Unknown recipe")
    }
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
        "get_recipe" => {
            let recipe = store
                .recipes
                .get(field(p, "name").context("Missing name")?)
                .context("Unknown recipe")?;
            // Beside the recipe, so saving it back never pins an inferred style.
            let mut out = json!({"recipe":recipe});
            put_prompt_style(&mut out, recipe);
            return Ok(out);
        }
        "set_active_recipe" => {
            let name = field(p, "recipe").context("Missing recipe")?;
            ensure!(store.recipes.contains_key(name), "Unknown recipe");
            let root = Path::new(field(p, "spaceDir").context("Missing spaceDir")?);
            ensure!(root.is_absolute(), "Expected absolute spaceDir");
            store.space_active.insert(normalized(root), name.into());
            write_atomic(path, &serde_json::to_vec_pretty(&store)?)?;
            return Ok(json!({"ok":true}));
        }
        "update_recipe_defaults" => {
            let name = field(p, "name").context("Missing name")?;
            let recipe = store.recipes.get_mut(name).context("Unknown recipe")?;
            let defaults = json_param(&p["defaults"])?;
            recipe.defaults.extend(
                defaults
                    .as_object()
                    .context("Expected defaults object")?
                    .clone(),
            );
            apply_bindings(recipe, "", &V::Null, &V::Null, 0)?;
            name.to_owned()
        }
        "save_recipe" | "create_starter_recipe" => {
            let raw = p.get("recipe").unwrap_or(p);
            let mut r: Recipe = if let Some(s) = raw.as_str() {
                serde_json::from_str(s)?
            } else {
                serde_json::from_value(raw.clone())?
            };
            ensure!(
                !r.name.trim().is_empty() && matches!(r.media_kind.as_str(), "image" | "video"),
                "Invalid recipe name or mediaKind"
            );
            r.prompt_style = r.prompt_style.filter(|s| !s.trim().is_empty());
            ensure!(
                matches!(r.prompt_style.as_deref(), None | Some("tags" | "natural")),
                "Invalid promptStyle"
            );
            apply_bindings(&r, "", &V::Null, &V::Null, 0)?;
            if action == "create_starter_recipe" {
                let base = r.name.clone();
                for i in 2.. {
                    if !store.recipes.contains_key(&r.name) {
                        break;
                    }
                    r.name = format!("{base} {i}");
                }
            } else if store.recipes.contains_key(&r.name) {
                let mut backup = path.as_os_str().to_owned();
                backup.push(".bak");
                write_atomic(Path::new(&backup), &fs::read(path)?)?;
            }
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
            store.space_active.retain(|_, v| v != name);
            if store.default.as_deref() == Some(name) {
                store.default = store.recipes.keys().next().cloned()
            }
            name.to_owned()
        }
        _ => bail!("Unknown action"),
    };
    write_atomic(path, &serde_json::to_vec_pretty(&store)?)?;
    drop(_guard);
    progress("", "recipes_changed", None, &name, None);
    if matches!(action, "create_starter_recipe" | "update_recipe_defaults") {
        return Ok(json!({"ok":true,"recipe":store.recipes[&name],"refreshDescribe":true}));
    }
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

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefHook {
    pub model: (String, u32),
    pub class_type: String,
    #[serde(default = "default_model_input")]
    pub model_input: String,
    #[serde(default)]
    pub model_output: u32,
    pub image_inputs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mask_inputs: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra_nodes: BTreeMap<String, V>,
    #[serde(default)]
    pub inputs: serde_json::Map<String, V>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub param_map: BTreeMap<String, String>,
}

fn default_model_input() -> String {
    "model".into()
}

impl RefHook {
    fn images<'a>(&self, refs: &'a V) -> impl Iterator<Item = (usize, &'a str)> {
        let count = if refs.as_object().is_none_or(|obj| obj.is_empty()) {
            0
        } else {
            self.image_inputs.len()
        };
        (0..count).filter_map(move |i| {
            let file = if i == 0 {
                field(refs, "image")
            } else {
                field(refs, &format!("image{}", i + 1))
            };
            file.map(|name| (i, name))
        })
    }
}

fn node_ids(nodes: &serde_json::Map<String, V>) -> impl FnMut() -> Result<String> {
    let mut next = nodes
        .keys()
        .filter_map(|s| s.parse::<u64>().ok())
        .max()
        .unwrap_or_default();
    move || {
        next = next.checked_add(1).context("No free numeric node IDs")?;
        Ok(next.to_string())
    }
}

fn extra_alias(input: &V) -> Option<&str> {
    let [source, _] = input.as_array()?.as_slice() else {
        return None;
    };
    source.as_str()?.strip_prefix("$extra:")
}

fn resolve_extras(
    inputs: &mut serde_json::Map<String, V>,
    ids: &BTreeMap<String, String>,
) -> Result<()> {
    for value in inputs.values_mut() {
        if let Some(alias) = extra_alias(value) {
            let id = ids
                .get(alias)
                .with_context(|| format!("Unknown refHook extra node {alias}"))?;
            value[0] = json!(id);
        }
    }
    Ok(())
}

fn splice_ref(graph: &mut V, hook: Option<&RefHook>, refs: &V, values: &V) -> Result<()> {
    let Some(hook) = hook else { return Ok(()) };
    ensure!(
        !hook.image_inputs.is_empty() || field(refs, "image").is_none(),
        "Empty refHook imageInputs"
    );
    let mut images = hook.images(refs).peekable();
    if images.peek().is_none() {
        return Ok(());
    }
    validation::check_ref_hook(graph, hook)?;

    let nodes = graph.as_object_mut().context("Expected API graph")?;
    let mut allocate = node_ids(nodes);
    let mut pending = Vec::new();
    let mut ids = BTreeMap::new();
    for alias in hook.extra_nodes.keys() {
        ids.insert(alias.clone(), allocate()?);
    }
    for (alias, node) in &hook.extra_nodes {
        let mut helper = node.clone();
        if helper["inputs"].is_null() {
            helper["inputs"] = json!({});
        }
        resolve_extras(
            helper["inputs"]
                .as_object_mut()
                .context("Invalid refHook helper inputs")?,
            &ids,
        )?;
        pending.push((ids[alias].clone(), helper));
    }
    let mut inputs = hook.inputs.clone();
    resolve_extras(&mut inputs, &ids)?;
    for (key, input) in &hook.param_map {
        if !values[key].is_null() {
            inputs.insert(input.clone(), values[key].clone());
        }
    }
    let original = json!(hook.model);
    inputs.insert(hook.model_input.clone(), original.clone());
    for (i, file) in images {
        let id = allocate()?;
        inputs.insert(hook.image_inputs[i].clone(), json!([id, 0]));
        if let Some(mask) = hook.mask_inputs.get(i) {
            inputs.insert(mask.clone(), json!([id, 1]));
        }
        pending.push((
            id,
            json!({"class_type":"LoadImage","inputs":{"image":file}}),
        ));
    }
    let id = allocate()?;
    let patched = json!([id, hook.model_output]);
    // Rewire only the existing consumers. The new nodes still need the original link.
    for node in nodes.values_mut() {
        for input in node["inputs"]
            .as_object_mut()
            .context("Invalid node inputs")?
            .values_mut()
        {
            if *input == original {
                *input = patched.clone();
            }
        }
    }
    nodes.extend(pending);
    nodes.insert(id, json!({"class_type":hook.class_type,"inputs":inputs}));
    Ok(())
}

fn splice(graph: &mut V, hook: LoraHook, stack: &[LoraSpec]) -> Result<()> {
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
    let mut allocate = node_ids(nodes);
    let original = json!(hook.model);
    let original_clip = hook.clip.map(|c| json!(c));
    let mut model = original.clone();
    let mut clip = original_clip.clone();
    let mut chain = vec![];
    for lora in stack {
        let id = allocate()?;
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
    entry["hasPromptGuide"] = json!(recipe.prompt_guide.is_some());
    put_prompt_style(&mut entry, recipe);
    for key in ["family", "sizes", "exposedControls"] {
        if entry.get(key).is_none() {
            entry[key] = V::Null;
        }
    }
    entry["socketNodes"] = socket_nodes(recipe);
    let found = sockets(recipe);
    let has = |key: &str| recipe.bindings.contains_key(key) || found.contains_key(key);
    let (up, can) = upscale::capabilities(recipe);
    entry["capabilities"] = json!({"hasImage":has("image")||recipe.ref_hook.is_some(),"hasMask":has("mask"),"hasPrompt":has("prompt"),"hasNegative":has("negativePrompt"),"hasSize":has("width")&&has("height"),"hasBatch":has("batchCount"),"hasSeed":has("seed"),"hasCheckpoint":has("checkpoint"),"hasSteps":has("steps"),"hasCfg":has("cfg"),"hasSampler":has("sampler"),"hasScheduler":has("scheduler"),"hasUpscale":up,"canModelUpscale":can,"hasLoraHook":recipe.lora_hook.is_some()|| (recipe.workflow.is_object() && detect(&recipe.workflow).is_ok())});
    entry["embeddedLoras"] = json!(names);
    entry["defaultLoras"] = recipe.defaults.get("loras").cloned().unwrap_or(json!([]));
    entry
}
