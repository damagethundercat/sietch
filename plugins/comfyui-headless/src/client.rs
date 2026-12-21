use super::*;
use recipes::LoraSpec;
use server::request;
use std::{
    net::TcpStream,
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket};
use url::Url;

fn response(res: Result<ureq::Response, ureq::Error>) -> Result<V> {
    match res {
        Ok(r) => Ok(serde_json::from_reader(r.into_reader())?),
        Err(ureq::Error::Status(code, r)) => {
            bail!("ComfyUI {code}: {}", r.into_string().unwrap_or_default())
        }
        Err(e) => Err(e.into()),
    }
}
fn upload(base: &str, r: &Reference) -> Result<String> {
    let ext = Path::new(&r.path)
        .extension()
        .and_then(|e| e.to_str())
        .context("Missing reference extension")?;
    ensure!(
        ext.chars().all(|c| c.is_ascii_alphanumeric()),
        "Invalid extension"
    );
    let boundary = format!("sietch{:x}", rand::random::<u128>());
    let filename = format!("{boundary}.{ext}");
    let mime = mime_guess::from_ext(ext).first_or_octet_stream();
    let mut form=format!("--{boundary}\r\nContent-Disposition: form-data; name=\"overwrite\"\r\n\r\ntrue\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n").into_bytes();
    io::copy(&mut fs::File::open(&r.path)?, &mut form)?;
    write!(form, "\r\n--{boundary}--\r\n")?;
    let v = response(
        request("POST", base, "upload/image", 60000)
            .set(
                "Content-Type",
                &format!("multipart/form-data; boundary={boundary}"),
            )
            .send_bytes(&form),
    )?;
    let name = field(&v, "name").context("No upload name")?;
    Ok(field(&v, "subfolder").map_or_else(|| name.into(), |s| format!("{s}/{name}")))
}
fn socket(base: &str, id: &str) -> Option<WebSocket<TcpStream>> {
    let mut url = Url::parse(&format!("{base}/ws")).ok()?;
    url.set_scheme("ws").ok()?;
    url.query_pairs_mut().append_pair("clientId", id);
    let stream = url
        .socket_addrs(|| Some(80))
        .ok()?
        .into_iter()
        .find_map(|addr| TcpStream::connect_timeout(&addr, Duration::from_millis(500)).ok())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(1)))
        .ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    let (ws, _) = tungstenite::client(url.as_str(), stream).ok()?;
    ws.get_ref()
        .set_read_timeout(Some(Duration::from_millis(100)))
        .ok()?;
    Some(ws)
}
fn event(r: &Request, id: &str, msg: Message, step: &mut usize) -> Result<bool> {
    match msg {
        Message::Text(s) => {
            let v: V = serde_json::from_str(&s)?;
            let d = &v["data"];
            if field(d, "prompt_id").is_some_and(|p| p != id) {
                return Ok(false);
            }
            match field(&v, "type") {
                Some("progress") => {
                    if let (Some(n), Some(max)) = (d["value"].as_f64(), d["max"].as_f64()) {
                        if max > 0. {
                            progress(
                                &r.job_id,
                                "sampling",
                                Some((n * 100. / max).clamp(0., 100.)),
                                "",
                                None,
                            )
                        }
                    }
                }
                Some("executing") => {
                    if let Some(node) = field(d, "node") {
                        progress(&r.job_id, "executing", None, node, None)
                    } else if d.get("node") == Some(&V::Null) && d["prompt_id"] == id {
                        return Ok(true);
                    }
                }
                Some("execution_error" | "execution_interrupted") => bail!("ComfyUI: {d}"),
                _ => {}
            }
        }
        Message::Binary(b) if b.len() > 8 && b[..4] == 1u32.to_be_bytes() => {
            let ext = match b[4..8] {
                [0, 0, 0, 1] => "jpg",
                [0, 0, 0, 2] => "png",
                _ => return Ok(false),
            };
            *step += 1;
            let path = r
                .output_dir
                .join("previews")
                .join(format!("preview_step{step:03}.{ext}"));
            recipes::write_atomic(&path, &b[8..])?;
            progress(&r.job_id, "preview", None, "", Some(&path))
        }
        _ => {}
    }
    Ok(false)
}
fn check_cancel(base: &str, id: &str, cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::SeqCst) {
        let _ = request("POST", base, "interrupt", 2000).send_json(json!({"prompt_id":id}));
        let _ = request("POST", base, "queue", 2000).send_json(json!({"delete":[id]}));
        bail!("Cancelled")
    }
    Ok(())
}
fn wait(
    r: &Request,
    id: &str,
    mut ws: Option<WebSocket<TcpStream>>,
    cancel: &AtomicBool,
) -> Result<V> {
    let base = server::base(&r.config);
    let mut next = Instant::now() + Duration::from_secs(1);
    let mut step = 0;
    loop {
        check_cancel(base, id, cancel)?;
        if let Some(s) = &mut ws {
            match s.read() {
                Ok(Message::Close(_)) => {
                    ws = None;
                    next = Instant::now()
                }
                Ok(m) => {
                    if event(r, id, m, &mut step)? {
                        ws = None;
                        next = Instant::now()
                    }
                }
                Err(tungstenite::Error::Io(e))
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) => {}
                Err(_) => {
                    ws = None;
                    next = Instant::now()
                }
            }
        } else {
            thread::sleep(Duration::from_millis(100))
        }
        if Instant::now() >= next {
            let mut h = response(request("GET", base, &format!("history/{id}"), 3000).call())?;
            if let Some(record) = h.get_mut(id) {
                ensure!(
                    record["status"]["status_str"] != "error",
                    "ComfyUI: {}",
                    record["status"]
                );
                if record["outputs"].is_object() {
                    return Ok(record["outputs"].take());
                }
            }
            next = Instant::now() + Duration::from_millis(if ws.is_some() { 2000 } else { 500 });
        }
    }
}

pub(super) fn output_candidates(outputs: &V) -> Result<Vec<&V>> {
    let mut saved = Vec::new();
    let mut previews = Vec::new();
    for node in outputs.as_object().context("Missing outputs")?.values() {
        for key in ["images", "gifs", "videos"] {
            for file in node[key].as_array().into_iter().flatten() {
                match field(file, "type").unwrap_or("output") {
                    "output" => saved.push(file),
                    "temp" => previews.push(file),
                    _ => {}
                }
            }
        }
    }
    Ok(if saved.is_empty() { previews } else { saved })
}

fn download(r: &Request, id: &str, outputs: V, cancel: &AtomicBool) -> Result<Vec<PathBuf>> {
    let mut paths = vec![];
    let base = server::base(&r.config);
    for file in output_candidates(&outputs)? {
        check_cancel(base, id, cancel)?;
        let filename = field(file, "filename").context("Missing filename")?;
        let ext = Path::new(filename)
            .extension()
            .and_then(|s| s.to_str())
            .filter(|s| s.len() <= 12 && s.chars().all(|c| c.is_ascii_alphanumeric()))
            .context("Invalid output extension")?;
        let res = request("GET", base, "view", 120000)
            .query("filename", filename)
            .query("subfolder", field(file, "subfolder").unwrap_or(""))
            .query("type", field(file, "type").unwrap_or("output"))
            .call()?;
        let path = r
            .output_dir
            .join(format!("output_{:03}.{ext}", paths.len() + 1));
        let mut out = fs::File::create_new(&path)?;
        io::copy(&mut res.into_reader(), &mut out)?;
        paths.push(path);
    }
    check_cancel(base, id, cancel)?;
    ensure!(!paths.is_empty(), "No ComfyUI outputs");
    Ok(paths)
}
pub fn generate(r: Request, cancel: &AtomicBool) -> Result<V> {
    ensure!(r.generator_id == "workflow", "Unknown generator");
    let store = recipes::load(&recipes::store_path(&r.config))?;
    let name = field(&r.params, "recipe")
        .or(store.default.as_deref())
        .context("Save a recipe first")?;
    let recipe = store.recipes.get(name).context("Unknown recipe")?;
    let mut seed = r
        .params
        .get("seed")
        .or(recipe.defaults.get("seed"))
        .and_then(V::as_i64)
        .unwrap_or(-1);
    if seed < 0 {
        seed = rand::random_range(0..=9_007_199_254_740_991)
    }
    let base = server::base(&r.config);
    progress(&r.job_id, "preparing", None, "생성 준비 중…", None);
    server::ready(&r.config, cancel, Some(&r.job_id))?;
    fs::create_dir_all(&r.output_dir)?;
    let mut refs = json!({});
    for reference in &r.references {
        ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
        let kind = if reference.mask_for_id.is_some() {
            "mask"
        } else {
            &reference.media_kind
        };
        let mut key = kind.to_owned();
        let mut n = 1;
        while refs.get(&key).is_some() {
            n += 1;
            key = format!("{kind}{n}")
        }
        refs[key] = json!(upload(base, reference)?)
    }
    let (graph, injected) = recipes::apply_bindings(recipe, &r.prompt, &r.params, &refs, seed)?;
    let ws = socket(base, &r.job_id);
    ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
    let submitted = response(
        request("POST", base, "prompt", 30000)
            .send_json(json!({"prompt":graph,"client_id":r.job_id})),
    )?;
    let id = field(&submitted, "prompt_id").context("Missing prompt_id")?;
    ensure!(
        id.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
        "Invalid prompt ID"
    );
    let outputs = wait(&r, id, ws, cancel)?;
    let paths = download(&r, id, outputs, cancel)?;
    let mime = mime_guess::from_path(&paths[0]).first_or_octet_stream();
    let mut result = json!({"jobId":r.job_id,"path":paths[0],"mediaKind":recipe.media_kind,"mimeType":mime.essence_str(),"label":name,"summary":format!("{name} · {} outputs",paths.len()),"method":"Local · ComfyUI","seed":seed,"metadata":{"recipe":name,"promptId":id,"outputCount":paths.len()}});
    result["model"] = json!(format!("comfyui-headless:workflow ({name})"));
    for (key, value) in extract_provenance(&graph, &injected).as_object().unwrap() {
        if matches!(key.as_str(), "scheduler" | "sampler") {
            result["metadata"][key] = value.clone()
        } else {
            result[key] = value.clone()
        }
    }
    if paths.len() > 1 {
        result["extraPaths"] = json!(paths[1..])
    }
    progress(&r.job_id, "seed", None, &seed.to_string(), None);
    Ok(result)
}

pub(super) fn extract_provenance(graph: &V, injected_loras: &[LoraSpec]) -> V {
    let mut out = json!({});
    let mut loras = vec![];
    let mut add = |l: LoraSpec| {
        if !loras.contains(&l) {
            loras.push(l)
        }
    };
    injected_loras.iter().cloned().for_each(&mut add);
    for node in graph.as_object().into_iter().flat_map(|m| m.values()) {
        let inputs = &node["inputs"];
        if out.get("checkpoint").is_none() {
            if let Some(name) = ["unet_name", "ckpt_name", "diffusion_model"]
                .iter()
                .find_map(|k| field(inputs, k))
            {
                out["checkpoint"] = json!(name);
            }
        }
        if matches!(
            field(node, "class_type"),
            Some("LoraLoader" | "LoraLoaderModelOnly")
        ) {
            if let (Some(name), Some(strength)) = (
                field(inputs, "lora_name"),
                inputs["strength_model"].as_f64(),
            ) {
                add(LoraSpec {
                    name: name.into(),
                    strength,
                });
            }
        }
        if inputs.get("sampler_name").is_some()
            || (inputs.get("cfg").is_some() && inputs.get("steps").is_some())
        {
            for (key, value) in [
                ("steps", inputs["steps"].as_u64().map(V::from)),
                ("cfg", inputs["cfg"].as_f64().map(V::from)),
                ("sampler", field(inputs, "sampler_name").map(V::from)),
                ("scheduler", field(inputs, "scheduler").map(V::from)),
            ] {
                if let Some(v) = value {
                    out.as_object_mut().unwrap().entry(key).or_insert(v);
                }
            }
        }
    }
    out["loras"] = json!(loras);
    out
}
