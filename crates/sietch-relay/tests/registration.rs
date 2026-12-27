use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use sietch_protocol::*;
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    time::timeout,
};
use uuid::Uuid;

#[tokio::test]
async fn registration_ownership_and_one_time_claim() -> Result<()> {
    timeout(Duration::from_secs(15), scenario()).await?
}
async fn scenario() -> Result<()> {
    let mut process = tokio::process::Command::new(env!("CARGO_BIN_EXE_sietch-relay"))
        .args([
            "--listen",
            "127.0.0.1:0",
            "--auth-secret",
            "test-secret",
            "--max-daemons",
            "1",
            "--max-sessions-per-daemon",
            "1",
        ])
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let line = BufReader::new(process.stdout.take().unwrap())
        .lines()
        .next_line()
        .await?
        .context("startup failed")?;
    let base = format!("ws://{}", line.split_whitespace().last().unwrap());
    let url = daemon_url(&base)?;
    let key = Keys::new()?;
    let id = Uuid::new_v4().to_string();
    for wrong in [None, Some("wrong".into())] {
        let mut ws = open_socket(&url).await?;
        assert!(register(&mut ws, &key, &id, wrong).await.is_err());
    }
    let secret = || Some("test-secret".into());
    let mut first = open_socket(&url).await?;
    let _ = register(&mut first, &key, &id, secret()).await?;
    let mut other = open_socket(&url).await?;
    assert!(register(&mut other, &Keys::new()?, &id, secret())
        .await
        .is_err());
    let mut excess = open_socket(&url).await?;
    assert!(register(
        &mut excess,
        &Keys::new()?,
        &Uuid::new_v4().to_string(),
        secret()
    )
    .await
    .is_err());
    let mut replacement = open_socket(&url).await?;
    let mut channel = register(&mut replacement, &key, &id, secret()).await?;
    assert!(matches!(
        first.next().await,
        None | Some(Err(_)) | Some(Ok(WireMessage::Close(_)))
    ));
    let target = relay_target(&key.public)?;
    let mut caller = open_socket(&client_url(&base, &target, "session")?).await?;
    let msg = replacement.next().await.context("no accept")??;
    let RelayControlMessage::Accept {
        session_id,
        session_token,
    } = channel.decode(&msg.into_data())?;
    assert_eq!(session_id, "session");
    // A pending rendezvous does not consume the sole active bridge permit.
    let mut pending = Vec::new();
    for n in 0..7 {
        pending.push(open_socket(&client_url(&base, &target, &format!("extra{n}"))?).await?);
    }
    assert!(open_socket(&client_url(&base, &target, "overflow")?)
        .await
        .is_err());
    assert!(
        open_socket(&daemon_session_url(&base, &target, "session", "wrong")?)
            .await
            .is_err()
    );
    let endpoint = daemon_session_url(&base, &target, &session_id, &session_token)?;
    let mut peer = open_socket(&endpoint).await?;
    assert!(open_socket(&endpoint).await.is_err());
    {
        let (src, dst) = (&mut caller, &mut peer);
        let bytes = vec![0x93; 65535];
        src.send(WireMessage::Binary(bytes.clone().into())).await?;
        assert_eq!(
            dst.next().await.context("closed")??.into_data().as_ref(),
            bytes
        );
        dst.send(WireMessage::Binary(vec![3, 2, 1].into())).await?;
        assert_eq!(
            src.next().await.context("closed")??.into_data().as_ref(),
            [3, 2, 1]
        );
    }
    assert!(open_socket(&client_url(&base, &target, "active-limit")?)
        .await
        .is_err());
    process.kill().await?;
    Ok(())
}
#[tokio::test]
async fn offline_uuid_cannot_claim_another_key_target() -> Result<()> {
    timeout(Duration::from_secs(8), async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("ws://{}", listener.local_addr()?);
        let relay = tokio::spawn(sietch_relay::serve(listener, Default::default()));
        let endpoint = daemon_url(&base)?;
        let id = Uuid::new_v4().to_string();
        let real = Keys::new()?;
        let target = relay_target(&real.public)?;
        assert_eq!(target.len(), 43);
        let mut original = open_socket(&endpoint).await?;
        register(&mut original, &real, &id, None).await?;
        original.close(None).await?;
        drop(original);
        let mut impostor = open_socket(&endpoint).await?;
        register(&mut impostor, &Keys::new()?, &id, None).await?;
        assert!(open_socket(&client_url(&base, &target, "before")?)
            .await
            .is_err());
        let mut returning = open_socket(&endpoint).await?;
        let mut channel = register(&mut returning, &real, &id, None).await?;
        let mut caller = open_socket(&client_url(&base, &target, "after")?).await?;
        let msg = returning.next().await.context("missing accept")??;
        let RelayControlMessage::Accept {
            session_id,
            session_token,
        } = channel.decode(&msg.into_data())?;
        let mut peer = open_socket(&daemon_session_url(
            &base,
            &target,
            &session_id,
            &session_token,
        )?)
        .await?;
        caller
            .send(WireMessage::Binary(vec![1, 3, 5].into()))
            .await?;
        assert_eq!(
            peer.next()
                .await
                .context("no bridged data")??
                .into_data()
                .as_ref(),
            [1, 3, 5]
        );
        relay.abort();
        Ok::<_, anyhow::Error>(())
    })
    .await?
}

#[tokio::test]
async fn bounded_registrations_and_header_timeout() -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut process = tokio::process::Command::new(env!("CARGO_BIN_EXE_sietch-relay"))
        .args(["--listen", "127.0.0.1:0", "--max-daemons", "1"])
        .env_remove("SIETCH_RELAY_SECRET")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let warning = BufReader::new(process.stderr.take().unwrap())
        .lines()
        .next_line()
        .await?
        .unwrap();
    assert!(warning.contains("WARNING") && warning.contains("open relay"));
    let line = BufReader::new(process.stdout.take().unwrap())
        .lines()
        .next_line()
        .await?
        .unwrap();
    let addr = line.split_whitespace().last().unwrap();
    let mut partial = tokio::net::TcpStream::connect(addr).await?;
    partial
        .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\n")
        .await?;
    let endpoint = format!("ws://{addr}/ws/daemon");
    let mut sockets = Vec::new();
    for _ in 0..64 {
        sockets.push(open_socket(&endpoint).await?);
    }
    let excess = open_socket(&endpoint)
        .await
        .err()
        .context("accepted 65th registration")?;
    assert!(excess.to_string().contains("429"), "{excess}");
    let mut response = vec![];
    let result = timeout(Duration::from_secs(13), partial.read_to_end(&mut response)).await?;
    if let Err(e) = result {
        assert_eq!(e.kind(), std::io::ErrorKind::ConnectionReset)
    }
    assert!(!response.starts_with(b"HTTP/1.1 200"));
    process.kill().await?;
    Ok(())
}
