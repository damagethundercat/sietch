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
fn probe(base: &str, ms: u64) -> bool {
    request("GET", base, "system_stats", ms)
        .call()
        .ok()
        .and_then(|r| r.into_json::<V>().ok())
        .is_some_and(|v| v.is_object())
}
pub fn reachable(base: &str) -> bool {
    probe(base, 1500)
}
struct Managed {
    child: Child,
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
static CHILD: Mutex<Option<Managed>> = Mutex::new(None);
static LAST: Mutex<Option<String>> = Mutex::new(None);
pub fn remember(c: &V) {
    *LAST.lock().unwrap() = Some(base(c).to_owned())
}
pub fn stop() {
    CHILD.lock().unwrap().take();
}
pub fn unload(n: usize) -> Result<V> {
    if n == 0 {
        let url = LAST.lock().unwrap().clone();
        if let Some(base) = url {
            let res = request("POST", &base, "free", 3000)
                .send_json(json!({"unload_models":true,"free_memory":true}));
            let managed = CHILD.lock().unwrap().take().is_some();
            if !managed {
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
    let mut cmd = Command::new(std::path::absolute(python)?);
    cmd.current_dir(dir)
        .arg("main.py")
        .args([
            "--listen",
            host,
            "--port",
            &url.port_or_known_default().unwrap().to_string(),
            "--disable-auto-launch",
        ])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x08000000);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    Ok(cmd)
}
fn spawn(c: &V) -> Result<Managed> {
    let child = command(c)?.spawn()?;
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
    Ok(Managed {
        child,
        #[cfg(windows)]
        job,
    })
}
pub fn ready(c: &V, cancel: &AtomicBool) -> Result<()> {
    remember(c);
    let url = base(c);
    if reachable(url) {
        return Ok(());
    }
    ensure!(c["autoStart"] != false, "ComfyUI offline");
    let mut child = CHILD.lock().unwrap();
    ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
    if child.is_some() && reachable(url) {
        return Ok(());
    }
    *child = None;
    *child = Some(spawn(c)?);
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline && !cancel.load(Ordering::Relaxed) {
        let start = Instant::now();
        if let Some(status) = child.as_mut().unwrap().child.try_wait()? {
            *child = None;
            bail!("ComfyUI exited {status}")
        }
        if probe(url, 240) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(250).saturating_sub(start.elapsed()))
    }
    *child = None;
    ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
    bail!("ComfyUI startup timeout")
}
