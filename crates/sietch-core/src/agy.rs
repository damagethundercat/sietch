use crate::{bridge::Backend, *};
use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{collections::HashMap, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines},
    process::{ChildStdin, ChildStdout, Command},
    sync::oneshot,
};

pub(crate) fn bridge_command(command: &str, plan: bool) -> bool {
    if command
        .chars()
        .any(|c| c.is_control() || ";|&$<>%()^!`".contains(c))
    {
        return false;
    }
    let mut words = command.split_ascii_whitespace();
    if words.next() != Some("sietch-bridge") {
        return false;
    }
    match words.next() {
        Some("context" | "tools" | "guide" | "options") => true,
        Some(
            "generate" | "pending" | "progress" | "commit" | "action" | "open-panel" | "note"
            | "section" | "layout",
        ) => !plan,
        _ => false,
    }
}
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
            cmd.is_some_and(|c| bridge_command(c, mode == Plan))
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

pub(crate) fn update(
    run: &str,
    u: &Value,
    titles: &mut HashMap<String, String>,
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
    Some(match u["sessionUpdate"].as_str()? {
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
            titles.insert(id.clone(), command.clone());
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
            let command = title().or(titles.remove(&id)).unwrap_or_else(|| id.clone());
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

struct Client<'a> {
    usage: Option<RunLogUsage>,
    dir: &'a str,
    parents: Vec<String>,
    generating: std::collections::HashSet<String>,
    app: &'a Backend,
    run: &'a str,
    mode: AgentAccessMode,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    titles: HashMap<String, String>,
}

fn check(reply: Value) -> Result<Value> {
    if let Some(e) = reply.get("error").filter(|v| !v.is_null()) {
        if e["code"] == -32000 {
            bail!("Antigravity 로그인이 필요합니다. 터미널에서 'agy login'을 실행하세요.")
        }
        bail!(
            "Antigravity: {}",
            e["message"].as_str().unwrap_or("ACP request failed")
        )
    }
    reply.get("result").cloned().context("Missing ACP result")
}

impl Client<'_> {
    async fn write(&mut self, v: Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(&v)?;
        bytes.push(b'\n');
        self.stdin.write_all(&bytes).await?;
        self.stdin.flush().await?;
        Ok(())
    }

    async fn call(&mut self, id: u64, method: &str, params: Value) -> Result<Value> {
        self.write(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await?;
        while let Some(line) = self.lines.next_line().await? {
            if line.trim().is_empty() {
                continue;
            }
            let msg: Value = serde_json::from_str(&line.replace(&self.app.token, "[redacted]"))
                .context("Invalid ACP response")?;
            let p = &msg["params"];
            match msg["method"].as_str() {
                Some("session/update") => {
                    record_usage(&mut self.usage, &p["update"]);
                    if let Some(event) = update(self.run, &p["update"], &mut self.titles) {
                        match &event {
                            AgentEvent::CommandStart { id, .. }
                                if detect_image_generation(&p["update"])
                                    && self.generating.insert(id.clone()) =>
                            {
                                self.app.emit_pending(
                                    self.run,
                                    id,
                                    self.dir,
                                    self.parents.clone(),
                                    "이미지 생성 중…".into(),
                                    Some("AGY 내장 이미지 생성".into()),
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
                }
                Some("session/request_permission") => {
                    self.write(json!({
                        "jsonrpc": "2.0", "id": msg["id"], "result": permission(self.mode, p)
                    }))
                    .await?;
                }
                Some(_) if !msg["id"].is_null() => {
                    self.write(json!({
                        "jsonrpc": "2.0", "id": msg["id"],
                        "error": {"code": -32601, "message": "Method not found"}
                    }))
                    .await?;
                }
                None if msg["id"] == id => return Ok(msg),
                _ => {}
            }
        }
        bail!("Antigravity ACP closed during {method}")
    }

    async fn session(&mut self, cwd: &str, thread: Option<String>) -> Result<(String, bool)> {
        let params = json!({
            "protocolVersion": 1,
            "clientInfo": {"name": "sietch", "version": "0.2.0"},
            "clientCapabilities": {}
        });
        check(self.call(1, "initialize", params).await?)?;
        let mut id = 2;
        if let Some(sid) = thread {
            let reply = self
                .call(
                    id,
                    "session/resume",
                    json!({"sessionId":sid,"cwd":cwd,"mcpServers":[]}),
                )
                .await?;
            if reply["error"].is_null() {
                return Ok((
                    check(reply)?["sessionId"]
                        .as_str()
                        .unwrap_or(&sid)
                        .to_owned(),
                    true,
                ));
            }
            id += 1;
        }
        let result = check(
            self.call(id, "session/new", json!({"cwd":cwd,"mcpServers":[]}))
                .await?,
        )?;
        Ok((
            result["sessionId"]
                .as_str()
                .context("Missing ACP sessionId")?
                .to_owned(),
            false,
        ))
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
) -> Result<(Option<String>, Option<RunLogUsage>)> {
    use AgentAccessMode::{AcceptEdits, Auto, FullAccess, Plan};
    let cfg = app.settings.config()?;
    let mode = options.access_mode.unwrap_or(cfg.agy_access_mode);
    let model = options
        .model
        .as_deref()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or(&cfg.agy_model)
        .trim();
    let effort = options
        .reasoning_effort
        .as_deref()
        .unwrap_or(&cfg.agy_reasoning_effort)
        .trim();
    let wire = match mode {
        AgentAccessMode::Default => "default",
        Plan => "plan",
        AcceptEdits => "accept-edits",
        Auto | FullAccess => "auto",
    };
    let mut cmd = Command::new(settings::resolve_agy(&cfg.agy_path));
    account.apply(&mut cmd)?;
    cmd.args(["acp", "--stdio"]);
    account.apply_agy_acp(&mut cmd)?;
    if mode == FullAccess {
        cmd.arg("--dangerously-skip-permissions");
    }
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd
        .current_dir(&b.space_dir)
        .env(
            "PATH",
            crate::helper::prepend_bin_to_path(app.settings.dir()),
        )
        .env("SIETCH_API_URL", &app.url)
        .env("SIETCH_API_TOKEN", &app.token)
        .env("SIETCH_SPACE_DIR", &b.space_dir)
        .env("SIETCH_SCRATCH_DIR", &b.scratch_dir)
        .env("SIETCH_RUN_ID", run)
        .env_remove("OPENAI_API_KEY")
        .env_remove("GOOGLE_API_KEY")
        .env_remove("GEMINI_API_KEY")
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .stderr(Stdio::piped())
        .spawn()
        .context("Cannot launch Antigravity CLI (agy)")?;
    let mut stderr = child.stderr.take().unwrap();
    let tail = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
    let output = tail.clone();
    let mut drain = tokio::spawn(async move {
        let mut buf = [0; 4096];
        while let Ok(n) = stderr.read(&mut buf).await {
            if n == 0 {
                break;
            }
            let mut bytes = output.lock().unwrap();
            let excess = (bytes.len() + n).saturating_sub(4096);
            bytes.drain(..excess);
            bytes.extend_from_slice(&buf[..n]);
        }
    });
    let mut client = Client {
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
        run,
        mode,
        stdin: child.stdin.take().unwrap(),
        lines: BufReader::new(child.stdout.take().unwrap()).lines(),
        titles: HashMap::new(),
    };
    let exchange = async {
        let resuming = thread.is_some();
        let (sid, resumed) = client.session(&b.space_dir, thread).await?;
        if resuming && !resumed {
            app.emit_event(AgentEvent::Thinking{run_id:run.into(),text:"이전 Antigravity 세션을 이어받지 못해 새 세션으로 전환하고 대화 요약을 전달했습니다.".into(),delta:None});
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
        let (revision, summary) = app.tool_context(&b.space_dir, resumed.then_some(sid.as_str()));
        let (input, images) = codex::context(
            &b,
            &selection,
            &options.references,
            &options.extra_images,
            &user_prompt,
            &app.settings,
            resumed,
            &previous,
            summary.as_deref(),
            options.handoff_context.as_deref(),
            system_prompt,
            AgentProvider::Antigravity,
        );
        app.emit_event(AgentEvent::Thread {
            account_id: None,
            run_id: run.into(),
            thread_id: sid.clone(),
        });
        for (id, key, value) in [
            (4, "mode", wire),
            (5, "model", model),
            (6, "thought_level", effort),
        ] {
            if value.is_empty() {
                continue;
            }
            let reply = client
                .call(
                    id,
                    "session/set_config_option",
                    json!({"sessionId":sid,"configId":key,"value":value}),
                )
                .await?;
            if key != "thought_level"
                || reply["error"]["code"] == -32000
                || reply["error"].is_null()
            {
                check(reply)?;
            }
        }
        let (prompt, attached) = blocks(codex::mode_prompt(mode, input), images).await?;
        {
            let mut runs = app.runs.lock().unwrap();
            let active = runs.get_mut(run).context("Run cancelled")?;
            active.resume_thread = resumed.then(|| sid.clone());
            active.pending_images = attached;
        }
        client.usage = None;
        let reply = check(
            client
                .call(
                    7,
                    "session/prompt",
                    json!({"sessionId":sid,"prompt":prompt}),
                )
                .await?,
        )?;
        record_usage(&mut client.usage, &reply);
        if let Some(counts) = &mut client.usage {
            counts.context_tokens.get_or_insert(counts.total_tokens);
            counts
                .context_window
                .get_or_insert_with(|| codex::estimate_context_window("antigravity", Some(model)));
        }
        app.announced.lock().unwrap().insert(sid.clone(), revision);
        Ok((Some(sid), client.usage.take()))
    };
    let result = tokio::select! {
        _ = rx => Err(anyhow::anyhow!("취소되었습니다")),
        result = exchange => result,
    };
    codex::stop(&mut child).await;
    if result.is_err() {
        let _ = tokio::time::timeout(std::time::Duration::from_millis(200), &mut drain).await;
    }
    drain.abort();
    result.map_err(|err| {
        let detail =
            String::from_utf8_lossy(&tail.lock().unwrap()).replace(&app.token, "[redacted]");
        if detail.trim().is_empty() {
            err
        } else {
            anyhow::anyhow!("{err}: {}", detail.trim())
        }
    })
}
