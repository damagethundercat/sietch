use super::*;
use crate::pool::{Acquired, SlotKey};
use tokio::{
    sync::mpsc,
    time::{timeout, Duration},
};

const MOCK: &str = r#"
const fs = require('fs'), env = process.env;
const record = obj => fs.appendFileSync(__dirname+'/wire',JSON.stringify(obj)+'\n');
const send = obj => console.log(JSON.stringify(obj));
const mode = fs.readFileSync(__dirname+'/mode','utf8');
record({pid:process.pid, arg:process.argv[2], slot:env.SIETCH_SESSION_SLOT,
    run:env.SIETCH_RUN_ID, space:env.SIETCH_SPACE_DIR, scratch:env.SIETCH_SCRATCH_DIR});
if (process.argv[2]==='exec') {
    process.stdin.resume();
    process.stdin.on('end',()=>send({type:'turn.completed'}));
    return;
}
const totals = new Map();
let n=0, threadId='thread', turnId;
const notify=(method,params)=>send({method,params:{threadId,turnId,...params}});
const finish=status=>notify('turn/completed',{turn:{id:turnId,status}});
require('readline').createInterface({input:process.stdin}).on('line',line=>{
    const msg=JSON.parse(line);
    const {id,method,params}=msg;
    record(msg);
    const reply=result=>send({id,result});
    switch(method){
    case 'initialize':
        if(mode==='legacy')return send({id,error:{message:'unsupported'}});
        return reply({});
    case 'thread/unsubscribe':return reply({status:'notLoaded'});
    case 'thread/start':
    case 'thread/resume':
        if(mode==='failure')return send({id,error:{message:'auth '+env.SIETCH_API_TOKEN}});
        threadId=params.threadId||'thread';
        return reply({thread:{id:threadId}});
    case 'thread/compact/start':
        if(mode==='fallback')return send({id,error:{code:-32601,message:'unknown'}});
        reply({});
        notify('thread/tokenUsage/updated',{tokenUsage:{total:{totalTokens:200},last:{totalTokens:17}}});
        return notify('thread/compacted',{});
    case 'turn/start':
        if(mode==='fallback'){turnId='fallback';reply({turn:{id:turnId}});return finish('completed');}
        turnId='turn'+(++n);
        reply({turn:{id:turnId}});
        send({id:'command',method:'item/commandExecution/requestApproval',params:{command:'echo test'}});
        send({id:'file',method:'item/fileChange/requestApproval',params:{}});
        send({id:'unknown',method:'unknown',params:{}});
        for(const [type,key] of [['reasoning','summaryTextDelta'],['agentMessage','delta']]){
            notify('item/'+type+'/'+key,{itemId:type,delta:type});
            notify('item/completed',{item:{type,id:type,text:type}});
        }
        const count=(totals.get(threadId)||0)+1;
        totals.set(threadId,count);
        notify('thread/tokenUsage/updated',{tokenUsage:{total:{totalTokens:count*12,inputTokens:count*10,outputTokens:count*2},last:{totalTokens:7},modelContextWindow:12345}});
        return;
    case 'turn/steer':
        reply({});
        const item={id:'cmd',type:'commandExecution',command:'echo test'};
        notify('item/started',{item});
        notify('item/completed',{item:{...item,aggregatedOutput:env.SIETCH_API_TOKEN,exitCode:0}});
        return finish('completed');
    case 'turn/interrupt':reply({});if(mode!=='hang')finish('interrupted');return;
    }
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
        let (tmp, store, board, _) = fixture();
        let root = tmp.path();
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
                codex_path: Some(path.clone()),
                ..Default::default()
            })
            .unwrap();
        let (tx, events) = mpsc::unbounded_channel();
        let app = Backend::start(
            store,
            settings,
            Arc::new(move |e| {
                let _ = tx.send(e);
            }),
        )
        .await
        .unwrap();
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
    fn run(&self, thread: Option<&str>) -> String {
        self.app
            .run(
                self.board.space_dir.clone(),
                "test".into(),
                thread.map(String::from),
                Default::default(),
                AgentRunOptions {
                    access_mode: Some(AgentAccessMode::AcceptEdits),
                    ..Default::default()
                },
            )
            .unwrap()
    }
    async fn next(&mut self) -> AgentEvent {
        timeout(Duration::from_secs(12), self.events.recv())
            .await
            .unwrap()
            .unwrap()
    }
    async fn streaming(&mut self, thread: Option<&str>) -> String {
        let run = self.run(thread);
        let mut thinking = false;
        loop {
            match self.next().await {
                AgentEvent::Thinking {
                    delta: Some(true),
                    text,
                    ..
                } => {
                    assert_eq!(text, "reasoning");
                    assert!(!thinking);
                    thinking = true
                }
                AgentEvent::MessageDelta { text, .. } => {
                    assert_eq!(text, "agentMessage");
                    assert!(thinking);
                    break;
                }
                AgentEvent::Started { .. } | AgentEvent::Thread { .. } => {}
                other => panic!("{}", json!(other)),
            }
        }
        let slots = self.app.slots.lock().unwrap();
        let trace = std::fs::read_to_string(self.tmp.path().join("wire")).unwrap();
        let spawn: Value = serde_json::from_str(trace.lines().next().unwrap()).unwrap();
        let slot = spawn["slot"].as_str().unwrap().to_owned();
        assert_eq!(slots[&slot].run_id, run);
        assert_eq!(slots[&slot].space_dir, self.board.space_dir);
        run
    }
    async fn command(&mut self) {
        assert!(
            matches!(self.next().await,AgentEvent::CommandStart{command,..} if command=="echo test")
        );
        assert!(
            matches!(self.next().await,AgentEvent::CommandEnd{exit_code:Some(0),output:Some(text),..} if text=="[redacted]")
        );
    }
    async fn steer(&mut self, run: &str) {
        assert!(
            self.app
                .steer_agent(run, "more".into(), vec!["scratch/sample.png".into()])
                .unwrap()
                .delivered
        );
        assert!(matches!(self.next().await,AgentEvent::UserSteered{text,..} if text=="more"));
        self.command().await;
        match self.next().await {
            AgentEvent::Finished { usage: Some(u), .. } => {
                assert_eq!(
                    (u.total_tokens, u.context_tokens, u.context_window),
                    (12, Some(7), Some(12345))
                );
            }
            other => panic!("{}", json!(other)),
        }
        assert!(self.app.slots.lock().unwrap().is_empty());
    }
    fn acquire(&self) -> Acquired {
        self.app
            .pool
            .acquire(
                AgentProvider::Codex,
                &SlotKey {
                    account_id: "codex-default".into(),
                    fingerprint: format!("codex:{}:blind=0:creator=0:iso=1", self.path),
                },
                Some("thread"),
            )
            .unwrap()
    }
    async fn cancel(&mut self) {
        let run = self.streaming(None).await;
        self.app.cancel(&run);
        assert!(matches!(self.next().await, AgentEvent::Error { .. }));
        timeout(Duration::from_secs(10), self.app.runners.closed())
            .await
            .unwrap();
        assert!(self
            .wire()
            .iter()
            .any(|m| m["method"] == "turn/interrupt" && m["params"]["turnId"] == "turn1"));
    }
}

#[tokio::test]
async fn warm_turns_steer_stream_and_unload() {
    let mut m = Mock::new("warm").await;
    for thread in [None, Some("thread")] {
        let run = m.streaming(thread).await;
        m.steer(&run).await;
    }
    let Acquired::Reused(mut lease) = m.acquire() else {
        panic!("expected warm server")
    };
    assert_eq!(lease.slot().loaded_thread_id(), Some("thread"));
    lease.slot().on_thread_idle().await;
    assert_eq!(lease.slot().loaded_thread_id(), None);
    m.app.pool.release(lease).await;
    for thread in ["thread", "other"] {
        let run = m.streaming(Some(thread)).await;
        m.steer(&run).await;
    }
    let wire = m.wire();
    let methods = |name: &str| wire.iter().filter(|v| v["method"] == name).count();
    assert_eq!(wire.iter().filter(|v| v.get("pid").is_some()).count(), 1);
    for key in ["space", "scratch", "run"] {
        assert!(wire[0].get(key).is_none())
    }
    assert_eq!(methods("initialize"), 1);
    assert_eq!(methods("initialized"), 1);
    assert_eq!(methods("thread/start"), 1);
    assert_eq!(methods("thread/resume"), 2);
    assert_eq!(methods("thread/unsubscribe"), 2);
    assert_eq!(methods("turn/steer"), 4);
    assert!(wire
        .iter()
        .any(|v| v["method"] == "thread/start" && v["params"]["sandbox"] == "workspace-write"));
    assert!(wire.iter().any(|v| v["method"] == "turn/start"
        && v["params"]["sandboxPolicy"] == json!({"type":"workspaceWrite","networkAccess":true})));
    assert!(wire.iter().any(|v| v["method"] == "turn/steer"
        && v["params"]["expectedTurnId"] == "turn2"
        && v["params"]["input"][1]["type"] == "localImage"));
    assert!(wire
        .iter()
        .any(|v| v["id"] == "command" && v["result"]["decision"] == "decline"));
    assert!(wire
        .iter()
        .any(|v| v["id"] == "file" && v["result"]["decision"] == "accept"));
    assert!(wire
        .iter()
        .any(|v| v["id"] == "unknown" && v["error"]["code"] == -32601));
    m.app.shutdown().await;
}

#[tokio::test]
async fn interrupt_keeps_server() {
    let mut m = Mock::new("warm").await;
    m.cancel().await;
    let run = m.streaming(Some("thread")).await;
    assert!(
        m.app
            .steer_agent(&run, "more".into(), vec![])
            .unwrap()
            .delivered
    );
    assert!(matches!(m.next().await, AgentEvent::UserSteered { .. }));
    m.command().await;
    assert!(matches!(m.next().await, AgentEvent::Finished { .. }));
    assert_eq!(
        m.wire().iter().filter(|v| v.get("pid").is_some()).count(),
        1
    );
    m.app.shutdown().await;
}

#[tokio::test]
async fn hung_interrupt_retires() {
    let mut m = Mock::new("hang").await;
    m.cancel().await;
    assert!(matches!(m.acquire(), Acquired::Vacant(_)));
    m.app.shutdown().await;
}

#[tokio::test]
async fn fallback_only_before_initialized() {
    for mode in ["legacy", "failure"] {
        let mut m = Mock::new(mode).await;
        m.run(None);
        assert!(matches!(m.next().await, AgentEvent::Started { .. }));
        let end = m.next().await;
        if mode == "legacy" {
            assert!(matches!(end, AgentEvent::Finished { .. }))
        } else {
            assert!(matches!(end,AgentEvent::Error{message,..} if message=="auth [redacted]"))
        }
        assert_eq!(
            m.wire().iter().any(|v| v["arg"] == "exec"),
            mode == "legacy"
        );
        m.app.shutdown().await;
    }
}

#[tokio::test]
async fn compact_rejects_running_thread() {
    let mut m = Mock::new("warm").await;
    let run = m.streaming(Some("thread")).await;
    let error = m
        .app
        .compact_agent_thread(
            m.board.space_dir.clone(),
            "thread".into(),
            Default::default(),
        )
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Thread busy");
    m.steer(&run).await;
    m.app.shutdown().await;
}
#[tokio::test]
async fn native_compaction() {
    for mode in ["compact", "fallback"] {
        let m = Mock::new(mode).await;
        let result = m
            .app
            .compact_agent_thread(
                m.board.space_dir.clone(),
                "thread".into(),
                Default::default(),
            )
            .await
            .unwrap();
        assert_eq!(result["compacted"], true);
        if mode == "compact" {
            assert_eq!(result["usage"]["contextTokens"], 17);
        }
        let wire = m.wire();
        assert!(wire.iter().any(|m| m["method"] == "thread/compact/start"));
        let fallback = wire.iter().find(|m| m["method"] == "turn/start");
        assert_eq!(fallback.is_some(), mode == "fallback");
        if let Some(m) = fallback {
            assert_eq!(
                m["params"]["input"],
                json!([{"type":"text","text":"/compact"}])
            );
        }
        m.app.shutdown().await;
    }
}
