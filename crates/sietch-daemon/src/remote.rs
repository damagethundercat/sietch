use super::*;
use axum::body::{Body, Bytes};
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use sietch_core::{
    host::RemoteControl, PairedClientInfo, PairingOfferResponse, RemoteDaemonStatus,
};
use sietch_protocol::{Frame::*, *};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, Weak},
};
use tokio::sync::{mpsc, Semaphore};
mod connector;
struct HttpStream {
    input: Option<mpsc::Sender<Bytes>>,
    task: tokio::task::AbortHandle,
    credit: Arc<Semaphore>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    enabled: bool,
    port: u16,
    relay_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    relay_secret: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Client {
    public_key: String,
    #[serde(flatten)]
    info: PairedClientInfo,
}
struct Inner {
    relay_task: Option<tokio::task::JoinHandle<()>>,
    relay_connected: bool,
    relay_error: Option<String>,
    relay_generation: u64,
    bind_error: Option<String>,
    config: Config,
    clients: Vec<Client>,
    tokens: HashMap<String, chrono::DateTime<Utc>>,
    sessions: HashMap<String, watch::Sender<()>>,
    listener: Option<tokio::task::JoinHandle<()>>,
    generation: u64,
}
pub struct RemoteController {
    direct_handshakes: Arc<Semaphore>,
    relay_handshakes: Arc<Semaphore>,
    authenticated_sessions: Arc<Semaphore>,
    dir: PathBuf,
    keys: Keys,
    inner: Mutex<Inner>,
    server: OnceLock<Weak<Server>>,
}
fn read<T: serde::de::DeserializeOwned + Serialize>(path: PathBuf, default: T) -> Result<T> {
    if path.try_exists()? {
        return Ok(serde_json::from_reader(fs::File::open(path)?)?);
    }
    save(&path, &default)?;
    Ok(default)
}
impl RemoteController {
    pub fn new(dir: PathBuf) -> Result<Arc<Self>> {
        let keys = Keys::load(&dir.join("daemon-keypair.json"))?;
        let config = read(
            dir.join("remote.json"),
            Config {
                enabled: false,
                port: 4790,
                relay_url: None,
                relay_secret: None,
            },
        )?;
        let clients = read(dir.join("authorized-clients.json"), vec![])?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(
                dir.join("authorized-clients.json"),
                fs::Permissions::from_mode(0o600),
            )?;
        }
        Ok(Arc::new(Self {
            direct_handshakes: Arc::new(Semaphore::new(16)),
            relay_handshakes: Arc::new(Semaphore::new(8)),
            authenticated_sessions: Arc::new(Semaphore::new(32)),
            dir,
            keys,
            server: OnceLock::new(),
            inner: Mutex::new(Inner {
                relay_task: None,
                relay_connected: false,
                relay_error: None,
                relay_generation: 0,
                bind_error: None,
                config,
                clients,
                tokens: HashMap::new(),
                sessions: HashMap::new(),
                listener: None,
                generation: 0,
            }),
        }))
    }
    pub fn start(self: &Arc<Self>, s: &Shared) -> Result<()> {
        self.server.set(Arc::downgrade(s)).ok();
        let mut i = self.inner.lock().unwrap();
        let cfg = i.config.clone();
        self.apply(&mut i, cfg, true)
    }
    pub fn shutdown(&self) {
        let mut i = self.inner.lock().unwrap();
        if let Some(task) = i.relay_task.take() {
            task.abort()
        }
        if let Some(task) = i.listener.take() {
            task.abort()
        }
        i.sessions.clear();
    }
    fn apply(self: &Arc<Self>, i: &mut Inner, mut cfg: Config, startup: bool) -> Result<()> {
        let safe_secret = cfg
            .relay_url
            .as_deref()
            .map(relay_base)
            .transpose()?
            .is_none_or(|url| {
                url.scheme() == "wss"
                    || match url.host() {
                        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
                        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
                        Some(url::Host::Domain("localhost")) => true,
                        _ => false,
                    }
            });
        let insecure = cfg.relay_secret.is_some() && !safe_secret;
        const TLS_REQUIRED: &str = "Relay secrets require wss:// or a loopback relay";
        ensure!(startup || !insecure, TLS_REQUIRED);
        let change = cfg.enabled != i.listener.is_some()
            || cfg.port != i.config.port
            || cfg.enabled != i.config.enabled;
        let restart = cfg.enabled != i.config.enabled
            || cfg.relay_url != i.config.relay_url
            || cfg.relay_secret != i.config.relay_secret;
        let mut bind_error = None;
        let listener = if change && cfg.enabled {
            match std::net::TcpListener::bind(("0.0.0.0", cfg.port)) {
                Ok(l) => {
                    l.set_nonblocking(true)?;
                    cfg.port = l.local_addr()?.port();
                    Some(TcpListener::from_std(l)?)
                }
                Err(e) => {
                    if !startup
                        && (i.config.enabled || i.listener.is_some() || cfg.relay_url.is_none())
                    {
                        return Err(e)
                            .with_context(|| format!("Cannot bind remote port {}", cfg.port));
                    }
                    let msg = format!("0.0.0.0:{}: {e}", cfg.port);
                    eprintln!("Remote listener unavailable: {msg}");
                    bind_error = Some(msg);
                    None
                }
            }
        } else {
            None
        };
        save(&self.dir.join("remote.json"), &cfg)?;
        i.config = cfg;
        i.bind_error = bind_error;
        if restart || i.relay_task.is_none() {
            if let Some(task) = i.relay_task.take() {
                task.abort()
            }
            i.relay_generation += 1;
            i.relay_connected = false;
            i.relay_error = None;
            if insecure {
                i.relay_error = Some(TLS_REQUIRED.into());
            } else if i.config.enabled {
                if let Some(base) = i.config.relay_url.clone() {
                    let secret = i.config.relay_secret.clone();
                    let generation = i.relay_generation;
                    let this = self.clone();
                    i.relay_task = Some(tokio::spawn(async move {
                        this.supervise(base, secret, generation).await;
                    }));
                }
            }
        }
        if restart {
            i.tokens.clear();
        }
        if change {
            i.generation += 1;
            if !i.config.enabled || i.listener.is_some() {
                i.tokens.clear();
                i.sessions.clear();
            }
            if let Some(t) = i.listener.take() {
                t.abort()
            }
            if let Some(l) = listener {
                let s = self.server.get().unwrap().upgrade().context("shutdown")?;
                let info = &s.host.info;
                let health = json!({"ok":true,"serverId":info.server_id,"version":info.version,"platform":info.platform});
                let state = (self.clone(), i.generation);
                let app = Router::new()
                    .route("/health", get(move || async move { Json(health) }))
                    .route(
                        "/ws/remote",
                        get(move |ws: WebSocketUpgrade| async move {
                            ws.max_message_size(65535).max_frame_size(65535).on_upgrade(
                                move |socket| async move {
                                    let _ = state.0.session(socket, state.1).await;
                                },
                            )
                        }),
                    );
                i.listener = Some(tokio::spawn(async move {
                    let _ = axum::serve(l, app).await;
                }))
            }
        }
        Ok(())
    }
    fn run(self: &Arc<Self>, m: &str, p: Value) -> Result<Value> {
        let s = self.server.get().unwrap().upgrade().context("shutdown")?;
        let info = &s.host.info;
        let mut i = self.inner.lock().unwrap();
        match m {
            "set_remote_access" => {
                let mut c = i.config.clone();
                c.enabled = p["enabled"].as_bool().context("missing enabled")?;
                if !p["port"].is_null() {
                    c.port = serde_json::from_value(p["port"].clone())?
                }
                if let Some(v) = p.get("relayUrl") {
                    c.relay_url = serde_json::from_value(v.clone())?;
                    let origin = |s: &Option<String>| {
                        s.as_deref()
                            .map(relay_base)
                            .transpose()
                            .map(|u| u.map(|u| u.origin()))
                    };
                    if p.get("relaySecret").is_none()
                        && origin(&i.config.relay_url)? != origin(&c.relay_url)?
                    {
                        c.relay_secret = None;
                    }
                }
                if let Some(v) = p.get("relaySecret") {
                    c.relay_secret = serde_json::from_value::<Option<String>>(v.clone())
                        .map_err(|_| anyhow::anyhow!("invalid relay secret"))?
                        .filter(|v| !v.is_empty());
                }
                self.apply(&mut i, c, false)?
            }
            "revoke_paired_client" => {
                let id = p["clientId"].as_str().context("missing clientId")?;
                let mut clients = i.clients.clone();
                clients.retain(|c| c.info.client_id != id);
                save(&self.dir.join("authorized-clients.json"), &clients)?;
                i.clients = clients;
                i.tokens.clear();
                i.sessions.remove(id);
            }
            _ => {}
        }
        let c = i.config.clone();
        let mut urls = vec![];
        if i.listener.is_some() {
            for a in if_addrs::get_if_addrs()? {
                if let IpAddr::V4(ip) = a.ip() {
                    if !ip.is_loopback() && !ip.is_unspecified() {
                        urls.push(format!("ws://{ip}:{}/ws/remote", c.port))
                    }
                }
            }
            urls.sort();
            urls.dedup();
            if urls.is_empty() {
                urls.push(format!("ws://127.0.0.1:{}/ws/remote", c.port))
            }
        }
        if m == "create_pairing_offer" {
            ensure!(
                c.enabled && (i.listener.is_some() || c.relay_url.is_some()),
                "Remote access unavailable"
            );
            let ttl = p["ttlSecs"].as_u64().unwrap_or(300);
            ensure!((1..=86400).contains(&ttl), "Invalid TTL");
            let until = Utc::now() + chrono::Duration::seconds(ttl as i64);
            let token = Uuid::new_v4().simple().to_string();
            i.tokens.retain(|_, t| *t > Utc::now());
            i.tokens.insert(token.clone(), until);
            let offer = PairingOffer {
                v: 1,
                server_id: info.server_id.clone(),
                name: info.hostname.clone(),
                platform: info.platform.clone(),
                daemon_pub_key: self.keys.public.clone(),
                direct_urls: urls.clone(),
                relay_url: c.relay_url,
                pairing_token: token,
                expires_at: until.to_rfc3339(),
            };
            return Ok(json!(PairingOfferResponse {
                offer_uri: offer.encode()?,
                expires_at: offer.expires_at,
                direct_urls: urls
            }));
        }
        Ok(json!(RemoteDaemonStatus {
            enabled: c.enabled,
            relay_connected: Some(i.relay_connected),
            relay_error: i.relay_error.clone(),
            relay_secret_configured: Some(c.relay_secret.is_some()),
            error: i.bind_error.clone(),
            port: c.port,
            listen_addr: i.listener.is_some().then(|| format!("0.0.0.0:{}", c.port)),
            direct_urls: urls,
            relay_url: c.relay_url,
            daemon_pub_key: self.keys.public.clone(),
            paired_clients: i.clients.iter().map(|c| c.info.clone()).collect()
        }))
    }
    async fn session(&self, ws: WebSocket, generation: u64) -> Result<()> {
        self.session_stream(
            ws,
            generation,
            false,
            |b| Message::Binary(b.into()),
            |msg| match msg {
                Message::Binary(b) => Ok(Some(b.to_vec())),
                Message::Ping(_) | Message::Pong(_) => Ok(None),
                _ => anyhow::bail!("closed"),
            },
        )
        .await
    }
    async fn session_stream<W, M, E>(
        &self,
        mut ws: W,
        generation: u64,
        relayed: bool,
        binary: fn(Vec<u8>) -> M,
        unpack: fn(M) -> Result<Option<Vec<u8>>>,
    ) -> Result<()>
    where
        W: futures_util::Stream<Item = Result<M, E>>
            + futures_util::Sink<M, Error = E>
            + Send
            + Unpin
            + 'static,
        M: Send + 'static,
        E: std::error::Error + Send + Sync + 'static,
    {
        let s = self.server.get().unwrap().upgrade().context("shutdown")?;
        let (budget, seconds) = if relayed {
            (&self.relay_handshakes, 5)
        } else {
            (&self.direct_handshakes, 10)
        };
        let handshake_permit = budget.try_acquire()?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
        let first = tokio::time::timeout_at(deadline, ws.next())
            .await?
            .context("closed")??;
        let b = unpack(first)?.context("expected Noise handshake")?;
        let mut revoked = None;
        let (noise, reply) = self.keys.respond(&b, |key, h| {
            let mut i = self.inner.lock().unwrap();
            ensure!(
                i.config.enabled
                    && (if relayed {
                        i.relay_generation
                    } else {
                        i.generation
                    }) == generation,
                "listener stopped"
            );
            let mut clients = i.clients.clone();
            let now = Utc::now();
            let id = if let Some(c) = clients.iter_mut().find(|c| c.public_key == key) {
                c.info.last_seen_at = Some(now.to_rfc3339());
                c.info.client_id.clone()
            } else {
                ensure!(
                    h.pairing_token
                        .as_ref()
                        .and_then(|t| i.tokens.get(t))
                        .is_some_and(|t| *t > now),
                    "unauthorized"
                );
                let id = Uuid::new_v4().to_string();
                clients.push(Client {
                    info: PairedClientInfo {
                        client_id: id.clone(),
                        name: h.client_name,
                        platform: h.platform,
                        public_key_fingerprint: fingerprint(&key)?,
                        paired_at: now.to_rfc3339(),
                        last_seen_at: Some(now.to_rfc3339()),
                    },
                    public_key: key,
                });
                id
            };
            save(&self.dir.join("authorized-clients.json"), &clients)?;
            i.clients = clients;
            if let Some(t) = h.pairing_token {
                i.tokens.remove(&t);
            }
            revoked = Some(
                i.sessions
                    .entry(id.clone())
                    .or_insert_with(|| watch::channel(()).0)
                    .subscribe(),
            );
            let info = &s.host.info;
            Ok(ServerHello {
                server_id: info.server_id.clone(),
                hostname: info.hostname.clone(),
                platform: info.platform.clone(),
                version: info.version.clone(),
                build_id: info.build_id.clone(),
                client_id: id,
            })
        })?;
        let mut revoked = revoked.context("missing authorization")?;
        let mut events = s.host.subscribe();
        let mut stop = s.stop.subscribe();
        drop(handshake_permit);
        let _session = self.authenticated_sessions.try_acquire()?;
        tokio::time::timeout_at(deadline, ws.send(binary(reply))).await??;
        let (tx, rx) = mpsc::channel(32);
        let (input, mut frames) = mpsc::channel(32);
        let wire = transport(ws, noise, rx, input, binary, unpack);
        let pump = async {
            let mut jobs = tokio::task::JoinSet::new();
            let mut streams = HashMap::<u32, HttpStream>::new();
            loop {
                let f = tokio::select! {
                    Some(_)=jobs.join_next()=>{
                        streams.retain(|_,s|!s.task.is_finished());
                        continue
                    },
                    ev=events.recv()=>{
                        let event=match ev{
                            Ok(e)=>e,Err(RecvError::Lagged(_))=>HostEvent::DaemonResync(()),_=>break
                        };
                        tx.send(Event{event:serde_json::to_value(event)?}).await?;
                        continue
                    },
                    msg=frames.recv()=>msg.context("closed")?
                };
                match f {
                    RpcRequest { id, method, params } => {
                        ensure!(jobs.len() < 256, "too many requests");
                        let s = s.clone();
                        let tx = tx.clone();
                        jobs.spawn(async move {
                            let r = remote_rpc(&s, &method, params).await;
                            let _ = tx
                                .send(RpcResponse {
                                    id,
                                    ok: r.is_ok(),
                                    error: r.as_ref().err().cloned(),
                                    result: r.ok(),
                                })
                                .await;
                        });
                        continue;
                    }
                    HttpOpen {
                        stream_id,
                        method,
                        target,
                        headers,
                    } => {
                        ensure!(
                            jobs.len() < 256 && !streams.contains_key(&stream_id),
                            "invalid stream"
                        );
                        let (mut req, (input, body)) = (
                            Request::builder().method(method.as_str()).uri(target),
                            mpsc::channel::<Bytes>(16),
                        );
                        for (k, v) in headers {
                            req = req.header(k, v)
                        }
                        let req = req.body(Body::from_stream(
                            tokio_stream::wrappers::ReceiverStream::new(body)
                                .map(Ok::<_, io::Error>),
                        ))?;
                        let s = s.clone();
                        let tx = tx.clone();
                        let credit = Arc::new(Semaphore::new(HTTP_WINDOW));
                        let window = credit.clone();
                        let job = jobs.spawn(async move {
                            if send_http(&s, stream_id, req, &tx, window).await.is_err() {
                                let _ = tx.send(StreamCancel { stream_id }).await;
                            }
                        });
                        streams.insert(
                            stream_id,
                            HttpStream {
                                input: Some(input),
                                task: job,
                                credit,
                            },
                        );
                        continue;
                    }
                    HttpBody {
                        stream_id,
                        data,
                        eof,
                    } => {
                        if let Some(HttpStream { input, .. }) = streams.get_mut(&stream_id) {
                            if let Some(ch) = input {
                                if !data.is_empty() {
                                    let _ = ch.send(data.into()).await;
                                }
                            }
                            if eof {
                                *input = None
                            }
                        }
                        continue;
                    }
                    HttpCredit { stream_id, bytes } => {
                        if let Some(st) = streams.get(&stream_id) {
                            ensure!(
                                bytes as usize <= HTTP_WINDOW - st.credit.available_permits(),
                                "invalid HTTP credit"
                            );
                            st.credit.add_permits(bytes as usize);
                        }
                    }
                    StreamCancel { stream_id } => {
                        if let Some(st) = streams.remove(&stream_id) {
                            st.task.abort()
                        }
                    }
                    _ => break,
                }
            }
            Ok::<(), anyhow::Error>(())
        };
        tokio::select! {
            _ = revoked.changed()=>Ok(()),
            _ = stop.changed()=>Ok(()),
            result=pump=>result,
            result=wire=>result,
        }
    }
}
impl RemoteControl for RemoteController {
    fn control(&self, m: &str, p: Value) -> Result<Value, String> {
        self.server
            .get()
            .and_then(Weak::upgrade)
            .ok_or("shutdown")?
            .remote
            .run(m, p)
            .map_err(|e| e.to_string())
    }
}
async fn remote_rpc(s: &Shared, method: &str, params: Value) -> Result<Value, String> {
    match method {
        "set_remote_access" | "create_pairing_offer" | "revoke_paired_client" => {
            Err("원격 호스트의 페어링·접속 설정은 해당 기기에서 직접 변경해야 합니다".into())
        }
        _ => s.host.dispatch(method, params).await,
    }
}
async fn send_http(
    s: &Shared,
    stream_id: u32,
    req: Request,
    tx: &mpsc::Sender<Frame>,
    credit: Arc<Semaphore>,
) -> Result<()> {
    let b = &s.host.backend;
    let res = sietch_core::tunnel::serve(&b.store, &b.url, req)
        .await
        .unwrap_or_else(|_| StatusCode::NOT_FOUND.into_response());
    let headers = res
        .headers()
        .iter()
        .filter_map(|(k, v)| Some((k.to_string(), v.to_str().ok()?.to_owned())))
        .collect();
    tx.send(HttpResponseHead {
        stream_id,
        status: res.status().as_u16(),
        headers,
    })
    .await?;
    let mut body = res.into_body().into_data_stream();
    while let Some(chunk) = body.next().await {
        for data in chunk?.chunks(CHUNK) {
            credit.acquire_many(data.len() as u32).await?.forget();
            tx.send(HttpBody {
                stream_id,
                data: data.to_vec(),
                eof: false,
            })
            .await?
        }
    }
    tx.send(HttpBody {
        stream_id,
        data: vec![],
        eof: true,
    })
    .await?;
    Ok(())
}
