use crate::*;
use anyhow::{anyhow, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::{mpsc, oneshot, Mutex as AsyncMutex},
    time::timeout,
};

#[derive(Clone, Serialize, Deserialize)]
struct Registration {
    id: String,
    path: String,
    enabled: bool,
    config: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    protocol_version: u32,
    id: String,
    name: String,
    version: String,
    description: Option<String>,
    #[serde(default)]
    platforms: Vec<String>,
    #[serde(default)]
    capabilities: Vec<String>,
    backend: BackendSpec,
    #[serde(default)]
    settings_schema: Vec<PluginFieldSchema>,
}
#[derive(Deserialize)]
struct BackendSpec {
    #[serde(rename = "type")]
    kind: String,
    command: Executable,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: HashMap<String, String>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Executable {
    Single(String),
    Platforms(HashMap<String, String>),
}
fn normalize_plugin_dir(path: &Path) -> Result<PathBuf> {
    let dir = fs::canonicalize(path)?;
    #[cfg(windows)]
    if let Some(raw) = dir.to_str() {
        if let Some(rest) = raw.strip_prefix(r"\\?\") {
            let b = rest.as_bytes();
            if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
                return Ok(PathBuf::from(rest));
            }
        }
    }
    Ok(dir)
}
fn current_platform() -> &'static str {
    std::env::consts::OS
}
impl Manifest {
    fn read(dir: &Path) -> Result<Self> {
        let m: Self = serde_json::from_slice(&fs::read(dir.join("sietch-plugin.json"))?)?;
        ensure!(m.protocol_version == 1, "Unsupported plugin protocol");
        ensure!(
            !m.id.is_empty()
                && m.id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
            "Invalid plugin id"
        );
        ensure!(
            !m.name.trim().is_empty() && !m.version.trim().is_empty(),
            "Missing plugin name or version"
        );
        ensure!(
            m.backend.kind == "stdio-jsonrpc",
            "Expected stdio-jsonrpc backend"
        );
        match &m.backend.command {
            Executable::Single(s) => ensure!(!s.trim().is_empty(), "Empty plugin command"),
            Executable::Platforms(map) => ensure!(
                !map.is_empty()
                    && map.iter().all(|(k, v)| matches!(
                        k.as_str(),
                        "windows" | "macos" | "linux" | "default"
                    ) && !v.trim().is_empty()),
                "Invalid plugin command map"
            ),
        }
        if m.supported() {
            m.command()?;
        }
        Ok(m)
    }
    fn supported(&self) -> bool {
        self.platforms.is_empty() || self.platforms.iter().any(|s| s == current_platform())
    }
    fn command(&self) -> Result<&str> {
        Ok(match &self.backend.command {
            Executable::Single(s) => s,
            Executable::Platforms(map) => map
                .get(current_platform())
                .or_else(|| map.get("default"))
                .context("No command for this platform")?,
        })
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginGenerateRequest {
    pub job_id: String,
    pub prompt: String,
    pub references: Vec<Value>,
    pub aspect_ratio: Option<String>,
    pub image_size: Option<String>,
    pub params: Value,
    pub output_dir: PathBuf,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginGenerateResponse {
    pub path: PathBuf,
    pub media_kind: Option<MediaKind>,
    pub mime_type: Option<String>,
    pub label: Option<String>,
    pub summary: Option<String>,
    pub method: Option<String>,
    pub model: Option<String>,
    pub checkpoint: Option<String>,
    pub loras: Option<Vec<RecipeLora>>,
    pub seed: Option<u64>,
    pub steps: Option<u32>,
    pub cfg: Option<f64>,
    pub command: Option<String>,
    pub params: Option<Value>,
}
#[derive(Clone)]
pub struct ProgressContext {
    pub space_dir: String,
    pub run_id: Option<String>,
    pub pending_id: Option<String>,
}
type Change = Arc<dyn Fn(Vec<PluginInfo>) + Send + Sync>;
type Progress = Arc<dyn Fn(PluginProgressEvent) + Send + Sync>;
type Logs = Arc<Mutex<VecDeque<String>>>;
fn log(logs: &Logs, line: impl Into<String>) {
    let mut lines = logs.lock().unwrap();
    if lines.len() == 200 {
        lines.pop_front();
    }
    lines.push_back(line.into());
}
type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value>>>>>;
#[derive(Default)]
struct Rpc {
    pending: Pending,
    jobs: Mutex<HashMap<String, ProgressContext>>,
    sequence: AtomicU64,
}
// Remove registrations even when the HTTP client disconnects or a request times out.
struct RequestGuard<'a> {
    rpc: &'a Rpc,
    id: u64,
    job: Option<String>,
}
impl Drop for RequestGuard<'_> {
    fn drop(&mut self) {
        self.rpc.pending.lock().unwrap().remove(&self.id);
        if let Some(job) = &self.job {
            self.rpc.jobs.lock().unwrap().remove(job);
        }
    }
}
impl Rpc {
    fn receive(&self, mut msg: Value, plugin: &str, progress: &Progress) {
        if let Some(id) = msg.get("id") {
            if let Some(tx) = id
                .as_u64()
                .and_then(|id| self.pending.lock().unwrap().remove(&id))
            {
                let reply = if let Some(err) = msg.get("error") {
                    Err(anyhow!("Plugin RPC: {err}"))
                } else {
                    msg.get_mut("result")
                        .map(Value::take)
                        .context("Missing RPC result")
                };
                let _ = tx.send(reply);
            }
        } else if msg["method"] == "plugin.progress" {
            let mut p = msg["params"].take();
            let ctx = p["jobId"]
                .as_str()
                .and_then(|id| self.jobs.lock().unwrap().get(id).cloned());
            if let Some(ctx) = ctx {
                p["pluginId"] = json!(plugin);
                p["spaceDir"] = json!(ctx.space_dir);
                p["runId"] = json!(ctx.run_id);
                p["pendingId"] = json!(ctx.pending_id);
                if let Ok(event) = serde_json::from_value(p) {
                    progress(event)
                }
            }
        }
    }
}
struct Runtime {
    rpc: Arc<Rpc>,
    send: mpsc::Sender<Vec<u8>>,
    shutdown: Mutex<Option<oneshot::Sender<()>>>,
    task: AsyncMutex<Option<tokio::task::JoinHandle<()>>>,
}
impl Runtime {
    async fn call(
        &self,
        method: &str,
        params: Value,
        job: Option<(String, ProgressContext)>,
    ) -> Result<Value> {
        let id = self.rpc.sequence.fetch_add(1, Ordering::Relaxed);
        let mut line =
            serde_json::to_vec(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        line.push(b'\n');
        let mut guard = RequestGuard {
            rpc: &self.rpc,
            id,
            job: None,
        };
        if let Some((key, ctx)) = job {
            let mut jobs = self.rpc.jobs.lock().unwrap();
            ensure!(!jobs.contains_key(&key), "Job already active");
            jobs.insert(key.clone(), ctx);
            guard.job = Some(key);
        }
        let (tx, rx) = oneshot::channel();
        self.rpc.pending.lock().unwrap().insert(id, tx);
        self.send
            .send(line)
            .await
            .map_err(|_| anyhow!("Plugin stopped"))?;
        rx.await.context("Plugin disconnected")?
    }
    async fn stop(&self) {
        if let Some(tx) = self.shutdown.lock().unwrap().take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.lock().await.take() {
            let _ = task.await;
        }
    }
}
struct Entry {
    info: PluginInfo,
    logs: Logs,
    runtime: Option<Arc<Runtime>>,
}
#[derive(Clone)]
pub struct PluginManager {
    path: PathBuf,
    entries: Arc<Mutex<BTreeMap<String, Entry>>>,
    lifecycle: Arc<AsyncMutex<()>>,
    change: Change,
    progress: Progress,
}
impl PluginManager {
    pub fn new(settings_dir: PathBuf, on_change: Change, on_progress: Progress) -> Self {
        Self {
            path: settings_dir.join("plugins.json"),
            entries: Default::default(),
            lifecycle: Default::default(),
            change: on_change,
            progress: on_progress,
        }
    }
    pub fn list(&self) -> Vec<PluginInfo> {
        self.entries
            .lock()
            .unwrap()
            .values()
            .map(|v| v.info.clone())
            .collect()
    }
    fn changed(&self) {
        (self.change)(self.list())
    }
    fn spawn(&self, m: &Manifest, dir: &Path, logs: Logs) -> Result<Arc<Runtime>> {
        let mut cmd = Command::new(dir.join(m.command()?));
        cmd.args(&m.backend.args)
            .envs(&m.backend.env)
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = cmd.spawn().context("Cannot launch plugin")?;
        log(&logs, format!("Started PID {:?}", child.id()));
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut errors = BufReader::new(child.stderr.take().unwrap()).lines();
        let (send, mut queue) = mpsc::channel::<Vec<u8>>(32);
        let (shutdown, mut stop) = oneshot::channel();
        let rpc = Arc::new(Rpc::default());
        let runtime = Arc::new(Runtime {
            rpc: rpc.clone(),
            send,
            shutdown: Mutex::new(Some(shutdown)),
            task: AsyncMutex::new(None),
        });
        let stderr_logs = logs.clone();
        let stderr = tokio::spawn(async move {
            while let Ok(Some(line)) = errors.next_line().await {
                log(&stderr_logs, line);
            }
        });
        let reader = rpc.clone();
        let progress = self.progress.clone();
        let plugin = m.id.clone();
        let stdout_logs = logs.clone();
        let mut stdout = tokio::spawn(async move {
            while let Ok(Some(line)) = output.next_line().await {
                match serde_json::from_str::<Value>(&line) {
                    Ok(msg) if msg["jsonrpc"] == "2.0" => reader.receive(msg, &plugin, &progress),
                    _ => log(&stdout_logs, "Invalid JSON-RPC output"),
                }
            }
        });
        let entries = Arc::downgrade(&self.entries);
        let change = self.change.clone();
        let id = m.id.clone();
        let task = tokio::spawn(async move {
            // Drop stdin and the queue before draining waiters. New sends then
            // fail immediately, including calls racing a process exit.
            let (expected, reason) = {
                let writer = async move {
                    while let Some(line) = queue.recv().await {
                        if input.write_all(&line).await.is_err() {
                            break;
                        }
                    }
                };
                tokio::select! {
                    biased;
                    _ = &mut stop => (true, "Plugin stopped".to_owned()),
                    status = child.wait() => (false, format!("Plugin exited: {status:?}")),
                    _ = &mut stdout => (false, "Plugin stdout closed".into()),
                    _ = writer => (false, "Plugin stdin closed".into()),
                }
            };
            if !stdout.is_finished() {
                stdout.abort();
            }
            for (_, tx) in rpc.pending.lock().unwrap().drain() {
                let _ = tx.send(Err(anyhow!("{reason}")));
            }
            log(&logs, &reason);
            if !expected {
                if let Some(entries) = entries.upgrade() {
                    let snapshot = {
                        let mut map = entries.lock().unwrap();
                        if let Some(entry) = map.get_mut(&id).filter(|e| {
                            e.runtime
                                .as_ref()
                                .is_some_and(|r| Arc::ptr_eq(&r.rpc, &rpc))
                        }) {
                            entry.info.status = PluginStatus::Error;
                            entry.info.healthy = false;
                            entry.info.error = Some(reason);
                            Some(map.values().map(|e| e.info.clone()).collect())
                        } else {
                            None
                        }
                    };
                    if let Some(list) = snapshot {
                        change(list);
                    }
                }
            }
            if timeout(Duration::from_millis(300), child.wait())
                .await
                .is_err()
            {
                log(&logs, "Plugin ignored EOF, stopping process tree");
                codex::stop(&mut child).await;
            }
            stderr.abort();
        });
        *runtime.task.try_lock().unwrap() = Some(task);
        Ok(runtime)
    }

    fn registry(&self) -> Result<Vec<Registration>> {
        if !self.path.try_exists()? {
            return Ok(vec![]);
        }
        Ok(serde_json::from_slice(&fs::read(&self.path)?)?)
    }
    fn save(&self, items: &[Registration]) -> Result<()> {
        fs::create_dir_all(self.path.parent().unwrap())?;
        store::atomic(&self.path, &serde_json::to_vec_pretty(items)?)
    }
    async fn detach(&self, id: &str) -> Logs {
        let old = self.entries.lock().unwrap().remove(id);
        if let Some(entry) = old {
            if let Some(runtime) = entry.runtime {
                runtime.stop().await;
            }
            entry.logs
        } else {
            Default::default()
        }
    }
    async fn activate(&self, r: Registration) -> PluginInfo {
        let logs = self.detach(&r.id).await;
        let mut info = PluginInfo {
            id: r.id.clone(),
            path: r.path.clone(),
            enabled: r.enabled,
            config: r.config.clone(),
            name: r.id.clone(),
            ..Default::default()
        };
        let result: Result<()> = async {
            let dir = Path::new(&r.path);
            let m = Manifest::read(dir)?;
            ensure!(m.id == r.id, "Manifest id changed");
            info.supported = m.supported();
            info.name = m.name.clone();
            info.version = m.version.clone();
            info.description = m.description.clone();
            info.platforms = m.platforms.clone();
            info.capabilities = m.capabilities.clone();
            info.settings_schema = m.settings_schema.clone();
            if !r.enabled {
                info.status = PluginStatus::Disabled;
                return Ok(());
            }
            if !info.supported {
                info.status = PluginStatus::Unsupported;
                return Ok(());
            }
            let runtime = {
                let mut entries = self.entries.lock().unwrap();
                let runtime = self.spawn(&m, dir, logs.clone())?;
                entries.insert(
                    r.id.clone(),
                    Entry {
                        info: info.clone(),
                        logs: logs.clone(),
                        runtime: Some(runtime.clone()),
                    },
                );
                runtime
            };
            let mut description = timeout(
                Duration::from_secs(20),
                runtime.call(
                    "plugin.describe",
                    json!({"config":r.config,"hostPlatform":current_platform()}),
                    None,
                ),
            )
            .await
            .context("Plugin describe timed out")??;
            if let Some(generators) = description
                .get_mut("generators")
                .and_then(Value::as_array_mut)
            {
                for spec in generators {
                    let generator = spec["generatorId"]
                        .as_str()
                        .or_else(|| spec["id"].as_str())
                        .context("Missing generatorId")?
                        .to_owned();
                    ensure!(
                        !generator.is_empty() && !generator.contains(':'),
                        "Invalid generatorId"
                    );
                    spec["pluginId"] = json!(r.id);
                    spec["modelId"] = json!(format!("{}:{generator}", r.id));
                    spec["generatorId"] = json!(generator);
                }
            }
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Description {
                #[serde(default)]
                generators: Vec<PluginGeneratorSpec>,
                #[serde(default)]
                actions: Vec<PluginActionSpec>,
                settings_schema: Option<Vec<PluginFieldSchema>>,
                #[serde(default)]
                doctor: Vec<PluginDoctorCheck>,
                healthy: bool,
            }
            let desc: Description = serde_json::from_value(description)?;
            info.generators = desc.generators;
            info.actions = desc.actions;
            info.doctor = desc.doctor;
            info.healthy = desc.healthy;
            if let Some(schema) = desc.settings_schema {
                info.settings_schema = schema;
            }
            info.status = PluginStatus::Running;
            Ok(())
        }
        .await;
        if let Err(err) = result {
            self.detach(&r.id).await;
            info.status = if r.enabled {
                PluginStatus::Error
            } else {
                PluginStatus::Disabled
            };
            info.error = Some(format!("{err:#}"));
            log(&logs, format!("{err:#}"));
        }
        {
            let mut entries = self.entries.lock().unwrap();
            let entry = entries.entry(r.id).or_insert_with(|| Entry {
                info: info.clone(),
                logs,
                runtime: None,
            });
            if entry.info.status == PluginStatus::Error {
                info = entry.info.clone()
            } else {
                entry.info = info.clone();
            }
        }
        self.changed();
        info
    }
    pub async fn start_all(&self) {
        let _lock = self.lifecycle.lock().await;
        match self.registry() {
            Ok(items) => {
                for r in items {
                    self.activate(r).await;
                }
            }
            Err(e) => eprintln!("Cannot read plugins.json: {e}"),
        }
    }
    pub async fn install(&self, path: &Path) -> Result<PluginInfo> {
        let _lock = self.lifecycle.lock().await;
        let dir = normalize_plugin_dir(path)?;
        let manifest = Manifest::read(&dir)?;
        let mut items = self.registry()?;
        let mut r = Registration {
            id: manifest.id,
            path: dir.to_str().context("Invalid plugin path")?.into(),
            enabled: true,
            config: json!({}),
        };
        if let Some(old) = items.iter_mut().find(|item| item.id == r.id) {
            r.config = old.config.clone();
            *old = r.clone();
        } else {
            items.push(r.clone())
        }
        self.save(&items)?;
        Ok(self.activate(r).await)
    }
    pub async fn remove(&self, id: &str) -> Result<()> {
        let _lock = self.lifecycle.lock().await;
        let mut items = self.registry()?;
        let n = items.len();
        items.retain(|r| r.id != id);
        ensure!(items.len() != n, "Unknown plugin");
        self.save(&items)?;
        self.detach(id).await;
        self.changed();
        Ok(())
    }
    async fn update(
        &self,
        id: &str,
        enabled: Option<bool>,
        config: Option<Value>,
    ) -> Result<PluginInfo> {
        let _lock = self.lifecycle.lock().await;
        let mut items = self.registry()?;
        let item = items
            .iter_mut()
            .find(|r| r.id == id)
            .context("Unknown plugin")?;
        let persist = enabled.is_some() || config.is_some();
        if let Some(v) = enabled {
            item.enabled = v;
        }
        if let Some(v) = config {
            ensure!(v.is_object(), "Expected config object");
            item.config = v;
        }
        let item = item.clone();
        if persist {
            self.save(&items)?;
        }
        Ok(self.activate(item).await)
    }
    pub async fn set_enabled(&self, id: &str, enabled: bool) -> Result<PluginInfo> {
        self.update(id, Some(enabled), None).await
    }
    pub async fn reload(&self, id: &str) -> Result<PluginInfo> {
        self.update(id, None, None).await
    }
    pub async fn update_config(&self, id: &str, config: Value) -> Result<PluginInfo> {
        self.update(id, None, Some(config)).await
    }
    pub fn logs(&self, id: &str) -> Result<Vec<String>> {
        let logs = self
            .entries
            .lock()
            .unwrap()
            .get(id)
            .context("Unknown plugin")?
            .logs
            .clone();
        let lines = logs.lock().unwrap().iter().cloned().collect();
        Ok(lines)
    }
    fn running(&self, id: &str) -> Result<(Arc<Runtime>, PluginInfo)> {
        let entries = self.entries.lock().unwrap();
        let entry = entries.get(id).context("Unknown plugin")?;
        ensure!(
            entry.info.status == PluginStatus::Running,
            "Plugin is not running"
        );
        Ok((
            entry.runtime.clone().context("Missing plugin runtime")?,
            entry.info.clone(),
        ))
    }
    pub async fn run_action(
        &self,
        id: &str,
        action: &str,
        params: Value,
        space_dir: Option<String>,
    ) -> Result<Value> {
        let (runtime, info) = self.running(id)?;
        ensure!(
            info.actions.iter().any(|a| a.id == action),
            "Unknown plugin action"
        );
        runtime
            .call(
                "plugin.action",
                json!({"action":action,"params":params,"spaceDir":space_dir,"config":info.config}),
                None,
            )
            .await
    }
    pub async fn generate(
        &self,
        id: &str,
        generator: &str,
        req: PluginGenerateRequest,
        ctx: ProgressContext,
    ) -> Result<PluginGenerateResponse> {
        let (runtime, info) = self.running(id)?;
        ensure!(
            info.generators.iter().any(|g| g.generator_id == generator),
            "Unknown plugin generator"
        );
        let mut params = serde_json::to_value(&req)?;
        params["generatorId"] = json!(generator);
        params["config"] = info.config;
        Ok(serde_json::from_value(
            runtime
                .call("plugin.generate", params, Some((req.job_id, ctx)))
                .await?,
        )?)
    }
    pub async fn cancel_job(&self, id: &str, job: &str) -> Result<()> {
        let (runtime, _) = self.running(id)?;
        let reply = timeout(
            Duration::from_secs(10),
            runtime.call("plugin.cancel", json!({"jobId":job}), None),
        )
        .await??;
        ensure!(reply["cancelled"] == true, "Job was not cancelled");
        Ok(())
    }
    pub fn find_generator(&self, model: &str) -> Option<(String, String, PluginGeneratorSpec)> {
        let (id, generator) = model.split_once(':')?;
        let (_, info) = self.running(id).ok()?;
        let spec = info
            .generators
            .into_iter()
            .find(|g| g.generator_id == generator)?;
        Some((id.into(), generator.into(), spec))
    }
    pub fn prompt_summary(&self) -> Option<String> {
        let mut models = vec![];
        let mut actions = vec![];
        for info in self
            .list()
            .into_iter()
            .filter(|p| p.status == PluginStatus::Running)
        {
            models.extend(info.generators.into_iter().map(|g| g.model_id));
            actions.extend(
                info.actions
                    .into_iter()
                    .map(|a| format!("{}/{}", info.id, a.id)),
            );
        }
        if models.is_empty() && actions.is_empty() {
            return None;
        }
        Some(format!("Active Sietch plugins: POST /generate with modelId [{}] and params; POST /plugins/<id>/<action> [{}] with params. GET /plugins for schemas.",models.join(", "),actions.join(", ")))
    }
    pub async fn stop_all(&self) {
        let _lock = self.lifecycle.lock().await;
        let runtimes = {
            let mut entries = self.entries.lock().unwrap();
            entries
                .values_mut()
                .filter_map(|entry| {
                    let runtime = entry.runtime.take()?;
                    entry.info.status = PluginStatus::Stopped;
                    entry.info.healthy = false;
                    Some(runtime)
                })
                .collect::<Vec<_>>()
        };
        for runtime in runtimes {
            runtime.stop().await;
        }
        self.changed();
    }
}
