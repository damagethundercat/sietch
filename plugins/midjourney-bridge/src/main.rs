mod files;
mod http;
mod prompt;
#[cfg(test)]
mod tests;

use anyhow::{anyhow, bail, ensure, Context, Result};
use chrono::{DateTime, Utc};
use serde_json::{json, Value as V};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    sync::watch,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const LIMIT: usize = 64 * 1024 * 1024;
type Shared = Arc<Mutex<Bridge>>;
type Notify = Arc<dyn Fn(V) -> Result<()> + Send + Sync>;

fn field<'a>(v: &'a V, key: &str) -> Option<&'a str> {
    v[key].as_str().map(str::trim).filter(|s| !s.is_empty())
}
fn required<'a>(v: &'a V, key: &str) -> Result<&'a str> {
    field(v, key).with_context(|| format!("Missing {key}"))
}
fn uid(prefix: &str) -> String {
    format!("{prefix}-{:032x}", rand::random::<u128>())
}
fn send(v: V) -> Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{v}")?;
    out.flush()?;
    Ok(())
}

struct Prompt {
    public: V,
    space_dir: Option<String>,
    references: Vec<axum::body::Bytes>,
}

struct Bridge {
    notify: Notify,
    prompts: Vec<Prompt>,
    root: PathBuf,
    port: u16,
    token: String,

    seen: Option<DateTime<Utc>>,
    clients: usize,
    epoch: u64,
    changes: watch::Sender<()>,
}
impl Bridge {
    fn new(root: PathBuf) -> Shared {
        Arc::new(Mutex::new(Self {
            notify: Arc::new(send),
            prompts: vec![],
            root,
            port: 0,
            token: String::new(),
            seen: None,
            clients: 0,
            epoch: 0,
            changes: watch::channel(()).0,
        }))
    }
    fn changed(&self) {
        self.changes.send_replace(());
    }
    fn connected(&self) -> bool {
        self.clients > 0
            || self
                .seen
                .is_some_and(|s| Utc::now() - s < chrono::Duration::seconds(30))
    }

    fn queued(&self) -> usize {
        self.prompts
            .iter()
            .filter(|item| item.public["status"] == "queued")
            .count()
    }
    fn snapshot(&self) -> V {
        json!({"version":VERSION,"port":self.port,"bridgeUrl":format!("http://127.0.0.1:{}",self.port),
            "extensionConnected":self.connected(),"queuedCount":self.queued(),
            "prompts":self.prompts.iter().map(|item|&item.public).collect::<Vec<_>>()})
    }
    fn find(&self, id: &str) -> Option<usize> {
        self.prompts.iter().position(|item| item.public["id"] == id)
    }
    fn action(&mut self, p: &V) -> Result<V> {
        let a = &p["params"];
        match required(p, "action")? {
            "send_prompt" => {
                ensure!(self.port != 0, "Bridge is offline");
                let mut inputs = prompt::list(&a["prompts"])?;
                if let Some(single) = field(a, "prompt") {
                    inputs.insert(0, single.to_owned());
                }
                let texts: Vec<_> = inputs
                    .iter()
                    .map(|s| prompt::strip_mj_flags(s))
                    .filter(|s| !s.is_empty())
                    .collect();
                ensure!(!texts.is_empty(), "Missing visual prompt");
                let (refs, bytes) = files::references(&prompt::list(&a["referencePaths"])?)?;
                let mut ids = vec![];
                for text in &texts {
                    let id = uid("mj");
                    let mut references = refs.clone();
                    for (index, r) in references.iter_mut().enumerate() {
                        r["url"] = json!(format!("/api/prompts/{id}/references/{index}"));
                    }
                    self.prompts.push(Prompt{
                        public:json!({"id":id,"createdAt":Utc::now().to_rfc3339(),"status":"queued",
                            "prompt":text,"label":field(a,"label").unwrap_or_default(),"references":references}),
                        space_dir:field(p,"spaceDir").map(str::to_owned),
                        references:bytes.clone(),
                    });
                    ids.push(id);
                }
                self.changed();
                Ok(
                    json!({"ok":true,"count":ids.len(),"ids":ids,"prompts":texts,"extensionConnected":self.connected(),"queuedCount":self.queued()}),
                )
            }
            "clear_queue" => {
                if let Some(id) = field(a, "id") {
                    let index = self.find(id).context("Unknown prompt")?;
                    self.prompts.remove(index);
                } else {
                    self.prompts.clear();
                }
                self.changed();
                Ok(json!({"ok":true,"remaining":self.prompts.len()}))
            }
            _ => bail!("Unknown action"),
        }
    }
}
fn reply(id: Option<V>, res: Result<V>, code: i32) {
    if let Some(id) = id {
        if let Err(e) = send(match res {
            Ok(v) => json!({"jsonrpc":"2.0","id":id,"result":v}),
            Err(e) => {
                json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":format!("{e:#}")}})
            }
        }) {
            eprintln!("stdout unavailable: {e}");
        }
    }
}
#[tokio::main]
async fn main() -> Result<()> {
    let state = Bridge::new(
        std::env::home_dir()
            .context("No home directory")?
            .join(".sietch"),
    );
    let mut server = http::Server::default();
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Some(line) = lines.next_line().await? {
        let Ok(v) = serde_json::from_str::<V>(&line) else {
            reply(Some(V::Null), Err(anyhow!("Parse error")), -32700);
            continue;
        };
        if v["jsonrpc"] != "2.0"
            || !v["method"].is_string()
            || !(v["id"].is_null() || v["id"].is_number() || v["id"].is_string())
        {
            reply(Some(V::Null), Err(anyhow!("Invalid Request")), -32600);
            continue;
        }
        let id = v.get("id").cloned();
        let p = &v["params"];
        let result = match v["method"].as_str().unwrap() {
            "plugin.describe" => Ok(server.describe(&state, &p["config"]).await),
            "plugin.action" => state.lock().unwrap().action(p),
            "plugin.unload" => {
                server.stop(&state).await;
                Ok(json!({"unloaded":true}))
            }
            _ => {
                reply(id, Err(anyhow!("Method not found")), -32601);
                continue;
            }
        };
        reply(id, result, -32000);
    }
    server.stop(&state).await;
    Ok(())
}
