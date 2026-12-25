use super::*;
use axum::{
    extract::{DefaultBodyLimit, Path as Route, Query, Request, State},
    http::{header, Method, StatusCode},
    middleware::{self, Next},
    response::{
        sse::{Event, Sse},
        IntoResponse, Response,
    },
    routing::{delete, get, post},
    Json, Router,
};
use futures_util::stream;
use serde::Deserialize;
use std::{convert::Infallible, net::Ipv4Addr, time::Duration};
use tokio::{net::TcpListener, task::JoinHandle, time};
type ApiResult = std::result::Result<Json<V>, (StatusCode, String)>;
#[derive(Default)]
pub struct Server {
    task: Option<JoinHandle<()>>,
}
impl Server {
    pub async fn describe(&mut self, state: &Shared, config: &V) -> V {
        let port = match &config["bridgePort"] {
            V::Null => 47621,
            p => p
                .as_u64()
                .and_then(|v| u16::try_from(v).ok())
                .or_else(|| p.as_str()?.parse().ok())
                .unwrap_or(0),
        };
        let root = state.lock().unwrap().root.clone();
        let token = files::token(&root, config);
        let detail = token.as_ref().ok().cloned();
        let result = async {
            let token = token?;
            ensure!(port >= 1024, "Port must be 1024..65535");
            self.start(state, port, token).await
        }
        .await;
        if result.is_err() {
            self.stop(state).await;
        }
        prompt::describe(
            &state.lock().unwrap(),
            port,
            detail.as_deref(),
            result.err().map(|e| e.to_string()),
        )
    }
    pub async fn start(&mut self, state: &Shared, port: u16, token: String) -> Result<()> {
        {
            let s = state.lock().unwrap();
            if self.task.as_ref().is_some_and(|t| !t.is_finished())
                && s.port == port
                && s.token == token
            {
                return Ok(());
            }
        }
        self.detach(state).await;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let mut s = state.lock().unwrap();
        s.port = listener.local_addr()?.port();
        s.token = token;
        let app = Router::new()
            .route("/api/health", get(health))
            .route("/api/state", get(snapshot))
            .route("/api/events", get(events))
            .route("/api/prompts/{id}/references/{index}", get(reference))
            .route("/api/prompts/{id}/filled", post(filled))
            .route("/api/prompts/{id}", delete(remove))
            .route("/api/commit", post(commit))
            .layer(DefaultBodyLimit::max(LIMIT))
            .layer(middleware::from_fn_with_state(
                (state.clone(), s.epoch),
                guard,
            ))
            .with_state(state.clone());
        self.task = Some(tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, app).await {
                eprintln!("Bridge stopped: {e}");
            }
        }));
        Ok(())
    }
    async fn detach(&mut self, state: &Shared) {
        {
            let mut s = state.lock().unwrap();
            s.epoch += 1;
            s.port = 0;
            s.token.clear();
            s.clients = 0;
            s.seen = None;
            s.changed();
        }
        if let Some(handle) = self.task.take() {
            handle.abort();
            let _ = handle.await;
        }
    }
    pub async fn stop(&mut self, state: &Shared) {
        self.detach(state).await;
    }
}

#[derive(Deserialize)]
struct Auth {
    token: String,
}
async fn guard(State((state, epoch)): State<(Shared, u64)>, req: Request, next: Next) -> Response {
    let origin = req.headers().get(header::ORIGIN).cloned();
    if let Some(h) = &origin {
        let valid = h
            .to_str()
            .ok()
            .and_then(|o| o.strip_prefix("chrome-extension://"))
            .is_some_and(|id| {
                !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            });
        if !valid || req.headers().get_all(header::ORIGIN).iter().count() != 1 {
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    let mut res = if req.method() == Method::OPTIONS {
        (
            StatusCode::NO_CONTENT,
            [
                (
                    header::ACCESS_CONTROL_ALLOW_HEADERS,
                    "Content-Type, X-Sietch-Bridge-Token",
                ),
                (
                    header::ACCESS_CONTROL_ALLOW_METHODS,
                    "GET, POST, DELETE, OPTIONS",
                ),
                (header::ACCESS_CONTROL_MAX_AGE, "600"),
            ],
        )
            .into_response()
    } else {
        let authorized = {
            let mut s = state.lock().unwrap();
            let ok = s.epoch == epoch
                && !s.token.is_empty()
                && (req
                    .headers()
                    .get("X-Sietch-Bridge-Token")
                    .is_some_and(|h| h.as_bytes() == s.token.as_bytes())
                    || Query::<Auth>::try_from_uri(req.uri()).is_ok_and(|q| q.token == s.token));
            if ok {
                let connected = s.connected();
                s.seen = Some(Utc::now());
                if !connected {
                    s.changed();
                }
            }
            ok
        };
        if !authorized {
            StatusCode::UNAUTHORIZED.into_response()
        } else if req
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .is_some_and(|n| n > LIMIT as u64)
        {
            StatusCode::PAYLOAD_TOO_LARGE.into_response()
        } else {
            next.run(req).await
        }
    };
    if let Some(h) = origin {
        res.headers_mut()
            .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, h);
    }
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-cache"),
    );
    res
}
async fn health(State(state): State<Shared>) -> Json<V> {
    let s = state.lock().unwrap();
    Json(
        json!({"ok":true,"plugin":"midjourney-bridge","version":VERSION,"port":s.port,"extensionConnected":s.connected(),"queuedCount":s.queued()}),
    )
}
async fn snapshot(State(state): State<Shared>) -> Json<V> {
    Json(state.lock().unwrap().snapshot())
}

struct Client {
    state: Shared,
    epoch: u64,
    changes: watch::Receiver<()>,
    timer: time::Interval,
    initial: bool,
}
impl Drop for Client {
    fn drop(&mut self) {
        let mut s = self.state.lock().unwrap();
        if s.epoch == self.epoch {
            s.clients -= 1;
            if !s.connected() {
                s.changed();
            }
        }
    }
}
async fn events(State(state): State<Shared>) -> Response {
    let client = {
        let mut s = state.lock().unwrap();
        s.clients += 1;
        let period = Duration::from_secs(15);
        Client {
            state: state.clone(),
            epoch: s.epoch,
            changes: s.changes.subscribe(),
            timer: time::interval_at(time::Instant::now() + period, period),
            initial: true,
        }
    };
    let stream = stream::unfold(client, |mut c| async move {
        let ping = if c.initial {
            c.initial = false;
            false
        } else {
            tokio::select! {_ = c.changes.changed()=>false,_ = c.timer.tick()=>true}
        };
        let event = {
            let s = c.state.lock().unwrap();
            if s.epoch != c.epoch {
                return None;
            }
            if ping {
                Event::default()
                    .event("ping")
                    .data(json!({"ts":Utc::now().to_rfc3339()}).to_string())
            } else {
                Event::default()
                    .event("state")
                    .data(s.snapshot().to_string())
            }
        };
        Some((Ok::<_, Infallible>(event), c))
    });
    Sse::new(stream).into_response()
}
async fn reference(
    State(state): State<Shared>,
    Route((id, i)): Route<(String, usize)>,
) -> Response {
    let s = state.lock().unwrap();
    if let Some(j) = s.find(&id) {
        let item = &s.prompts[j];
        if let Some(bytes) = item.references.get(i) {
            let mime = item.public["references"][i]["mimeType"].as_str().unwrap();
            return ([(header::CONTENT_TYPE, mime)], bytes.clone()).into_response();
        }
    }
    StatusCode::NOT_FOUND.into_response()
}
fn lookup(s: &Bridge, id: &str) -> std::result::Result<usize, (StatusCode, String)> {
    s.find(id)
        .ok_or_else(|| (StatusCode::NOT_FOUND, "Unknown prompt".into()))
}
async fn filled(State(state): State<Shared>, Route(id): Route<String>) -> ApiResult {
    let mut s = state.lock().unwrap();
    let i = lookup(&s, &id)?;
    if s.prompts[i].public["status"] != "filled" {
        s.prompts[i].public["status"] = json!("filled");
        s.changed();
    }
    Ok(Json(json!({"ok":true})))
}
async fn remove(State(state): State<Shared>, Route(id): Route<String>) -> ApiResult {
    let mut s = state.lock().unwrap();
    let i = lookup(&s, &id)?;
    s.prompts.remove(i);
    s.changed();
    Ok(Json(json!({"ok":true})))
}
async fn commit(State(state): State<Shared>, Json(body): Json<V>) -> ApiResult {
    tokio::task::spawn_blocking(move || files::commit(state, body))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))
}
