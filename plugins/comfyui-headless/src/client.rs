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
pub(super) fn format_comfy_error(payload: &V) -> String {
    eprintln!("ComfyUI execution error: {payload}");
    let d = payload["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .find(|m| m[0] == "execution_error" || m[0] == "execution_interrupted")
        .map_or(payload, |m| &m[1]);
    let mut summary = String::from("ComfyUI");
    if let Some(node) = field(d, "node_type") {
        summary.push(' ');
        summary.push_str(node);
    }
    if let Some(id) = field(d, "node_id")
        .map(str::to_owned)
        .or_else(|| d["node_id"].as_u64().map(|n| n.to_string()))
    {
        summary.push_str(&format!("(#{id})"));
    }
    let details = [field(d, "exception_type"), field(d, "exception_message")]
        .into_iter()
        .flatten()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(": ");
    summary.push_str(": ");
    summary.push_str(if details.is_empty() {
        "Execution failed"
    } else {
        &details
    });
    let mut line = summary.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((end, _)) = line.char_indices().nth(279) {
        if line[end..].chars().nth(1).is_some() {
            line.truncate(end);
            line.push('…');
        }
    }
    line
}

type Phase = (&'static str, &'static str);
const SAMPLING: Phase = ("sampling", "샘플링 중…");

pub(super) fn node_phase(class: &str) -> Phase {
    let class = class.to_ascii_lowercase();
    let has = |part| class.contains(part);
    if has("textencode") {
        ("encoding", "프롬프트 처리 중…")
    } else if has("loader") {
        ("loading", "모델 불러오는 중…")
    } else if has("upscale")
        || has("imagescale")
        || has("resshift")
        || (has("pid") && has("decode"))
    {
        ("upscaling", "업스케일 중…")
    } else if has("vaedecode") {
        ("decoding", "디코딩 중…")
    } else if has("saveimage") {
        ("saving", "저장 중…")
    } else if has("sampler") {
        SAMPLING
    } else if has("unet") || has("checkpoint") || has("clip") || has("vae") {
        ("loading", "모델 불러오는 중…")
    } else {
        ("executing", "생성 중…")
    }
}

struct BatchProgress {
    phase: Phase,
    index: u64,
    count: u64,
    preview_step: usize,
}

impl BatchProgress {
    fn report(
        &self,
        r: &Request,
        stage: &str,
        pct: Option<f64>,
        message: &str,
        preview: Option<&Path>,
    ) {
        let percent = pct.map(|p| (self.index as f64 + p / 100.) / self.count as f64 * 100.);
        let label;
        let message = if self.count > 1 {
            let detail = if message.is_empty() { stage } else { message };
            label = format!("[{}/{}] {detail}", self.index + 1, self.count);
            &label
        } else {
            message
        };
        progress(&r.job_id, stage, percent, message, preview)
    }
}

/// Splits a binary preview frame into its file extension and image bytes.
/// Type 1 is `type, format, image`. Type 4 is `type, length, JSON, image`.
pub(super) fn preview_frame<'a>(b: &'a [u8], prompt_id: &str) -> Option<(&'static str, &'a [u8])> {
    let (head, rest) = b.split_at_checked(8)?;
    let word = u32::from_be_bytes(head[4..].try_into().ok()?);
    let (ext, image) = match head[..4] {
        [0, 0, 0, 1] => match word {
            1 => ("jpg", rest),
            2 => ("png", rest),
            _ => return None,
        },
        [0, 0, 0, 4] => {
            let (meta, image) = rest.split_at_checked(word as usize)?;
            let meta: V = serde_json::from_slice(meta).ok()?;
            if field(&meta, "prompt_id").is_some_and(|id| id != prompt_id) {
                return None;
            }
            match field(&meta, "image_type")? {
                "image/jpeg" => ("jpg", image),
                "image/png" => ("png", image),
                _ => return None,
            }
        }
        _ => return None,
    };
    (!image.is_empty()).then_some((ext, image))
}

fn event(
    r: &Request,
    id: &str,
    msg: Message,
    graph: &V,
    batch: &mut BatchProgress,
) -> Result<bool> {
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
                            batch.report(
                                r,
                                batch.phase.0,
                                Some((n * 100. / max).clamp(0., 100.)),
                                batch.phase.1,
                                None,
                            )
                        }
                    }
                }
                Some("executing") => {
                    if let Some(node) = field(d, "node") {
                        let phase =
                            node_phase(field(&graph[node], "class_type").unwrap_or_default());
                        batch.phase = phase;
                        batch.report(r, phase.0, None, phase.1, None)
                    } else if d.get("node") == Some(&V::Null) && d["prompt_id"] == id {
                        return Ok(true);
                    }
                }
                Some("execution_error" | "execution_interrupted") => {
                    bail!("{}", format_comfy_error(d))
                }
                _ => {}
            }
        }
        Message::Binary(b) => {
            let Some((ext, image)) = preview_frame(&b, id) else {
                return Ok(false);
            };
            batch.preview_step += 1;
            let step = batch.preview_step;
            let path = r
                .output_dir
                .join("previews")
                .join(format!("preview_step{step:03}.{ext}"));
            recipes::write_atomic(&path, image)?;
            batch.report(r, "preview", None, "", Some(&path))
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
    graph: &V,
    mut ws: Option<WebSocket<TcpStream>>,
    batch: &mut BatchProgress,
    cancel: &AtomicBool,
) -> Result<V> {
    let base = server::base(&r.config);
    let mut next = Instant::now() + Duration::from_secs(1);
    loop {
        check_cancel(base, id, cancel)?;
        if let Some(s) = &mut ws {
            match s.read() {
                Ok(Message::Close(_)) => {
                    ws = None;
                    next = Instant::now()
                }
                Ok(m) => {
                    if event(r, id, m, graph, batch)? {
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
                    "{}",
                    format_comfy_error(&record["status"])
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

fn download(
    r: &Request,
    id: &str,
    outputs: V,
    cancel: &AtomicBool,
    paths: &mut Vec<PathBuf>,
) -> Result<()> {
    let start = paths.len();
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
    ensure!(paths.len() > start, "No ComfyUI outputs");
    Ok(())
}
pub fn generate(r: Request, cancel: &AtomicBool) -> Result<V> {
    ensure!(r.generator_id == "workflow", "Unknown generator");
    let store = recipes::load(&recipes::store_path(&r.config))?;
    let recipe = store.resolve(&r.params, &r.output_dir)?;
    let name = &recipe.name;
    let batch_count = r
        .params
        .get("batchCount")
        .or(recipe.defaults.get("batchCount"))
        .and_then(V::as_u64)
        .unwrap_or(1);
    ensure!((1..=8).contains(&batch_count), "Invalid batchCount");
    let mut params = r.params.clone();
    ensure!(params.is_null() || params.is_object(), "Invalid params");
    params["batchCount"] = json!(1);
    const SEED_RANGE: i64 = 1 << 53;
    let mut seed = r
        .params
        .get("seed")
        .or(recipe.defaults.get("seed"))
        .and_then(V::as_i64)
        .unwrap_or(-1);
    if seed < 0 {
        seed = rand::random_range(0..SEED_RANGE)
    } else {
        seed %= SEED_RANGE;
    }
    let base = server::base(&r.config);
    progress(&r.job_id, "preparing", None, "엔진 준비 중…", None);
    let stats = server::ready(&r.config, cancel, Some(&r.job_id))?;
    let preview = server::preview_method(&stats);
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
    let mut paths = Vec::new();
    let mut provenance = V::Null;
    let mut metadata = V::Null;
    let mut first_id = String::new();
    let mut batch = BatchProgress {
        index: 0,
        count: batch_count,
        phase: SAMPLING,
        preview_step: 0,
    };
    for idx in 0..batch_count {
        ensure!(!cancel.load(Ordering::SeqCst), "Cancelled");
        batch.index = idx;
        let iter_seed = seed.saturating_add(idx as i64) % SEED_RANGE;
        batch.phase = SAMPLING;
        let (graph, injected, settings) =
            recipes::prepare_run(recipe, &r.prompt, &params, &refs, iter_seed)?;
        if idx == 0 {
            metadata = settings;
            provenance = extract_provenance(&graph, &injected);
        }
        if batch_count > 1 {
            batch.report(&r, "executing", Some(0.), "생성 중…", None);
        }
        let ws = socket(base, &r.job_id);
        ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
        let submitted =
            response(request("POST", base, "prompt", 30000).send_json(
                json!({"prompt":graph,"client_id":r.job_id,"extra_data":{"sietch":true,"preview_method":preview}}),
            ))?;
        let id = field(&submitted, "prompt_id").context("Missing prompt_id")?;
        ensure!(
            id.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            "Invalid prompt ID"
        );
        if idx == 0 {
            first_id = id.to_owned();
        }
        let outputs = wait(&r, id, &graph, ws, &mut batch, cancel)?;
        download(&r, id, outputs, cancel, &mut paths)?;
        if batch_count > 1 {
            batch.report(&r, "executing", Some(100.), "생성 중…", None);
        }
    }
    let mime = mime_guess::from_path(&paths[0]).first_or_octet_stream();
    metadata["panelId"] = json!("studio");
    metadata["pluginId"] = json!("comfyui-headless");
    metadata["promptId"] = json!(first_id);
    metadata["outputCount"] = json!(paths.len());
    let mut result = json!({"jobId":r.job_id,"path":paths[0],"mediaKind":recipe.media_kind,"mimeType":mime.essence_str(),"label":name,"summary":format!("{name} · {} outputs",paths.len()),"method":"Local · ComfyUI","seed":seed,"metadata":metadata});
    result["model"] = json!(format!("comfyui-headless:workflow ({name})"));
    for (key, value) in provenance.as_object().unwrap() {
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

pub fn options(info: &V, node: &str, key: &str) -> Option<Vec<String>> {
    let spec = input_spec(&info[node], key);
    let list = if spec[0] == "COMBO" {
        &spec[1]["options"]
    } else {
        &spec[0]
    };
    let values = list
        .as_array()?
        .iter()
        .filter_map(V::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect::<Vec<_>>();
    Some(values)
}

pub fn input_spec<'a>(node: &'a V, key: &str) -> &'a V {
    node["input"]["required"]
        .get(key)
        .unwrap_or(&node["input"]["optional"][key])
}
pub fn fallback() -> V {
    json!({
        "samplers":["euler","euler_ancestral","heun","heunpp2","dpm_2","dpm_2_ancestral","lms","dpm_fast","dpm_adaptive","dpmpp_2s_ancestral","dpmpp_sde","dpmpp_sde_gpu","dpmpp_2m","dpmpp_2m_sde","dpmpp_2m_sde_gpu","dpmpp_3m_sde","dpmpp_3m_sde_gpu","ddpm","lcm","res_multistep","res_multistep_ancestral","gradient_estimation","er_sde","ddim","uni_pc","uni_pc_bh2"],
        "schedulers":["normal","karras","exponential","sgm_uniform","simple","ddim_uniform","beta","linear_quadratic","kl_optimal"],"source":"fallback"
    })
}
pub fn sampling_options(base: &str) -> V {
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(String, Instant, V)>> = Mutex::new(None);
    if !server::reachable(base) {
        return fallback();
    }
    if let Some((url, time, result)) = &*CACHE.lock().unwrap() {
        if url == base && time.elapsed() < Duration::from_secs(60) {
            return result.clone();
        }
    }
    let start = Instant::now();
    let fetch = |node: &str| -> Option<V> {
        let ms = 3000u64.checked_sub(start.elapsed().as_millis() as u64)?;
        request("GET", base, &format!("object_info/{node}"), ms.max(1))
            .call()
            .ok()?
            .into_json()
            .ok()
    };
    let info = fetch("KSampler").unwrap_or_default();
    let get =
        |key, node| options(&info, "KSampler", key).or_else(|| options(&fetch(node)?, node, key));
    let (Some(samplers), Some(schedulers)) = (
        get("sampler_name", "KSamplerSelect"),
        get("scheduler", "BasicScheduler"),
    ) else {
        return fallback();
    };
    let result = json!({"samplers":samplers,"schedulers":schedulers,"source":"live"});
    *CACHE.lock().unwrap() = Some((base.to_owned(), Instant::now(), result.clone()));
    result
}

pub fn object_info(c: &V) -> Option<V> {
    use io::Read;
    // Installs with many custom nodes answer with 15 MB or more.
    let response = request("GET", server::base(c), "object_info", 15000)
        .call()
        .ok()?;
    let data: V = serde_json::from_reader(io::BufReader::new(
        response.into_reader().take(64 * 1024 * 1024),
    ))
    .ok()?;
    data.is_object().then_some(data)
}
