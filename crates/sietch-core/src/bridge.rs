use crate::{
    settings::Settings,
    store::{id, Store},
    *,
};
use axum::{
    extract::{Query, Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::Response,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::sync::oneshot;
pub struct Backend {
    pub store: Store,
    pub settings: Settings,
    pub url: String,
    pub token: String,
    pub(crate) emit: Arc<dyn Fn(AgentEvent) + Send + Sync>,
    pub(crate) runs: Mutex<HashMap<String, (String, oneshot::Sender<()>)>>,
}
type App = Arc<Backend>;
impl Backend {
    pub async fn start(
        store: Store,
        settings: Settings,
        emit: Arc<dyn Fn(AgentEvent) + Send + Sync>,
    ) -> anyhow::Result<App> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let app = Arc::new(Self {
            store,
            settings,
            emit,
            url: format!("http://{}", listener.local_addr()?),
            token: id(),
            runs: Default::default(),
        });
        let router = Router::new()
            .route("/context", get(context))
            .route("/commit", post(commit))
            .route("/note", post(note))
            .route("/generate", post(generate))
            .layer(middleware::from_fn_with_state(app.clone(), auth))
            .with_state(app.clone());
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok(app)
    }
    fn notify(&self, run: Option<String>, a: &CanvasArtifact) {
        if let Some(run_id) = run {
            if self.runs.lock().unwrap().contains_key(&run_id) {
                (self.emit)(AgentEvent::ArtifactCommitted {
                    run_id,
                    artifact: a.clone(),
                })
            }
        }
    }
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
                app.runs.lock().unwrap().get(id).map(|(dir, _)| dir.clone())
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
struct Commit {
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
    c.options.recipe = Some(ArtifactRecipe {
        created_by: "agent".into(),
        model: c.model,
        prompt: c.prompt,
        command: c.command,
        ..Default::default()
    });
    let a = app
        .store
        .file(&d, &PathBuf::from(&d).join(c.path), c.options)
        .map_err(bad)?;
    app.notify(c.target.run_id, &a);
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
async fn generate(State(app): State<App>, Json(g): Json<RequestImage>) -> Reply<CanvasArtifact> {
    let a = app
        .generate(&g.target.dir(&app), g.options, true)
        .await
        .map_err(bad)?;
    app.notify(g.target.run_id, &a);
    Ok(Json(a))
}
