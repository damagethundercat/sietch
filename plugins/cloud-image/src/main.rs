mod catalog;
mod provider;

use anyhow::{anyhow, Result};
use catalog::Provider;
use serde_json::{json, Value as V};
use std::{
    collections::HashMap,
    io::{self, Write},
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    sync::oneshot,
    task::JoinSet,
};

/// Active jobs. The sender is taken by the first cancellation.
type Jobs = Arc<Mutex<HashMap<String, Option<oneshot::Sender<()>>>>>;

fn field<'a>(v: &'a V, key: &str) -> Option<&'a str> {
    v[key].as_str().map(str::trim).filter(|s| !s.is_empty())
}
fn send(v: V) {
    let mut out = io::stdout().lock();
    if writeln!(out, "{v}").and_then(|_| out.flush()).is_err() {
        eprintln!("stdout unavailable")
    }
}
/// Last line of defence: no configured key may leave through an error message.
fn redact(mut text: String, config: &V) -> String {
    let mut keys: Vec<_> = [Provider::Google, Provider::Openai]
        .iter()
        .filter_map(|p| p.key(config))
        .collect();
    keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
    for key in keys {
        text = text.replace(key, "***");
    }
    text
}
fn reply(id: Option<V>, result: Result<V>, code: i32) {
    if let Some(id) = id {
        send(match result {
            Ok(v) => json!({"jsonrpc":"2.0","id":id,"result":v}),
            Err(e) => {
                json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":format!("{e:#}")}})
            }
        })
    }
}
fn cancel(jobs: &Jobs, id: &str) -> bool {
    let sender = jobs.lock().unwrap().get_mut(id).and_then(Option::take);
    sender.is_some_and(|tx| tx.send(()).is_ok())
}

fn start(jobs: &Jobs, tasks: &mut JoinSet<()>, id: Option<V>, params: V) {
    // Serde errors can quote input values, so the message stays generic.
    let request = match serde_json::from_value::<provider::Request>(params) {
        Ok(r) if !r.job_id.trim().is_empty() => r,
        _ => {
            let error = anyhow!("Invalid generation parameters or missing jobId");
            return reply(id, Err(error), -32602);
        }
    };
    let job = request.job_id.clone();
    let (tx, cancelled) = oneshot::channel();
    {
        let mut map = jobs.lock().unwrap();
        if map.contains_key(&job) {
            return reply(id, Err(anyhow!("Duplicate jobId")), -32602);
        }
        map.insert(job.clone(), Some(tx));
    }
    let jobs = jobs.clone();
    tasks.spawn(async move {
        send(json!({"jsonrpc":"2.0","method":"plugin.progress","params":{
            "jobId":job,"stage":"generating","message":"Waiting for the image provider"}}));
        let config = request.config.clone();
        // Dropping the losing future also closes its HTTP connection.
        let (result, code) = tokio::select! {
            biased;
            _ = cancelled => (Err(anyhow!("Cancelled")), -32800),
            r = provider::generate(request) =>
                (r.map_err(|e| anyhow!(redact(format!("{e:#}"), &config))), -32000),
        };
        jobs.lock().unwrap().remove(&job);
        reply(id, result, code);
    });
}

#[test]
fn redact_masks_both_keys() {
    // One key may be a prefix of the other.
    let config = json!({"googleApiKey":"secret","openaiApiKey":" secret-long "});
    assert_eq!(
        redact("a secret-long b secret c".into(), &config),
        "a *** b *** c"
    );
    assert_eq!(redact("same".into(), &V::Null), "same");
}

#[tokio::main]
async fn main() {
    let jobs = Jobs::default();
    let mut tasks = JoinSet::new();
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        while tasks.try_join_next().is_some() {}
        let Ok(mut v) = serde_json::from_str::<V>(&line) else {
            reply(Some(V::Null), Err(anyhow!("Parse error")), -32700);
            continue;
        };
        if v["jsonrpc"] != "2.0"
            || !v["method"].is_string()
            || !(v["id"].is_null() || v["id"].is_string() || v["id"].is_number())
        {
            reply(Some(V::Null), Err(anyhow!("Invalid Request")), -32600);
            continue;
        }
        let id = v.get("id").filter(|id| !id.is_null()).cloned();
        let params = v["params"].take();
        match v["method"].as_str().unwrap() {
            "plugin.describe" => reply(id, Ok(catalog::describe(&params["config"])), 0),
            "plugin.generate" => start(&jobs, &mut tasks, id, params),
            "plugin.cancel" => {
                let cancelled = field(&params, "jobId").is_some_and(|job| cancel(&jobs, job));
                reply(id, Ok(json!({"cancelled":cancelled})), 0)
            }
            // Nothing stays resident between jobs.
            "plugin.unload" => reply(id, Ok(json!({"unloaded":true})), 0),
            "plugin.shutdown" => {
                let active: Vec<_> = jobs.lock().unwrap().keys().cloned().collect();
                for job in active {
                    cancel(&jobs, &job);
                }
                while tasks.join_next().await.is_some() {}
                reply(id, Ok(json!({"ok":true})), 0);
                break;
            }
            _ => reply(id, Err(anyhow!("Method not found")), -32601),
        }
    }
    // Tokio's blocking stdin read and in-flight requests must not delay exit.
    std::process::exit(0);
}
