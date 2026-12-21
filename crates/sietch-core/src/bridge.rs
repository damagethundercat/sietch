use crate::{
    settings::Settings,
    store::{id, Store},
    *,
};
use axum::{
    extract::{Query, Request, State},
    http::StatusCode,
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

pub struct Backend {
    pub plugins: Arc<plugins::PluginManager>,
    pub store: Store,
    pub settings: Settings,
    pub url: String,
    pub token: String,
    pub(crate) emit: Arc<dyn Fn(AgentEvent) + Send + Sync>,
    pub(crate) announced: Mutex<HashMap<String, u64>>,
    pub(crate) attached: Mutex<HashMap<String, HashSet<String>>>,
    pub(crate) runs: Mutex<HashMap<String, runs::Active>>,
}
type App = Arc<Backend>;
impl Backend {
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
            plugins,
            store,
            settings,
            emit,
            url: format!("http://{}", listener.local_addr()?),
            token: id(),
            announced: Default::default(),
            attached: Default::default(),
            runs: Default::default(),
        });
        let router = Router::new()
            .route("/tools", get(tool_list))
            .route("/tools/{id}", get(tool_detail))
            .route("/tools/{id}/options/{key}", get(tool_options))
            .route("/plugins", get(plugin_list))
            .route("/plugins/{plugin_id}", get(plugin_detail))
            .route("/plugins/{plugin_id}/{action}", post(plugin_action))
            .route("/context", get(context))
            .route("/pending", post(pending))
            .route("/commit", post(commit))
            .route("/note", post(note))
            .route("/generate", post(generate))
            .layer(middleware::from_fn(utf8_json))
            .layer(middleware::from_fn_with_state(app.clone(), auth))
            .with_state(app.clone());
        tokio::task::spawn_blocking(crate::codex::warm_local_tools);
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok(app)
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
async fn auth(State(app): State<App>, req: Request, next: Next) -> Result<Response, StatusCode> {
    if req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        != Some(format!("Bearer {}", app.token).as_str())
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(next.run(req).await)
}
type Reply<T> = Result<Json<T>, (StatusCode, String)>;
fn bad(e: anyhow::Error) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, e.to_string())
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Target {
    space_dir: Option<String>,
    run_id: Option<String>,
}
impl Target {
    fn dir(&self, app: &Backend) -> String {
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
async fn context(State(app): State<App>, Query(t): Query<Target>) -> Reply<Value> {
    let b = app.store.board(&t.dir(&app)).map_err(bad)?;
    let s = app.store.selection(&b.space_dir).map_err(bad)?;
    let arts: Vec<_> = s
        .artifact_ids
        .iter()
        .filter_map(|id| b.artifacts.iter().find(|a| a.id == *id))
        .collect();
    let notes: Vec<_> = s
        .note_ids
        .iter()
        .filter_map(|id| b.notes.iter().find(|a| a.id == *id))
        .collect();
    Ok(Json(
        json!({"boardTitle":b.title,"spaceDir":b.space_dir,"scratchDir":b.scratch_dir,"selectedArtifacts":arts,"selectedNotes":notes,"allArtifacts":b.artifacts,"allNotes":b.notes}),
    ))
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
async fn pending(State(app): State<App>, Json(p): Json<Pending>) -> Reply<Value> {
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
struct Commit {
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
async fn commit(State(app): State<App>, Json(mut c): Json<Commit>) -> Reply<CanvasArtifact> {
    let d = c.target.dir(&app);
    if c.target.run_id.is_none() {
        if let Some(pid) = &c.pending_id {
            c.target.run_id = app.pending_run(&d, pid);
        }
    }
    let provider = c.target.run_id.as_ref().and_then(|id| {
        app.runs.lock().unwrap().get(id).map(|r| {
            match r.log.provider {
                AgentProvider::Codex => "codex",
                AgentProvider::Antigravity => "antigravity",
            }
            .into()
        })
    });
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
        provider,
        method: c.method,
        summary: c.summary,
        stage: c.stage,
        run_id: c.target.run_id.clone(),
        prompt: c.prompt,
        command: c.command,
        ..Default::default()
    });
    let a = app
        .store
        .file(&d, &PathBuf::from(&d).join(c.path), c.options)
        .map_err(|e| {
            if let (Some(run), Some(pid)) = (&c.target.run_id, &c.pending_id) {
                app.finish_pending(run, pid, None)
            }
            bad(e)
        })?;
    app.notify(c.target.run_id, c.pending_id, &a);
    Ok(Json(a))
}
#[derive(Deserialize)]
struct Note {
    #[serde(flatten)]
    target: Target,
    text: String,
    x: Option<f64>,
    y: Option<f64>,
}
async fn note(State(app): State<App>, Json(n): Json<Note>) -> Reply<CanvasNote> {
    app.store
        .note(
            &n.target.dir(&app),
            Move {
                x: n.x.unwrap_or(80.),
                y: n.y.unwrap_or(80.),
                ..Default::default()
            },
            n.text,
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
async fn plugin_list(State(app): State<App>, Query(q): Query<PluginQuery>) -> Response {
    cached_json(&app.plugins.discovery().plugins[q.full as usize])
}
async fn plugin_detail(
    State(app): State<App>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Query(q): Query<PluginQuery>,
) -> Result<Response, StatusCode> {
    let cache = app.plugins.discovery();
    Ok(cached_json(
        &cache.details.get(&id).ok_or(StatusCode::NOT_FOUND)?[q.full as usize],
    ))
}
async fn tool_list(State(app): State<App>) -> Response {
    cached_json(&app.plugins.discovery().tools)
}
async fn tool_detail(
    State(app): State<App>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Response, StatusCode> {
    app.plugins
        .discovery()
        .contracts
        .get(&id)
        .map(cached_json)
        .ok_or(StatusCode::NOT_FOUND)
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
) -> Result<Json<Value>, StatusCode> {
    app.plugins
        .discovery()
        .search(
            &id,
            &key,
            &q.q,
            q.limit.unwrap_or(20).clamp(1, 200) as usize,
        )
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}
async fn plugin_action(
    State(app): State<App>,
    axum::extract::Path((id, action)): axum::extract::Path<(String, String)>,
    Json(body): Json<ActionRequest>,
) -> Reply<Value> {
    let dir = body.target.dir(&app);
    app.plugins
        .run_action(
            &id,
            &action,
            body.params.unwrap_or_else(|| json!({})),
            (!dir.is_empty()).then_some(dir),
        )
        .await
        .map(|mut result| {
            // Plugins may echo the host request, including its private config.
            if let Some(object) = result.as_object_mut() {
                for key in ["config", "settingsSchema", "path"] {
                    object.remove(key);
                }
            }
            Json(result)
        })
        .map_err(bad)
}
async fn generate(State(app): State<App>, Json(g): Json<RequestImage>) -> Reply<CanvasArtifact> {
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
    match app
        .generate_with_run(&dir, g.options, true, run.clone(), pid.clone())
        .await
    {
        Ok(a) => {
            app.notify(run, pid, &a);
            Ok(Json(a))
        }
        Err(e) => {
            if let (Some(run), Some(pid)) = (run, pid) {
                app.finish_pending(&run, &pid, None)
            }
            Err(bad(e))
        }
    }
}
