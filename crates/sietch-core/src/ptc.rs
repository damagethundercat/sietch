//! A fresh Boa realm per request. Only the fixed bindings below can reach Rust.
use crate::{
    bridge::{self, Backend, Target},
    store, AgentAccessMode,
};
use axum::{extract::State, http::StatusCode, Extension, Json};
use boa_engine::{js_string, Context, JsNativeError, JsValue, NativeFunction, Script, Source};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    future::Future,
    path::Path,
    sync::Arc,
    task::{Context as TaskContext, Waker},
    time::{Duration, Instant},
};
use tokio::{runtime::Handle, time::timeout};

const INLINE: usize = 9600;
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Request {
    #[serde(flatten)]
    target: Target,
    code: String,
    timeout_ms: Option<i64>,
    max_generations: Option<i64>,
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Stats {
    duration_ms: u64,
    calls: u64,
    by_tool: BTreeMap<String, u64>,
    generations: u32,
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Output {
    ok: bool,
    stdout: String,
    value: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    stats: Stats,
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_path: Option<String>,
}
struct Host {
    app: Arc<Backend>,
    target: Target,
    deadline: Instant,
    budget: u32,
    output: Output,
}
// NativeFunction requires a static, GC-safe callback. A blocking thread owns
// exactly one synchronous evaluation and clears its host even on unwind.
thread_local! {static HOST:RefCell<Option<Host>>=const {RefCell::new(None)};}
struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        HOST.take();
    }
}

impl Host {
    fn check(&self) -> anyhow::Result<(bool, bool)> {
        anyhow::ensure!(Instant::now() < self.deadline, "PTC deadline exceeded");
        let Some(run) = &self.target.run_id else {
            return Ok((false, false));
        };
        let runs = self.app.runs.lock().unwrap();
        let log = &runs
            .get(run)
            .ok_or_else(|| anyhow::anyhow!("Parent cancelled or inactive"))?
            .log;
        anyhow::ensure!(
            Some(&log.space_dir) == self.target.space_dir.as_ref(),
            "Space changed"
        );
        Ok((
            log.access_mode == Some(AgentAccessMode::Plan),
            log.blind_mode,
        ))
    }
    fn invoke(&mut self, tool: &str, input: &str) -> anyhow::Result<Value> {
        let (plan, blind) = self.check()?;
        if tool == "print" {
            self.output.stdout.push_str(input);
            self.output.stdout.push('\n');
            return Ok(Value::Null);
        }
        let args: Value = serde_json::from_str(input)?;
        let stats = &mut self.output.stats;
        stats.calls += 1;
        *stats.by_tool.entry(tool.into()).or_default() += 1;
        if plan
            && !matches!(
                tool,
                "canvas.graph"
                    | "canvas.inspect"
                    | "tools.list"
                    | "tools.describe"
                    | "plugin.action"
                    | "swarm.profiles"
                    | "swarm.status"
                    | "swarm.wait"
            )
        {
            anyhow::bail!("Plan mode is read-only")
        }
        if tool == "generate" {
            anyhow::ensure!(stats.generations < self.budget, "maxGenerations exceeded");
            stats.generations += 1;
        }
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        let wait = if tool == "swarm.wait" {
            args[1]
                .as_u64()
                .map(Duration::from_millis)
                .unwrap_or(remaining)
                .min(remaining)
        } else {
            remaining
        };
        let result = Handle::current().block_on(async {
            let request=timeout(wait,bridge::ptc_call(self.app.clone(),self.target.clone(),tool,args));
            tokio::pin!(request);
            loop {
                tokio::select! {
                    result=&mut request=>break Ok::<_,anyhow::Error>(result),
                    _=tokio::time::sleep(Duration::from_millis(100)), if self.target.run_id.is_some()=>{self.check()?;}
                }
            }
        })?;
        self.check()?;
        match result {
            Err(_) if tool == "swarm.wait" => Ok(json!({"timedOut":true,"workers":[]})),
            Err(_) => anyhow::bail!("PTC deadline exceeded"),
            Ok(Err(_)) if blind => anyhow::bail!("Call denied or failed in Blind mode"),
            Ok(v) => v,
        }
    }
}
const TOOLS: &[&str] = &[
    "print",
    "canvas.graph",
    "canvas.inspect",
    "canvas.arrange",
    "canvas.section",
    "canvas.note",
    "canvas.commit",
    "canvas.delete",
    "tools.list",
    "tools.describe",
    "plugin.action",
    "generate",
    "swarm.profiles",
    "swarm.spawn",
    "swarm.status",
    "swarm.wait",
];

fn evaluate(code: &str) -> anyhow::Result<Value> {
    let mut cx = Context::default();
    cx.runtime_limits_mut().set_loop_iteration_limit(100_000);
    cx.runtime_limits_mut().set_recursion_limit(128);
    let mut init = String::from(
        r#"(()=>{
        const stringify=JSON.stringify, api={canvas:{},tools:{},plugin:{},swarm:{}};
        const bind=f=>(...args)=>f(stringify(args));
        const log=f=>(...args)=>f(args.map(x=>typeof x==="string"?x:(stringify(x)??String(x))).join(" "));
    "#,
    );
    for (i, &tool) in TOOLS.iter().enumerate() {
        let name = format!("__ptc{i}");
        cx.register_global_builtin_callable(
            js_string!(name.as_str()),
            1,
            NativeFunction::from_copy_closure(move |_, args, cx| {
                let input = args
                    .first()
                    .and_then(JsValue::as_string)
                    .ok_or_else(|| JsNativeError::typ().with_message("Expected JSON arguments"))?
                    .to_std_string_escaped();
                let v = HOST
                    .with_borrow_mut(|h| h.as_mut().unwrap().invoke(tool, &input))
                    .map_err(|e| JsNativeError::error().with_message(e.to_string()))?;
                if tool == "print" {
                    Ok(JsValue::undefined())
                } else {
                    JsValue::from_json(&v, cx)
                }
            }),
        )
        .map_err(|e| anyhow::anyhow!("{e}"))?;
        if tool == "print" {
            init.push_str(&format!(
                "globalThis.print=log({name});globalThis.console={{log:print}};"
            ));
        } else {
            init.push_str(&format!("api.{tool}=bind({name});"));
        }
        init.push_str(&format!("delete globalThis.{name};"));
    }
    init.push_str("globalThis.sietch=api;})();");
    cx.eval(Source::from_bytes(&init))
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let src = format!("JSON.stringify((function(){{\n\"use strict\";\n{code}\n}})())");
    let script = Script::parse(Source::from_bytes(&src), None, &mut cx)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    // Boa yields cooperatively after each bytecode budget. Poll here so host
    // calls can enter the Tokio runtime without nesting block_on.
    let mut evaluation = std::pin::pin!(script.evaluate_async_with_budget(&mut cx, 8192));
    let mut task = TaskContext::from_waker(Waker::noop());
    loop {
        HOST.with_borrow(|h| h.as_ref().unwrap().check())?;
        if let std::task::Poll::Ready(result) = evaluation.as_mut().poll(&mut task) {
            let value = result.map_err(|e| anyhow::anyhow!("{e}"))?;
            return match value.as_string() {
                Some(s) => Ok(serde_json::from_str(&s.to_std_string_escaped())?),
                None => Ok(Value::Null),
            };
        }
    }
}
fn save(dir: &str, data: &[u8]) -> anyhow::Result<String> {
    let root = Path::new(dir).canonicalize()?;
    let mut path = root.clone();
    for component in ["scratch", "ptc-outputs"] {
        path.push(component);
        if !path.exists() {
            std::fs::create_dir(&path).or_else(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    Ok(())
                } else {
                    Err(e)
                }
            })?;
        }
        anyhow::ensure!(path.canonicalize()? == path, "Unsafe PTC output directory");
    }
    let name = format!("ptc-{}.json", store::id());
    store::atomic(&path.join(&name), data)?;
    Ok(format!("scratch/ptc-outputs/{name}"))
}
impl Output {
    fn compact(mut self, dir: &str, blind: bool) -> Self {
        let data = serde_json::to_vec(&self).unwrap();
        if data.len() <= INLINE {
            return self;
        }
        if !blind {
            match save(dir, &data) {
                Ok(path) => self.output_path = Some(path),
                Err(e) => {
                    self.ok = false;
                    self.error = Some(format!("Cannot save PTC output: {e}"));
                }
            }
        }
        self.truncated = true;
        let bytes = serde_json::to_vec(&self.value).unwrap().len();
        if bytes > INLINE / 2 {
            self.value = json!({"_truncated":true,"bytes":bytes});
        }
        if let Some(e) = &mut self.error {
            e.truncate(e.floor_char_boundary(512));
        }
        while serde_json::to_vec(&self).unwrap().len() > INLINE {
            if self.stdout.is_empty() {
                self.value = json!({"_truncated":true,"bytes":bytes});
                break;
            }
            self.stdout.truncate(
                self.stdout
                    .floor_char_boundary((self.stdout.len() / 2).min(INLINE)),
            );
        }
        self
    }
}
pub(crate) async fn exec(
    State(app): State<Arc<Backend>>,
    Extension(bound): Extension<Target>,
    Json(mut req): Json<Request>,
) -> Result<Json<Output>, StatusCode> {
    if req.code.trim().is_empty() || req.code.len() > 65_536 {
        return Err(StatusCode::BAD_REQUEST);
    }
    req.target.bind(bound);
    let blind = if let Some(id) = &req.target.run_id {
        let runs = app.runs.lock().unwrap();
        let log = &runs.get(id).ok_or(StatusCode::FORBIDDEN)?.log;
        req.target.space_dir = Some(log.space_dir.clone());
        log.blind_mode
    } else {
        false
    };
    let dir = req.target.dir(&app);
    req.target.space_dir = Some(dir.clone());
    let start = Instant::now();
    let limit = Duration::from_millis(req.timeout_ms.unwrap_or(30000).clamp(1000, 300000) as u64);
    let host = Host {
        app,
        target: req.target,
        deadline: start + limit,
        budget: req.max_generations.unwrap_or(8).clamp(1, 32) as u32,
        output: Output::default(),
    };
    let job = tokio::task::spawn_blocking(move || {
        HOST.set(Some(host));
        let _reset = Reset;
        let result = evaluate(&req.code);
        let mut out = HOST.take().unwrap().output;
        match result {
            Ok(v) => {
                out.ok = true;
                out.value = v;
            }
            Err(e) => out.error = Some(e.to_string()),
        }
        out.stats.duration_ms = start.elapsed().as_millis() as u64;
        out.compact(&dir, blind)
    });
    Ok(Json(
        match timeout(limit + Duration::from_secs(2), job).await {
            Ok(Ok(out)) => out,
            other => Output {
                error: Some(
                    if other.is_err() {
                        "PTC deadline exceeded"
                    } else {
                        "PTC VM failed"
                    }
                    .into(),
                ),
                stats: Stats {
                    duration_ms: start.elapsed().as_millis() as u64,
                    ..Default::default()
                },
                ..Default::default()
            },
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_counts_json_escaping_and_utf8() {
        let out = Output {
            stdout: "\0\n".repeat(12000),
            value: json!("x".repeat(4700)),
            error: Some("😃".repeat(5000)),
            ..Default::default()
        }
        .compact("", true);
        assert!(out.truncated && out.output_path.is_none());
        assert!(serde_json::to_vec(&out).unwrap().len() <= INLINE);
    }
    #[cfg(unix)]
    #[test]
    fn output_rejects_linked_scratch() {
        let space = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(other.path(), space.path().join("scratch")).unwrap();
        assert!(save(space.path().to_str().unwrap(), b"{}").is_err());
        assert!(!other.path().join("ptc-outputs").exists());
    }
}
