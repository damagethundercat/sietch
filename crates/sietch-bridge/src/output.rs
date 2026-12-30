//! Shapes responses for agents: offloads large bodies and formats structured errors.
use crate::http::Response;
use serde_json::{json, Map, Value};
use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Larger responses go to a file so that they do not flood an agent's context.
const INLINE_LIMIT: usize = 12 * 1024;
const PREVIEW_CHARS: usize = 600;

/// A failed command: exit code plus the JSON printed to stderr.
#[derive(Debug)]
pub struct Failure {
    pub exit: u8,
    pub body: Value,
}
impl Failure {
    pub fn new(exit: u8, code: &str, message: String, hint: Option<String>) -> Self {
        let mut error = json!({"code": code, "message": message});
        if let Some(hint) = hint {
            error["hint"] = json!(hint);
        }
        Self {
            exit,
            body: json!({ "error": error }),
        }
    }

    pub fn args(message: String) -> Self {
        let hint = "Run sietch-bridge <command> --help for usage.";
        Self::new(2, "invalid_args", message, Some(hint.into()))
    }

    pub fn io(e: &io::Error) -> Self {
        let message = crate::args::describe(e);
        match e.kind() {
            // Rejected before connecting: bad URL, token or slot.
            io::ErrorKind::InvalidInput => Self::new(
                2,
                "invalid_args",
                message,
                Some("Run this command inside an active Sietch session.".into()),
            ),
            io::ErrorKind::TimedOut => Self::new(
                6,
                "timeout",
                message,
                Some("The operation may still be running; check its state before retrying.".into()),
            ),
            io::ErrorKind::InvalidData => Self::new(
                6,
                "transport_error",
                message,
                Some(
                    "The request may have succeeded; check state before repeating a change.".into(),
                ),
            ),
            _ => Self::new(
                6,
                "transport_error",
                format!("Bridge connection failed: {message}"),
                Some(
                    "Check that Sietch is running, and check state before repeating a change."
                        .into(),
                ),
            ),
        }
    }

    /// Maps an HTTP error whose already redacted body is `text`. Other fields of a JSON body, such
    /// as `guide` and `guideRev`, stay at the top level where callers already look for them.
    pub fn http(res: &Response, text: &str, raw: bool, space: Option<&str>) -> Self {
        let mut fields = match serde_json::from_str(text) {
            Ok(Value::Object(fields)) => fields,
            _ => Map::new(),
        };
        let source = fields.remove("error");
        let detail = match &source {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Object(e)) if e.get("message").is_some_and(Value::is_string) => {
                e["message"].as_str().unwrap().to_owned()
            }
            Some(other) => other.to_string(),
            None => match fields.get("message") {
                Some(Value::String(s)) => s.clone(),
                _ if fields.is_empty() => text.trim().to_owned(),
                _ => String::new(),
            },
        };
        let rev = fields.get("guideRev").and_then(Value::as_str);
        let guide = detail == "prompt_guide_required" || rev.is_some();
        let (exit, code, hint) = match res.code {
            401 => (
                3,
                "unauthorized",
                Some(
                    "The bridge credentials are stale; run inside an active Sietch session.".into(),
                ),
            ),
            403 => (
                3,
                "forbidden",
                Some("This run may have ended, or its mode does not allow this command.".into()),
            ),
            404 => (
                5,
                "not_found",
                Some(
                    "Check the ID with sietch-bridge tools or sietch-bridge context --all.".into(),
                ),
            ),
            409 if guide => (
                4,
                "guide_required",
                Some(match rev {
                    Some(rev) => format!("Read the guide, then retry with --guide-rev {rev}"),
                    None => "Read the guide, then retry with its --guide-rev.".into(),
                }),
            ),
            409 => (
                4,
                "conflict",
                Some("Refresh the current state, then retry.".into()),
            ),
            _ => (1, "request_failed", None),
        };
        // The agent must see a required guide before it retries, so that always stays inline.
        let offloaded = (!raw && code != "guide_required")
            .then(|| offload(text, space))
            .flatten();
        let mut message = format!("HTTP {} {}", res.code, res.reason)
            .trim()
            .to_owned();
        if !detail.is_empty() {
            message += ": ";
            if offloaded.is_some() {
                message.extend(detail.chars().take(PREVIEW_CHARS));
            } else {
                message += &detail;
            }
        }
        let mut failure = Self::new(exit, code, message, hint);
        if let Some(stub) = offloaded {
            failure.body["details"] = stub;
        } else {
            // A structured server error may carry more than its message.
            if let Some(source @ (Value::Object(_) | Value::Array(_))) = source {
                failure.body["error"]["details"] = source;
            }
            failure.body.as_object_mut().unwrap().append(&mut fields);
        }
        failure
    }
}

/// 64-bit FNV-1a, enough to tell whether two outputs match.
fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, b| {
        (hash ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Saves already redacted `text` over the limit to a file and returns the stub describing it.
/// Returns `None` when it is small, or when no location is writable, so that nothing gets lost.
pub fn offload(text: &str, space: Option<&str>) -> Option<Value> {
    if text.len() <= INLINE_LIMIT {
        return None;
    }
    let digest = format!("{:016x}", fnv1a64(text.as_bytes()));
    let space = space
        .map(PathBuf::from)
        // Never recreate a deleted Space.
        .filter(|dir| dir.is_dir())
        .or_else(|| {
            // Runners strip SIETCH_SPACE_DIR, so detect a Space cwd so sandboxed agents can read it.
            std::env::current_dir()
                .ok()
                .filter(|dir| dir.join("board.json").is_file() || dir.join("scratch").is_dir())
        })
        .map(|dir| dir.join("scratch").join("bridge-outputs"));
    let path = space
        .into_iter()
        .chain([std::env::temp_dir().join("sietch-bridge-outputs")])
        .find_map(|dir| save(&dir, text).ok())?;
    Some(json!({
        "offloaded": true,
        "path": path.to_string_lossy(),
        "bytes": text.len(),
        "digest": digest,
        "preview": text.chars().take(PREVIEW_CHARS).collect::<String>(),
        "hint": "Full output saved to file. Read/filter it with a script or re-run with --raw.",
    }))
}

fn save(dir: &Path, text: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let is_json = serde_json::from_str::<Value>(text).is_ok();
    let ext = if is_json { "json" } else { "txt" };
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut attempt = 0u8;
    loop {
        let seed = format!("{}-{}-{attempt}", std::process::id(), now.as_nanos());
        let id = fnv1a64(seed.as_bytes()) as u32;
        let path = dir.join(format!("{}-{id:08x}.{ext}", now.as_millis()));
        match options.open(&path) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(text.as_bytes()) {
                    drop(file);
                    let _ = fs::remove_file(&path);
                    return Err(e);
                }
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && attempt < 8 => attempt += 1,
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_vectors() {
        assert_eq!(fnv1a64(b""), 0xcbf29ce484222325);
        assert_eq!(fnv1a64(b"a"), 0xaf63dc4c8601ec8c);
        assert_eq!(fnv1a64(b"foobar"), 0x85944171f73967e8);
    }

    #[test]
    fn offload_threshold_and_fallback() {
        assert!(offload(&"a".repeat(INLINE_LIMIT), None).is_none());
        // Multibyte text must be cut on a character boundary.
        let text = "한".repeat(INLINE_LIMIT / 3 + 1);
        let missing = std::env::temp_dir().join("sietch-bridge-no-such-space");
        for space in [None, missing.to_str()] {
            let stub = offload(&text, space).unwrap();
            let path = Path::new(stub["path"].as_str().unwrap());
            assert_eq!(path.extension().unwrap(), "txt");
            assert!(path.starts_with(std::env::temp_dir().join("sietch-bridge-outputs")));
            assert_eq!(fs::read_to_string(path).unwrap(), text);
            fs::remove_file(path).unwrap();
            assert_eq!(stub["bytes"], text.len());
            assert_eq!(stub["preview"], "한".repeat(PREVIEW_CHARS));
        }
        assert!(!missing.exists());
    }

    #[test]
    fn io_failures() {
        for (kind, exit, code) in [
            (io::ErrorKind::InvalidInput, 2, "invalid_args"),
            (io::ErrorKind::TimedOut, 6, "timeout"),
            (io::ErrorKind::ConnectionRefused, 6, "transport_error"),
            (io::ErrorKind::InvalidData, 6, "transport_error"),
        ] {
            let failure = Failure::io(&io::Error::new(kind, "why"));
            assert_eq!(failure.exit, exit);
            assert_eq!(failure.body["error"]["code"], code);
        }
    }
}
