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
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn relay_only_pairing_and_fallback() -> Result<()> {
    timeout(Duration::from_secs(30), relay_scenario()).await?
}
async fn relay_scenario() -> Result<()> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let base = format!("ws://{addr}/");
    let secret = "integration-registration-key";
    let app = sietch_relay::router(sietch_relay::Config {
        secret: Some(secret.into()),
        ..Default::default()
    })?;
    let relay = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let tmp = tempfile::tempdir()?;
    let held = std::net::TcpListener::bind(("0.0.0.0", 0))?;
    let port = held.local_addr()?.port();
    let (mut child, local) = launch(tmp.path()).await?;
    let call = |method: &'static str, p| local.call(method, p);
    let enabled = call(
        "set_remote_access",
        json!({"enabled":true,"port":port,"relayUrl":base,"relaySecret":secret}),
    )
    .await
    .unwrap();
    assert!(enabled["error"].is_string() && enabled["directUrls"] == json!([]));
    assert_eq!(enabled["relaySecretConfigured"], true);
    assert!(!enabled.to_string().contains(secret));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(tmp.path().join("remote.json"))?
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    loop {
        let status = call("get_remote_daemon_status", json!({})).await.unwrap();
        assert!(!status.to_string().contains(secret));
        if status["relayConnected"] == true {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let health = reqwest::get(format!("http://{addr}/health"))
        .await?
        .json::<Value>()
        .await?;
    assert_eq!(health, json!({"ok":true,"daemons":1}));
    let offer = call("create_pairing_offer", json!({})).await.unwrap();
    let offer = PairingOffer::decode(offer["offerUri"].as_str().unwrap())?;
    assert!(offer.direct_urls.is_empty());
    assert_eq!(offer.relay_url.as_deref(), Some(base.as_str()));
    let keys = Keys::new()?;
    let mut hello = ClientHello {
        client_name: "relay-test".into(),
        platform: "test".into(),
        version: "1".into(),
        pairing_token: Some(offer.pairing_token),
    };
    let ((ws, noise, server), route) = dial_host(
        &offer.direct_urls,
        offer.relay_url.as_deref(),
        &offer.server_id,
        &keys,
        &offer.daemon_pub_key,
        &hello,
    )
    .await?;
    assert_eq!(route, Route::Relay);
    let mut p = Peer(ws, noise, false);
    let board = p
        .rpc(
            "create_space",
            json!({"title":"over relay","customDir":tmp.path().join("relay-space")}),
        )
        .await?;
    let space = board["spaceDir"].as_str().context("missing space")?;
    p.2 = false;
    p.rpc(
        "upsert_note",
        json!({"spaceDir":space,"text":"relayed","x":1,"y":2}),
    )
    .await?;
    if !p.2 {
        assert!(matches!(p.recv().await?,Event{event} if event["event"]=="sietch:board-changed"))
    }
    let scratch = std::path::Path::new(space).join("scratch");
    std::fs::create_dir_all(&scratch)?;
    std::fs::write(scratch.join("payload"), b"abcdef")?;
    let path = format!(
        "/api/file?{}",
        url::form_urlencoded::Serializer::new(String::new())
            .append_pair("space", space)
            .append_pair("path", "scratch/payload")
            .finish()
    );
    let (code, _, data) = p
        .get(&path, vec![("range".into(), "bytes=1-3".into())])
        .await?;
    assert_eq!(code, 206);
    assert_eq!(data, b"bcd");
    let (code, _, sdk) = p
        .get("/bridge/plugin-sdk/v2/sietch-panel.js", vec![])
        .await?;
    assert_eq!(code, 200);
    assert!(!sdk.is_empty());
    hello.pairing_token = None;
    let unreachable = vec![format!(
        "ws://127.0.0.1:{addr_port}/ws/remote",
        addr_port = addr.port()
    )];
    let ((ws, noise, _), route) = dial_host(
        &unreachable,
        Some(&base),
        &offer.server_id,
        &keys,
        &offer.daemon_pub_key,
        &hello,
    )
    .await?;
    assert_eq!(route, Route::Relay);
    let mut fallback = Peer(ws, noise, false);
    assert!(fallback.rpc("list_spaces", json!({})).await?.is_array());
    call("revoke_paired_client", json!({"clientId":server.client_id}))
        .await
        .unwrap();
    for peer in [&mut p, &mut fallback] {
        assert!(timeout(Duration::from_secs(3), peer.recv()).await?.is_err());
    }
    drop(held);
    let recovery = call("set_remote_access", json!({"enabled":true,"port":0}))
        .await
        .unwrap();
    assert_eq!(recovery["relaySecretConfigured"], true);
    let direct = vec![format!("ws://127.0.0.1:{}/ws/remote", recovery["port"])];
    let new_offer = call("create_pairing_offer", json!({})).await.unwrap();
    hello.pairing_token =
        Some(PairingOffer::decode(new_offer["offerUri"].as_str().unwrap())?.pairing_token);
    let (_, route) = dial_host(
        &direct,
        Some(&base),
        &offer.server_id,
        &keys,
        &offer.daemon_pub_key,
        &hello,
    )
    .await?;
    assert_eq!(route, Route::Direct);
    let disabled = call(
        "set_remote_access",
        json!({"enabled":false,"relaySecret":null}),
    )
    .await
    .unwrap();
    assert_eq!(disabled["relayConnected"], false);
    assert_eq!(disabled["relaySecretConfigured"], false);
    assert!(!std::fs::read_to_string(tmp.path().join("remote.json"))?.contains(secret));
    local.shutdown().await?;
    child.wait().await?;
    relay.abort();
    Ok(())
}
async fn await_relay(local: &DaemonClient) -> Result<()> {
    timeout(Duration::from_secs(6), async {
        loop {
            let status = local
                .call("get_remote_daemon_status", json!({}))
                .await
                .unwrap();
            if status["relayConnected"] == true {
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await?;
    Ok(())
}

struct Paired {
    _child: tokio::process::Child,
    _relay: tokio::task::JoinSet<Result<()>>,
    home: tempfile::TempDir,
    local: DaemonClient,
    base: String,
    direct: String,
    offer: PairingOffer,
    keys: Keys,
    hello: ClientHello,
    peer: Peer,
}
impl Paired {
    async fn start() -> Result<Self> {
        let home = tempfile::tempdir()?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("ws://{}", listener.local_addr()?);
        let mut tasks = tokio::task::JoinSet::new();
        tasks.spawn(sietch_relay::serve(listener, Default::default()));
        let (child, local) = launch(home.path()).await?;
        let status = local
            .call(
                "set_remote_access",
                json!({"enabled":true,"port":0,"relayUrl":base}),
            )
            .await
            .unwrap();
        let direct = format!("ws://127.0.0.1:{}/ws/remote", status["port"]);
        await_relay(&local).await?;
        let offer = local.call("create_pairing_offer", json!({})).await.unwrap();
        let offer = PairingOffer::decode(offer["offerUri"].as_str().unwrap())?;
        let keys = Keys::new()?;
        let mut hello = ClientHello {
            client_name: "already paired".into(),
            platform: "test".into(),
            version: "1".into(),
            pairing_token: Some(offer.pairing_token.clone()),
        };
        let (ws, n, _) = connect(&direct, &keys, &offer.daemon_pub_key, &hello).await?;
        hello.pairing_token = None;
        Ok(Self {
            _child: child,
            _relay: tasks,
            home,
            local,
            base,
            direct,
            offer,
            keys,
            hello,
            peer: Peer(ws, n, false),
        })
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn silent_relay_callers_leave_direct_and_authenticated_sessions_available() -> Result<()> {
    let mut test = Paired::start().await?;
    let target = relay_target(&test.offer.daemon_pub_key)?;
    let mut silent = Vec::new();
    timeout(Duration::from_secs(4), async {
        for n in 0..32 {
            let url = client_url(&test.base, &target, &format!("waiting{n}"))?;
            loop {
                match open_socket(&url).await {
                    Ok(ws) => {
                        silent.push(ws);
                        break;
                    }
                    Err(e) if e.to_string().contains("429") => {
                        tokio::time::sleep(Duration::from_millis(5)).await
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    assert_eq!(silent.len(), 32);
    timeout(Duration::from_secs(2), async {
        let (ws, noise, _) = connect(
            &test.direct,
            &test.keys,
            &test.offer.daemon_pub_key,
            &test.hello,
        )
        .await?;
        let mut fresh = Peer(ws, noise, false);
        for p in [&mut test.peer, &mut fresh] {
            assert!(p.rpc("list_spaces", json!({})).await?.is_array());
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    Ok(())
}

#[tokio::test]
async fn live_port_change_is_transactional() -> Result<()> {
    let mut t = Paired::start().await?;
    let held = std::net::TcpListener::bind(("0.0.0.0", 0))?;
    let config = t.home.path().join("remote.json");
    let before = std::fs::read(&config)?;
    let status = t
        .local
        .call("get_remote_daemon_status", json!({}))
        .await
        .unwrap();
    assert!(t
        .local
        .call(
            "set_remote_access",
            json!({"enabled":true,"port":held.local_addr()?.port(),"relayUrl":null})
        )
        .await
        .is_err());
    assert_eq!(std::fs::read(config)?, before);
    let after = t
        .local
        .call("get_remote_daemon_status", json!({}))
        .await
        .unwrap();
    for field in ["port", "relayConnected", "relayUrl", "listenAddr", "error"] {
        assert_eq!(status[field], after[field]);
    }
    assert!(t.peer.rpc("list_spaces", json!({})).await?.is_array());
    connect(&t.direct, &t.keys, &t.offer.daemon_pub_key, &t.hello).await?;
    Ok(())
}

#[tokio::test]
async fn stalled_direct_urls_share_one_budget() -> Result<()> {
    let t = Paired::start().await?;
    let mut blackholes = vec![];
    let mut urls = vec![];
    for _ in 0..5 {
        let l = std::net::TcpListener::bind("127.0.0.1:0")?;
        urls.push(format!("ws://{}/ws/remote", l.local_addr()?));
        blackholes.push(l);
    }
    let start = tokio::time::Instant::now();
    let (_, route) = timeout(
        Duration::from_secs(4),
        dial_host(
            &urls,
            Some(&t.base),
            &t.offer.server_id,
            &t.keys,
            &t.offer.daemon_pub_key,
            &t.hello,
        ),
    )
    .await??;
    assert_eq!(route, Route::Relay);
    assert!(start.elapsed() >= Duration::from_millis(2400));
    urls.push(t.direct.clone());
    let (_, route) = timeout(
        Duration::from_secs(2),
        dial_host(
            &urls,
            Some(&t.base),
            &t.offer.server_id,
            &t.keys,
            &t.offer.daemon_pub_key,
            &t.hello,
        ),
    )
    .await??;
    assert_eq!(route, Route::Direct);
    Ok(())
}
#[tokio::test]
async fn relay_secret_is_scoped_to_a_secure_origin() -> Result<()> {
    use axum::{
        extract::ws::{Message, WebSocketUpgrade},
        routing::get,
        Router,
    };
    let t = Paired::start().await?;
    let update = |v| t.local.call("set_remote_access", v);
    let secret = "test-origin-bound-secret";
    assert!(
        update(json!({"enabled":true,"relayUrl":"ws://relay.invalid","relaySecret":secret}))
            .await
            .is_err()
    );
    let status = update(json!({"enabled":true,"relaySecret":secret}))
        .await
        .unwrap();
    assert_eq!(status["relaySecretConfigured"], true);
    await_relay(&t.local).await?;
    let same = update(json!({"enabled":true,"relayUrl":format!("{}/",t.base)}))
        .await
        .unwrap();
    assert_eq!(same["relaySecretConfigured"], true);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("ws://{}", listener.local_addr()?);
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    // Read the actual encrypted registration at the second origin.
    let app = Router::new().route(
        "/ws/daemon",
        get(move |upgrade: WebSocketUpgrade| async move {
            upgrade.on_upgrade(move |mut ws| async move {
                let Some(Ok(Message::Binary(first))) = ws.recv().await else {
                    return;
                };
                let (proof, challenge) =
                    RegistrationProof::challenge(&Keys::new().unwrap(), &first).unwrap();
                ws.send(Message::Binary(challenge.into())).await.unwrap();
                let Some(Ok(Message::Binary(response))) = ws.recv().await else {
                    return;
                };
                let (_, registration) = proof.verify(&response).unwrap();
                tx.send(registration.relay_secret.is_none()).await.unwrap();
            })
        }),
    );
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let status = update(json!({"enabled":true,"relayUrl":base}))
        .await
        .unwrap();
    assert_eq!(status["relaySecretConfigured"], false);
    assert_eq!(
        timeout(Duration::from_secs(4), rx.recv()).await?,
        Some(true)
    );
    assert!(!std::fs::read_to_string(t.home.path().join("remote.json"))?.contains(secret));
    task.abort();
    for origin in [
        "ws://localhost:8787",
        "ws://[::1]:8787",
        "wss://relay.invalid",
    ] {
        let s = update(json!({"enabled":false,"relayUrl":origin,"relaySecret":secret}))
            .await
            .unwrap();
        assert_eq!(s["relaySecretConfigured"], true);
    }
    Ok(())
}
