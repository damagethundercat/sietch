use crate::local_host::LocalHost;
use anyhow::{ensure, Context, Result};
use axum::{
    body::{Body, Bytes},
    extract::{Request, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sietch_core::{host::HostEvent, *};
use sietch_protocol::{Frame::*, *};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter};
use tokio::{
    sync::{mpsc, oneshot},
    time::timeout,
};
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    entry: HostEntry,
    key: String,
}
struct Host {
    bridge_nonce: String,
    saved: Saved,
    task: Option<tokio::task::JoinHandle<()>>,
    tx: Option<mpsc::Sender<Command>>,
    gpu: HashSet<String>,
    generation: u64,
}
impl Host {
    fn new(saved: Saved) -> Self {
        Self {
            saved,
            bridge_nonce: Uuid::new_v4().simple().to_string(),
            task: None,
            tx: None,
            gpu: HashSet::new(),
            generation: 0,
        }
    }
}
struct ResponseQueue {
    sender: mpsc::Sender<Frame>,
    remaining: usize,
}
impl ResponseQueue {
    fn enqueue(&mut self, frame: Frame) -> bool {
        if let HttpBody { data, .. } = &frame {
            let Some(left) = self.remaining.checked_sub(data.len()) else {
                return false;
            };
            self.remaining = left;
        }
        self.sender.try_send(frame).is_ok()
    }
}
enum Command {
    Rpc(Frame, oneshot::Sender<Result<Value, String>>),
    Open(Frame, mpsc::Sender<Frame>),
    Send(Frame),
}
pub struct HostRegistry {
    app: AppHandle,
    local: LocalHost,
    dir: PathBuf,
    keys: Keys,
    hosts: Mutex<BTreeMap<String, Host>>,
    pub proxy: ProxyInfo,
    next: AtomicU32,
}
impl HostRegistry {
    pub async fn start(app: AppHandle, local: LocalHost, dir: PathBuf) -> Result<Arc<Self>> {
        let keys = Keys::load(&dir.join("client-keypair.json"))?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let proxy = ProxyInfo {
            base_url: format!("http://{}", listener.local_addr()?),
            nonce: Uuid::new_v4().simple().to_string(),
        };
        let i = local.status().info;
        let entry = HostEntry {
            id: "local".into(),
            name: i.hostname.clone(),
            is_local: true,
            server_id: i.server_id,
            platform: i.platform,
            hostname: i.hostname,
            version: i.version,
            status: HostStatus::Online,
            transport: HostTransport::Local,
            gpu_busy: false,
            error: None,
            direct_urls: None,
            relay_url: None,
            paired_at: None,
        };
        let mut hosts = BTreeMap::from([(
            "local".into(),
            Host::new(Saved {
                entry,
                key: String::new(),
            }),
        )]);
        let path = dir.join("hosts.json");
        if path.try_exists()? {
            let saved: Vec<Saved> = serde_json::from_reader(std::fs::File::open(path)?)?;
            for mut h in saved {
                ensure!(
                    Uuid::parse_str(&h.entry.id)?.to_string() == h.entry.id && !h.entry.is_local,
                    "invalid host"
                );
                h.entry.status = HostStatus::Connecting;
                h.entry.gpu_busy = false;
                hosts.insert(h.entry.id.clone(), Host::new(h));
            }
        }
        let r = Arc::new(Self {
            app,
            dir,
            local,
            keys,
            hosts: Mutex::new(hosts),
            proxy,
            next: AtomicU32::new(1),
        });
        r.persist(&r.hosts.lock().unwrap())?;
        for h in r.list() {
            if !h.is_local {
                r.launch(&h.id, None)?;
            }
        }
        let path = "/proxy/{nonce}/hosts/{id}/{*rest}";
        let router = Router::new()
            .route("/plugin-sdk/v2/sietch-panel.js", get(panels::sdk_js))
            .route("/plugin-sdk/v2/sietch-panel.css", get(panels::sdk_css))
            .route(path, axum::routing::any(handle_proxy))
            .with_state(r.clone());
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok(r)
    }
    fn persist(&self, map: &BTreeMap<String, Host>) -> Result<()> {
        save(
            &self.dir.join("hosts.json"),
            &map.values()
                .filter(|h| !h.saved.entry.is_local)
                .map(|h| &h.saved)
                .collect::<Vec<_>>(),
        )
    }
    pub fn list(&self) -> Vec<HostEntry> {
        let mut v: Vec<_> = self
            .hosts
            .lock()
            .unwrap()
            .values()
            .map(|h| h.saved.entry.clone())
            .collect();
        v.sort_by_key(|e| !e.is_local);
        v
    }
    fn changed(&self) {
        let _ = self.app.emit("sietch:hosts-changed", self.list());
    }
    pub fn local_connected(&self, online: bool) {
        let mut map = self.hosts.lock().unwrap();
        let h = map.get_mut("local").unwrap();
        let status = if online {
            HostStatus::Online
        } else {
            HostStatus::Offline
        };
        if h.saved.entry.status == status {
            return;
        }
        h.saved.entry.status = status;
        if !online {
            h.gpu.clear();
            h.saved.entry.gpu_busy = false;
        }
        drop(map);
        self.changed();
    }
    pub fn event(&self, id: &str, e: HostEvent) {
        if let HostEvent::GpuBusy(g) = &e {
            let changed = {
                let mut hosts = self.hosts.lock().unwrap();
                let Some(h) = hosts.get_mut(id) else { return };
                if g.busy {
                    h.gpu.insert(g.resource_group.clone());
                } else {
                    h.gpu.remove(&g.resource_group);
                }
                let old = h.saved.entry.gpu_busy;
                h.saved.entry.gpu_busy = !h.gpu.is_empty();
                old != h.saved.entry.gpu_busy
            };
            if changed {
                self.changed()
            }
        }
        let mut data = json!(e);
        let _ = self.app.emit(
            "sietch:host-event",
            HostEventEnvelope {
                host_id: id.into(),
                event: data["event"].as_str().unwrap().into(),
                payload: data["payload"].take(),
            },
        );
    }
    async fn dial(&self, s: &Saved, token: Option<String>) -> Result<(Link, HostTransport)> {
        let hello = ClientHello {
            client_name: hostname::get()?.to_string_lossy().into_owned(),
            platform: std::env::consts::OS.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            pairing_token: token,
        };
        let (link, route) = dial_host(
            s.entry.direct_urls.as_deref().unwrap_or_default(),
            s.entry.relay_url.as_deref(),
            &s.entry.id,
            &self.keys,
            &s.key,
            &hello,
        )
        .await?;
        Ok((
            link,
            match route {
                Route::Direct => HostTransport::Direct,
                Route::Relay => HostTransport::Relay,
            },
        ))
    }
    pub async fn pair(self: &Arc<Self>, uri: String, name: Option<String>) -> Result<HostEntry> {
        let o = PairingOffer::decode(&uri)?;
        let id = o.server_id.clone();
        let mut saved = Saved {
            entry: HostEntry {
                id: id.clone(),
                name: name.filter(|n| !n.trim().is_empty()).unwrap_or(o.name),
                server_id: id.clone(),
                hostname: String::new(),
                platform: o.platform,
                version: String::new(),
                is_local: false,
                status: HostStatus::Online,
                transport: HostTransport::Direct,
                gpu_busy: false,
                error: None,
                direct_urls: Some(o.direct_urls),
                relay_url: o.relay_url,
                paired_at: Some(chrono::Utc::now().to_rfc3339()),
            },
            key: o.daemon_pub_key,
        };
        let (link, route) = self.dial(&saved, Some(o.pairing_token)).await?;
        saved.entry.transport = route;
        saved.entry.hostname = link.2.hostname.clone();
        saved.entry.version = link.2.version.clone();
        saved.entry.platform = link.2.platform.clone();
        {
            let mut map = self.hosts.lock().unwrap();
            let old = map.insert(id.clone(), Host::new(saved));
            if let Err(e) = self.persist(&map) {
                map.remove(&id);
                if let Some(h) = old {
                    map.insert(id, h);
                }
                return Err(e);
            }
            if let Some(t) = old.and_then(|h| h.task) {
                t.abort()
            }
        }
        self.launch(&id, Some(link))
    }
    pub fn remove(&self, id: &str) -> Result<()> {
        ensure!(id != "local", "local host");
        let mut map = self.hosts.lock().unwrap();
        let h = map.remove(id).context("unknown host")?;
        if let Err(e) = self.persist(&map) {
            map.insert(id.into(), h);
            return Err(e);
        }
        if let Some(t) = h.task {
            t.abort()
        }
        let dir = self.dir.join("remote-cache").join(id);
        let cleanup = std::fs::remove_dir_all(dir);
        drop(map);
        self.changed();
        match cleanup {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
    pub fn rename(&self, id: &str, name: String) -> Result<HostEntry> {
        ensure!(
            id != "local" && !name.trim().is_empty(),
            "invalid name or host"
        );
        let mut map = self.hosts.lock().unwrap();
        let h = map.get_mut(id).context("unknown host")?;
        let old = std::mem::replace(&mut h.saved.entry.name, name);
        let entry = h.saved.entry.clone();
        if let Err(e) = self.persist(&map) {
            map.get_mut(id).unwrap().saved.entry.name = old;
            return Err(e);
        }
        drop(map);
        self.changed();
        Ok(entry)
    }
    pub fn launch(self: &Arc<Self>, id: &str, link: Option<Link>) -> Result<HostEntry> {
        ensure!(id != "local", "local host");
        let mut map = self.hosts.lock().unwrap();
        let h = map.get_mut(id).context("unknown host")?;
        if let Some(t) = h.task.take() {
            t.abort()
        }
        h.tx = None;
        h.generation += 1;
        let generation = h.generation;
        let r = self.clone();
        let s = h.saved.clone();
        let id = id.to_owned();
        let initial = link.map(|l| {
            let (tx, rx) = mpsc::channel(32);
            h.tx = Some(tx);
            (l, rx)
        });
        h.saved.entry.status = if initial.is_some() {
            HostStatus::Online
        } else {
            HostStatus::Connecting
        };
        h.saved.entry.error = None;
        let entry = h.saved.entry.clone();
        h.task = Some(tokio::spawn(async move {
            let mut initial = initial;
            let mut delay = 1;
            loop {
                let connection = if let Some(v) = initial.take() {
                    Ok(v)
                } else {
                    match r.dial(&s, None).await {
                        Ok((l, route)) => {
                            let (tx, rx) = mpsc::channel(32);
                            if !r.update(&id, generation, Some((tx, route)), None) {
                                break;
                            }
                            r.event(&id, HostEvent::DaemonResync(()));
                            Ok((l, rx))
                        }
                        Err(e) => Err(e),
                    }
                };
                let err = match connection {
                    Ok((l, rx)) => {
                        delay = 1;
                        r.drive(&id, l, rx).await.err().map(|e| e.to_string())
                    }
                    Err(e) => Some(e.to_string()),
                };
                if !r.update(&id, generation, None, err) {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(delay)).await;
                delay = (delay * 2).min(60);
            }
        }));
        drop(map);
        self.changed();
        Ok(entry)
    }
    fn update(
        &self,
        id: &str,
        generation: u64,
        tx: Option<(mpsc::Sender<Command>, HostTransport)>,
        err: Option<String>,
    ) -> bool {
        let mut map = self.hosts.lock().unwrap();
        let Some(h) = map.get_mut(id) else {
            return false;
        };
        if generation != h.generation {
            return false;
        }
        h.saved.entry.status = if tx.is_some() {
            HostStatus::Online
        } else if err.is_some() {
            HostStatus::Error
        } else {
            HostStatus::Offline
        };
        h.tx = tx.map(|(tx, route)| {
            h.saved.entry.transport = route;
            tx
        });
        h.saved.entry.error = err;
        h.gpu.clear();
        h.saved.entry.gpu_busy = false;
        drop(map);
        self.changed();
        true
    }
    async fn drive(
        &self,
        host: &str,
        (ws, noise, _): Link,
        mut rx: mpsc::Receiver<Command>,
    ) -> Result<()> {
        let mut rpc = HashMap::new();
        let mut streams = HashMap::new();
        let (outbound, out) = mpsc::channel(32);
        let (input, mut inbound) = mpsc::channel(32);
        let wire = client_transport(ws, noise, out, input);
        tokio::pin!(wire);
        let mut pending = None;
        let mut expired = tokio::time::interval(Duration::from_secs(30));
        loop {
            let message = tokio::select! {
                result=&mut wire=>return result,
                _=expired.tick()=>{
                    rpc.retain(|_,r:&mut oneshot::Sender<Result<Value,String>>|!r.is_closed());
                    continue
                },
                permit=outbound.reserve(),if pending.is_some()=>{
                    permit?.send(pending.take().unwrap());
                    continue
                },
                msg=rx.recv(),if pending.is_none()=>Ok(msg.context("disconnected")?),
                msg=inbound.recv()=>Err(msg.context("disconnected")?)
            };
            let out = match message {
                Ok(msg) => match msg {
                    Command::Rpc(f @ RpcRequest { id, .. }, reply) => {
                        rpc.insert(id, reply);
                        f
                    }
                    Command::Open(f @ HttpOpen { stream_id, .. }, reply) => {
                        streams.insert(
                            stream_id,
                            ResponseQueue {
                                sender: reply,
                                remaining: HTTP_WINDOW,
                            },
                        );
                        f
                    }
                    Command::Send(f) => {
                        match f {
                            StreamCancel { stream_id } => {
                                streams.remove(&stream_id);
                            }
                            HttpCredit { stream_id, bytes } => {
                                let Some(queue) = streams.get_mut(&stream_id) else {
                                    continue;
                                };
                                queue.remaining += bytes as usize;
                            }
                            _ => (),
                        }
                        f
                    }
                    _ => unreachable!(),
                },
                Err(f) => match f {
                    RpcResponse {
                        id,
                        ok,
                        result,
                        error,
                    } => {
                        if let Some(reply) = rpc.remove(&id) {
                            let _ = reply.send(if ok {
                                Ok(result.unwrap_or_default())
                            } else {
                                Err(error.unwrap_or_default())
                            });
                        }
                        continue;
                    }
                    Event { event } => {
                        if let Ok(e) = serde_json::from_value(event) {
                            self.event(host, e)
                        }
                        continue;
                    }
                    HttpResponseHead { stream_id, .. }
                    | HttpBody { stream_id, .. }
                    | StreamCancel { stream_id } => {
                        let done = matches!(f, HttpBody { eof: true, .. } | StreamCancel { .. });
                        if let Some(ch) = streams.get_mut(&stream_id) {
                            if !ch.enqueue(f) {
                                streams.remove(&stream_id);
                                if let Err(mpsc::error::TrySendError::Full(cancel)) =
                                    outbound.try_send(StreamCancel { stream_id })
                                {
                                    let tx = outbound.clone();
                                    tokio::spawn(async move {
                                        let _ = tx.send(cancel).await;
                                    });
                                }
                            }
                        }
                        if done {
                            streams.remove(&stream_id);
                        }
                        continue;
                    }
                    _ => anyhow::bail!("unexpected server frame"),
                },
            };
            pending = Some(out);
        }
    }
    fn sender(&self, id: &str) -> Result<mpsc::Sender<Command>> {
        self.hosts
            .lock()
            .unwrap()
            .get(id)
            .and_then(|h| h.tx.clone())
            .context("Host offline")
    }
    async fn rpc(&self, host: &str, method: &str, params: Value) -> Result<Value> {
        let secs = match method {
            "generate_image"
            | "run_plugin_action"
            | "login_provider_oauth"
            | "login_account_oauth"
            | "install_marketplace_plugin"
            | "compress_space_assets"
            | "compact_agent_thread" => 7200,
            _ => 300,
        };
        timeout(Duration::from_secs(secs), async {
            let (tx, rx) = oneshot::channel();
            self.sender(host)?
                .send(Command::Rpc(
                    RpcRequest {
                        id: self.next.fetch_add(1, Ordering::Relaxed) as u64,
                        method: method.into(),
                        params,
                    },
                    tx,
                ))
                .await
                .map_err(|_| anyhow::anyhow!("Disconnected"))?;
            rx.await?.map_err(anyhow::Error::msg)
        })
        .await
        .context("Remote RPC timeout")?
    }
    pub async fn call(&self, host: &str, method: &str, params: Value) -> Result<Value, String> {
        if host == "local" {
            return self.local.call(method, params).await;
        }
        self.remote_call(host, method, params)
            .await
            .map_err(|e| e.to_string())
    }
    async fn remote_call(&self, host: &str, method: &str, params: Value) -> Result<Value> {
        if method == "import_files" {
            let mut out = vec![];
            for path in params["paths"].as_array().context("expected paths")? {
                let p = Path::new(path.as_str().context("invalid path")?);
                let meta = tokio::fs::symlink_metadata(p).await?;
                ensure!(
                    meta.is_file() && meta.len() <= 256 * 1024 * 1024,
                    "Expected regular file up to 256 MiB"
                );
                let data = tokio::fs::read(p).await?;
                let mime = store::import_mime(&data, p)?;
                let mut args = json!({
                    "spaceDir":params["spaceDir"],
                    "filename":p.file_name().context("missing filename")?.to_string_lossy(),
                    "mimeType":mime,
                    "x":params["x"],"y":params["y"]
                });
                args["bytesBase64"] = Value::String(STANDARD.encode(data));
                out.push(self.rpc(host, "import_bytes", args).await?);
            }
            return Ok(Value::Array(out));
        }
        let mut v = self.rpc(host, method, params).await?;
        if matches!(
            method,
            "get_plugin_panel_url"
                | "get_plugin_widget_url"
                | "get_plugin_panel_session"
                | "get_plugin_card_renderer_session"
        ) {
            let nonce = self
                .hosts
                .lock()
                .unwrap()
                .get(host)
                .context("unknown host")?
                .bridge_nonce
                .clone();
            let rewrite = |v: &mut Value| {
                if let Some(url) = v.as_str().and_then(|s| url::Url::parse(s).ok()) {
                    if url.host_str() == Some("127.0.0.1") && url.scheme() == "http" {
                        *v = json!(format!(
                            "{}/proxy/{}/hosts/{host}/bridge{}",
                            self.proxy.base_url,
                            nonce,
                            &url[url::Position::BeforePath..]
                        ))
                    }
                }
            };
            if let Some(obj) = v.as_object_mut() {
                for val in obj.values_mut() {
                    rewrite(val)
                }
            } else {
                rewrite(&mut v)
            }
        }
        Ok(v)
    }

    async fn tunnel(&self, id: &str, req: Request) -> Result<Response> {
        let tx = self.sender(id)?;
        let stream_id = self.next.fetch_add(1, Ordering::Relaxed);
        // Reserve room for the initial window of 1 KiB or larger chunks plus head and EOF.
        let (reply, mut rx) = mpsc::channel(HTTP_WINDOW / 1024 + 2);
        let headers = req
            .headers()
            .iter()
            .filter_map(|(k, v)| Some((k.to_string(), v.to_str().ok()?.to_owned())))
            .collect();
        let open = HttpOpen {
            stream_id,
            method: req.method().to_string(),
            target: req.uri().to_string(),
            headers,
        };
        tx.send(Command::Open(open, reply))
            .await
            .map_err(|_| anyhow::anyhow!("disconnected"))?;
        let mut body = req.into_body().into_data_stream();
        let cancel = Cancel(tx.clone(), stream_id);
        let upload = tokio::spawn(async move {
            while let Some(chunk) = body.next().await {
                let Ok(chunk) = chunk else {
                    let _ = tx.send(Command::Send(StreamCancel { stream_id })).await;
                    return;
                };
                for data in chunk.chunks(CHUNK) {
                    if tx
                        .send(Command::Send(HttpBody {
                            stream_id,
                            data: data.to_vec(),
                            eof: false,
                        }))
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
            }
            let _ = tx
                .send(Command::Send(HttpBody {
                    stream_id,
                    data: vec![],
                    eof: true,
                }))
                .await;
        });
        let Some(HttpResponseHead {
            status, headers, ..
        }) = rx.recv().await
        else {
            upload.abort();
            anyhow::bail!("missing HTTP head")
        };
        let mut res = Response::builder().status(status);
        for (k, v) in headers {
            if !matches!(
                k.as_str(),
                "transfer-encoding" | "connection" | "set-cookie"
            ) {
                res = res.header(k, v)
            }
        }
        let stream =
            futures_util::stream::try_unfold((rx, cancel), |(mut rx, cancel)| async move {
                match rx.recv().await {
                    Some(HttpBody { data, eof, .. }) if !eof || !data.is_empty() => {
                        cancel
                            .0
                            .send(Command::Send(HttpCredit {
                                stream_id: cancel.1,
                                bytes: data.len() as u32,
                            }))
                            .await
                            .map_err(|_| io::Error::other("disconnected"))?;
                        Ok(Some((Bytes::from(data), (rx, cancel))))
                    }
                    Some(HttpBody { .. }) => Ok(None),
                    _ => Err(io::Error::other("interrupted remote stream")),
                }
            });
        Ok(res.body(Body::from_stream(stream))?)
    }
    pub async fn download(&self, host: &str, space: &str, id: &str) -> Result<PathBuf> {
        ensure!(
            (1..=128).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
            "invalid id"
        );
        let q = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("space", space)
            .finish();
        let res = self
            .tunnel(
                host,
                Request::builder()
                    .uri(format!("/api/media/{id}?{q}"))
                    .body(Body::empty())?,
            )
            .await?;
        ensure!(res.status() == StatusCode::OK, "Media unavailable");
        let mime = res
            .headers()
            .get(header::CONTENT_TYPE)
            .context("missing media type")?
            .to_str()?;
        ensure!(
            matches!(mime.split('/').next(), Some("audio" | "video" | "image")),
            "unsupported media type"
        );
        let dir = self.dir.join("remote-cache").join(host).join("downloads");
        {
            let hosts = self.hosts.lock().unwrap();
            ensure!(hosts.contains_key(host), "Host removed");
            std::fs::create_dir_all(&dir)?;
        }
        let filename = res
            .headers()
            .get("x-sietch-filename")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| url::form_urlencoded::parse(v.as_bytes()).next())
            .map(|(v, _)| v.into_owned())
            .unwrap_or_else(|| "artifact".into());
        let ext = download_extension(&filename, mime)?;
        let stem = Path::new(&filename)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .filter(|c| c.is_alphanumeric() || "-_ ".contains(*c))
            .take(64)
            .collect::<String>();
        let path = dir.join(format!("{id}-{stem}.{ext}"));
        let temp = tempfile::NamedTempFile::new_in(&dir)?;
        let mut file = tokio::fs::File::from_std(temp.reopen()?);
        let mut body = res.into_body().into_data_stream();
        use tokio::io::AsyncWriteExt;
        while let Some(b) = body.next().await {
            file.write_all(&b?).await?
        }
        file.flush().await?;
        drop(file);
        temp.persist(&path)?;
        Ok(path)
    }
    async fn forward(&self, id: &str, mut req: Request) -> Result<Response> {
        self.sender(id)?;
        let thumb = req.uri().path() == "/api/file"
            && !req.headers().contains_key(header::RANGE)
            && !req.headers().contains_key(header::IF_NONE_MATCH)
            && url::form_urlencoded::parse(req.uri().query().unwrap_or_default().as_bytes())
                .any(|(k, v)| k == "path" && v.split(['/', '\\']).any(|s| s == "thumbs"));
        if !thumb {
            return self.tunnel(id, req).await;
        }
        let dir = self.dir.join("remote-cache").join(id);
        let hash = digest(req.uri().to_string().as_bytes());
        let index = dir.join(format!("{hash}.json"));
        let file = |tag: &str| dir.join(format!("{hash}-{}", digest(tag.as_bytes())));
        let cached = tokio::fs::read(&index)
            .await
            .ok()
            .and_then(|b| serde_json::from_slice::<(String, String)>(&b).ok())
            .filter(|(tag, _)| file(tag).is_file());
        if let Some((tag, _)) = &cached {
            req.headers_mut()
                .insert(header::IF_NONE_MATCH, tag.parse()?);
        }
        let res = self.tunnel(id, req).await?;
        if let Some((tag, mime)) = cached {
            if res.status() == StatusCode::NOT_MODIFIED {
                return Ok(Response::builder()
                    .header(header::CONTENT_TYPE, mime)
                    .header(header::ETAG, &tag)
                    .body(Body::from(tokio::fs::read(file(&tag)).await?))?);
            }
        }
        if res.status() != StatusCode::OK
            || !res
                .headers()
                .get(header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok()?.parse::<usize>().ok())
                .is_some_and(|n| n <= 16 * 1024 * 1024)
        {
            return Ok(res);
        }
        let (parts, body) = res.into_parts();
        let bytes = axum::body::to_bytes(body, 16 * 1024 * 1024).await?;
        if let (Some(tag), Some(mime)) = (
            parts.headers.get(header::ETAG),
            parts.headers.get(header::CONTENT_TYPE),
        ) {
            let tag = tag.to_str()?;
            let still_paired = {
                let hosts = self.hosts.lock().unwrap();
                hosts.contains_key(id) && std::fs::create_dir_all(&dir).is_ok()
            };
            if still_paired && store::atomic(&file(tag), &bytes).is_ok() {
                let _ = save(&index, &(tag, mime.to_str()?));
                tokio::task::spawn_blocking(move || prune_cache(&dir));
            }
        }
        Ok(Response::from_parts(parts, Body::from(bytes)))
    }
}
struct Cancel(mpsc::Sender<Command>, u32);
impl Drop for Cancel {
    fn drop(&mut self) {
        let command = Command::Send(StreamCancel { stream_id: self.1 });
        if let Err(mpsc::error::TrySendError::Full(cmd)) = self.0.try_send(command) {
            if let Ok(rt) = tokio::runtime::Handle::try_current() {
                let tx = self.0.clone();
                rt.spawn(async move {
                    let _ = tx.send(cmd).await;
                });
            }
        }
    }
}
async fn handle_proxy(
    State(r): State<Arc<HostRegistry>>,
    axum::extract::Path((nonce, id, rest)): axum::extract::Path<(String, String, String)>,
    mut req: Request,
) -> Response {
    let allowed = r
        .hosts
        .lock()
        .unwrap()
        .get(&id)
        .is_some_and(|h| proxy_allowed(&id, &rest, &nonce, &r.proxy.nonce, &h.bridge_nonce));
    if !allowed {
        return StatusCode::NOT_FOUND.into_response();
    }
    let target = if rest == "file" && req.method() == "GET" {
        format!("/api/file?{}", req.uri().query().unwrap_or_default())
    } else if rest.starts_with("bridge/") {
        let raw = req.uri().path_and_query().unwrap().as_str();
        let Some((_, tail)) = raw.split_once("/bridge/") else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        format!("/bridge/{tail}")
    } else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(uri) = target.parse() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    *req.uri_mut() = uri;
    r.forward(&id, req)
        .await
        .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
}

fn proxy_allowed(id: &str, rest: &str, nonce: &str, media: &str, bridge: &str) -> bool {
    id != "local"
        && ((rest == "file" && nonce == media) || (rest.starts_with("bridge/") && nonce == bridge))
}
fn download_extension<'a>(filename: &'a str, mime: &str) -> Result<&'a str> {
    // Do not let an untrusted filename turn a media download into an executable.
    if let Some(ext) = Path::new(filename).extension().and_then(|s| s.to_str()) {
        if ext.bytes().all(|b| b.is_ascii_alphanumeric())
            && (mime_guess::from_ext(ext).iter_raw().any(|m| m == mime)
                || matches!(
                    (ext.to_ascii_lowercase().as_str(), mime),
                    ("m4a", "audio/mp4" | "audio/x-m4a" | "video/mp4")
                        | ("mp3", "audio/mpeg")
                        | ("jpg", "image/jpeg")
                ))
        {
            return Ok(ext);
        }
    }
    mime_guess::get_mime_extensions_str(mime)
        .and_then(|a| a.first().copied())
        .context("unknown extension")
}
fn prune_cache(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files = entries
        .flatten()
        .filter_map(|e| {
            if !e.file_type().ok()?.is_file() {
                return None;
            }
            let meta = e.metadata().ok()?;
            Some((meta.modified().ok()?, meta.len(), e.path()))
        })
        .collect::<Vec<_>>();
    let mut size = files.iter().map(|f| f.1).sum::<u64>();
    let mut count = files.len();
    if count <= 2000 && size <= 200 * 1024 * 1024 {
        return;
    }
    files.sort_unstable_by_key(|f| f.0);
    for (_, len, path) in files {
        if count <= 2000 && size <= 200 * 1024 * 1024 {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            size -= len;
            count -= 1
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn proxy_capabilities_are_scoped() {
        let allowed =
            |id: &str, path: &str, nonce: &str| proxy_allowed(id, path, nonce, "media", "bridge-a");
        assert!(allowed("a", "file", "media"));
        assert!(allowed("a", "bridge/plugin-ui/key", "bridge-a"));
        assert!(!allowed("local", "file", "media"));
        assert!(!allowed("local", "bridge/plugin-media/key", "bridge-a"));
        assert!(!allowed("a", "file", "bridge-a"));
        assert!(!allowed("a", "bridge/plugin-ui/key", "media"));
        assert!(!allowed("a", "bridge/plugin-ui/key", "bridge-b"));
    }
    #[test]
    fn downloads_keep_safe_media_extensions() -> Result<()> {
        for (ext, mime) in [
            ("jpg", "image/jpeg"),
            ("mp3", "audio/mpeg"),
            ("m4a", "audio/mp4"),
        ] {
            assert_eq!(download_extension(&format!("media.{ext}"), mime)?, ext);
        }
        assert_ne!(download_extension("fake.exe", "image/jpeg")?, "exe");
        Ok(())
    }
    #[test]
    fn paused_consumer_cannot_exceed_its_window() {
        let (sender, _rx) = mpsc::channel(40);
        let mut queue = ResponseQueue {
            sender,
            remaining: HTTP_WINDOW,
        };
        let body = |len| HttpBody {
            stream_id: 1,
            data: vec![0; len],
            eof: false,
        };
        for _ in 0..32 {
            assert!(queue.enqueue(body(32768)));
        }
        assert!(!queue.enqueue(body(1)));
    }
    #[test]
    fn cache_eviction_excludes_downloads() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let downloads = tmp.path().join("downloads");
        std::fs::create_dir(&downloads)?;
        std::fs::write(downloads.join("keep.jpg"), b"media")?;
        let old = tmp.path().join("old-thumb");
        let file = std::fs::File::create(&old)?;
        file.set_len(200 * 1024 * 1024)?;
        file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000))?;
        drop(file);
        std::fs::write(tmp.path().join("new-thumb"), b"thumb")?;
        prune_cache(tmp.path());
        assert!(!old.exists());
        assert!(tmp.path().join("new-thumb").is_file());
        assert!(downloads.join("keep.jpg").is_file());
        Ok(())
    }
}
