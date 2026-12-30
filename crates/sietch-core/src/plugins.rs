use crate::*;
use sha2::{Digest, Sha256};
mod contributions;
mod hooks;
use anyhow::{anyhow, ensure, Context, Result};
use axum::body::Bytes;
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
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    card_renderers: Vec<PluginCardRendererSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    slash_commands: Vec<PluginSlashCommandSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    composer_controls: Vec<PluginComposerControlSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    hooks: Vec<PluginHookSpec>,

    #[serde(skip)]
    manifest_hash: [u8; 32],
    #[serde(default)]
    activation: PluginActivation,
    #[serde(default)]
    card_actions: Vec<PluginCardActionSpec>,
    #[serde(default)]
    themes: Vec<PluginThemeSpec>,
    #[serde(default)]
    panels: Vec<Panel>,
    #[serde(default)]
    widgets: Vec<Widget>,
    protocol_version: u32,
    id: String,
    name: String,
    version: String,
    description: Option<String>,
    #[serde(default)]
    platforms: Vec<String>,
    #[serde(default)]
    capabilities: Vec<String>,
    resource_group: Option<String>,
    idle_timeout_secs: Option<u64>,
    backend: BackendSpec,
    #[serde(default)]
    settings_schema: Vec<PluginFieldSchema>,
}
#[derive(Deserialize)]
struct BackendSpec {
    #[serde(rename = "type")]
    kind: String,
    command: Option<Executable>,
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
pub(crate) fn normalize_plugin_dir(path: &Path) -> Result<PathBuf> {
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

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Panel {
    id: String,
    title: String,
    entry: String,
    min_width: Option<u32>,
    min_height: Option<u32>,
    #[serde(default)]
    peer_plugins: Vec<String>,
}
fn valid_plugin_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
pub(crate) fn safe_asset(path: &str) -> bool {
    !path.contains(['\\', ':', '\0'])
        && path
            .split('/')
            .all(|s| !matches!(s, "" | "." | "..") && !s.ends_with([' ', '.']))
}
#[derive(Deserialize)]
struct Widget {
    id: String,
    title: String,
    entry: String,
    #[serde(default)]
    slot: PluginWidgetSlot,
    width: Option<u32>,
    popover: Option<PluginWidgetPopover>,
}

fn widget_specs(plugin: &str, widgets: &[Widget]) -> Result<Vec<PluginWidgetSpec>> {
    let mut ids = std::collections::HashSet::new();
    widgets
        .iter()
        .map(|w| {
            ensure!(
                valid_plugin_id(&w.id) && ids.insert(&w.id),
                "Invalid or duplicate widget ID"
            );
            ensure!(
                !w.title.trim().is_empty() && safe_asset(&w.entry),
                "Invalid widget title or entry"
            );
            let mut popover = w.popover.clone();
            if let Some(p) = &mut popover {
                ensure!(safe_asset(&p.entry), "Invalid widget popover entry");
                p.width = p.width.map(|v| v.clamp(180, 520));
                p.height = p.height.map(|v| v.clamp(120, 560));
            }
            Ok(PluginWidgetSpec {
                id: format!("widget:{plugin}:{}", w.id),
                plugin_id: plugin.into(),
                widget_id: w.id.clone(),
                title: w.title.clone(),
                entry: w.entry.clone(),
                slot: w.slot,
                width: w.width.map(|v| v.clamp(28, 360)),
                popover,
            })
        })
        .collect()
}

fn panel_specs(plugin: &str, panels: &[Panel]) -> Result<Vec<PluginPanelSpec>> {
    let mut ids = std::collections::HashSet::new();
    panels
        .iter()
        .map(|p| {
            ensure!(
                valid_plugin_id(&p.id) && ids.insert(&p.id),
                "Invalid or duplicate panel ID"
            );
            ensure!(
                !p.title.trim().is_empty() && safe_asset(&p.entry),
                "Invalid panel title or entry"
            );
            let mut seen = std::collections::HashSet::new();
            let mut peer_plugins = Vec::new();
            for peer in &p.peer_plugins {
                ensure!(
                    valid_plugin_id(peer),
                    "Invalid peer plugin ID {peer:?} in panel {}",
                    p.id
                );
                if seen.insert(peer) {
                    peer_plugins.push(peer.clone());
                }
            }
            Ok(PluginPanelSpec {
                peer_plugins,
                id: format!("plugin:{plugin}:{}", p.id),
                plugin_id: plugin.into(),
                panel_id: p.id.clone(),
                title: p.title.clone(),
                entry: p.entry.clone(),
                min_width: p.min_width,
                min_height: p.min_height,
            })
        })
        .collect()
}
impl Manifest {
    fn read(dir: &Path) -> Result<Self> {
        let legacy = dir.join("sietch-plugin.json");
        let path = if legacy.try_exists()? {
            legacy
        } else {
            dir.join("plugin.json")
        };
        let bytes = fs::read(path)?;
        let mut m: Self = serde_json::from_slice(&bytes)?;
        m.manifest_hash = Sha256::digest(&bytes).into();
        m.prepare_contributions(dir)?;
        widget_specs(&m.id, &m.widgets)?;
        panel_specs(&m.id, &m.panels)?;
        ensure!(
            matches!(m.protocol_version, 1 | 2),
            "Unsupported plugin protocol"
        );
        ensure!(valid_plugin_id(&m.id), "Invalid plugin id");
        ensure!(
            !m.name.trim().is_empty() && !m.version.trim().is_empty(),
            "Missing plugin name or version"
        );
        if m.backend.kind == "ui-only" {
            return Ok(m);
        }
        ensure!(
            m.backend.kind == "stdio-jsonrpc",
            "Expected stdio-jsonrpc backend"
        );
        match m.backend.command.as_ref().context("Missing command")? {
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
        Ok(
            match self.backend.command.as_ref().context("Missing command")? {
                Executable::Single(s) => s,
                Executable::Platforms(map) => map
                    .get(current_platform())
                    .or_else(|| map.get("default"))
                    .context("No command for this platform")?,
            },
        )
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
    #[serde(default)]
    pub extra_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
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
pub type CommitCallback = Arc<dyn Fn(String, Value) -> Result<()> + Send + Sync>;
type CommitHandler = Arc<Mutex<Option<CommitCallback>>>;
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
    commit: CommitHandler,
    logs: Logs,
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
        } else if msg["method"] == "plugin.commit" {
            let callback = self.commit.lock().ok().and_then(|cb| cb.clone());
            let logs = self.logs.clone();
            let plugin = plugin.to_owned();
            let params = msg["params"].take();
            tokio::task::spawn_blocking(move || {
                let result = callback
                    .context("No commit handler")
                    .and_then(|cb| cb(plugin.clone(), params));
                if let Err(err) = result {
                    let message = format!("[{plugin}] plugin.commit: {err:#}");
                    eprintln!("{message}");
                    log(&logs, message);
                }
            });
        } else if msg["method"] == "plugin.progress" {
            let mut p = msg["params"].take();
            if p["jobId"] == "" && p["stage"].as_str().is_some_and(|s| !s.trim().is_empty()) {
                p["pluginId"] = json!(plugin);
                p["jobId"] = json!("");
                // PluginProgressEvent requires a string even for unscoped notifications.
                p["spaceDir"] = json!("");
                p["runId"] = Value::Null;
                p["pendingId"] = Value::Null;
                if let Ok(event) = serde_json::from_value(p) {
                    progress(event)
                }
                return;
            }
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
struct Activity {
    active: usize,
    last_activity: Instant,
}
struct Job(Arc<Runtime>);
impl Drop for Job {
    fn drop(&mut self) {
        let mut a = self.0.activity.lock().unwrap();
        a.active -= 1;
        a.last_activity = Instant::now();
    }
}
enum Dispatch {
    Generate(Arc<Execution>, ProgressContext),
    Cancel(Arc<Execution>),
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Description {
    panels: Option<Vec<Panel>>,
    resource_group: Option<String>,
    idle_timeout_secs: Option<u64>,
    #[serde(default)]
    generators: Vec<PluginGeneratorSpec>,
    #[serde(default)]
    actions: Vec<PluginActionSpec>,
    settings_schema: Option<Vec<PluginFieldSchema>>,
    #[serde(default, skip_serializing)]
    doctor: Vec<PluginDoctorCheck>,
    healthy: bool,
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq)]
struct CacheKey {
    manifest_hash: [u8; 32],
    command_modified: SystemTime,
    command_len: u64,
    config_hash: [u8; 32],
}
impl Manifest {
    fn cache_key(&self, info: &PluginInfo, config: &Value) -> Option<CacheKey> {
        if self.activation == PluginActivation::Eager || self.idle_timeout_secs == Some(0) {
            return None;
        }
        let meta = fs::metadata(Path::new(&info.path).join(self.command().ok()?)).ok()?;
        Some(CacheKey {
            manifest_hash: self.manifest_hash,
            command_modified: meta.modified().ok()?,
            command_len: meta.len(),
            config_hash: Sha256::digest(serde_json::to_vec(config).ok()?).into(),
        })
    }
}
#[derive(Serialize, Deserialize)]
struct CachedDescription<T = Description> {
    key: CacheKey,
    description: T,
}

struct Runtime {
    cloud_image: bool,
    cache_key: Option<CacheKey>,
    activity: Mutex<Activity>,
    rpc: Arc<Rpc>,
    send: mpsc::Sender<Vec<u8>>,
    shutdown: Mutex<Option<oneshot::Sender<()>>>,
    task: AsyncMutex<Option<tokio::task::JoinHandle<()>>>,
}
impl Runtime {
    async fn unload(self: &Arc<Self>, logs: &Logs, secs: u64) {
        match timeout(
            Duration::from_secs(secs),
            self.call("plugin.unload", json!({}), None),
        )
        .await
        {
            Ok(Ok(v)) if v["unloaded"] == false => {
                log(logs, "plugin.unload refused (unloaded=false)")
            }
            Ok(Ok(v)) => log(logs, format!("plugin.unload: {v}")),
            Ok(Err(e)) => log(logs, format!("plugin.unload: {e}")),
            Err(_) => log(logs, "plugin.unload timed out"),
        }
    }
    async fn call(
        self: &Arc<Self>,
        method: &str,
        params: Value,
        job: Option<Dispatch>,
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
        if let Some(Dispatch::Generate(execution, ctx)) = &job {
            let key = execution.job_id.clone();
            let mut jobs = self.rpc.jobs.lock().unwrap();
            ensure!(!jobs.contains_key(&key), "Job already active");
            jobs.insert(key.clone(), ctx.clone());
            guard.job = Some(key);
        }
        let (tx, rx) = oneshot::channel();
        self.rpc.pending.lock().unwrap().insert(id, tx);
        let permit = self
            .send
            .reserve()
            .await
            .map_err(|_| anyhow!("Plugin stopped"))?;
        if let Some(Dispatch::Generate(execution, _)) = job {
            // Publish Running atomically with enqueue so cancellation cannot overtake dispatch.
            let mut state = execution.state.lock().unwrap();
            ensure!(matches!(*state, ExecutionState::Starting), "Job cancelled");
            permit.send(line);
            *state = ExecutionState::Running(self.clone());
        } else if let Some(Dispatch::Cancel(execution)) = job {
            // Never send a delayed cancellation to a new job reusing the same ID.
            let state = execution.state.lock().unwrap();
            if !matches!(*state, ExecutionState::Cancelling) {
                return Ok(json!({"cancelled":false}));
            }
            permit.send(line);
        } else {
            permit.send(line);
        }
        let reply = rx.await.context("Plugin disconnected")?;
        if self.cloud_image && matches!(method, "plugin.describe" | "plugin.generate") {
            // Reject accidental echoes before a response can reach discovery, recipes or logs.
            let text = match &reply {
                Ok(value) => value.to_string(),
                Err(error) => error.to_string(),
            };
            for name in ["googleApiKey", "openaiApiKey"] {
                if let Some(key) = params["config"][name]
                    .as_str()
                    .map(str::trim)
                    .filter(|k| k.len() >= 12)
                {
                    let quoted = serde_json::to_string(key)?;
                    ensure!(
                        !text.contains(&quoted[1..quoted.len() - 1]),
                        "Cloud plugin response contained credentials"
                    );
                }
            }
        }
        reply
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
    ui_only: bool,
    info: PluginInfo,
    logs: Logs,
    runtime: Option<Arc<Runtime>>,
}
fn bridge_plugin_json(info: &PluginInfo, full: bool) -> Value {
    if full {
        return json!({"id":info.id,"name":info.name,"version":info.version,"description":info.description,
        "enabled":info.enabled,"supported":info.supported,"status":info.status,"healthy":info.healthy,
        "platforms":info.platforms,"capabilities":info.capabilities,"resourceGroup":info.resource_group,
        "idleTimeoutSecs":info.idle_timeout_secs,"actions":info.actions,"generators":info.generators});
    }
    let actions: Vec<_> = info
        .actions
        .iter()
        .map(|a| {
            let mut action = json!({"id":a.id,"label":a.label,"description":a.description,"readOnly":a.read_only,"touchesMedia":a.touches_media});
            if let Some(group) = &a.resource_group {
                action["resourceGroup"] = json!(group);
            }
            action
        })
        .collect();
    // Fold before serialization so a large catalog never becomes a temporary JSON tree.
    let generators:Vec<_>=info.generators.iter().map(|g|{
        let fields:Vec<_>=g.params_schema.iter().map(|f|{
            if f.options.len()<=8 {return json!(f);}
            let mut field=json!({
                "key":f.key,"label":f.label,"kind":f.kind,"description":f.description,
                "required":f.required,"min":f.min,"max":f.max,"step":f.step,"placeholder":f.placeholder,
                "optionsCount":f.options.len(),
                "optionsPreview":f.options.iter().take(3).map(|o|&o.label).collect::<Vec<_>>()
            });
            field.as_object_mut().unwrap().retain(|_,v|!v.is_null());
            if let Some(default)=&f.default_value {field["defaultValue"]=default.clone();}
            field
        }).collect();
        let mut generator=json!({
            "cloud":g.cloud,"modelId":g.model_id,"pluginId":g.plugin_id,"generatorId":g.generator_id,
            "label":g.label,"description":g.description,"mediaKind":g.media_kind,
            "supportsReferences":g.supports_references,"supportsMask":g.supports_mask,
            "resourceGroup":g.resource_group
        });
        generator.as_object_mut().unwrap().retain(|_,v|!v.is_null());
        generator["available"]=json!(g.available);
        reference_limits(&mut generator, g);
        generator["paramsSchema"]=Value::Array(fields);
        generator
    }).collect();
    let mut view = json!({"id":info.id,"name":info.name,"version":info.version,"description":info.description,
        "status":info.status,"healthy":info.healthy,"actions":actions});
    view["generators"] = Value::Array(generators);
    if let Some(group) = &info.resource_group {
        view["resourceGroup"] = json!(group);
    }
    view
}

fn encoded(value: &Value) -> Bytes {
    serde_json::to_vec(value).unwrap().into()
}

fn parameter(f: &PluginFieldSchema) -> Value {
    let mut v =
        json!({"type":f.kind,"min":f.min,"max":f.max,"step":f.step,"description":f.description});
    v.as_object_mut().unwrap().retain(|_, x| !x.is_null());
    if f.required {
        v["required"] = json!(true);
    }
    if let Some(default) = &f.default_value {
        // A catalog selection may itself be an absolute path, including in arrays.
        let raw = default.to_string();
        if !default.is_null() && !raw.contains(['/', '\\']) {
            v["default"] = default.clone();
        }
    }
    let options = &f.options;
    if !options.is_empty() {
        if options.len() <= 8
            && options.iter().map(|o| o.value.len()).sum::<usize>() <= 240
            && options.iter().all(|o| !o.value.contains(['/', '\\']))
        {
            v["enum"] = json!(options.iter().map(|o| &o.value).collect::<Vec<_>>());
        } else {
            v["catalog"] = json!(true);
            v["optionsCount"] = json!(options.len());
        }
    }
    v
}

#[derive(Clone)]
pub(crate) struct PromptSummary {
    ids: Vec<String>,
    panel_ids: Vec<String>,
    text: Option<String>,
}

#[derive(Default)]
pub(crate) struct Discovery {
    pub plugins: [Bytes; 2],
    pub details: HashMap<String, [Bytes; 2]>,
    pub tools: Bytes,
    pub contracts: HashMap<String, Bytes>,
    /// Full README text by panel tool ID. Contracts only carry an excerpt.
    pub panel_guides: HashMap<String, String>,
    options: HashMap<String, HashMap<String, Vec<PluginFieldOption>>>,
    ids: Vec<String>,
    panel_ids: Vec<String>,
}
const GUIDE_CHARS: usize = 2400;

/// Reads the README shipped with an installed plugin, bounded and without following links.
fn plugin_readme(dir: &str) -> Option<String> {
    use std::io::Read;
    let path = Path::new(dir).join("README.md");
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.is_symlink() {
        return None;
    }
    let mut buf = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(64 * 1024)
        .read_to_end(&mut buf)
        .ok()?;
    // Lossy decoding also covers a character split by the limit.
    let text = String::from_utf8_lossy(&buf).replace("\r\n", "\n");
    let text = plain_relative_links(text.trim_start_matches('\u{feff}').trim());
    (!text.is_empty()).then_some(text)
}
/// Relative link targets point into the source repository, which is absent from installs.
fn plain_relative_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('[') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let link = rest.find("](").and_then(|mid| {
            let label = &rest[1..mid];
            let end = mid + 2 + rest[mid + 2..].find(')')?;
            let target = &rest[mid + 2..end];
            (!label.contains(['[', ']', '\n']) && !target.contains(['\n', ' '])).then_some((
                label,
                target,
                end + 1,
            ))
        });
        match link {
            Some((label, target, end)) if !target.contains("://") => {
                out.push_str(label);
                rest = &rest[end..];
            }
            _ => {
                out.push('[');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}
/// Cuts at a line end where possible. The flag reports whether text was dropped.
fn excerpt(text: &str, max: usize) -> (String, bool) {
    let Some((end, _)) = text.char_indices().nth(max) else {
        return (text.into(), false);
    };
    let cut = &text[..end];
    let cut = match cut.rfind('\n') {
        Some(line) if line >= end / 2 => &cut[..line],
        _ => cut,
    };
    (cut.trim_end().into(), true)
}
/// Documents the README names as `docs/<pluginId>/<path>`, relative to that directory.
fn readme_docs(plugin: &str, readme: &str) -> Vec<String> {
    let prefix = format!("docs/{plugin}/");
    let mut docs = Vec::new();
    for (i, _) in readme.match_indices(&prefix) {
        let path: String = readme[i + prefix.len()..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | '*'))
            .collect();
        let path = path.trim_end_matches(['.', '/']).to_owned();
        if !path.is_empty() && !docs.contains(&path) {
            docs.push(path);
        }
    }
    docs.truncate(8);
    docs
}
#[test]
fn readme_excerpts_are_utf8_safe_and_portable() {
    let text = "[SDK](../../docs/SDK.md#x) [web](https://a.b/c) `a[0]` [x] 가나";
    assert_eq!(
        plain_relative_links(text),
        "SDK [web](https://a.b/c) `a[0]` [x] 가나"
    );
    assert_eq!(excerpt("가나다", 3), ("가나다".into(), false));
    assert_eq!(excerpt("가나다", 2), ("가나".into(), true));
    assert_eq!(excerpt("abcd\nefgh", 7), ("abcd".into(), true));
    assert_eq!(
        readme_docs(
            "p",
            "`docs/p/main.glsl`, docs/p/controls.json. docs/p/ docs/q/z docs/p/main.glsl"
        ),
        ["main.glsl", "controls.json"]
    );
}
fn panel_contract(entry: &Value, readme: Option<&str>) -> Value {
    let text = |key: &str| entry[key].as_str().unwrap_or_default();
    let (id, plugin, panel) = (text("id"), text("pluginId"), text("panelId"));
    let docs = format!("/docs/{plugin}");
    let base = format!("/panels/{plugin}/{panel}");
    let mut op = entry.clone();
    op["endpoints"] = json!({
        "listDocs": {"method":"GET","url":format!("{docs}?spaceDir=<spaceDir>"),"returns":"string[]"},
        "readDoc": {"method":"GET","url":format!("{docs}/{{relPath}}?spaceDir=<spaceDir>"),
            "returns":"{pluginId,path,content,revision,modifiedAt} or null when missing"},
        "writeDoc": {"method":"PUT","url":format!("{docs}/{{relPath}}"),
            "body":{"spaceDir":"string","content":"string","expectedRevision":"string (optional)"},
            "note":"Creates or replaces the document. An open panel receives the change. A stale expectedRevision returns 409; omit it for a new document."},
        "snapshot": {"method":"POST","url":format!("{base}/snapshot"),"body":{"spaceDir":"string"},
            "returns":"{path,docPath?,diagnostics?}: PNG path of the current frame. The panel must be open; 504 without a frame."},
        "diagnostics": {"method":"GET","url":format!("{base}/diagnostics?spaceDir=<spaceDir>"),
            "returns":"{ok,errors,docPath?,fps?,uniforms?,updatedAt}. 404 until the panel reports."}
    });
    op["controls"] = json!({
        "doc": format!("docs/{plugin}/controls.json"),
        "note": "SDK v2 declarative controls, for panels that support them. Use controls.json or the inline declarations described in the guide (a `controls` array in the document, or shader `// @uniform` lines). Nothing shows unless declared. Write controls.json through writeDoc.",
        "types": ["range","toggle","select","color","xy","action"],
        "fields": {
            "all":"id (unique, required), type (required), label?, group?",
            "range":"slider: min?=0, max?=1, step?=0.01, default? (number), unit?",
            "toggle":"default? (boolean)",
            "select":"options (required): (string | {value: string, label?})[], default? (a value)",
            "color":"default? (#rrggbb)",
            "xy":"min?, max?, step?, default? ([x,y], y increases downward)",
            "action":"button without a value"
        },
        "example": {"controls":[
            {"id":"gain","label":"Gain","type":"range","min":0,"max":2,"step":0.05,"default":1},
            {"id":"tint","label":"Tint","type":"color","default":"#5bb0ff"}
        ]}
    });
    if let Some(readme) = readme {
        let (guide, truncated) = excerpt(readme, GUIDE_CHARS);
        op["guide"] = json!(guide);
        if truncated {
            op["guideTruncated"] = json!(true);
            op["guideEndpoint"] = json!(format!("/tools/{id}/guide"));
        }
    }
    op
}
fn reference_limits(op: &mut Value, g: &PluginGeneratorSpec) {
    if !g.accepted_reference_kinds.is_empty() {
        op["acceptedReferenceKinds"] = json!(g.accepted_reference_kinds);
    }
    if let Some(max) = g.max_references {
        op["maxReferences"] = json!(max);
    }
}

fn option_guide<'a>(
    g: &'a PluginGeneratorSpec,
    f: &PluginFieldSchema,
    v: &str,
) -> Option<&'a PromptGuideSpec> {
    g.prompt_guides
        .get(f.options.iter().find(|o| o.value == v)?.guide_id.as_ref()?)
}
impl Discovery {
    fn build(entries: &BTreeMap<String, Entry>, local_only: bool) -> Self {
        let mut out = Self::default();
        for full in [false, true] {
            let mut list = Vec::new();
            for entry in entries.values() {
                let p = &entry.info;
                let filtered;
                let p = if local_only && p.generators.iter().any(|g| g.cloud) {
                    if p.generators.iter().all(|g| g.cloud)
                        && p.actions.is_empty()
                        && p.panels.is_empty()
                    {
                        continue;
                    }
                    filtered = {
                        let mut info = p.clone();
                        info.generators.retain(|g| !g.cloud);
                        info
                    };
                    &filtered
                } else {
                    p
                };
                let view = bridge_plugin_json(p, full);
                out.details.entry(p.id.clone()).or_default()[full as usize] = encoded(&view);
                list.push(view);
            }
            out.plugins[full as usize] = encoded(&Value::Array(list));
        }
        let mut tools = vec![];
        let active = entries
            .values()
            .map(|e| &e.info)
            .filter(|p| matches!(p.status, PluginStatus::Running | PluginStatus::Idle));
        let mut add = |mut op: Value,
                       fields: &[PluginFieldSchema],
                       generator: Option<&PluginGeneratorSpec>| {
            let id = op["id"].as_str().unwrap().to_owned();
            let guided =
                generator.filter(|g| g.prompt_guide.is_some() || !g.prompt_guides.is_empty());
            if guided.is_some() {
                op["hasPromptGuide"] = json!(true);
            }
            tools.push(op.clone());
            if let Some(g) = guided {
                op["guideEndpoint"] = json!(format!("/tools/{id}/guide"));
                if let Some(default) = &g.prompt_guide {
                    op["promptGuide"] = json!(default);
                }
                if !g.prompt_guides.is_empty() {
                    op["promptGuideKeys"] = json!(g
                        .prompt_guides
                        .iter()
                        .map(|(k, v)| (k, &v.summary))
                        .collect::<BTreeMap<_, _>>());
                }
            }
            if op["kind"] == "generator" {
                op["endpoint"] = json!("/generate");
            }
            op["params"] = Value::Object(
                fields
                    .iter()
                    .map(|f| (f.key.clone(), parameter(f)))
                    .collect(),
            );
            out.options.insert(
                id.clone(),
                fields
                    .iter()
                    .map(|f| (f.key.clone(), f.options.clone()))
                    .collect(),
            );
            out.contracts.insert(id.clone(), encoded(&op));
            out.ids.push(id);
        };
        for p in active.clone() {
            for g in p
                .generators
                .iter()
                .filter(|g| g.available && !(local_only && g.cloud))
            {
                let mut op = json!({"id":g.model_id,"cloud":g.cloud,"kind":"generator","pluginId":p.id,"output":g.media_kind,
                "supportsReferences":g.supports_references,"supportsMask":g.supports_mask});
                if let Some(group) = g.resource_group.as_ref().or(p.resource_group.as_ref()) {
                    op["resourceGroup"] = json!(group);
                }
                reference_limits(&mut op, g);
                add(op, &g.params_schema, Some(g));
            }
        }
        for p in active {
            for a in &p.actions {
                let mut op = json!({"id":format!("{}.{}",p.id,a.id),"kind":"action","pluginId":p.id,"readOnly":a.read_only,"touchesMedia":a.touches_media,"endpoint":format!("/plugins/{}/{}",p.id,a.id)});
                if !a.description.is_empty() {
                    op["description"] = json!(a.description);
                }
                if let Some(group) = &a.resource_group {
                    op["resourceGroup"] = json!(group);
                }
                add(op, &a.params_schema, None);
            }
        }
        // Panels render without their backend, so a failed or stopped one still counts.
        for e in entries
            .values()
            .filter(|e| e.info.enabled && e.info.supported && !e.info.panels.is_empty())
        {
            let p = &e.info;
            let readme = plugin_readme(&p.path);
            let docs = readme_docs(&p.id, readme.as_deref().unwrap_or_default());
            for (i, panel) in p.panels.iter().enumerate() {
                let full_id = format!("panel:{}:{}", p.id, panel.panel_id);
                let id = if i == 0 {
                    format!("panel:{}", p.id)
                } else {
                    full_id.clone()
                };
                let mut op = json!({"id":id,"kind":"panel","pluginId":p.id,"panelId":panel.panel_id,
                    "title":panel.title,"uiOnly":e.ui_only,"docPatterns":docs});
                if let Some(summary) = &p.description {
                    op["summary"] = json!(excerpt(summary, 160).0);
                }
                let contract = encoded(&panel_contract(&op, readme.as_deref()));
                tools.push(op);
                let mut keys = vec![id.clone(), full_id];
                if i == 0 {
                    keys.push(p.id.clone());
                }
                for key in keys {
                    if let Some(text) = &readme {
                        out.panel_guides.insert(key.clone(), text.clone());
                    }
                    out.contracts.insert(key, contract.clone());
                }
                out.panel_ids.push(id);
            }
        }
        out.tools = encoded(&Value::Array(tools));
        out
    }
    pub fn search(&self, id: &str, key: &str, q: &str, limit: usize) -> Option<Value> {
        let options = self.options.get(id)?.get(key)?;
        let needle = q.to_lowercase();
        let mut items = Vec::new();
        let mut total = 0;
        for o in options {
            if needle.is_empty()
                || [&o.value, &o.label]
                    .into_iter()
                    .chain(o.hint.iter())
                    .any(|s| s.to_lowercase().contains(&needle))
            {
                total += 1;
                if items.len() < limit {
                    items.push(o);
                }
            }
        }
        let mut page = json!({"operationId":id,"field":key,"limit":limit,"items":items,"total":total,"returned":items.len(),"truncated":total>items.len()});
        if !q.is_empty() {
            page["query"] = json!(q);
        }
        Some(page)
    }
}

#[derive(Default)]
struct DiscoveryCache {
    revision: AtomicU64,
    snapshot: Mutex<[Option<Arc<Discovery>>; 2]>,
}
impl DiscoveryCache {
    fn invalidate(&self) {
        let mut cache = self.snapshot.lock().unwrap();
        *cache = [None, None];
        self.revision.fetch_add(1, Ordering::Release);
    }
}

#[derive(Default)]
struct Usage {
    timestamps: HashMap<String, HashMap<String, u64>>,
    // Break same-second ties without changing the persisted Unix seconds format.
    order: HashMap<String, HashMap<String, u64>>,
    sequence: u64,
}
type Gates = Arc<Mutex<HashMap<String, Arc<AsyncMutex<()>>>>>;
fn gate(locks: &Gates, key: &str) -> Arc<AsyncMutex<()>> {
    locks.lock().unwrap().entry(key.into()).or_default().clone()
}

enum ExecutionState {
    Starting,
    Queued,
    Running(Arc<Runtime>),
    Cancelling,
    Completed,
    Cancelled,
    Failed,
}
struct Execution {
    plugin_id: String,
    job_id: String,
    run_id: Option<String>,
    state: Mutex<ExecutionState>,
    cancelled: tokio::sync::Notify,
    host: tokio::runtime::Handle,
}
type Cancellation = tokio::task::JoinHandle<Result<bool>>;
impl Execution {
    fn cancel(self: &Arc<Self>) -> Option<Cancellation> {
        use ExecutionState::*;
        let mut state = self.state.lock().unwrap();
        match &*state {
            Starting | Queued => {
                *state = Cancelled;
                self.cancelled.notify_one();
                None
            }
            Running(runtime) => {
                let runtime = runtime.clone();
                *state = Cancelling;
                let execution = self.clone();
                Some(self.host.spawn(async move {
                    let result = async {
                        let reply = timeout(
                            Duration::from_secs(10),
                            runtime.call(
                                "plugin.cancel",
                                json!({"jobId":execution.job_id}),
                                Some(Dispatch::Cancel(execution.clone())),
                            ),
                        )
                        .await??;
                        Ok(reply["cancelled"] == true)
                    }
                    .await;
                    if !matches!(result, Ok(true)) {
                        let mut state = execution.state.lock().unwrap();
                        if matches!(*state, Cancelling) {
                            *state = Running(runtime);
                        }
                    }
                    result
                }))
            }
            _ => None,
        }
    }
}
struct CancelOnDrop(Arc<Execution>);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

type GpuCallback = Arc<dyn Fn(GpuBusyEvent) + Send + Sync>;
struct GroupGuard {
    _lock: tokio::sync::OwnedMutexGuard<()>,
    gpu: Option<GpuCallback>,
}
impl Drop for GroupGuard {
    fn drop(&mut self) {
        if let Some(cb) = &self.gpu {
            cb(GpuBusyEvent {
                busy: false,
                resource_group: "gpu-vram".into(),
                owner_plugin_id: None,
            })
        }
    }
}
#[derive(Clone)]
pub struct PluginManager {
    selections: hooks::Selections,
    selection_hooks: Arc<std::sync::atomic::AtomicBool>,
    pub commit: CommitHandler,
    pub gpu: Arc<Mutex<Option<GpuCallback>>>,
    cache: Arc<DiscoveryCache>,
    usage: Arc<Mutex<Usage>>,
    resource_owners: Arc<Mutex<HashMap<String, String>>>,
    groups: Gates,
    watcher: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    path: PathBuf,
    cloud_overrides: Arc<Mutex<Value>>,
    entries: Arc<Mutex<BTreeMap<String, Entry>>>,
    reload_seqs: Arc<Mutex<HashMap<String, u64>>>,
    plugin_locks: Gates,
    registry_lock: Arc<Mutex<()>>,
    executions: Arc<Mutex<HashMap<(String, String), Arc<Execution>>>>,
    change: Change,
    progress: Progress,
}
impl PluginManager {
    pub fn new(settings_dir: PathBuf, on_change: Change, on_progress: Progress) -> Self {
        let cache = Arc::new(DiscoveryCache::default());
        let updates = cache.clone();
        Self {
            selections: Default::default(),
            selection_hooks: Default::default(),
            commit: Default::default(),
            gpu: Default::default(),
            cache,
            usage: Arc::new(Mutex::new(Usage {
                timestamps: fs::read(settings_dir.join("plugin_usage.json"))
                    .ok()
                    .and_then(|b| serde_json::from_slice(&b).ok())
                    .unwrap_or_default(),
                ..Default::default()
            })),
            resource_owners: Default::default(),
            groups: Default::default(),
            watcher: Default::default(),
            path: settings_dir.join("plugins.json"),
            cloud_overrides: Default::default(),
            entries: Default::default(),
            reload_seqs: Default::default(),
            plugin_locks: Default::default(),
            registry_lock: Default::default(),
            executions: Default::default(),
            change: Arc::new(move |list| {
                updates.invalidate();
                on_change(list)
            }),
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
    pub fn info(&self, id: &str) -> Option<PluginInfo> {
        self.entries.lock().unwrap().get(id).map(|e| e.info.clone())
    }
    pub fn revision(&self) -> u64 {
        self.cache.revision.load(Ordering::Acquire)
    }
    pub(crate) fn discovery(&self) -> Arc<Discovery> {
        self.discovery_for_policy(false)
    }
    pub(crate) fn discovery_for_policy(&self, local_only: bool) -> Arc<Discovery> {
        self.cache.snapshot.lock().unwrap()[local_only as usize]
            .get_or_insert_with(|| {
                Arc::new(Discovery::build(&self.entries.lock().unwrap(), local_only))
            })
            .clone()
    }
    pub fn record_usage(&self, space_dir: &str, operation_id: &str) {
        if space_dir.is_empty() {
            return;
        }
        let mut usage = self.usage.lock().unwrap();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        usage.sequence += 1;
        let sequence = usage.sequence;
        usage
            .order
            .entry(space_dir.into())
            .or_default()
            .insert(operation_id.into(), sequence);
        usage
            .timestamps
            .entry(space_dir.into())
            .or_default()
            .insert(operation_id.into(), now);
        if let Err(e) = store::atomic(
            &self.path.with_file_name("plugin_usage.json"),
            &serde_json::to_vec(&usage.timestamps).unwrap(),
        ) {
            eprintln!("Cannot save plugin usage: {e}");
        }
    }
    fn changed(&self) {
        {
            let entries = self.entries.lock().unwrap();
            self.selection_hooks.store(
                entries.values().any(|e| {
                    e.info.enabled
                        && e.info.supported
                        && e.info
                            .hooks
                            .iter()
                            .any(|h| h.event == PluginHookEvent::OnSelectionChange)
                }),
                Ordering::Release,
            );
        }
        (self.change)(self.list())
    }
    fn spawn(
        &self,
        m: &Manifest,
        dir: &Path,
        logs: Logs,
        cache_key: Option<CacheKey>,
    ) -> Result<Arc<Runtime>> {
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
        let rpc = Arc::new(Rpc {
            commit: self.commit.clone(),
            logs: logs.clone(),
            ..Default::default()
        });
        let cloud_image = m.id == "cloud-image";
        let runtime = Arc::new(Runtime {
            cloud_image,
            cache_key,
            activity: Mutex::new(Activity {
                active: 0,
                last_activity: Instant::now(),
            }),
            rpc: rpc.clone(),
            send,
            shutdown: Mutex::new(Some(shutdown)),
            task: AsyncMutex::new(None),
        });
        let stderr_logs = logs.clone();
        let stderr = tokio::spawn(async move {
            while let Ok(Some(line)) = errors.next_line().await {
                // Unstructured provider diagnostics may include request credentials.
                if !cloud_image {
                    log(&stderr_logs, line);
                }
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
            // Retain operation leases until the disconnected process has exited.
            if timeout(Duration::from_millis(300), child.wait())
                .await
                .is_err()
            {
                log(&logs, "Plugin ignored EOF, stopping process tree");
                codex::stop(&mut child).await;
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
        self.resource_owners
            .lock()
            .unwrap()
            .retain(|_, owner| owner != id);
        let old = self.entries.lock().unwrap().remove(id);
        if let Some(entry) = old {
            self.cache.invalidate();
            if let Some(runtime) = entry.runtime {
                runtime.stop().await;
            }
            entry.logs
        } else {
            Default::default()
        }
    }
    fn cache_path(&self, id: &str) -> PathBuf {
        self.path
            .with_file_name("plugin-cache")
            .join(format!("{id}.json"))
    }
    fn restore_cache(&self, info: &mut PluginInfo, m: &Manifest, key: &CacheKey) -> Result<()> {
        let cached: CachedDescription =
            serde_json::from_slice(&fs::read(self.cache_path(&info.id))?)?;
        ensure!(
            &cached.key == key && cached.description.healthy,
            "Stale plugin discovery"
        );
        Self::apply_description(info, m, cached.description)?;
        info.doctor.clear();
        info.status = PluginStatus::Idle;
        Ok(())
    }
    pub(crate) fn cloud_image_enabled(&self) -> bool {
        self.entries
            .lock()
            .unwrap()
            .get("cloud-image")
            .is_some_and(|e| e.info.enabled && e.info.supported)
    }

    // The registry and PluginInfo retain the original config. Only RPCs get the keys.
    fn rpc_config(&self, info: &PluginInfo) -> Value {
        let mut config = info.config.clone();
        if info.id == "cloud-image" {
            let settings = settings::Settings::new(self.path.parent().unwrap().into());
            let overrides = self.cloud_overrides.lock().unwrap().clone();
            for (name, url_key, default_url, google) in [
                (
                    "googleApiKey",
                    "googleBaseUrl",
                    "https://generativelanguage.googleapis.com",
                    true,
                ),
                (
                    "openaiApiKey",
                    "openaiBaseUrl",
                    "https://api.openai.com",
                    false,
                ),
            ] {
                if overrides[name].is_string() {
                    config[name] = overrides[name].clone();
                }
                let custom_host = config[url_key].as_str().is_some_and(|u| {
                    let u = u.trim().trim_end_matches('/');
                    !u.is_empty() && !u.eq_ignore_ascii_case(default_url)
                });
                if !custom_host && config[name].as_str().is_none_or(|s| s.trim().is_empty()) {
                    if let Ok(Some(key)) = settings.key(google) {
                        config[name] = Value::String(key);
                    }
                }
            }
        }
        config
    }

    fn cloud_cache_config(mut config: Value) -> Value {
        for name in ["googleApiKey", "openaiApiKey"] {
            config[name] = json!(config[name].as_str().is_some_and(|s| !s.trim().is_empty()));
        }
        config
    }

    async fn describe(
        &self,
        runtime: &Arc<Runtime>,
        info: &mut PluginInfo,
        m: &Manifest,
    ) -> Result<()> {
        let config = self.rpc_config(info);
        let mut description = timeout(
            Duration::from_secs(20),
            runtime.call(
                "plugin.describe",
                json!({"config":config,"hostPlatform":current_platform()}),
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
                    !generator.is_empty() && !generator.contains([':', '/', '\\']),
                    "Invalid generatorId"
                );
                spec["pluginId"] = json!(info.id);
                spec["modelId"] = json!(format!("{}:{generator}", info.id));
                spec["generatorId"] = json!(generator);
            }
        }
        let desc: Description = serde_json::from_value(description)?;
        // A refreshed description still belongs to the executable and manifest
        // used at spawn, even if either was replaced while the process ran.
        let cache = runtime.cache_key.and_then(|mut key| {
            if runtime.cloud_image {
                // Keys may have changed since spawn, including during a live diagnosis.
                key.config_hash =
                    Sha256::digest(serde_json::to_vec(&Self::cloud_cache_config(config)).ok()?)
                        .into();
            }
            serde_json::to_vec(&CachedDescription {
                key,
                description: &desc,
            })
            .ok()
        });
        Self::apply_description(info, m, desc)?;
        runtime.activity.lock().unwrap().last_activity = Instant::now();
        if let Some(bytes) = cache {
            let path = self.cache_path(&info.id);
            if let Err(e) = fs::create_dir_all(path.parent().unwrap())
                .map_err(anyhow::Error::from)
                .and_then(|_| store::atomic(&path, &bytes))
            {
                log(
                    &runtime.rpc.logs,
                    format!("Cannot cache plugin discovery: {e}"),
                );
            }
        }
        Ok(())
    }
    fn apply_description(info: &mut PluginInfo, m: &Manifest, desc: Description) -> Result<()> {
        let mut ids = std::collections::HashSet::new();
        for id in desc.actions.iter().map(|a| &a.id) {
            ensure!(
                !id.is_empty() && !id.contains(['/', '\\']) && ids.insert(id),
                "Invalid or duplicate action ID"
            );
        }
        ids.clear();
        for g in &desc.generators {
            ensure!(
                !g.generator_id.is_empty()
                    && !g.generator_id.contains([':', '/', '\\'])
                    && g.plugin_id == info.id
                    && g.model_id == format!("{}:{}", info.id, g.generator_id),
                "Invalid generator identity"
            );
            ensure!(ids.insert(&g.generator_id), "Duplicate generator ID");
        }
        let panels = panel_specs(&info.id, desc.panels.as_deref().unwrap_or(&m.panels))?;
        for a in &m.card_actions {
            if let Some(id) = &a.panel_id {
                ensure!(
                    panels.iter().any(|p| &p.panel_id == id),
                    "Unknown card action panel"
                );
            }
        }
        info.resource_group = desc.resource_group.or(info.resource_group.take());
        info.idle_timeout_secs = desc.idle_timeout_secs.or(info.idle_timeout_secs);
        info.panels = panels;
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
    async fn activate(&self, r: Registration, startup: bool) -> PluginInfo {
        let logs = self.detach(&r.id).await;
        let reload_seq = {
            let mut seqs = self.reload_seqs.lock().unwrap();
            let seq = seqs.entry(r.id.clone()).or_default();
            *seq += 1;
            *seq
        };
        let mut info = PluginInfo {
            reload_seq,
            id: r.id.clone(),
            path: r.path.clone(),
            enabled: r.enabled,
            config: r.config.clone(),
            name: r.id.clone(),
            ..Default::default()
        };
        let mut ui_only = false;
        let result: Result<()> = async {
            let dir = Path::new(&r.path);
            let m = Manifest::read(dir)?;
            ensure!(m.id == r.id, "Manifest id changed");
            ui_only = m.backend.kind == "ui-only";
            info.card_renderers = m.card_renderers.clone();
            info.slash_commands = m.slash_commands.clone();
            info.composer_controls = m.composer_controls.clone();
            info.hooks = m.hooks.clone();
            info.activation = m.activation;
            info.card_actions = m.card_actions.clone();
            info.themes = m.themes.clone();
            info.resource_group = m.resource_group.clone();
            info.idle_timeout_secs = m.idle_timeout_secs;
            info.panels = panel_specs(&m.id, &m.panels)?;
            info.widgets = widget_specs(&m.id, &m.widgets)?;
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
            if ui_only {
                info.status = PluginStatus::Running;
                info.healthy = true;
                info.doctor = vec![PluginDoctorCheck {
                    name: "ui-only".into(),
                    ok: true,
                    detail: "패널 전용 플러그인".into(),
                }];
                return Ok(());
            }
            let cache_key = if info.id == "cloud-image" {
                m.cache_key(&info, &Self::cloud_cache_config(self.rpc_config(&info)))
            } else {
                m.cache_key(&info, &info.config)
            };
            if startup
                && cache_key.is_some_and(|key| self.restore_cache(&mut info, &m, &key).is_ok())
            {
                return Ok(());
            }
            let runtime = {
                let mut entries = self.entries.lock().unwrap();
                let runtime = self.spawn(&m, dir, logs.clone(), cache_key)?;
                entries.insert(
                    r.id.clone(),
                    Entry {
                        ui_only,
                        info: info.clone(),
                        logs: logs.clone(),
                        runtime: Some(runtime.clone()),
                    },
                );
                runtime
            };
            self.describe(&runtime, &mut info, &m).await?;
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
                ui_only,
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
        if info.status == PluginStatus::Running && info.idle_timeout_secs.unwrap_or_default() > 0 {
            self.start_watcher();
        }
        self.changed();
        info
    }
    pub async fn start_all(&self) {
        match self.registry() {
            Ok(items) => {
                let mut tasks = tokio::task::JoinSet::new();
                for r in items {
                    let manager = self.clone();
                    tasks.spawn(async move {
                        // Reload under the plugin lock to avoid resurrecting a removed registration.
                        if let Err(e) = manager.update(&r.id, None, None, true).await {
                            eprintln!("Plugin startup: {e}");
                        }
                    });
                }
                while let Some(result) = tasks.join_next().await {
                    result.expect("plugin startup");
                }
            }
            Err(e) => eprintln!("Cannot read plugins.json: {e}"),
        }
    }
    pub async fn install(&self, path: &Path) -> Result<PluginInfo> {
        let dir = normalize_plugin_dir(path)?;
        let manifest = Manifest::read(&dir)?;
        let _lock = gate(&self.plugin_locks, &manifest.id).lock_owned().await;
        let r = {
            let _registry = self.registry_lock.lock().unwrap();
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
            r
        };
        Ok(self.activate(r, false).await)
    }
    pub async fn remove(&self, id: &str) -> Result<()> {
        let _lock = gate(&self.plugin_locks, id).lock_owned().await;
        {
            let _registry = self.registry_lock.lock().unwrap();
            let mut items = self.registry()?;
            let n = items.len();
            items.retain(|r| r.id != id);
            ensure!(items.len() != n, "Unknown plugin");
            self.save(&items)?;
        }
        self.detach(id).await;
        if id == "cloud-image" {
            *self.cloud_overrides.lock().unwrap() = Value::Null;
        }
        self.changed();
        Ok(())
    }
    async fn update(
        &self,
        id: &str,
        enabled: Option<bool>,
        config: Option<Value>,
        startup: bool,
    ) -> Result<PluginInfo> {
        let _lock = gate(&self.plugin_locks, id).lock_owned().await;
        let item = {
            let _registry = self.registry_lock.lock().unwrap();
            let mut items = self.registry()?;
            let item = items
                .iter_mut()
                .find(|r| r.id == id)
                .context("Unknown plugin")?;
            let persist = enabled.is_some() || config.is_some();
            if let Some(v) = enabled {
                item.enabled = v;
            }
            let mut overrides = None;
            if let Some(mut v) = config {
                let fields = v.as_object_mut().context("Expected config object")?;
                if id == "cloud-image" {
                    // Explicit overrides live only for this manager's lifetime.
                    overrides = Some(json!({
                        "googleApiKey": fields.remove("googleApiKey"),
                        "openaiApiKey": fields.remove("openaiApiKey"),
                    }));
                }
                item.config = v;
            }
            let item = item.clone();
            if persist {
                self.save(&items)?;
            }
            if let Some(keys) = overrides {
                *self.cloud_overrides.lock().unwrap() = keys;
            }
            item
        };
        Ok(self.activate(item, startup).await)
    }
    pub async fn set_enabled(&self, id: &str, enabled: bool) -> Result<PluginInfo> {
        self.update(id, Some(enabled), None, false).await
    }
    pub async fn reload(&self, id: &str) -> Result<PluginInfo> {
        self.update(id, None, None, false).await
    }
    pub async fn diagnose(&self, id: &str) -> Result<PluginInfo> {
        let lock = gate(&self.plugin_locks, id).lock_owned().await;
        if let Ok((runtime, info)) = self.running(id) {
            return self.refresh_description(&runtime, info).await;
        }
        // Reload takes the same lifecycle lock. UI-only entries have no runtime.
        drop(lock);
        self.reload(id).await
    }
    async fn refresh_description(
        &self,
        runtime: &Arc<Runtime>,
        mut info: PluginInfo,
    ) -> Result<PluginInfo> {
        let m = Manifest::read(Path::new(&info.path))?;
        ensure!(m.id == info.id, "Manifest id changed");
        info.settings_schema = m.settings_schema.clone();
        info.resource_group = m.resource_group.clone();
        info.idle_timeout_secs = m.idle_timeout_secs;
        self.describe(runtime, &mut info, &m).await?;
        {
            let mut entries = self.entries.lock().unwrap();
            let entry = entries
                .get_mut(&info.id)
                .filter(|e| {
                    e.info.status == PluginStatus::Running
                        && e.runtime
                            .as_ref()
                            .is_some_and(|rt| Arc::ptr_eq(rt, runtime))
                })
                .context("Plugin changed during refresh")?;
            entry.info = info.clone();
        }
        self.changed();
        Ok(info)
    }
    pub async fn update_config(&self, id: &str, config: Value) -> Result<PluginInfo> {
        self.update(id, None, Some(config), false).await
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
    fn start_watcher(&self) {
        let mut watcher = self.watcher.lock().unwrap();
        if watcher.is_some() {
            return;
        }
        let entries = Arc::downgrade(&self.entries);
        let locks = self.plugin_locks.clone();
        let owners = self.resource_owners.clone();
        let change = self.change.clone();
        *watcher = Some(tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let Some(entries) = entries.upgrade() else {
                    break;
                };
                let ids: Vec<_> = entries.lock().unwrap().keys().cloned().collect();
                for id in ids {
                    let Ok(_lock) = gate(&locks, &id).try_lock_owned() else {
                        continue;
                    };
                    let candidate = {
                        let map = entries.lock().unwrap();
                        let Some(e) = map.get(&id) else { continue };
                        let Some(secs) = e.info.idle_timeout_secs.filter(|s| *s > 0) else {
                            continue;
                        };
                        if e.info.status != PluginStatus::Running || !e.info.healthy {
                            continue;
                        }
                        let Some(runtime) = &e.runtime else { continue };
                        let a = runtime.activity.lock().unwrap();
                        if a.active != 0 || a.last_activity.elapsed() < Duration::from_secs(secs) {
                            continue;
                        }
                        (runtime.clone(), e.logs.clone())
                    };
                    let (runtime, logs) = candidate;
                    runtime.unload(&logs, 2).await;
                    runtime.stop().await;
                    owners.lock().unwrap().retain(|_, owner| owner != &id);
                    let snapshot = {
                        let mut map = entries.lock().unwrap();
                        let e = map.get_mut(&id).unwrap();
                        e.runtime = None;
                        if e.info.status != PluginStatus::Running {
                            continue;
                        }
                        e.info.status = PluginStatus::Idle;
                        map.values().map(|e| e.info.clone()).collect()
                    };
                    change(snapshot);
                }
            }
        }));
    }
    // Reserve the job before releasing the lifecycle lock so the reaper cannot race dispatch.
    async fn ensure_running(&self, id: &str) -> Result<(Job, PluginInfo)> {
        let _lock = gate(&self.plugin_locks, id).lock_owned().await;
        let idle = self
            .entries
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|e| e.info.status == PluginStatus::Idle);
        if idle {
            let r = self
                .registry()?
                .into_iter()
                .find(|r| r.id == id)
                .context("Unknown plugin")?;
            self.activate(r, false).await;
        }
        let (runtime, info) = self.running(id)?;
        runtime.activity.lock().unwrap().active += 1;
        Ok((Job(runtime), info))
    }
    async fn acquire_group(
        &self,
        id: &str,
        group: &str,
        job: &Job,
        execution: Option<&Execution>,
    ) -> Result<GroupGuard> {
        // Keep generations in one group serialized through completion, including handoff.
        let lock = gate(&self.groups, group).lock_owned();
        let guard = if let Some(exec) = execution {
            use ExecutionState::*;
            {
                let mut state = exec.state.lock().unwrap();
                ensure!(matches!(*state, Starting), "Job cancelled");
                *state = Queued;
            }
            let guard = tokio::select! {
                _ = exec.cancelled.notified() => anyhow::bail!("Job cancelled"),
                guard = lock => guard,
            };
            let mut state = exec.state.lock().unwrap();
            ensure!(matches!(*state, Queued), "Job cancelled");
            *state = Starting;
            guard
        } else {
            lock.await
        };
        ensure!(
            self.entries
                .lock()
                .unwrap()
                .get(id)
                .and_then(|e| e.runtime.as_ref())
                .is_some_and(|r| Arc::ptr_eq(r, &job.0)),
            "Plugin stopped"
        );
        let gpu = if group == "gpu-vram" {
            self.gpu.lock().unwrap().clone()
        } else {
            None
        };
        if let Some(cb) = &gpu {
            cb(GpuBusyEvent {
                busy: true,
                resource_group: group.into(),
                owner_plugin_id: Some(id.into()),
            })
        }
        let guard = GroupGuard { _lock: guard, gpu };
        let previous = self.resource_owners.lock().unwrap().get(group).cloned();
        if let Some(other) = previous.filter(|owner| owner != id) {
            let _lock = gate(&self.plugin_locks, &other).lock_owned().await;
            let target = self
                .entries
                .lock()
                .unwrap()
                .get(&other)
                .and_then(|e| Some((e.runtime.clone()?, e.logs.clone())));
            if let Some((runtime, logs)) = target {
                runtime.unload(&logs, 5).await;
            }
        }
        self.resource_owners
            .lock()
            .unwrap()
            .insert(group.into(), id.into());
        Ok(guard)
    }
    pub(crate) async fn wake_for_options(&self, operation: &str) -> Result<()> {
        if let Some((id, _)) = operation.split_once([':', '.']) {
            if self.discovery().contracts.contains_key(operation)
                && self
                    .entries
                    .lock()
                    .unwrap()
                    .get(id)
                    .is_some_and(|entry| entry.info.status == PluginStatus::Idle)
            {
                self.ensure_running(id).await?;
            }
        }
        Ok(())
    }

    pub async fn run_action(
        &self,
        id: &str,
        action: &str,
        params: Value,
        space_dir: Option<String>,
    ) -> Result<Value> {
        self.run_checked_action(id, action, params, space_dir, |_| true)
            .await?
            .context("Action denied")
    }

    // None indicates a policy denial. Check again after waking so a stale
    // discovery snapshot cannot authorize a changed backend operation.
    pub(crate) async fn run_checked_action(
        &self,
        id: &str,
        action: &str,
        params: Value,
        space_dir: Option<String>,
        permits: impl Fn(Option<&PluginActionSpec>) -> bool,
    ) -> Result<Option<Value>> {
        {
            let entries = self.entries.lock().unwrap();
            let spec = entries
                .get(id)
                .and_then(|e| e.info.actions.iter().find(|a| a.id == action));
            if !permits(spec) {
                return Ok(None);
            }
        }
        let (job, info) = self.ensure_running(id).await?;
        let spec = info.actions.iter().find(|a| a.id == action);
        if !permits(spec) {
            return Ok(None);
        }
        let spec = spec.context("Unknown plugin action")?;
        let group = spec.resource_group.clone();
        let manager = self.clone();
        let id = id.to_owned();
        let action = action.to_owned();
        tokio::spawn(async move {
            let _guard = match group {
                Some(group) => Some(manager.acquire_group(&id, &group, &job, None).await?),
                None => None,
            };
            let args =
                json!({"action":action,"params":params,"spaceDir":space_dir,"config":info.config});
            let result = job.0.call("plugin.action", args, None).await?;
            drop(_guard);
            if result.get("refreshDescribe").and_then(Value::as_bool) == Some(true) {
                manager.refresh_description(&job.0, info).await?;
            }
            if let Some(dir) = space_dir {
                manager.record_usage(&dir, &format!("{id}.{action}"));
            }
            Ok(Some(result))
        })
        .await?
    }
    pub async fn generate(
        &self,
        id: &str,
        generator: &str,
        req: PluginGenerateRequest,
        ctx: ProgressContext,
    ) -> Result<PluginGenerateResponse> {
        let key = (id.to_owned(), req.job_id.clone());
        let exec = Arc::new(Execution {
            plugin_id: id.into(),
            job_id: req.job_id.clone(),
            run_id: ctx.run_id.clone(),
            state: Mutex::new(ExecutionState::Starting),
            cancelled: Default::default(),
            host: tokio::runtime::Handle::current(),
        });
        {
            let mut jobs = self.executions.lock().unwrap();
            ensure!(!jobs.contains_key(&key), "Job already active");
            jobs.insert(key.clone(), exec.clone());
        }
        let _cancel = CancelOnDrop(exec.clone());
        let (tx, rx) = oneshot::channel();
        let manager = self.clone();
        let generator = generator.to_owned();
        tokio::spawn(async move {
            use ExecutionState::*;
            let mut result = manager.execute(&exec, &generator, req, ctx).await;
            {
                let mut state = exec.state.lock().unwrap();
                *state = if matches!(*state, Cancelling | Cancelled) {
                    result = Err(anyhow!("Job cancelled"));
                    Cancelled
                } else if result.is_ok() {
                    Completed
                } else {
                    Failed
                };
            }
            manager.executions.lock().unwrap().remove(&key);
            let _ = tx.send(result);
        });
        rx.await.context("Plugin execution stopped")?
    }
    async fn execute(
        &self,
        exec: &Arc<Execution>,
        generator: &str,
        req: PluginGenerateRequest,
        ctx: ProgressContext,
    ) -> Result<PluginGenerateResponse> {
        let id = &exec.plugin_id;
        ensure!(
            matches!(*exec.state.lock().unwrap(), ExecutionState::Starting),
            "Job cancelled"
        );
        let (job, info) = self.ensure_running(id).await?;
        let spec = info
            .generators
            .iter()
            .find(|g| g.available && g.generator_id == generator)
            .context("Unknown plugin generator")?;
        // An idle plugin may return a changed description when it wakes.
        ensure!(
            !spec.cloud || store::local_only(&ctx.space_dir) == Some(false),
            "Cloud models are unavailable in local-only Spaces."
        );
        let _group = match spec
            .resource_group
            .as_deref()
            .or(info.resource_group.as_deref())
        {
            Some(group) => Some(self.acquire_group(id, group, &job, Some(exec)).await?),
            None => None,
        };
        let mut params = serde_json::to_value(&req)?;
        params["generatorId"] = json!(generator);
        params["config"] = self.rpc_config(&info);
        Ok(serde_json::from_value(
            job.0
                .call(
                    "plugin.generate",
                    params,
                    Some(Dispatch::Generate(exec.clone(), ctx)),
                )
                .await?,
        )?)
    }
    #[cfg(test)]
    pub(crate) fn has_job_in_state(&self, id: &str, job: &str, expected: &str) -> bool {
        self.executions
            .lock()
            .unwrap()
            .get(&(id.into(), job.into()))
            .is_some_and(|e| {
                matches!(
                    (&*e.state.lock().unwrap(), expected),
                    (ExecutionState::Queued, "queued") | (ExecutionState::Starting, "starting")
                )
            })
    }
    pub async fn cancel_job(&self, id: &str, job: &str) -> Result<bool> {
        let exec = self
            .executions
            .lock()
            .unwrap()
            .get(&(id.into(), job.into()))
            .cloned();
        let Some(exec) = exec else { return Ok(false) };
        match exec.cancel() {
            Some(task) => task.await?,
            None => Ok(true),
        }
    }
    // Mark queued jobs before signalling workers that could free their group.
    // The synchronous Backend entry point may run outside a Tokio runtime.
    pub(crate) fn request_run_cancel(&self, run_id: &str) -> Vec<Cancellation> {
        let jobs = self.executions.lock().unwrap();
        let mut active = Vec::new();
        for exec in jobs
            .values()
            .filter(|e| e.run_id.as_deref() == Some(run_id))
        {
            if matches!(*exec.state.lock().unwrap(), ExecutionState::Running(_)) {
                active.push(exec);
            } else {
                exec.cancel();
            }
        }
        active.into_iter().filter_map(|e| e.cancel()).collect()
    }
    pub async fn cancel_run(&self, run_id: &str) {
        for task in self.request_run_cancel(run_id) {
            let _ = task.await;
        }
    }
    pub fn prompt_guide(&self, id: &str, key: Option<&str>) -> Option<PromptGuideSpec> {
        let (_, _, g) = self.find_generator(id)?;
        key.and_then(|v| {
            g.params_schema
                .iter()
                .find_map(|f| option_guide(&g, f, v))
                .or_else(|| g.prompt_guides.get(v))
        })
        .cloned()
        .or(g.prompt_guide)
    }
    pub fn resolve_prompt_guide(
        &self,
        id: &str,
        params: Option<&Value>,
    ) -> Option<PromptGuideSpec> {
        let (_, _, g) = self.find_generator(id)?;
        for f in &g.params_schema {
            if let Some(v) = params
                .and_then(|p| p.get(&f.key))
                .or(f.default_value.as_ref())
                .and_then(Value::as_str)
            {
                if let Some(guide) = option_guide(&g, f, v).or_else(|| g.prompt_guides.get(v)) {
                    return Some(guide.clone());
                }
            }
        }
        params
            .and_then(Value::as_object)
            .and_then(|p| {
                p.values()
                    .filter_map(Value::as_str)
                    .find_map(|v| g.prompt_guides.get(v))
            })
            .cloned()
            .or(g.prompt_guide)
    }
    pub fn find_generator(&self, model: &str) -> Option<(String, String, PluginGeneratorSpec)> {
        let (id, generator) = model.split_once(':')?;
        let info = self
            .info(id)
            .filter(|p| matches!(p.status, PluginStatus::Running | PluginStatus::Idle))?;
        let spec = info
            .generators
            .into_iter()
            .find(|g| g.available && g.generator_id == generator)?;
        Some((id.into(), generator.into(), spec))
    }
    pub fn prompt_summary(&self) -> Option<String> {
        self.prompt_summary_for_space("")
    }
    pub fn prompt_summary_for_space(&self, space_dir: &str) -> Option<String> {
        self.thread_summary(space_dir, &mut None)
    }
    pub(crate) fn thread_summary(
        &self,
        space_dir: &str,
        cached: &mut Option<PromptSummary>,
    ) -> Option<String> {
        self.thread_summary_for_policy(
            space_dir,
            cached,
            store::local_only(space_dir).unwrap_or(false),
        )
    }
    pub(crate) fn thread_summary_for_policy(
        &self,
        space_dir: &str,
        cached: &mut Option<PromptSummary>,
        local_only: bool,
    ) -> Option<String> {
        let discovery = self.discovery_for_policy(local_only);
        if let Some(last) = cached {
            if last.ids == discovery.ids && last.panel_ids == discovery.panel_ids {
                return last.text.clone();
            }
        }
        let text = self.format_summary(space_dir, &discovery);
        *cached = Some(PromptSummary {
            ids: discovery.ids.clone(),
            panel_ids: discovery.panel_ids.clone(),
            text: text.clone(),
        });
        text
    }
    fn format_summary(&self, space_dir: &str, discovery: &Discovery) -> Option<String> {
        let ids = &discovery.ids;
        let panels = &discovery.panel_ids;
        let panel_summary = (!panels.is_empty()).then(|| {
            let shown = panels.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
            let more = match panels.len().saturating_sub(6) {
                0 => String::new(),
                n => format!(" (+{n} more)"),
            };
            format!("Panels: {shown}{more}. GET /tools/panel:<pluginId> for document, controls, snapshot and diagnostics contracts.")
        });
        if ids.is_empty() {
            return panel_summary.map(|s| s + " List: GET /tools.");
        }
        let usage = self.usage.lock().unwrap();
        let mut recent = Vec::new();
        if let Some(history) = usage.timestamps.get(space_dir) {
            for id in ids {
                if let Some(time) = history.get(id) {
                    let order = usage.order.get(space_dir).and_then(|o| o.get(id));
                    recent.push((std::cmp::Reverse((time, order)), id.as_str()));
                }
            }
        }
        recent.sort_by_key(|r| r.0);
        let shown: Vec<_> = if recent.is_empty() {
            ids.iter().take(6).map(String::as_str).collect()
        } else {
            recent.iter().take(3).map(|r| r.1).collect()
        };
        let remaining = ids.len() - shown.len();
        let more = if remaining > 0 {
            format!(" (+{remaining} more)")
        } else {
            String::new()
        };
        let mut summary = format!("Tools: {}{more}. GET /tools/<id> (options: GET /tools/<id>/options/<field>?q=); list: GET /tools.",shown.join(", "));
        if let Some(panels) = panel_summary {
            summary = format!("{summary} {panels}");
        }
        Some(summary)
    }
    pub async fn stop_all(&self) {
        if let Some(watcher) = self.watcher.lock().unwrap().take() {
            watcher.abort();
        }
        self.resource_owners.lock().unwrap().clear();
        let mut tasks = tokio::task::JoinSet::new();
        let ids: Vec<_> = self.plugin_locks.lock().unwrap().keys().cloned().collect();
        for id in ids {
            let manager = self.clone();
            tasks.spawn(async move {
                let _lock = gate(&manager.plugin_locks, &id).lock_owned().await;
                let runtime = {
                    let mut entries = manager.entries.lock().unwrap();
                    let Some(entry) = entries.get_mut(&id) else {
                        return;
                    };
                    if entry.info.status == PluginStatus::Idle || entry.runtime.is_some() {
                        entry.info.status = PluginStatus::Stopped;
                        entry.info.healthy = false;
                    }
                    entry.runtime.take()
                };
                if let Some(runtime) = runtime {
                    runtime.stop().await;
                }
            });
        }
        while let Some(result) = tasks.join_next().await {
            result.expect("plugin shutdown");
        }
        self.changed();
    }
}

#[test]
fn rpc_routes_plugin_and_job_events() {
    let rpc = Rpc::default();
    rpc.jobs.lock().unwrap().insert(
        "job".into(),
        ProgressContext {
            space_dir: "space".into(),
            run_id: Some("run".into()),
            pending_id: Some("card".into()),
        },
    );
    let (tx, rx) = std::sync::mpsc::channel();
    let progress: Progress = Arc::new(move |event| tx.send(event).unwrap());
    for (job, stage) in [
        ("", "recipes_changed"),
        ("", ""),
        ("unknown", "work"),
        ("job", "work"),
    ] {
        let params = json!({
            "stage":stage,"jobId":job,"pluginId":"fake",
            "spaceDir":"fake","runId":"fake","pendingId":"fake"
        });
        rpc.receive(
            json!({"method":"plugin.progress","params":params}),
            "plugin",
            &progress,
        );
    }
    let global = rx.try_recv().unwrap();
    assert_eq!(global.plugin_id, "plugin");
    assert!(global.job_id.is_empty() && global.space_dir.is_empty());
    assert!(global.run_id.is_none() && global.pending_id.is_none());
    let job = rx.try_recv().unwrap();
    assert_eq!(job.job_id, "job");
    assert_eq!(job.space_dir, "space");
    assert_eq!(job.run_id.as_deref(), Some("run"));
    assert_eq!(job.pending_id.as_deref(), Some("card"));
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn plugin_commit_notifications() {
    let root = tempfile::tempdir().unwrap();
    let store = store::Store::new(Arc::new(|_| {}));
    let dir = store
        .open(&root.path().join("space"), Some("Space".into()))
        .unwrap()
        .space_dir;
    let app = bridge::Backend::start(
        store,
        settings::Settings::new(root.path().into()),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    let rpc = Rpc {
        commit: app.plugins.commit.clone(),
        ..Default::default()
    };
    let progress: Progress = Arc::new(|_| {});
    let notify = |params: Value| {
        rpc.receive(
            json!({"jsonrpc":"2.0","method":"plugin.commit","params":params}),
            "test-plugin",
            &progress,
        )
    };
    let paths: Vec<_> = (0..3)
        .map(|i| {
            let path = root.path().join(format!("{i}.png"));
            image::RgbaImage::new(4, 2).save(&path).unwrap();
            path
        })
        .collect();
    notify(json!({"path":paths[0],"spaceDir":"","prompt":"scene","stage":"draft"}));
    timeout(Duration::from_secs(5), async {
        while app.store.board(&dir).unwrap().artifacts.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        app.store
            .open(&root.path().join("other"), Some("Other".into()))
            .unwrap();
        notify(json!({"paths":paths[1..],"spaceDir":dir,"removeSource":true,"metadata":{"tag":1}}));
        while paths[2].exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(paths[0].exists() && !paths[1].exists());
    let arts = app.store.board(&dir).unwrap().artifacts;
    assert_eq!(arts.len(), 3);
    let recipe = arts[0].recipe.as_ref().unwrap();
    assert_eq!(recipe.plugin_id.as_deref(), Some("test-plugin"));
    assert_eq!(recipe.created_by, "user");
    assert_eq!(recipe.prompt.as_deref(), Some("scene"));
    assert_eq!(arts[2].x, arts[1].x + arts[1].w + 24.);
    assert_eq!(arts[2].y, arts[1].y);
    for (i, a) in arts[1..].iter().enumerate() {
        assert_eq!(
            a.recipe.as_ref().unwrap().metadata,
            Some(json!({"tag":1,"batchIndex":i,"batchCount":2}))
        );
    }
    fs::write(&paths[0], b"bad").unwrap();
    notify(json!({"path":paths[0],"removeSource":true}));
    timeout(Duration::from_secs(5), async {
        while rpc.logs.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(paths[0].exists());
}
