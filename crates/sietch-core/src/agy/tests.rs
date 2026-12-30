use super::*;
use crate::{settings::Settings, store::Store};
use tokio::sync::mpsc;

/// Prompts stream a chunk, ask for a permission, then wait for a `gate` file or a cancel.
const MOCK: &str = r#"
const fs = require('fs'), env = process.env;
const file = name => __dirname+'/'+name;
const record = obj => fs.appendFileSync(file('wire'),JSON.stringify(obj)+'\n');
const send = obj => console.log(JSON.stringify({jsonrpc:'2.0',...obj}));
const mode = fs.readFileSync(file('mode'),'utf8');
record({pid:process.pid, marker:env.MOCK_ACP, args:process.argv.slice(2), slot:env.SIETCH_SESSION_SLOT,
    run:env.SIETCH_RUN_ID, space:env.SIETCH_SPACE_DIR, scratch:env.SIETCH_SCRATCH_DIR});
let sessions=0, prompt, timer;
const finish = result => {
    clearInterval(timer);
    send({id:prompt,result});
    prompt = undefined;
};
const chunk = (sessionId,text) => send({method:'session/update',params:{sessionId,
    update:{sessionUpdate:'agent_message_chunk',content:{text}}}});
const options = [{optionId:'yes',kind:'allow_once'},{optionId:'no',kind:'reject_once'}];
const ask = (id,kind) => send({id,method:'session/request_permission',params:{toolCall:{kind},options}});
require('readline').createInterface({input:process.stdin}).on('line',line=>{
    const msg = JSON.parse(line);
    const {id,method,params} = msg;
    record(msg);
    switch(method){
    case 'initialize': return send({id,result:{protocolVersion:1,
        _meta:{antigravity:{systemPrompt:{append:mode==='append'}}}}});
    case 'session/new': return send({id,result:{sessionId:'s'+(++sessions)}});
    case 'session/load':
        chunk(params.sessionId,'already displayed');
        return send({id,result:{}});
    case 'session/resume':
        if(params.sessionId==='gone')return send({id,error:{code:-32602,message:'unknown session'}});
        return send({id,result:{}});
    case 'session/set_config_option':
        if(mode==='generic')return send({id,error:{code:-32601,message:'unsupported'}});
        if(params.configId==='thought_level')return send({id,error:{code:-32602,message:'unsupported'}});
        return send({id,result:{}});
    case 'session/prompt':
        if(mode==='compact')return send({id,result:{stopReason:'end_turn',usage:{inputTokens:10,outputTokens:2}}});
        if(mode==='crash'){
            fs.writeSync(2,'boom '+env.SIETCH_API_TOKEN);
            process.exit(3);
        }
        if(prompt !== undefined){
            clearInterval(timer);
            if(mode==='superseded-error')send({id:prompt,error:{code:-32800,message:'superseded'}});
            else finish({stopReason:'end_turn'});
        }
        prompt = id;
        ask('ask','edit');
        send({id:'unknown',method:'fs/unknown',params:{}});
        chunk(params.sessionId,'hello');
        timer = setInterval(()=>{
            if(!fs.existsSync(file('gate')))return;
            fs.unlinkSync(file('gate'));
            finish({stopReason:'end_turn',usage:{inputTokens:10,outputTokens:2}});
        },10);
        return;
    case 'session/cancel':
        if(mode!=='hang')ask('late','edit');
        return;
    }
    if(id==='late')finish({stopReason:'cancelled'});
});
"#;

struct Mock {
    tmp: tempfile::TempDir,
    app: Arc<Backend>,
    board: SpaceBoard,
    events: mpsc::UnboundedReceiver<AgentEvent>,
    path: String,
}

impl Mock {
    async fn new(mode: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let store = Store::new(Arc::new(|_| {}));
        let board = store
            .open(&root.join("space"), Some("Space".into()))
            .unwrap();
        std::fs::write(root.join("mode"), mode).unwrap();
        std::fs::write(root.join("mock.cjs"), MOCK).unwrap();
        #[cfg(windows)]
        let (file, script) = ("mock.cmd", r#"@node "%~dp0mock.cjs" %*"#);
        #[cfg(unix)]
        let (file, script) = (
            "mock",
            "#!/bin/sh\nexec node \"$(dirname \"$0\")/mock.cjs\" \"$@\"\n",
        );
        let path = root.join(file);
        std::fs::write(&path, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let path = path.to_string_lossy().into_owned();
        let settings = Settings::new(root.into());
        settings
            .update(SettingsUpdate {
                agy_path: Some(path.clone()),
                ..Default::default()
            })
            .unwrap();
        let (tx, events) = mpsc::unbounded_channel();
        let emit = Arc::new(move |e| {
            let _ = tx.send(e);
        });
        let app = Backend::start(store, settings, emit).await.unwrap();
        Self {
            tmp,
            app,
            board,
            events,
            path,
        }
    }

    fn wire(&self) -> Vec<Value> {
        std::fs::read_to_string(self.tmp.path().join("wire"))
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect()
    }
    fn count(&self, method: &str) -> usize {
        self.wire().iter().filter(|m| m["method"] == method).count()
    }
    fn spawns(&self) -> Vec<Value> {
        let mut wire = self.wire();
        wire.retain(|m| m.get("pid").is_some());
        wire
    }
    /// `key=value` of every config option set so far.
    fn configured(&self) -> Vec<String> {
        self.wire()
            .iter()
            .filter(|m| m["method"] == "session/set_config_option")
            .map(|m| {
                let p = &m["params"];
                format!(
                    "{}={}",
                    p["configId"].as_str().unwrap(),
                    p["value"].as_str().unwrap()
                )
            })
            .collect()
    }

    async fn next(&mut self) -> AgentEvent {
        timeout(Duration::from_secs(15), self.events.recv())
            .await
            .unwrap()
            .unwrap()
    }

    fn run(&self, thread: Option<&str>, model: &str) -> String {
        self.app
            .run(
                self.board.space_dir.clone(),
                "test".into(),
                thread.map(String::from),
                Default::default(),
                AgentRunOptions {
                    provider: Some(AgentProvider::Antigravity),
                    access_mode: Some(AgentAccessMode::AcceptEdits),
                    model: Some(model.into()),
                    reasoning_effort: Some("high".into()),
                    ..Default::default()
                },
            )
            .unwrap()
    }

    /// Starts a turn and waits until it streams. Returns the run and whether a notice was shown.
    async fn streaming(&mut self, thread: Option<&str>, model: &str) -> (String, bool) {
        let run = self.run(thread, model);
        let mut notice = false;
        loop {
            match self.next().await {
                AgentEvent::Started { .. } | AgentEvent::Thread { .. } => {}
                AgentEvent::Thinking { .. } => notice = true,
                AgentEvent::MessageDelta { text, .. } => {
                    assert_eq!(text, "hello");
                    break;
                }
                other => panic!("{}", json!(other)),
            }
        }
        let slot = self.spawns().last().unwrap()["slot"]
            .as_str()
            .unwrap()
            .to_owned();
        let slots = self.app.slots.lock().unwrap();
        assert_eq!(slots[&slot].run_id, run);
        assert_eq!(slots[&slot].space_dir, self.board.space_dir);
        drop(slots);
        (run, notice)
    }

    /// Runs a whole turn. Returns its session and whether a notice was shown.
    async fn turn(&mut self, thread: Option<&str>, model: &str) -> (String, bool) {
        let (_, notice) = self.streaming(thread, model).await;
        std::fs::write(self.tmp.path().join("gate"), "").unwrap();
        match self.next().await {
            AgentEvent::Finished {
                thread_id: Some(sid),
                usage: Some(usage),
                ..
            } => {
                assert_eq!(usage.total_tokens, 12);
                assert!(self.app.slots.lock().unwrap().is_empty());
                (sid, notice)
            }
            other => panic!("{}", json!(other)),
        }
    }

    /// Cancels a streaming turn and waits until its runner has returned the slot.
    async fn cancel(&mut self) {
        let (run, _) = self.streaming(None, "a").await;
        self.app.cancel(&run);
        assert!(matches!(self.next().await, AgentEvent::Error { .. }));
        timeout(Duration::from_secs(12), self.app.runners.closed())
            .await
            .unwrap();
        assert!(self.app.slots.lock().unwrap().is_empty());
        let wire = self.wire();
        let cancel = wire.iter().find(|m| m["method"] == "session/cancel");
        let cancel = cancel.unwrap();
        assert_eq!(cancel["params"], json!({"sessionId":"s1"}));
        assert!(cancel.get("id").is_none());
    }

    fn acquire(&self) -> Acquired {
        let key = SlotKey {
            account_id: "antigravity-default".into(),
            fingerprint: format!(
                "agy:{}:full=false:cwd={}:blind=0:creator=0",
                self.path, self.board.space_dir
            ),
        };
        self.app
            .pool
            .acquire(AgentProvider::Antigravity, &key, None)
            .unwrap()
    }

    fn process_running(&self) -> bool {
        self.spawns().iter().any(|spawn| {
            let pid = &spawn["pid"];
            std::process::Command::new("node")
                .args(["-e", &format!("process.kill({pid}, 0)")])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        })
    }
}

#[tokio::test]
async fn warm_turns_reuse_process_and_session() {
    let mut m = Mock::new("warm").await;
    assert_eq!(m.turn(None, "a").await, ("s1".into(), false));
    assert_eq!(m.turn(Some("s1"), "a").await, ("s1".into(), false));

    let spawns = m.spawns();
    assert_eq!(spawns.len(), 1);
    assert_eq!(spawns[0]["args"], json!(["acp", "--stdio"]));
    for key in ["run", "space", "scratch"] {
        assert!(spawns[0].get(key).is_none());
    }
    assert_eq!(m.count("initialize"), 1);
    assert_eq!(m.count("session/new"), 1);
    assert_eq!(m.count("session/resume"), 0);
    assert_eq!(m.count("session/prompt"), 2);
    // An unsupported thought level is tolerated and not retried either.
    let first = ["mode=accept-edits", "model=a", "thought_level=high"];
    assert_eq!(m.configured(), first);

    let wire = m.wire();
    let ids: Vec<_> = wire
        .iter()
        .filter(|m| m.get("method").is_some())
        .map(|m| m["id"].as_u64().unwrap())
        .collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "{ids:?}");
    assert!(wire
        .iter()
        .any(|m| m["id"] == "ask" && m["result"]["outcome"]["optionId"] == "yes"));
    assert!(wire
        .iter()
        .any(|m| m["id"] == "unknown" && m["error"]["code"] == -32601));

    // The new model may have its own thought level; the mode stays applied.
    m.turn(Some("s1"), "b").await;
    assert_eq!(m.configured()[3..], ["model=b", "thought_level=high"]);
    m.app.shutdown().await;
    assert!(!m.process_running());
}

#[tokio::test]
async fn switching_sessions_keeps_process() {
    let mut m = Mock::new("warm").await;
    assert_eq!(m.turn(None, "a").await, ("s1".into(), false));
    assert_eq!(m.turn(None, "a").await, ("s2".into(), false));
    assert_eq!(m.count("session/new"), 2);
    assert_eq!(m.count("session/resume"), 0);
    // Options belong to a session, so each one is configured afresh.
    assert_eq!(m.configured().len(), 6);

    assert_eq!(m.turn(Some("s1"), "a").await, ("s1".into(), false));
    assert_eq!(m.count("session/resume"), 1);
    assert_eq!(m.configured().len(), 9);

    // A session that cannot be resumed falls back to a new one with a notice.
    assert_eq!(m.turn(Some("gone"), "a").await, ("s3".into(), true));
    assert_eq!(m.count("session/resume"), 2);
    assert_eq!(m.count("session/new"), 3);
    assert_eq!(m.count("initialize"), 1);
    assert_eq!(m.spawns().len(), 1);
    m.app.shutdown().await;
}

#[tokio::test]
async fn settled_cancel_keeps_process() {
    let mut m = Mock::new("warm").await;
    m.cancel().await;
    // Permissions requested while cancelling are cancelled, whatever the access mode.
    assert!(m
        .wire()
        .iter()
        .any(|m| m["id"] == "late" && m["result"]["outcome"]["outcome"] == "cancelled"));
    assert_eq!(m.turn(Some("s1"), "a").await, ("s1".into(), false));
    assert_eq!(m.spawns().len(), 1);
    assert_eq!(m.count("initialize"), 1);
    assert_eq!(m.count("session/resume"), 0);
    m.app.shutdown().await;
}

#[tokio::test]
async fn hung_cancel_kills_process() {
    let mut m = Mock::new("hang").await;
    m.cancel().await;
    assert!(matches!(m.acquire(), Acquired::Vacant(_)));
    assert!(!m.process_running());
    m.app.shutdown().await;
}

#[tokio::test]
async fn crash_retires_with_redacted_stderr() {
    let mut m = Mock::new("crash").await;
    m.run(None, "a");
    let message = loop {
        match m.next().await {
            AgentEvent::Started { .. } | AgentEvent::Thread { .. } => {}
            AgentEvent::Error { message, .. } => break message,
            other => panic!("{}", json!(other)),
        }
    };
    assert!(message.ends_with(": boom [redacted]"), "{message}");
    assert!(m.app.slots.lock().unwrap().is_empty());
    assert!(matches!(m.acquire(), Acquired::Vacant(_)));
    m.app.shutdown().await;
}

#[tokio::test]
async fn native_compaction() {
    let m = Mock::new("compact").await;
    let result = m
        .app
        .compact_agent_thread(
            m.board.space_dir.clone(),
            "s1".into(),
            crate::AgentRunOptions {
                provider: Some(crate::AgentProvider::Antigravity),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(result["usage"]["inputTokens"], 10);
    assert!(m
        .wire()
        .iter()
        .any(|m| m["params"]["prompt"] == json!([{"type":"text","text":"/compact"}])));
    m.app.shutdown().await;
}

#[test]
fn ask_question_updates_emit_once_per_id() {
    let mut titles = HashMap::new();
    let mut parse = |u: Value| update("r", &u, &mut titles).map(|e| json!(e));
    let mut call = json!({"sessionUpdate":"tool_call","toolCallId":"a","title":"Run ASK_QUESTION",
        "rawInput":{"questions":[{"question":"Which?","options":["A",{"label":"B"},{"text":"C"}]}]}});
    assert_eq!(
        parse(call.clone()).unwrap(),
        json!({"kind":"questions_asked","runId":"r","id":"a",
        "questions":[{"question":"Which?","options":["A","B","C"],"multiSelect":false}]})
    );
    call["sessionUpdate"] = json!("tool_call_update");
    call["status"] = json!("completed");
    assert_eq!(parse(call.clone()), None);
    assert_eq!(parse(call), None);
    assert_eq!(
        parse(
            json!({"sessionUpdate":"tool_call","toolCallId":"b","title":"Run tool","name":"ask_question"})
        ),
        None
    );
    for key in [
        "is_multi_select",
        "isMultiSelect",
        "multiSelect",
        "multi_select",
    ] {
        let id = if key == "is_multi_select" { "b" } else { key };
        let call = json!({"sessionUpdate":"tool_call_update","toolCallId":id,
            "input":{"questions":[{"question":"Choose","options":["x","y"],(key):true},{"question":"Next","options":[]}] }});
        let event = parse(call.clone()).unwrap();
        assert_eq!(event["questions"][0]["multiSelect"], true);
        assert_eq!(event["questions"][1]["multiSelect"], false);
        assert_eq!(parse(call), None);
        assert_eq!(
            parse(json!({"sessionUpdate":"tool_call_update","toolCallId":id,"status":"failed"})),
            None
        );
    }
}

#[test]
fn append_capability_requires_explicit_boolean() {
    let meta = json!({"_meta":{"antigravity":{"systemPrompt":{"append":true}}}});
    for result in [
        meta.clone(),
        json!({"agentCapabilities":meta}),
        json!({"agentInfo":meta}),
    ] {
        assert!(supports_system_prompt_append(&result));
    }
    assert!(!supports_system_prompt_append(&json!({})));
    assert!(!supports_system_prompt_append(
        &json!({"_meta":{"antigravity":{"systemPrompt":{"append":"true"}}}})
    ));
}

#[tokio::test]
async fn harness_sent_once_on_new_and_resume() {
    for mode in ["append", "warm"] {
        let mut m = Mock::new(mode).await;
        m.turn(None, "a").await;
        m.turn(Some("s1"), "a").await;
        m.app.mark_compacted("s1");
        m.turn(Some("s1"), "a").await;
        m.turn(Some("s1"), "a").await;
        m.turn(Some("other"), "a").await;
        let wire = m.wire();
        let mut count = 0;
        for msg in wire
            .iter()
            .filter(|v| matches!(v["method"].as_str(), Some("session/new" | "session/resume")))
        {
            count += 1;
            let params = &msg["params"];
            if mode == "append" {
                assert!(params["_meta"]["antigravity"]["systemPrompt"]["append"]
                    .as_str()
                    .unwrap()
                    .contains(codex::DEFAULT_CORE_PROMPT));
            } else {
                assert!(params.get("_meta").is_none());
            }
        }
        assert_eq!(count, 2);
        for (index, msg) in wire
            .iter()
            .filter(|v| v["method"] == "session/prompt")
            .enumerate()
        {
            let text = msg["params"]["prompt"][0]["text"].as_str().unwrap();
            assert!(text.contains("test"));
            assert_eq!(
                text.contains("sietch-bridge --help"),
                mode == "warm" && matches!(index, 0 | 2)
            );
            assert_eq!(
                text.contains(codex::DEFAULT_CORE_PROMPT),
                mode == "warm" && matches!(index, 0 | 2 | 4)
            );
        }
        m.app.shutdown().await;
    }
}

async fn steer(m: &mut Mock, run: &str, text: &str) {
    assert!(
        m.app
            .steer_agent(run, text.into(), vec![])
            .unwrap()
            .delivered
    );
    assert!(matches!(m.next().await,AgentEvent::UserSteered {text:t,..} if t==text));
    assert!(matches!(m.next().await,AgentEvent::MessageDelta {text,..} if text=="hello"));
    let wire = m.wire();
    let last = wire
        .iter()
        .rev()
        .find(|v| v["method"] == "session/prompt")
        .unwrap();
    assert_eq!(
        last["params"],
        json!({"sessionId":"s1","prompt":[{"type":"text","text":text}]})
    );
}

#[tokio::test]
async fn only_latest_prompt_finishes_steered_turn() {
    for mode in ["warm", "superseded-error"] {
        let mut m = Mock::new(mode).await;
        let (run, _) = m.streaming(None, "a").await;
        steer(&mut m, &run, "second").await;
        steer(&mut m, &run, "third").await;
        std::fs::write(m.tmp.path().join("gate"), "").unwrap();
        assert!(
            matches!(m.next().await,AgentEvent::Finished{usage:Some(u),..} if u.total_tokens==12)
        );
        assert!(
            !m.app
                .steer_agent(&run, "late".into(), vec![])
                .unwrap()
                .delivered
        );
        m.app.shutdown().await;
    }
}

#[tokio::test]
async fn cancellation_after_steering_settles_latest_prompt() {
    let mut m = Mock::new("warm").await;
    let (run, _) = m.streaming(None, "a").await;
    steer(&mut m, &run, "second").await;
    m.app.cancel(&run);
    assert!(matches!(m.next().await, AgentEvent::Error { .. }));
    timeout(Duration::from_secs(12), m.app.runners.closed())
        .await
        .unwrap();
    assert_eq!(m.count("session/cancel"), 1);
    assert_eq!(m.turn(Some("s1"), "a").await.0, "s1");
    assert_eq!(m.spawns().len(), 1);
    m.app.shutdown().await;
}

#[tokio::test]
async fn swarm_profiles_are_deferred_and_do_not_change_native_prefix() {
    let mut m = Mock::new("append").await;
    let mut worker: AgentProfile = serde_json::from_value(json!({
        "id":"writer","name":"Writer","role":"Editor","provider":"codex","model":"model-x",
        "reasoningEffort":"high","accessMode":"plan","systemPrompt":"private worker instructions"
    }))
    .unwrap();
    m.app.settings.upsert_profile(worker.clone()).unwrap();
    let set_mode = |mode: &str| {
        m.app
            .settings
            .update(serde_json::from_value(json!({"harness":{"delegation":mode}})).unwrap())
            .unwrap()
    };
    let preview = || {
        m.app
            .preview_agent_harness(None, None, None, None, None)
            .unwrap()
            .layers
            .into_iter()
            .find(|l| l.id == "swarm")
            .unwrap()
    };
    assert_eq!(preview().est_tokens, 0);
    set_mode("orchestrator");
    assert_eq!(preview().content.trim(), "Cross-provider worker profiles are available via sietch-bridge swarm profiles | spawn | status | wait | stop. Follow your role or custom instructions for delegation policy.");
    set_mode("available");
    assert_eq!(preview().content.trim(), "Optional cross-provider workers are available via sietch-bridge swarm profiles | spawn | status | wait | stop.");
    let profiles = || async {
        reqwest::Client::new()
            .get(format!("{}/swarm/profiles", m.app.url))
            .bearer_auth(&m.app.token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    assert!(profiles().await["profiles"][0].get("notes").is_none());
    worker.notes = Some("Review dialogue".into());
    m.app.settings.upsert_profile(worker.clone()).unwrap();
    let data = profiles().await;
    assert_eq!(data["profiles"][0]["notes"], "Review dialogue");
    assert!(data["profiles"][0].get("systemPrompt").is_none());
    let preview = m
        .app
        .preview_agent_harness(None, None, None, None, None)
        .unwrap();
    let swarm = preview.layers.iter().find(|l| l.id == "swarm").unwrap();
    assert_eq!(swarm.delivery, "changed");
    assert!(!codex::static_layer(swarm));
    assert!(!swarm.content.contains("private worker instructions"));
    m.turn(None, "a").await;
    m.turn(Some("s1"), "a").await;
    worker.notes = Some("Check pacing".into());
    m.app.settings.upsert_profile(worker).unwrap();
    m.turn(Some("s1"), "a").await;
    let wire = m.wire();
    let new = wire.iter().find(|v| v["method"] == "session/new").unwrap();
    assert!(
        !new["params"]["_meta"]["antigravity"]["systemPrompt"]["append"]
            .as_str()
            .unwrap()
            .contains("swarm")
    );
    let texts: Vec<_> = wire
        .iter()
        .filter(|v| v["method"] == "session/prompt")
        .map(|v| v["params"]["prompt"][0]["text"].as_str().unwrap())
        .collect();
    assert!(!texts[0].contains("Review dialogue"));
    assert!(!texts[1].contains("Review dialogue"));
    assert!(texts[0].contains("Optional cross-provider"));
    assert!(!texts[1].contains("swarm"));
    assert!(!texts[2].contains("swarm"));
    assert!(!texts[2].contains("Check pacing"));
    m.app.shutdown().await;
}

#[tokio::test]
async fn generic_acp_permissions_steering_reuse_and_shutdown() {
    let mut m = Mock::new("generic").await;
    let spec: AcpProviderSpec = serde_json::from_value(json!({
        "id": "mock-acp", "name": "Mock ACP", "command": m.path,
        "args": ["serve"], "env": {"MOCK_ACP": "ok"}, "defaultModel": "mock-model"
    }))
    .unwrap();
    let mut second = spec.clone();
    second.id = "second-acp".into();
    m.app
        .settings
        .update(SettingsUpdate {
            custom_acp_providers: Some(vec![spec, second]),
            ..Default::default()
        })
        .unwrap();
    for (mode, thread, id) in [
        (AgentAccessMode::Plan, None, "mock-acp"),
        (AgentAccessMode::Auto, Some("s1"), "mock-acp"),
        (AgentAccessMode::Auto, Some("s1"), "second-acp"),
    ] {
        let run = m
            .app
            .run(
                m.board.space_dir.clone(),
                "test".into(),
                thread.map(String::from),
                Default::default(),
                AgentRunOptions {
                    provider: Some(AgentProvider::Acp),
                    acp_provider_id: Some(id.into()),
                    access_mode: Some(mode),
                    ..Default::default()
                },
            )
            .unwrap();
        loop {
            match m.next().await {
                AgentEvent::Started { .. } | AgentEvent::Thread { .. } => {}
                AgentEvent::MessageDelta { text, .. } => {
                    assert_eq!(text, "hello");
                    break;
                }
                other => panic!("{}", json!(other)),
            }
        }
        assert_eq!(
            m.app.runs.lock().unwrap()[&run]
                .log
                .acp_provider_id
                .as_deref(),
            Some(id)
        );
        if thread.is_some() && id == "mock-acp" {
            assert_eq!(m.spawns().len(), 1);
            assert_eq!(m.count("session/load"), 0);
            steer(&mut m, &run, "second").await;
        }
        std::fs::write(m.tmp.path().join("gate"), "").unwrap();
        assert!(matches!(m.next().await,AgentEvent::Finished{thread_id:Some(sid),..} if sid=="s1"));
    }
    let permissions: Vec<_> = m
        .wire()
        .into_iter()
        .filter(|v| v["id"] == "ask")
        .map(|v| v["result"]["outcome"]["optionId"].clone())
        .collect();
    assert_eq!(permissions, ["no", "yes", "yes", "yes"]);
    assert_eq!(m.spawns().len(), 2);
    assert_eq!(m.spawns()[0]["args"], json!(["serve"]));
    assert_eq!(m.spawns()[0]["marker"], "ok");
    assert_eq!(m.count("initialize"), 2);
    assert_eq!(m.count("session/new"), 1);
    assert_eq!(m.count("session/load"), 1);
    assert_eq!(m.count("session/prompt"), 4);
    assert!(m.configured().contains(&"model=mock-model".into()));
    m.app.shutdown().await;
    assert!(!m.process_running());
}
