mod base_model;
mod catalog;
mod client;
mod discovery;
mod lora;
mod lora_manager;
mod prompt_llm;
mod recipes;
mod server;
mod sha256;
mod tags;
use base_model::{matches_base_model, normalize_base_model, resolve_base_model};
use client::generate;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod windows;

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as V};
use std::{
    collections::HashMap,
    fs,
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reference {
    path: String,
    media_kind: String,
    mask_for_id: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    job_id: String,
    generator_id: String,
    prompt: String,
    output_dir: PathBuf,
    #[serde(default)]
    references: Vec<Reference>,
    #[serde(default)]
    params: V,
    #[serde(default)]
    config: V,
}
fn field<'a>(v: &'a V, key: &str) -> Option<&'a str> {
    v[key].as_str().filter(|s| !s.trim().is_empty())
}
fn json_param(v: &V) -> Result<V> {
    match v.as_str() {
        Some(s) => Ok(serde_json::from_str(s)?),
        None => Ok(v.clone()),
    }
}
fn send(v: V) {
    let mut out = io::stdout().lock();
    if writeln!(out, "{v}").and_then(|_| out.flush()).is_err() {
        eprintln!("stdout unavailable")
    }
}
fn notification(
    job: &str,
    stage: &str,
    percent: Option<f64>,
    message: &str,
    preview: Option<&Path>,
) -> V {
    let mut params = json!({"jobId":job,"stage":stage,"message":message});
    if let Some(n) = percent {
        params["percent"] = json!(n)
    }
    if let Some(path) = preview {
        params["previewPath"] = json!(path)
    }
    json!({"jsonrpc":"2.0","method":"plugin.progress","params":params})
}
#[cfg(test)]
thread_local! {
    static PROGRESS_EVENTS: std::cell::RefCell<Vec<V>> = const { std::cell::RefCell::new(Vec::new()) };
}
fn progress(job: &str, stage: &str, percent: Option<f64>, message: &str, preview: Option<&Path>) {
    let event = notification(job, stage, percent, message, preview);
    #[cfg(test)]
    PROGRESS_EVENTS.with(|events| events.borrow_mut().push(event.clone()));
    send(event)
}
fn response(id: V, result: Result<V>, code: i32) -> V {
    match result {
        Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
        Err(e) => json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":format!("{e:#}")}}),
    }
}
fn parse(line: &str) -> std::result::Result<V, V> {
    let v: V = serde_json::from_str(line)
        .map_err(|_| response(V::Null, Err(anyhow::anyhow!("Parse error")), -32700))?;
    if v["jsonrpc"] != "2.0"
        || !v["method"].is_string()
        || !(v["id"].is_null() || v["id"].is_string() || v["id"].is_number())
    {
        return Err(response(
            V::Null,
            Err(anyhow::anyhow!("Invalid Request")),
            -32600,
        ));
    }
    Ok(v)
}

fn main() {
    let jobs = Arc::new(Mutex::new(HashMap::<String, Arc<AtomicBool>>::new()));
    let mut handles: Vec<thread::JoinHandle<()>> = vec![];
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        handles.retain(|h| !h.is_finished());
        let v = match parse(&line) {
            Ok(v) => v,
            Err(e) => {
                send(e);
                continue;
            }
        };
        let p = &v["params"];
        let request_id = v.get("id").cloned();
        let reply = move |res, code| {
            if let Some(id) = request_id {
                send(response(id, res, code))
            }
        };
        match v["method"].as_str().unwrap() {
            "plugin.unload" => {
                let active_jobs = jobs.lock().unwrap().len();
                reply(server::unload(active_jobs), -32000)
            }
            "plugin.cancel" => {
                let cancelled = field(p, "jobId").is_some_and(|id| {
                    jobs.lock()
                        .unwrap()
                        .get(id)
                        .is_some_and(|c| !c.swap(true, Ordering::SeqCst))
                });
                reply(Ok(json!({"cancelled":cancelled})), 0)
            }
            "plugin.generate" => {
                let r: Request = match serde_json::from_value::<Request>(p.clone()) {
                    Ok(r) if !r.job_id.trim().is_empty() => r,
                    _ => {
                        reply(
                            Err(anyhow::anyhow!(
                                "Invalid generation parameters or missing jobId"
                            )),
                            -32602,
                        );
                        continue;
                    }
                };
                let cancel = Arc::new(AtomicBool::new(false));
                let id = r.job_id.clone();
                let jobs = jobs.clone();
                {
                    let mut map = jobs.lock().unwrap();
                    if map.contains_key(&id) {
                        reply(Err(anyhow::anyhow!("Duplicate jobId")), -32602);
                        continue;
                    }
                    map.insert(id.clone(), cancel.clone());
                }
                handles.push(thread::spawn(move || {
                    let result = generate(r, &cancel);
                    jobs.lock().unwrap().remove(&id);
                    if cancel.load(Ordering::SeqCst) {
                        reply(Err(anyhow::anyhow!("Cancelled")), -32800)
                    } else {
                        reply(result, -32000)
                    }
                }));
            }
            "plugin.describe" | "plugin.action" => {
                let action = if v["method"] == "plugin.describe" {
                    server::remember(&p["config"]);
                    "describe"
                } else {
                    field(p, "action").unwrap_or("")
                }
                .to_owned();
                let config = p["config"].clone();

                let params = p["params"].clone();
                handles.push(thread::spawn(move || {
                    reply(catalog::query(&config, &action, &params), -32602)
                }));
            }
            _ => reply(Err(anyhow::anyhow!("Method not found")), -32601),
        }
    }
    for h in handles {
        let _ = h.join();
    }
    server::stop();
}
