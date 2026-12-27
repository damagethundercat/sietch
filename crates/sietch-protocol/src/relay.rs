use super::*;
use serde::de::DeserializeOwned;
use url::Url;
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayRegister {
    pub server_id: String,
    pub daemon_pub_key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relay_secret: Option<String>,
}
#[derive(Serialize, Deserialize)]
pub struct RelayRegistered {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RelayControlMessage {
    Accept {
        session_id: String,
        session_token: String,
    },
}

pub fn relay_base(raw: &str) -> Result<Url> {
    let u = Url::parse(raw)?;
    ensure!(
        matches!(u.scheme(), "ws" | "wss")
            && u.host().is_some()
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none()
            && !raw.contains('@')
            && raw.starts_with(&format!("{}://", u.scheme())),
        "invalid relay URL"
    );
    Ok(u)
}
fn endpoint(base: &str, path: &str) -> Result<Url> {
    let mut url = relay_base(base)?;
    url.set_path(&format!("{}/ws/{path}", url.path().trim_end_matches('/')));
    Ok(url)
}
pub fn daemon_url(base: &str) -> Result<String> {
    Ok(endpoint(base, "daemon")?.into())
}
/// Stable rendezvous identity, independent of the daemon's display UUID.
pub fn relay_target(daemon_pub_key: &str) -> Result<String> {
    Ok(digest(&key(daemon_pub_key)?))
}
fn session_url(base: &str, path: &str, target: &str, sid: &str) -> Result<Url> {
    let mut url = endpoint(base, path)?;
    url.query_pairs_mut()
        .append_pair("target", target)
        .append_pair("sessionId", sid);
    Ok(url)
}
pub fn daemon_session_url(base: &str, target: &str, sid: &str, token: &str) -> Result<String> {
    let mut url = session_url(base, "daemon-session", target, sid)?;
    url.query_pairs_mut().append_pair("token", token);
    Ok(url.into())
}
pub fn client_url(base: &str, target: &str, sid: &str) -> Result<String> {
    Ok(session_url(base, "client", target, sid)?.into())
}

pub async fn open_socket(url: &str) -> Result<Socket> {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        // Explicitly select the project's ring backend even under feature unification.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    let cfg = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(Some(65535))
        .max_frame_size(Some(65535));
    Ok(
        tokio_tungstenite::connect_async_with_config(url, Some(cfg), true)
            .await?
            .0,
    )
}

fn ix() -> snow::Builder<'static> {
    snow::Builder::new("Noise_IX_25519_ChaChaPoly_SHA256".parse().unwrap())
}
pub struct RelayChannel(snow::TransportState);
impl RelayChannel {
    pub fn encode(&mut self, value: &impl Serialize) -> Result<Vec<u8>> {
        let mut buf = vec![0; 65535];
        let n = self
            .0
            .write_message(&serde_json::to_vec(value)?, &mut buf)?;
        buf.truncate(n);
        Ok(buf)
    }
    pub fn decode<T: DeserializeOwned>(&mut self, b: &[u8]) -> Result<T> {
        let mut buf = vec![0; 65535];
        let n = self.0.read_message(b, &mut buf)?;
        Ok(serde_json::from_slice(&buf[..n])?)
    }
}
/// IX message one is public. Never authorize, replace a slot, or transmit the
/// relay secret until the initiator authenticates the fresh responder transcript.
pub struct RegistrationProof {
    channel: RelayChannel,
    declared: RelayRegister,
}
impl RegistrationProof {
    pub fn challenge(keys: &Keys, first: &[u8]) -> Result<(Self, Vec<u8>)> {
        let mut hs = ix()
            .local_private_key(&key(&keys.private)?)
            .build_responder()?;
        let mut buf = vec![0; 65535];
        let n = hs.read_message(first, &mut buf)?;
        let declared: RelayRegister = serde_json::from_slice(&buf[..n])?;
        ensure!(
            declared.relay_secret.is_none()
                && hs.get_remote_static() == Some(key(&declared.daemon_pub_key)?.as_slice()),
            "invalid static identity"
        );
        let n = hs.write_message(
            &serde_json::to_vec(&RelayRegistered {
                ok: true,
                error: None,
            })?,
            &mut buf,
        )?;
        buf.truncate(n);
        Ok((
            Self {
                channel: RelayChannel(hs.into_transport_mode()?),
                declared,
            },
            buf,
        ))
    }
    pub fn verify(mut self, b: &[u8]) -> Result<(RelayChannel, RelayRegister)> {
        let r: RelayRegister = self.channel.decode(b)?;
        ensure!(
            r.server_id == self.declared.server_id
                && r.daemon_pub_key == self.declared.daemon_pub_key,
            "registration mismatch"
        );
        Ok((self.channel, r))
    }
}
async fn binary(ws: &mut Socket) -> Result<Vec<u8>> {
    let Message::Binary(b) = ws.next().await.context("relay closed")?? else {
        anyhow::bail!("relay rejected registration")
    };
    Ok(b.to_vec())
}
pub async fn register(
    ws: &mut Socket,
    keys: &Keys,
    server: &str,
    secret: Option<String>,
) -> Result<RelayChannel> {
    let mut hs = ix()
        .local_private_key(&key(&keys.private)?)
        .build_initiator()?;
    let mut r = RelayRegister {
        server_id: server.into(),
        daemon_pub_key: keys.public.clone(),
        relay_secret: None,
    };
    let mut buf = vec![0; 65535];
    let n = hs.write_message(&serde_json::to_vec(&r)?, &mut buf)?;
    buf.truncate(n);
    ws.send(Message::Binary(buf.into())).await?;
    let mut buf = vec![0; 65535];
    let n = hs.read_message(&binary(ws).await?, &mut buf)?;
    ensure!(
        serde_json::from_slice::<RelayRegistered>(&buf[..n])?.ok,
        "registration refused"
    );
    let mut channel = RelayChannel(hs.into_transport_mode()?);
    r.relay_secret = secret;
    ws.send(Message::Binary(channel.encode(&r)?.into())).await?;
    let reply: RelayRegistered = channel.decode(&binary(ws).await?)?;
    ensure!(reply.ok, "relay registration rejected");
    Ok(channel)
}

pub type Link = (Socket, NoiseSession, ServerHello);
#[derive(Debug, PartialEq)]
pub enum Route {
    Direct,
    Relay,
}
pub async fn dial_host(
    direct: &[String],
    relay: Option<&str>,
    server: &str,
    keys: &Keys,
    daemon_key: &str,
    hello: &ClientHello,
) -> Result<(Link, Route)> {
    // Dropping FuturesUnordered closes losing sockets, including stalled handshakes.
    let race = async {
        let mut attempts = direct
            .iter()
            .map(|url| connect(url, keys, daemon_key, hello))
            .collect::<futures_util::stream::FuturesUnordered<_>>();
        let mut last = anyhow::anyhow!("No route to host");
        while let Some(result) = attempts.next().await {
            match result {
                Ok(link) if link.2.server_id == server => return Ok(link),
                Ok(_) => last = anyhow::anyhow!("server identity mismatch"),
                Err(e) => last = e,
            }
        }
        Err(last)
    };
    let last = match timeout(Duration::from_millis(2500), race).await {
        Ok(Ok(link)) => return Ok((link, Route::Direct)),
        Ok(Err(e)) => e,
        Err(e) => e.into(),
    };
    if let Some(base) = relay {
        let url = client_url(
            base,
            &relay_target(daemon_key)?,
            &Uuid::new_v4().to_string(),
        )?;
        let link = timeout(
            Duration::from_secs(10),
            connect(&url, keys, daemon_key, hello),
        )
        .await??;
        ensure!(link.2.server_id == server, "server identity mismatch");
        return Ok((link, Route::Relay));
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn relay_endpoints() -> Result<()> {
        for base in ["wss://relay.example.com", "wss://relay.example.com/"] {
            assert_eq!(daemon_url(base)?, "wss://relay.example.com/ws/daemon");
            assert_eq!(
                daemon_session_url(base, "a", "b", "+/")?,
                "wss://relay.example.com/ws/daemon-session?target=a&sessionId=b&token=%2B%2F"
            );
            assert_eq!(
                client_url(base, "a", "b")?,
                "wss://relay.example.com/ws/client?target=a&sessionId=b"
            );
        }
        for bad in [
            "http://example.org",
            "ws://user@host",
            "wss://host?q",
            "ws://host/#frag",
            "ws://",
        ] {
            assert!(relay_base(bad).is_err())
        }
        Ok(())
    }
}
