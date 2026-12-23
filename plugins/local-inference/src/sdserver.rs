use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{
    io::Read,
    net::TcpListener,
    process::{Child, Stdio},
    sync::atomic::AtomicUsize,
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_millis(150);
pub static MANAGER: SdServerManager = SdServerManager {
    server: Mutex::new(None),
    serial: Mutex::new(()),
    epoch: AtomicUsize::new(0),
};

pub struct SdServerManager {
    server: Mutex<Option<ManagedServer>>,
    // Serialize model changes with inference. Unload never waits for inference.
    serial: Mutex<()>,
    epoch: AtomicUsize,
}

struct ManagedServer {
    fingerprint: String,
    port: u16,
    child: Child,
    #[cfg(windows)]
    tree: Option<windows::Job>,
    base_url: String,
}

impl Drop for ManagedServer {
    fn drop(&mut self) {
        runner::terminate(
            &mut self.child,
            #[cfg(windows)]
            &self.tree,
        );
    }
}

fn client(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(timeout)
        .build()
}

impl ManagedServer {
    fn capabilities(&mut self) -> Result<V> {
        if let Some(status) = self.child.try_wait()? {
            bail!("sd-server exited ({status})")
        }
        let response = client(Duration::from_millis(500))
            .get(&format!("{}/capabilities", self.base_url))
            .call()?;
        ensure!(response.status() == 200, "Unexpected capabilities response");
        Ok(response.into_json()?)
    }
}

pub(super) fn load_args(paths: &catalog::Paths, p: &V) -> Result<Vec<String>> {
    let mut args = sdcpp::model_args(paths.root.as_deref(), p)?;
    // Avoid repeated small weight reads on Windows, particularly with CPU offload.
    #[cfg(windows)]
    args.push("--mmap".into());
    if let Some(root) = &paths.root {
        arg(&mut args, "--model-dir", root.display());
        let dir = root.join("loras");
        if dir.is_dir() {
            arg(&mut args, "--lora-model-dir", dir.display());
        }
    }
    Ok(args)
}

impl SdServerManager {
    pub fn epoch(&self) -> usize {
        self.epoch.load(Ordering::SeqCst)
    }
    pub fn unload(&self) -> bool {
        self.epoch.fetch_add(1, Ordering::SeqCst);
        self.server.lock().unwrap().take().is_some()
    }
    fn acquire(&self, cancel: &AtomicBool, epoch: usize) -> Result<std::sync::MutexGuard<'_, ()>> {
        loop {
            ensure!(
                !cancel.load(Ordering::SeqCst) && self.epoch() == epoch,
                "Cancelled"
            );
            match self.serial.try_lock() {
                Ok(guard) => return Ok(guard),
                Err(std::sync::TryLockError::WouldBlock) => thread::sleep(POLL),
                Err(std::sync::TryLockError::Poisoned(_)) => bail!("Inference worker stopped"),
            }
        }
    }

    // H3 and sd-cli use the same GPU group as the resident backend.
    pub fn one_shot(
        &self,
        cancel: &AtomicBool,
        epoch: usize,
    ) -> Result<std::sync::MutexGuard<'_, ()>> {
        let guard = self.acquire(cancel, epoch)?;
        self.server.lock().unwrap().take();
        Ok(guard)
    }

    fn start(
        &self,
        paths: &catalog::Paths,
        p: &V,
        cancel: &AtomicBool,
        epoch: usize,
    ) -> Result<(String, String)> {
        let exe = paths.server.as_ref().context("Missing sd-server")?;
        let args = load_args(paths, p)?;
        let fingerprint = serde_json::to_string(&(exe, &args))?;
        let mut slot = self.server.lock().unwrap();
        let cancelled = || cancel.load(Ordering::SeqCst) || self.epoch() != epoch;
        ensure!(!cancelled(), "Cancelled");
        if let Some(server) = slot.as_mut() {
            if server.fingerprint == fingerprint && server.capabilities().is_ok() {
                eprintln!(
                    "Reusing sd-server pid={} port={}",
                    server.child.id(),
                    server.port
                );
                return Ok((server.base_url.clone(), fingerprint));
            }
        }
        slot.take();
        let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let base_url = format!("http://127.0.0.1:{port}/sdcpp/v1");
        let child = runner::command(exe)
            .args([
                "--listen-ip",
                "127.0.0.1",
                "--listen-port",
                &port.to_string(),
                "--weight-residency-ttl",
                "600",
            ])
            .args(args)
            .stdout(Stdio::null())
            .spawn()
            .context("Starting sd-server")?;
        let mut server = ManagedServer {
            fingerprint: fingerprint.clone(),
            port,
            base_url: base_url.clone(),
            #[cfg(windows)]
            tree: windows::Job::attach(&child),
            child,
        };
        let mut stderr = server.child.stderr.take().unwrap();
        let tail = Arc::new(Mutex::new(Vec::new()));
        let log = tail.clone();
        let drain = thread::spawn(move || {
            let mut buf = [0; 4096];
            while let Ok(n) = stderr.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut bytes = log.lock().unwrap();
                bytes.extend_from_slice(&buf[..n]);
                let trim = bytes.len().saturating_sub(8192);
                bytes.drain(..trim);
            }
        });
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            ensure!(!cancelled(), "Cancelled");
            if server.capabilities().is_ok() {
                eprintln!("Started sd-server pid={} port={port}", server.child.id());
                *slot = Some(server);
                return Ok((base_url, fingerprint));
            }
            let status = server.child.try_wait()?;
            if status.is_some() || Instant::now() >= deadline {
                drop(server);
                let _ = drain.join();
                bail!(
                    "sd-server startup failed ({}): {}",
                    status
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| "timeout".into()),
                    String::from_utf8_lossy(&tail.lock().unwrap())
                )
            }
            thread::sleep(POLL);
        }
    }
}

pub fn warm(config: &V, params: &V, epoch: usize) -> Result<V> {
    let paths = catalog::Paths::new(config);
    if paths.server.is_none() {
        return Ok(json!({"ok":true,"mode":"sd-cli","warm":false}));
    }
    let mut overrides = params.clone();
    if let Some(obj) = overrides.as_object_mut() {
        if let Some(V::Object(nested)) = obj.remove("params") {
            obj.extend(nested);
        }
    }
    let (p, _) = profiles::resolve_params(&profiles::store_path(config), "sd-cpp", &overrides)?;
    if field(&p, "checkpoint").is_none() {
        return Ok(json!({"ok":true,"mode":"sd-server","warm":false}));
    }
    let _guard = MANAGER.acquire(&AtomicBool::new(false), epoch)?;
    let (_, fingerprint) = MANAGER.start(&paths, &p, &AtomicBool::new(false), epoch)?;
    Ok(json!({"ok":true,"mode":"sd-server","warm":true,"fingerprint":fingerprint}))
}

pub fn samplers() -> V {
    if let Ok(mut slot) = MANAGER.server.try_lock() {
        if let Some(c) = slot.as_mut().and_then(|s| s.capabilities().ok()) {
            if c["samplers"].is_array() && c["schedulers"].is_array() {
                return json!({"samplers":c["samplers"],"schedulers":c["schedulers"]});
            }
        }
    }
    json!({"samplers":["euler","euler_a","heun","dpm2","dpm++2s_a","dpm++2m","dpm++2mv2","ipndm","ipndm_v","lcm","ddim_trailing","tcd"],
    "schedulers":["discrete","karras","exponential","ays","gits","sgm_uniform","simple","smoothstep","kl_optimal","lcm"]})
}

pub(super) fn body(r: &Request, paths: &catalog::Paths, loras: &[Lora], recipe: &V) -> Result<V> {
    let p = &r.params;
    let mut sample = json!({"sample_steps":recipe["steps"],"guidance":{"txt_cfg":recipe["cfg"]}});
    for (key, name) in [("scheduler", "scheduler"), ("sampler", "sample_method")] {
        if let Some(v) = field(p, key) {
            sample[name] = json!(v);
        }
    }
    if !p["flowShift"].is_null() {
        sample["flow_shift"] = p["flowShift"].clone();
    }
    if !p["guidance"].is_null() {
        sample["guidance"]["distilled_guidance"] = p["guidance"].clone();
    }
    if let Some(sigmas) = field(p, "sigmas") {
        sample["custom_sigmas"] = json!(sigmas
            .split(',')
            .map(|s| s.trim().parse::<f64>())
            .collect::<Result<Vec<_>, _>>()?);
    }
    let mut adapters = vec![];
    for l in loras {
        let dir = paths
            .root
            .as_ref()
            .context("Set modelsRoot for LoRAs")?
            .join("loras");
        let path = sdcpp::lora_path(&dir, l)?;
        adapters.push(json!({"path":path.to_string_lossy().replace('\\',"/"),"multiplier":l.strength,"is_high_noise":false}));
    }
    let meta = &recipe["metadata"];
    let mut data = json!({"prompt":r.prompt,"negative_prompt":field(p,"negativePrompt").unwrap_or_default(),
        "width":meta["genWidth"],"height":meta["genHeight"],"seed":recipe["seed"],"batch_count":p["batchCount"].as_i64().unwrap_or(1),
        "sample_params":sample,"lora":adapters,"cache_mode":field(p,"cacheMode").filter(|s|*s!="none").unwrap_or("disabled"),
        "cache_option":field(p,"cacheOption").unwrap_or_default(),"preview":"proj","preview_interval":2,"output_format":"png","ref_images":[]});
    for image in &r.references {
        let encoded = V::String(STANDARD.encode(fs::read(&image.path)?));
        if p["referenceMode"] == "ref" {
            data["ref_images"].as_array_mut().unwrap().push(encoded);
        } else if image.media_kind == "mask" {
            data["mask_image"] = encoded;
        } else {
            data["init_image"] = encoded;
        }
    }
    Ok(data)
}

pub(super) fn stage(p: &V) -> (&'static str, Option<f64>, &'static str) {
    match field(p, "stage") {
        Some("conditioning") => ("conditioning", None, "프롬프트 처리 중…"),
        Some("sampling") => {
            let pct = p["completed"]
                .as_f64()
                .zip(p["total"].as_f64())
                .filter(|(_, n)| *n > 0.)
                .map(|(i, n)| (i / n * 100.).clamp(0., 100.));
            ("sampling", pct, "샘플링 중…")
        }
        Some("decoding") => ("decoding", Some(95.), "디코딩 중…"),
        _ => ("loading", None, "모델 불러오는 중…"),
    }
}
fn decode(data: &str) -> Result<Vec<u8>> {
    Ok(STANDARD.decode(data.split_once(";base64,").map_or(data, |(_, s)| s))?)
}

pub(super) fn run_job(
    url: &str,
    data: V,
    r: &Request,
    cancel: &AtomicBool,
    epoch: usize,
) -> Result<Vec<PathBuf>> {
    let agent = client(Duration::from_secs(15));
    let count = data["batch_count"]
        .as_u64()
        .context("Missing batch count")?;
    ensure!(
        !cancel.load(Ordering::SeqCst) && MANAGER.epoch() == epoch,
        "Cancelled"
    );
    let response = agent
        .post(&format!("{url}/img_gen"))
        .send_json(data)
        .map_err(|err| match err {
            ureq::Error::Status(code, res) => anyhow::anyhow!(
                "sd-server HTTP {code}: {}",
                res.into_string().unwrap_or_default()
            ),
            other => other.into(),
        })?;
    let queued: V = response.into_json()?;
    let id = field(&queued, "id")
        .filter(|id| {
            id.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
        .context("Invalid sd-server job ID")?;
    let job = format!("{url}/jobs/{id}");
    let mut last = stage(&V::Null);
    let mut previous = String::new();
    loop {
        ensure!(MANAGER.epoch() == epoch, "Server unloaded");
        if cancel.load(Ordering::SeqCst) {
            let cancelled = client(Duration::from_secs(2))
                .post(&format!("{job}/cancel"))
                .send_bytes(&[]);
            if cancelled.is_err() && MANAGER.epoch() == epoch {
                MANAGER.server.lock().unwrap().take();
            }
            bail!("Cancelled")
        }
        let state: V = agent.get(&job).call()?.into_json()?;
        let current = if state["progress"].is_object() {
            stage(&state["progress"])
        } else {
            last
        };
        let mut preview = None;
        if let Some(encoded) = field(&state["preview"], "b64_json").filter(|s| *s != previous) {
            let step = state["preview"]["step"].as_u64().unwrap_or_default();
            let path = r
                .output_dir
                .join(format!("previews/preview_step{step:03}.png"));
            fs::write(&path, decode(encoded)?)?;
            previous = encoded.to_owned();
            preview = Some(path);
        }
        if last != current || preview.is_some() {
            progress(
                &r.job_id,
                current.0,
                current.1,
                current.2,
                preview.as_deref(),
            );
            last = current;
        }
        match field(&state, "status") {
            Some("queued" | "generating") => thread::sleep(POLL),
            Some("completed") => {
                let images = state["result"]["images"]
                    .as_array()
                    .context("Missing images")?;
                ensure!(
                    images.len() == count as usize,
                    "Expected {count} images, got {}",
                    images.len()
                );
                let mut files = vec![];
                for (i, image) in images.iter().enumerate() {
                    let path = r.output_dir.join(format!("sd_output_{:03}.png", i + 1));
                    let bytes = decode(field(image, "b64_json").context("Missing PNG")?)?;
                    ensure!(
                        bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
                        "Invalid PNG from sd-server"
                    );
                    fs::File::create_new(&path)?.write_all(&bytes)?;
                    files.push(path);
                }
                return Ok(files);
            }
            Some("cancelled") => bail!("Cancelled"),
            _ => bail!("sd-server job {id}: {}", state["error"]),
        }
    }
}

pub fn generate(
    r: &Request,
    paths: &catalog::Paths,
    loras: &[Lora],
    mut recipe: V,
    cancel: &AtomicBool,
    epoch: usize,
) -> Result<V> {
    progress(&r.job_id, "loading", None, "모델 불러오는 중…", None);
    let _guard = MANAGER.acquire(cancel, epoch)?;
    let data = body(r, paths, loras, &recipe)?;
    let (url, _) = MANAGER.start(paths, &r.params, cancel, epoch)?;
    let files = run_job(&url, data, r, cancel, epoch).inspect_err(|_| {
        // A lost HTTP response can leave an untracked job using the GPU.
        if !cancel.load(Ordering::SeqCst) && MANAGER.epoch() == epoch {
            MANAGER.server.lock().unwrap().take();
        }
    })?;
    recipe["path"] = json!(files[0]);
    if files.len() > 1 {
        recipe["extraPaths"] = json!(&files[1..]);
    }
    recipe["model"] = json!("sd-cpp");
    progress(&r.job_id, "done", Some(100.), "완료", None);
    Ok(recipe)
}

#[cfg(test)]
pub(super) fn install_test_server(port: u16, base_url: String) {
    #[cfg(windows)]
    let child = runner::command(Path::new("ping.exe"))
        .args(["-n", "30", "127.0.0.1"])
        .spawn()
        .unwrap();
    #[cfg(unix)]
    let child = runner::command(Path::new("sleep"))
        .arg("30")
        .spawn()
        .unwrap();
    *MANAGER.server.lock().unwrap() = Some(ManagedServer {
        port,
        base_url,
        fingerprint: "mock".into(),
        #[cfg(windows)]
        tree: windows::Job::attach(&child),
        child,
    });
}
#[cfg(test)]
pub(super) fn test_server_stopped() -> bool {
    MANAGER.server.lock().unwrap().is_none()
}
