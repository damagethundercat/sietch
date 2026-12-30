use crate::{
    bridge::Backend,
    pool::{Acquired, ResidentSlot, SlotFuture, SlotKey},
    AgentEvent::*,
    *,
};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout},
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::timeout,
};

async fn blocks(input: String, images: Vec<String>) -> Result<(Vec<Value>, Vec<String>)> {
    let mut attached = Vec::new();
    const LIMIT: u64 = 8 * 1024 * 1024;
    let mut blocks = vec![json!({"type":"text","text":input})];
    for path in images.into_iter().take(4) {
        let file = tokio::fs::File::open(&path).await?;
        if file.metadata().await?.len() > LIMIT {
            continue;
        }
        let mut bytes = vec![];
        file.take(LIMIT + 1).read_to_end(&mut bytes).await?;
        if bytes.len() as u64 > LIMIT {
            continue;
        }
        let Ok(format) = image::guess_format(&bytes) else {
            continue;
        };
        let mime = format.to_mime_type();
        if matches!(
            mime,
            "image/png" | "image/jpeg" | "image/webp" | "image/gif"
        ) {
            attached.extend(codex::attachment_key(&path));
            blocks.push(json!({"type":"image","source":{"type":"base64","media_type":mime,"data":STANDARD.encode(bytes)}}));
        }
    }
    Ok((blocks, attached))
}

fn args(
    mode: AgentAccessMode,
    model: &str,
    effort: &str,
    thread: Option<&str>,
    fast: bool,
) -> Result<Vec<String>> {
    let permission = match mode {
        AgentAccessMode::Default => "dontAsk",
        AgentAccessMode::Plan => "plan",
        AgentAccessMode::AcceptEdits => "acceptEdits",
        AgentAccessMode::Auto => "auto",
        AgentAccessMode::FullAccess => "bypassPermissions",
    };
    let mut args: Vec<_> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--permission-mode",
        permission,
    ]
    .into_iter()
    .map(String::from)
    .collect();
    if matches!(
        mode,
        AgentAccessMode::Plan | AgentAccessMode::Default | AgentAccessMode::AcceptEdits
    ) {
        args.push("--allowedTools".into());
        for verb in bridge_policy::verbs(mode == AgentAccessMode::Plan) {
            for suffix in ["", " *"] {
                args.push(format!("Bash(sietch-bridge {verb}{suffix})"));
                #[cfg(windows)]
                args.push(format!("PowerShell(sietch-bridge {verb}{suffix})"));
            }
        }
    }
    if mode == AgentAccessMode::FullAccess {
        args.push("--allow-dangerously-skip-permissions".into())
    }
    if !model.is_empty() {
        ensure!(!model.starts_with('-'), "Invalid Claude model");
        args.extend(["--model".into(), model.into()]);
    }
    if !effort.is_empty() {
        ensure!(
            !effort.starts_with('-') && settings::valid_effort(effort),
            "Invalid Claude effort"
        );
        args.extend(["--effort".into(), effort.into()]);
    }
    if let Some(id) = thread {
        ensure!(
            !id.trim().is_empty() && !id.trim().starts_with('-'),
            "Invalid Claude session ID"
        );
        args.extend(["--resume".into(), id.trim().into()]);
    }
    args.extend([
        "--settings".into(),
        if fast {
            r#"{"fastMode":true}"#.into()
        } else {
            r#"{"fastMode":false}"#.into()
        },
    ]);
    Ok(args)
}

pub(crate) fn isolate_args(argv: &mut Vec<String>, fast: bool) {
    let settings =
        json!({"fastMode":fast,"disableAllHooks":true,"claudeMdExcludes":["**/*"]}).to_string();
    if let Some(i) = argv.iter().position(|a| a == "--settings") {
        argv[i + 1] = settings;
    } else {
        argv.extend(["--settings".into(), settings]);
    }
    argv.extend(
        [
            "--strict-mcp-config",
            "--mcp-config",
            r#"{"mcpServers":{}}"#,
            "--setting-sources",
            "",
            "--disable-slash-commands",
        ]
        .map(String::from),
    );
}
fn usage(u: &Value) -> RunLogUsage {
    let count = |key: &str| u[key].as_u64().unwrap_or_default();
    let cached_input_tokens = count("cache_read_input_tokens");
    let input_tokens = count("input_tokens")
        .saturating_add(count("cache_creation_input_tokens"))
        .saturating_add(cached_input_tokens);
    let output_tokens = count("output_tokens");
    RunLogUsage {
        input_tokens,
        cached_input_tokens,
        output_tokens,
        total_tokens: input_tokens.saturating_add(output_tokens),
        reasoning_output_tokens: u["output_tokens_details"]["thinking_tokens"].as_u64(),
        ..Default::default()
    }
}

fn result_usage(v: &Value, latest: Option<u64>) -> Option<RunLogUsage> {
    let mut counts = usage(v.get("usage")?);
    if let Some(models) = v["modelUsage"].as_object() {
        counts.context_window = models
            .values()
            .filter_map(|m| m["contextWindow"].as_u64())
            .max();
        if counts.reasoning_output_tokens.is_none() {
            counts.reasoning_output_tokens = models
                .values()
                .filter_map(|m| m["thinkingTokens"].as_u64())
                .reduce(u64::saturating_add);
        }
    }
    counts.context_tokens = latest
        .or_else(|| (v["num_turns"].as_u64().unwrap_or(1) <= 1).then_some(counts.total_tokens));
    Some(counts)
}

fn rate_limits(v: &Value) -> Option<ProviderUsage> {
    let info = &v["rate_limit_info"];
    let mut windows = Vec::new();
    for (id, label, minutes) in [
        ("five_hour", "5시간 한도", 300),
        ("seven_day", "주간 한도", 10080),
    ] {
        let w = if info["unifiedWindows"].is_object() {
            &info["unifiedWindows"][id]
        } else if info["rateLimitType"] == id {
            info
        } else {
            continue;
        };
        let Some(fraction) = w["utilization"].as_f64() else {
            continue;
        };
        let used_pct = fraction.clamp(0., 1.) * 100.;
        windows.push(UsageWindow {
            id: id.into(),
            label: label.into(),
            used_pct,
            remaining_pct: (100. - used_pct).clamp(0., 100.),
            window_minutes: Some(minutes),
            resets_at: w["resetsAt"]
                .as_i64()
                .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                .map(|t| t.to_rfc3339()),
        });
    }
    (!windows.is_empty()).then(|| ProviderUsage {
        provider: AgentProvider::Claude,
        status: "available".into(),
        windows,
        updated_at: Some(chrono::Utc::now().to_rfc3339()),
        ..Default::default()
    })
}

fn bounded(text: &str) -> String {
    let mut out = String::new();
    for part in text.split_inclusive(char::is_whitespace) {
        let word = part.trim_end();
        if word.contains("base64,")
            || word
                .split(|c: char| !c.is_ascii_alphanumeric() && !"+/=_-".contains(c))
                .any(|s| s.len() >= 128)
        {
            out.push_str("[redacted]");
            out.push_str(&part[word.len()..]);
        } else {
            out.extend(part.chars().take(4096));
        }
        if out.len() >= 16384 {
            break;
        }
    }
    out.chars().take(4096).collect()
}

fn output(content: &Value) -> Option<String> {
    let text = if let Some(s) = content.as_str() {
        bounded(s)
    } else {
        content
            .as_array()?
            .iter()
            .filter_map(|b| b["text"].as_str())
            .map(bounded)
            .collect::<Vec<_>>()
            .join("\n")
            .chars()
            .take(4096)
            .collect()
    };
    (!text.is_empty()).then_some(text)
}
fn title(block: &Value) -> String {
    let name = block["name"].as_str().unwrap_or("Tool");
    let input = &block["input"];
    match name {
        "Bash" | "PowerShell" => bounded(
            input["command"]
                .as_str()
                .or_else(|| input["description"].as_str())
                .unwrap_or(name),
        ),
        "Read" | "Write" | "Edit" => {
            bounded(format!("{name} {}", input["file_path"].as_str().unwrap_or("")).trim_end())
        }
        _ => bounded(name),
    }
}

#[derive(Default)]
struct Stream {
    final_message: Option<String>,
    compacted: bool,
    in_thinking: bool,
    had_thinking: bool,
    thread: Option<String>,
    model: Option<String>,
    titles: HashMap<String, String>,
    plan_calls: HashMap<String, Value>,
    tasks: Vec<(String, PlanStep)>,
    streamed_text: bool,
    ever_streamed_text: bool,
    latest: Option<u64>,
    limits: Option<ProviderUsage>,
    usage: Option<RunLogUsage>,
    finished: bool,
}

impl Stream {
    // TaskCreate assigns the real task ID in the result, which can arrive out of order.
    fn task_result(
        &mut self,
        input: &Value,
        result: &Value,
        content: &Value,
    ) -> Option<Vec<PlanStep>> {
        let subject = input["subject"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(id) = input["taskId"].as_str() {
            if input["status"] == "deleted" {
                self.tasks.retain(|(key, _)| key != id);
            } else if let Some((_, step)) = self.tasks.iter_mut().find(|(key, _)| key == id) {
                if let Some(title) = subject {
                    step.title = title.into();
                }
                if let Some(status) = PlanStepStatus::parse(&input["status"]) {
                    step.status = status;
                }
            } else {
                self.tasks.push((
                    id.into(),
                    PlanStep {
                        title: subject?.into(),
                        status: PlanStepStatus::parse(&input["status"])
                            .unwrap_or(PlanStepStatus::Pending),
                    },
                ));
            }
        } else {
            let text = output(content).unwrap_or_default();
            let id = result["task"]["id"]
                .as_str()
                .or_else(|| content["task"]["id"].as_str())
                .or_else(|| text.split_once("Task #")?.1.split_whitespace().next())?;
            self.tasks.push((
                id.into(),
                PlanStep {
                    title: subject?.into(),
                    status: PlanStepStatus::Pending,
                },
            ));
        }
        Some(self.tasks.iter().map(|(_, step)| step.clone()).collect())
    }

    fn line(
        &mut self,
        line: &str,
        token: &str,
        run: &str,
        mut emit: impl FnMut(AgentEvent),
    ) -> Result<()> {
        let Ok(v) = serde_json::from_str::<Value>(&line.replace(token, "[redacted]")) else {
            return Ok(());
        };
        let run_id = run.to_owned();
        let kind = v["type"].as_str().unwrap_or("");
        let e = &v["event"];
        let thinking_delta = kind == "stream_event"
            && e["type"] == "content_block_delta"
            && e["delta"]["type"] == "thinking_delta";
        if !thinking_delta {
            self.in_thinking = false;
            if kind != "stream_event"
                || !(e["type"] == "content_block_stop"
                    || (e["type"] == "content_block_start"
                        && e["content_block"]["type"] == "thinking")
                    || e["delta"]["type"] == "signature_delta")
            {
                self.had_thinking = false;
            }
        }
        if kind == "system" && v["subtype"] == "compact_boundary" {
            self.compacted = true;
            self.latest = None;
            if let Some(id) = v["session_id"].as_str() {
                self.thread = Some(id.into());
            }
        }
        let init = kind == "system" && v["subtype"] == "init";
        if init || kind == "result" {
            if let Some(id) = v["session_id"].as_str().filter(|s| !s.is_empty()) {
                if self.thread.as_deref() != Some(id) {
                    self.thread = Some(id.into());
                    emit(Thread {
                        account_id: None,
                        run_id: run_id.clone(),
                        thread_id: id.into(),
                    });
                }
            }
        }
        match kind {
            "system" if init => self.model = v["model"].as_str().map(String::from),
            "stream_event" => {
                let d = &e["delta"];
                match e["type"].as_str() {
                    Some("message_start") => self.streamed_text = false,
                    _ if thinking_delta => {
                        if let Some(s) = d["thinking"]
                            .as_str()
                            .filter(|s| !s.is_empty() && (self.in_thinking || !s.trim().is_empty()))
                        {
                            let delta = Some(self.in_thinking || !self.had_thinking);
                            self.in_thinking = true;
                            self.had_thinking = true;
                            emit(Thinking {
                                delta,
                                run_id,
                                text: s.into(),
                            })
                        }
                    }
                    Some("content_block_delta") if d["type"] == "text_delta" => {
                        if let Some(s) = d["text"].as_str().filter(|s| !s.is_empty()) {
                            if !self.streamed_text {
                                self.streamed_text = true;
                                self.ever_streamed_text = true;
                            }
                            emit(MessageDelta {
                                run_id,
                                text: s.into(),
                            })
                        }
                    }
                    Some("message_delta") if e["usage"].is_object() => {
                        self.latest = Some(usage(&e["usage"]).total_tokens)
                    }
                    _ => {}
                }
            }
            "assistant" | "user" => {
                let m = &v["message"];
                if kind == "assistant" {
                    let text = m["content"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|c| c["type"] == "text")
                        .filter_map(|c| c["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if !text.trim().is_empty() {
                        self.final_message = Some(text);
                    }
                }
                if kind == "assistant" && m["usage"].is_object() {
                    self.latest = Some(usage(&m["usage"]).total_tokens)
                }
                for block in m["content"].as_array().into_iter().flatten() {
                    let run_id = run.to_owned();
                    match (kind, block["type"].as_str()) {
                        ("assistant", Some("tool_use")) => {
                            let Some(id) = block["id"].as_str() else {
                                continue;
                            };
                            match block["name"].as_str() {
                                Some("TodoWrite") => {
                                    self.plan_calls.insert(id.into(), Value::Null);
                                    if let Some(steps) = PlanStep::snapshot(
                                        &block["input"]["todos"],
                                        &["content", "subject"],
                                    ) {
                                        emit(PlanUpdated { run_id, steps });
                                    }
                                    continue;
                                }
                                Some("TaskCreate" | "TaskUpdate") => {
                                    self.plan_calls.insert(id.into(), block["input"].clone());
                                    continue;
                                }
                                _ => {}
                            }
                            let command = title(block);
                            self.titles.insert(id.into(), command.clone());
                            emit(CommandStart {
                                run_id,
                                id: id.into(),
                                command,
                            })
                        }
                        ("user", Some("tool_result")) => {
                            let Some(id) = block["tool_use_id"].as_str() else {
                                continue;
                            };
                            if let Some(input) = self.plan_calls.remove(id) {
                                if !input.is_null() && block["is_error"] != true {
                                    if let Some(steps) = self.task_result(
                                        &input,
                                        &v["tool_use_result"],
                                        &block["content"],
                                    ) {
                                        emit(PlanUpdated { run_id, steps });
                                    }
                                }
                                continue;
                            }
                            let command = self.titles.remove(id).unwrap_or_else(|| "Tool".into());
                            emit(CommandEnd {
                                run_id,
                                id: id.into(),
                                command,
                                exit_code: Some(if block["is_error"] == true { 1 } else { 0 }),
                                output: output(&block["content"]),
                            })
                        }
                        _ => {}
                    }
                }
            }
            "rate_limit_event" => self.limits = rate_limits(&v),
            "result" => {
                let text = v["result"].as_str().filter(|s| !s.trim().is_empty());
                if v["is_error"] == true
                    || v["subtype"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("error"))
                {
                    let error = text
                        .or_else(|| {
                            v["errors"]
                                .as_array()?
                                .iter()
                                .find_map(|e| e.as_str().or_else(|| e["message"].as_str()))
                        })
                        .unwrap_or("Claude 실행 실패");
                    anyhow::bail!("{}", bounded(error))
                }
                self.finished = true;
                if let Some(text) = text {
                    self.final_message = Some(text.to_owned());
                }
                self.usage = result_usage(&v, self.latest);
                if !self.ever_streamed_text {
                    if let Some(s) = text {
                        emit(MessageDone {
                            run_id,
                            text: s.into(),
                        })
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

struct StderrDrain {
    tail: Arc<Mutex<VecDeque<u8>>>,
    task: JoinHandle<()>,
}

impl Drop for StderrDrain {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct ClaudeSlot {
    id: String,
    account: String,
    thread: Option<String>,
    child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    stderr: StderrDrain,
    broken: bool,
}

impl ResidentSlot for ClaudeSlot {
    fn slot_id(&self) -> &str {
        &self.id
    }
    fn account_id(&self) -> &str {
        &self.account
    }
    fn provider(&self) -> AgentProvider {
        AgentProvider::Claude
    }
    fn loaded_thread_id(&self) -> Option<&str> {
        self.thread.as_deref()
    }
    fn is_alive(&mut self) -> bool {
        !self.broken && matches!(self.child.try_wait(), Ok(None))
    }
    fn shutdown(mut self: Box<Self>) -> SlotFuture<'static> {
        Box::pin(async move {
            drop(self.stdin);
            if !matches!(
                timeout(Duration::from_millis(1500), self.child.wait()).await,
                Ok(Ok(_))
            ) {
                codex::stop(&mut self.child).await;
            }
        })
    }
}

impl ClaudeSlot {
    fn spawn(
        app: &Backend,
        account: &ProviderAccount,
        path: &str,
        space: &str,
        argv: Vec<String>,
    ) -> Result<Self> {
        let id = store::id();
        let mut cmd = settings::claude_command(path);
        account.apply(&mut cmd)?;
        let mut child = cmd
            .args(argv)
            .current_dir(space)
            .env(
                "PATH",
                crate::helper::prepend_bin_to_path(app.settings.dir()),
            )
            .env("SIETCH_API_URL", &app.url)
            .env("SIETCH_API_TOKEN", &app.token)
            .env("SIETCH_SESSION_SLOT", &id)
            .env_remove("SIETCH_RUN_ID")
            .env_remove("SIETCH_SPACE_DIR")
            .env_remove("SIETCH_SCRATCH_DIR")
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("Claude CLI를 실행할 수 없습니다")?;

        let mut stderr = child.stderr.take().unwrap();
        let tail = Arc::new(Mutex::new(VecDeque::new()));
        let buffer = tail.clone();
        let task = tokio::spawn(async move {
            let mut bytes = [0; 4096];
            while let Ok(n) = stderr.read(&mut bytes).await {
                if n == 0 {
                    break;
                }
                let mut tail = buffer.lock().unwrap();
                let discard = (tail.len() + n).saturating_sub(16384);
                tail.drain(..discard);
                tail.extend(&bytes[..n]);
            }
        });
        Ok(Self {
            id,
            account: account.id.clone(),
            thread: None,
            stdin: child.stdin.take().unwrap(),
            lines: BufReader::new(child.stdout.take().unwrap()).lines(),
            child,
            stderr: StderrDrain { tail, task },
            broken: false,
        })
    }

    async fn send(&mut self, content: Vec<Value>) -> Result<()> {
        let mut payload = serde_json::to_vec(
            &json!({"type":"user","message":{"role":"user","content":content}}),
        )?;
        payload.push(b'\n');

        self.stdin.write_all(&payload).await?;
        self.stdin.flush().await?;
        Ok(())
    }
}

pub(crate) async fn execute(
    app: &Backend,
    run: &str,
    b: SpaceBoard,
    user_prompt: String,
    selection: crate::SelectionSnapshot,
    thread: Option<String>,
    options: AgentRunOptions,
    account: &crate::ProviderAccount,
    system_prompt: Option<&str>,
    rx: &mut oneshot::Receiver<()>,
    compact: bool,
) -> Result<(Option<String>, Option<RunLogUsage>)> {
    let cfg = app.settings.config()?;
    let mode = options.access_mode.unwrap_or(cfg.claude_access_mode);
    let model = options
        .model
        .as_deref()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or(&cfg.claude_model)
        .trim();
    let effort = options
        .reasoning_effort
        .as_deref()
        .unwrap_or(&cfg.claude_reasoning_effort)
        .trim();

    let model = if model.is_empty() { "opus" } else { model };
    let fast = options.fast_mode.unwrap_or(cfg.claude_fast_mode);
    let mut argv = args(mode, model, effort, thread.as_deref(), fast)?;
    if cfg.harness.isolate_cli {
        isolate_args(&mut argv, fast);
        if compact {
            // Claude Code 2.1.358 describes this flag as disabling all commands.
            // Keep hooks, settings sources and MCP isolated for this one-shot resume.
            argv.retain(|arg| arg != "--disable-slash-commands");
            app.pool
                .retire_idle_thread(
                    AgentProvider::Claude,
                    thread.as_deref().context("Missing Claude session")?,
                )
                .await;
        }
    }
    let path = settings::resolve_claude(&cfg.claude_path);
    let path = path.to_string_lossy();
    // The pool can fall back to any slot with this key. A Claude process
    // cannot switch conversations, even if every launch flag matches.
    let privacy = format!(
        "blind={}:creator={}:iso={}",
        u8::from(options.blind_mode),
        u8::from(options.creator_mode),
        u8::from(cfg.harness.isolate_cli)
    );
    let claude_slot_key = |sid: &str| SlotKey {
        account_id: account.id.clone(),
        fingerprint: json!([
            "claude",
            path,
            b.space_dir,
            mode,
            model,
            effort,
            fast,
            sid,
            privacy
        ])
        .to_string(),
    };
    let key = thread
        .as_deref()
        .map(claude_slot_key)
        .unwrap_or_else(|| SlotKey {
            account_id: account.id.clone(),
            fingerprint: format!("claude:pending:{}:{privacy}", store::id()),
        });
    let mut lease = match app
        .pool
        .acquire(AgentProvider::Claude, &key, thread.as_deref())?
    {
        Acquired::Reused(lease) => lease,
        Acquired::Vacant(ticket) => ticket.fill(Box::new(ClaudeSlot::spawn(
            app,
            account,
            &path,
            &b.space_dir,
            argv,
        )?)),
    };
    let slot = lease
        .downcast::<ClaudeSlot>()
        .context("Invalid Claude slot")?;
    if compact {
        let sid = thread.context("Missing Claude session")?;
        slot.send(vec![json!({"type":"text","text":"/compact"})])
            .await?;
        let mut stream = Stream::default();
        while !stream.finished {
            let line = slot
                .lines
                .next_line()
                .await?
                .context("Claude disconnected")?;
            stream.line(&line, &app.token, run, |_| {})?;
        }
        anyhow::ensure!(
            stream.compacted && stream.thread.as_ref().is_none_or(|s| s == &sid),
            "Claude did not confirm compaction"
        );
        slot.thread = Some(sid.clone());
        if cfg.harness.isolate_cli {
            app.pool.retire(lease).await;
        } else {
            app.pool.release(lease).await;
        }
        return Ok((Some(sid), stream.usage));
    }
    let previous = thread
        .as_ref()
        .and_then(|id| app.attached.lock().unwrap().get(id).cloned())
        .unwrap_or_default();
    let (mut snapshot, summary) = app.tool_context(&b.space_dir, thread.as_deref());
    let (input, images) = codex::context(
        &b,
        &selection,
        &options.references,
        &options.extra_images,
        options.blind_mode,
        options.creator_mode,
        &user_prompt,
        &app.settings,
        thread.is_some(),
        &previous,
        summary.as_deref(),
        options.handoff_context.as_deref(),
        system_prompt,
        AgentProvider::Claude,
        &mut snapshot,
    );
    let (content, keys) = blocks(codex::mode_prompt(mode, input), images).await?;
    {
        let mut runs = app.runs.lock().unwrap();
        let active = runs.get_mut(run).context("Run cancelled")?;
        active.pending_images = keys;
    }
    let guard = app.bind_slot(slot.id.clone(), run.to_owned(), b.space_dir.clone());
    let drive = async {
        slot.send(content).await?;
        let (steer_tx, mut steer_rx) = mpsc::unbounded_channel::<runs::SteerPayload>();
        app.runs
            .lock()
            .unwrap()
            .get_mut(run)
            .context("Run cancelled")?
            .steer_tx = Some(steer_tx);
        let mut stream = Stream::default();
        while !stream.finished {
            let line = tokio::select! {
                biased;
                line = slot.lines.next_line() => line?.context("Claude 결과를 받지 못했습니다")?,
                next = steer_rx.recv() => {
                    let next = next.context("Run cancelled")?;
                    let paths = codex::validated_images(&b.space_dir, &next.extra_images)?;
                    let mut prompt = next.prompt;
                    if !paths.is_empty() {
                        prompt.push_str(&format!("\nPasted image paths: {}", json!(paths)));
                    }
                    let (content, _) = blocks(prompt, paths).await?;
                    slot.send(content).await?;
                    continue;
                }
            };
            let was_compacted = stream.compacted;
            stream.line(&line, &app.token, run, |event| app.emit_event(event))?;

            if stream.compacted && !was_compacted {
                if let Some(id) = stream.thread.as_ref().or(thread.as_ref()) {
                    app.mark_compacted(id);
                }
                if let Some(active) = app.runs.lock().unwrap().get_mut(run) {
                    active.pending_images.clear();
                }
            }
            if let Some(model) = stream.model.take() {
                if let Some(active) = app.runs.lock().unwrap().get_mut(run) {
                    if active
                        .log
                        .model
                        .as_deref()
                        .unwrap_or_default()
                        .trim()
                        .is_empty()
                    {
                        active.log.model = Some(model)
                    }
                }
            }
            if let Some(limits) = stream.limits.take() {
                // A cache write failure must not interrupt a running agent.
                if let Err(e) = app.settings.record_usage(account, &limits) {
                    eprintln!("Cannot save Claude usage: {e}");
                }
            }
        }

        Ok::<_, anyhow::Error>(stream)
    };
    let result = tokio::select! {
        biased;
        _ = rx => Err(anyhow::anyhow!("Run cancelled")),
        result = drive => result,
    };
    if let Some(active) = app.runs.lock().unwrap().get_mut(run) {
        active.steer_tx = None;
    }
    drop(guard);
    let stream = match result {
        Ok(stream) if slot.is_alive() => stream,
        other => {
            slot.broken = true;
            let err = other
                .err()
                .unwrap_or_else(|| anyhow::anyhow!("Claude CLI exited unexpectedly"));
            let tail = slot.stderr.tail.clone();
            app.pool.retire(lease).await;
            let mut bytes = tail.lock().unwrap();
            let stderr =
                String::from_utf8_lossy(bytes.make_contiguous()).replace(&app.token, "[redacted]");
            return Err(match settings::diagnostic(&stderr) {
                Some(detail) => anyhow::anyhow!("{err}: {detail}"),
                None => err,
            });
        }
    };
    if let Some(active) = app.runs.lock().unwrap().get_mut(run) {
        active.final_message = stream.final_message;
    }
    let id = stream.thread.or(thread);
    if let Some(sid) = &id {
        if stream.compacted {
            app.mark_compacted(sid);
        } else {
            app.announced.lock().unwrap().insert(sid.clone(), snapshot);
        }
        slot.thread = Some(sid.clone());
        lease.set_key(claude_slot_key(sid));
        app.pool.release(lease).await;
    } else {
        app.pool.retire(lease).await;
    }
    Ok((id, stream.usage))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Mock {
        tmp: tempfile::TempDir,
        app: Arc<Backend>,
        board: SpaceBoard,
        ready: mpsc::UnboundedReceiver<String>,
    }

    impl Mock {
        async fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let store = store::Store::new(Arc::new(|_| {}));
            let board = store
                .open(&root.join("space"), Some("Test".into()))
                .unwrap();
            let script = r#"import json, os, pathlib, sys
env = os.environ
assert not any(k in env for k in ('SIETCH_RUN_ID','SIETCH_SPACE_DIR','SIETCH_SCRATCH_DIR'))
slot = env['SIETCH_SESSION_SLOT']
resume = sys.argv[sys.argv.index('--resume')+1] if '--resume' in sys.argv else None
sid = resume or 'sid-' + slot
def text(line):
    v = json.loads(line)
    assert v['type']=='user' and v['message']['role']=='user'
    return v['message']['content'][0]['text']
for turn, line in enumerate(sys.stdin, 1):
    if text(line)=='/compact':
        assert '--disable-slash-commands' not in sys.argv
        assert '--strict-mcp-config' in sys.argv
        print(json.dumps(dict(type='system',subtype='compact_boundary',session_id=sid)),flush=True)
        print(json.dumps(dict(type='result',result='done',session_id=sid)),flush=True)
        continue
    assert '--disable-slash-commands' in sys.argv
    assert 'initial' in text(line)
    pathlib.Path('wire').write_text(json.dumps(dict(pid=os.getpid(),slot=slot,sid=sid,resume=resume,turn=turn)))
    print(json.dumps(dict(type='system',subtype='init',session_id=sid)),flush=True)
    follow = sys.stdin.readline()
    if not follow:
        pathlib.Path('closed-'+slot).touch()
        break
    assert text(follow)=='continue'
    print(json.dumps(dict(type='result',result='done',session_id=sid)),flush=True)
"#;
            #[cfg(windows)]
            let path = {
                let path = root.join("mock.cmd");
                std::fs::write(root.join("mock.py"), script).unwrap();
                std::fs::write(&path, r#"@python -u "%~dp0mock.py" %*"#).unwrap();
                path
            };
            #[cfg(unix)]
            let path = {
                use std::os::unix::fs::PermissionsExt;
                let path = root.join("mock");
                std::fs::write(&path, format!("#!/usr/bin/env python3\n{script}")).unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
                path
            };
            let settings = settings::Settings::new(root.into());
            settings
                .update(SettingsUpdate {
                    claude_path: Some(path.to_string_lossy().into_owned()),
                    ..Default::default()
                })
                .unwrap();
            let (tx, ready) = mpsc::unbounded_channel();
            let app = Backend::start(
                store,
                settings,
                Arc::new(move |e| {
                    if let Thread { run_id, .. } = e {
                        let _ = tx.send(run_id);
                    }
                }),
            )
            .await
            .unwrap();
            Self {
                tmp,
                app,
                board,
                ready,
            }
        }

        async fn turn(&mut self, thread: Option<&str>, fast: bool, cancel: bool) -> Value {
            let app = &self.app;
            let run = store::id();
            let account = app
                .settings
                .config()
                .unwrap()
                .accounts
                .into_iter()
                .find(|a| a.provider == AgentProvider::Claude)
                .unwrap();
            let (tx, mut rx) = oneshot::channel();
            app.begin_run(
                RunLogEntry {
                    run_id: run.clone(),
                    space_dir: self.board.space_dir.clone(),
                    ..Default::default()
                },
                tx,
            )
            .unwrap();
            let execute = execute(
                app,
                &run,
                self.board.clone(),
                "initial".into(),
                Default::default(),
                thread.map(String::from),
                AgentRunOptions {
                    fast_mode: Some(fast),
                    ..Default::default()
                },
                &account,
                None,
                &mut rx,
                false,
            );
            tokio::pin!(execute);
            timeout(Duration::from_secs(10), async {
                tokio::select! {
                    id = self.ready.recv() => assert_eq!(id.as_deref(), Some(run.as_str())),
                    early = &mut execute => panic!("Early exit: {early:?}"),
                }
                let space = self.tmp.path().join("space");
                let wire: Value =
                    serde_json::from_slice(&std::fs::read(space.join("wire")).unwrap()).unwrap();
                let slot = wire["slot"].as_str().unwrap();
                let mut headers = axum::http::HeaderMap::new();
                headers.insert("x-sietch-slot", slot.parse().unwrap());
                let binding = app.resolve_slot(&headers).unwrap();
                assert_eq!(binding.run_id, run);
                assert_eq!(binding.space_dir, self.board.space_dir);
                if cancel {
                    app.cancel(&run);
                    assert!(execute.await.is_err());
                    assert!(space.join(format!("closed-{slot}")).exists());
                } else {
                    assert!(
                        app.steer_agent(&run, "continue".into(), vec![])
                            .unwrap()
                            .delivered
                    );
                    let (sid, _) = execute.await.unwrap();
                    assert_eq!(sid.as_deref(), wire["sid"].as_str());
                    assert!(app.runs.lock().unwrap()[&run].steer_tx.is_none());
                    app.emit_event(AgentEvent::Finished {
                        run_id: run.clone(),
                        thread_id: sid,
                        account_id: None,
                        usage: None,
                    });
                }
                assert!(app.resolve_slot(&headers).is_none());
                wire
            })
            .await
            .unwrap()
        }
    }

    #[tokio::test]
    async fn compact_resumed_session() {
        let mut m = Mock::new().await;
        let first = m.turn(Some("sid"), false, false).await;
        let r = m
            .app
            .compact_agent_thread(
                m.board.space_dir.clone(),
                "sid".into(),
                AgentRunOptions {
                    provider: Some(AgentProvider::Claude),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(r["compacted"], true);
        let next = m.turn(Some("sid"), false, false).await;
        assert_ne!(first["slot"], next["slot"]);
        m.app.shutdown().await;
    }
    #[tokio::test]
    async fn warm_turn_rebinds_and_steers_without_resume() {
        let mut mock = Mock::new().await;
        let first = mock.turn(None, false, false).await;
        for turn in 2..=3 {
            let next = mock.turn(first["sid"].as_str(), false, false).await;
            assert_eq!(next["pid"], first["pid"]);
            assert_eq!(next["slot"], first["slot"]);
            assert_eq!(next["turn"], turn);
            assert!(next["resume"].is_null());
        }
        mock.app.shutdown().await;
    }

    #[tokio::test]
    async fn new_chat_isolated_from_idle_conversation() {
        let mut mock = Mock::new().await;
        let first = mock.turn(None, false, false).await;
        let second = mock.turn(None, false, false).await;
        assert_ne!(first["pid"], second["pid"]);
        assert_ne!(first["sid"], second["sid"]);
        assert!(second["resume"].is_null());
        let again = mock.turn(first["sid"].as_str(), false, false).await;
        assert_eq!(again["pid"], first["pid"]);
        mock.app.shutdown().await;
    }

    #[tokio::test]
    async fn changing_fast_mode_resumes_in_fresh_process() {
        let mut mock = Mock::new().await;
        let first = mock.turn(None, false, false).await;
        let second = mock.turn(first["sid"].as_str(), true, false).await;
        assert_ne!(first["pid"], second["pid"]);
        assert_eq!(second["resume"], first["sid"]);
        mock.app.shutdown().await;
    }

    #[tokio::test]
    async fn cancelled_warm_turn_retires_before_resume() {
        let mut mock = Mock::new().await;
        let first = mock.turn(None, false, false).await;
        let cancelled = mock.turn(first["sid"].as_str(), false, true).await;
        assert_eq!(cancelled["pid"], first["pid"]);
        let next = mock.turn(first["sid"].as_str(), false, false).await;
        assert_ne!(next["slot"], first["slot"]);
        assert_eq!(next["resume"], first["sid"]);
        mock.app.shutdown().await;
    }
    #[test]
    fn fast_mode_always_overrides_global_settings() {
        for (fast, settings) in [
            (true, r#"{"fastMode":true}"#),
            (false, r#"{"fastMode":false}"#),
        ] {
            let argv = args(AgentAccessMode::Auto, "opus", "", None, fast).unwrap();
            assert!(argv.windows(2).any(|w| w == ["--settings", settings]));
        }
    }

    #[test]
    fn permissions_and_arguments() {
        use AgentAccessMode::*;
        for (mode, wire) in [
            (Default, "dontAsk"),
            (Plan, "plan"),
            (AcceptEdits, "acceptEdits"),
            (Auto, "auto"),
            (FullAccess, "bypassPermissions"),
        ] {
            let a = args(mode, "opus", "medium", Some("sid"), false).unwrap();
            assert_eq!(
                a.iter().any(|s| s == "--allowedTools"),
                matches!(mode, Plan | Default | AcceptEdits)
            );
            assert_eq!(
                a.iter().any(|s| s == "Bash(sietch-bridge swarm spawn *)"),
                matches!(mode, Default | AcceptEdits)
            );
            assert_eq!(
                a.iter().any(|s| s == "Bash(sietch-bridge guide *)"),
                matches!(mode, Plan | Default | AcceptEdits)
            );
            for verb in bridge_policy::verbs(false) {
                assert_eq!(
                    a.contains(&format!("Bash(sietch-bridge {verb} *)")),
                    matches!(mode, Plan | Default | AcceptEdits)
                        && bridge_policy::allows(&format!("sietch-bridge {verb}"), mode == Plan)
                );
            }
            for pair in [
                ["--permission-mode", wire],
                ["--model", "opus"],
                ["--effort", "medium"],
                ["--resume", "sid"],
                ["--input-format", "stream-json"],
                ["--output-format", "stream-json"],
            ] {
                assert!(a.windows(2).any(|p| p == pair));
            }
            assert_eq!(
                a.iter()
                    .any(|s| s == "--allow-dangerously-skip-permissions"),
                mode == FullAccess
            );
        }
        for (model, effort, id) in [
            ("-p", "", None),
            ("", "bad value", None),
            ("", "--help", None),
            ("", "", Some(" ")),
            ("", "", Some(" -x")),
        ] {
            assert!(args(Auto, model, effort, id, false).is_err());
        }
    }
    #[test]
    fn thinking_skips_leading_blanks() {
        let mut stream = Stream::default();
        let mut texts = vec![];
        for s in ["", " \n", "abc", "", "\n", "def"] {
            let event = json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":s}}});
            stream
                .line(&event.to_string(), "secret", "r", |e| {
                    if let Thinking { text, .. } = e {
                        texts.push(text)
                    }
                })
                .unwrap();
        }
        assert_eq!(texts, ["abc", "\n", "def"]);
    }
    #[test]
    fn consecutive_thinking_blocks() {
        let mut stream = Stream::default();
        let mut deltas = vec![];
        for _ in 0..2 {
            let chunk = json!({"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"abc"}});
            for event in [
                json!({"type":"content_block_start","content_block":{"type":"thinking"}}),
                chunk.clone(),
                chunk,
                json!({"type":"content_block_stop"}),
            ] {
                stream
                    .line(
                        &json!({"type":"stream_event","event":event}).to_string(),
                        "secret",
                        "r",
                        |e| {
                            if let Thinking { delta, .. } = e {
                                deltas.push(delta)
                            }
                        },
                    )
                    .unwrap();
            }
        }
        assert_eq!(deltas, [Some(true), Some(true), Some(false), Some(true)]);
    }
    #[test]
    fn stream_and_totals() {
        let mut s = Stream::default();
        let mut events = vec![];
        for v in [
            json!({"type":"system","subtype":"init","session_id":"sid","model":"actual"}),
            json!({"type":"stream_event","event":{"type":"message_start"}}),
            json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"think"}}}),
            json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"secret"}}}),
            json!({"type":"assistant","message":{"usage":{"input_tokens":10},"content":[{"type":"tool_use","name":"Bash","input":{"command":"pwd"},"id":"t"}]}}),
            json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t","is_error":true,"content":[{"type":"text","text":"secret"},{"type":"image","data":"omit"}]}]}}),
            json!({"type":"stream_event","event":{"type":"message_delta","usage":{"input_tokens":5,"cache_creation_input_tokens":4,"cache_read_input_tokens":3,"output_tokens":2}}}),
            json!({"type":"result","session_id":"sid","result":"duplicate","num_turns":2,"usage":{"input_tokens":20,"cache_creation_input_tokens":10,"cache_read_input_tokens":5,"output_tokens":6},"modelUsage":{"one":{"contextWindow":200000,"thinkingTokens":1},"two":{"contextWindow":1000000,"thinkingTokens":2}}}),
        ] {
            s.line(&v.to_string(), "secret", "r", |e| events.push(e))
                .unwrap();
        }
        assert_eq!(s.model.as_deref(), Some("actual"));
        assert_eq!(s.final_message.as_deref(), Some("duplicate"));
        assert!(
            matches!(events.as_slice(),[Thread{thread_id,..},Thinking{text:t,..},MessageDelta{text,..},CommandStart{id,..},CommandEnd{command,exit_code:Some(1),output:Some(out),..}] if thread_id=="sid"&&t=="think"&&text=="[redacted]"&&id=="t"&&command=="pwd"&&out=="[redacted]")
        );
        assert_eq!(
            s.usage.unwrap(),
            RunLogUsage {
                input_tokens: 35,
                cached_input_tokens: 5,
                output_tokens: 6,
                total_tokens: 41,
                reasoning_output_tokens: Some(3),
                context_tokens: Some(14),
                context_window: Some(1000000)
            }
        );
        assert_eq!(bounded(&"a".repeat(300)), "[redacted]");
        assert_eq!(bounded(&"가 ".repeat(5000)).chars().count(), 4096);
    }
    #[test]
    fn compact_boundary() {
        let mut s = Stream::default();
        s.line(
            r#"{"type":"system","subtype":"compact_boundary","session_id":"sid"}"#,
            "secret",
            "r",
            |_| {},
        )
        .unwrap();
        assert!(s.compacted);
        assert_eq!(s.thread.as_deref(), Some("sid"));
    }
    #[test]
    fn result_without_deltas_and_errors() {
        let mut s = Stream::default();
        let mut events = vec![];
        s.line(r#"{"type":"result","result":"ok","usage":{"input_tokens":3,"output_tokens":2,"output_tokens_details":{"thinking_tokens":1}}}"#,"secret","r",|e|events.push(e)).unwrap();
        assert!(matches!(events.as_slice(),[MessageDone{text,..}] if text=="ok"));
        let counts = s.usage.take().unwrap();
        assert_eq!(counts.context_tokens, Some(5));
        assert_eq!(counts.reasoning_output_tokens, Some(1));
        for line in [
            r#"{"type":"result","subtype":"error_max_turns","errors":["secret"]}"#,
            r#"{"type":"result","is_error":true,"result":"secret"}"#,
        ] {
            assert_eq!(
                s.line(line, "secret", "r", |_| panic!())
                    .unwrap_err()
                    .to_string(),
                "[redacted]"
            );
        }
    }
    #[test]
    fn windows() {
        let mut s = Stream::default();
        s.line(r#"{"type":"rate_limit_event","rate_limit_info":{"unifiedWindows":{"five_hour":{"utilization":0.25,"resetsAt":1800000000},"seven_day":{"utilization":0.9}}}}"#,"secret","r",|_|panic!()).unwrap();
        let u = s.limits.unwrap();
        assert_eq!(u.windows.len(), 2);
        assert_eq!(u.windows[0].remaining_pct, 75.);
        assert_eq!(u.windows[0].window_minutes, Some(300));
        assert!(u.windows[0].resets_at.is_some());
        assert_eq!(u.windows[1].window_minutes, Some(10080));
        let single = rate_limits(
            &json!({"rate_limit_info":{"rateLimitType":"seven_day","utilization":0.5}}),
        )
        .unwrap();
        assert_eq!(single.windows[0].used_pct, 50.);
    }
    #[tokio::test]
    async fn image_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("input.png");
        image::RgbaImage::new(2, 2).save(&path).unwrap();
        let (v, keys) = blocks("text".into(), vec![path.to_string_lossy().into_owned(); 5])
            .await
            .unwrap();
        assert_eq!(keys.len(), 4);
        assert_eq!(v.len(), 5);
        assert_eq!(v[1]["source"]["media_type"], "image/png");
        assert_eq!(v[1]["source"]["type"], "base64");
    }
}

#[test]
fn checklist_tools_only_emit_snapshots() {
    let mut stream = Stream::default();
    let mut events = Vec::new();
    for (name, input, result) in [
        (
            "TodoWrite",
            json!({"todos":[{"content":"read","status":"in_progress"}]}),
            "ok",
        ),
        (
            "TaskCreate",
            json!({"subject":"test"}),
            "Task #7 created successfully: test",
        ),
        (
            "TaskCreate",
            json!({"subject":"ship"}),
            "Task #9 created successfully: ship",
        ),
        (
            "TaskUpdate",
            json!({"taskId":"7","status":"completed"}),
            "ok",
        ),
        ("TaskUpdate", json!({"taskId":"9","status":"deleted"}), "ok"),
    ] {
        for line in [
            json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"call","name":name,"input":input}]}}),
            json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"call","content":result}]}}),
        ] {
            stream
                .line(&line.to_string(), "secret", "r", |event| {
                    events.push(serde_json::to_value(event).unwrap())
                })
                .unwrap();
        }
    }
    assert_eq!(events.len(), 5);
    assert_eq!(events[0]["steps"][0]["status"], "in_progress");
    assert_eq!(events[3]["steps"][1]["title"], "ship");
    assert_eq!(
        events[4]["steps"],
        json!([{"title":"test","status":"completed"}])
    );
}
