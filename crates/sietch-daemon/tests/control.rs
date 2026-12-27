use anyhow::{Context, Result};
use serde_json::{json, Value};
use sietch_core::{
    daemon_client::{DaemonClient, Discovery},
    host::HostEvent,
};
use std::{
    fs,
    process::{Child, Command},
    time::Duration,
};
use tokio::time::{sleep, timeout};

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[tokio::test]
async fn control_plane() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let record = home.join("daemon.json");
    let launch = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_sietchd"));
        cmd.args(["run", "--port", "0", "--home"]).arg(home);
        cmd
    };
    let mut child = Process(launch().spawn()?);
    let client = timeout(Duration::from_secs(15), async {
        loop {
            if let Ok(client) = DaemonClient::read(home) {
                break client;
            }
            assert!(child.0.try_wait().unwrap().is_none());
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await?;
    client.verify().await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(record.metadata()?.permissions().mode() & 0o777, 0o600);
    }
    let bytes = fs::read(&record)?;
    let discovery: Discovery = serde_json::from_slice(&bytes)?;
    let status = Command::new(env!("CARGO_BIN_EXE_sietchd"))
        .args(["status", "--json", "--home"])
        .arg(home)
        .output()?;
    assert!(status.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&status.stdout)?,
        json!(client.info)
    );
    let duplicate = launch().output()?;
    assert!(
        duplicate.status.success()
            && String::from_utf8_lossy(&duplicate.stdout).contains("already running")
    );
    assert_eq!(fs::read(&record)?, bytes);
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()?;
    let api = format!("{}/api", client.info.url);
    let health: Value = http
        .get(format!("{api}/health"))
        .send()
        .await?
        .json()
        .await?;
    assert_eq!(health["serverId"], client.info.server_id);
    assert!(health.get("token").is_none());
    for route in ["info", "events", "media/a"] {
        let req = || http.get(format!("{api}/{route}"));
        assert_eq!(req().send().await?.status(), 401);
        assert_eq!(req().bearer_auth("wrong").send().await?.status(), 401);
    }
    assert_eq!(
        http.post(format!("{api}/shutdown")).send().await?.status(),
        401
    );
    assert_eq!(
        http.post(format!("{api}/rpc/list_spaces"))
            .json(&json!({}))
            .send()
            .await?
            .status(),
        401
    );
    macro_rules! rpc {
        ($name:literal, $args:tt) => {
            client
                .call($name, json!($args))
                .await
                .map_err(anyhow::Error::msg)?
        };
    }
    let board = rpc!("create_space",{"title":"test","customDir":home.join("space")});
    let space = board["spaceDir"].as_str().context("spaceDir")?;
    assert!(rpc!("list_spaces", {})
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["spaceDir"] == space));
    let mut ws = client.subscribe().await?;
    rpc!("upsert_note",{"spaceDir":space,"text":"live","x":1,"y":2});
    timeout(Duration::from_secs(5), async {
        loop {
            if let HostEvent::BoardChanged(b) = ws.next_event().await.unwrap() {
                if b.notes.iter().any(|n| n.text == "live") {
                    break;
                }
            }
        }
    })
    .await?;
    let artifact = rpc!("import_bytes",{"spaceDir":space,"filename":"pixel.png","mimeType":"image/png","bytesBase64":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="});
    let id = artifact["id"].as_str().unwrap();
    let media = |id: &str, dir: &str| {
        http.get(format!("{api}/media/{id}"))
            .bearer_auth(&discovery.token)
            .query(&[("space", dir)])
    };
    let file = media(id, space).send().await?;
    assert_eq!(file.status(), 200);
    assert_eq!(file.headers()["accept-ranges"], "bytes");
    assert_eq!(file.headers()["content-type"], "image/png");
    let etag = &file.headers()["etag"];
    let cached = media(id, space)
        .header("If-None-Match", etag)
        .send()
        .await?;
    assert_eq!(cached.status(), 304);
    assert_eq!(cached.headers()["etag"], *etag);
    assert!(cached.bytes().await?.is_empty());
    assert_eq!(
        file.bytes().await?.as_ref(),
        fs::read(artifact["filePath"].as_str().unwrap())?
    );
    let thumbs = std::path::Path::new(space).join("thumbs");
    fs::create_dir_all(&thumbs)?;
    let cached = thumbs.join(format!("{id}.png"));
    fs::copy(artifact["filePath"].as_str().unwrap(), &cached)?;
    let thumb = media(id, space).query(&[("thumb", 1)]).send().await?;
    assert_eq!(thumb.status(), 200);
    assert_eq!(thumb.bytes().await?.as_ref(), fs::read(&cached)?);
    let part = media(id, space).header("Range", "bytes=0-3").send().await?;
    assert_eq!(part.status(), 206);
    assert_eq!(part.bytes().await?.as_ref(), b"\x89PNG");
    assert_eq!(media("..%2Fboard.json", space).send().await?.status(), 404);
    assert_eq!(
        media(id, &format!("{space}/../space"))
            .send()
            .await?
            .status(),
        404
    );
    #[cfg(unix)]
    {
        let asset = artifact["filePath"].as_str().unwrap();
        fs::remove_file(asset)?;
        std::os::unix::fs::symlink(&cached, asset)?;
        assert_eq!(media(id, space).send().await?.status(), 404);
    }
    client.shutdown().await?;
    timeout(Duration::from_secs(10), async {
        loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await?;
    assert!(!record.exists());
    Ok(())
}
