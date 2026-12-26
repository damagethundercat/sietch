use super::*;
use std::collections::BTreeSet;

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    server_checked: bool,
    missing_nodes: BTreeSet<String>,
    missing_models: BTreeSet<String>,
    invalid_links: Vec<String>,
    errors: Vec<String>,
    warnings: Vec<String>,
}

fn folders(class: &str, key: &str) -> Option<&'static [&'static str]> {
    match key {
        "ckpt_name" => Some(discovery::CHECKPOINTS),
        "unet_name" | "diffusion_model" => Some(discovery::UNETS),
        "vae_name" => Some(&["vae"]),
        "lora_name" => Some(&["loras"]),
        "model_name" if class.contains("Upscale") => Some(&["upscale_models"]),
        k if k.starts_with("clip_name") => Some(&["clip", "text_encoders"]),
        _ => None,
    }
}
fn compatible(from: &str, to: &str) -> bool {
    from.split(',').any(|a| {
        to.split(',')
            .any(|b| a.trim() == b.trim() || a == "*" || b == "*" || b == "COMBO")
    })
}

/// Whether ComfyUI would reject the node for lacking this required input.
fn is_missing(inputs: &V, key: &str, spec: &V) -> bool {
    let kind = spec[0].as_str().unwrap_or_default();
    let autogrow = kind.starts_with("COMFY_AUTOGROW");
    if autogrow || kind.starts_with("COMFY_DYNAMICGROUP") {
        // These arrive as `key.<slot>` entries, never under the bare key.
        let min = if !autogrow {
            &spec[1]["min"]
        } else if spec[1]["template"]["input"]["required"]
            .as_object()
            .is_some_and(|o| !o.is_empty())
        {
            &spec[1]["template"]["min"]
        } else {
            &V::Null
        };
        return min.as_u64().unwrap_or(0) > 0
            && !inputs.as_object().is_some_and(|o| {
                o.keys()
                    .any(|k| k.strip_prefix(key).is_some_and(|k| k.starts_with('.')))
            });
    }
    inputs[key].is_null()
}
fn range_error(spec: &V, value: &V) -> Option<String> {
    if !matches!(spec[0].as_str(), Some("INT" | "FLOAT")) {
        return None;
    }
    // ComfyUI also converts numeric strings before comparing.
    let number = value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())?;
    let (min, max) = (&spec[1]["min"], &spec[1]["max"]);
    if min.as_f64().is_some_and(|min| number < min) {
        Some(format!("{value} is below the minimum {min}"))
    } else if max.as_f64().is_some_and(|max| number > max) {
        Some(format!("{value} is above the maximum {max}"))
    } else {
        None
    }
}

pub(super) fn check_ref_hook(graph: &V, hook: &RefHook) -> Result<()> {
    ensure!(
        graph.get(&hook.model.0).is_some(),
        "Unknown refHook model node {}",
        hook.model.0
    );
    ensure!(
        !hook.class_type.trim().is_empty(),
        "Empty refHook classType"
    );
    ensure!(!hook.image_inputs.is_empty(), "Empty refHook imageInputs");
    for (alias, node) in &hook.extra_nodes {
        ensure!(
            field(node, "class_type").is_some()
                && (node["inputs"].is_null() || node["inputs"].is_object()),
            "Invalid refHook extra node {alias}"
        );
    }
    let helpers = hook
        .extra_nodes
        .values()
        .filter_map(|n| n["inputs"].as_object())
        .flat_map(|m| m.values());
    for value in hook.inputs.values().chain(helpers) {
        if let Some(alias) = extra_alias(value) {
            ensure!(
                hook.extra_nodes.contains_key(alias),
                "Unknown refHook extra node {alias}"
            );
        }
    }
    Ok(())
}

pub fn validate(c: &V, p: &V) -> Result<V> {
    let raw = match json_param(&p["recipe"]) {
        Ok(raw) => raw,
        Err(e) => {
            return Ok(
                json!({"ok":false,"serverChecked":false,"missingNodes":[],"missingModels":[],"invalidLinks":[],"errors":[e.to_string()],"warnings":[]}),
            )
        }
    };
    let graph = &raw["workflow"];
    let mut report = Report::default();
    if let Err(e) = validate_graph(graph) {
        report.errors.push(e.to_string());
    }
    let info = if p["checkServer"] == false {
        None
    } else {
        client::object_info(c)
    };
    report.server_checked = info.is_some();
    let dir = discovery::dir(c);
    if info.is_none() && p["checkServer"] != false {
        report
            .warnings
            .push("ComfyUI unavailable; server checks skipped".into());
    }
    let mut local = HashMap::new();
    let mut check_model = |class: &str, key: &str, name: &str| {
        let binding = &raw["bindings"]["checkpoint"];
        let custom_checkpoint = field(binding, "input") == Some(key)
            && field(binding, "node").is_some_and(|id| graph[id]["class_type"] == class);
        let Some(folders) = folders(class, key).or_else(|| {
            custom_checkpoint.then_some(&["checkpoints", "diffusion_models", "unet"][..])
        }) else {
            return;
        };
        let allowed = info
            .as_ref()
            .and_then(|i| client::options(i, class, key))
            .or_else(|| {
                let dir = dir.as_deref()?;
                if !folders.iter().any(|f| dir.join("models").join(f).is_dir()) {
                    return None;
                }
                Some(
                    local
                        .entry(folders)
                        .or_insert_with(|| discovery::model_names(Some(dir), folders))
                        .clone(),
                )
            });
        if allowed.is_some_and(|list| {
            !list
                .iter()
                .any(|s| s.replace('\\', "/") == name.replace('\\', "/"))
        }) {
            report.missing_models.insert(name.to_owned());
        }
    };
    let bound = |key: &str, id: &str, input: &str| {
        let b = &raw["bindings"][key];
        field(b, "node") == Some(id) && field(b, "input") == Some(input)
    };
    // Generation always overwrites these, so their saved values never run.
    let replaced = |id: &str, input: &str| {
        ["prompt", "seed", "batchCount"]
            .iter()
            .any(|key| bound(key, id, input))
    };
    // A saved default fills a bound input that is null in the graph.
    let filled = |id: &str, input: &str| {
        raw["defaults"]
            .as_object()
            .into_iter()
            .flatten()
            .any(|(key, v)| !v.is_null() && bound(key, id, input))
    };
    for (id, node) in graph.as_object().into_iter().flatten() {
        let Some(class) = field(node, "class_type") else {
            report.errors.push(format!("Missing class_type at {id}"));
            continue;
        };
        if info.as_ref().is_some_and(|i| i.get(class).is_none()) {
            report.missing_nodes.insert(class.into());
        }
        let schema = info.as_ref().map_or(&V::Null, |i| &i[class]);
        let inputs = &node["inputs"];
        for (key, spec) in schema["input"]["required"]
            .as_object()
            .into_iter()
            .flatten()
        {
            let supplied = inputs.get(key).is_some() && (replaced(id, key) || filled(id, key));
            if !supplied && is_missing(inputs, key, spec) {
                report
                    .errors
                    .push(format!("Missing required input {id}.{key} ({class})"));
            }
        }
        for (key, value) in node["inputs"].as_object().into_iter().flatten() {
            if let Some(name) = value.as_str() {
                check_model(class, key, name);
            }
            if !replaced(id, key) {
                if let Some(e) = range_error(client::input_spec(schema, key), value) {
                    report.errors.push(format!("{id}.{key} ({class}): {e}"));
                }
            }
            if !value.is_array() {
                continue;
            }
            let label = format!("{id}.{key} <- {value}");
            let Some(from) = source(value) else {
                report.invalid_links.push(label);
                continue;
            };
            if graph.get(from).is_none() || from == id {
                report.invalid_links.push(label);
                continue;
            }
            let Some(info) = &info else { continue };
            let Some(origin) = field(&graph[from], "class_type") else {
                continue;
            };
            let Some(outputs) = info[origin]["output"].as_array() else {
                continue;
            };
            let slot = value[1].as_u64().unwrap() as usize;
            let Some(output) = outputs.get(slot) else {
                report
                    .invalid_links
                    .push(format!("{label}: output slot out of bounds"));
                continue;
            };
            if let (Some(a), Some(b)) = (
                output.as_str(),
                client::input_spec(&info[class], key)[0].as_str(),
            ) {
                if !compatible(a, b) {
                    report.invalid_links.push(format!("{label}: {a} to {b}"));
                }
            }
        }
    }
    if !raw["bindings"].is_object() {
        report.errors.push("Expected bindings object".into())
    }
    for (key, b) in raw["bindings"].as_object().into_iter().flatten() {
        let id = field(b, "node").unwrap_or_default();
        let input = field(b, "input").unwrap_or_default();
        let class = field(&graph[id], "class_type").unwrap_or_default();
        if id.is_empty() || input.is_empty() || graph[id]["inputs"].get(input).is_none() {
            report
                .errors
                .push(format!("Invalid binding {key}: {id}.{input}"));
        }
        if let Some(name) = field(&raw["defaults"], key) {
            check_model(class, input, name);
        }
        if let Some(info) = info.as_ref().filter(|_| !replaced(id, input)) {
            let spec = client::input_spec(&info[class], input);
            if let Some(e) = range_error(spec, &raw["defaults"][key]) {
                report
                    .errors
                    .push(format!("defaults.{key} for {id}.{input} ({class}): {e}"));
            }
        }
    }
    if let Some(name) = field(&raw["defaults"], "upscaleModel") {
        check_model("UpscaleModelLoader", "model_name", name);
    }
    for lora in raw["defaults"]["loras"].as_array().into_iter().flatten() {
        if let Some(name) = field(lora, "name") {
            check_model("LoraLoader", "lora_name", name);
        }
    }
    for control in raw["exposedControls"].as_array().into_iter().flatten() {
        let key = field(control, "id").unwrap_or_default();
        if key.is_empty()
            || (raw["bindings"].get(key).is_none() && raw["refHook"]["paramMap"].get(key).is_none())
        {
            report.errors.push(format!("Unbound control {key}"));
        }
        if !matches!(field(control, "type"), Some("range" | "toggle" | "select")) {
            report
                .errors
                .push(format!("Invalid control type for {key}"));
        }
    }
    if let Some(style) = field(&raw, "promptStyle") {
        if !matches!(style, "tags" | "natural") {
            report.errors.push("Invalid promptStyle".into())
        }
    }
    match serde_json::from_value::<Recipe>(raw) {
        Err(e) => report.errors.push(e.to_string()),
        Ok(r) => {
            if r.name.trim().is_empty() || !matches!(r.media_kind.as_str(), "image" | "video") {
                report
                    .errors
                    .push("Invalid recipe name or mediaKind".into());
            }
            if r.output_hook.is_some() {
                if let Err(e) = upscale::edges(&r, &r.workflow) {
                    report.errors.push(e.to_string());
                }
            }
            if let Some(hook) = &r.ref_hook {
                if let Err(e) = check_ref_hook(&r.workflow, hook) {
                    report.errors.push(e.to_string());
                }
                if let Some(info) = &info {
                    let helpers = hook
                        .extra_nodes
                        .values()
                        .filter_map(|node| field(node, "class_type"));
                    for class in std::iter::once(hook.class_type.as_str()).chain(helpers) {
                        if info.get(class).is_none() {
                            report.missing_nodes.insert(class.into());
                        }
                    }
                }
            }
            if let Some(hook) = r.lora_hook {
                for (id, slot) in std::iter::once(hook.model).chain(hook.clip) {
                    let class = field(&r.workflow[&id], "class_type");
                    if class.is_none()
                        || info
                            .as_ref()
                            .and_then(|i| i[class?]["output"].as_array())
                            .is_some_and(|a| slot as usize >= a.len())
                    {
                        report
                            .invalid_links
                            .push(format!("Invalid loraHook {id}[{slot}]"));
                    }
                }
            }
        }
    }
    let ok = report.errors.is_empty()
        && report.invalid_links.is_empty()
        && report.missing_models.is_empty()
        && report.missing_nodes.is_empty();
    let mut out = json!(report);
    out["ok"] = json!(ok);
    Ok(out)
}
