use super::*;
use std::{
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use url::Url;

pub fn base(c: &V) -> &str {
    field(c, "serverUrl")
        .unwrap_or("http://127.0.0.1:8188")
        .trim_end_matches('/')
}
pub fn request(method: &str, base: &str, path: &str, ms: u64) -> ureq::Request {
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_millis(ms))
        .build()
        .request(method, &format!("{base}/{path}"))
}
fn probe(base: &str, ms: u64) -> Option<V> {
    request("GET", base, "system_stats", ms)
        .call()
        .ok()
        .and_then(|r| r.into_json::<V>().ok())
        .filter(|v| v.is_object())
}
/// The `/system_stats` payload, or nothing when the server is offline.
pub fn stats(base: &str) -> Option<V> {
    probe(base, 1500)
}
pub fn reachable(base: &str) -> bool {
    stats(base).is_some()
}
/// The `--preview-method` a running server was started with.
fn preview_flag(stats: &V) -> Option<&str> {
    let args = stats["system"]["argv"].as_array()?;
    args.iter().enumerate().rev().find_map(|(i, arg)| {
        let rest = arg.as_str()?.strip_prefix("--preview-method")?;
        if rest.is_empty() {
            args.get(i + 1)?.as_str()
        } else {
            rest.strip_prefix('=')
        }
    })
}
/// ComfyUI sends no previews by default. Ask for them with each prompt, unless
/// whoever started the server chose a method.
pub fn preview_method(stats: &V) -> &'static str {
    if preview_flag(stats).is_some() {
        "default"
    } else {
        "taesd"
    }
}
/// Whether this plugin started the server at `url` and it is still running.
fn managed(url: &str) -> bool {
    CHILD.try_lock().is_ok_and(|mut slot| {
        slot.resolve()
            .as_mut()
            .is_some_and(|m| m.url == url && matches!(m.child.try_wait(), Ok(None)))
    })
}
pub fn preview_note(url: &str, stats: &V) -> String {
    let source = if managed(url) { "Managed" } else { "External" };
    let note = match preview_flag(stats) {
        Some("none") => "Off: the server was started with --preview-method none".into(),
        Some(method) => format!("Set by the server: --preview-method {method}"),
        None => "Requested per prompt (taesd). If none appear, update ComfyUI or start it with --preview-method taesd".into(),
    };
    format!("{source} server. {note}")
}
struct Managed {
    child: Child,
    url: String,
    log: Arc<Mutex<Tail>>,
    drained: std::sync::mpsc::Receiver<()>,
    #[cfg(windows)]
    job: windows::Job,
}
impl Drop for Managed {
    fn drop(&mut self) {
        #[cfg(windows)]
        self.job.terminate();
        #[cfg(unix)]
        // SAFETY: this child leads its own process group.
        unsafe {
            libc::kill(-(self.child.id() as i32), libc::SIGTERM);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
// Keep ownership of the spawn worker until ready, unload or shutdown claims it.
// Joining here waits only for process creation, never for Python initialization.
struct Slot {
    managed: Option<Managed>,
    pending: Option<thread::JoinHandle<Result<Managed>>>,
}
impl Slot {
    fn resolve(&mut self) -> &mut Option<Managed> {
        if let Some(worker) = self.pending.take() {
            self.managed = worker.join().ok().and_then(Result::ok);
        }
        &mut self.managed
    }
}
static CHILD: Mutex<Slot> = Mutex::new(Slot {
    managed: None,
    pending: None,
});
static LAST: Mutex<Option<String>> = Mutex::new(None);
pub fn remember(c: &V) {
    *LAST.lock().unwrap() = Some(base(c).to_owned())
}
pub fn stop() {
    CHILD.lock().unwrap().resolve().take();
}
pub fn unload(n: usize) -> Result<V> {
    if n == 0 {
        let mut slot = CHILD.lock().unwrap();
        let child = slot.resolve();
        if let Some(m) = child {
            if m.child.try_wait()?.is_some() {
                child.take();
                return Ok(json!({"unloaded":true,"activeJobs":0}));
            }
        }
        let url = child
            .as_ref()
            .map(|m| m.url.clone())
            .or_else(|| LAST.lock().unwrap().clone());
        if let Some(base) = url {
            let res = request("POST", &base, "free", 3000)
                .send_json(json!({"unload_models":true,"free_memory":true}));
            if child.is_some() {
                if res.is_err() {
                    child.take();
                }
            } else {
                use ureq::ErrorKind::{ConnectionFailed, Dns, Io};
                if let Err(err) = res {
                    // A stopped external server has already released its models.
                    let offline = match err.kind() {
                        ConnectionFailed | Dns => true,
                        Io => !reachable(&base),
                        _ => false,
                    };
                    if !offline {
                        return Err(err).context("ComfyUI /free failed");
                    }
                }
            }
        }
    }
    Ok(json!({"unloaded":n==0,"activeJobs":n}))
}
pub(super) fn command(c: &V) -> Result<Command> {
    let url = Url::parse(base(c))?;
    let host = url.host_str().context("Missing host")?;
    ensure!(
        url.scheme() == "http" && matches!(host, "127.0.0.1" | "localhost") && url.path() == "/",
        "Managed startup requires loopback HTTP"
    );
    let args = shell_words::split(field(c, "extraArgs").unwrap_or(""))?;
    ensure!(
        !args.iter().any(|a| {
            // argparse accepts abbreviated long options, including --lis=...
            let key = a.split('=').next().unwrap_or_default();
            a.starts_with('@')
                || (key.starts_with("--")
                    && ["--listen", "--port", "--auto-launch"]
                        .iter()
                        .any(|flag| flag.starts_with(key)))
        }),
        "Unsafe server argument"
    );
    let dir = discovery::dir(c).context("ComfyUI not found")?;
    let python = discovery::python(c, Some(&dir)).context("Python not found")?;
    let portable = cfg!(windows)
        && python
            .to_string_lossy()
            .to_ascii_lowercase()
            .contains("python_embeded");
    let mut cmd = Command::new(std::path::absolute(python)?);
    if portable {
        cmd.args(["-I", "-W", "ignore::FutureWarning"]);
    }
    cmd.current_dir(dir)
        .arg("main.py")
        .args([
            "--listen",
            host,
            "--port",
            &url.port_or_known_default().unwrap().to_string(),
            "--disable-auto-launch",
        ])
        .args(
            (portable && !args.iter().any(|a| a == "--windows-standalone-build"))
                .then_some("--windows-standalone-build"),
        )
        .args(&args)
        .stderr(Stdio::piped())
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    if !args
        .iter()
        .any(|a| a == "--preview-method" || a.starts_with("--preview-method="))
    {
        cmd.args(["--preview-method", "taesd"]);
    }
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x08000000);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    Ok(cmd)
}
pub fn warm(c: &V) -> V {
    let url = base(c);
    if reachable(url) {
        return json!({"status":"ready"});
    }
    let starting = json!({"status":"starting"});
    let unavailable = json!({"status":"unavailable"});
    let Ok(mut slot) = CHILD.try_lock() else {
        return starting;
    };
    if slot.pending.as_ref().is_some_and(|w| !w.is_finished()) {
        return starting;
    }
    let child = slot.resolve();
    if let Some(m) = child {
        if !matches!(m.child.try_wait(), Ok(Some(_))) {
            return if m.url == url { starting } else { unavailable };
        }
        child.take();
    }
    if c["autoStart"] == false {
        return unavailable;
    }
    let Ok(cmd) = command(c) else {
        return unavailable;
    };
    let endpoint = url.to_owned();
    let Ok(worker) = thread::Builder::new().spawn(move || spawn(cmd, endpoint)) else {
        return unavailable;
    };
    slot.pending = Some(worker);
    starting
}
fn spawn(mut cmd: Command, url: String) -> Result<Managed> {
    let child = {
        #[cfg(windows)]
        let _guard = windows::ErrorModeGuard::suppress_dialogs();
        cmd.spawn()?
    };
    #[cfg(windows)]
    let job = windows::Job::attach(&child);
    #[cfg(windows)]
    let Some(job) = job
    else {
        let mut child = child;
        let _ = child.kill();
        let _ = child.wait();
        bail!("Cannot attach Windows Job Object")
    };
    let mut child = child;
    let stderr = child.stderr.take().unwrap();
    let log = Arc::new(Mutex::new(Tail::default()));
    let writer = log.clone();
    let (done, drained) = std::sync::mpsc::channel();
    thread::spawn(move || {
        use io::Read;
        let mut reader = io::BufReader::new(stderr);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            if reader
                .by_ref()
                .take(8192)
                .read_until(b'\n', &mut buf)
                .unwrap_or(0)
                == 0
            {
                break;
            }
            let line = String::from_utf8_lossy(&buf);
            writer.lock().unwrap().push(line.trim());
            eprintln!("{}", line.trim_end());
        }
        let _ = done.send(());
    });
    Ok(Managed {
        url,
        log,
        drained,
        child,
        #[cfg(windows)]
        job,
    })
}

#[derive(Default)]
struct Tail {
    lines: std::collections::VecDeque<String>,
    bytes: usize,
}
impl Tail {
    fn push(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        let mut start = s.len().saturating_sub(8191);
        while !s.is_char_boundary(start) {
            start += 1
        }
        let s = &s[start..];
        self.bytes += s.len() + 1;
        self.lines.push_back(s.into());
        while self.lines.len() > 40 || self.bytes > 8192 {
            self.bytes -= self.lines.pop_front().unwrap().len() + 1;
        }
    }
}
fn failure(child: Managed, reason: String) -> anyhow::Error {
    let _ = child.drained.recv_timeout(Duration::from_millis(200));
    let tail = child
        .log
        .lock()
        .unwrap()
        .lines
        .iter()
        .rev()
        .take(8)
        .rev()
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    anyhow::anyhow!("{reason}\n{tail}")
}
pub fn lifecycle(c: &V, action: &str) -> Result<V> {
    let url = base(c);
    if action == "start_server" {
        let start = Instant::now();
        let mut config = c.clone();
        if config.is_null() {
            config = json!({})
        }
        config
            .as_object_mut()
            .context("Invalid config")?
            .insert("autoStart".into(), json!(true));
        ready(&config, &AtomicBool::new(false), None)?;
        let managed = CHILD
            .lock()
            .unwrap()
            .resolve()
            .as_ref()
            .is_some_and(|m| m.url == url);
        return Ok(
            json!({"online":true,"url":url,"managed":managed,"elapsedSecs":start.elapsed().as_secs_f64()}),
        );
    }
    let mut slot = CHILD.lock().unwrap();
    let child = slot.resolve();
    if action == "stop_server" && child.as_ref().is_some_and(|m| m.url == url) {
        child.take();
    } else {
        request("POST", url, "free", 5000)
            .send_json(json!({"unload_models":true,"free_memory":true}))?;
        if action == "free_vram" {
            return Ok(json!({"freed":true}));
        }
    }
    Ok(json!({"online":reachable(url),"stopped":true}))
}
/// Waits for the server and returns its `/system_stats` payload.
pub fn ready(c: &V, cancel: &AtomicBool, job_id: Option<&str>) -> Result<V> {
    remember(c);
    let url = base(c);
    if let Some(stats) = stats(url) {
        return Ok(stats);
    }
    ensure!(c["autoStart"] != false, "ComfyUI offline");
    let mut slot = CHILD.lock().unwrap();
    let child = slot.resolve();
    ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
    let reuse = match child {
        Some(m) if m.url == url => m.child.try_wait()?.is_none(),
        _ => false,
    };
    if !reuse {
        let cmd = command(c)?;
        child.take();
        *child = Some(spawn(cmd, url.to_owned())?);
    }
    let timeout = c["startupTimeoutSecs"]
        .as_f64()
        .unwrap_or(240.)
        .clamp(30., 600.) as u64;
    // Windows can block in connect beyond the HTTP timeout. One probe worker
    // keeps process checks and cancellation independent of that socket.
    let (tx, rx) = std::sync::mpsc::channel();
    let endpoint = url.to_owned();
    let interval = Duration::from_millis(250);
    thread::spawn(move || loop {
        let start = Instant::now();
        let stats = probe(&endpoint, 240);
        let online = stats.is_some();
        if tx.send(stats).is_err() || online {
            break;
        }
        thread::sleep(interval.saturating_sub(start.elapsed()));
    });
    let boot = Instant::now();
    let mut next = 2;
    while !cancel.load(Ordering::Relaxed) {
        let start = Instant::now();
        if let Some(status) = child.as_mut().unwrap().child.try_wait()? {
            return Err(failure(
                child.take().unwrap(),
                format!("ComfyUI exited {status}"),
            ));
        }
        let secs = boot.elapsed().as_secs();
        if secs >= timeout {
            return Err(failure(
                child.take().unwrap(),
                format!("ComfyUI startup timeout ({secs}s)"),
            ));
        }
        if secs >= next {
            if let Some(id) = job_id {
                progress(
                    id,
                    "starting",
                    None,
                    &format!("엔진 준비 중… ({secs}s)"),
                    None,
                )
            }
            next = secs + 2;
        }
        if let Some(stats) = rx.try_iter().flatten().next() {
            return Ok(stats);
        }
        thread::sleep(interval.saturating_sub(start.elapsed()))
    }
    *child = None;
    bail!("Cancelled")
}

#[test]
fn tail_is_bounded() {
    let mut tail = Tail::default();
    for i in 0..60 {
        tail.push(&i.to_string())
    }
    assert_eq!(tail.lines.len(), 40);
    assert_eq!(tail.lines[0], "20");
    tail.push(&"확인".repeat(3000));
    tail.push("");
    assert_eq!(tail.lines.len(), 1);
    assert!(tail.bytes <= 8192);
    assert!(tail.lines[0].ends_with("확인"));
}

#[cfg(test)]
pub(super) fn install_fixture(url: &str) -> Result<()> {
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.args(["--exact", "tests::managed_fixture"])
        .env("SIETCH_TEST_CHILD", "1")
        .stderr(Stdio::piped())
        .stdout(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let url = url.to_owned();
    CHILD.lock().unwrap().pending = Some(thread::spawn(move || spawn(cmd, url)));
    Ok(())
}

#[cfg(test)]
pub(super) fn managed_pid() -> Option<u32> {
    let mut slot = CHILD.lock().unwrap();
    let m = slot.resolve().as_mut()?;
    m.child.try_wait().unwrap().is_none().then(|| m.child.id())
}

pub fn status(c: &V, p: &V) -> V {
    let url = base(c);
    let stats = stats(url);
    let running = stats.is_some();
    let mut status = json!({"url":url,"running":running});
    if let Some(stats) = &stats {
        status["livePreview"] = json!(preview_note(url, stats));
    }
    if !running && p["ensureRunning"] == true {
        status["status"] = warm(c)["status"].take();
    }
    status["managed"] = json!(managed(url));
    status
}
