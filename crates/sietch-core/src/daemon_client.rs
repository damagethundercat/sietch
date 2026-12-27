use crate::host::{DaemonInfo, HostEvent};
use anyhow::{ensure, Result};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{path::Path, time::Duration};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
    MaybeTlsStream, WebSocketStream,
};

#[derive(Serialize, Deserialize)]
pub struct Discovery {
    #[serde(flatten)]
    pub info: DaemonInfo,
    pub token: String,
}

pub struct DaemonClient {
    pub info: DaemonInfo,
    token: String,
    http: reqwest::Client,
}
pub struct Events(WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>);
impl Events {
    pub async fn next_event(&mut self) -> Result<HostEvent> {
        while let Some(msg) = self.0.next().await {
            match msg? {
                Message::Text(data) => return Ok(serde_json::from_str(&data)?),
                Message::Close(_) => break,
                _ => {}
            }
        }
        anyhow::bail!("Daemon disconnected")
    }
}
impl DaemonClient {
    pub fn read(home: &Path) -> Result<Self> {
        let Discovery { info, token } =
            serde_json::from_reader(std::fs::File::open(home.join("daemon.json"))?)?;
        let addr: std::net::SocketAddr = info
            .url
            .strip_prefix("http://")
            .ok_or_else(|| anyhow::anyhow!("Invalid daemon URL"))?
            .parse()?;
        ensure!(
            addr.ip().is_loopback() && !token.is_empty(),
            "Invalid local discovery record"
        );
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(3))
            .build()?;
        Ok(Self { info, token, http })
    }
    pub async fn health(&self) -> Result<()> {
        let v: Value = self
            .http
            .get(format!("{}/api/health", self.info.url))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        ensure!(
            v["ok"] == true && v["serverId"] == self.info.server_id,
            "Daemon identity mismatch"
        );
        Ok(())
    }
    pub async fn verify(&self) -> Result<()> {
        self.health().await?;
        let info: DaemonInfo = self
            .http
            .get(format!("{}/api/info", self.info.url))
            .bearer_auth(&self.token)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        ensure!(info == self.info, "Stale daemon discovery record");
        Ok(())
    }
    pub async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        if !method
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err("Invalid method".into());
        }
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
        let response = self
            .http
            .post(format!("{}/api/rpc/{method}", self.info.url))
            .bearer_auth(&self.token)
            .timeout(Duration::from_secs(secs))
            .json(&params)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let status = response.status();
        let mut data: Value = response
            .json()
            .await
            .map_err(|e| format!("{status}: {e}"))?;
        if data["ok"] == true && status.is_success() {
            Ok(data["result"].take())
        } else {
            Err(data["error"].as_str().unwrap_or("Daemon RPC failed").into())
        }
    }
    pub async fn subscribe(&self) -> Result<Events> {
        let mut request = format!(
            "{}/api/events",
            self.info.url.replacen("http://", "ws://", 1)
        )
        .into_client_request()?;
        request
            .headers_mut()
            .insert("Authorization", format!("Bearer {}", self.token).parse()?);
        Ok(Events(
            tokio::time::timeout(Duration::from_secs(5), connect_async(request))
                .await??
                .0,
        ))
    }
    pub async fn shutdown_and_wait(&self, home: &Path) -> Result<()> {
        self.shutdown().await?;
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                // The listener can close before the host has finished draining.
                if self.health().await.is_err() && crate::local_daemon::lock_available(home)? {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(60)).await;
            }
        })
        .await
        .map_err(|_| anyhow::anyhow!("Timed out waiting for sietchd to exit"))?
    }
    pub async fn shutdown(&self) -> Result<()> {
        self.http
            .post(format!("{}/api/shutdown", self.info.url))
            .bearer_auth(&self.token)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
}
