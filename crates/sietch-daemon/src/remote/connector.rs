use super::*;
use tokio::time::{timeout, Instant};

impl RemoteController {
    pub(super) async fn supervise(
        self: Arc<Self>,
        base: String,
        secret: Option<String>,
        generation: u64,
    ) {
        let Some(server) = self.server.get().and_then(Weak::upgrade) else {
            return;
        };
        let id = server.host.info.server_id.clone();
        let mut stop = server.stop.subscribe();
        drop(server);
        let mut delay = 1;
        loop {
            let result = tokio::select! {
                _ = stop.changed() => return,
                result = self.control_connection(&base, &id, secret.clone(), generation) => result
            };
            {
                let mut i = self.inner.lock().unwrap();
                if i.relay_generation != generation {
                    return;
                }
                if i.relay_connected {
                    delay = 1;
                }
                i.relay_connected = false;
                // Report only our own stage labels. Peer errors may contain arbitrary text.
                i.relay_error = Some(
                    result
                        .err()
                        .map(|e| e.to_string())
                        .unwrap_or_else(|| "Relay disconnected".into()),
                );
            }
            tokio::select! {_=stop.changed()=>return,_=tokio::time::sleep(Duration::from_secs(delay))=>()}
            delay = (delay * 2).min(30);
        }
    }
    async fn control_connection(
        self: &Arc<Self>,
        base: &str,
        id: &str,
        secret: Option<String>,
        generation: u64,
    ) -> Result<()> {
        let target = relay_target(&self.keys.public)?;
        let url = daemon_url(base)?;
        let mut ws = timeout(Duration::from_secs(10), open_socket(&url))
            .await
            .context("Relay connection timeout")?
            .context("Relay connection failed")?;
        let mut channel = timeout(
            Duration::from_secs(10),
            register(&mut ws, &self.keys, id, secret),
        )
        .await
        .context("Relay registration timeout")?
        .context("Relay registration failed")?;
        {
            let mut i = self.inner.lock().unwrap();
            ensure!(generation == i.relay_generation, "Relay settings changed");
            i.relay_connected = true;
            i.relay_error = None;
        }
        let mut tasks = tokio::task::JoinSet::new();
        let mut last = Instant::now();
        let mut tick = tokio::time::interval(Duration::from_secs(25));
        tick.tick().await;
        loop {
            let msg = tokio::select! {
                _ = tokio::time::sleep_until(last + Duration::from_secs(60)) => anyhow::bail!("Relay idle timeout"),
                _ = tick.tick() => {
                    timeout(Duration::from_secs(10),ws.send(WireMessage::Ping(Default::default())))
                        .await.context("Relay ping timeout")?.context("Relay disconnected")?;
                    continue
                }
                Some(_) = tasks.join_next() => continue,
                msg = ws.next() => msg.context("Relay disconnected")?.context("Relay disconnected")?
            };
            last = Instant::now();
            match msg {
                WireMessage::Binary(bytes) => {
                    let RelayControlMessage::Accept {
                        session_id,
                        session_token,
                    } = channel
                        .decode(&bytes)
                        .context("Invalid relay control message")?;
                    if tasks.len() >= 32 {
                        continue;
                    }
                    let url = daemon_session_url(base, &target, &session_id, &session_token)?;
                    let controller = self.clone();
                    tasks.spawn(async move {
                        let Ok(Ok(ws)) = timeout(Duration::from_secs(10), open_socket(&url)).await
                        else {
                            return;
                        };
                        let _ = controller
                            .session_stream(
                                ws,
                                generation,
                                true,
                                |b| WireMessage::Binary(b.into()),
                                |m| match m {
                                    WireMessage::Binary(b) => Ok(Some(b.to_vec())),
                                    WireMessage::Ping(_) | WireMessage::Pong(_) => Ok(None),
                                    _ => anyhow::bail!("closed"),
                                },
                            )
                            .await;
                    });
                }
                WireMessage::Ping(_) | WireMessage::Pong(_) => (),
                _ => anyhow::bail!("Relay disconnected"),
            }
        }
    }
}
