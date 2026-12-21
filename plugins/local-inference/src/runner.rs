use super::*;
use std::{
    collections::HashSet,
    io::{Read, Seek, SeekFrom},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub fn command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}
fn terminate(child: &mut Child, #[cfg(windows)] tree: &Option<windows::Job>) {
    let pid = child.id().to_string();
    #[cfg(windows)]
    let _ = command(Path::new("taskkill.exe"))
        .args(["/PID", &pid, "/T", "/F"])
        .output();
    #[cfg(windows)]
    if let Some(job) = tree {
        job.terminate();
    }
    #[cfg(unix)]
    let _ = Command::new("kill")
        .args(["-KILL", "--", &format!("-{pid}")])
        .output();
    let _ = child.kill();
    let _ = child.wait();
}
pub fn probe(cmd: Command) -> Result<String> {
    // Diagnostics can return a useful report even on failure.
    probe_with_status(cmd).map(|(_, data)| data)
}

pub fn probe_with_status(mut cmd: Command) -> Result<(std::process::ExitStatus, String)> {
    cmd.stderr(Stdio::null());
    let mut child = cmd.spawn()?;
    #[cfg(windows)]
    let tree = windows::Job::attach(&child);
    let mut stdout = child.stdout.take().unwrap();
    let data = thread::spawn(move || {
        let mut s = String::new();
        stdout.read_to_string(&mut s).map(|_| s)
    });
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok((status, data.join().unwrap()?));
        }
        if start.elapsed() > Duration::from_secs(4) {
            terminate(
                &mut child,
                #[cfg(windows)]
                &tree,
            );
            bail!("diagnostic timed out")
        }
        thread::sleep(Duration::from_millis(20));
    }
}
pub fn percent(line: &str) -> Option<f64> {
    for (i, c) in line.char_indices() {
        if c != '%' && c != '/' {
            continue;
        }
        let before = line[..i]
            .trim_end()
            .rsplit(|x: char| !x.is_ascii_digit() && x != '.')
            .next()?;
        let Ok(n) = before.parse::<f64>() else {
            continue;
        };
        if c == '%' {
            return Some(n.min(100.));
        }
        let after = line[i + 1..]
            .trim_start()
            .split(|x: char| !x.is_ascii_digit())
            .next()?;
        if let Ok(total) = after.parse::<f64>() {
            if total > 0. && n <= total {
                return Some(n * 100. / total);
            }
        }
    }
    None
}
// Sampling logs and preview files arrive independently. Late previews must
// not move the progress bar backwards.
struct Progress<'a> {
    job: &'a str,
    last: Mutex<f64>,
}
impl Progress<'_> {
    fn emit(&self, stage: &str, percent: Option<f64>, message: &str, preview: Option<&Path>) {
        let mut last = self.last.lock().unwrap();
        if let Some(n) = percent {
            *last = last.max(n);
        }
        progress(self.job, stage, Some(*last), message, preview);
    }
}
pub const LOG_LIMIT: usize = 2 * 1024 * 1024;
struct JobLog {
    file: fs::File,
    remaining: usize,
}
impl JobLog {
    fn append(&mut self, bytes: &[u8]) {
        if self.remaining == 0 {
            return;
        }
        let n = bytes.len().min(self.remaining);
        if let Err(err) = self.file.write_all(&bytes[..n]) {
            eprintln!("Cannot write job log: {err}");
            self.remaining = 0;
        } else {
            self.remaining -= n;
        }
    }
}

fn consume(stream: impl Read, tracker: &Progress<'_>, dry: bool, log: &Mutex<JobLog>) -> String {
    let mut reader = io::BufReader::new(stream);
    let mut data = String::new();
    if dry {
        let _ = reader.read_to_string(&mut data);
        log.lock().unwrap().append(data.as_bytes());
        return data;
    }
    let mut line = Vec::new();
    for byte in reader
        .bytes()
        .map_while(Result::ok)
        .chain(std::iter::once(b'\n'))
    {
        if !matches!(byte, b'\n' | b'\r') {
            line.push(byte);
            if line.len() < 4096 {
                continue;
            }
        }
        if !line.is_empty() {
            {
                let mut log = log.lock().unwrap();
                log.append(&line);
                if matches!(byte, b'\n' | b'\r') {
                    log.append(b"\n");
                }
            }
            let msg = String::from_utf8_lossy(&line);
            if let Some(p) = percent(&msg) {
                tracker.emit("sampling", Some(p), &msg, None)
            } else if ["encoding", "loading", "decoding", "saving"]
                .iter()
                .any(|s| msg.to_lowercase().contains(s))
            {
                tracker.emit("render", None, &msg, None)
            }
            if data.len() > 4096 {
                data.clear()
            }
            data.push_str(&msg);
            data.push('\n');
            line.clear();
        }
    }
    data
}
fn complete_png(path: &Path) -> io::Result<bool> {
    let mut file = fs::File::open(path)?;
    file.seek(SeekFrom::End(-8))?;
    let mut tail = [0; 8];
    file.read_exact(&mut tail)?;
    Ok(&tail == b"IEND\xaeB\x60\x82")
}
pub fn preview_percent(name: &str, steps: f64) -> Option<f64> {
    let name = name.to_ascii_lowercase();
    if name.contains("done") {
        return Some(100.);
    }
    let (_, step) = name.rsplit_once("step")?;
    let n = step.parse::<u32>().ok()?;
    (n > 0 && steps > 0.).then(|| (f64::from(n) * 100. / steps).min(100.))
}
fn previews(dir: &Path, seen: &mut HashSet<PathBuf>, tracker: &Progress<'_>, steps: f64) {
    let mut paths: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|s| s == "png") && !seen.contains(p))
        .collect();
    paths.sort_by_key(|p| p.metadata().and_then(|m| m.modified()).ok());
    for path in paths {
        if complete_png(&path).unwrap_or(false) {
            let name = path.file_stem().unwrap().to_string_lossy();
            let pct = preview_percent(&name, steps);
            tracker.emit("preview", pct, &name, Some(&path));
            seen.insert(path);
        }
    }
}
pub fn run(mut cmd: Command, job: &str, cancel: &AtomicBool, plan: &Plan) -> Result<String> {
    ensure!(!cancel.load(Ordering::SeqCst), "Cancelled");
    let dir = plan.output.parent().context("Missing output directory")?;
    // Replace stale logs without truncating the target of a link.
    let path = dir.join("run.log");
    if let Err(err) = fs::remove_file(&path) {
        if err.kind() != io::ErrorKind::NotFound {
            return Err(err.into());
        }
    }
    let log = Mutex::new(JobLog {
        file: fs::File::create_new(path)?,
        remaining: LOG_LIMIT,
    });
    let mut child = cmd
        .spawn()
        .with_context(|| format!("Cannot start {}", plan.exe.display()))?;
    #[cfg(windows)]
    let tree = windows::Job::attach(&child);
    progress(job, "starting", Some(0.), "Starting inference", None);
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let mut seen = HashSet::new();
    let tracker = Progress {
        job,
        last: Mutex::new(0.),
    };
    thread::scope(|scope| {
        let stdout = scope.spawn(|| consume(out, &tracker, plan.dry, &log));
        let stderr = scope.spawn(|| consume(err, &tracker, false, &log));
        let status = loop {
            if cancel.load(Ordering::SeqCst) {
                terminate(
                    &mut child,
                    #[cfg(windows)]
                    &tree,
                );
                bail!("Cancelled")
            }
            let status = child.try_wait()?;
            if let Some(dir) = &plan.preview {
                previews(
                    dir,
                    &mut seen,
                    &tracker,
                    plan.recipe["steps"].as_f64().unwrap_or(1.),
                )
            }
            if let Some(s) = status {
                break s;
            }
            thread::sleep(Duration::from_millis(100));
        };
        let out = stdout.join().unwrap();
        let err = stderr.join().unwrap();
        if !status.success() {
            let detail = if plan.dry {
                serde_json::from_str::<V>(&out)
                    .map(|v| v["report"].to_string())
                    .unwrap_or(out)
            } else {
                out
            };
            bail!("Inference failed ({status}): {err} {detail}")
        }
        Ok(out)
    })
}
