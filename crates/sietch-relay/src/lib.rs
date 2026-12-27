mod server;
use anyhow::{ensure, Context, Result};
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Query, State,
    },
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
pub use server::serve;
use sietch_protocol::{Keys, RegistrationProof, RelayControlMessage, RelayRegistered};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::{
    sync::{mpsc, oneshot, watch, Semaphore},
    time::{timeout, Instant},
};
use uuid::Uuid;

pub struct Config {
    pub secret: Option<String>,
    pub max_daemons: usize,
    pub max_sessions: usize,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            secret: None,
            max_daemons: 1024,
            max_sessions: 32,
        }
    }
}
type Shared = Arc<Relay>;
struct Relay {
    keys: Keys,
    config: Config,
    registrations: Arc<Semaphore>,
    slots: Mutex<HashMap<String, Slot>>,
}
struct Slot {
    generation: Uuid,
    key: String,
    control: mpsc::Sender<RelayControlMessage>,
    capacity: Arc<Semaphore>,
    pending: HashMap<String, Pending>,
    removed: watch::Sender<()>,
}
struct Pending {
    token: String,
    expires: Instant,
    ready: oneshot::Sender<WebSocket>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rendezvous {
    target: String,
    session_id: String,
    token: Option<String>,
}
fn valid(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
fn equal(a: &str, b: &str) -> bool {
    bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}
fn bounded(ws: WebSocketUpgrade) -> WebSocketUpgrade {
    ws.max_frame_size(65535).max_message_size(65535)
}
pub fn router(config: Config) -> Result<Router> {
    ensure!(
        config.max_daemons > 0 && (1..=Semaphore::MAX_PERMITS).contains(&config.max_sessions),
        "invalid capacity"
    );
    let state = Arc::new(Relay {
        keys: Keys::new()?,
        config,
        registrations: Arc::new(Semaphore::new(64)),
        slots: Mutex::default(),
    });
    Ok(Router::new()
        .route(
            "/health",
            get(async |State(s): State<Shared>| {
                Json(serde_json::json!({"ok":true,"daemons":s.slots.lock().unwrap().len()}))
            }),
        )
        .route(
            "/ws/daemon",
            get(async |State(s): State<Shared>, ws: WebSocketUpgrade| {
                let Ok(permit) = s.registrations.clone().try_acquire_owned() else {
                    return StatusCode::TOO_MANY_REQUESTS.into_response();
                };
                bounded(ws).on_upgrade(move |socket| async move {
                    let _ = control(s, socket, permit).await;
                })
            }),
        )
        .route("/ws/client", get(client))
        .route("/ws/daemon-session", get(claim))
        .with_state(state))
}
async fn binary(ws: &mut WebSocket) -> Result<Vec<u8>> {
    let Message::Binary(b) = ws.recv().await.context("closed")?? else {
        anyhow::bail!("expected registration")
    };
    Ok(b.to_vec())
}
struct Registration {
    relay: Shared,
    id: String,
    generation: Uuid,
}
impl Drop for Registration {
    fn drop(&mut self) {
        let mut slots = self.relay.slots.lock().unwrap();
        if slots
            .get(&self.id)
            .is_some_and(|s| s.generation == self.generation)
        {
            slots.remove(&self.id);
        }
    }
}
async fn control(
    s: Shared,
    mut ws: WebSocket,
    permit: tokio::sync::OwnedSemaphorePermit,
) -> Result<()> {
    let (mut channel, r) = timeout(Duration::from_secs(10), async {
        let (proof, reply) = RegistrationProof::challenge(&s.keys, &binary(&mut ws).await?)?;
        ws.send(Message::Binary(reply.into())).await?;
        proof.verify(&binary(&mut ws).await?)
    })
    .await??;
    Uuid::parse_str(&r.server_id)?;
    // RegistrationProof checked this exact key against the IX remote static.
    let id = sietch_protocol::relay_target(&r.daemon_pub_key)?;
    let generation = Uuid::new_v4();
    let (tx, mut rx) = mpsc::channel(64);
    let accepted = {
        let mut slots = s.slots.lock().unwrap();
        let authorized = s
            .config
            .secret
            .as_ref()
            .is_none_or(|secret| r.relay_secret.as_ref().is_some_and(|v| equal(v, secret)));
        let available = slots
            .get(&id)
            .map_or(slots.len() < s.config.max_daemons, |slot| {
                slot.key == r.daemon_pub_key
            });
        if authorized && available {
            slots.insert(
                id.clone(),
                Slot {
                    generation,
                    key: r.daemon_pub_key,
                    control: tx,
                    capacity: Arc::new(Semaphore::new(s.config.max_sessions)),
                    pending: HashMap::new(),
                    removed: watch::channel(()).0,
                },
            );
            Some(Registration {
                relay: s.clone(),
                id,
                generation,
            })
        } else {
            None
        }
    };
    let ack = RelayRegistered {
        ok: accepted.is_some(),
        error: accepted.is_none().then(|| "registration rejected".into()),
    };
    timeout(
        Duration::from_secs(10),
        ws.send(Message::Binary(channel.encode(&ack)?.into())),
    )
    .await??;
    drop(permit);
    let Some(_registration) = accepted else {
        return Ok(());
    };
    let mut tick = tokio::time::interval(Duration::from_secs(25));
    tick.tick().await;
    let mut last = Instant::now();
    loop {
        let msg = tokio::select! {
            _ = tokio::time::sleep_until(last + Duration::from_secs(60)) => break,
            _ = tick.tick() => Message::Ping(Default::default()),
            cmd = rx.recv() => {
                let Some(cmd) = cmd else { break };
                Message::Binary(channel.encode(&cmd)?.into())
            },
            incoming = ws.recv() => match incoming {
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {
                    last = Instant::now();
                    continue
                }
                _ => break,
            }
        };
        timeout(Duration::from_secs(10), ws.send(msg)).await??;
    }
    Ok(())
}

struct Waiting {
    relay: Shared,
    id: String,
    sid: String,
    token: String,
    generation: Uuid,
}
impl Drop for Waiting {
    fn drop(&mut self) {
        let mut slots = self.relay.slots.lock().unwrap();
        if let Some(slot) = slots
            .get_mut(&self.id)
            .filter(|v| v.generation == self.generation)
        {
            if slot
                .pending
                .get(&self.sid)
                .is_some_and(|p| p.token == self.token)
            {
                slot.pending.remove(&self.sid);
            }
        }
    }
}
async fn client(
    State(s): State<Shared>,
    Query(q): Query<Rendezvous>,
    ws: WebSocketUpgrade,
) -> Response {
    if !valid(&q.session_id) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let mut slots = s.slots.lock().unwrap();
    let Some(slot) = slots.get_mut(&q.target) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if slot.pending.contains_key(&q.session_id) {
        return StatusCode::CONFLICT.into_response();
    }
    if slot.pending.len() >= 8 || slot.capacity.available_permits() == 0 {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let (ready, rx) = oneshot::channel();
    if slot
        .control
        .try_send(RelayControlMessage::Accept {
            session_id: q.session_id.clone(),
            session_token: token.clone(),
        })
        .is_err()
    {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let expires = Instant::now() + Duration::from_secs(15);
    slot.pending.insert(
        q.session_id.clone(),
        Pending {
            token: token.clone(),
            expires,
            ready,
        },
    );
    let capacity = slot.capacity.clone();
    let mut removed = slot.removed.subscribe();
    let waiting = Waiting {
        relay: s.clone(),
        id: q.target,
        sid: q.session_id,
        token,
        generation: slot.generation,
    };
    drop(slots);
    bounded(ws).on_upgrade(move |caller| async move {
        let peer = tokio::time::timeout_at(expires, rx).await;
        drop(waiting);
        if let Ok(Ok(peer)) = peer {
            tokio::select! {_=removed.changed()=>(),_=bridge(caller,peer,capacity)=>()}
        }
    })
}
async fn claim(
    State(s): State<Shared>,
    Query(q): Query<Rendezvous>,
    ws: WebSocketUpgrade,
) -> Response {
    if !valid(&q.session_id) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let mut slots = s.slots.lock().unwrap();
    let Some(slot) = slots.get_mut(&q.target) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(p) = slot.pending.get(&q.session_id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if Instant::now() >= p.expires || !q.token.is_some_and(|v| equal(&v, &p.token)) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let p = slot.pending.remove(&q.session_id).unwrap();
    bounded(ws).on_upgrade(move |peer| async move {
        let _ = p.ready.send(peer);
    })
}
async fn pipe(
    mut src: futures_util::stream::SplitStream<WebSocket>,
    mut dst: futures_util::stream::SplitSink<WebSocket, Message>,
    activity: watch::Sender<Instant>,
) -> Result<()> {
    while let Some(Ok(msg)) = src.next().await {
        match msg {
            Message::Binary(_) => {
                activity.send_replace(Instant::now());
                timeout(Duration::from_secs(30), dst.send(msg)).await??;
            }
            Message::Ping(_) | Message::Pong(_) => continue,
            _ => break,
        }
    }
    Ok(())
}
async fn bridge(mut a: WebSocket, mut b: WebSocket, capacity: Arc<Semaphore>) {
    // An idle caller cannot reserve an active bridge. Forward the first opaque
    // binary packet without interpreting its Noise contents.
    let first = tokio::select! {
        first=timeout(Duration::from_secs(5),a.recv())=>first,
        _=b.recv()=>return,
    };
    let Ok(Some(Ok(msg @ Message::Binary(_)))) = first else {
        return;
    };
    let Ok(_active) = capacity.try_acquire() else {
        return;
    };
    if !matches!(
        timeout(Duration::from_secs(5), b.send(msg)).await,
        Ok(Ok(()))
    ) {
        return;
    }

    let (aw, ar) = a.split();
    let (bw, br) = b.split();
    let (activity, mut last) = watch::channel(Instant::now());
    let idle = async {
        loop {
            let deadline = *last.borrow_and_update() + Duration::from_secs(90);
            if !matches!(
                tokio::time::timeout_at(deadline, last.changed()).await,
                Ok(Ok(()))
            ) {
                break;
            }
        }
    };
    tokio::select! {_=pipe(ar,bw,activity.clone())=>(),_=pipe(br,aw,activity)=>(),_=idle=>()}
}
