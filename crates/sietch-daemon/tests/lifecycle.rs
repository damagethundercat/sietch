use anyhow::{Context, Result};
use serde_json::json;
use sietch_core::{
    daemon_client::{DaemonClient, Discovery},
    local_daemon::Launcher,
};
use std::{
    fs,
    path::Path,
    process::{Child, Command},
    time::{Duration, SystemTime},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::{sleep, timeout},
};
const BIN: &str = env!("CARGO_BIN_EXE_sietchd");
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
async fn start(home: &Path, binary: &Path) -> Result<(Process, DaemonClient)> {
    let mut child = Process(
        Command::new(binary)
            .args(["run", "--port", "0", "--home"])
            .arg(home)
            .spawn()?,
    );
    let client = timeout(Duration::from_secs(8), async {
        loop {
            if let Ok(d) = DaemonClient::read(home) {
                if d.info.pid == child.0.id() && d.verify().await.is_ok() {
                    break d;
                }
            }
            assert!(child.0.try_wait().unwrap().is_none());
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await?;
    Ok((child, client))
}
fn launcher(home: &Path, port: u16) -> Launcher {
    Launcher {
        home: home.into(),
        binary: Some(BIN.into()),
        port: Some(port),
    }
}
fn port(d: &DaemonClient) -> u16 {
    d.info.url.rsplit_once(':').unwrap().1.parse().unwrap()
}

#[tokio::test]
async fn kill_relaunch_and_recover_on_same_port() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let (mut child, old) = start(home, BIN.as_ref()).await?;
    let fixed = port(&old);
    let attached = launcher(home, fixed).connect().await?.unwrap();
    assert!(attached.owned().is_none());
    child.0.kill()?;
    child.0.wait()?;
    assert!(home.join("daemon.json").exists());
    let fresh = launcher(home, fixed).connect().await?.unwrap();
    let client = fresh.owned().unwrap();
    assert_eq!(client.info.url, old.info.url);
    assert_eq!(client.info.server_id, old.info.server_id);
    assert!(old.verify().await.is_err());
    // Stale bearer credentials on a live port must cause rediscovery.
    let info = attached
        .call("get_host_info", json!({}))
        .await
        .map_err(anyhow::Error::msg)?;
    assert_eq!(info["pid"], client.info.pid);
    assert!(attached.owned().is_none());
    client.shutdown_and_wait(home).await?;
    // WS and RPC recovery share the same serialized respawn path.
    let previous = attached.client();
    let (a, b) = tokio::join!(attached.recover(&previous), attached.recover(&previous));
    assert!(std::sync::Arc::ptr_eq(&a?, &b?));
    let mut signals = Vec::new();
    let (reconnected, _stream) = attached
        .reconnect(&previous, |event| signals.push(json!(event)))
        .await?;
    assert_eq!(
        signals,
        vec![json!({"event":"sietch:daemon-resync","payload":null})]
    );
    let replacement = attached.owned().unwrap();
    assert!(std::sync::Arc::ptr_eq(&replacement, &reconnected));
    replacement.verify().await?;
    replacement.shutdown_and_wait(home).await?;
    assert!(home.join("daemon.log").exists());
    Ok(())
}

#[tokio::test]
async fn transient_stale_token_is_retried() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let (_child, d) = start(home, BIN.as_ref()).await?;
    let path = home.join("daemon.json");
    let good = fs::read(&path)?;
    let mut stale: Discovery = serde_json::from_slice(&good)?;
    stale.token = "stale".into();
    fs::write(&path, serde_json::to_vec(&stale)?)?;
    let launch = launcher(home, port(&d));
    let (connected, ()) = tokio::join!(launch.connect(), async {
        sleep(Duration::from_millis(350)).await;
        fs::write(&path, good).unwrap();
    });
    let attached = connected?.unwrap();
    assert!(attached.owned().is_none());
    attached.client().verify().await?;
    d.shutdown_and_wait(home).await?;
    Ok(())
}

#[tokio::test]
async fn stop_bounds_incomplete_body_and_releases_home() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let (mut child, d) = start(home, BIN.as_ref()).await?;
    let record = home.join("daemon.json");
    let discovery: Discovery = serde_json::from_slice(&fs::read(&record)?)?;
    let mut stalled = tokio::net::TcpStream::connect(("127.0.0.1", port(&d))).await?;
    // A 70 MiB JSON upload exceeds the old limit. Expect: 100-continue proves
    // the handler accepted its size and is waiting for body bytes.
    let headers=format!("POST /api/rpc/import_bytes HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: 73400320\r\nExpect: 100-continue\r\n\r\n",discovery.token);
    stalled.write_all(headers.as_bytes()).await?;
    let mut buf = [0; 128];
    let n = timeout(Duration::from_secs(3), stalled.read(&mut buf)).await??;
    assert!(buf[..n].starts_with(b"HTTP/1.1 100"));
    stalled.write_all(b"{").await?;
    let mut stop = tokio::process::Command::new(BIN)
        .args(["stop", "--home"])
        .arg(home)
        .kill_on_drop(true)
        .spawn()?;
    timeout(Duration::from_secs(2), async {
        while record.exists() {
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await?;
    assert!(timeout(Duration::from_secs(5), stop.wait())
        .await??
        .success());
    timeout(Duration::from_secs(1), async {
        loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            sleep(Duration::from_millis(30)).await;
        }
    })
    .await?;
    let next = launcher(home, port(&d)).connect().await?.unwrap();
    next.owned()
        .context("failed to relaunch")?
        .shutdown_and_wait(home)
        .await?;
    Ok(())
}

#[tokio::test]
async fn replace_idle_mismatched_build() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let old = home.join(if cfg!(windows) { "old.exe" } else { "old" });
    fs::copy(BIN, &old)?;
    fs::File::options()
        .write(true)
        .open(&old)?
        .set_modified(SystemTime::now() - Duration::from_secs(86400))?;
    let (mut child, d) = start(home, &old).await?;
    let upgraded = launcher(home, port(&d)).connect().await?.unwrap();
    let current = upgraded.owned().context("expected replacement")?;
    assert_ne!(current.info.build_id, d.info.build_id);
    assert!(child.0.wait()?.success());
    current.shutdown_and_wait(home).await?;
    Ok(())
}
