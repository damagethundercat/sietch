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
pub fn terminate(child: &mut Child, #[cfg(windows)] tree: &Option<windows::Job>) {
    #[cfg(windows)]
    if let Some(job) = tree {
        job.terminate();
    } else if matches!(child.try_wait(), Ok(None)) {
        let _ = command(Path::new("taskkill.exe"))
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .output();
    }
    #[cfg(unix)]
    let _ = Command::new("kill")
        .args(["-KILL", "--", &format!("-{}", child.id())])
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
    let deadline = Instant::now() + Duration::from_secs(4);
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut s = String::new();
        let _ = tx.send(stdout.read_to_string(&mut s).map(|_| s));
    });
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            // A descendant can keep stdout open after the probe exits.
            if let Ok(data) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                return Ok((status, data?));
            }
            break;
        }
        thread::sleep(
            Duration::from_millis(20).min(deadline.saturating_duration_since(Instant::now())),
        );
    }
    terminate(
        &mut child,
        #[cfg(windows)]
        &tree,
    );
    bail!("diagnostic timed out")
}

fn progress_unit(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "step" | "steps" | "iteration" | "iterations" | "sampling"
    )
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
        let right = line[i + 1..].trim_start();
        let after = right.split(|x: char| !x.is_ascii_digit()).next()?;
        let left = line[..i].trim_end().strip_suffix(before)?.trim_end();
        let suffix = &right[after.len()..];
        let prefix = left
            .trim_end_matches(':')
            .split_whitespace()
            .next_back()
            .unwrap_or("");
        let unit = suffix.split_whitespace().next().unwrap_or("");
        if left.ends_with('=')
            || !(progress_unit(prefix)
                || (suffix.starts_with(char::is_whitespace) && progress_unit(unit))
                || (left.ends_with('|') && suffix.trim_start().starts_with('[')))
        {
            continue;
        }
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
struct Progress {
    job: String,
    last: Mutex<f64>,
}
impl Progress {
    fn emit(&self, stage: &str, percent: Option<f64>, message: &str, preview: Option<&Path>) {
        let mut last = self.last.lock().unwrap();
        if let Some(n) = percent {
            *last = last.max(n);
        }
        progress(&self.job, stage, Some(*last), message, preview);
    }
}
pub const LOG_LIMIT: usize = 2 * 1024 * 1024;
const TAIL_RESERVE: usize = 64 * 1024;
const MARKER: &[u8] = b"\n[log truncated]\n";
struct JobLog {
    file: fs::File,
    remaining: usize,
    tail: std::collections::VecDeque<u8>,
    truncated: bool,
}
impl JobLog {
    fn create(path: &Path) -> io::Result<Self> {
        // Replace stale logs without truncating the target of a link.
        if let Err(err) = fs::remove_file(path) {
            if err.kind() != io::ErrorKind::NotFound {
                return Err(err);
            }
        }
        Ok(Self {
            file: fs::File::create_new(path)?,
            remaining: LOG_LIMIT - TAIL_RESERVE,
            tail: Default::default(),
            truncated: false,
        })
    }
    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        let n = bytes.len().min(self.remaining);
        self.file.write_all(&bytes[..n])?;
        self.remaining -= n;
        let rest = &bytes[n..];
        let excess = (self.tail.len() + rest.len()).saturating_sub(TAIL_RESERVE);
        self.truncated |= excess > 0;
        self.tail.drain(..excess.min(self.tail.len()));
        self.tail
            .extend(&rest[rest.len().saturating_sub(TAIL_RESERVE)..]);
        Ok(())
    }
    fn finish(mut self) -> io::Result<()> {
        if self.truncated {
            // Make room for the marker inside the cap without shortening the tail.
            self.file.seek(SeekFrom::Current(-(MARKER.len() as i64)))?;
            self.file.write_all(MARKER)?;
        }
        self.file.write_all(self.tail.make_contiguous())
    }
}

fn record(log: &Mutex<Option<JobLog>>, bytes: &[u8]) {
    let mut guard = log.lock().unwrap();
    if let Some(writer) = guard.as_mut() {
        if let Err(err) = writer.append(bytes) {
            eprintln!("Cannot write job log: {err}");
            *guard = None;
        }
    }
}

fn consume(
    stream: impl Read,
    tracker: &Progress,
    dry: bool,
    log: &Mutex<Option<JobLog>>,
) -> String {
    let mut reader = io::BufReader::new(stream);
    let mut data = String::new();
    if dry {
        let _ = reader.read_to_string(&mut data);
        record(log, data.as_bytes());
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
            if matches!(byte, b'\n' | b'\r') {
                line.push(b'\n');
                record(log, &line);
                line.pop();
            } else {
                record(log, &line);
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
fn complete_preview(path: &Path, webp: bool) -> io::Result<bool> {
    let mut file = fs::File::open(path)?;
    if webp {
        let mut header = [0; 12];
        file.read_exact(&mut header)?;
        let size = u32::from_le_bytes(header[4..8].try_into().unwrap());
        return Ok(&header[..4] == b"RIFF"
            && &header[8..] == b"WEBP"
            && size >= 4
            && file.metadata()?.len() >= 8 + u64::from(size));
    }
    let mut signature = [0; 8];
    file.read_exact(&mut signature)?;
    if &signature != b"\x89PNG\r\n\x1a\n" {
        return Ok(false);
    }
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
    (steps > 0.).then(|| ((f64::from(n) + 1.) * 100. / steps).round().min(95.))
}
#[derive(Default)]
pub(super) struct Previews {
    seen: HashSet<PathBuf>,
    has_animated: bool,
}
impl Previews {
    pub(super) fn poll(&mut self, dir: &Path, mut emit: impl FnMut(&str, Option<&Path>)) {
        let mut paths: Vec<_> = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.path())
            .filter(|p| {
                p.extension().is_some_and(|s| s == "png" || s == "webp") && !self.seen.contains(p)
            })
            .collect();
        paths.sort_by_key(|p| p.metadata().and_then(|m| m.modified()).ok());
        for path in paths {
            let webp = path.extension().is_some_and(|s| s == "webp");
            if complete_preview(&path, webp).unwrap_or(false) {
                let name = path.file_stem().unwrap().to_string_lossy();
                if webp || !self.has_animated {
                    emit(&name, Some(&path));
                    self.has_animated |= webp;
                } else if name.to_ascii_lowercase().contains("done") {
                    emit(&name, None);
                }
                self.seen.insert(path);
            }
        }
    }
}
pub fn run(mut cmd: Command, job: &str, cancel: &AtomicBool, plan: &Plan) -> Result<String> {
    ensure!(!cancel.load(Ordering::SeqCst), "Cancelled");
    let dir = plan.output.parent().context("Missing output directory")?;
    let log = Arc::new(Mutex::new(
        JobLog::create(&dir.join("run.log"))
            .map_err(|err| {
                eprintln!("Cannot create job log: {err}");
            })
            .ok(),
    ));
    let mut child = cmd
        .spawn()
        .with_context(|| format!("Cannot start {}", plan.exe.display()))?;
    #[cfg(windows)]
    let tree = windows::Job::attach(&child);
    progress(job, "starting", Some(0.), "Starting inference", None);
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let mut previews = Previews::default();
    let steps = plan.recipe["steps"].as_f64().unwrap_or_default();
    let tracker = Arc::new(Progress {
        job: job.to_owned(),
        last: Mutex::new(0.),
    });
    // Scoped threads would implicitly join even if a pipe escaped the process tree.
    let (tx, rx) = std::sync::mpsc::channel();
    for (index, pipe) in [Box::new(out) as Box<dyn Read + Send>, Box::new(err)]
        .into_iter()
        .enumerate()
    {
        let (tx, tracker, log) = (tx.clone(), tracker.clone(), log.clone());
        let dry = index == 0 && plan.dry;
        thread::spawn(move || {
            let data = consume(pipe, &tracker, dry, &log);
            let _ = tx.send((index, data));
        });
    }
    drop(tx);
    let status = loop {
        if cancel.load(Ordering::SeqCst) {
            break Err(anyhow::anyhow!("Cancelled"));
        }
        let status = child.try_wait();
        if let Some(dir) = &plan.preview {
            previews.poll(dir, |name, path| {
                tracker.emit("preview", preview_percent(name, steps), name, path);
            });
        }
        match status {
            Ok(Some(s)) => break Ok(s),
            Ok(None) => thread::sleep(Duration::from_millis(100)),
            Err(e) => break Err(e.into()),
        }
    };
    let mut streams = [String::new(), String::new()];
    let mut pending = 2;
    let mut drain = |timeout| {
        let deadline = Instant::now() + timeout;
        while pending > 0 {
            let Ok((index, data)) =
                rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            else {
                return false;
            };
            streams[index] = data;
            pending -= 1;
        }
        true
    };
    if status.is_err() || !drain(Duration::from_secs(2)) {
        terminate(
            &mut child,
            #[cfg(windows)]
            &tree,
        );
        drain(Duration::from_millis(300));
    }
    if let Some(writer) = log.lock().unwrap().take() {
        if let Err(err) = writer.finish() {
            eprintln!("Cannot finish job log: {err}");
        }
    }
    let status = status?;
    let [out, err] = streams;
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
}
