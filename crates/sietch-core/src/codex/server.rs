use super::*;
use crate::pool::{Acquired, ResidentSlot, SlotFuture, SlotKey};
use tokio::{
    io::Lines,
    process::{ChildStdin, ChildStdout},
    sync::mpsc,
    time::timeout,
};

struct Server {
    id: String,
    account: String,
    thread: Option<String>,
    child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    seq: u64,
    broken: bool,
    token: String,
}

impl ResidentSlot for Server {
    fn slot_id(&self) -> &str {
        &self.id
    }
    fn provider(&self) -> AgentProvider {
        AgentProvider::Codex
    }
    fn account_id(&self) -> &str {
        &self.account
    }
    fn loaded_thread_id(&self) -> Option<&str> {
        self.thread.as_deref()
    }
    fn is_alive(&mut self) -> bool {
        !self.broken && matches!(self.child.try_wait(), Ok(None))
    }
    fn shutdown(mut self: Box<Self>) -> SlotFuture<'static> {
        Box::pin(async move { stop(&mut self.child).await })
    }
    fn on_thread_idle(&mut self) -> SlotFuture<'_> {
        Box::pin(async move {
            self.broken = self.unsubscribe().await.is_err();
        })
    }
}

fn approval(method: &str, p: &Value, mode: AgentAccessMode) -> Option<Value> {
    use AgentAccessMode::*;
    let auto = matches!(mode, Auto | FullAccess);
    let allow = match method {
        "item/commandExecution/requestApproval" => {
            auto || p["command"]
                .as_str()
                .is_some_and(|s| bridge_policy::allows(s, mode == Plan))
        }
        "item/fileChange/requestApproval" => auto || mode == AcceptEdits,
        "item/permissions/requestApproval" => {
            return Some(
                json!({"permissions":if auto {p["permissions"].clone()}else{json!({})},"scope":"turn"}),
            )
        }
        _ if method.ends_with("/requestApproval") => auto,
        _ => return None,
    };
    Some(json!({"decision":if allow {"accept"} else {"decline"}}))
}

fn result(msg: &Value) -> Result<&Value> {
    if let Some(e) = msg.get("error") {
        bail!("{}", e["message"].as_str().unwrap_or("Codex RPC failed"))
    }
    msg.get("result").context("Missing Codex result")
}

impl Server {
    fn spawn(app: &Backend, path: &str, account: &ProviderAccount, isolate: bool) -> Result<Self> {
        let id = id();
        let mut cmd = settings::command(path);
        account.apply_agent(&mut cmd, app.settings.dir(), isolate)?;
        let mut child = cmd
            .args(["app-server", "--stdio"])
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
            .env_remove("OPENAI_API_KEY")
            .env_remove("GOOGLE_API_KEY")
            .env_remove("GEMINI_API_KEY")
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self {
            id,
            account: account.id.clone(),
            thread: None,
            stdin: child.stdin.take().unwrap(),
            lines: BufReader::new(child.stdout.take().unwrap()).lines(),
            child,
            seq: 0,
            broken: false,
            token: app.token.clone(),
        })
    }

    async fn write(&mut self, msg: Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(&msg)?;
        bytes.push(b'\n');
        timeout(Duration::from_secs(5), async {
            self.stdin.write_all(&bytes).await?;
            self.stdin.flush().await
        })
        .await??;
        Ok(())
    }
    async fn send(&mut self, method: &str, params: Value) -> Result<u64> {
        self.seq += 1;
        self.write(json!({"id":self.seq,"method":method,"params":params}))
            .await?;
        Ok(self.seq)
    }
    async fn read(&mut self) -> Result<Value> {
        let line = self
            .lines
            .next_line()
            .await?
            .context("Codex app-server disconnected")?;
        Ok(serde_json::from_str(
            &line.replace(&self.token, "[redacted]"),
        )?)
    }
    async fn respond(&mut self, msg: &Value, mode: AgentAccessMode) -> Result<()> {
        let id = &msg["id"];
        let reply = match approval(
            msg["method"].as_str().unwrap_or_default(),
            &msg["params"],
            mode,
        ) {
            Some(value) => json!({"id":id,"result":value}),
            None => json!({"id":id,"error":{"code":-32601,"message":"Method not found"}}),
        };
        self.write(reply).await
    }
    async fn call(&mut self, method: &str, params: Value, mode: AgentAccessMode) -> Result<Value> {
        let id = self.send(method, params).await?;
        loop {
            let msg = self.read().await?;
            if msg.get("id").is_none() {
                continue;
            }
            if msg.get("method").is_some() {
                self.respond(&msg, mode).await?
            } else if msg["id"] == id {
                return Ok(result(&msg)?.clone());
            }
        }
    }
    async fn unsubscribe(&mut self) -> Result<()> {
        if let Some(tid) = self.thread.take() {
            if let Err(e) = self
                .call(
                    "thread/unsubscribe",
                    json!({"threadId":tid}),
                    AgentAccessMode::Plan,
                )
                .await
            {
                if !matches!(e.to_string().as_str(), "notLoaded" | "notSubscribed") {
                    return Err(e);
                }
            }
        }
        Ok(())
    }
    async fn interrupt(&mut self, thread: &str, turn: &str) -> Result<()> {
        self.send("turn/interrupt", json!({"threadId":thread,"turnId":turn}))
            .await?;
        loop {
            let msg = self.read().await?;
            if msg.get("id").is_some() && msg.get("method").is_some() {
                self.respond(&msg, AgentAccessMode::Plan).await?;
            } else if msg["method"] == "turn/completed"
                && msg["params"]["threadId"] == thread
                && msg["params"]["turn"]["id"] == turn
            {
                return Ok(());
            }
        }
    }

    async fn initialize(&mut self) -> Result<()> {
        let response = self
            .call(
                "initialize",
                json!({"clientInfo":{"name":"sietch","version":"0.1.0"}}),
                AgentAccessMode::Plan,
            )
            .await?;
        anyhow::ensure!(response.is_object(), "Invalid Codex initialize response");
        Ok(())
    }
}

fn inputs(text: &str, images: &[String]) -> Vec<Value> {
    let mut input = vec![json!({"type":"text","text":text})];
    input.extend(
        images
            .iter()
            .map(|path| json!({"type":"localImage","path":path})),
    );
    input
}

type Outcome = (Option<String>, Option<RunLogUsage>);

// None is reserved for startup incompatibility. Never replay a post-initialize failure.
#[allow(clippy::too_many_arguments)]
pub(super) async fn execute(
    app: &Backend,
    run: &str,
    b: &SpaceBoard,
    input: &str,
    images: &[String],
    thread: Option<&str>,
    options: &AgentRunOptions,
    cfg: &settings::Config,
    account: &ProviderAccount,
    cancel: &mut oneshot::Receiver<()>,
    compacted: &mut bool,
    compact: bool,
) -> Result<Option<Outcome>> {
    let path = settings::resolve(&cfg.codex_path);
    let key = SlotKey {
        account_id: account.id.clone(),
        fingerprint: format!(
            "codex:{}:blind={}:creator={}:iso={}",
            path.display(),
            u8::from(options.blind_mode),
            u8::from(options.creator_mode),
            u8::from(cfg.harness.isolate_cli)
        ),
    };
    let mut lease = match app.pool.acquire(AgentProvider::Codex, &key, thread)? {
        Acquired::Reused(lease) => lease,
        Acquired::Vacant(ticket) => {
            let Ok(server) = Server::spawn(
                app,
                &path.to_string_lossy(),
                account,
                cfg.harness.isolate_cli,
            ) else {
                return Ok(None);
            };
            let mut lease = ticket.fill(Box::new(server));
            let server = lease.downcast::<Server>().unwrap();
            let initialized = tokio::select! {
                _ = &mut *cancel => None,
                r = timeout(Duration::from_secs(10), server.initialize()) => Some(matches!(r, Ok(Ok(())))),
            };
            if initialized != Some(true) {
                app.pool.retire(lease).await;
                anyhow::ensure!(initialized.is_some(), "취소되었습니다");
                return Ok(None);
            }
            server.write(json!({"method":"initialized"})).await?;
            lease
        }
    };
    let server = lease.downcast::<Server>().context("Invalid Codex slot")?;
    let guard = app.bind_slot(server.id.clone(), run.to_owned(), b.space_dir.clone());
    let mode = options.access_mode.unwrap_or(cfg.codex_access_mode);
    let (model, effort, sandbox) = parameters(cfg, options);
    let approval_policy = if matches!(mode, AgentAccessMode::Auto | AgentAccessMode::FullAccess) {
        "never"
    } else {
        "on-request"
    };
    let mut params = json!({"cwd": b.space_dir, "approvalPolicy": approval_policy});
    if !model.is_empty() {
        params["model"] = json!(model)
    }
    if options.fast_mode.unwrap_or(cfg.codex_fast_mode) {
        params["serviceTier"] = json!("fast")
    }
    let start = async {
        if thread.is_none() || server.loaded_thread_id() != thread {
            server.unsubscribe().await?;
            let mut init = params.clone();
            init["sandbox"] = json!(sandbox);
            let method = if let Some(tid) = thread {
                init["threadId"] = json!(tid);
                "thread/resume"
            } else {
                "thread/start"
            };
            let response = server.call(method, init, mode).await?;
            server.thread = Some(
                response["thread"]["id"]
                    .as_str()
                    .context("Missing Codex thread id")?
                    .into(),
            );
        }
        let tid = server.thread.clone().context("No Codex thread")?;
        params["threadId"] = json!(tid);
        params["input"] = json!(inputs(input, images));
        params["sandboxPolicy"] = match mode {
            AgentAccessMode::Plan | AgentAccessMode::Default => {
                json!({"type":"readOnly","networkAccess":false})
            }
            AgentAccessMode::AcceptEdits | AgentAccessMode::Auto => {
                json!({"type":"workspaceWrite","networkAccess":true})
            }
            AgentAccessMode::FullAccess => json!({"type":"dangerFullAccess"}),
        };
        if !effort.is_empty() {
            params["effort"] = json!(effort)
        }
        if compact {
            anyhow::ensure!(
                Some(tid.as_str()) == thread,
                "Codex resumed a different thread"
            );
            let request = server
                .send("thread/compact/start", json!({"threadId":tid}))
                .await?;
            return Ok((tid, request, Some(params)));
        }
        app.emit_event(Thread {
            run_id: run.into(),
            thread_id: tid.clone(),
            account_id: None,
        });
        let request = server.send("turn/start", params).await?;
        Ok::<_, anyhow::Error>((tid, request, None))
    };
    let started = tokio::select! {
        _ = &mut *cancel => Err(anyhow::anyhow!("취소되었습니다")),
        r = timeout(Duration::from_secs(60), start) => r.map_err(anyhow::Error::from).and_then(|r| r),
    };
    let outcome = match started {
        Ok((tid, request, fallback)) => {
            let mut turn = Turn {
                app,
                run,
                tid,
                mode,
                space: &b.space_dir,
                streamed: HashSet::new(),
                usage: None,
                compacted,
            };
            if let Some(params) = fallback {
                turn.compact(server, request, params).await.map(Ok)
            } else {
                turn.drive(server, request, cancel).await
            }
        }
        Err(e) => Err(e),
    };
    if let Some(active) = app.runs.lock().unwrap().get_mut(run) {
        active.steer_tx = None
    }
    drop(guard);
    if outcome.is_ok() {
        app.pool.release(lease).await
    } else {
        app.pool.retire(lease).await
    }
    outcome?.map(Some)
}

struct Turn<'a> {
    app: &'a Backend,
    run: &'a str,
    tid: String,
    mode: AgentAccessMode,
    space: &'a str,
    streamed: HashSet<String>,
    usage: Option<RunLogUsage>,
    compacted: &'a mut bool,
}
impl Turn<'_> {
    async fn compact(
        &mut self,
        server: &mut Server,
        mut request: u64,
        params: Value,
    ) -> Result<Outcome> {
        let mut fallback = Some(params);
        let mut turn = None;
        loop {
            let msg = server.read().await?;
            if msg.get("id").is_some() {
                if msg.get("method").is_some() {
                    server.respond(&msg, self.mode).await?;
                    continue;
                }
                if msg["id"] != request {
                    continue;
                }
                if msg["error"]["code"] == -32601 && fallback.is_some() {
                    request = server.send("turn/start", fallback.take().unwrap()).await?;
                    continue;
                }
                let reply = result(&msg)?;
                if let Some(id) = reply["turn"]["id"].as_str() {
                    turn = Some(id.to_owned());
                }
                continue;
            }
            let p = &msg["params"];
            if p["threadId"] != self.tid {
                continue;
            }
            match msg["method"].as_str().unwrap_or_default() {
                "turn/started" => turn = p["turn"]["id"].as_str().map(str::to_owned),
                "thread/tokenUsage/updated" => self.notify("thread/tokenUsage/updated", p),
                "thread/compacted" => break,
                "turn/completed" if turn.as_ref().is_none_or(|id| p["turn"]["id"] == *id) => {
                    anyhow::ensure!(
                        p["turn"]["status"] == "completed",
                        "Codex compaction failed"
                    );
                    break;
                }
                _ => {}
            }
        }
        Ok((Some(self.tid.clone()), self.usage.take()))
    }
    // Outer errors mean the wire is no longer synchronized. A terminal turn
    // (including a confirmed interruption) leaves a reusable server.
    async fn drive(
        &mut self,
        server: &mut Server,
        request: u64,
        cancel: &mut oneshot::Receiver<()>,
    ) -> Result<Result<Outcome>> {
        let (tx, mut rx) = mpsc::unbounded_channel::<runs::SteerPayload>();
        let mut turn = None::<String>;
        let mut steering = HashSet::new();
        let startup = tokio::time::sleep(Duration::from_secs(60));
        tokio::pin!(startup);
        loop {
            let msg = tokio::select! {
                biased;
                _ = &mut *cancel => {
                    if let Some(id) = turn {
                        let interrupt = server.interrupt(&self.tid, &id);
                        if matches!(timeout(Duration::from_secs(5), interrupt).await, Ok(Ok(()))) {
                            return Ok(Err(anyhow::anyhow!("취소되었습니다")))
                        }
                    }
                    bail!("취소되었습니다")
                }
                _ = &mut startup, if turn.is_none() => bail!("Codex turn/start timed out"),
                Some(payload) = rx.recv() => {
                    let paths = validated_images(self.space, &payload.extra_images)?;
                    let params = json!({
                        "threadId": self.tid,
                        "expectedTurnId": turn,
                        "input": inputs(&payload.prompt, &paths),
                    });
                    steering.insert(server.send("turn/steer", params).await?);
                    continue
                }
                msg = server.read() => msg?,
            };
            let p = &msg["params"];
            let method = msg["method"].as_str().unwrap_or_default();
            let started = if let Some(id) = msg.get("id") {
                if !method.is_empty() {
                    server.respond(&msg, self.mode).await?;
                    continue;
                }
                if id != request {
                    if id.as_u64().is_some_and(|n| steering.remove(&n)) {
                        if let Err(err) = result(&msg) {
                            eprintln!("Codex turn/steer rejected: {err}");
                        }
                    }
                    continue;
                }
                Some(result(&msg)?)
            } else {
                if p["threadId"].as_str().is_some_and(|t| t != self.tid) {
                    continue;
                }
                (method == "turn/started").then_some(p)
            };
            if let Some(started) = started {
                let id = started["turn"]["id"]
                    .as_str()
                    .context("Missing Codex turn id")?;
                if turn.is_none() {
                    turn = Some(id.into());
                    if let Some(active) = self.app.runs.lock().unwrap().get_mut(self.run) {
                        active.steer_tx = Some(tx.clone())
                    }
                }
                continue;
            }
            if turn.is_none()
                || p["turnId"]
                    .as_str()
                    .is_some_and(|id| Some(id) != turn.as_deref())
            {
                continue;
            }
            if method == "turn/completed" && p["turn"]["id"].as_str() == turn.as_deref() {
                let t = &p["turn"];
                return Ok(match t["status"].as_str() {
                    Some("completed") => Ok((Some(self.tid.clone()), self.usage.take())),
                    Some("interrupted") => Err(anyhow::anyhow!("취소되었습니다")),
                    _ => Err(anyhow::anyhow!(
                        "{}",
                        t["error"]["message"]
                            .as_str()
                            .or(t["error"].as_str())
                            .unwrap_or("Codex turn failed")
                    )),
                });
            }
            self.notify(method, p);
        }
    }

    fn notify(&mut self, method: &str, p: &Value) {
        let run_id = self.run.to_owned();
        match method {
            "turn/plan/updated" => {
                if let Some(steps) = codex_plan(p) {
                    self.app.emit_event(PlanUpdated { run_id, steps });
                }
            }
            "item/agentMessage/delta"
            | "item/reasoning/summaryTextDelta"
            | "item/reasoning/textDelta" => {
                let Some(delta) = p["delta"].as_str().filter(|s| !s.is_empty()) else {
                    return;
                };
                if let Some(id) = p["itemId"].as_str() {
                    self.streamed.insert(id.into());
                }
                let text = delta.into();
                self.app.emit_event(if method == "item/agentMessage/delta" {
                    MessageDelta { run_id, text }
                } else {
                    Thinking {
                        run_id,
                        text,
                        delta: Some(true),
                    }
                })
            }
            "item/started" | "item/completed" => self.item(&p["item"], method == "item/completed"),
            "thread/compacted" => {
                self.app.mark_compacted(&self.tid);
                *self.compacted = true;
                if let Some(active) = self.app.runs.lock().unwrap().get_mut(self.run) {
                    active.pending_images.clear()
                }
            }
            "thread/tokenUsage/updated" => {
                let u = &p["tokenUsage"];
                let total = &u["total"];
                // runs::end_run applies the persisted watermark once.
                if let Some(total_tokens) = total["totalTokens"].as_u64() {
                    self.usage = Some(RunLogUsage {
                        total_tokens,
                        input_tokens: total["inputTokens"].as_u64().unwrap_or_default(),
                        output_tokens: total["outputTokens"].as_u64().unwrap_or_default(),
                        cached_input_tokens: total["cachedInputTokens"]
                            .as_u64()
                            .unwrap_or_default(),
                        reasoning_output_tokens: total["reasoningOutputTokens"].as_u64(),
                        context_tokens: u["last"]["totalTokens"].as_u64(),
                        context_window: u["modelContextWindow"].as_u64().filter(|n| *n > 0),
                    })
                }
            }
            _ => {}
        }
    }

    fn item(&mut self, item: &Value, done: bool) {
        let Some(id) = item["id"].as_str() else {
            return;
        };
        let run_id = self.run.to_owned();
        let kind = item["type"].as_str().unwrap_or_default();
        let command = match kind {
            "agentMessage" | "reasoning" => {
                if !done || self.streamed.remove(id) {
                    return;
                }
                if let Some(text) = extract_text(item) {
                    self.app.emit_event(if kind == "agentMessage" {
                        MessageDone { run_id, text }
                    } else {
                        Thinking {
                            run_id,
                            text,
                            delta: None,
                        }
                    })
                }
                return;
            }
            "commandExecution" => item["command"].as_str().unwrap_or_default().into(),
            "fileChange" => format!(
                "file_change {}",
                item["changes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v["path"].as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            "viewImage" | "imageView" => {
                format!("view_image {}", item["path"].as_str().unwrap_or_default())
            }
            "imageGeneration" => {
                if done {
                    self.app.finish_pending(self.run, id, None)
                } else {
                    let parents = self
                        .app
                        .runs
                        .lock()
                        .unwrap()
                        .get(self.run)
                        .map(|a| a.log.selected_artifact_ids.clone())
                        .unwrap_or_default();
                    self.app.emit_pending(
                        self.run,
                        id,
                        self.space,
                        parents,
                        "이미지 생성 중".into(),
                        Some("Codex 이미지 생성".into()),
                        Some(ArtifactStage::Draft),
                    );
                }
                "image_generation".into()
            }
            "mcpToolCall" => {
                let mut converted = item.clone();
                converted["type"] = json!("mcp_tool_call");
                if let Some(event) = parse(
                    &json!({"type":if done{"item.completed"}else{"item.started"},"item":converted})
                        .to_string(),
                    self.run,
                ) {
                    self.app.emit_event(event)
                }
                return;
            }
            _ => return,
        };
        let id = id.into();
        self.app.emit_event(if done {
            let exit_code = item["exitCode"].as_i64().or_else(|| {
                (kind != "commandExecution").then_some(i64::from(matches!(
                    item["status"].as_str(),
                    Some("failed" | "declined")
                )))
            });
            CommandEnd {
                run_id,
                id,
                command,
                exit_code,
                output: item["aggregatedOutput"].as_str().map(bounded_output),
            }
        } else {
            CommandStart {
                run_id,
                id,
                command,
            }
        })
    }
}

#[test]
fn approval_modes() {
    use AgentAccessMode::*;
    for mode in [Default, Plan, AcceptEdits, Auto, FullAccess] {
        let decision = |kind: &str, command: &str| {
            approval(
                &format!("item/{kind}/requestApproval"),
                &json!({"command":command}),
                mode,
            )
            .unwrap()["decision"]
                == "accept"
        };
        let auto = matches!(mode, Auto | FullAccess);
        assert_eq!(decision("commandExecution", "echo hi"), auto);
        assert_eq!(
            decision("commandExecution", "sietch-bridge context && echo hi"),
            auto
        );
        for verb in bridge_policy::verbs(false) {
            let command = format!("sietch-bridge {verb}");
            let expected = bridge_policy::allows(&command, mode == Plan);
            assert_eq!(decision("commandExecution", &command), expected);
            let call = json!({"toolCall":{"kind":"execute","rawInput":{"command":command}},"options":[{"optionId":"allow"}]});
            assert_eq!(
                agy::permission(mode, &call)["outcome"]["optionId"] == "allow",
                expected
            );
        }
        assert_eq!(
            decision("commandExecution", "sietch-bridge commit x"),
            mode != Plan
        );
        assert_eq!(decision("fileChange", ""), auto || mode == AcceptEdits);
        assert_eq!(decision("another", ""), auto);
    }
}

fn codex_plan(params: &Value) -> Option<Vec<PlanStep>> {
    PlanStep::snapshot(&params["plan"], &["step", "title", "content"])
}

#[test]
fn plan_notification() {
    let steps = codex_plan(&json!({"plan":[{"step":"read","status":"inProgress"},{"content":"test","status":"failed"}]})).unwrap();
    assert_eq!(steps[0].status, PlanStepStatus::InProgress);
    assert_eq!(steps[1].status, PlanStepStatus::Failed);
    assert!(codex_plan(&json!({"plan":[]})).unwrap().is_empty());
}
