use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B, Engine};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, path::Path, sync::Arc, time::Duration};
use tokio::{
    sync::{mpsc, watch},
    time::{timeout, Instant},
};
pub const HTTP_WINDOW: usize = 1024 * 1024;
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
use tokio_tungstenite::{tungstenite::Message, MaybeTlsStream, WebSocketStream};
pub type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;
pub type Headers = Vec<(String, String)>;
pub const CHUNK: usize = 48 * 1024;
const MAX: usize = 350 * 1024 * 1024;
pub fn save(path: &Path, value: &impl Serialize) -> Result<()> {
    let f = tempfile::NamedTempFile::new_in(path.parent().context("missing parent")?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    serde_json::to_writer(&f, value)?;
    f.persist(path)?;
    Ok(())
}
pub fn digest(bytes: &[u8]) -> String {
    B.encode(Sha256::digest(bytes))
}
fn builder() -> snow::Builder<'static> {
    snow::Builder::new("Noise_IK_25519_ChaChaPoly_SHA256".parse().unwrap())
}
fn key(s: &str) -> Result<Vec<u8>> {
    let v = B.decode(s)?;
    ensure!(
        v.len() == 32 && v.iter().any(|x| *x != 0),
        "invalid public key"
    );
    Ok(v)
}
#[derive(Serialize, Deserialize)]
pub struct Keys {
    pub public: String,
    private: String,
}
impl Keys {
    pub fn new() -> Result<Self> {
        let k = builder().generate_keypair()?;
        Ok(Self {
            public: B.encode(k.public),
            private: B.encode(k.private),
        })
    }
    pub fn load(path: &Path) -> Result<Self> {
        if !path.try_exists()? {
            let f = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
            serde_json::to_writer(&f, &Self::new()?)?;
            if let Err(e) = f.persist_noclobber(path) {
                ensure!(
                    e.error.kind() == std::io::ErrorKind::AlreadyExists,
                    "key persistence failed: {e}"
                )
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        }
        let k: Self = serde_json::from_reader(fs::File::open(path)?)?;
        key(&k.public)?;
        key(&k.private)?;
        Ok(k)
    }
    pub fn initiate(
        &self,
        server: &str,
        hello: &ClientHello,
    ) -> Result<(snow::HandshakeState, Vec<u8>)> {
        let mut h = builder()
            .local_private_key(&key(&self.private)?)
            .remote_public_key(&key(server)?)
            .build_initiator()?;
        let mut buf = vec![0; 65535];
        let n = h.write_message(&serde_json::to_vec(hello)?, &mut buf)?;
        buf.truncate(n);
        Ok((h, buf))
    }
    pub fn respond(
        &self,
        data: &[u8],
        auth: impl FnOnce(String, ClientHello) -> Result<ServerHello>,
    ) -> Result<(NoiseSession, Vec<u8>)> {
        let mut h = builder()
            .local_private_key(&key(&self.private)?)
            .build_responder()?;
        let mut buf = vec![0; 65535];
        let n = h.read_message(data, &mut buf)?;
        let hello = auth(
            B.encode(h.get_remote_static().context("missing static")?),
            serde_json::from_slice(&buf[..n])?,
        )?;
        let n = h.write_message(&serde_json::to_vec(&hello)?, &mut buf)?;
        buf.truncate(n);
        Ok((NoiseSession::new(h)?, buf))
    }
}
pub fn fingerprint(public: &str) -> Result<String> {
    Ok(digest(&key(public)?)[..16].to_owned())
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientHello {
    pub client_name: String,
    pub platform: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pairing_token: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerHello {
    pub server_id: String,
    pub hostname: String,
    pub platform: String,
    pub version: String,
    pub build_id: Option<String>,
    pub client_id: String,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingOffer {
    pub v: u8,
    pub server_id: String,
    pub name: String,
    pub platform: String,
    pub daemon_pub_key: String,
    pub direct_urls: Vec<String>,
    pub relay_url: Option<String>,
    pub pairing_token: String,
    pub expires_at: String,
}
impl PairingOffer {
    pub fn encode(&self) -> Result<String> {
        Ok(format!(
            "sietch://pair#offer={}",
            B.encode(serde_json::to_vec(self)?)
        ))
    }
    pub fn decode(uri: &str) -> Result<Self> {
        let o: Self = serde_json::from_slice(
            &B.decode(
                uri.strip_prefix("sietch://pair#offer=")
                    .context("invalid offer")?,
            )?,
        )?;
        ensure!(
            o.v == 1
                && uuid::Uuid::parse_str(&o.server_id)?.to_string() == o.server_id
                && !o.name.trim().is_empty()
                && !o.platform.is_empty()
                && !o.pairing_token.is_empty()
                && !o.direct_urls.is_empty()
                && chrono::DateTime::parse_from_rfc3339(&o.expires_at)? > chrono::Utc::now(),
            "invalid or expired offer"
        );
        key(&o.daemon_pub_key)?;
        for s in &o.direct_urls {
            let u = url::Url::parse(s)?;
            ensure!(
                u.scheme() == "ws"
                    && u.host().is_some()
                    && u.username().is_empty()
                    && u.password().is_none()
                    && u.path() == "/ws/remote"
                    && u.query().is_none()
                    && u.fragment().is_none(),
                "invalid direct URL"
            )
        }
        if let Some(s) = &o.relay_url {
            ensure!(
                matches!(url::Url::parse(s)?.scheme(), "ws" | "wss"),
                "invalid relay URL"
            )
        }
        Ok(o)
    }
}
#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all_fields = "camelCase")]
pub enum Frame {
    RpcRequest {
        id: u64,
        method: String,
        params: Value,
    },
    RpcResponse {
        id: u64,
        ok: bool,
        result: Option<Value>,
        error: Option<String>,
    },
    Event {
        event: Value,
    },
    HttpOpen {
        stream_id: u32,
        method: String,
        target: String,
        headers: Headers,
    },
    HttpResponseHead {
        stream_id: u32,
        status: u16,
        headers: Headers,
    },
    HttpBody {
        stream_id: u32,
        data: Vec<u8>,
        eof: bool,
    },
    HttpCredit {
        stream_id: u32,
        bytes: u32,
    },
    StreamCancel {
        stream_id: u32,
    },
    Ping,
    Pong,
}
pub struct NoiseSession {
    writer: NoiseWriter,
    reader: NoiseReader,
}
pub struct NoiseWriter {
    state: Arc<snow::StatelessTransportState>,
    send_nonce: u64,
}
pub struct NoiseReader {
    state: Arc<snow::StatelessTransportState>,
    recv_nonce: u64,
    partial: Vec<u8>,
}
impl NoiseSession {
    fn new(h: snow::HandshakeState) -> Result<Self> {
        let state = Arc::new(h.into_stateless_transport_mode()?);
        Ok(Self {
            writer: NoiseWriter {
                state: state.clone(),
                send_nonce: 0,
            },
            reader: NoiseReader {
                state,
                recv_nonce: 0,
                partial: vec![],
            },
        })
    }
    pub fn split(self) -> (NoiseWriter, NoiseReader) {
        (self.writer, self.reader)
    }
    pub fn finish(mut h: snow::HandshakeState, msg: &[u8]) -> Result<(Self, ServerHello)> {
        let mut b = vec![0; 65535];
        let n = h.read_message(msg, &mut b)?;
        Ok((Self::new(h)?, serde_json::from_slice(&b[..n])?))
    }
    pub fn encode(&mut self, f: &Frame) -> Result<impl Iterator<Item = Result<Vec<u8>>> + '_> {
        self.writer.encode(f)
    }
    pub fn decode(&mut self, b: &[u8]) -> Result<Option<Frame>> {
        self.reader.decode(b)
    }
}
impl NoiseWriter {
    fn encrypt(&mut self, plain: &[u8]) -> Result<Vec<u8>> {
        let mut out = vec![0; plain.len() + 16];
        self.state.write_message(self.send_nonce, plain, &mut out)?;
        self.send_nonce = self.send_nonce.checked_add(1).context("nonce exhausted")?;
        Ok(out)
    }
    pub fn encode(&mut self, f: &Frame) -> Result<impl Iterator<Item = Result<Vec<u8>>> + '_> {
        Ok(Self::packets(f)?.map(|plain| self.encrypt(&plain)))
    }
    fn packets(f: &Frame) -> Result<impl Iterator<Item = Vec<u8>>> {
        // Body bytes travel verbatim. Control frames and RPCs use JSON.
        let (kind, bytes) = match f {
            Frame::HttpBody {
                stream_id,
                data,
                eof,
            } => {
                ensure!(data.len() <= CHUNK, "oversized HTTP chunk");
                let mut bytes = Vec::with_capacity(data.len() + 5);
                bytes.extend_from_slice(&stream_id.to_be_bytes());
                bytes.push(*eof as u8);
                bytes.extend_from_slice(data);
                (2u8, bytes)
            }
            _ => (0, serde_json::to_vec(f)?),
        };
        ensure!(bytes.len() <= MAX, "frame too large");
        Ok((0..bytes.len()).step_by(CHUNK).map(move |i| {
            let end = (i + CHUNK).min(bytes.len());
            let mut plain = Vec::with_capacity(CHUNK + 1);
            plain.push(kind | (end == bytes.len()) as u8);
            plain.extend_from_slice(&bytes[i..end]);
            plain
        }))
    }
}
impl NoiseReader {
    pub fn decode(&mut self, b: &[u8]) -> Result<Option<Frame>> {
        ensure!((18..=65535).contains(&b.len()), "invalid message size");
        let mut plain = vec![0; b.len()];
        let n = self.state.read_message(self.recv_nonce, b, &mut plain)?;
        self.recv_nonce = self.recv_nonce.checked_add(1).context("nonce exhausted")?;
        // Heartbeats may interrupt a fragmented JSON frame without touching reassembly.
        if n == 2 && plain[0] == 4 {
            return Ok(Some(if plain[1] == 0 {
                Frame::Ping
            } else {
                Frame::Pong
            }));
        }
        ensure!(
            plain[0] <= 3 && self.partial.len() + n - 1 <= MAX,
            "invalid frame"
        );
        self.partial.extend_from_slice(&plain[1..n]);
        if plain[0] & 1 == 0 {
            return Ok(None);
        }
        if plain[0] & 2 != 0 {
            let b = std::mem::take(&mut self.partial);
            ensure!(
                (5..=CHUNK + 5).contains(&b.len()) && b[4] <= 1,
                "invalid HTTP body"
            );
            return Ok(Some(Frame::HttpBody {
                stream_id: u32::from_be_bytes(b[..4].try_into()?),
                eof: b[4] == 1,
                data: b[5..].to_vec(),
            }));
        }
        Ok(Some(serde_json::from_slice(&std::mem::take(
            &mut self.partial,
        ))?))
    }
}
impl NoiseSession {
    pub async fn send(&mut self, ws: &mut Socket, f: &Frame) -> Result<()> {
        for b in self.encode(f)? {
            timeout(WRITE_TIMEOUT, ws.send(Message::Binary(b?.into()))).await??
        }
        Ok(())
    }
    pub async fn recv(&mut self, ws: &mut Socket) -> Result<Frame> {
        loop {
            match ws.next().await.context("disconnected")?? {
                Message::Binary(b) => {
                    if let Some(f) = self.decode(&b)? {
                        return Ok(f);
                    }
                }
                Message::Ping(_) | Message::Pong(_) => continue,
                _ => anyhow::bail!("closed"),
            }
        }
    }
}
/// Own both tasks together so cancellation drops the socket halves and all pending writes.
pub async fn transport<W, M, E>(
    ws: W,
    noise: NoiseSession,
    mut outgoing: mpsc::Receiver<Frame>,
    incoming: mpsc::Sender<Frame>,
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
    let (mut sink, mut stream) = ws.split();
    let (mut writer, mut reader) = noise.split();
    let (pong, mut requested) = watch::channel(());
    let mut tasks = tokio::task::JoinSet::<Result<()>>::new();
    tasks.spawn(async move {
        let mut last = Instant::now();
        loop {
            let packet = tokio::time::timeout_at(last + Duration::from_secs(60), stream.next())
                .await
                .context("keepalive timeout")?
                .context("disconnected")??;
            let Some(bytes) = unpack(packet)? else {
                continue;
            };
            let frame = reader.decode(&bytes)?;
            last = Instant::now();
            match frame {
                Some(Frame::Ping) => {
                    pong.send_replace(());
                }
                Some(Frame::Pong) | None => (),
                Some(f) => incoming
                    .send(f)
                    .await
                    .map_err(|_| anyhow::anyhow!("receiver closed"))?,
            }
        }
    });
    tasks.spawn(async move {
        let mut next = Instant::now() + Duration::from_secs(15);
        loop {
            let frame = tokio::select! {
                biased;
                _=requested.changed()=>None,
                _=tokio::time::sleep_until(next)=>None,
                f=outgoing.recv()=>Some(f.context("sender closed")?)
            };
            let packets = frame.as_ref().map(NoiseWriter::packets).transpose()?;
            let mut packets = packets.into_iter().flatten();
            loop {
                let plain = if requested.has_changed().unwrap_or(false)
                    || (frame.is_none() && Instant::now() < next)
                {
                    requested.borrow_and_update();
                    vec![4, 1]
                } else if Instant::now() >= next {
                    next = Instant::now() + Duration::from_secs(15);
                    vec![4, 0]
                } else if let Some(plain) = packets.next() {
                    plain
                } else {
                    break;
                };
                timeout(WRITE_TIMEOUT, sink.send(binary(writer.encrypt(&plain)?)))
                    .await
                    .context("socket write timeout")??;
                if frame.is_none() {
                    break;
                }
            }
        }
    });
    tasks.join_next().await.context("transport stopped")??
}
pub async fn client_transport(
    ws: Socket,
    noise: NoiseSession,
    tx: mpsc::Receiver<Frame>,
    rx: mpsc::Sender<Frame>,
) -> Result<()> {
    transport(
        ws,
        noise,
        tx,
        rx,
        |b| Message::Binary(b.into()),
        |m| match m {
            Message::Binary(b) => Ok(Some(b.to_vec())),
            Message::Ping(_) | Message::Pong(_) => Ok(None),
            _ => anyhow::bail!("closed"),
        },
    )
    .await
}
pub async fn connect(
    url: &str,
    k: &Keys,
    server: &str,
    hello: &ClientHello,
) -> Result<(Socket, NoiseSession, ServerHello)> {
    let (mut ws, _) = tokio_tungstenite::connect_async_with_config(
        url,
        Some(
            tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
                .max_message_size(Some(65535)),
        ),
        true,
    )
    .await?;
    let (h, b) = k.initiate(server, hello)?;
    timeout(WRITE_TIMEOUT, ws.send(Message::Binary(b.into()))).await??;
    let Message::Binary(b) = ws.next().await.context("authentication rejected")?? else {
        anyhow::bail!("authentication rejected")
    };
    let (s, h) = NoiseSession::finish(h, &b)?;
    Ok((ws, s, h))
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn hello(token: Option<&str>) -> ClientHello {
        ClientHello {
            client_name: "test".into(),
            platform: "windows".into(),
            version: "1".into(),
            pairing_token: token.map(str::to_owned),
        }
    }
    fn response() -> ServerHello {
        ServerHello {
            server_id: "server".into(),
            hostname: "test".into(),
            platform: "windows".into(),
            version: "1".into(),
            build_id: None,
            client_id: "client".into(),
        }
    }
    #[test]
    fn pairing_reconnect_and_rejections() -> Result<()> {
        let c = Keys::new()?;
        let s = Keys::new()?;
        let (_, b) = c.initiate(&Keys::new()?.public, &hello(Some("token")))?;
        assert!(s.respond(&b, |_, _| panic!()).is_err());
        let mut paired = None;
        for token in [Some("wrong"), Some("token"), None] {
            let (h, b) = c.initiate(&s.public, &hello(token))?;
            let r = s.respond(&b, |key, msg| {
                ensure!(
                    paired.as_ref() == Some(&key) || msg.pairing_token.as_deref() == Some("token"),
                    "unauthorized"
                );
                paired = Some(key);
                Ok(response())
            });
            if token == Some("wrong") {
                assert!(r.is_err());
                continue;
            }
            let (_, reply) = r?;
            assert_eq!(NoiseSession::finish(h, &reply)?.1.client_id, "client");
            assert_eq!(paired.as_ref(), Some(&c.public))
        }
        Ok(())
    }
    #[test]
    fn chunked_rpc_and_http() -> Result<()> {
        let c = Keys::new()?;
        let s = Keys::new()?;
        let (h, b) = c.initiate(&s.public, &hello(None))?;
        let (mut server, reply) = s.respond(&b, |_, _| Ok(response()))?;
        let (mut client, _) = NoiseSession::finish(h, &reply)?;
        for f in [
            Frame::RpcRequest {
                id: 1,
                method: "import_bytes".into(),
                params: json!({"data":"z".repeat(260000)}),
            },
            Frame::HttpBody {
                stream_id: 1,
                data: vec![245; CHUNK],
                eof: false,
            },
            Frame::HttpBody {
                stream_id: 1,
                data: vec![],
                eof: true,
            },
        ] {
            let mut got = None;
            for packet in client.encode(&f)? {
                let packet = packet?;
                assert!(packet.len() <= 65535);
                got = server.decode(&packet)?
            }
            assert_eq!(got.as_ref(), Some(&f));
            std::mem::swap(&mut client, &mut server)
        }
        Ok(())
    }
    #[tokio::test(start_paused = true)]
    async fn slow_upload_keeps_receiving_and_times_out_a_stalled_write() -> Result<()> {
        use tokio_tungstenite::tungstenite::protocol::Role;
        let c = Keys::new()?;
        let s = Keys::new()?;
        let (h, b) = c.initiate(&s.public, &hello(None))?;
        let (mut peer, reply) = s.respond(&b, |_, _| Ok(response()))?;
        let (client, _) = NoiseSession::finish(h, &reply)?;
        let (a, b) = tokio::io::duplex(1024);
        let socket = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
        let mut remote = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
        let (tx, out) = mpsc::channel(2);
        let (input, mut rx) = mpsc::channel(2);
        let task = tokio::spawn(transport(
            socket,
            client,
            out,
            input,
            |b| Message::Binary(b.into()),
            |msg| Ok(Some(msg.into_data().to_vec())),
        ));
        let start = Instant::now();
        let upload = || Frame::RpcRequest {
            id: 3,
            method: "import_bytes".into(),
            params: json!({"bytesBase64":"A".repeat(10*CHUNK)}),
        };
        tx.send(upload()).await?;
        let mut completed = false;
        let mut heartbeats = 0;
        for _ in 0..40 {
            let packet = remote.next().await.context("upload stopped")??;
            match peer.decode(&packet.into_data())? {
                Some(Frame::RpcRequest { id: 3, .. }) => {
                    completed = true;
                    break;
                }
                Some(Frame::Pong) => {
                    heartbeats += 1;
                    continue;
                }
                Some(Frame::Ping) => continue,
                None => (),
                _ => panic!("unexpected upload frame"),
            }
            tokio::time::advance(Duration::from_secs(8)).await;
            for f in [
                Frame::Ping,
                Frame::Event {
                    event: json!("live"),
                },
            ] {
                for b in peer.encode(&f)? {
                    remote.send(Message::Binary(b?.into())).await?;
                }
            }
            assert!(matches!(
                timeout(Duration::from_secs(1), rx.recv()).await?,
                Some(Frame::Event { .. })
            ));
        }
        assert!(completed && start.elapsed() > Duration::from_secs(60) && heartbeats > 0);
        tx.send(upload()).await?;
        let error = timeout(Duration::from_secs(35), task).await??.unwrap_err();
        assert!(
            error.to_string().contains("socket write timeout"),
            "{error}"
        );
        Ok(())
    }
    #[test]
    fn offer_roundtrip_expiry() -> Result<()> {
        let mut o = PairingOffer {
            v: 1,
            server_id: "4bbcb45f-46ae-477b-a436-bbf6af501435".into(),
            name: "gpu".into(),
            platform: "linux".into(),
            daemon_pub_key: Keys::new()?.public,
            direct_urls: vec!["ws://127.0.0.1:4790/ws/remote".into()],
            relay_url: None,
            pairing_token: "secret".into(),
            expires_at: (chrono::Utc::now() + chrono::Duration::seconds(60)).to_rfc3339(),
        };
        assert_eq!(PairingOffer::decode(&o.encode()?)?.server_id, o.server_id);
        o.expires_at = "2000-01-01T00:00:00Z".into();
        assert!(PairingOffer::decode(&o.encode()?).is_err());
        Ok(())
    }
}
