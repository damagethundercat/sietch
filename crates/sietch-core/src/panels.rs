use crate::{
    bridge::{Backend, Target},
    store::{atomic, id, is_linked_dir},
    *,
};
use anyhow::{ensure, Result};
use axum::{
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Path as Route, Query, State},
    http::{HeaderMap, StatusCode as Code},
    response::Response,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, SystemTime},
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    sync::oneshot,
};
type App = Arc<Backend>;

fn sdk_asset(mime: &'static str, body: &'static str) -> impl axum::response::IntoResponse {
    (
        [("Content-Type", mime), ("Cache-Control", "no-store")],
        body,
    )
}

pub async fn sdk_js() -> impl axum::response::IntoResponse {
    sdk_asset(
        "application/javascript; charset=utf-8",
        include_str!("../assets/sietch-panel.js"),
    )
}

pub async fn sdk_css() -> impl axum::response::IntoResponse {
    sdk_asset(
        "text/css; charset=utf-8",
        include_str!("../assets/sietch-panel.css"),
    )
}

type Key = (String, String, String);
type Callback<T> = Arc<dyn Fn(T) + Send + Sync>;
type WatchMap = HashMap<(String, String), (SystemTime, u64, String)>;
#[derive(Default)]
pub struct Panels {
    pub open_request: OnceLock<Callback<PanelOpenRequestEvent>>,
    pub changed: OnceLock<Callback<PluginDocChangedEvent>>,
    pub request: OnceLock<Callback<PanelSnapshotRequestEvent>>,
    storage: Mutex<()>,
    docs: Mutex<HashMap<String, WatchMap>>,
    diagnostics: Mutex<HashMap<Key, PanelDiagnosticsReport>>,
    snapshots: Mutex<HashMap<Key, Value>>,
    pending: Mutex<HashMap<String, (Key, oneshot::Sender<()>)>>,
}
fn valid(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
fn directory(path: &Path, create: bool) -> Result<()> {
    if create {
        fs::create_dir_all(path)?;
    }
    ensure!(!is_linked_dir(path)? && path.is_dir(), "Unsafe directory");
    Ok(())
}
fn doc_file(space: &str, plugin: &str, path: &str, create: bool) -> Result<PathBuf> {
    ensure!(
        valid(plugin) && plugins::safe_asset(path),
        "Invalid document path"
    );
    let mut file = Path::new(space).join("docs");
    for part in std::iter::once(plugin).chain(path.split('/')) {
        directory(&file, create)?;
        file.push(part);
    }
    if let Ok(meta) = file.symlink_metadata() {
        ensure!(meta.is_file() && !meta.is_symlink(), "Unsafe document")
    }
    Ok(file)
}
fn revision(content: &str) -> String {
    format!(
        "{:016x}",
        content
            .bytes()
            .fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b))
                .wrapping_mul(0x100000001b3))
    )
}
fn snapshot(plugin: &str, path: &str, file: &Path) -> Result<PluginDocSnapshot> {
    let content = fs::read_to_string(file)?;
    Ok(PluginDocSnapshot {
        plugin_id: plugin.into(),
        path: path.into(),
        revision: revision(&content),
        content,
        modified_at: chrono::DateTime::<chrono::Utc>::from(file.metadata()?.modified()?)
            .to_rfc3339(),
    })
}
fn enumerate(dir: &Path, prefix: &str, out: &mut Vec<String>) -> Result<()> {
    directory(dir, false)?;
    for entry in fs::read_dir(dir)? {
        let e = entry?;
        let Some(name) = e.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !plugins::safe_asset(&name) {
            continue;
        }
        let ty = e.file_type()?;
        if ty.is_file() {
            out.push(format!("{prefix}{name}"))
        } else if ty.is_dir() && !is_linked_dir(&e.path())? {
            enumerate(&e.path(), &format!("{prefix}{name}/"), out)?
        }
    }
    Ok(())
}
fn list(space: &str, plugin: &str) -> Result<Vec<String>> {
    ensure!(valid(plugin), "Invalid plugin");
    let root = Path::new(space).join("docs");
    let mut paths = vec![];
    if root.exists() {
        directory(&root, false)?;
        let dir = root.join(plugin);
        if dir.exists() {
            enumerate(&dir, "", &mut paths)?;
        }
    }
    paths.sort();
    Ok(paths)
}
fn scan(space: &str, old: &WatchMap) -> (WatchMap, Vec<PluginDocChangedEvent>) {
    let mut map = WatchMap::new();
    let mut events = vec![];
    let root = Path::new(space).join("docs");
    if directory(&root, false).is_err() {
        return (map, events);
    }
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let plugin = entry.file_name().to_string_lossy().into_owned();
        for path in list(space, &plugin).unwrap_or_default() {
            let Ok(file) = doc_file(space, &plugin, &path, false) else {
                continue;
            };
            let Ok(m) = file.metadata() else { continue };
            let Ok(time) = m.modified() else { continue };
            let key = (plugin.clone(), path.clone());
            let Ok(content) = fs::read_to_string(file) else {
                continue;
            };
            let state = (time, m.len(), revision(&content));
            if old.get(&key) != Some(&state) {
                events.push(PluginDocChangedEvent {
                    space_dir: space.into(),
                    plugin_id: plugin.clone(),
                    path,
                    revision: state.2.clone(),
                    content,
                });
            }
            map.insert(key, state);
        }
    }
    (map, events)
}
pub(crate) fn watch(app: &App) {
    let weak = Arc::downgrade(app);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let Some(app) = weak.upgrade() else { break };
            if app.panels.docs.lock().unwrap().is_empty() {
                continue;
            }
            let _ = tokio::task::spawn_blocking(move || {
                let mut events = vec![];
                for (space, old) in app.panels.docs.lock().unwrap().iter_mut() {
                    let (next, updates) = scan(space, old);
                    *old = next;
                    events.extend(updates);
                }
                if let Some(cb) = app.panels.changed.get() {
                    for event in events {
                        cb(event)
                    }
                }
            })
            .await;
        }
    });
}
type Storage = HashMap<String, HashMap<String, Value>>;
impl Backend {
    pub fn panel_session(
        &self,
        plugin: &str,
        panel: &str,
    ) -> Result<PluginPanelSessionInfo, String> {
        let url = |route: &str| format!("{}/{route}/{}", self.url, self.ui_nonce);
        Ok(PluginPanelSessionInfo {
            panel_url: self.panel_url(plugin, panel)?,
            media_base_url: url("plugin-media"),
            commit_url: url("plugin-commit"),
            snapshot_url: url("plugin-snapshot"),
        })
    }
    pub fn panel_storage(
        &self,
        space: &str,
        plugin: &str,
        scope: Option<&str>,
        change: Option<(String, Value)>,
    ) -> Result<HashMap<String, Value>> {
        ensure!(valid(plugin), "Invalid plugin");
        let dir = match scope.unwrap_or("space") {
            "global" => self.settings.dir(),
            "space" => {
                self.store.board(space)?;
                Path::new(space)
            }
            _ => anyhow::bail!("Invalid scope"),
        };
        let _guard = self.panels.storage.lock().unwrap();
        let file = dir.join("panel_storage.json");
        let mut all: Storage = match file.symlink_metadata() {
            Ok(m) => {
                ensure!(m.is_file() && !m.is_symlink(), "Unsafe storage");
                serde_json::from_slice(&fs::read(&file)?)?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Default::default(),
            Err(e) => return Err(e.into()),
        };
        if let Some((key, value)) = change {
            let map = all.entry(plugin.into()).or_default();
            if value.is_null() {
                map.remove(&key);
            } else {
                map.insert(key, value);
            }
            fs::create_dir_all(dir)?;
            atomic(&file, &serde_json::to_vec(&all)?)?;
        }
        Ok(all.remove(plugin).unwrap_or_default())
    }
    pub fn watch_space_docs(&self, space: &str) -> Result<()> {
        self.store.board(space)?;
        self.panels
            .docs
            .lock()
            .unwrap()
            .entry(space.into())
            .or_insert_with(|| scan(space, &WatchMap::new()).0);
        Ok(())
    }
    pub fn list_plugin_docs(&self, space: &str, plugin: &str) -> Result<Vec<String>> {
        self.store.board(space)?;
        list(space, plugin)
    }
    pub fn read_plugin_doc(
        &self,
        space: &str,
        plugin: &str,
        path: &str,
    ) -> Result<Option<PluginDocSnapshot>> {
        self.store.board(space)?;
        match doc_file(space, plugin, path, false).and_then(|file| snapshot(plugin, path, &file)) {
            Ok(doc) => Ok(Some(doc)),
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
    pub fn write_plugin_doc(
        &self,
        space: &str,
        plugin: &str,
        path: &str,
        content: &str,
        expected: Option<&str>,
    ) -> Result<PluginDocSnapshot> {
        self.watch_space_docs(space)?;
        let mut watched = self.panels.docs.lock().unwrap();
        let file = doc_file(space, plugin, path, true)?;
        if let Some(expected) = expected {
            ensure!(
                file.exists() && revision(&fs::read_to_string(&file)?) == expected,
                "Revision conflict"
            );
        }
        atomic(&file, content.as_bytes())?;
        let doc = snapshot(plugin, path, &file)?;
        let m = file.metadata()?;
        watched.entry(space.into()).or_default().insert(
            (plugin.into(), path.into()),
            (m.modified()?, m.len(), doc.revision.clone()),
        );
        drop(watched);
        if let Some(cb) = self.panels.changed.get() {
            cb(PluginDocChangedEvent {
                space_dir: space.into(),
                plugin_id: plugin.into(),
                path: path.into(),
                content: doc.content.clone(),
                revision: doc.revision.clone(),
            })
        }
        Ok(doc)
    }
    pub fn report_panel_diagnostics(&self, mut report: PanelDiagnosticsReport) {
        report.updated_at = chrono::Utc::now().to_rfc3339();
        self.panels.diagnostics.lock().unwrap().insert(
            (
                report.space_dir.clone(),
                report.plugin_id.clone(),
                report.panel_id.clone(),
            ),
            report,
        );
    }
}
pub(crate) fn agent_routes() -> Router<App> {
    Router::new()
        .route("/docs/{plugin}", get(doc_list))
        .route("/docs/{plugin}/{*path}", get(doc_read).put(doc_write))
        .route("/panels/{plugin}/{panel}/diagnostics", get(diagnostics))
        .route("/panels/{plugin}/{panel}/snapshot", post(request_snapshot))
}
pub(crate) fn ui_routes() -> Router<App> {
    Router::new()
        .route("/plugin-media/{nonce}/{artifact}", get(media))
        .route(
            "/plugin-commit/{nonce}",
            post(commit).layer(DefaultBodyLimit::max(64 * 1024 * 1024)),
        )
        .route(
            "/plugin-snapshot/{nonce}",
            post(upload).layer(DefaultBodyLimit::max(32 * 1024 * 1024)),
        )
}
fn bad(e: anyhow::Error) -> (Code, String) {
    let s = e.to_string();
    (
        if s == "Revision conflict" {
            Code::CONFLICT
        } else {
            Code::BAD_REQUEST
        },
        s,
    )
}
async fn doc_list(
    State(a): State<App>,
    Route(p): Route<String>,
    axum::Extension(bound): axum::Extension<Target>,
    Query(mut t): Query<Target>,
) -> Result<Json<Vec<String>>, (Code, String)> {
    t.bind(bound);
    a.list_plugin_docs(&t.dir(&a), &p).map(Json).map_err(bad)
}
async fn doc_read(
    State(a): State<App>,
    Route((p, path)): Route<(String, String)>,
    axum::Extension(bound): axum::Extension<Target>,
    Query(mut t): Query<Target>,
) -> Result<Json<Option<PluginDocSnapshot>>, (Code, String)> {
    t.bind(bound);
    a.read_plugin_doc(&t.dir(&a), &p, &path)
        .map(Json)
        .map_err(bad)
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WriteDoc {
    #[serde(flatten)]
    target: Target,
    content: String,
    expected_revision: Option<String>,
}
async fn doc_write(
    State(a): State<App>,
    Route((p, path)): Route<(String, String)>,
    axum::Extension(bound): axum::Extension<Target>,
    Json(mut w): Json<WriteDoc>,
) -> Result<Json<PluginDocSnapshot>, (Code, String)> {
    w.target.authorize_write(&a, bound)?;
    a.write_plugin_doc(
        &w.target.dir(&a),
        &p,
        &path,
        &w.content,
        w.expected_revision.as_deref(),
    )
    .map(Json)
    .map_err(bad)
}
fn range(s: &str, len: u64) -> Option<(u64, u64)> {
    let (a, b) = s.strip_prefix("bytes=")?.split_once('-')?;
    if len == 0 {
        return None;
    }
    if a.is_empty() {
        let suffix = b.parse::<u64>().ok()?;
        return (suffix > 0).then_some((len.saturating_sub(suffix), len - 1));
    }
    let start = a.parse::<u64>().ok()?;
    let end = if b.is_empty() {
        len - 1
    } else {
        b.parse::<u64>().ok()?.min(len - 1)
    };
    (start <= end).then_some((start, end))
}
#[derive(Deserialize)]
struct Space {
    space: String,
}
async fn media(
    State(a): State<App>,
    Route((nonce, artifact)): Route<(String, String)>,
    Query(q): Query<Space>,
    headers: HeaderMap,
) -> Result<Response, Code> {
    let missing = Code::NOT_FOUND;
    if nonce != a.ui_nonce {
        return Err(missing);
    }
    let board = a.store.board(&q.space).map_err(|_| missing)?;
    let item = board
        .artifacts
        .into_iter()
        .find(|v| v.id == artifact)
        .ok_or(missing)?;
    let assets = Path::new(&board.assets_dir);
    let path = Path::new(&item.file_path);
    if is_linked_dir(assets).unwrap_or(true)
        || !path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && !m.is_symlink())
        || path.canonicalize().map_err(|_| missing)?.parent()
            != Some(assets.canonicalize().map_err(|_| missing)?.as_path())
    {
        return Err(missing);
    }
    let mut file = tokio::fs::File::open(path).await.map_err(|_| missing)?;
    let len = file.metadata().await.map_err(|_| missing)?.len();
    let mut response = Response::builder()
        .header("accept-ranges", "bytes")
        .header("cache-control", "no-store")
        .header("x-content-type-options", "nosniff");
    let size = if let Some(r) = headers.get("range") {
        let Some((start, end)) = r
            .to_str()
            .ok()
            .and_then(|s| range(s, len))
            .filter(|_| headers.get_all("range").iter().count() == 1)
        else {
            return Ok(response
                .status(Code::RANGE_NOT_SATISFIABLE)
                .header("content-range", format!("bytes */{len}"))
                .body(Body::empty())
                .unwrap());
        };
        response = response
            .status(Code::PARTIAL_CONTENT)
            .header("content-range", format!("bytes {start}-{end}/{len}"));
        file.seek(std::io::SeekFrom::Start(start))
            .await
            .map_err(|_| missing)?;
        end - start + 1
    } else {
        len
    };
    let stream = tokio_util::io::ReaderStream::new(file.take(size));
    response
        .header("content-type", item.mime_type)
        .header("content-length", size)
        .body(Body::from_stream(stream))
        .map_err(|_| missing)
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    space_dir: String,
    plugin_id: String,
    panel_id: String,
    filename: Option<String>,
    parent_ids: Option<Vec<String>>,
    label: Option<String>,
    summary: Option<String>,
    method: Option<String>,
    stage: Option<ArtifactStage>,
    doc_path: Option<String>,
    doc_revision: Option<String>,
    uniforms: Option<Value>,
    metadata: Option<serde_json::Map<String, Value>>,
    revision: Option<String>,
    request_id: Option<String>,
}
fn meta(a: &App, nonce: &str, h: &HeaderMap) -> Result<Meta, Code> {
    if nonce != a.ui_nonce {
        return Err(Code::NOT_FOUND);
    }
    let raw = h
        .get("x-sietch-meta")
        .and_then(|v| v.to_str().ok())
        .ok_or(Code::BAD_REQUEST)?;
    let encoded = format!("meta={raw}");
    let q: Query<HashMap<String, String>> = Query::try_from_uri(
        &format!("/?{encoded}")
            .parse()
            .map_err(|_| Code::BAD_REQUEST)?,
    )
    .map_err(|_| Code::BAD_REQUEST)?;
    let m: Meta = serde_json::from_str(q.get("meta").ok_or(Code::BAD_REQUEST)?)
        .map_err(|_| Code::BAD_REQUEST)?;
    if !valid(&m.plugin_id)
        || !valid(&m.panel_id)
        || !a
            .plugins
            .info(&m.plugin_id)
            .is_some_and(|i| i.enabled && i.supported)
    {
        return Err(Code::FORBIDDEN);
    }
    Ok(m)
}
async fn commit(
    State(a): State<App>,
    Route(n): Route<String>,
    h: HeaderMap,
    req: axum::extract::Request,
) -> Result<Json<CanvasArtifact>, Code> {
    let m = meta(&a, &n, &h)?;
    use axum::extract::FromRequest;
    let data = Bytes::from_request(req, &a).await.map_err(|e| e.status())?;
    let mime = h
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').next())
        .unwrap_or("");
    if !matches!(
        mime,
        "image/png" | "image/webp" | "image/jpeg" | "video/mp4" | "video/webm"
    ) || store::media(&data).map_err(|_| Code::BAD_REQUEST)?.0 != mime
    {
        return Err(Code::UNSUPPORTED_MEDIA_TYPE);
    }
    let mut metadata = m.metadata.unwrap_or_default();
    metadata.insert("panelId".into(), json!(m.panel_id));
    for (k, v) in [
        ("docPath", m.doc_path.map(Value::String)),
        ("docRevision", m.doc_revision.map(Value::String)),
        ("uniforms", m.uniforms),
    ] {
        if let Some(v) = v {
            metadata.insert(k.into(), v);
        }
    }
    let opt = Import {
        label: m.label,
        parent_ids: m.parent_ids,
        recipe: Some(ArtifactRecipe {
            created_by: "user".into(),
            plugin_id: Some(m.plugin_id),
            method: m.method,
            summary: m.summary,
            stage: m.stage,
            metadata: Some(Value::Object(metadata)),
            ..Default::default()
        }),
        ..Default::default()
    };
    tokio::task::spawn_blocking(move || {
        let board = a.store.board(&m.space_dir)?;
        directory(Path::new(&board.assets_dir), false)?;
        a.store.commit(
            &m.space_dir,
            m.filename.unwrap_or_else(|| "panel.png".into()),
            data.to_vec(),
            opt,
        )
    })
    .await
    .map_err(|_| Code::INTERNAL_SERVER_ERROR)?
    .map(Json)
    .map_err(|_| Code::BAD_REQUEST)
}
async fn diagnostics(
    State(a): State<App>,
    Route((p, panel)): Route<(String, String)>,
    axum::Extension(bound): axum::Extension<Target>,
    Query(mut t): Query<Target>,
) -> Result<Json<PanelDiagnosticsReport>, Code> {
    t.bind(bound);
    a.panels
        .diagnostics
        .lock()
        .unwrap()
        .get(&(t.dir(&a), p, panel))
        .cloned()
        .map(Json)
        .ok_or(Code::NOT_FOUND)
}
async fn upload(
    State(a): State<App>,
    Route(n): Route<String>,
    h: HeaderMap,
    req: axum::extract::Request,
) -> Result<Json<Value>, Code> {
    let m = meta(&a, &n, &h)?;
    use axum::extract::FromRequest;
    let data = Bytes::from_request(req, &a).await.map_err(|e| e.status())?;
    if !data.starts_with(b"\x89PNG\r\n\x1a\n") || store::media(&data).is_err() {
        return Err(Code::BAD_REQUEST);
    }
    let board = a.store.board(&m.space_dir).map_err(|_| Code::BAD_REQUEST)?;
    let dir = Path::new(&board.scratch_dir);
    directory(dir, false).map_err(|_| Code::BAD_REQUEST)?;
    let path = dir.join(format!("panel-{}-{}.png", m.plugin_id, m.panel_id));
    let key = (m.space_dir, m.plugin_id, m.panel_id);
    let mut result = json!({"path":path});
    if let Some(doc) = m.doc_path {
        result["docPath"] = json!(doc)
    }
    if let Some(rev) = m.revision {
        result["revision"] = json!(rev)
    }
    {
        let mut cache = a.panels.snapshots.lock().unwrap();
        atomic(&path, &data).map_err(|_| Code::INTERNAL_SERVER_ERROR)?;
        cache.insert(key.clone(), result.clone());
    }
    if let Some(id) = m.request_id {
        let mut pending = a.panels.pending.lock().unwrap();
        if pending.get(&id).is_some_and(|(k, _)| k == &key) {
            if let Some((_, tx)) = pending.remove(&id) {
                let _ = tx.send(());
            }
        }
    }
    Ok(Json(result))
}
struct Pending<'a>(&'a Panels, String);
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.0.pending.lock().unwrap().remove(&self.1);
    }
}
async fn request_snapshot(
    State(a): State<App>,
    Route((plugin, panel)): Route<(String, String)>,
    axum::Extension(bound): axum::Extension<Target>,
    Json(mut t): Json<Target>,
) -> Result<Json<Value>, Code> {
    t.bind(bound);
    let space = t.dir(&a);
    let key = (space.clone(), plugin.clone(), panel.clone());
    let request_id = id();
    let (tx, rx) = oneshot::channel();
    a.panels
        .pending
        .lock()
        .unwrap()
        .insert(request_id.clone(), (key.clone(), tx));
    let _pending = Pending(&a.panels, request_id.clone());
    if let Some(cb) = a.panels.request.get() {
        cb(PanelSnapshotRequestEvent {
            request_id,
            space_dir: space,
            plugin_id: plugin,
            panel_id: panel,
        });
        let _ = tokio::time::timeout(Duration::from_secs(3), rx).await;
    }
    let mut result = a
        .panels
        .snapshots
        .lock()
        .unwrap()
        .get(&key)
        .cloned()
        .filter(|v| v["path"].as_str().is_some_and(|p| Path::new(p).is_file()))
        .ok_or(Code::GATEWAY_TIMEOUT)?;
    result.as_object_mut().unwrap().remove("revision");
    if let Some(d) = a.panels.diagnostics.lock().unwrap().get(&key) {
        result["diagnostics"] = json!(d)
    }
    Ok(Json(result))
}
#[test]
fn sdk_upload_panel_id_is_independent_of_proxy_prefix() {
    let script = r#"
        const assert = require('node:assert/strict');
        const events = {};
        global.window = { parent: { postMessage() {} }, addEventListener(type, fn) { events[type] = fn; } };
        global.document = { referrer: '', documentElement: { dataset: {} } };
        global.fetch = async (_, options) => ({
            ok: true,
            json: () => JSON.parse(decodeURIComponent(options.headers['X-Sietch-Meta']))
        });
        require('./assets/sietch-panel.js');
        const sdk = window.SietchPanel.connect();
        events.message({ source: window.parent, origin: 'https://localhost', data: {
            type: 'sietch:context', sdkVersion: 2, spaceDir: '/space', plugin: { id: 'plugin' },
            urls: { commitUrl: '/commit', snapshotUrl: '/snapshot' }
        }});
        (async () => {
            for (const prefix of ['', '/proxy/nonce/hosts/host-id/bridge']) {
                global.location = new URL('http://127.0.0.1' + prefix + '/plugin-ui/key/plugin/panel%20id/index.html');
                for (const upload of [sdk.commit, sdk.snapshot]) {
                    assert.equal((await upload({}, {})).panelId, 'panel id');
                }
            }
        })().catch(e => { console.error(e); process.exitCode = 1; });
    "#;
    let status = std::process::Command::new("node")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["-e", script])
        .status()
        .expect("Node.js is required for SDK tests");
    assert!(status.success());
}
