use crate::{
    bridge::Backend,
    pool::{Acquired, ResidentSlot, SlotFuture, SlotKey},
    *,
};
use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::timeout,
};

#[cfg(test)]
mod tests;

fn cancelled_error() -> runs::ProviderFailure {
    runs::ProviderFailure(AgentErrorKind::Cancelled, "Run cancelled".into())
}
const CANCEL_TIMEOUT: Duration = Duration::from_secs(5);
const REPLY_TIMEOUT: Duration = Duration::from_secs(5);
const EXIT_TIMEOUT: Duration = Duration::from_secs(1);
const STDERR_LIMIT: usize = 4096;

pub(crate) fn permission(mode: AgentAccessMode, p: &Value) -> Value {
    use AgentAccessMode::{AcceptEdits, Auto, FullAccess, Plan};
    let kind = p["toolCall"]["kind"].as_str().unwrap_or_default();
    let allow = match mode {
        Auto | FullAccess => true,
        _ if kind == "execute" => {
            let call = &p["toolCall"];
            let raw = &call["rawInput"];
            let decoded = raw
                .as_str()
                .and_then(|s| serde_json::from_str::<Value>(s).ok());
            let raw = decoded.as_ref().unwrap_or(raw);
            let cmd = raw
                .get("command")
                .or_else(|| raw.get("CommandLine"))
                .or_else(|| call.get("command"))
                .and_then(Value::as_str);
            cmd.is_some_and(|c| bridge_policy::allows(c, mode == Plan))
        }
        AcceptEdits => matches!(kind, "edit" | "read" | "search"),
        AgentAccessMode::Default | Plan => matches!(kind, "read" | "search"),
    };
    let options = p["options"].as_array().into_iter().flatten();
    let target = if allow { "allow_once" } else { "reject_once" };
    let option = options.clone().find(|o| o["kind"] == target).or_else(|| {
        options
            .filter(|o| o["kind"].is_null())
            .find(|o| o["optionId"] == if allow { "allow" } else { "reject" })
    });
    match option.and_then(|o| o["optionId"].as_str()) {
        Some(id) => json!({"outcome":{"outcome":"selected","optionId":id}}),
        None => json!({"outcome":{"outcome":"cancelled"}}),
    }
}

pub(crate) enum ToolCall {
    Command(String),
    Plan,
    Question { emitted: bool },
}

fn questions(input: &Value) -> Option<Vec<AgentQuestion>> {
    let entries = input["questions"].as_array()?;
    let parsed: Vec<_> = entries
        .iter()
        .filter_map(|q| {
            let question = q["question"].as_str()?.trim();
            if question.is_empty() {
                return None;
            }
            let options = q["options"]
                .as_array()?
                .iter()
                .filter_map(|opt| {
                    opt.as_str()
                        .or_else(|| opt["label"].as_str())
                        .or_else(|| opt["text"].as_str())
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .map(str::to_owned)
                })
                .collect();
            let multi_select = [
                "is_multi_select",
                "isMultiSelect",
                "multiSelect",
                "multi_select",
            ]
            .into_iter()
            .find_map(|key| q[key].as_bool())
            .unwrap_or_default();
            Some(AgentQuestion {
                question: question.into(),
                options,
                multi_select,
            })
        })
        .collect();
    (!parsed.is_empty()).then_some(parsed)
}

pub(crate) fn update(
    run: &str,
    u: &Value,
    titles: &mut HashMap<String, ToolCall>,
) -> Option<AgentEvent> {
    use AgentEvent::*;
    let run_id = run.to_owned();
    let text = || u["content"]["text"].as_str().map(str::to_owned);
    let title = || {
        u["title"]
            .as_str()
            .or_else(|| u["name"].as_str())
            .map(str::to_owned)
    };
    let kind = u["sessionUpdate"].as_str()?;
    if matches!(kind, "tool_call" | "tool_call_update") {
        let id = u["toolCallId"].as_str();
        if let Some(id) = id {
            // Keep the emitted marker through terminal updates, which can repeat the input.
            if matches!(titles.get(id), Some(ToolCall::Question { emitted: true })) {
                return None;
            }
            let parsed = questions(&u["rawInput"]).or_else(|| questions(&u["input"]));
            if parsed.is_some()
                || matches!(titles.get(id), Some(ToolCall::Question { .. }))
                || [&u["title"], &u["name"]]
                    .into_iter()
                    .filter_map(Value::as_str)
                    .any(|name| name.to_ascii_lowercase().contains("ask_question"))
            {
                titles.insert(
                    id.into(),
                    ToolCall::Question {
                        emitted: parsed.is_some(),
                    },
                );
                return parsed.map(|questions| QuestionsAsked {
                    run_id,
                    id: id.into(),
                    questions,
                });
            }
        }
        let named_plan = [&u["title"], &u["name"]]
            .into_iter()
            .filter_map(Value::as_str)
            .any(|name| {
                let name = name.to_ascii_lowercase();
                name.contains("update_steps") || name.contains("update_plan")
            });
        let steps = [&u["rawInput"], &u["input"]]
            .into_iter()
            .flat_map(|input| [&input["steps"], &input["plan"]])
            .find_map(|entries| PlanStep::snapshot(entries, &["title", "content", "step"]));
        // A plan call has no command title. Its input and terminal status can arrive separately.
        if named_plan
            || steps.is_some()
            || id.is_some_and(|id| matches!(titles.get(id), Some(ToolCall::Plan)))
        {
            if let Some(id) = id {
                if matches!(u["status"].as_str(), Some("completed" | "failed")) {
                    titles.remove(id);
                } else {
                    titles.insert(id.to_owned(), ToolCall::Plan);
                }
            }
            return steps.map(|steps| PlanUpdated { run_id, steps });
        }
    }
    Some(match kind {
        "plan" => PlanUpdated {
            run_id,
            steps: PlanStep::snapshot(&u["entries"], &["content", "title"])?,
        },
        "agent_thought_chunk" => Thinking {
            delta: None,
            run_id,
            text: text()?,
        },
        "agent_message_chunk" => MessageDelta {
            run_id,
            text: text()?,
        },
        "tool_call" => {
            let id = u["toolCallId"].as_str()?.to_owned();
            let command = title().unwrap_or_else(|| id.clone());
            titles.insert(id.clone(), ToolCall::Command(command.clone()));
            CommandStart {
                run_id,
                id,
                command,
            }
        }
        "tool_call_update" => {
            let exit_code = match u["status"].as_str()? {
                "completed" => Some(0),
                "failed" => Some(1),
                _ => return None,
            };
            let id = u["toolCallId"].as_str()?.to_owned();
            let command = title()
                .or(match titles.remove(&id) {
                    Some(ToolCall::Command(command)) => Some(command),
                    _ => None,
                })
                .unwrap_or_else(|| id.clone());
            let output = u.get("rawOutput").filter(|v| !v.is_null()).map(|v| {
                let s = v
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string());
                s.chars().take(8192).collect()
            });
            CommandEnd {
                run_id,
                id,
                command,
                exit_code,
                output,
            }
        }
        _ => return None,
    })
}

pub(crate) fn detect_image_generation(u: &Value) -> bool {
    let names = format!(
        "{} {}",
        u["title"].as_str().unwrap_or_default(),
        u["name"].as_str().unwrap_or_default()
    )
    .to_ascii_lowercase();
    if names.contains("generate_image") || names.contains("image-generator") {
        return true;
    }
    if !names.contains("subagent") && !names.contains("image") {
        return false;
    }
    fn matches_type(v: &Value) -> bool {
        match v {
            Value::Object(obj) => obj.iter().any(|(k, v)| {
                (k.eq_ignore_ascii_case("typename")
                    && v.as_str()
                        .is_some_and(|s| s.eq_ignore_ascii_case("image-generator")))
                    || matches_type(v)
            }),
            Value::Array(a) => a.iter().any(matches_type),
            _ => false,
        }
    }
    let raw = &u["rawInput"];
    match raw.as_str() {
        Some(s) => serde_json::from_str(s).is_ok_and(|v| matches_type(&v)),
        None => matches_type(raw),
    }
}
fn record_usage(usage: &mut Option<RunLogUsage>, payload: &Value) {
    let update = payload["sessionUpdate"] == "usage_update";
    let data = payload.get("usage").unwrap_or(payload);
    let count = |key: &str| data[key].as_u64();
    let input = count("inputTokens");
    let output = count("outputTokens");
    let total = count("totalTokens");
    let used = count("contextTokens").or_else(|| if update { count("used") } else { None });
    let window = count("contextWindow").or_else(|| if update { count("size") } else { None });
    if input.or(output).or(total).or(used).is_none() {
        return;
    }
    let counts = usage.get_or_insert_with(RunLogUsage::default);
    counts.input_tokens = input.unwrap_or(counts.input_tokens);
    counts.output_tokens = output.unwrap_or(counts.output_tokens);
    counts.cached_input_tokens = count("cachedReadTokens")
        .or(count("cachedInputTokens"))
        .unwrap_or(counts.cached_input_tokens);
    counts.reasoning_output_tokens = count("thoughtTokens")
        .or(count("reasoningOutputTokens"))
        .or(counts.reasoning_output_tokens);
    if total.or(input).or(output).is_some() {
        counts.total_tokens =
            total.unwrap_or_else(|| counts.input_tokens.saturating_add(counts.output_tokens));
    }
    counts.context_tokens = used.or(counts.context_tokens);
    counts.context_window = window.filter(|n| *n > 0).or(counts.context_window);
}

#[test]
fn acp_usage_preserves_context_across_prompt_reply() {
    let mut usage = None;
    record_usage(&mut usage, &json!({"stopReason":"end_turn"}));
    assert!(usage.is_none());
    record_usage(
        &mut usage,
        &json!({"sessionUpdate":"usage_update","used":123,"size":500}),
    );
    record_usage(
        &mut usage,
        &json!({"usage":{"inputTokens":20,"outputTokens":3}}),
    );
    let counts = usage.unwrap();
    assert_eq!(counts.total_tokens, 23);
    assert_eq!(counts.context_tokens, Some(123));
    assert_eq!(counts.context_window, Some(500));
}

/// Config options last applied to the loaded session.
#[derive(Default)]
struct Applied {
    mode: Option<String>,
    model: Option<String>,
    effort: Option<String>,
}

/// A resident `agy acp --stdio` process.
struct Server {
    provider: AgentProvider,
    id: String,
    account: String,
    child: Child,
    /// Taken on shutdown: closing it asks the process to exit.
    stdin: Option<ChildStdin>,
    lines: Lines<BufReader<ChildStdout>>,
    seq: u64,
    initialized: bool,
    supports_system_prompt_append: bool,
    loaded_session: Option<String>,
    native_layers: Vec<HarnessLayer>,
    applied: Applied,
    broken: bool,
    token: String,
    stderr: Arc<Mutex<Vec<u8>>>,
    drain: JoinHandle<()>,
}

impl ResidentSlot for Server {
    fn slot_id(&self) -> &str {
        &self.id
    }
    fn provider(&self) -> AgentProvider {
        self.provider
    }
    fn account_id(&self) -> &str {
        &self.account
    }
    fn loaded_thread_id(&self) -> Option<&str> {
        self.loaded_session.as_deref()
    }
    fn is_alive(&mut self) -> bool {
        !self.broken && matches!(self.child.try_wait(), Ok(None))
    }
    fn shutdown(mut self: Box<Self>) -> SlotFuture<'static> {
        Box::pin(async move {
            drop(self.stdin.take());
            // A broken process may leave tools running if it exits by itself: kill its tree.
            if self.broken || timeout(EXIT_TIMEOUT, self.child.wait()).await.is_err() {
                codex::stop(&mut self.child).await;
            }
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        self.drain.abort();
    }
}

impl Server {
    fn spawn(
        app: &Backend,
        path: &Path,
        account: &ProviderAccount,
        cwd: &str,
        full_access: bool,
        spec: Option<&AcpProviderSpec>,
    ) -> Result<Self> {
        let id = store::id();
        let mut cmd = if spec.is_some() {
            settings::cli_command(path.into())
        } else {
            Command::new(path)
        };
        account.apply(&mut cmd)?;
        if let Some(spec) = spec {
            cmd.args(&spec.args);
        } else {
            cmd.args(["acp", "--stdio"]);
            account.apply_agy_acp(&mut cmd)?;
            if full_access {
                cmd.arg("--dangerously-skip-permissions");
            }
        }
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        #[cfg(unix)]
        cmd.process_group(0);
        cmd.current_dir(cwd)
            .env(
                "PATH",
                crate::helper::prepend_bin_to_path(app.settings.dir()),
            )
            .env("SIETCH_API_URL", &app.url)
            .env("SIETCH_API_TOKEN", &app.token)
            .env("SIETCH_SESSION_SLOT", &id)
            // These change per turn; the bridge resolves them from the slot binding.
            .env_remove("SIETCH_RUN_ID")
            .env_remove("SIETCH_SPACE_DIR")
            .env_remove("SIETCH_SCRATCH_DIR")
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .env_remove("OPENAI_API_KEY")
            .env_remove("GOOGLE_API_KEY")
            .env_remove("GEMINI_API_KEY")
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(spec) = spec {
            cmd.envs(&spec.env);
        }
        let mut child = cmd.spawn().with_context(|| {
            spec.map(|s| format!("Cannot launch ACP provider {}", s.id))
                .unwrap_or_else(|| "Cannot launch Antigravity CLI (agy)".into())
        })?;
        let mut pipe = child.stderr.take().unwrap();
        let stderr = Arc::new(Mutex::new(Vec::<u8>::new()));
        let tail = stderr.clone();
        let drain = tokio::spawn(async move {
            let mut buf = [0; STDERR_LIMIT];
            while let Ok(n) = pipe.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                let mut bytes = tail.lock().unwrap();
                let excess = (bytes.len() + n).saturating_sub(STDERR_LIMIT);
                bytes.drain(..excess);
                bytes.extend_from_slice(&buf[..n]);
            }
        });
        Ok(Self {
            provider: account.provider,
            id,
            account: account.id.clone(),
            stdin: child.stdin.take(),
            lines: BufReader::new(child.stdout.take().unwrap()).lines(),
            child,
            seq: 0,
            initialized: false,
            supports_system_prompt_append: false,
            loaded_session: None,
            native_layers: Vec::new(),
            applied: Applied::default(),
            broken: false,
            token: app.token.clone(),
            stderr,
            drain,
        })
    }

    async fn write(&mut self, v: Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(&v)?;
        bytes.push(b'\n');
        let stdin = self
            .stdin
            .as_mut()
            .context(if self.provider == AgentProvider::Acp {
                "ACP is closed"
            } else {
                "Antigravity ACP is closed"
            })?;
        stdin.write_all(&bytes).await?;
        stdin.flush().await?;
        Ok(())
    }

    async fn send(&mut self, method: &str, params: Value) -> Result<u64> {
        self.seq += 1;
        let id = self.seq;
        self.write(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await?;
        Ok(id)
    }

    /// Cancel safe.
    async fn read(&mut self, method: &str) -> Result<Value> {
        while let Some(line) = self.lines.next_line().await? {
            if !line.trim().is_empty() {
                return serde_json::from_str(&line.replace(&self.token, "[redacted]"))
                    .context("Invalid ACP response");
            }
        }
        if self.provider == AgentProvider::Acp {
            bail!("ACP closed during {method}")
        }
        bail!("Antigravity ACP closed during {method}")
    }

    /// Answers a request from the agent. Ignores notifications and replies.
    async fn respond(
        &mut self,
        msg: &Value,
        permission: impl FnOnce(&Value) -> Value,
    ) -> Result<()> {
        let id = &msg["id"];
        let reply = match msg["method"].as_str() {
            Some("session/request_permission") => {
                json!({"jsonrpc":"2.0","id":id,"result":permission(&msg["params"])})
            }
            Some(_) if !id.is_null() => json!({
                "jsonrpc": "2.0", "id": id,
                "error": {"code": -32601, "message": "Method not found"}
            }),
            _ => return Ok(()),
        };
        timeout(REPLY_TIMEOUT, self.write(reply)).await?
    }

    /// Cancels the prompt `id` and waits until the agent has settled it.
    async fn cancel_prompt(&mut self, id: u64, sid: &str) -> Result<()> {
        self.write(json!({
            "jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": sid}
        }))
        .await?;
        loop {
            let msg = self.read("session/cancel").await?;
            if is_reply(&msg, id) {
                return Ok(());
            }
            self.respond(&msg, |_| json!({"outcome":{"outcome":"cancelled"}}))
                .await?;
        }
    }
}

fn supports_system_prompt_append(result: &Value) -> bool {
    [result, &result["agentCapabilities"], &result["agentInfo"]]
        .into_iter()
        .any(|v| v["_meta"]["antigravity"]["systemPrompt"]["append"] == true)
}

fn session_params(cwd: &str, sid: Option<&str>, append: Option<&str>) -> Value {
    let mut params = json!({"cwd":cwd,"mcpServers":[]});
    if let Some(sid) = sid {
        params["sessionId"] = json!(sid);
    }
    if let Some(prompt) = append.filter(|s| !s.is_empty()) {
        params["_meta"] = json!({"antigravity":{"systemPrompt":{"append":prompt}}});
    }
    params
}

fn is_reply(msg: &Value, id: u64) -> bool {
    msg["method"].is_null() && msg["id"] == id
}

/// One turn on a borrowed server.
struct Client<'a> {
    server: &'a mut Server,
    usage: Option<RunLogUsage>,
    dir: &'a str,
    parents: Vec<String>,
    generating: std::collections::HashSet<String>,
    app: &'a Backend,
    run: &'a str,
    mode: AgentAccessMode,
    titles: HashMap<String, ToolCall>,
}

fn check(provider: AgentProvider, reply: Value) -> Result<Value> {
    let generic = provider == AgentProvider::Acp;
    if let Some(e) = reply.get("error").filter(|v| !v.is_null()) {
        if e["code"] == -32000 {
            bail!(runs::ProviderFailure(
                AgentErrorKind::Auth,
                if generic {
                    "ACP provider login required.".into()
                } else {
                    "Antigravity login required. Run 'agy login' in a terminal.".into()
                }
            ))
        }
        if e["code"] == 429 || e["data"]["status"] == "RESOURCE_EXHAUSTED" {
            bail!(runs::ProviderFailure(
                AgentErrorKind::Quota,
                e["message"]
                    .as_str()
                    .unwrap_or(if generic {
                        "ACP provider quota exceeded"
                    } else {
                        "Antigravity quota exceeded"
                    })
                    .into()
            ))
        }
        bail!(
            "{}: {}",
            if generic { "ACP" } else { "Antigravity" },
            e["message"].as_str().unwrap_or("ACP request failed")
        )
    }
    reply.get("result").cloned().context("Missing ACP result")
}

impl Client<'_> {
    async fn handle(&mut self, msg: &Value) -> Result<()> {
        if msg["method"] == "session/update" {
            self.update(&msg["params"]);
            return Ok(());
        }
        let mode = self.mode;
        self.server.respond(msg, |p| permission(mode, p)).await
    }

    fn update(&mut self, p: &Value) {
        record_usage(&mut self.usage, &p["update"]);
        if self.run.is_empty() {
            return;
        }
        let Some(event) = update(self.run, &p["update"], &mut self.titles) else {
            return;
        };
        match &event {
            AgentEvent::CommandStart { id, .. }
                if detect_image_generation(&p["update"]) && self.generating.insert(id.clone()) =>
            {
                self.app.emit_pending(
                    self.run,
                    id,
                    self.dir,
                    self.parents.clone(),
                    "이미지 생성 중…".into(),
                    Some(
                        if self.server.provider == AgentProvider::Acp {
                            "ACP 이미지 생성"
                        } else {
                            "AGY 내장 이미지 생성"
                        }
                        .into(),
                    ),
                    Some(ArtifactStage::Draft),
                );
            }
            AgentEvent::CommandEnd { id, .. } if self.generating.remove(id) => {
                self.app.finish_pending(self.run, id, None)
            }
            _ => {}
        }
        self.app.emit_event(event);
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.server.send(method, params).await?;
        loop {
            let msg = self.server.read(method).await?;
            if is_reply(&msg, id) {
                return Ok(msg);
            }
            // ACP load replays the transcript already displayed by the desktop.
            if method == "session/load" && msg["method"] == "session/update" {
                continue;
            }
            self.handle(&msg).await?;
        }
    }

    async fn initialize(&mut self) -> Result<()> {
        if !self.server.initialized {
            let params = json!({
                "protocolVersion": 1,
                "clientInfo": {"name": "sietch", "version": "0.2.0"},
                "clientCapabilities": {}
            });
            let result = check(self.server.provider, self.call("initialize", params).await?)?;
            self.server.supports_system_prompt_append = supports_system_prompt_append(&result);
            self.server.initialized = true;
        }
        Ok(())
    }

    /// Loads `thread` or a new session. Returns its id and whether `thread` was continued.
    async fn load_session(
        &mut self,
        thread: Option<&str>,
        require_resume: bool,
        append: Option<&str>,
    ) -> Result<(String, bool)> {
        if let Some(sid) = thread.filter(|sid| self.server.loaded_session.as_deref() == Some(*sid))
        {
            return Ok((sid.to_owned(), true));
        }
        self.server.loaded_session = None;
        self.server.applied = Applied::default();
        let cwd = self.dir;
        let mut resumed = None;
        if let Some(sid) = thread {
            let params = session_params(cwd, Some(sid), append);
            let method = if self.server.provider == AgentProvider::Acp {
                "session/load"
            } else {
                "session/resume"
            };
            let reply = self.call(method, params).await?;
            if reply["error"].is_null() {
                resumed = Some(
                    check(self.server.provider, reply)?["sessionId"]
                        .as_str()
                        .unwrap_or(sid)
                        .to_owned(),
                );
            }
        }
        let continued = resumed.is_some();
        anyhow::ensure!(
            !require_resume || continued,
            "Cannot resume {} session",
            if self.server.provider == AgentProvider::Acp {
                "ACP"
            } else {
                "Antigravity"
            }
        );
        let sid = match resumed {
            Some(sid) => sid,
            None => {
                let params = session_params(cwd, None, append);
                check(
                    self.server.provider,
                    self.call("session/new", params).await?,
                )?["sessionId"]
                    .as_str()
                    .context("Missing ACP sessionId")?
                    .to_owned()
            }
        };
        self.server.loaded_session = Some(sid.clone());
        Ok((sid, continued))
    }

    async fn configure(&mut self, sid: &str, mode: &str, model: &str, effort: &str) -> Result<()> {
        for (key, value) in [("mode", mode), ("model", model), ("thought_level", effort)] {
            let applied = &self.server.applied;
            let current = match key {
                "mode" => &applied.mode,
                "model" => &applied.model,
                _ => &applied.effort,
            };
            if value.is_empty() || current.as_deref() == Some(value) {
                continue;
            }
            let params = json!({"sessionId":sid,"configId":key,"value":value});
            let reply = self.call("session/set_config_option", params).await?;
            if self.server.provider == AgentProvider::Acp
                && matches!(reply["error"]["code"].as_i64(), Some(-32601 | -32602))
            {
                continue;
            }
            if key != "thought_level"
                || reply["error"]["code"] == -32000
                || reply["error"].is_null()
            {
                check(self.server.provider, reply)?;
            }
            let applied = &mut self.server.applied;
            let value = Some(value.to_owned());
            match key {
                "mode" => applied.mode = value,
                "model" => {
                    applied.model = value;
                    // Thought levels belong to a model, so the agent may have reset this one.
                    applied.effort = None;
                }
                _ => applied.effort = value,
            }
        }
        Ok(())
    }

    /// Reads until the prompt `id` is answered. Returns None if it was cancelled and settled;
    /// after an error the process is in an unknown state.
    async fn finish_prompt(
        &mut self,
        mut id: u64,
        sid: &str,
        steer_rx: &mut mpsc::UnboundedReceiver<runs::SteerPayload>,
        cancel: &mut oneshot::Receiver<()>,
    ) -> Result<Option<Value>> {
        loop {
            let msg = tokio::select! {
                biased;
                _ = &mut *cancel => {
                    let settled = timeout(CANCEL_TIMEOUT, self.server.cancel_prompt(id, sid)).await;
                    anyhow::ensure!(matches!(settled, Ok(Ok(()))), cancelled_error());
                    return Ok(None);
                }
                Some(payload) = steer_rx.recv() => {
                    let (prompt, attached) = blocks(payload.prompt, payload.extra_images).await?;
                    id = self.server.send("session/prompt", json!({"sessionId":sid,"prompt":prompt})).await?;
                    if let Some(active) = self.app.runs.lock().unwrap().get_mut(self.run) {
                        active.pending_images.extend(attached);
                    }
                    continue;
                }
                msg = self.server.read("session/prompt") => msg?,
            };
            if is_reply(&msg, id) {
                return check(self.server.provider, msg).map(Some);
            }
            // ACP settles superseded prompts independently. Authentication loss is session-wide.
            if msg["method"].is_null() && msg["id"].as_u64().is_some_and(|old| old < id) {
                if msg["error"]["code"] == -32000 || msg["error"]["data"]["fatal"] == true {
                    check(self.server.provider, msg)?;
                }
                continue;
            }
            self.handle(&msg).await?;
        }
    }
}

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
            blocks.push(json!({"type":"image","mimeType":mime,"data":STANDARD.encode(bytes)}));
        }
    }
    Ok((blocks, attached))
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
    use AgentAccessMode::{AcceptEdits, Auto, FullAccess, Plan};
    let cfg = app.settings.config()?;
    let provider = account.provider;
    let spec = if provider == AgentProvider::Acp {
        Some(acp_registry::selected(
            &cfg,
            options
                .acp_provider_id
                .as_deref()
                .unwrap_or(&cfg.acp_provider_id),
        )?)
    } else {
        None
    };
    let (default_mode, default_model, default_effort) = if let Some(spec) = &spec {
        let model = if spec.id == cfg.acp_provider_id && !cfg.acp_model.trim().is_empty() {
            cfg.acp_model.as_str()
        } else {
            spec.default_model.as_deref().unwrap_or_default()
        };
        (cfg.acp_access_mode, model, &cfg.acp_reasoning_effort)
    } else {
        (
            cfg.agy_access_mode,
            cfg.agy_model.as_str(),
            &cfg.agy_reasoning_effort,
        )
    };
    let label = spec.as_ref().map_or("Antigravity", |s| s.name.as_str());
    let mode = options.access_mode.unwrap_or(default_mode);
    let model = options
        .model
        .as_deref()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or(default_model)
        .trim();
    let effort = options
        .reasoning_effort
        .as_deref()
        .unwrap_or(default_effort)
        .trim();
    let wire = match mode {
        AgentAccessMode::Default => "default",
        Plan => "plan",
        AcceptEdits => "accept-edits",
        Auto | FullAccess => "auto",
    };
    let (path, identity) = if let Some(spec) = &spec {
        use sha2::{Digest, Sha256};
        let path = acp_registry::resolve(&spec.command)
            .with_context(|| format!("ACP executable not found: {}", spec.command))?;
        let digest = Sha256::digest(serde_json::to_vec(spec)?);
        (path, format!("acp:{}:{}", spec.id, STANDARD.encode(digest)))
    } else {
        (settings::resolve_agy(&cfg.agy_path), "agy".into())
    };
    let full_access = mode == FullAccess;
    let key = SlotKey {
        account_id: account.id.clone(),
        fingerprint: format!(
            "{identity}:{}:full={full_access}:cwd={}:blind={}:creator={}",
            path.display(),
            b.space_dir,
            u8::from(options.blind_mode),
            u8::from(options.creator_mode)
        ),
    };
    let mut lease = match app.pool.acquire(provider, &key, thread.as_deref())? {
        Acquired::Reused(lease) => lease,
        Acquired::Vacant(ticket) => ticket.fill(Box::new(Server::spawn(
            app,
            &path,
            account,
            &b.space_dir,
            full_access,
            spec.as_ref(),
        )?)),
    };
    let server = lease.downcast::<Server>().context("Invalid ACP slot")?;
    // Earlier turns' diagnostics must not be blamed for a failure of this one.
    server.stderr.lock().unwrap().clear();
    let guard = app.bind_slot(server.id.clone(), run.to_owned(), b.space_dir.clone());
    let mut client = Client {
        server: &mut *server,
        usage: None,
        dir: &b.space_dir,
        parents: app
            .runs
            .lock()
            .unwrap()
            .get(run)
            .map(|a| a.log.selected_artifact_ids.clone())
            .unwrap_or_default(),
        generating: Default::default(),
        app,
        run: if compact { "" } else { run },
        mode,
        titles: HashMap::new(),
    };
    // Only a new ACP load can accept system metadata. Warm sessions still need changed layers.
    let loading = thread.is_none() || client.server.loaded_session != thread;
    let system_layers = || {
        let mut layers = codex::harness_layers(
            &cfg,
            app.settings.dir(),
            &b.space_dir,
            None,
            false,
            None,
            system_prompt,
            options.blind_mode,
        );
        layers.retain(codex::static_layer);
        layers
    };
    if compact {
        client.initialize().await?;
        let appended = (loading && client.server.supports_system_prompt_append).then(system_layers);
        let append = appended
            .as_ref()
            .map(|layers| codex::render(layers, false, &mut Default::default()));
        let (sid, resumed) = client
            .load_session(thread.as_deref(), true, append.as_deref())
            .await?;
        if loading {
            client.server.native_layers = appended.unwrap_or_default();
        }
        anyhow::ensure!(
            resumed && thread.as_ref() == Some(&sid),
            "Cannot resume {label} session"
        );
        client.configure(&sid, wire, model, effort).await?;
        client.usage = None;
        let reply = check(
            provider,
            client
                .call(
                    "session/prompt",
                    json!({"sessionId":sid,"prompt":[{"type":"text","text":"/compact"}]}),
                )
                .await?,
        )?;
        anyhow::ensure!(
            reply["stopReason"].as_str().is_none_or(|s| s == "end_turn"),
            "{label} compaction interrupted"
        );
        let mut usage = client.usage.take();
        record_usage(&mut usage, &reply);
        drop(guard);
        app.pool.release(lease).await;
        return Ok((Some(sid), usage));
    }
    let (steer_tx, mut steer_rx) = mpsc::unbounded_channel::<runs::SteerPayload>();
    let start = async {
        client.initialize().await?;
        let appended = (loading && client.server.supports_system_prompt_append).then(system_layers);
        let append = appended
            .as_ref()
            .map(|layers| codex::render(layers, false, &mut Default::default()));
        let (sid, resumed) = client
            .load_session(thread.as_deref(), false, append.as_deref())
            .await?;
        if thread.is_some() && !resumed {
            app.emit_event(AgentEvent::Thinking{run_id:run.into(),text:format!("이전 {label} 세션을 이어받지 못해 새 세션으로 전환하고 대화 요약을 전달했습니다."),delta:None});
        }
        let previous = if resumed {
            app.attached
                .lock()
                .unwrap()
                .get(&sid)
                .cloned()
                .unwrap_or_default()
        } else {
            Default::default()
        };
        let (mut snapshot, summary) =
            app.tool_context(&b.space_dir, resumed.then_some(sid.as_str()));
        let mut layers = codex::harness_layers(
            &cfg,
            app.settings.dir(),
            &b.space_dir,
            Some(&user_prompt),
            resumed && !snapshot.after_compaction,
            summary.as_deref(),
            system_prompt,
            options.blind_mode,
        );
        if loading {
            client.server.native_layers = appended.unwrap_or_default();
        }
        if (loading || snapshot.after_compaction) && !client.server.native_layers.is_empty() {
            // Seed only what this ACP session actually received. A later edit to
            // custom or role instructions must still reach the warm session.
            codex::render(&client.server.native_layers, false, &mut snapshot);
            layers.retain(|layer| {
                !codex::static_layer(layer) || (resumed && layer.delivery == "changed")
            });
        }
        let harness = codex::render(&layers, resumed, &mut snapshot);
        let (input, images) = codex::context_with_harness(
            &b,
            &selection,
            &options.references,
            &options.extra_images,
            options.blind_mode,
            options.creator_mode,
            &user_prompt,
            resumed,
            &previous,
            options.handoff_context.as_deref(),
            provider,
            &mut snapshot,
            harness,
        );
        app.emit_event(AgentEvent::Thread {
            account_id: None,
            run_id: run.into(),
            thread_id: sid.clone(),
        });
        client.configure(&sid, wire, model, effort).await?;
        let (prompt, attached) = blocks(codex::mode_prompt(mode, input), images).await?;
        {
            let mut runs = app.runs.lock().unwrap();
            let active = runs.get_mut(run).context("Run cancelled")?;
            active.resume_thread = resumed.then(|| sid.clone());
            active.pending_images = attached;
        }
        client.usage = None;
        let params = json!({"sessionId":sid,"prompt":prompt});
        let request = client.server.send("session/prompt", params).await?;
        app.runs
            .lock()
            .unwrap()
            .get_mut(run)
            .context("Run cancelled")?
            .steer_tx = Some(steer_tx);
        Ok::<_, anyhow::Error>((sid, snapshot, request))
    };
    // Interrupting the setup can leave a half-written request behind, so that retires the slot.
    let started = tokio::select! {
        biased;
        _ = &mut *rx => Err(None),
        started = start => started.map_err(Some),
    };
    let outcome = match started {
        Ok((sid, snapshot, request)) => client
            .finish_prompt(request, &sid, &mut steer_rx, rx)
            .await
            .map(|reply| reply.map(|reply| (sid, snapshot, reply))),
        Err(error) => Err(error.unwrap_or_else(|| anyhow::anyhow!(cancelled_error()))),
    };
    if let Some(active) = app.runs.lock().unwrap().get_mut(run) {
        active.steer_tx = None;
    }
    let mut usage = client.usage.take();
    drop(guard);
    let error = match outcome {
        Ok(reply) => {
            app.pool.release(lease).await;
            let (sid, snapshot, reply) = reply.with_context(cancelled_error)?;
            record_usage(&mut usage, &reply);
            if let Some(counts) = &mut usage {
                counts.context_tokens.get_or_insert(counts.total_tokens);
                counts.context_window.get_or_insert_with(|| {
                    codex::estimate_context_window(
                        if spec.is_some() { "acp" } else { "antigravity" },
                        Some(model),
                    )
                });
            }
            app.announced.lock().unwrap().insert(sid.clone(), snapshot);
            return Ok((Some(sid), usage));
        }
        Err(error) => error,
    };
    server.broken = true;
    let cancelled = error
        .downcast_ref::<runs::ProviderFailure>()
        .is_some_and(|e| e.0 == AgentErrorKind::Cancelled);
    if !cancelled {
        // Lets a process that just died flush its last words.
        let _ = timeout(Duration::from_millis(200), &mut server.drain).await;
    }
    let stderr = server.stderr.clone();
    app.pool.retire(lease).await;
    let detail = String::from_utf8_lossy(&stderr.lock().unwrap()).replace(&app.token, "[redacted]");
    if cancelled || detail.trim().is_empty() {
        Err(error)
    } else {
        let message = format!("{error}: {}", detail.trim());
        Err(error.context(message))
    }
}

#[test]
fn plan_update() {
    let event = update("r",&json!({"sessionUpdate":"plan","entries":[{"content":"read","status":"done"},{"title":"test","status":"skipped"}]}),&mut HashMap::new()).unwrap();
    assert_eq!(
        serde_json::to_value(event).unwrap(),
        json!({"kind":"plan_updated","runId":"r","steps":[{"title":"read","status":"completed"},{"title":"test","status":"skipped"}]})
    );
}

#[test]
fn update_steps_tool_call() {
    let mut titles = HashMap::new();
    let start = json!({"sessionUpdate":"tool_call","toolCallId":"p","title":"Run UPDATE_STEPS","rawInput":{"steps":[{"title":"Build","status":"done"}]}});
    let event = update("r", &start, &mut titles).unwrap();
    assert_eq!(
        json!(event),
        json!({"kind":"plan_updated","runId":"r","steps":[{"title":"Build","status":"completed"}]})
    );
    let end = json!({"sessionUpdate":"tool_call_update","toolCallId":"p","status":"completed"});
    assert!(update("r", &end, &mut titles).is_none());
    assert!(titles.is_empty());
}

#[test]
fn update_steps_tool_call_update() {
    let mut titles = HashMap::new();
    let start = json!({"sessionUpdate":"tool_call","toolCallId":"p","title":"Run tool","name":"update_steps"});
    assert!(update("r", &start, &mut titles).is_none());
    let progress = json!({"sessionUpdate":"tool_call_update","toolCallId":"p","input":{"steps":[{"content":"Build"}]}});
    assert!(
        matches!(update("r",&progress,&mut titles),Some(AgentEvent::PlanUpdated {steps,..}) if steps[0].title=="Build")
    );
    let end = json!({"sessionUpdate":"tool_call_update","toolCallId":"p","status":"completed","rawInput":{"plan":[{"step":"Test"}]}});
    assert!(
        matches!(update("r",&end,&mut titles),Some(AgentEvent::PlanUpdated {steps,..}) if steps[0].title=="Test")
    );
    assert!(titles.is_empty());
}
