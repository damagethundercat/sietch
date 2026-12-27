use anyhow::{Context, Result};
use serde_json::{json, Value};
use sietch_core::daemon_client::DaemonClient;
use sietch_protocol::{Frame::*, *};
use tokio::time::{timeout, Duration};
struct Peer(Socket, NoiseSession, bool);
impl Peer {
    async fn recv(&mut self) -> Result<Frame> {
        timeout(Duration::from_secs(8), self.1.recv(&mut self.0)).await?
    }
    async fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
        self.1
            .send(
                &mut self.0,
                &RpcRequest {
                    id: 7,
                    method: method.into(),
                    params,
                },
            )
            .await?;
        loop {
            match self.recv().await? {
                RpcResponse {
                    ok, result, error, ..
                } => {
                    assert!(ok, "{error:?}");
                    return Ok(result.unwrap());
                }
                Event { event } => self.2 |= event["event"] == "sietch:board-changed",
                _ => panic!(),
            }
        }
    }
    async fn get(&mut self, target: &str, headers: Headers) -> Result<(u16, Headers, Vec<u8>)> {
        self.1
            .send(
                &mut self.0,
                &HttpOpen {
                    stream_id: 1,
                    method: "GET".into(),
                    target: target.into(),
                    headers,
                },
            )
            .await?;
        let mut out = (0, vec![], vec![]);
        loop {
            match self.recv().await? {
                HttpResponseHead {
                    status, headers, ..
                } => {
                    out.0 = status;
                    out.1 = headers
                }
                HttpBody { data, eof, .. } => {
                    out.2.extend(data);
                    if eof {
                        return Ok(out);
                    }
                }
                Event { .. } => (),
                _ => panic!(),
            }
        }
    }
}
async fn launch(home: &std::path::Path) -> Result<(tokio::process::Child, DaemonClient)> {
    let child = tokio::process::Command::new(env!("CARGO_BIN_EXE_sietchd"))
        .args(["run", "--port", "0", "--home"])
        .arg(home)
        .kill_on_drop(true)
        .spawn()?;
    let local = timeout(Duration::from_secs(15), async {
        loop {
            if let Ok(c) = DaemonClient::read(home) {
                break c;
            }
            tokio::time::sleep(Duration::from_millis(50)).await
        }
    })
    .await?;
    Ok((child, local))
}
#[tokio::test]
async fn remote_session() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let (mut child, local) = launch(home).await?;
    let call = |method: &'static str, p| local.call(method, p);
    let status = call("set_remote_access", json!({"enabled":true,"port":0}))
        .await
        .unwrap();
    let url = format!("ws://127.0.0.1:{}/ws/remote", status["port"]);
    let offer = call("create_pairing_offer", json!({})).await.unwrap();
    let offer = PairingOffer::decode(offer["offerUri"].as_str().unwrap())?;
    let keys = Keys::new()?;
    let mut hello = ClientHello {
        client_name: "test".into(),
        platform: "test".into(),
        version: "1".into(),
        pairing_token: Some(offer.pairing_token),
    };
    let (ws, n, h) = connect(&url, &keys, &offer.daemon_pub_key, &hello).await?;
    assert!(connect(&url, &Keys::new()?, &offer.daemon_pub_key, &hello)
        .await
        .is_err());
    hello.pairing_token = None;
    let (mut second, mut second_noise, _) =
        connect(&url, &keys, &offer.daemon_pub_key, &hello).await?;
    let mut p = Peer(ws, n, false);
    assert!(p.rpc("list_spaces", json!({})).await?.is_array());
    let board = p
        .rpc(
            "create_space",
            json!({"title":"test","customDir":home.join("space")}),
        )
        .await?;
    let space = board["spaceDir"].as_str().context("space")?;
    p.2 = false;
    p.rpc(
        "upsert_note",
        json!({"spaceDir":space,"text":"live","x":1,"y":2}),
    )
    .await?;
    if !p.2 {
        assert!(matches!(p.recv().await?,Event{event} if event["event"]=="sietch:board-changed"))
    }
    let scratch = std::path::Path::new(space).join("scratch");
    std::fs::create_dir_all(&scratch)?;
    std::fs::write(scratch.join("file.txt"), b"abcdef")?;
    let target = |path: &str| {
        format!(
            "/api/file?{}",
            url::form_urlencoded::Serializer::new(String::new())
                .append_pair("space", space)
                .append_pair("path", path)
                .finish()
        )
    };
    let file = target("scratch/file.txt");
    let (status, headers, body) = p
        .get(&file, vec![("range".into(), "bytes=1-3".into())])
        .await?;
    assert_eq!(status, 206);
    assert_eq!(body, b"bcd");
    let tag = headers.into_iter().find(|(k, _)| k == "etag").unwrap().1;
    assert_eq!(
        p.get(&file, vec![("if-none-match".into(), tag)]).await?.0,
        304
    );
    assert_eq!(
        p.get(&target("scratch/../board.json"), vec![]).await?.0,
        404
    );
    let (status, _, sdk) = p
        .get("/bridge/plugin-sdk/v2/sietch-panel.js", vec![])
        .await?;
    assert_eq!(status, 200);
    assert!(!sdk.is_empty());
    assert_eq!(
        p.rpc("get_remote_daemon_status", json!({})).await?["enabled"],
        true
    );
    for method in [
        "create_pairing_offer",
        "set_remote_access",
        "revoke_paired_client",
    ] {
        p.1.send(
            &mut p.0,
            &RpcRequest {
                id: 42,
                method: method.into(),
                params: json!({"enabled":false,"clientId":h.client_id}),
            },
        )
        .await?;
        let RpcResponse {
            id: 42,
            ok: false,
            error: Some(reason),
            ..
        } = p.recv().await?
        else {
            panic!("remote mutation accepted: {method}")
        };
        assert_eq!(
            reason,
            "원격 호스트의 페어링·접속 설정은 해당 기기에서 직접 변경해야 합니다"
        );
    }
    let stale = call("create_pairing_offer", json!({})).await.unwrap();
    let stale = PairingOffer::decode(stale["offerUri"].as_str().unwrap())?;
    call("revoke_paired_client", json!({"clientId":h.client_id}))
        .await
        .unwrap();
    assert!(timeout(Duration::from_secs(3), p.recv()).await?.is_err());
    timeout(Duration::from_secs(3), async {
        while second_noise.recv(&mut second).await.is_ok() {}
    })
    .await?;
    assert!(connect(&url, &keys, &offer.daemon_pub_key, &hello)
        .await
        .is_err());
    hello.pairing_token = Some(stale.pairing_token);
    assert!(connect(&url, &keys, &offer.daemon_pub_key, &hello)
        .await
        .is_err());
    call("set_remote_access", json!({"enabled":false}))
        .await
        .unwrap();
    local.shutdown().await?;
    timeout(Duration::from_secs(8), child.wait()).await??;
    Ok(())
}
#[tokio::test]
async fn occupied_remote_port_preserves_local_control() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let held = std::net::TcpListener::bind(("0.0.0.0", 0))?;
    let port = held.local_addr()?.port();
    save(
        &tmp.path().join("remote.json"),
        &json!({"enabled":true,"port":port,"relayUrl":null}),
    )?;
    let (mut child, local) = launch(tmp.path()).await?;
    local.health().await?;
    assert!(local
        .call("list_spaces", json!({}))
        .await
        .unwrap()
        .is_array());
    let status = local
        .call("get_remote_daemon_status", json!({}))
        .await
        .unwrap();
    assert!(status["error"]
        .as_str()
        .unwrap()
        .contains(&port.to_string()));
    assert!(status["listenAddr"].is_null());
    assert_eq!(status["directUrls"], json!([]));
    drop(held);
    let status = local
        .call("set_remote_access", json!({"enabled":true}))
        .await
        .unwrap();
    assert!(status["error"].is_null() && status["listenAddr"].is_string());
    local.shutdown().await?;
    timeout(Duration::from_secs(8), child.wait()).await??;
    Ok(())
}

struct Transfer {
    _home: tempfile::TempDir,
    _child: tokio::process::Child,
    _wire: tokio::task::JoinSet<Result<()>>,
    tx: tokio::sync::mpsc::Sender<Frame>,
    rx: tokio::sync::mpsc::Receiver<Frame>,
    space: String,
    target: String,
}
impl Transfer {
    async fn start() -> Result<Self> {
        let tmp = tempfile::tempdir()?;
        let (child, local) = launch(tmp.path()).await?;
        let board = local
            .call(
                "create_space",
                json!({"title":"transfer","customDir":tmp.path().join("space")}),
            )
            .await
            .unwrap();
        let space = board["spaceDir"].as_str().unwrap().to_string();
        let scratch = std::path::Path::new(&space).join("scratch");
        std::fs::create_dir_all(&scratch)?;
        std::fs::File::create(scratch.join("large.bin"))?.set_len(16 * 1024 * 1024)?;
        let target = format!(
            "/api/file?{}",
            url::form_urlencoded::Serializer::new(String::new())
                .append_pair("space", &space)
                .append_pair("path", "scratch/large.bin")
                .finish()
        );
        let status = local
            .call("set_remote_access", json!({"enabled":true,"port":0}))
            .await
            .unwrap();
        let url = format!("ws://127.0.0.1:{}/ws/remote", status["port"]);
        let offer = local.call("create_pairing_offer", json!({})).await.unwrap();
        let offer = PairingOffer::decode(offer["offerUri"].as_str().unwrap())?;
        let (ws, noise, _) = connect(
            &url,
            &Keys::new()?,
            &offer.daemon_pub_key,
            &ClientHello {
                client_name: "transfer".into(),
                platform: "test".into(),
                version: "1".into(),
                pairing_token: Some(offer.pairing_token),
            },
        )
        .await?;
        let (tx, out) = tokio::sync::mpsc::channel(32);
        let (input, rx) = tokio::sync::mpsc::channel(32);
        let mut wire = tokio::task::JoinSet::new();
        wire.spawn(client_transport(ws, noise, out, input));
        Ok(Self {
            _home: tmp,
            _child: child,
            _wire: wire,
            tx,
            rx,
            space,
            target,
        })
    }
    async fn open(&self) -> Result<()> {
        self.tx
            .send(HttpOpen {
                stream_id: 9,
                method: "GET".into(),
                target: self.target.clone(),
                headers: vec![],
            })
            .await?;
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_upload_and_download() -> Result<()> {
    let mut t = Transfer::start().await?;
    // A valid PNG followed by padding, leaving the base64 input aligned.
    let mut data="iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYIIA".to_owned();
    data.push_str(&"A".repeat(12 * 1024 * 1024));
    let mut params = json!({"spaceDir":t.space,"filename":"large.png","mimeType":"image/png"});
    params["bytesBase64"] = Value::String(data);
    timeout(Duration::from_secs(35), async {
        t.open().await?;
        t.tx.send(RpcRequest {
            id: 1,
            method: "import_bytes".into(),
            params,
        })
        .await?;
        let (mut bytes, mut uploaded, mut eof) = (0, false, false);
        while !uploaded || !eof {
            match t.rx.recv().await.context("transport closed")? {
                HttpResponseHead { status, .. } => assert_eq!(status, 200),
                HttpBody { data, eof: end, .. } => {
                    bytes += data.len();
                    if !end {
                        t.tx.send(HttpCredit {
                            stream_id: 9,
                            bytes: data.len() as u32,
                        })
                        .await?;
                    }
                    eof = end;
                }
                RpcResponse { ok, error, .. } => {
                    assert!(ok, "{error:?}");
                    uploaded = true
                }
                Event { .. } => (),
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(bytes, 16 * 1024 * 1024);
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn paused_stream_does_not_starve_rpc() -> Result<()> {
    let mut t = Transfer::start().await?;
    t.open().await?;
    assert!(matches!(
        timeout(Duration::from_secs(3), t.rx.recv()).await?,
        Some(HttpResponseHead { status: 200, .. })
    ));
    // Queue the entire initial window without consuming any body bytes or granting credit.
    let mut paused = Vec::new();
    let mut queued = 0;
    timeout(Duration::from_secs(5), async {
        while queued < HTTP_WINDOW {
            let Some(HttpBody {
                data, eof: false, ..
            }) = t.rx.recv().await
            else {
                panic!("stream ended early")
            };
            queued += data.len();
            paused.push(data);
        }
    })
    .await?;
    assert_eq!(queued, HTTP_WINDOW);
    timeout(Duration::from_secs(1), async {
        t.tx.send(RpcRequest {
            id: 2,
            method: "get_host_info".into(),
            params: json!({}),
        })
        .await?;
        assert!(matches!(
            t.rx.recv().await,
            Some(RpcResponse {
                id: 2,
                ok: true,
                ..
            })
        ));
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    t.tx.send(HttpCredit {
        stream_id: 9,
        bytes: HTTP_WINDOW as u32,
    })
    .await?;
    assert!(matches!(
        timeout(Duration::from_secs(2), t.rx.recv()).await?,
        Some(HttpBody { eof: false, .. })
    ));
    t.tx.send(StreamCancel { stream_id: 9 }).await?;
    Ok(())
}
