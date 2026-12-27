use anyhow::{ensure, Context, Result};
use axum::{
    extract::{
        ws::{Message, WebSocket},
        DefaultBodyLimit, Path, Query, Request, State, WebSocketUpgrade,
    },
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use sietch_core::{
    daemon_client::{DaemonClient, Discovery},
    host::{HostEvent, HostRuntime},
    local_daemon::build_id,
    settings::Settings,
};
use std::{fs, io, net::IpAddr, path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    net::TcpListener,
    sync::{broadcast::error::RecvError, watch},
};
use uuid::Uuid;

mod remote;
struct Server {
    remote: Arc<remote::RemoteController>,
    host: HostRuntime,
    token: String,
    stop: watch::Sender<bool>,
}
type Shared = Arc<Server>;

fn remove_record(path: &std::path::Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
fn main() -> Result<()> {
    // Before the runtime starts threads: this updates the process PATH.
    sietch_core::settings::hydrate_login_shell_path();
    let runtime = tokio::runtime::Runtime::new()?;
    let result = runtime.block_on(run());
    // Do not let a blocking worker extend the bounded server drain.
    runtime.shutdown_background();
    result
}
async fn run() -> Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    let command = if args.peek().is_some_and(|s| !s.starts_with('-')) {
        args.next().unwrap()
    } else {
        "run".into()
    };
    let action = if command == "remote" {
        args.next().context("Expected status, enable or disable")?
    } else {
        String::new()
    };
    let mut relay = None;
    let mut relay_secret = None;
    let mut ttl = 300u64;
    let mut home = None;
    let mut addr: IpAddr = "127.0.0.1".parse()?;
    let mut port = None;
    let mut json_output = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--home" => {
                home = Some(PathBuf::from(
                    args.next().context("Expected home directory")?,
                ))
            }
            "--host" if command == "run" => addr = args.next().context("Expected IP")?.parse()?,
            "--relay" if action == "enable" => {
                relay = Some(args.next().context("Expected relay URL")?)
            }
            "--relay-secret" if action == "enable" => {
                relay_secret = Some(args.next().context("Expected relay secret")?)
            }
            "--ttl" if command == "pair" => ttl = args.next().context("Expected TTL")?.parse()?,
            "--port" if command == "run" || command == "remote" => {
                port = Some(args.next().context("Expected port")?.parse::<u16>()?)
            }
            "--json" if command == "status" => json_output = true,
            _ => anyhow::bail!("Invalid option {arg}"),
        }
    }
    let settings = match home {
        Some(dir) => Settings::new(std::path::absolute(dir)?),
        None => Settings::home()?,
    };
    let dir = settings.dir().to_owned();
    match command.as_str() {
        "status" | "stop" => {
            let client = DaemonClient::read(&dir).context("No daemon discovery record")?;
            client.verify().await?;
            if command == "stop" {
                client.shutdown_and_wait(&dir).await?
            } else if json_output {
                println!("{}", json!(client.info))
            } else {
                println!(
                    "sietchd {} running at {} (PID {})",
                    client.info.version, client.info.url, client.info.pid
                )
            }
            return Ok(());
        }
        "pair" | "remote" => {
            let client = DaemonClient::read(&dir).context("Start sietchd first")?;
            client.verify().await?;
            let (method, mut params) = match (command.as_str(), action.as_str()) {
                ("pair", _) => ("create_pairing_offer", json!({"ttlSecs":ttl})),
                (_, "status") => ("get_remote_daemon_status", json!({})),
                (_, "enable" | "disable") => (
                    "set_remote_access",
                    json!({"enabled":action=="enable","port":port}),
                ),
                _ => anyhow::bail!("Expected status, enable or disable"),
            };
            if let Some(url) = relay {
                params["relayUrl"] = if url.is_empty() {
                    Value::Null
                } else {
                    Value::String(url)
                };
            }
            if let Some(secret) = relay_secret {
                params["relaySecret"] = Value::String(secret);
            }
            let v = client
                .call(method, params)
                .await
                .map_err(anyhow::Error::msg)?;
            if command == "pair" {
                println!(
                    "{}\nExpires {}",
                    v["offerUri"].as_str().unwrap(),
                    v["expiresAt"]
                )
            } else {
                println!("{v}")
            }
            return Ok(());
        }
        "run" => {}
        _ => anyhow::bail!("Usage: sietchd [run|status|stop] [--home DIR]"),
    }
    ensure!(addr.is_loopback(), "Phase 1 requires a loopback address");
    fs::create_dir_all(&dir)?;
    if let Ok(client) = DaemonClient::read(&dir) {
        if client.health().await.is_ok() {
            println!("sietchd already running at {}", client.info.url);
            return Ok(());
        }
    }
    // Serialize competing launches even before the first discovery record is published.
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("daemon.lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => {
            println!("sietchd already running or starting");
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    }
    let record = dir.join("daemon.json");
    remove_record(&record)?;
    let listener = match TcpListener::bind((addr, port.unwrap_or(4789))).await {
        Err(e) if port.is_none() && e.kind() == std::io::ErrorKind::AddrInUse => {
            TcpListener::bind((addr, 0)).await?
        }
        other => other?,
    };
    let url = format!("http://{}", listener.local_addr()?);
    let mut host = HostRuntime::start(settings, url).await?;
    host.info.build_id = Some(build_id(&std::env::current_exe()?)?);
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let file = tempfile::NamedTempFile::new_in(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    serde_json::to_writer(
        &file,
        &Discovery {
            info: host.info.clone(),
            token: token.clone(),
        },
    )?;
    let (stop, mut rx) = watch::channel(false);
    let remote = remote::RemoteController::new(dir.clone())?;
    host.remote = Some(remote.clone());
    let state = Arc::new(Server {
        host,
        token,
        stop,
        remote: remote.clone(),
    });
    remote.start(&state)?;
    let app = Router::new()
        .route(
            "/api/info",
            get(async |State(s): State<Shared>| Json(s.host.info.clone())),
        )
        .route(
            "/api/rpc/{method}",
            post(rpc).layer(DefaultBodyLimit::max(256 * 1024 * 1024)),
        )
        .route("/api/events", get(events))
        .route("/api/media/{id}", get(media))
        .route(
            "/api/shutdown",
            post(async |State(s): State<Shared>| {
                s.stop.send_replace(true);
                Json(json!({"ok":true}))
            }),
        )
        .layer(middleware::from_fn_with_state(state.clone(), auth))
        .route("/api/health", get(health))
        .with_state(state.clone());
    file.persist(&record)?;
    println!("sietchd listening at {}", state.host.info.url);
    let mut drain = state.stop.subscribe();
    let server = axum::serve(listener, app).with_graceful_shutdown(async move {
        let _ = drain.wait_for(|stop| *stop).await;
    });
    let mut server = std::pin::pin!(std::future::IntoFuture::into_future(server));
    let completed = tokio::select! {
        r=&mut server=>Some(r),
        _=rx.changed()=>None,
        _=interrupt()=>None,
    };
    state.stop.send_replace(true);
    state.remote.shutdown();
    let cleanup = remove_record(&record);
    let drain = async {
        match completed {
            Some(r) => r,
            None => server.await,
        }
    };
    match tokio::time::timeout(Duration::from_secs(3), async {
        tokio::join!(state.host.shutdown(), drain)
    })
    .await
    {
        Ok(((), result)) => result?,
        Err(_) => eprintln!("Shutdown deadline reached, closing remaining connections"),
    }
    Ok(cleanup?)
}
async fn interrupt() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM");
        tokio::select! {_=term.recv()=>{},_=tokio::signal::ctrl_c()=>{}}
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}
async fn auth(State(s): State<Shared>, req: Request, next: Next) -> Response {
    if req
        .headers()
        .get(header::AUTHORIZATION)
        .map(|h| h.as_bytes())
        != Some(format!("Bearer {}", s.token).as_bytes())
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(req).await
}
async fn health(State(s): State<Shared>) -> Json<Value> {
    let i = &s.host.info;
    Json(
        json!({"ok":true,"serverId":i.server_id,"version":i.version,"platform":i.platform,"hostname":i.hostname}),
    )
}
async fn rpc(
    State(s): State<Shared>,
    Path(method): Path<String>,
    params: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Json(params) = match params {
        Ok(p) => p,
        Err(e) => {
            return (e.status(), Json(json!({"ok":false,"error":e.body_text()}))).into_response()
        }
    };
    Json(match s.host.dispatch(&method, params).await {
        Ok(v) => json!({"ok":true,"result":v}),
        Err(e) => json!({"ok":false,"error":e}),
    })
    .into_response()
}
async fn events(State(s): State<Shared>, ws: WebSocketUpgrade) -> Response {
    let mut rx = s.host.subscribe();
    let mut stop = s.stop.subscribe();
    ws.on_upgrade(move |mut socket: WebSocket| async move {
        let mut ping = tokio::time::interval(Duration::from_secs(25));
        loop {
            let frame = tokio::select! {
                _ = stop.wait_for(|v| *v) => break,
                _ = ping.tick() => Message::Ping(Default::default()),
                incoming = socket.recv() => match incoming {
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => continue,
                },
                event = rx.recv() => {
                    let Some(event) = stream_event(event) else { break };
                    let Ok(data) = serde_json::to_string(&event) else { continue };
                    Message::Text(data.into())
                }
            };
            if !matches!(
                tokio::time::timeout(Duration::from_secs(10), socket.send(frame)).await,
                Ok(Ok(()))
            ) {
                break;
            }
        }
    })
}

fn stream_event(event: Result<HostEvent, RecvError>) -> Option<HostEvent> {
    match event {
        Ok(event) => Some(event),
        Err(RecvError::Lagged(_)) => Some(HostEvent::DaemonResync(())),
        Err(RecvError::Closed) => None,
    }
}

#[tokio::test]
async fn lag_signals_resync() {
    let (tx, mut rx) = tokio::sync::broadcast::channel(1);
    for _ in 0..2 {
        let _ = tx.send(HostEvent::PluginsChanged(vec![]));
    }
    assert_eq!(
        json!(stream_event(rx.recv().await)),
        json!({"event":"sietch:daemon-resync","payload":null})
    );
    assert!(matches!(
        stream_event(rx.recv().await),
        Some(HostEvent::PluginsChanged(_))
    ));
}

#[derive(serde::Deserialize)]
struct Media {
    space: String,
    #[serde(default)]
    thumb: u8,
}
async fn media(
    State(s): State<Shared>,
    Path(id): Path<String>,
    Query(q): Query<Media>,
    req: Request,
) -> Result<Response, StatusCode> {
    if q.thumb > 1 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let path = tokio::task::spawn_blocking(move || {
        s.host.backend.store.media_path(&q.space, &id, q.thumb == 1)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .map_err(|_| StatusCode::NOT_FOUND)?;
    let meta = tokio::fs::metadata(&path)
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .unwrap_or_default();
    let etag = format!("W/\"{:x}-{:x}\"", meta.len(), modified.as_nanos());
    let matches = req
        .headers()
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .any(|tag| tag == "*" || tag.trim_start_matches("W/") == &etag[2..]);
    let mut result = if matches {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        tower_http::services::ServeFile::new(path)
            .try_call(req)
            .await
            .map_err(|_| StatusCode::NOT_FOUND)?
            .into_response()
    };
    result
        .headers_mut()
        .insert(header::ETAG, etag.parse().unwrap());
    Ok(result)
}
