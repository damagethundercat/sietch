use super::*;
use base64::Engine;
use io::Read;
const MAX: usize = 16 * 1024 * 1024;
const MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

fn split(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let i = data.iter().position(|b| *b == 0)?;
    Some((&data[..i], &data[i + 1..]))
}
fn png(mut data: &[u8]) -> Result<V> {
    data = &data[MAGIC.len()..];
    let mut ui = None;
    let mut compressed = false;
    while data.len() >= 12 {
        let len = u32::from_be_bytes(data[..4].try_into()?) as usize;
        let kind = &data[4..8];
        let body = data.get(8..8 + len).context("Truncated PNG chunk")?;
        data = data.get(12 + len..).context("Truncated PNG")?;
        if kind == b"IEND" {
            break;
        }
        if !matches!(kind, b"tEXt" | b"iTXt" | b"zTXt") {
            continue;
        }
        let Some((key, text)) = split(body) else {
            continue;
        };
        if !matches!(key, b"prompt" | b"workflow") {
            continue;
        }
        if kind == b"zTXt" || (kind == b"iTXt" && text.first() != Some(&0)) {
            compressed = true;
            continue;
        }
        let text = if kind == b"iTXt" {
            text.get(2..)
                .and_then(split)
                .and_then(|(_, s)| split(s))
                .context("Invalid iTXt")?
                .1
        } else {
            text
        };
        if let Ok(graph) = serde_json::from_slice::<V>(text) {
            if key == b"prompt" && validate_graph(&graph).is_ok() {
                return Ok(graph);
            }
            if key == b"workflow" {
                ui = Some(graph)
            }
        }
    }
    ui.context(if compressed {
        "Compressed PNG metadata is unsupported; export API JSON"
    } else {
        "No ComfyUI workflow in PNG"
    })
}

pub fn import(c: &V, p: &V) -> Result<V> {
    let data = if let Some(s) = field(p, "base64Png") {
        let s = s.strip_prefix("data:image/png;base64,").unwrap_or(s);
        ensure!(s.len() <= MAX.div_ceil(3) * 4, "PNG exceeds 16 MiB");
        let bytes = base64::engine::general_purpose::STANDARD.decode(s)?;
        ensure!(bytes.starts_with(MAGIC), "Invalid PNG");
        bytes
    } else if let Some(s) = field(p, "content") {
        ensure!(s.len() <= MAX, "Workflow exceeds 16 MiB");
        s.as_bytes().to_vec()
    } else {
        let mut bytes = vec![];
        fs::File::open(field(p, "path").context("Missing workflow input")?)?
            .take(MAX as u64 + 1)
            .read_to_end(&mut bytes)?;
        bytes
    };
    ensure!(data.len() <= MAX, "Workflow exceeds 16 MiB");
    let raw: V = if data.starts_with(MAGIC) {
        png(&data)?
    } else {
        serde_json::from_slice(&data)?
    };
    let graph = raw
        .get("prompt")
        .filter(|g| validate_graph(g).is_ok())
        .or_else(|| raw.get("workflow").filter(|g| g["class_type"].is_null()))
        .unwrap_or(&raw);
    if let Some(nodes) = graph["nodes"].as_array() {
        let active:Vec<_>=nodes.iter().filter(|n|n["mode"].as_i64().unwrap_or(0)==0).map(|n|json!({"id":n["id"],"type":n["type"],"widgets_values":n["widgets_values"],"inputs":n["inputs"]})).collect();
        return Ok(
            json!({"format":"ui","nodes":active,"links":graph["links"],"message":"UI-format workflow, not runnable as is. Run it once in ComfyUI and call import_last_run, or convert these nodes to an API graph and import that."}),
        );
    }
    suggest(c, graph, field(p, "filename").or_else(|| field(p, "path")))
}

fn bindings(graph: &V) -> V {
    let mut bindings = json!({});
    let nodes = graph.as_object().unwrap();
    for (id, n) in nodes {
        let inputs = &n["inputs"];
        for (key, input) in [
            ("checkpoint", "ckpt_name"),
            ("checkpoint", "unet_name"),
            ("checkpoint", "diffusion_model"),
            ("steps", "steps"),
            ("cfg", "cfg"),
            ("sampler", "sampler_name"),
            ("scheduler", "scheduler"),
            ("seed", "seed"),
            ("seed", "noise_seed"),
            ("width", "width"),
            ("height", "height"),
            ("batchCount", "batch_size"),
            ("prompt", "prompt"),
            ("negativePrompt", "negative_prompt"),
        ] {
            if bindings[key].is_null() && (inputs[input].is_string() || inputs[input].is_number()) {
                bindings[key] = json!({"node":id,"input":input});
            }
        }
        for (key, input) in [("prompt", "positive"), ("negativePrompt", "negative")] {
            if let Some(from) = source(&inputs[input]) {
                if graph[from]["inputs"]["text"].is_string() {
                    bindings[key] = json!({"node":from,"input":"text"});
                }
            }
        }
    }
    for (id, n) in nodes {
        if n["inputs"]["text"].is_string()
            && !["prompt", "negativePrompt"]
                .iter()
                .any(|k| bindings[k]["node"] == *id)
        {
            let key = if bindings["prompt"].is_null() {
                "prompt"
            } else {
                "negativePrompt"
            };
            if bindings[key].is_null() {
                bindings[key] = json!({"node":id,"input":"text"});
            }
        }
    }
    bindings
}

fn suggest(c: &V, graph: &V, filename: Option<&str>) -> Result<V> {
    validate_graph(graph)?;
    let bindings = bindings(graph);
    let checkpoint = &bindings["checkpoint"];
    let model = field(
        &graph[field(checkpoint, "node").unwrap_or_default()]["inputs"],
        field(checkpoint, "input").unwrap_or_default(),
    );
    let name = filename
        .or(model)
        .and_then(|s| s.rsplit(['/', '\\']).next())
        .and_then(|s| Path::new(s).file_stem()?.to_str())
        .unwrap_or("Workflow");
    let hook = detect(graph).ok();
    let recipe = json!({"name":name,"mediaKind":"image","workflow":graph,"bindings":bindings,"loraHook":hook});
    let validation = validate(c, &json!({"recipe":recipe}))?;
    Ok(
        json!({"format":"api","workflow":graph,"suggestedName":name,"suggestedBindings":bindings,"suggestedLoraHook":hook,"validation":validation}),
    )
}

pub fn last_run(c: &V) -> Result<V> {
    let history: V = serde_json::from_reader(io::BufReader::new(
        server::request("GET", server::base(c), "history?max_items=20", 5000)
            .call()
            .context("ComfyUI server is not running")?
            .into_reader()
            .take(64 * 1024 * 1024),
    ))?;
    let (id, entry) = history
        .as_object()
        .context("Invalid history")?
        .iter()
        .filter(|(_, e)| {
            e["prompt"][3]["sietch"] != true && validate_graph(&e["prompt"][2]).is_ok()
        })
        .max_by(|(_, a), (_, b)| {
            let rank = |e: &V| {
                e["prompt"][3]["create_time"]
                    .as_f64()
                    .or_else(|| e["status"]["messages"][0][1]["timestamp"].as_f64())
                    .or_else(|| e["prompt"][0].as_f64())
                    .unwrap_or_default()
            };
            rank(a).total_cmp(&rank(b))
        })
        .context("No recent non-Sietch API workflow found")?;
    let mut result = suggest(c, &entry["prompt"][2], None)?;
    result["promptId"] = json!(id);
    Ok(result)
}

pub fn starter(c: &V, p: &V) -> Result<V> {
    let checkpoint = field(p, "checkpoint")
        .map(str::to_owned)
        .or_else(|| {
            client::object_info(c).and_then(|i| {
                client::options(&i, "CheckpointLoaderSimple", "ckpt_name")?
                    .into_iter()
                    .next()
            })
        })
        .or_else(|| {
            discovery::model_names(discovery::dir(c).as_deref(), discovery::CHECKPOINTS)
                .into_iter()
                .find(|name| discovery::is_lora(Path::new(name)))
        })
        .context("No checkpoint found in models/checkpoints")?;
    let graph = json!({
    "1":{"class_type":"CheckpointLoaderSimple","inputs":{"ckpt_name":checkpoint}},
    "2":{"class_type":"CLIPTextEncode","inputs":{"clip":["1",1],"text":""}},
    "3":{"class_type":"CLIPTextEncode","inputs":{"clip":["1",1],"text":""}},
    "4":{"class_type":"EmptyLatentImage","inputs":{"width":512,"height":512,"batch_size":1}},
    "5":{"class_type":"KSampler","inputs":{"model":["1",0],"positive":["2",0],"negative":["3",0],"latent_image":["4",0],"seed":0,"steps":20,"cfg":7.0,"sampler_name":"euler","scheduler":"normal","denoise":1.0}},
    "6":{"class_type":"VAEDecode","inputs":{"samples":["5",0],"vae":["1",2]}},
    "7":{"class_type":"SaveImage","inputs":{"images":["6",0],"filename_prefix":"Sietch"}}
    });
    let recipe = json!({"name":field(p,"name").unwrap_or("Starter"),"mediaKind":"image","workflow":graph,"bindings":bindings(&graph),"loraHook":detect(&graph)?,"defaults":{"loras":[]}});
    action(&store_path(c), "create_starter_recipe", &recipe)
}
