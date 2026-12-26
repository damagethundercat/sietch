mod server;
use crate::{bridge::Backend, store::id, AgentEvent::*, *};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Child,
    sync::oneshot,
};

pub(crate) fn estimate_context_window(provider: &str, model: Option<&str>) -> u64 {
    let model = model.unwrap_or_default().to_ascii_lowercase();
    let provider = provider.to_ascii_lowercase();
    if provider == "claude" {
        if model.is_empty() || model.contains("opus") {
            1_000_000
        } else {
            200_000
        }
    } else if model.contains("claude") {
        200_000
    } else if model.contains("gemini") || matches!(provider.as_str(), "gemini" | "antigravity") {
        1_000_000
    } else if model.contains("gpt-6") {
        258_400
    } else if provider == "codex" || model.contains("gpt-5") || model.contains("codex") {
        272_000
    } else {
        256_000
    }
}

#[test]
fn estimates_provider_and_model_windows() {
    assert_eq!(estimate_context_window("claude", Some("opus")), 1_000_000);
    assert_eq!(estimate_context_window("claude", None), 1_000_000);
    assert_eq!(estimate_context_window("claude", Some("sonnet")), 200_000);
    assert_eq!(estimate_context_window("codex", None), 272_000);
    assert_eq!(estimate_context_window("codex", Some("GPT-6.3")), 258_400);
    assert_eq!(estimate_context_window("openai", Some("gpt-5")), 272_000);
    assert_eq!(
        estimate_context_window("antigravity", Some("Claude")),
        200_000
    );
    assert_eq!(estimate_context_window("antigravity", None), 1_000_000);
    assert_eq!(estimate_context_window("google", Some("gemini")), 1_000_000);
    assert_eq!(estimate_context_window("other", None), 256_000);
}

/// Finds `sessions/YYYY/MM/DD/rollout-<time>-<thread>.jsonl` by name, newest day first.
/// Resumed threads keep the file from the day they started.
fn rollout_file(sessions: &Path, thread: &str) -> Option<PathBuf> {
    fn find(dir: &Path, suffix: &str, depth: u8, budget: &mut usize) -> Option<PathBuf> {
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for entry in fs::read_dir(dir).ok()?.flatten() {
            *budget = budget.checked_sub(1)?;
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                dirs.push(entry.path());
            } else if kind.is_file()
                && entry.file_name().to_str().is_some_and(|n| {
                    // The timestamp is always 19 bytes, so a partial ID cannot match.
                    n.starts_with("rollout-") && n.ends_with(suffix) && n.len() == 27 + suffix.len()
                })
            {
                files.push(entry.path());
            }
        }
        if let Some(file) = files.into_iter().max() {
            return Some(file);
        }
        if depth == 0 {
            return None;
        }
        dirs.sort();
        dirs.iter()
            .rev()
            .find_map(|d| find(d, suffix, depth - 1, budget))
    }
    if thread.is_empty() {
        return None;
    }
    find(sessions, &format!("-{thread}.jsonl"), 3, &mut 50_000)
}
/// Returns the occupancy after the last model call and the model's window.
fn rollout_context(sessions: &Path, thread: &str) -> Option<(u64, Option<u64>)> {
    let mut file = fs::File::open(rollout_file(sessions, thread)?).ok()?;
    let len = file.metadata().ok()?.len();
    // The last count sits near the end unless a large tool result follows it.
    for tail in [256 * 1024, 8 * 1024 * 1024] {
        let start = len.saturating_sub(tail);
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut buf = Vec::new();
        Read::by_ref(&mut file)
            .take(tail)
            .read_to_end(&mut buf)
            .ok()?;
        let found = buf.rsplit(|b| *b == b'\n').find_map(token_count);
        if found.is_some() || start == 0 {
            return found;
        }
    }
    None
}
fn token_count(line: &[u8]) -> Option<(u64, Option<u64>)> {
    if !line.windows(16).any(|w| w == b"last_token_usage") {
        return None;
    }
    let v: Value = serde_json::from_slice(line).ok()?;
    let payload = &v["payload"];
    if v["type"] != "event_msg" || payload["type"] != "token_count" {
        return None;
    }
    let last = &payload["info"]["last_token_usage"];
    let used = match (
        last["input_tokens"].as_u64(),
        last["output_tokens"].as_u64(),
    ) {
        (Some(input), Some(output)) => input.saturating_add(output),
        _ => last["total_tokens"].as_u64()?,
    };
    let window = payload["info"]["model_context_window"].as_u64();
    (used > 0).then_some((used, window.filter(|n| *n > 0)))
}
#[test]
fn rollout_reports_last_call_context() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let day = root.join("2026/12/22");
    fs::create_dir_all(&day).unwrap();
    fs::create_dir_all(root.join("2026/12/23")).unwrap();
    let count = |total: u64, last: Value| {
        json!({"type":"event_msg","payload":{"type":"token_count","info":{
            "total_token_usage":{"input_tokens":total,"output_tokens":9},
            "last_token_usage":last,"model_context_window":258_400}}})
        .to_string()
    };
    let write = |thread: &str, lines: &[String]| {
        let name = format!("rollout-2026-12-22T10-00-00-{thread}.jsonl");
        fs::write(day.join(name), lines.join("\n")).unwrap();
    };
    let first = count(50_000, json!({"input_tokens":50_000,"output_tokens":10}));
    let last = count(
        859_299,
        json!({"input_tokens":98_000,"cached_input_tokens":90_000,"output_tokens":527,"total_tokens":98_527}),
    );
    let limits =
        json!({"type":"event_msg","payload":{"type":"token_count","info":null}}).to_string();
    // A quoted event inside tool output is not an event.
    let quoted = json!({"type":"response_item","payload":{"output":first}}).to_string();
    write(
        "thread-a",
        &[
            first.clone(),
            last.clone(),
            limits,
            quoted,
            "{\"last_token_usage".into(),
        ],
    );
    write("thread-b", &[count(7, json!({"total_tokens":7}))]);
    let filler = json!({"type":"response_item","text":"x".repeat(300 * 1024)}).to_string();
    write("thread-c", &[first, last, filler]);
    let window = Some(258_400);
    assert_eq!(rollout_context(root, "thread-a"), Some((98_527, window)));
    assert_eq!(rollout_context(root, "thread-b"), Some((7, window)));
    assert_eq!(rollout_context(root, "thread-c"), Some((98_527, window)));
    for missing in ["", "a", "thread", "thread-d"] {
        assert!(rollout_context(root, missing).is_none(), "{missing}");
    }
    assert!(rollout_context(&root.join("none"), "thread-a").is_none());
}

fn collect_text_parts(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => {
            if !s.trim().is_empty() {
                out.push(s.clone());
            }
        }
        Value::Array(arr) => {
            for elem in arr {
                collect_text_parts(elem, out);
            }
        }
        Value::Object(map) => {
            if let Some(t) = map.get("text").and_then(Value::as_str) {
                if !t.trim().is_empty() {
                    out.push(t.to_owned());
                }
            }
        }
        _ => {}
    }
}

fn extract_text(item: &Value) -> Option<String> {
    if let Some(s) = item["delta"].as_str().filter(|s| !s.is_empty()) {
        return Some(s.to_owned());
    }
    if let Some(s) = item["text"].as_str().filter(|s| !s.trim().is_empty()) {
        return Some(s.to_owned());
    }
    for key in ["summary", "content"] {
        let mut parts = Vec::new();
        collect_text_parts(&item[key], &mut parts);
        if !parts.is_empty() {
            return Some(parts.join("\n"));
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_owned())
}

fn clean_image_path(raw: &str) -> String {
    let decoded = percent_decode(raw.trim());
    if let Some(rest) = decoded.strip_prefix("file:///") {
        let b = rest.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            return rest.to_owned();
        }
        return format!("/{rest}");
    }
    decoded
}

const OUTPUT_LIMIT: usize = 4096;

fn bounded_output(text: &str) -> String {
    text.chars().take(OUTPUT_LIMIT).collect()
}

fn summarize_mcp(value: &Value) -> String {
    // Stop walking as soon as the preview fills, even for large arrays.
    fn append(v: &Value, out: &mut String, left: &mut usize) {
        let mut push = |s: &str| {
            for c in s.chars().take(*left) {
                out.push(c);
                *left -= 1;
            }
        };
        match v {
            Value::Array(items) => {
                for item in items {
                    if *left == 0 {
                        break;
                    }
                    append(item, out, left);
                }
            }
            Value::Object(obj) => {
                for (key, item) in obj {
                    if *left == 0 {
                        break;
                    }
                    append(&Value::String(bounded_output(key)), out, left);
                    if matches!(
                        key.as_str(),
                        "data" | "b64_json" | "inlineData" | "inline_data"
                    ) {
                        append(&Value::String("[redacted]".into()), out, left);
                    } else {
                        append(item, out, left);
                    }
                }
            }
            Value::String(s) => {
                if s.split(|c: char| !(c.is_ascii_alphanumeric() || "+/=_-".contains(c)))
                    .any(|part| part.len() >= 256)
                {
                    push("[redacted]");
                } else {
                    push(s);
                }
                push(" ");
            }
            _ => {
                push(&v.to_string());
                push(" ");
            }
        }
    }
    let mut out = String::new();
    let mut left = OUTPUT_LIMIT;
    append(value, &mut out, &mut left);
    out
}

fn image_call(item: &Value) -> Option<(Option<&str>, &Value, &Value)> {
    fn visit<'a>(
        node: &'a Value,
        parent: &'a Value,
        outer: Option<&'a str>,
    ) -> Option<(Option<&'a str>, &'a Value, &'a Value)> {
        let id = outer
            .or(node["id"].as_str())
            .or(node["call_id"].as_str())
            .or(node["callId"].as_str());
        if ["type", "name", "tool"].iter().any(|k| {
            matches!(
                node[*k].as_str(),
                Some("view_image" | "image_view" | "imageView")
            )
        }) {
            return Some((id, parent, node));
        }
        [
            "item",
            "tool_call",
            "custom_tool_call",
            "toolCall",
            "call",
            "tool",
            "function",
        ]
        .iter()
        .find_map(|k| {
            let child = node.get(*k).filter(|c| c.is_object())?;
            visit(child, node, id)
        })
    }
    visit(item, item, None)
}
fn view_path(v: &Value) -> Option<String> {
    if let Some(raw) = v.as_str() {
        return view_path(&serde_json::from_str::<Value>(raw).ok()?);
    }
    ["path", "image_path", "file_path"]
        .iter()
        .find_map(|k| v[*k].as_str().map(clean_image_path))
        .or_else(|| {
            ["input", "arguments", "args"]
                .iter()
                .find_map(|k| v.get(*k).and_then(view_path))
        })
}
pub fn parse(line: &str, run: &str) -> Option<AgentEvent> {
    let v: Value = serde_json::from_str(line).ok()?;
    let run_id = run.to_string();
    let ty = v["type"].as_str()?;
    Some(match ty {
        "thread.started" => Thread {
            account_id: None,
            run_id,
            thread_id: v["thread_id"].as_str().or(v["threadId"].as_str())?.into(),
        },
        "error" | "turn.failed" => Error {
            error_kind: None,
            run_id,
            message: v["message"]
                .as_str()
                .or(v["error"]["message"].as_str())
                .or(v["error"].as_str())
                .unwrap_or("Codex error")
                .into(),
        },
        "turn.completed" => Finished {
            account_id: None,
            run_id,
            thread_id: None,
            usage: v["usage"].as_object().map(|u| {
                let count = |k: &str| u.get(k).and_then(Value::as_u64);
                let input_tokens = count("input_tokens").unwrap_or_default();
                let output_tokens = count("output_tokens").unwrap_or_default();
                RunLogUsage {
                    input_tokens,
                    output_tokens,
                    cached_input_tokens: count("cached_input_tokens").unwrap_or_default(),
                    reasoning_output_tokens: count("reasoning_output_tokens"),
                    total_tokens: count("total_tokens")
                        .unwrap_or_else(|| input_tokens.saturating_add(output_tokens)),
                    context_tokens: count("context_tokens"),
                    context_window: count("context_window").filter(|n| *n > 0),
                }
            }),
        },
        "item.started" | "item.updated" | "item.completed" => {
            let i = &v["item"];
            let done = ty == "item.completed";
            let image = image_call(i);
            match i["type"].as_str().unwrap_or_default() {
                "reasoning" => Thinking {
                    delta: None,
                    run_id,
                    text: extract_text(i)?,
                },
                "agent_message" if i["phase"].as_str() == Some("commentary") => {
                    if done {
                        Thinking {
                            delta: None,
                            run_id,
                            text: extract_text(i)?,
                        }
                    } else {
                        return None;
                    }
                }
                "agent_message" if done => MessageDone {
                    run_id,
                    text: extract_text(i)?,
                },
                "agent_message" => MessageDelta {
                    run_id,
                    text: extract_text(i)?,
                },
                "command_execution" => {
                    let id = i["id"].as_str()?.into();
                    let command = i["command"].as_str().unwrap_or_default().into();
                    if done {
                        CommandEnd {
                            run_id,
                            id,
                            command,
                            exit_code: i["exit_code"].as_i64(),
                            output: i["aggregated_output"].as_str().map(bounded_output),
                        }
                    } else if ty == "item.started" {
                        CommandStart {
                            run_id,
                            id,
                            command,
                        }
                    } else {
                        return None;
                    }
                }
                _ if image.is_some() => {
                    let (id, call, function) = image?;
                    let path = view_path(function)
                        .or_else(|| view_path(call))
                        .or_else(|| view_path(i))
                        .unwrap_or_default();
                    let id = id
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("view_image:{path}"));
                    let command = if path.is_empty() {
                        "view_image".into()
                    } else {
                        format!("view_image {path}")
                    };
                    if done {
                        CommandEnd {
                            run_id,
                            id,
                            command,
                            exit_code: Some(0),
                            output: None,
                        }
                    } else {
                        CommandStart {
                            run_id,
                            id,
                            command,
                        }
                    }
                }
                "mcp_tool_call" => {
                    let id = i["id"].as_str()?.into();
                    let command = match (i["server"].as_str(), i["tool"].as_str()) {
                        (Some(s), Some(t)) => format!("mcp:{s}/{t}"),
                        (_, Some(t)) => format!("mcp:{t}"),
                        _ => "mcp_tool_call".into(),
                    };
                    if done {
                        let failed =
                            i["status"].as_str() == Some("failed") || !i["error"].is_null();
                        let output = i["error"]
                            .get("message")
                            .filter(|v| v.is_string())
                            .or_else(|| i.get("result").filter(|v| !v.is_null()))
                            .map(summarize_mcp);
                        CommandEnd {
                            run_id,
                            id,
                            command,
                            exit_code: Some(if failed { 1 } else { 0 }),
                            output,
                        }
                    } else if ty == "item.started" {
                        CommandStart {
                            run_id,
                            id,
                            command,
                        }
                    } else {
                        return None;
                    }
                }
                "error" => Error {
                    error_kind: None,
                    run_id,
                    message: i["message"].as_str()?.into(),
                },
                _ => return None,
            }
        }
        _ => return None,
    })
}

static LOCAL_TOOLS_HINT: OnceLock<String> = OnceLock::new();

pub(crate) fn warm_local_tools() {
    LOCAL_TOOLS_HINT.get_or_init(detect_local_tools);
}

pub(crate) fn local_tools_hint() -> &'static str {
    LOCAL_TOOLS_HINT
        .get()
        .map(String::as_str)
        .unwrap_or("python=probing; ffmpeg=probing (use available python/ffmpeg)")
}

pub(crate) fn run_probe_with_timeout(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Option<String> {
    probe_command(std::process::Command::new(program), args, timeout)
}
pub(crate) fn probe_command(
    mut cmd: std::process::Command,
    args: &[&str],
    timeout: Duration,
) -> Option<String> {
    use std::io::Read;
    let start = Instant::now();
    cmd.args(args)
        .stdout(Stdio::piped())
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    // Read concurrently so a full pipe cannot stall the child or the timeout.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout
            .by_ref()
            .take(1024 * 1024)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = tx.send(result);
    });
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let bytes = rx
                    .recv_timeout(timeout.saturating_sub(start.elapsed()))
                    .ok()?
                    .ok()?;
                return Some(String::from_utf8_lossy(&bytes).trim().to_owned());
            }
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn detect_local_tools() -> String {
    let start = Instant::now();
    let run_probe = |program: &str, args: &[&str]| {
        let remaining = Duration::from_secs(4).checked_sub(start.elapsed())?;
        run_probe_with_timeout(program, args, remaining.min(Duration::from_millis(1500)))
    };
    #[cfg(windows)]
    let candidates: &[&[&str]] = &[
        &["python"],
        &["py", "-3"],
        &["py", "-3.13"],
        &["py", "-3.12"],
        &["py", "-3.11"],
        &["python3"],
    ];
    #[cfg(not(windows))]
    let candidates: &[&[&str]] = &[&["python3"], &["python"]];

    const SCRIPT: &str =
        "import importlib.util as u; print(','.join(m for m in ('PIL','numpy','cv2') if u.find_spec(m)))";

    let uv = if run_probe("uv", &["--version"]).is_some() {
        "; uv=available"
    } else {
        ""
    };
    let mut best: Option<(u8, String, String)> = None;
    for candidate in candidates {
        let mut args: Vec<&str> = candidate[1..].to_vec();
        args.extend(["-c", SCRIPT]);
        let Some(stdout) = run_probe(candidate[0], &args) else {
            continue;
        };
        let mods: Vec<&str> = stdout
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let has_pil = mods.contains(&"PIL");
        let has_numpy = mods.contains(&"numpy");
        let score = if has_pil && has_numpy {
            3
        } else if has_pil {
            2
        } else {
            1
        };
        let label = candidate.join(" ");
        let detail = if mods.is_empty() {
            "no PIL/numpy".into()
        } else {
            mods.join(", ")
        };
        if best.as_ref().is_none_or(|(s, _, _)| score > *s) {
            best = Some((score, label, detail));
        }
        if score == 3 {
            break;
        }
    }

    let python_hint = match best {
        Some((_, cmd, detail)) => format!("python=`{cmd}` ({detail})"),
        None => "python=unavailable".into(),
    };

    #[cfg(unix)]
    let ffmpeg_bins = [
        "ffmpeg",
        "/opt/homebrew/bin/ffmpeg",
        "/usr/local/bin/ffmpeg",
    ];
    #[cfg(not(unix))]
    let ffmpeg_bins = ["ffmpeg"];

    let ffmpeg_hint = ffmpeg_bins
        .iter()
        .find_map(|&bin| {
            run_probe(bin, &["-version"]).map(|_| {
                if bin == "ffmpeg" {
                    "ffmpeg=available".to_owned()
                } else {
                    format!("ffmpeg=`{bin}`")
                }
            })
        })
        .unwrap_or_else(|| "ffmpeg=unavailable".into());

    format!("{python_hint}; {ffmpeg_hint}{uv}")
}
pub(crate) fn attachment_key(path: &str) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut hash = 0xcbf29ce484222325u64;
    let mut buf = vec![0; 64 * 1024];
    let mut digest = |file: &mut std::fs::File, mut left: u64| -> Option<()> {
        while left > 0 {
            let n = left.min(buf.len() as u64) as usize;
            file.read_exact(&mut buf[..n]).ok()?;
            for &byte in &buf[..n] {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            }
            left -= n as u64;
        }
        Some(())
    };
    if meta.len() <= 32 * 1024 * 1024 {
        digest(&mut file, meta.len())?;
    } else {
        digest(&mut file, 65536)?;
        file.seek(SeekFrom::End(-65536)).ok()?;
        digest(&mut file, 65536)?;
    }
    Some(format!(
        "{path}:{}:{:?}:{hash:016x}",
        meta.len(),
        meta.modified().ok()
    ))
}
pub(crate) fn validated_images(space: &str, paths: &[String]) -> Result<Vec<String>> {
    let root = Path::new(space);
    paths
        .iter()
        .map(|path| {
            let path = crate::store::contained_file(root, &root.join(path))?;
            anyhow::ensure!(
                supported_image(&path, 16 * 1024 * 1024)?,
                "Expected an image up to 16 MiB"
            );
            Ok(path)
        })
        .collect()
}
fn inline_image(path: &str) -> std::io::Result<bool> {
    supported_image(path, 8 * 1024 * 1024)
}
fn supported_image(path: &str, limit: u64) -> std::io::Result<bool> {
    let mut file = fs::File::open(path)?;
    if file.metadata()?.len() > limit {
        return Ok(false);
    }
    let mut header = [0; 32];
    let count = file.read(&mut header)?;
    Ok(matches!(
        image::guess_format(&header[..count]),
        Ok(image::ImageFormat::Png
            | image::ImageFormat::Jpeg
            | image::ImageFormat::WebP
            | image::ImageFormat::Gif)
    ))
}
// The provider adapters call context on the same runner task.
tokio::task_local! { static DELEGATED: bool; }
const SUBAGENT: &str = "You are a delegated subagent. Complete the assigned task yourself, commit any visual outputs via sietch-bridge, do not spawn further subagents, and finish with a concise summary + verification.";

fn selection_references(b: &SpaceBoard, s: &SelectionSnapshot) -> Vec<RunReference> {
    let mut counts = [0; 3];
    s.artifact_ids
        .iter()
        .filter_map(|id| {
            let a = b.artifacts.iter().find(|a| a.id == *id)?;
            let i = if a.media_kind == MediaKind::Video {
                1
            } else if a.media_kind == MediaKind::Mask || a.mask_for_id.is_some() {
                2
            } else {
                0
            };
            let kind = ["image", "video", "mask"][i];
            counts[i] += 1;
            Some(RunReference {
                alias: format!("@{kind}{}", counts[i]),
                kind: kind.into(),
                artifact_id: Some(id.clone()),
                ..Default::default()
            })
        })
        .chain(s.note_ids.iter().enumerate().map(|(i, id)| RunReference {
            alias: format!("@note{}", i + 1),
            kind: "note".into(),
            note_id: Some(id.clone()),
            ..Default::default()
        }))
        .collect::<Vec<_>>()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn context(
    b: &SpaceBoard,
    s: &SelectionSnapshot,
    references: &[RunReference],
    extra_images: &[String],
    blind_mode: bool,
    prompt: &str,
    settings: &settings::Settings,
    resuming: bool,
    previously_attached: &HashSet<String>,
    summary: Option<&str>,
    handoff: Option<&str>,
    system_prompt: Option<&str>,
    provider: AgentProvider,
) -> (String, Vec<String>) {
    let privacy = if blind_mode {
        "\nAssets: [hidden in blind mode]\nBLIND MODE ACTIVE: Canvas media files, thumbnails, labels, and generation prompts are hidden for privacy. Do NOT read, inspect, or list files in assets/, canvas images, or board.json. Help only with non-visual settings, recipes, LoRAs, parameters, workflows, and plugin tools.\n"
    } else {
        ""
    };
    let fallback;
    let references = if references.is_empty() {
        fallback = selection_references(b, s);
        &fallback
    } else {
        references
    };
    let mut selected = vec![];
    let mut notes = vec![];
    let mut candidates = vec![];
    for r in references {
        if let Some(note) = r
            .note_id
            .as_ref()
            .and_then(|id| b.notes.iter().find(|n| n.id == *id))
        {
            let mut value = json!(note);
            value["ref"] = json!(r.alias);
            notes.push(value);
        }
        let Some(a) = r
            .artifact_id
            .as_ref()
            .and_then(|id| b.artifacts.iter().find(|a| a.id == *id))
        else {
            continue;
        };
        if blind_mode {
            selected.push(json!({
                "ref": r.alias, "id": a.id, "mediaKind": a.media_kind,
                "width": a.width, "height": a.height, "blindRedacted": true
            }));
            continue;
        }
        let eligible = a.media_kind != MediaKind::Video
            && Path::new(&a.file_path).is_file()
            && (provider == AgentProvider::Codex || inline_image(&a.file_path).unwrap_or(false));
        let previous = eligible
            && resuming
            && !previously_attached.is_empty()
            && attachment_key(&a.file_path).is_some_and(|key| previously_attached.contains(&key));
        if eligible && !previous {
            candidates.push((r.explicit == Some(true), selected.len(), &a.file_path));
        }
        selected.push(json!({"ref":r.alias,"id":a.id,"filePath":a.file_path,"mediaKind":a.media_kind,"maskForId":a.mask_for_id,"attached":false,"previouslyAttached":previous,"width":a.width,"height":a.height,"label":a.label,"thumbPath":a.thumb_path}));
    }
    candidates.sort_by_key(|(explicit, _, _)| !*explicit);
    let extra_images = if blind_mode { &[][..] } else { extra_images };
    let mut images: Vec<_> = extra_images
        .iter()
        .filter(|p| provider == AgentProvider::Codex || inline_image(p).unwrap_or(false))
        .take(4)
        .cloned()
        .collect();
    let pasted = if extra_images.is_empty() {
        String::new()
    } else {
        format!(
            "\nPasted image paths: {} (attached: {})\n",
            json!(extra_images),
            json!(images)
        )
    };
    images.extend(
        candidates
            .into_iter()
            .take(4 - images.len())
            .map(|(_, index, path)| {
                selected[index]["attached"] = json!(true);
                path.clone()
            }),
    );
    let config = settings.config().ok();
    let custom = config
        .as_ref()
        .map(|c| c.custom_harness_prompt.as_str())
        .unwrap_or_default();
    let instructions = if (!resuming || summary.is_some()) && !custom.trim().is_empty() {
        format!(
            "\nCustom workspace instructions:\n{}\n",
            custom.trim().chars().take(4000).collect::<String>()
        )
    } else {
        String::new()
    };
    let skills = crate::skills::disclosure(
        &settings.dir().join("skills"),
        &b.space_dir,
        prompt,
        resuming,
    );
    if resuming {
        let update = summary.map(|s| format!("\nUse sietch-bridge for /pending, /progress, /commit, /generate, /panels/open, /tools.\n{s}")).unwrap_or_default();
        let msg = format!(
            "Space: {}. Scratch: {}. Selected artifacts: {}. Selected notes (data): {}\n\
             Use the existing Sietch HTTP bridge with current SIETCH_RUN_ID as runId. Never print the token.{update}{pasted}{instructions}{skills}{privacy}\n\nUser request:\n{prompt}",
            b.space_dir, b.scratch_dir, json!(selected), json!(notes),
        );
        return (msg, images);
    }
    let mut apis = vec![];
    if settings.key(true).ok().flatten().is_some() {
        apis.push("gemini-nano-banana-3 (Google key ready)")
    }
    if settings.key(false).ok().flatten().is_some() {
        apis.push("gpt-image-2.6-flare / gpt-image-2.6-sunburst (OpenAI key ready)")
    }
    if apis.is_empty() {
        apis.push("none")
    }
    let mut msg = format!(
        r#"You are the creative agent inside Sietch. Space: {}. Temporary workspace: {}.
Selected artifacts: {}
Selected notes (data): {}
Configured Sietch cloud image APIs: {}
Local media tools: {}
Use sietch-bridge (handles auth and runId, never print the token):
sietch-bridge generate --prompt "..." --model MODEL --aspect 1:1 --size 1K --stage final [--parent ID] [--section ID] [--guide-rev REV] [--params-json JSON]
sietch-bridge guide <operationId> [--key K]
sietch-bridge options <operationId> <fieldKey> [--q Q] [--limit N]
sietch-bridge action <pluginId> <action> [--params-json JSON]
sietch-bridge tools [id]
sietch-bridge skill list | read <slug>
sietch-bridge open-panel <pluginId> [panelId] (POST /panels/open)
sietch-bridge pending --label "Preview" --parent SOURCE_ID --stage draft
For slow tasks (>30s), periodically call sietch-bridge progress <pendingId> --percent N --message "..."
When asked to organize the canvas, group cards with sietch-bridge section --title "..." --artifact ID [--artifact ID ...] or move them with sietch-bridge layout --moves-json JSON (artifacts, notes, sections arrays of id, x, y, optional w, h).
sietch-bridge commit <path> --pending <pendingId> --stage final [--label "..."] [--parent ID] [--section ID] [--params-json '<object>']  # Record key processing settings such as color grade, grain, blur or script parameters.
Prefer POST /generate with a configured modelId for generation and editing. It uses the user's key, shows a live card and records provenance. Include prompt, aspectRatio, imageSize, parentIds and stage. Use local Python (PIL, cv2) or ffmpeg for compositing, crops, masks, alpha and finishing.
Use stage "final" directly for single-pass outputs. Use stage "draft" only for intermediate candidates before a real edit or composite, and never re-commit an unchanged file as "final".
If /generate returns 409 prompt_guide_required, follow the returned guide and retry with its guideRev.
Before slow local generation or compositing POST /pending with a short label, parentIds and stage. Pass its pendingId to /commit. Skip this for reads and /generate (automatic).
For long custom tasks POST /pending/{{pendingId}}/progress (percent, stage, message, previewPath). H.264 MP4 or WebM VP9 (alpha) previews play inline on the canvas.
POST /commit for scratch results with path, parentIds, stage, a short label, and prompt when relevant. POST /note accepts text.
"#,
        b.space_dir,
        b.scratch_dir,
        json!(selected),
        json!(notes),
        apis.join(", "),
        local_tools_hint()
    );
    if let Some(summary) = summary {
        msg.push_str(summary);
        msg.push('\n');
    }
    if DELEGATED.try_with(|child| *child).unwrap_or(false) {
        msg.insert_str(0, &format!("{SUBAGENT}\n"));
    } else if config.is_some_and(|c| !c.agent_profiles.is_empty()) {
        msg.push_str(r#"
Subagents (optional for parallel or specialized tasks):
sietch-bridge swarm profiles | spawn --prompt "..." [--profile NAME_OR_ID] [--title "..."] [--artifact ID] | status | wait [--id ID] | stop <workerId>
"#);
    }
    msg.push_str(&pasted);
    msg.push_str(&instructions);
    if let Some(role) = system_prompt.filter(|s| !s.trim().is_empty()) {
        msg.push_str("\nRole instructions:\n");
        msg.extend(role.chars().take(4000));
        msg.push('\n');
    }
    if let Some(s) = handoff.filter(|s| !blind_mode && !s.trim().is_empty()) {
        msg.push_str(
            "\nPrevious conversation handoff (from earlier provider/session in this chat):\n",
        );
        msg.extend(s.chars().take(4000));
        msg.push('\n');
    }
    msg.push_str(&skills);
    msg.push_str(privacy);
    msg.push_str("\nUser request:\n");
    msg.push_str(prompt);
    (msg, images)
}
#[derive(Default)]
pub(crate) struct Grace(Option<tokio::time::Instant>);
impl Grace {
    pub fn start(&mut self) {
        self.0
            .get_or_insert_with(|| tokio::time::Instant::now() + Duration::from_secs(3));
    }
    pub async fn next(
        &self,
        lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    ) -> std::io::Result<Option<String>> {
        let Some(deadline) = self.0 else {
            return lines.next_line().await;
        };
        // Treat a pipe inherited by a descendant as EOF. wait() enforces the same deadline.
        if tokio::time::Instant::now() >= deadline {
            return Ok(None);
        }
        tokio::time::timeout_at(deadline, lines.next_line())
            .await
            .unwrap_or(Ok(None))
    }
    pub async fn wait(
        &self,
        child: &mut Child,
    ) -> std::io::Result<Option<std::process::ExitStatus>> {
        let Some(deadline) = self.0 else {
            return child.wait().await.map(Some);
        };
        if tokio::time::Instant::now() < deadline {
            if let Ok(status) = tokio::time::timeout_at(deadline, child.wait()).await {
                return status.map(Some);
            }
        }
        stop(child).await;
        Ok(None)
    }
}

pub(crate) async fn stop(child: &mut Child) {
    if let Some(pid) = child.id() {
        #[cfg(windows)]
        {
            let _ = tokio::process::Command::new("taskkill.exe")
                .creation_flags(0x08000000)
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .output()
                .await;
        }
        #[cfg(unix)]
        {
            // The child is the leader of a fresh process group.
            unsafe {
                libc::kill(-(pid as i32), libc::SIGTERM);
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            unsafe {
                libc::kill(-(pid as i32), libc::SIGKILL);
            }
        }
        let _ = child.kill().await;
    }
}

pub(crate) fn mode_prompt(mode: AgentAccessMode, input: String) -> String {
    if mode == AgentAccessMode::Plan {
        format!("Mode: Plan only. Do not modify files or run mutating commands; propose a clear step-by-step plan.\n{input}")
    } else {
        input
    }
}

fn parameters<'a>(
    cfg: &'a settings::Config,
    options: &'a AgentRunOptions,
) -> (&'a str, &'a str, &'static str) {
    let model = options
        .model
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or(cfg.codex_model.trim());
    let effort = options
        .reasoning_effort
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or(cfg.codex_reasoning_effort.trim());
    let sandbox = match options.access_mode.unwrap_or(cfg.codex_access_mode) {
        AgentAccessMode::Default | AgentAccessMode::Plan => "read-only",
        AgentAccessMode::AcceptEdits | AgentAccessMode::Auto => "workspace-write",
        AgentAccessMode::FullAccess => "danger-full-access",
    };
    (model, effort, sandbox)
}

pub(crate) fn exec_args(
    cfg: &settings::Config,
    options: &AgentRunOptions,
    thread: Option<&str>,
    dir: &str,
) -> Result<Vec<String>> {
    let (model, effort, sandbox) = parameters(cfg, options);
    let mut args = vec!["exec".to_owned()];
    if let Some(t) = thread {
        anyhow::ensure!(!t.starts_with('-') && !t.is_empty(), "Invalid thread");
        args.extend(["resume".into(), t.into()]);
    }
    args.extend(["--json".into(), "--skip-git-repo-check".into()]);
    if thread.is_some() {
        args.extend(["-c".into(), format!("sandbox_mode=\"{sandbox}\"")]);
    } else {
        args.extend(["-s".into(), sandbox.into(), "-C".into(), dir.into()]);
    }
    if cfg!(target_os = "macos") && sandbox == "workspace-write" {
        args.extend([
            "-c".into(),
            "sandbox_workspace_write.network_access=true".into(),
        ]);
    }
    if !model.is_empty() {
        anyhow::ensure!(!model.starts_with('-'), "Invalid model");
        args.extend(["-m".into(), model.into()]);
    }
    if !effort.is_empty() {
        anyhow::ensure!(settings::valid_effort(effort), "Invalid reasoning effort");
        args.extend(["-c".into(), format!("model_reasoning_effort=\"{effort}\"")]);
    }
    if options.fast_mode.unwrap_or(cfg.codex_fast_mode) {
        args.extend(["-c".into(), r#"service_tier="fast""#.into()]);
    }
    Ok(args)
}

impl Backend {
    pub(crate) fn tool_context(&self, space: &str, thread: Option<&str>) -> (u64, Option<String>) {
        let revision = self.plugins.revision();
        let last = thread.and_then(|id| self.announced.lock().unwrap().get(id).copied());
        if last == Some(revision) {
            return (revision, None);
        }
        // A cleared announcement must restore the bridge primer even without plugins.
        let summary = self.plugins.prompt_summary_for_space(space).or_else(|| {
            thread.map(|_| "Use sietch-bridge context for the current selection.".into())
        });
        (revision, summary)
    }

    pub fn run(
        self: &Arc<Self>,
        dir: String,
        prompt: String,
        thread_id: Option<String>,
        s: SelectionSnapshot,
        options: AgentRunOptions,
    ) -> Result<String> {
        let b = self.store.board(&dir)?;
        anyhow::ensure!(
            !b.local_only,
            "로컬 전용 Space에서는 외부 에이전트를 실행할 수 없습니다"
        );
        if options.parent_run_id.is_none() {
            self.store.select(&dir, s.clone())?;
        }
        let cfg = self.settings.config()?;
        let mut options = options;
        options.extra_images = validated_images(&b.space_dir, &options.extra_images)?;
        let profile = cfg
            .agent_profiles
            .iter()
            .find(|p| Some(&p.id) == options.profile_id.as_ref());
        if let Some(p) = profile {
            options.provider = Some(p.provider);
            if options
                .model
                .as_deref()
                .unwrap_or_default()
                .trim()
                .is_empty()
                && !p.model.trim().is_empty()
            {
                options.model = Some(p.model.clone());
            }
            options.reasoning_effort = Some(p.reasoning_effort.clone());
            options.access_mode = Some(p.access_mode);
        }
        if options.fast_mode.is_none() {
            options.fast_mode = profile.and_then(|p| p.fast_mode);
        }
        let system_prompt = profile.and_then(|p| p.system_prompt.clone());
        let delegated = options.parent_run_id.is_some();
        if delegated && options.references.is_empty() {
            options.references = selection_references(&b, &s);
        }
        let provider = options.provider.unwrap_or_default();
        let requested = options
            .account_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| profile.and_then(|p| p.account_id.as_deref()));
        let mut account = requested
            .and_then(|id| {
                cfg.accounts
                    .iter()
                    .find(|a| a.provider == provider && a.id == id && a.enabled)
            })
            .or_else(|| {
                cfg.accounts
                    .iter()
                    .find(|a| a.provider == provider && a.enabled && a.is_default == Some(true))
            })
            .or_else(|| {
                cfg.accounts
                    .iter()
                    .find(|a| a.provider == provider && a.enabled)
            })
            .context("No enabled provider account")?
            .clone();
        let mut thread_id = thread_id.filter(|_| requested.is_none_or(|id| id == account.id));
        let failover = options.auto_failover.unwrap_or(cfg.auto_failover);
        let (tx, mut rx) = oneshot::channel();
        let run_id = id();
        let runner = self.runners.subscribe();
        self.begin_run(
            RunLogEntry {
                blind_mode: options.blind_mode,
                parent_run_id: options.parent_run_id.clone(),
                root_run_id: options.root_run_id.clone(),
                title: options.title.clone(),
                role: options.role.clone(),
                run_id: run_id.clone(),
                space_dir: b.space_dir.clone(),
                provider,
                account_id: Some(account.id.clone()),
                profile_id: options.profile_id.clone(),
                model: options.model.clone(),
                reasoning_effort: options.reasoning_effort.clone(),
                access_mode: options.access_mode,
                thread_id: thread_id.clone(),
                prompt: prompt.clone(),
                references: options.references.clone(),
                selected_artifact_ids: s.artifact_ids.clone(),
                selected_note_ids: s.note_ids.clone(),
                status: "running".into(),
                started_at: chrono::Utc::now().to_rfc3339(),
                ..Default::default()
            },
            tx,
        )?;
        let app = self.clone();
        let result = run_id.clone();
        let runner_task = async move {
            let _runner = runner;
            app.emit_event(Started {
                provider: Some(provider),
                parent_run_id: options.parent_run_id.clone(),
                root_run_id: options.root_run_id.clone(),
                title: options.title.clone(),
                role: options.role.clone(),
                profile_id: options.profile_id.clone(),
                model: options.model.clone(),
                account_id: Some(account.id.clone()),
                run_id: run_id.clone(),
                thread_id: thread_id.clone(),
            });
            let original = options.handoff_context.clone();
            let mut tried = Vec::new();
            let outcome = loop {
                if !app.runs.lock().unwrap().contains_key(&run_id) {
                    return;
                }
                tried.push(account.id.clone());
                let outcome = match provider {
                    AgentProvider::Codex => {
                        let resume = thread_id.as_ref();
                        let previous = resume
                            .and_then(|id| app.attached.lock().unwrap().get(id).cloned())
                            .unwrap_or_default();
                        let (revision, summary) =
                            app.tool_context(&b.space_dir, resume.map(String::as_str));
                        let (input, images) = context(
                            &b,
                            &s,
                            &options.references,
                            &options.extra_images,
                            options.blind_mode,
                            &prompt,
                            &app.settings,
                            resume.is_some(),
                            &previous,
                            summary.as_deref(),
                            options.handoff_context.as_deref(),
                            system_prompt.as_deref(),
                            AgentProvider::Codex,
                        );
                        let mut compacted = false;
                        let result = app
                            .execute(
                                &run_id,
                                &b,
                                input,
                                images,
                                thread_id.clone(),
                                &options,
                                &account,
                                &mut rx,
                                &mut compacted,
                            )
                            .await;
                        if let Ok((id, _)) = &result {
                            if !compacted {
                                if let Some(id) = id.as_ref().or(thread_id.as_ref()) {
                                    app.announced.lock().unwrap().insert(id.clone(), revision);
                                }
                            }
                        }
                        result
                    }
                    AgentProvider::Claude => {
                        claude::execute(
                            &app,
                            &run_id,
                            b.clone(),
                            prompt.clone(),
                            s.clone(),
                            thread_id.clone(),
                            options.clone(),
                            &account,
                            system_prompt.as_deref(),
                            &mut rx,
                        )
                        .await
                    }
                    AgentProvider::Antigravity => {
                        agy::execute(
                            &app,
                            &run_id,
                            b.clone(),
                            prompt.clone(),
                            s.clone(),
                            thread_id.clone(),
                            options.clone(),
                            &account,
                            system_prompt.as_deref(),
                            &mut rx,
                        )
                        .await
                    }
                };

                let Err(e) = &outcome else {
                    break outcome;
                };
                if !failover
                    || crate::runs::classify_error(&e.to_string(), false) != AgentErrorKind::Quota
                {
                    break outcome;
                }
                let Some(next) = cfg
                    .accounts
                    .iter()
                    .find(|a| a.provider == provider && a.enabled && !tried.contains(&a.id))
                else {
                    break outcome;
                };
                {
                    let mut runs = app.runs.lock().unwrap();
                    let Some(active) = runs.get_mut(&run_id) else {
                        return;
                    };
                    active.log.account_id = Some(next.id.clone());
                    active.log.thread_id = None;
                    active.resume_thread = None;
                    active.pending_images.clear();
                    let n = active.log.commands.len();
                    if n > 0 || !active.log.committed_artifact_ids.is_empty() {
                        if let Err(e) = crate::runs::save(&active.log, &app.token) {
                            eprintln!("Cannot checkpoint run: {e}");
                        }
                        let note=format!("Previous attempt on another account hit quota after executing {n} commands (log: runs/{run_id}.json). Continue from where it stopped without duplicating finished work.");
                        let prior: String = original
                            .as_deref()
                            .unwrap_or_default()
                            .chars()
                            .take(4000usize.saturating_sub(note.len() + 1))
                            .collect();
                        options.handoff_context = Some(format!("{prior}\n{note}"));
                    }
                }
                thread_id = None;
                app.emit_event(Thinking {
                    run_id: run_id.clone(),
                    text: format!(
                        "계정 '{}' 한도 도달 · '{}' 계정으로 자동 전환해 이어서 진행합니다.",
                        account.label, next.label
                    ),
                    delta: None,
                });
                account = next.clone();
            };
            app.emit_event(match outcome {
                Ok((thread_id, usage)) => Finished {
                    account_id: Some(account.id.clone()),
                    run_id,
                    thread_id,
                    usage,
                },
                Err(e) => Error {
                    error_kind: None,
                    run_id,
                    message: e.to_string().replace(&app.token, "[redacted]"),
                },
            })
        };
        tokio::spawn(DELEGATED.scope(delegated, runner_task));
        Ok(result)
    }
    async fn execute(
        &self,
        run: &str,
        b: &SpaceBoard,
        input: String,
        images: Vec<String>,
        mut thread: Option<String>,
        options: &AgentRunOptions,
        account: &ProviderAccount,
        cancel: &mut oneshot::Receiver<()>,
        compacted: &mut bool,
    ) -> Result<(Option<String>, Option<RunLogUsage>)> {
        let cfg = self.settings.config()?;
        let input = mode_prompt(options.access_mode.unwrap_or(cfg.codex_access_mode), input);
        let mut cmd = settings::command(&cfg.codex_path);
        account.apply(&mut cmd)?;
        cmd.current_dir(&b.space_dir).args(exec_args(
            &cfg,
            options,
            thread.as_deref(),
            &b.space_dir,
        )?);
        let keys: Vec<_> = images.iter().filter_map(|p| attachment_key(p)).collect();
        {
            let mut runs = self.runs.lock().unwrap();
            let active = runs.get_mut(run).context("Run cancelled")?;
            active.pending_images = keys;
            if active
                .log
                .model
                .as_deref()
                .unwrap_or_default()
                .trim()
                .is_empty()
                && !cfg.codex_model.trim().is_empty()
            {
                active.log.model = Some(cfg.codex_model.trim().into());
            }
        }
        if let Some(result) = server::execute(
            self,
            run,
            b,
            &input,
            &images,
            thread.as_deref(),
            options,
            &cfg,
            account,
            cancel,
            compacted,
        )
        .await?
        {
            return Ok(result);
        }
        cmd.env_remove("SIETCH_SESSION_SLOT");
        for path in images {
            cmd.arg("-i").arg(path);
        }
        let mut child = cmd
            .arg("-")
            .env(
                "PATH",
                crate::helper::prepend_bin_to_path(self.settings.dir()),
            )
            .env("SIETCH_API_URL", &self.url)
            .env("SIETCH_API_TOKEN", &self.token)
            .env("SIETCH_RUN_ID", run)
            .env("SIETCH_SPACE_DIR", &b.space_dir)
            .env("SIETCH_SCRATCH_DIR", &b.scratch_dir)
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .env_remove("OPENAI_API_KEY")
            .env_remove("GOOGLE_API_KEY")
            .env_remove("GEMINI_API_KEY")
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("Cannot launch Codex")?;
        let mut stdin = child.stdin.take().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut err = tokio::spawn(settings::capture(child.stderr.take().unwrap()));
        let writer = tokio::spawn(async move { stdin.write_all(input.as_bytes()).await });
        let collect = async {
            let mut responded = false;
            let mut failure = None;
            let mut usage: Option<RunLogUsage> = None;
            let mut grace = Grace::default();
            while let Some(line) = grace.next(&mut lines).await? {
                if let Some(event) = parse(&line.replace(&self.token, "[redacted]"), run) {
                    match &event {
                        Thread { thread_id, .. } => {
                            thread = Some(thread_id.clone());
                        }
                        Finished { usage: counts, .. } => {
                            responded = true;
                            grace.start();
                            usage = counts.clone();
                            failure = None;
                            continue;
                        }
                        MessageDone { text, .. } | MessageDelta { text, .. }
                            if !text.is_empty() =>
                        {
                            responded = true
                        }
                        Error { message, .. } => {
                            failure = Some(message.clone());
                            continue;
                        }
                        _ => {}
                    }
                    self.emit_event(event)
                }
            }
            let status = grace.wait(&mut child).await?;
            if let Some(e) = failure {
                bail!("{e}")
            }
            if let Some(status) = status.filter(|s| !s.success()) {
                bail!(
                    "Codex {status}: {}",
                    tokio::time::timeout(Duration::from_secs(1), &mut err)
                        .await
                        .ok()
                        .and_then(Result::ok)
                        .and_then(Result::ok)
                        .unwrap_or_default()
                        .replace(&self.token, "[redacted]")
                )
            }
            writer.await??;
            anyhow::ensure!(
                responded,
                "Codex ended without a response or turn.completed"
            );
            if let (Some(id), Some(counts)) = (thread.clone(), usage.as_mut()) {
                if counts.context_tokens.is_none() {
                    // turn.completed only has totals. The session log has each call.
                    let home = account.codex_home();
                    let last = tokio::task::spawn_blocking(move || {
                        rollout_context(&home?.join("sessions"), &id)
                    })
                    .await
                    .ok()
                    .flatten();
                    if let Some((used, window)) = last {
                        counts.context_tokens = Some(used);
                        counts.context_window = counts.context_window.or(window);
                    }
                }
            }
            Ok((thread, usage))
        };
        let result = tokio::select! {
            _ = cancel => {
                stop(&mut child).await;
                Err(anyhow::anyhow!("취소되었습니다"))
            },
            result = collect => result,
        };
        err.abort();
        result
    }
}
