use crate::{
    settings::Settings,
    store::{id, Store},
    *,
};
use axum::{
    extract::{Query, Request, State},
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex},
};

mod creator;

const ACTION_ROUTE: &str = "/plugins/{plugin_id}/{action}";

pub(crate) const SLOT_HEADER: &str = "x-sietch-slot";

/// Run currently served by a resident CLI process, whose environment outlives a turn.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SlotBinding {
    pub run_id: String,
    pub space_dir: String,
    /// Identifies the guard that owns this binding.
    generation: String,
}
type Slots = Arc<Mutex<HashMap<String, SlotBinding>>>;

/// Unbinds the slot on drop unless a later turn has already rebound it.
#[must_use = "dropping the guard unbinds the slot"]
pub struct SlotGuard {
    slots: Slots,
    slot_id: String,
    generation: String,
}
impl Drop for SlotGuard {
    fn drop(&mut self) {
        let mut slots = self.slots.lock().unwrap();
        if slots
            .get(&self.slot_id)
            .is_some_and(|b| b.generation == self.generation)
        {
            slots.remove(&self.slot_id);
        }
    }
}

pub struct Backend {
    pub(crate) pool: Arc<pool::SessionPool>,
    pub(crate) slots: Slots,
    pub(crate) watermarks: Mutex<HashMap<String, RunLogUsage>>,
    pub panels: panels::Panels,
    pub plugins: Arc<plugins::PluginManager>,
    pub store: Store,
    pub settings: Settings,
    pub url: String,
    pub token: String,
    pub(crate) ui_nonce: String,
    pub(crate) emit: Arc<dyn Fn(AgentEvent) + Send + Sync>,
    pub(crate) runners: tokio::sync::watch::Sender<()>,
    pub(crate) last_context_tokens: Mutex<HashMap<String, u64>>,
    pub(crate) announced: Mutex<HashMap<String, crate::codex::Announcement>>,
    pub(crate) attached: Mutex<HashMap<String, HashSet<String>>>,
    pub(crate) swarm_notify: tokio::sync::Notify,
    pub(crate) workers: Mutex<HashMap<String, Vec<swarm::Worker>>>,
    pub(crate) compacting: Mutex<std::collections::HashSet<String>>,
    pub(crate) runs: Mutex<HashMap<String, runs::Active>>,
}
type App = Arc<Backend>;
impl Backend {
    pub fn set_selection(&self, d: &str, s: SelectionSnapshot) -> anyhow::Result<()> {
        self.store.select_absolute(
            store::absolute(std::path::Path::new(d))?,
            s,
            |dir, snapshot| self.plugins.selection_changed(dir, snapshot),
        );
        Ok(())
    }
    pub async fn start(
        store: Store,
        settings: Settings,
        emit: Arc<dyn Fn(AgentEvent) + Send + Sync>,
    ) -> anyhow::Result<App> {
        Self::start_with_callbacks(store, settings, emit, Arc::new(|_| {}), Arc::new(|_| {})).await
    }
    pub async fn start_with_callbacks(
        store: Store,
        settings: Settings,
        emit: Arc<dyn Fn(AgentEvent) + Send + Sync>,
        change: Arc<dyn Fn(Vec<PluginInfo>) + Send + Sync>,
        progress: Arc<dyn Fn(PluginProgressEvent) + Send + Sync>,
    ) -> anyhow::Result<App> {
        let plugins = Arc::new(plugins::PluginManager::new(
            settings.dir().into(),
            change,
            progress,
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let app = Arc::new(Self {
            pool: Default::default(),
            slots: Default::default(),
            plugins,
            store,
            watermarks: Mutex::new(
                std::fs::read(settings.dir().join("codex_totals.json"))
                    .ok()
                    .and_then(|b| serde_json::from_slice(&b).ok())
                    .unwrap_or_default(),
            ),
            panels: Default::default(),
            settings,
            emit,
            url: format!("http://{}", listener.local_addr()?),
            token: id(),
            ui_nonce: id(),
            runners: tokio::sync::watch::channel(()).0,
            last_context_tokens: Default::default(),
            announced: Default::default(),
            attached: Default::default(),
            swarm_notify: Default::default(),
            workers: Default::default(),
            compacting: Default::default(),
            runs: Default::default(),
        });
        let weak = Arc::downgrade(&app);
        *app.plugins.commit.lock().unwrap() = Some(Arc::new(move |plugin, params| {
            let app = weak
                .upgrade()
                .ok_or_else(|| anyhow::anyhow!("Backend stopped"))?;
            commit_plugin_files(&app.store, plugin, serde_json::from_value(params)?)
        }));
        let router = Router::new()
            .merge(creator::routes(app.clone()))
            .merge(panels::agent_routes())
            .merge(swarm::routes(app.clone()))
            .route("/tools/{id}/guide", get(tool_guide))
            .route("/tools", get(tool_list))
            .route("/tools/{id}", get(tool_detail))
            .route("/tools/{id}/options/{key}", get(tool_options))
            .route("/plugins", get(plugin_list))
            .route("/plugins/{plugin_id}", get(plugin_detail))
            .route(ACTION_ROUTE, post(plugin_action))
            .route("/context", get(context))
            .route("/ptc/exec", post(ptc::exec))
            .route("/graph", get(canvas_graph))
            .route("/inspect", get(canvas_inspect))
            .route("/skills", get(skill_list))
            .route("/skills/{slug}", get(skill_read))
            .route("/panels/open", post(open_panel))
            .route("/pending", post(pending))
            .route("/pending/{pending_id}/progress", post(pending_progress))
            .route("/commit", post(commit))
            .route("/note", post(note))
            .route("/sections", post(section))
            .route("/canvas/delete", post(delete_canvas))
            .route("/canvas/move", post(batch_move))
            .route("/generate", post(generate))
            .layer(middleware::from_fn(utf8_json))
            .layer(middleware::from_fn_with_state(app.clone(), auth))
            .route(
                "/plugin-ui/{nonce}/{plugin_id}/{panel_id}",
                get(panel_entry),
            )
            .route(
                "/plugin-ui/{nonce}/{plugin_id}/{panel_id}/{*asset}",
                get(panel_asset),
            )
            .route("/plugin-sdk/v2/sietch-panel.js", get(panels::sdk_js))
            .route("/plugin-sdk/v2/sietch-panel.css", get(panels::sdk_css))
            .merge(panels::ui_routes())
            .with_state(app.clone());
        panels::watch(&app);
        app.pool.spawn_reaper(pool::REAP_INTERVAL);

        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok(app)
    }
    /// Routes bridge calls carrying `X-Sietch-Slot: <slot_id>` to this run until the guard drops.
    pub fn bind_slot(&self, slot_id: String, run_id: String, space_dir: String) -> SlotGuard {
        let generation = id();
        self.slots.lock().unwrap().insert(
            slot_id.clone(),
            SlotBinding {
                run_id,
                space_dir,
                generation: generation.clone(),
            },
        );
        SlotGuard {
            slots: self.slots.clone(),
            slot_id,
            generation,
        }
    }
    pub(crate) fn resolve_slot(&self, headers: &HeaderMap) -> Option<SlotBinding> {
        let slot = headers.get(SLOT_HEADER)?.to_str().ok()?;
        self.slots.lock().unwrap().get(slot).cloned()
    }
    fn panel(&self, plugin: &str, panel: &str) -> Option<(PathBuf, PathBuf)> {
        let info = self
            .plugins
            .info(plugin)
            .filter(|i| i.enabled && i.supported)?;
        let spec = info.panels.iter().find(|p| p.panel_id == panel)?;
        Some((info.path.into(), PathBuf::from(&spec.entry)))
    }
    fn renderer(&self, plugin: &str, renderer: &str) -> Option<(PathBuf, PathBuf, u64)> {
        let info = self
            .plugins
            .info(plugin)
            .filter(|i| i.enabled && i.supported)?;
        let spec = info
            .card_renderers
            .iter()
            .find(|r| r.renderer_id == renderer)?;
        Some((info.path.into(), spec.entry.clone().into(), info.reload_seq))
    }
    pub fn card_renderer_session(
        &self,
        plugin: &str,
        renderer: &str,
    ) -> Result<PluginCardRendererSessionInfo, String> {
        let (_, entry, seq) = self
            .renderer(plugin, renderer)
            .ok_or("Unavailable card renderer")?;
        let mut url = self.ui_url(plugin, &format!("card-renderer:{renderer}"), &entry)?;
        url.query_pairs_mut()
            .append_pair("token", &self.ui_nonce)
            .append_pair("rev", &seq.to_string());
        Ok(PluginCardRendererSessionInfo {
            renderer_url: url.into(),
            media_base_url: format!("{}/plugin-media/{}", self.url, self.ui_nonce),
        })
    }
    fn widget(&self, plugin: &str, widget: &str, popover: bool) -> Option<(PathBuf, PathBuf, u64)> {
        let info = self
            .plugins
            .info(plugin)
            .filter(|i| i.enabled && i.supported)?;
        let spec = info.widgets.iter().find(|w| w.widget_id == widget)?;
        let entry = if popover {
            &spec.popover.as_ref()?.entry
        } else {
            &spec.entry
        };
        Some((info.path.into(), entry.into(), info.reload_seq))
    }

    pub fn widget_url(&self, plugin: &str, widget: &str, popover: bool) -> Result<String, String> {
        let (_, entry, seq) = self
            .widget(plugin, widget, popover)
            .ok_or("Unavailable widget")?;
        let kind = if popover { "popover" } else { "widget" };
        let mut url = self.ui_url(plugin, &format!("{kind}:{widget}"), &entry)?;
        url.query_pairs_mut()
            .append_pair("token", &self.ui_nonce)
            .append_pair("rev", &seq.to_string());
        Ok(url.into())
    }

    pub fn panel_url(&self, plugin: &str, panel: &str) -> Result<String, String> {
        let (_, entry) = self.panel(plugin, panel).ok_or("Unavailable panel")?;
        Ok(self.ui_url(plugin, panel, &entry)?.into())
    }
    fn ui_url(
        &self,
        plugin: &str,
        panel: &str,
        entry: &std::path::Path,
    ) -> Result<reqwest::Url, String> {
        let mut url = reqwest::Url::parse(&self.url).unwrap();
        url.path_segments_mut().unwrap().extend([
            "plugin-ui",
            &self.ui_nonce,
            plugin,
            panel,
            entry
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or("Invalid entry")?,
        ]);
        Ok(url)
    }
    fn notify(&self, run: Option<String>, pid: Option<String>, a: &CanvasArtifact) {
        if let Some(run_id) = run {
            self.emit_event(AgentEvent::ArtifactCommitted {
                run_id: run_id.clone(),
                pending_id: pid.clone(),
                artifact: a.clone(),
            });
            if let Some(pid) = pid {
                self.finish_pending(&run_id, &pid, Some(a.id.clone()))
            }
        }
    }
}
async fn utf8_json(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    if res
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("application/json"))
    {
        res.headers_mut().insert(
            axum::http::header::CONTENT_TYPE,
            axum::http::HeaderValue::from_static("application/json; charset=utf-8"),
        );
    }
    res
}
pub(crate) fn label_from_summary(summary: Option<&str>) -> Option<String> {
    let first = summary?.trim().lines().next()?.trim();
    if first.is_empty() {
        return None;
    }
    let mut label: String = first.chars().take(80).collect();
    if first.chars().count() > 80 {
        label.push('…');
    }
    Some(label)
}
async fn auth(
    State(app): State<App>,
    mut req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    if req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        != Some(format!("Bearer {}", app.token).as_str())
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    // Creator has its own header precedence and structured authorization errors.
    if !req.uri().path().starts_with("/creator/") {
        // Plugin actions apply their own policy after resolving the run and action.
        let action_route = req
            .extensions()
            .get::<axum::extract::MatchedPath>()
            .is_some_and(|path| path.as_str() == ACTION_ROUTE);
        let run = if req.headers().contains_key(SLOT_HEADER) {
            Some(
                app.resolve_slot(req.headers())
                    .ok_or(StatusCode::FORBIDDEN)?
                    .run_id,
            )
        } else {
            Query::<Target>::try_from_uri(req.uri())
                .map_err(|_| StatusCode::BAD_REQUEST)?
                .0
                .run_id
        };
        // Pin the binding before body extraction. A resident slot can be
        // rebound to a different turn while a large request is arriving.
        let mut bound = Target {
            run_id: run,
            space_dir: None,
        };
        if let Some(id) = &bound.run_id {
            let runs = app.runs.lock().unwrap();
            match runs.get(id) {
                Some(r)
                    if r.log.access_mode == Some(AgentAccessMode::Plan)
                        && req.method() != axum::http::Method::GET
                        && !matches!(req.uri().path(), "/swarm/wait" | "/ptc/exec")
                        && !action_route =>
                {
                    return Err(StatusCode::FORBIDDEN)
                }
                Some(r) => bound.space_dir = Some(r.log.space_dir.clone()),
                None if req.uri().path() == "/swarm/status"
                    && !req.headers().contains_key(SLOT_HEADER)
                    && app.workers.lock().unwrap().contains_key(id) => {}
                None => return Err(StatusCode::FORBIDDEN),
            }
        }
        req.extensions_mut().insert(bound);
    }
    Ok(next.run(req).await)
}
type Reply<T> = Result<Json<T>, (StatusCode, String)>;
fn forbidden() -> (StatusCode, String) {
    (
        StatusCode::FORBIDDEN,
        "Inactive or unauthorized bridge run".into(),
    )
}
fn bad(e: anyhow::Error) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, e.to_string())
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Target {
    pub(crate) space_dir: Option<String>,
    pub(crate) run_id: Option<String>,
}
impl Target {
    pub(crate) fn bind(&mut self, bound: Target) {
        if bound.run_id.is_some() {
            *self = bound;
        }
    }
    pub(crate) fn bind_run(self, run_id: &mut String) {
        if let Some(id) = self.run_id {
            *run_id = id;
        }
    }
    pub(crate) fn authorize_write(
        &mut self,
        app: &Backend,
        bound: Target,
    ) -> Result<bool, (StatusCode, String)> {
        self.bind(bound);
        self.check_write(app)
    }
    fn check_write(&mut self, app: &Backend) -> Result<bool, (StatusCode, String)> {
        let Some(id) = &self.run_id else {
            return Ok(false);
        };
        let runs = app.runs.lock().unwrap();
        let log = &runs.get(id).ok_or_else(forbidden)?.log;
        if log.access_mode == Some(AgentAccessMode::Plan) {
            return Err(forbidden());
        }
        self.space_dir = Some(log.space_dir.clone());
        Ok(log.blind_mode)
    }
    pub(crate) fn dir(&self, app: &Backend) -> String {
        self.space_dir
            .clone()
            .or_else(|| {
                let id = self.run_id.as_ref()?;
                app.runs
                    .lock()
                    .unwrap()
                    .get(id)
                    .map(|a| a.log.space_dir.clone())
            })
            .unwrap_or_else(|| app.store.active())
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenPanel {
    #[serde(flatten)]
    target: Target,
    plugin_id: String,
    panel_id: Option<String>,
}
async fn open_panel(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<Target>,
    Json(mut p): Json<OpenPanel>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    p.target
        .authorize_write(&app, bound)
        .map_err(|(code, msg)| (code, Json(json!({"error":msg}))))?;
    let unavailable = || {
        (
            StatusCode::NOT_FOUND,
            Json(json!({"error":"Unavailable plugin or panel"})),
        )
    };
    let plugin = app
        .plugins
        .info(&p.plugin_id)
        .filter(|i| i.enabled && i.supported)
        .ok_or_else(unavailable)?;
    let panel = match p.panel_id.as_deref().filter(|id| !id.trim().is_empty()) {
        Some(id) => plugin.panels.iter().find(|panel| panel.panel_id == id),
        None => plugin.panels.first(),
    }
    .ok_or_else(unavailable)?;
    let emit = app.panels.open_request.get().ok_or_else(|| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error":"Panel host unavailable"})),
        )
    })?;
    emit(PanelOpenRequestEvent {
        space_dir: p.target.dir(&app),
        plugin_id: plugin.id.clone(),
        panel_id: panel.panel_id.clone(),
        title: panel.title.clone(),
        run_id: p.target.run_id,
    });
    Ok(Json(
        json!({"ok":true,"pluginId":plugin.id,"panelId":panel.panel_id,"title":panel.title}),
    ))
}
#[derive(Deserialize)]
struct ContextQuery {
    #[serde(flatten)]
    target: Target,
    all: Option<String>,
    full: Option<String>,
}
async fn skill_list(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<Target>,
    Query(mut q): Query<Target>,
) -> Reply<Vec<SkillEntry>> {
    q.bind(bound);
    skills::list(&app.settings.dir().join("skills"), Some(&q.dir(&app)))
        .map(Json)
        .map_err(bad)
}
async fn skill_read(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<Target>,
    Query(mut q): Query<Target>,
    axum::extract::Path(slug): axum::extract::Path<String>,
) -> Reply<SkillDetail> {
    q.bind(bound);
    skills::read(
        &app.settings.dir().join("skills"),
        Some(&q.dir(&app)),
        None,
        &slug,
    )
    .map(Json)
    .map_err(|e| {
        if e.downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            (StatusCode::NOT_FOUND, e.to_string())
        } else {
            bad(e)
        }
    })
}
fn strip_prompts(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.retain(|key, _| {
                !matches!(
                    key.as_str(),
                    "prompt"
                        | "negativePrompt"
                        | "negative_prompt"
                        | "positive"
                        | "negative"
                        | "positivePrompt"
                        | "positive_prompt"
                        | "caption"
                        | "text"
                )
            });
            fields.values_mut().for_each(strip_prompts);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_prompts),
        _ => {}
    }
}

fn redact_artifact(artifact: &mut CanvasArtifact) {
    artifact.filename.clear();
    artifact.file_path.clear();
    artifact.thumb_path = None;
    artifact.label = Some(String::new());
    if let Some(recipe) = &mut artifact.recipe {
        recipe.prompt = None;
        recipe.summary = None;
        recipe.command = None;
        for value in [&mut recipe.params, &mut recipe.metadata]
            .into_iter()
            .flatten()
        {
            strip_prompts(value);
        }
    }
}

struct CanvasRead {
    board: SpaceBoard,
    selection: SelectionSnapshot,
    references: Vec<RunReference>,
    blind: bool,
}

fn canvas_read(
    app: &Backend,
    mut target: Target,
    bound: Target,
) -> Result<CanvasRead, (StatusCode, String)> {
    target.bind(bound);
    let snapshot = target.run_id.as_ref().and_then(|id| {
        let runs = app.runs.lock().unwrap();
        let log = &runs.get(id)?.log;
        Some((
            log.space_dir.clone(),
            log.references.clone(),
            log.blind_mode,
            SelectionSnapshot {
                section_ids: log.selected_section_ids.clone(),
                artifact_ids: log.selected_artifact_ids.clone(),
                note_ids: log.selected_note_ids.clone(),
            },
        ))
    });
    let (dir, references, blind_mode, s) = match snapshot {
        Some(pair) => pair,
        None if target.run_id.is_some() => return Err(forbidden()),
        None => {
            let dir = target.dir(app);
            let selection = app.store.selection(&dir).map_err(bad)?;
            (dir, vec![], false, selection)
        }
    };
    let board = app.store.board(&dir).map_err(bad)?;
    Ok(CanvasRead {
        board,
        selection: s,
        references,
        blind: blind_mode,
    })
}

async fn canvas_graph(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<Target>,
    Query(target): Query<Target>,
    Query(query): Query<graph::GraphQuery>,
) -> Reply<Value> {
    let read = canvas_read(&app, target, bound)?;
    graph::graph(&read.board, &read.selection, read.blind, query)
        .map(Json)
        .map_err(bad)
}

#[derive(Deserialize)]
struct InspectQuery {
    ids: String,
}

async fn canvas_inspect(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<Target>,
    Query(target): Query<Target>,
    Query(query): Query<InspectQuery>,
) -> Reply<Value> {
    let read = canvas_read(&app, target, bound)?;
    graph::inspect(&read.board, read.blind, &query.ids)
        .map(Json)
        .map_err(bad)
}

async fn context(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<Target>,
    Query(q): Query<ContextQuery>,
) -> Reply<Value> {
    let CanvasRead {
        board: mut b,
        selection: s,
        references,
        blind: blind_mode,
    } = canvas_read(&app, q.target, bound)?;
    // Redact the local snapshot once for both selected and full-board views.
    if blind_mode {
        for artifact in &mut b.artifacts {
            redact_artifact(artifact);
        }
    }
    let arts: Vec<_> = s
        .artifact_ids
        .iter()
        .chain(
            references
                .iter()
                .filter_map(|r| r.artifact_id.as_ref())
                .filter(|id| !s.artifact_ids.contains(id)),
        )
        .filter_map(|id| b.artifacts.iter().find(|a| a.id == *id))
        .collect();
    let notes: Vec<_> = s
        .note_ids
        .iter()
        .chain(
            references
                .iter()
                .filter_map(|r| r.note_id.as_ref())
                .filter(|id| !s.note_ids.contains(id)),
        )
        .filter_map(|id| b.notes.iter().find(|a| a.id == *id))
        .collect();
    let full = matches!(q.full.as_deref(), Some("1" | "true"));
    let compact = !full && matches!(q.all.as_deref(), Some("1" | "true"));
    let mut payload = json!({
        "title": b.title, "spaceDir": b.space_dir, "scratchDir": b.scratch_dir,
        "assetsDir": b.assets_dir, "selection": s, "selectedNotes": notes,
        "artifactCount": b.artifacts.len(), "noteCount": b.notes.len(), "allAvailable": true
    });
    if !compact {
        payload["selectedArtifacts"] = json!(arts);
    }
    if !references.is_empty() {
        payload["references"] = json!(references);
    }
    if full || compact {
        if full {
            payload["board"] = json!(b);
        } else {
            let artifacts: Vec<_> = b.artifacts.iter().map(|a| {
                let r = a.recipe.as_ref();
                // Section membership is geometric in the persisted board.
                let section = b.sections.iter().find(|s| {
                    a.x >= s.x && a.y >= s.y && a.x+a.w <= s.x+s.w && a.y+a.h <= s.y+s.h
                });
                let mut summary = json!({
                    "id":a.id, "label":a.label, "mediaKind":a.media_kind,
                    "x":a.x, "y":a.y, "w":a.w, "h":a.h, "width":a.width, "height":a.height,
                    "stage":r.and_then(|r|r.stage.as_ref()), "model":r.and_then(|r|r.model.as_ref()),
                    "pluginId":r.and_then(|r|r.plugin_id.as_ref()), "method":r.and_then(|r|r.method.as_ref()),
                    "sectionId":section.map(|s|&s.id)
                });
                if let Some(seconds) = a.duration_secs {
                    summary["durationSecs"] = json!(seconds);
                }
                summary
            }).collect();
            payload["board"] = json!({"id":b.id,"title":b.title,"artifacts":artifacts,"sections":b.sections,"notes":b.notes});
        }
        if blind_mode {
            payload["board"]["assetsDir"] = Value::Null;
        }
    }
    if blind_mode {
        payload["blindMode"] = json!(true);
        payload["assetsDir"] = Value::Null;
    }
    Ok(Json(payload))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pending {
    #[serde(flatten)]
    target: Target,
    label: String,
    method: Option<String>,
    parent_ids: Option<Vec<String>>,
    stage: Option<ArtifactStage>,
}
async fn pending(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<Target>,
    Json(mut p): Json<Pending>,
) -> Reply<Value> {
    p.target.authorize_write(&app, bound)?;
    let dir = p.target.dir(&app);
    let run = p
        .target
        .run_id
        .or_else(|| {
            let runs = app.runs.lock().unwrap();
            let mut matching = runs.values().filter(|r| r.log.space_dir == dir);
            let id = matching.next()?.log.run_id.clone();
            matching.next().is_none().then_some(id)
        })
        .ok_or_else(|| bad(anyhow::anyhow!("Specify an active runId")))?;
    p.target.run_id = Some(run.clone());
    p.target.check_write(&app)?;
    let pid = id();
    if !app.emit_pending(
        &run,
        &pid,
        &dir,
        p.parent_ids.unwrap_or_default(),
        p.label,
        p.method,
        p.stage,
    ) {
        return Err(bad(anyhow::anyhow!("Inactive runId")));
    }
    Ok(Json(json!({"pendingId":pid})))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PendingProgress {
    #[serde(flatten)]
    target: Target,
    percent: Option<f64>,
    stage: Option<String>,
    message: Option<String>,
    preview_path: Option<String>,
}

async fn pending_progress(
    State(app): State<App>,
    axum::extract::Path(pid): axum::extract::Path<String>,
    axum::Extension(bound): axum::Extension<Target>,
    Json(mut p): Json<PendingProgress>,
) -> Reply<Value> {
    p.target.authorize_write(&app, bound)?;
    let dir = p.target.dir(&app);
    let inactive = || bad(anyhow::anyhow!("Unknown or inactive pendingId"));
    let run = p
        .target
        .run_id
        .or_else(|| app.pending_run(&dir, &pid))
        .ok_or_else(inactive)?;
    p.target.run_id = Some(run.clone());
    p.target.check_write(&app)?;
    if p.percent.is_some_and(|n| !n.is_finite()) {
        return Err(bad(anyhow::anyhow!("Expected finite percent")));
    }
    let root = std::path::Path::new(&dir);
    let preview = p
        .preview_path
        .map(|path| store::contained_file(root, &root.join(path)))
        .transpose()
        .map_err(bad)?;
    if !app.emit_pending_progress(
        &run,
        &pid,
        &dir,
        p.percent.map(|n| n.clamp(0., 100.)),
        p.stage,
        p.message,
        preview,
    ) {
        return Err(inactive());
    }
    Ok(Json(json!({"ok": true})))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Commit {
    checkpoint: Option<String>,
    loras: Option<Vec<RecipeLora>>,
    seed: Option<u64>,
    steps: Option<u32>,
    cfg: Option<f64>,
    params: Option<Value>,
    metadata: Option<Value>,
    plugin_id: Option<String>,
    job_id: Option<String>,
    pending_id: Option<String>,
    method: Option<String>,
    summary: Option<String>,
    stage: Option<ArtifactStage>,
    #[serde(flatten)]
    target: Target,
    path: PathBuf,
    #[serde(flatten)]
    options: Import,
    prompt: Option<String>,
    model: Option<String>,
    command: Option<String>,
}
async fn commit(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<Target>,
    Json(mut c): Json<Commit>,
) -> Reply<CanvasArtifact> {
    c.target.authorize_write(&app, bound)?;
    let d = c.target.dir(&app);
    if c.target.run_id.is_none() {
        if let Some(pid) = &c.pending_id {
            c.target.run_id = app.pending_run(&d, pid);
        }
    }
    let blind = c.target.check_write(&app)?;
    let provider = c.target.run_id.as_ref().and_then(|id| {
        app.runs.lock().unwrap().get(id).map(|r| {
            match r.log.provider {
                AgentProvider::Claude => "claude",
                AgentProvider::Codex => "codex",
                AgentProvider::Antigravity => "antigravity",
                AgentProvider::Acp => "acp",
            }
            .into()
        })
    });
    let mut explicit_label = c.options.label.clone();
    if c.options
        .label
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
    {
        c.options.label = label_from_summary(c.summary.as_deref());
    }
    c.options.recipe = Some(ArtifactRecipe {
        created_by: "agent".into(),
        model: c.model,
        checkpoint: c.checkpoint,
        loras: c.loras,
        seed: c.seed,
        steps: c.steps,
        cfg: c.cfg,
        params: c.params,
        metadata: c.metadata,
        plugin_id: c.plugin_id,
        job_id: c.job_id,
        provider,
        method: c.method,
        summary: c.summary,
        stage: c.stage,
        run_id: c.target.run_id.clone(),
        prompt: c.prompt,
        command: c.command,
        ..Default::default()
    });
    let root = PathBuf::from(&d);
    let cleanup = |e| {
        if let (Some(run), Some(pid)) = (&c.target.run_id, &c.pending_id) {
            app.finish_pending(run, pid, None)
        }
        e
    };
    let source = store::contained_file(&root, &root.join(c.path))
        .map_err(bad)
        .map_err(cleanup)?;
    let source = std::path::Path::new(&source);
    if !blind {
        app.plugins
            .before_commit(&d, source, &mut c.options, &mut explicit_label)
            .await
            .map_err(|reason| cleanup((StatusCode::UNPROCESSABLE_ENTITY, reason)))?;
        // A plugin may have replaced the source with a symlink while we awaited its reply.
        store::contained_file(&root, source)
            .map_err(bad)
            .map_err(cleanup)?;
    }
    let mut a = app
        .store
        .agent_file(&d, source, c.options, explicit_label)
        .map_err(bad)
        .map_err(cleanup)?;
    app.notify(c.target.run_id, c.pending_id, &a);
    if blind {
        redact_artifact(&mut a);
    }
    Ok(Json(a))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteRequest {
    #[serde(flatten)]
    target: Target,
    #[serde(default)]
    artifact_ids: Vec<String>,
    #[serde(default)]
    note_ids: Vec<String>,
    #[serde(default)]
    section_ids: Vec<String>,
}
async fn delete_canvas(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<Target>,
    Json(mut req): Json<DeleteRequest>,
) -> Reply<Value> {
    req.target.authorize_write(&app, bound)?;
    if req.artifact_ids.is_empty() && req.note_ids.is_empty() && req.section_ids.is_empty() {
        return Err(bad(anyhow::anyhow!(
            "Missing artifactIds, noteIds, or sectionIds"
        )));
    }
    let (a, n, s, seq) = app
        .store
        .delete_canvas(
            &req.target.dir(&app),
            &req.artifact_ids,
            &req.note_ids,
            &req.section_ids,
        )
        .map_err(bad)?;
    Ok(Json(
        json!({"ok":true,"deletedArtifacts":a,"deletedNotes":n,"deletedSections":s,"seq":seq}),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SectionRequest {
    #[serde(default)]
    arrange: bool,
    cols: Option<usize>,
    gap: Option<f64>,
    #[serde(flatten)]
    target: Target,
    id: Option<String>,
    title: String,
    x: Option<f64>,
    y: Option<f64>,
    w: Option<f64>,
    h: Option<f64>,
    #[serde(default)]
    artifact_ids: Vec<String>,
    padding: Option<f64>,
    color: Option<String>,
}
async fn section(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<Target>,
    Json(mut s): Json<SectionRequest>,
) -> Reply<CanvasSection> {
    s.target.authorize_write(&app, bound)?;
    let d = s.target.dir(&app);
    if s.arrange {
        if s.artifact_ids.is_empty() {
            return Err(bad(anyhow::anyhow!("Missing artifactIds")));
        }
        app.store
            .arrange_section(
                &d,
                s.id,
                s.title,
                &s.artifact_ids,
                s.cols,
                s.gap,
                s.padding.unwrap_or(36.),
                s.x,
                s.y,
                s.color,
            )
            .map(|(section, _, _)| section)
    } else if s.artifact_ids.is_empty() {
        app.store.section_placed(
            &d,
            s.x.is_none() && s.y.is_none(),
            Move {
                id: s.id.unwrap_or_default(),
                x: s.x.unwrap_or(80.),
                y: s.y.unwrap_or(80.),
                w: Some(s.w.unwrap_or(640.)),
                h: Some(s.h.unwrap_or(420.)),
            },
            s.title,
            s.color,
        )
    } else {
        app.store.section_around(
            &d,
            s.id,
            s.title,
            &s.artifact_ids,
            s.padding.unwrap_or(36.),
            s.color,
        )
    }
    .map(Json)
    .map_err(bad)
}
#[derive(Deserialize)]
struct LayoutRequest {
    #[serde(flatten)]
    target: Target,
    #[serde(default)]
    artifacts: Vec<Move>,
    #[serde(default)]
    notes: Vec<Move>,
    #[serde(default)]
    sections: Vec<Move>,
}
async fn batch_move(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<Target>,
    Json(mut m): Json<LayoutRequest>,
) -> Reply<Value> {
    m.target.authorize_write(&app, bound)?;
    let board = app
        .store
        .batch_move(&m.target.dir(&app), m.artifacts, m.notes, m.sections)
        .map_err(bad)?;
    Ok(Json(json!({"ok":true,"seq":board.seq})))
}
#[derive(Deserialize)]
struct Note {
    #[serde(rename = "sectionId")]
    section_id: Option<String>,
    #[serde(flatten)]
    target: Target,
    text: String,
    x: Option<f64>,
    y: Option<f64>,
}
async fn note(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<Target>,
    Json(mut n): Json<Note>,
) -> Reply<CanvasNote> {
    n.target.authorize_write(&app, bound)?;
    app.store
        .note_placed(
            &n.target.dir(&app),
            n.x.is_none() && n.y.is_none(),
            Move {
                x: n.x.unwrap_or(80.),
                y: n.y.unwrap_or(80.),
                ..Default::default()
            },
            n.text,
            n.section_id.as_deref(),
        )
        .map(Json)
        .map_err(bad)
}
#[derive(Deserialize)]
struct RequestImage {
    #[serde(flatten)]
    target: Target,
    #[serde(flatten)]
    options: Generate,
}
#[derive(Deserialize)]
struct ActionRequest {
    #[serde(flatten)]
    target: Target,
    params: Option<Value>,
}
#[derive(Deserialize)]
struct PluginQuery {
    #[serde(default)]
    full: bool,
}
fn cached_json(bytes: &axum::body::Bytes) -> Response {
    (
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        bytes.clone(),
    )
        .into_response()
}
async fn plugin_list(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<Target>,
    Query(mut target): Query<Target>,
    Query(q): Query<PluginQuery>,
) -> Response {
    target.bind(bound);
    let local = store::local_only(&target.dir(&app)).unwrap_or(false);
    cached_json(&app.plugins.discovery_for_policy(local).plugins[q.full as usize])
}
async fn plugin_detail(
    State(app): State<App>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Query(q): Query<PluginQuery>,
    axum::Extension(bound): axum::Extension<Target>,
    Query(mut target): Query<Target>,
) -> Result<Response, StatusCode> {
    target.bind(bound);
    let local = store::local_only(&target.dir(&app)).unwrap_or(false);
    let cache = app.plugins.discovery_for_policy(local);
    Ok(cached_json(
        &cache.details.get(&id).ok_or(StatusCode::NOT_FOUND)?[q.full as usize],
    ))
}
fn cloud_tool(id: &str) -> Value {
    json!({
        "id":id, "kind":"generator", "builtin":true,
        "provider":if id == generate::GEMINI { "google" } else { "openai" },
        "label":generate::method(Some(id)), "mediaKind":"image", "output":"image",
        "supportsReferences":true, "acceptedReferenceKinds":["image"],
        "aspectRatios":["auto","1:1","2:3","3:2","3:4","4:3","4:5","5:4","9:16","16:9","21:9"],
        "imageSizes":["1K","2K","4K"]
    })
}

async fn tool_list(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<Target>,
    Query(mut target): Query<Target>,
) -> Result<Response, StatusCode> {
    target.bind(bound);
    let space = target.dir(&app);
    let local = store::local_only(&space);
    let models = app.cloud_models_for_policy(local);
    let discovery = app.plugins.discovery_for_policy(local.unwrap_or(false));
    if models.is_empty() {
        return Ok(cached_json(&discovery.tools));
    }
    let mut tools: Vec<Value> =
        serde_json::from_slice(&discovery.tools).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    tools.extend(models.into_iter().map(cloud_tool));
    Ok(Json(tools).into_response())
}
async fn tool_detail(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<Target>,
    Query(mut target): Query<Target>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Response, StatusCode> {
    target.bind(bound);
    let local = store::local_only(&target.dir(&app)).unwrap_or(false);
    let discovery = app.plugins.discovery_for_policy(local);
    let id = app.cloud_alias(Some(&id)).unwrap_or(id);
    if generate::CLOUD_MODELS.contains(&id.as_str()) {
        if !app.cloud_models(&target.dir(&app)).contains(&id.as_str()) {
            return Err(StatusCode::NOT_FOUND);
        }
        let mut detail = cloud_tool(&id);
        detail["endpoint"] = json!("/generate");
        detail["params"] = json!({});
        detail["usage"] = json!(format!("sietch-bridge generate --model {id} --prompt ... [--parent ID]... [--ref-file PATH]... [--aspect ...] [--size ...]"));
        return Ok(Json(detail).into_response());
    }
    let bytes = discovery.contracts.get(&id).ok_or(StatusCode::NOT_FOUND)?;
    if id.starts_with("panel:") || !id.contains([':', '.']) {
        let mut detail: Value =
            serde_json::from_slice(bytes).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        if detail["kind"] == "panel" {
            detail["openEndpoint"] = json!("/panels/open");
            detail["openBody"] = json!({"pluginId":detail["pluginId"],"panelId":detail["panelId"]});
            return Ok(Json(detail).into_response());
        }
    }
    Ok(cached_json(bytes))
}
#[derive(Deserialize)]
struct OptionsQuery {
    #[serde(default)]
    q: String,
    limit: Option<i64>,
}
async fn tool_options(
    State(app): State<App>,
    axum::extract::Path((id, key)): axum::extract::Path<(String, String)>,
    Query(q): Query<OptionsQuery>,
    axum::Extension(bound): axum::Extension<Target>,
    Query(mut target): Query<Target>,
) -> Result<Json<Value>, StatusCode> {
    target.bind(bound);
    let local = store::local_only(&target.dir(&app)).unwrap_or(false);
    let id = app.cloud_alias(Some(&id)).unwrap_or(id);
    if !app
        .plugins
        .discovery_for_policy(local)
        .contracts
        .contains_key(&id)
    {
        return Err(StatusCode::NOT_FOUND);
    }
    app.plugins
        .wake_for_options(&id)
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    app.plugins
        .discovery_for_policy(local)
        .search(
            &id,
            &key,
            &q.q,
            q.limit.unwrap_or(20).clamp(1, 200) as usize,
        )
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}
fn summarize_binary(key: &str, value: &mut Value) {
    const LIMIT: usize = 16 * 1024;
    match value {
        Value::Object(fields) => {
            fields.remove("doctor");
            for (name, child) in fields {
                summarize_binary(name, child);
            }
        }
        Value::Array(items)
            if items.len() > LIMIT
                && items.iter().all(|v| v.as_u64().is_some_and(|n| n <= 255)) =>
        {
            *value = json!({"omitted":"Binary payload omitted","bytes":items.len()});
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|child| summarize_binary(key, child)),
        Value::String(data) if data.len() > LIMIT => {
            let key = key.to_ascii_lowercase();
            if key.contains("base64")
                || key.ends_with("b64")
                || matches!(key.as_str(), "binary" | "bytes" | "data")
                || data.starts_with("data:")
                || data
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+/=-_".contains(&b))
            {
                *value = json!({"omitted":"Binary payload omitted","encodedLength":data.len()});
            }
        }
        _ => {}
    }
}
async fn plugin_action(
    State(app): State<App>,
    axum::extract::Path((id, action)): axum::extract::Path<(String, String)>,
    axum::Extension(bound): axum::Extension<Target>,
    Json(mut body): Json<ActionRequest>,
) -> Reply<Value> {
    body.target.bind(bound);
    let (plan, blind) = if let Some(run) = &body.target.run_id {
        let runs = app.runs.lock().unwrap();
        let log = &runs.get(run).ok_or_else(forbidden)?.log;
        body.target.space_dir = Some(log.space_dir.clone());
        (
            log.access_mode == Some(AgentAccessMode::Plan),
            log.blind_mode,
        )
    } else {
        (false, false)
    };
    let dir = body.target.dir(&app);
    let mut result = app
        .plugins
        .run_checked_action(
            &id,
            &action,
            body.params.unwrap_or_else(|| json!({})),
            (!dir.is_empty()).then_some(dir),
            |spec| {
                (!plan || spec.is_some_and(|a| a.read_only))
                    && (!blind || spec.is_some_and(|a| !a.touches_media))
            },
        )
        .await
        .map_err(bad)?
        .ok_or_else(forbidden)?;
    // Plugins may echo the host request, including its private config.
    if let Some(object) = result.as_object_mut() {
        for key in ["config", "settingsSchema", "path"] {
            object.remove(key);
        }
    }
    summarize_binary("", &mut result);
    Ok(Json(result))
}
async fn tool_guide(
    State(app): State<App>,
    Query(mut target): Query<Target>,
    axum::Extension(bound): axum::Extension<Target>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<Value>, StatusCode> {
    target.bind(bound);
    let local = store::local_only(&target.dir(&app)).unwrap_or(false);
    let discovery = app.plugins.discovery_for_policy(local);
    let id = app.cloud_alias(Some(&id)).unwrap_or(id);
    if !discovery.contracts.contains_key(&id) {
        return Err(StatusCode::NOT_FOUND);
    }
    if let Some(guide) = discovery.panel_guides.get(&id) {
        return Ok(Json(json!({"operationId":id,"guide":guide})));
    }
    let guide = app
        .plugins
        .prompt_guide(&id, q.get("key").map(String::as_str))
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(json!({"operationId":id,"guide":guide})))
}
async fn generate(
    State(app): State<App>,
    axum::Extension(bound): axum::Extension<Target>,
    Json(mut g): Json<RequestImage>,
) -> Result<Json<CanvasArtifact>, Response> {
    let blind = g
        .target
        .authorize_write(&app, bound)
        .map_err(IntoResponse::into_response)?;
    if let Some(guide) = g.options.model_id.as_deref().and_then(|m| {
        app.plugins
            .resolve_prompt_guide(m, g.options.params.as_ref())
    }) {
        if g.options.guide_rev.as_deref() != Some(&guide.revision) {
            return Err((StatusCode::CONFLICT,Json(json!({"error":"prompt_guide_required","guideRev":guide.revision,"guide":guide}))).into_response());
        }
    }
    let dir = g.target.dir(&app);
    let run = g.target.run_id;
    let pid = run.as_ref().map(|run| {
        let pid = id();
        let opt = &g.options;
        app.emit_pending(
            run,
            &pid,
            &dir,
            opt.parent_ids.clone().unwrap_or_default(),
            opt.prompt.chars().take(80).collect(),
            Some(app.generation_method(opt.model_id.as_deref())),
            opt.stage,
        );
        pid
    });
    let section = g
        .options
        .section_id
        .clone()
        .filter(|_| g.options.target_x.is_none() && g.options.target_y.is_none());
    // Dropping a timed-out PTC future must also release its pending card.
    struct PendingGuard<'a>(&'a Backend, &'a str, &'a str);
    impl Drop for PendingGuard<'_> {
        fn drop(&mut self) {
            self.0.finish_pending(self.1, self.2, None);
        }
    }
    let guard = run
        .as_deref()
        .zip(pid.as_deref())
        .map(|(r, p)| PendingGuard(&app, r, p));
    let request = app.generate_with_run(&dir, g.options, true, run.clone(), pid.clone(), blind);
    let result = match section {
        Some(id) => crate::store::GENERATION_SECTION.scope(id, request).await,
        None => request.await,
    };
    match result {
        Ok(mut a) => {
            app.notify(run.clone(), pid.clone(), &a);
            if blind {
                redact_artifact(&mut a);
            }
            Ok(Json(a))
        }
        Err(e) => {
            drop(guard);
            Err(bad(e).into_response())
        }
    }
}

async fn panel_entry(
    State(app): State<App>,
    axum::extract::Path((nonce, plugin, panel)): axum::extract::Path<(String, String, String)>,
) -> Result<axum::response::Redirect, StatusCode> {
    if nonce != app.ui_nonce {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(axum::response::Redirect::temporary(
        &app.panel_url(&plugin, &panel)
            .map_err(|_| StatusCode::NOT_FOUND)?,
    ))
}
async fn panel_asset(
    State(app): State<App>,
    uri: axum::http::Uri,
    axum::extract::Path((nonce, plugin, panel, asset)): axum::extract::Path<(
        String,
        String,
        String,
        String,
    )>,
) -> Result<Response, StatusCode> {
    let missing = StatusCode::NOT_FOUND;
    if nonce != app.ui_nonce || !plugins::safe_asset(&asset) {
        return Err(missing);
    }
    // A colon cannot occur in a manifest panel ID. Relative assets retain the UI nonce.
    let (dir, entry) = match panel.split_once(':') {
        Some((kind @ ("widget" | "popover" | "card-renderer"), widget)) => {
            let (dir, entry, _) = if kind == "card-renderer" {
                app.renderer(&plugin, widget)
            } else {
                app.widget(&plugin, widget, kind == "popover")
            }
            .ok_or(missing)?;
            if entry.file_name().and_then(|n| n.to_str()) == Some(asset.as_str()) {
                let query =
                    Query::<HashMap<String, String>>::try_from_uri(&uri).map_err(|_| missing)?;
                if query.get("token") != Some(&app.ui_nonce) {
                    return Err(missing);
                }
            }
            (dir, entry)
        }
        _ => app.panel(&plugin, &panel).ok_or(missing)?,
    };
    let dir = dir.canonicalize().map_err(|_| missing)?;
    let root = dir
        .join(entry.parent().ok_or(missing)?)
        .canonicalize()
        .map_err(|_| missing)?;
    if !root.starts_with(&dir) {
        return Err(missing);
    }
    let file = root.join(&asset).canonicalize().map_err(|_| missing)?;
    if !file.starts_with(&root) || !file.is_file() {
        return Err(missing);
    }
    let mime = match file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "webp" => "image/webp",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "json" => "application/json",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "glb" => "model/gltf-binary",
        "gltf" => "model/gltf+json",
        "wasm" => "application/wasm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "ogg" => "audio/ogg",
        "flac" => "audio/flac",
        "glsl" | "frag" | "vert" | "wgsl" | "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    };
    let data = tokio::fs::read(file).await.map_err(|_| missing)?;
    let csp = concat!(
        "default-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; ",
        "script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; worker-src 'self' blob:; connect-src 'self' data: blob:; img-src 'self' data: blob:; media-src 'self' data: blob:; ",
        "form-action 'none'; base-uri 'none'; object-src 'none'; frame-src 'none';"
    );
    Ok((
        [
            ("Content-Type", mime),
            ("Cache-Control", "no-store"),
            ("X-Content-Type-Options", "nosniff"),
            ("Referrer-Policy", "no-referrer"),
            ("Content-Security-Policy", csp),
        ],
        data,
    )
        .into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PluginCommitRequest {
    #[serde(default)]
    paths: Vec<PathBuf>,
    path: Option<PathBuf>,
    space_dir: Option<String>,
    label: Option<String>,
    prompt: Option<String>,
    method: Option<String>,
    model: Option<String>,
    stage: Option<ArtifactStage>,
    metadata: Option<Value>,
    #[serde(default)]
    remove_source: bool,
}

fn commit_plugin_files(
    store: &Store,
    plugin: String,
    mut req: PluginCommitRequest,
) -> anyhow::Result<()> {
    let dir = req
        .space_dir
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| store.active());
    anyhow::ensure!(!dir.trim().is_empty(), "No active Space");
    if req.paths.is_empty() {
        req.paths.extend(req.path);
    }
    let count = req.paths.len();
    anyhow::ensure!(count > 0, "Missing path or paths");
    let mut recipe = ArtifactRecipe {
        created_by: "user".into(),
        plugin_id: Some(plugin),
        prompt: req.prompt,
        method: req.method,
        model: req.model,
        stage: req.stage,
        metadata: req.metadata,
        ..Default::default()
    };
    let mut import = Import {
        label: req.label,
        ..Default::default()
    };
    for (index, path) in req.paths.iter().enumerate() {
        if count > 1 {
            let meta = recipe.metadata.get_or_insert_with(|| json!({}));
            anyhow::ensure!(meta.is_object(), "Batch metadata must be an object");
            meta["batchIndex"] = json!(index);
            meta["batchCount"] = json!(count);
        }
        import.recipe = Some(recipe.clone());
        let art = store.file(&dir, path, import.clone())?;
        import.x = Some(art.x + art.w + 24.);
        import.y = Some(art.y);
        if req.remove_source {
            std::fs::remove_file(path)?;
        }
    }
    Ok(())
}

// Invoke the same handlers as HTTP, with the authenticated target pinned even
// when the caller has no parent run. Never accept routing fields from JS.
pub(crate) async fn ptc_call(
    app: App,
    target: Target,
    tool: &str,
    args: Value,
) -> anyhow::Result<Value> {
    use anyhow::{anyhow, ensure};
    use axum::{extract::Path, Extension};
    let state = State(app.clone());
    let bound = Extension(target.clone());
    let query = Query(target.clone());
    let string = |i: usize| {
        args[i]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("Expected string argument {}", i + 1))
    };
    let options = |i: usize| -> anyhow::Result<Value> {
        let mut v = args[i].clone();
        if v.is_null() {
            v = json!({});
        }
        let obj = v
            .as_object_mut()
            .ok_or_else(|| anyhow!("Expected options object"))?;
        obj.insert("spaceDir".into(), json!(target.space_dir));
        obj.insert("runId".into(), json!(target.run_id));
        Ok(v)
    };
    let response = match tool {
        "canvas.graph" => canvas_graph(
            state,
            bound,
            query,
            Query(serde_json::from_value(
                args.get(0)
                    .filter(|x| !x.is_null())
                    .cloned()
                    .unwrap_or(json!({})),
            )?),
        )
        .await
        .into_response(),
        "canvas.inspect" => {
            let ids: Vec<String> = serde_json::from_value(args[0].clone())?;
            ensure!((1..=10).contains(&ids.len()), "Expected 1 to 10 IDs");
            canvas_inspect(
                state,
                bound,
                query,
                Query(InspectQuery { ids: ids.join(",") }),
            )
            .await
            .into_response()
        }
        "canvas.arrange" => {
            let moves: Vec<Move> = serde_json::from_value(args[0].clone())?;
            batch_move(
                state,
                bound,
                Json(LayoutRequest {
                    target,
                    artifacts: moves.clone(),
                    notes: moves.clone(),
                    sections: moves,
                }),
            )
            .await
            .into_response()
        }
        "canvas.delete" => {
            let ids: Vec<String> = serde_json::from_value(args[0].clone())?;
            delete_canvas(
                state,
                bound,
                Json(DeleteRequest {
                    target,
                    artifact_ids: ids.clone(),
                    note_ids: ids.clone(),
                    section_ids: ids,
                }),
            )
            .await
            .into_response()
        }
        "canvas.section" => {
            let mut opts = options(1)?;
            opts["title"] = json!(string(0)?);
            section(state, bound, Json(serde_json::from_value(opts)?))
                .await
                .into_response()
        }
        "canvas.note" => {
            let mut opts = options(1)?;
            let text = string(0)?;
            opts["text"] = json!(match opts["title"].as_str() {
                Some(title) => format!("{title}\n{text}"),
                None => text,
            });
            note(state, bound, Json(serde_json::from_value(opts)?))
                .await
                .into_response()
        }
        "canvas.commit" => {
            let mut opts = options(1)?;
            opts["path"] = json!(string(0)?);
            opts["pendingId"] = Value::Null;
            commit(state, bound, Json(serde_json::from_value(opts)?))
                .await
                .into_response()
        }
        "tools.list" => tool_list(state, bound, query).await.into_response(),
        "tools.describe" => {
            let id = string(0)?;
            let guide = tool_guide(
                state.clone(),
                query.clone(),
                bound.clone(),
                Path(id.clone()),
                Query(HashMap::new()),
            )
            .await
            .ok();
            let mut detail = ptc_json(
                tool_detail(state, bound.clone(), query, Path(id.clone()))
                    .await
                    .into_response(),
            )
            .await;
            if detail.is_err() {
                detail = ptc_json(
                    plugin_detail(
                        State(app),
                        Path(id),
                        Query(PluginQuery { full: true }),
                        bound,
                        Query(target),
                    )
                    .await
                    .into_response(),
                )
                .await;
            }
            let mut detail = detail?;
            if let Some(Json(g)) = guide {
                detail["guide"] = g["guide"].clone();
            }
            return Ok(detail);
        }
        "plugin.action" => plugin_action(
            state,
            Path((string(0)?, string(1)?)),
            bound,
            Json(ActionRequest {
                target,
                params: args.get(2).cloned(),
            }),
        )
        .await
        .into_response(),
        "generate" => {
            let mut opts = options(0)?;
            for (key, field) in [
                ("model", "modelId"),
                ("aspect", "aspectRatio"),
                ("resolution", "imageSize"),
                ("refs", "parentIds"),
                ("label", "summary"),
            ] {
                if let Some(v) = opts.as_object_mut().unwrap().remove(key) {
                    opts[field] = v;
                }
            }
            generate(state, bound, Json(serde_json::from_value(opts)?))
                .await
                .into_response()
        }
        _ => {
            ensure!(
                app.settings.config()?.harness.delegation != settings::DelegationMode::Off,
                "Swarm delegation disabled"
            );
            ensure!(
                target.run_id.is_some() || tool == "swarm.profiles",
                "Missing parent run"
            );
            match tool {
                "swarm.profiles" => swarm::profiles(state).await.into_response(),
                "swarm.spawn" => {
                    swarm::spawn(state, bound, Json(serde_json::from_value(options(0)?)?))
                        .await
                        .into_response()
                }
                "swarm.status" => swarm::status(
                    state,
                    bound,
                    Query(serde_json::from_value(
                        json!({"ids":args[0].as_str().unwrap_or_default()}),
                    )?),
                )
                .await
                .into_response(),
                "swarm.wait" => swarm::wait(
                    state,
                    bound,
                    Json(serde_json::from_value(json!({"workerIds":args[0]}))?),
                )
                .await
                .into_response(),
                _ => anyhow::bail!("Unknown tool"),
            }
        }
    };
    ptc_json(response).await
}
async fn ptc_json(response: Response) -> anyhow::Result<Value> {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await?;
    anyhow::ensure!(
        status.is_success(),
        "{status} {}",
        String::from_utf8_lossy(&bytes)
    );
    Ok(serde_json::from_slice(&bytes)?)
}
