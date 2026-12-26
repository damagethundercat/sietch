use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{Client, Method, Response};
use std::time::Duration;
use tempfile::TempDir;
const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/aZkAAAAASUVORK5CYII=";
const ORIGIN: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop";
fn upload() -> V {
    json!({"images":[{"dataBase64":format!("data:image/png;base64,{PNG}"),"filename":"a.png","mimeType":"image/png","mjImageUrl":"https://example.com/a","width":1,"height":1},{"dataBase64":PNG,"mimeType":"image/png","mjImageUrl":"https://example.com/b"}],"mjJobId":"abc","mjPageUrl":"https://example.com","actualPrompt":"edited"})
}
struct Fixture {
    root: TempDir,
    shared: Shared,
    server: http::Server,
    client: Client,
    url: String,
}
impl Fixture {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let shared = Bridge::new(root.path().to_owned());
        let mut server = http::Server::default();
        server.start(&shared, 0, "secret".into()).await.unwrap();
        let port = shared.lock().unwrap().port;
        let url = format!("http://127.0.0.1:{port}/api");
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        Self {
            root,
            shared,
            server,
            client,
            url,
        }
    }
    fn action(&self, name: &str, params: V) -> V {
        self.shared
            .lock()
            .unwrap()
            .action(&json!({"action":name,"params":params}))
            .unwrap()
    }
    async fn post(&self, path: &str, v: V) -> Response {
        self.client
            .post(format!("{}/{path}", self.url))
            .header("X-Sietch-Bridge-Token", "secret")
            .json(&v)
            .send()
            .await
            .unwrap()
    }
    async fn get(&self, path: &str) -> Response {
        self.client
            .get(format!("{}/{path}?token=secret", self.url))
            .send()
            .await
            .unwrap()
    }
}
#[test]
fn flags() {
    use prompt::strip_mj_flags;
    assert_eq!(strip_mj_flags("sci-fi, close-up --ar 3:2 35mm --raw warm light! --v 9 --no text, watermarks --sref https://a https://b --p xyz"),"sci-fi, close-up 35mm warm light!");
    for name in "ar aspect v version niji s stylize c chaos w weird style no sref sw oref ow cref cw p profile personalize seed q quality iw r repeat stop".split_whitespace(){
        assert_eq!(strip_mj_flags(&format!("sky --{name} 1")),"sky");
    }
    assert_eq!(
        strip_mj_flags("sky --raw --fast --relax --turbo --draft --stealth --tile --q=2"),
        "sky"
    );
}
#[test]
fn pairing() {
    let dir = tempfile::tempdir().unwrap();
    let token = files::token(dir.path(), &V::Null).unwrap();
    assert_eq!(token.len(), 32);
    assert!(token
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')));
    assert_eq!(
        files::token(dir.path(), &json!({"pairingToken":"manual"})).unwrap(),
        "manual"
    );
    assert_eq!(
        files::token(dir.path(), &json!({"pairingToken":" "})).unwrap(),
        token
    );
}
#[tokio::test]
async fn cors_and_auth() {
    let f = Fixture::new().await;
    let url = format!("{}/health", f.url);
    for method in [Method::OPTIONS, Method::GET] {
        for bad in ["https://evil.com", "http://evil.com", "null"] {
            let res = f
                .client
                .request(method.clone(), &url)
                .header("Origin", bad)
                .header("X-Sietch-Bridge-Token", "secret")
                .send()
                .await
                .unwrap();
            assert_eq!(res.status(), 403);
        }
    }
    let res = f
        .client
        .request(Method::OPTIONS, &url)
        .header("Origin", ORIGIN)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 204);
    assert_eq!(res.headers()["Access-Control-Allow-Origin"], ORIGIN);
    assert_eq!(res.headers()["Access-Control-Max-Age"], "600");
    assert_eq!(
        res.headers()["Access-Control-Allow-Headers"],
        "Content-Type, X-Sietch-Bridge-Token"
    );
    assert_eq!(
        res.headers()["Access-Control-Allow-Methods"],
        "GET, POST, DELETE, OPTIONS"
    );
    for suffix in ["", "?token=wrong"] {
        assert_eq!(
            f.client
                .get(format!("{url}{suffix}"))
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
    }
    assert!(!f.shared.lock().unwrap().connected());
    let res = f
        .client
        .get(url)
        .header("Origin", ORIGIN)
        .header("X-Sietch-Bridge-Token", "secret")
        .send()
        .await
        .unwrap();
    assert_eq!(res.headers()["Access-Control-Allow-Origin"], ORIGIN);
    assert_eq!(res.json::<V>().await.unwrap()["extensionConnected"], true);
    assert!(f
        .get("state")
        .await
        .json::<V>()
        .await
        .unwrap()
        .get("pairingToken")
        .is_none());
}
#[tokio::test]
async fn events() {
    let f = Fixture::new().await;
    let mut r = f.get("events").await;
    assert_eq!(r.headers()["content-type"], "text/event-stream");
    assert_eq!(r.headers()["cache-control"], "no-cache");
    let mut buffer = String::new();
    for n in [0, 1] {
        if n == 1 {
            f.action("send_prompt", json!({"prompt":"test"}));
        }
        while !buffer.contains("\n\n") {
            buffer.push_str(std::str::from_utf8(&r.chunk().await.unwrap().unwrap()).unwrap());
        }
        let (event, rest) = buffer.split_once("\n\n").unwrap();
        let snapshot: V =
            serde_json::from_str(event.strip_prefix("event: state\ndata: ").unwrap()).unwrap();
        assert_eq!(snapshot["queuedCount"], n);
        assert!(snapshot.get("pairingToken").is_none());
        buffer = rest.to_owned();
    }
}
#[tokio::test]
async fn oversized_body() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let f = Fixture::new().await;
    let port = f.shared.lock().unwrap().port;
    let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let request=format!("POST /api/commit HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Sietch-Bridge-Token: secret\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",LIMIT+1);
    socket.write_all(request.as_bytes()).await.unwrap();
    let mut buf = [0; 12];
    tokio::time::timeout(Duration::from_secs(2), socket.read_exact(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&buf, b"HTTP/1.1 413");
}

#[tokio::test]
async fn doctor_reports_bind_failure_and_recovers() {
    let mut f = Fixture::new().await;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    let config = json!({"bridgePort":port});
    let failed = f.server.describe(&f.shared, &config).await;
    assert_eq!(failed["healthy"], false);
    assert_eq!(failed["doctor"][0]["ok"], false);
    assert_eq!(failed["doctor"][1]["ok"], true);
    assert_eq!(failed["doctor"][2]["ok"], false);
    assert_eq!(failed["doctor"][2]["detail"], "브리지 미실행");
    drop(listener);
    let ready = f.server.describe(&f.shared, &config).await;
    assert_eq!(ready["healthy"], true);
    assert_eq!(ready["doctor"][2]["ok"], true);
    assert_eq!(
        ready["doctor"][2]["detail"],
        "대기 중 (Chrome 확장 연결 시 자동 연동)"
    );
    f.shared.lock().unwrap().seen = Some(Utc::now());
    let connected = f.server.describe(&f.shared, &config).await;
    assert_eq!(connected["doctor"][2]["ok"], true);
    assert_eq!(connected["doctor"][2]["detail"], "연결됨");
    let token = f.shared.lock().unwrap().token.clone();
    assert!(ready["doctor"][1]["detail"]
        .as_str()
        .unwrap()
        .contains(&token));
    assert_eq!(ready["generators"], json!([]));
    assert_eq!(ready["actions"].as_array().unwrap().len(), 2);
    f.server.stop(&f.shared).await;
    assert!(tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .is_ok());
}

#[tokio::test]
async fn queue_and_references() {
    let f = Fixture::new().await;
    let path = f.root.path().join("ref.png");
    let png = STANDARD.decode(PNG).unwrap();
    fs::write(&path, &png).unwrap();
    let r = f.action(
        "send_prompt",
        json!({"prompt":"forest --raw","referencePaths":path}),
    );
    assert_eq!(r["prompts"], json!(["forest"]));
    let id = r["ids"][0].as_str().unwrap();
    let state = f.get("state").await.json::<V>().await.unwrap();
    let url = format!("prompts/{id}/references/0");
    assert_eq!(
        state["prompts"][0]["references"][0]["url"],
        format!("/api/{url}")
    );
    let changes = f.shared.lock().unwrap().changes.subscribe();
    assert_eq!(f.get(&url).await.bytes().await.unwrap(), png);
    assert!(!changes.has_changed().unwrap());
    assert_eq!(
        f.post(&format!("prompts/{id}/filled"), V::Null)
            .await
            .status(),
        200
    );
    let state = f.get("state").await.json::<V>().await.unwrap();
    assert_eq!(state["queuedCount"], 0);
    assert_eq!(state["prompts"][0]["status"], "filled");
    assert_eq!(
        f.client
            .delete(format!("{}/prompts/{id}?token=secret", f.url))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(f.get(&url).await.status(), 404);
    for inputs in [json!(["a", "b"]), json!(r#"["a","b"]"#), json!("a\nb")] {
        let r = f.action(
            "send_prompt",
            json!({"prompts":inputs,"referencePaths":json!([path]).to_string()}),
        );
        assert_eq!(r["count"], 2);
        assert_eq!(r["queuedCount"], 2);
        assert_eq!(
            f.action("clear_queue", json!({"id":r["ids"][0]}))["remaining"],
            1
        );
        assert_eq!(f.action("clear_queue", json!({}))["remaining"], 0);
    }
}

#[tokio::test]
async fn staged_notifications() {
    let f = Fixture::new().await;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    f.shared.lock().unwrap().notify = Arc::new(move |v| {
        tx.send(v)?;
        Ok(())
    });
    let result=f.shared.lock().unwrap().action(&json!({"action":"send_prompt","spaceDir":"selected","params":{"prompt":"sea --v 9","label":"Sea"}})).unwrap();
    let mut body = upload();
    body["promptId"] = result["ids"][0].clone();
    body["images"][0]["mjJobId"] = json!("job");
    assert_eq!(
        f.post("commit", body).await.json::<V>().await.unwrap(),
        json!({"ok":true,"count":2})
    );
    let msg = rx.try_recv().unwrap();
    assert_eq!(msg["jsonrpc"], "2.0");
    assert_eq!(msg["method"], "plugin.commit");
    assert!(msg.get("id").is_none());
    let p = &msg["params"];
    assert_eq!(p["spaceDir"], "selected");
    assert_eq!(p["method"], "midjourney-web-bridge");
    assert_eq!(p["model"], "midjourney-v9");
    assert_eq!(p["prompt"], "sea");
    assert_eq!(p["label"], "Sea");
    assert_eq!(p["stage"], "draft");
    assert_eq!(p["removeSource"], true);
    assert_eq!(
        p["metadata"],
        json!({"actualPrompt":"edited","mjJobId":"job","mjPageUrl":"https://example.com","mjImageUrls":["https://example.com/a","https://example.com/b"]})
    );
    let dir = f.root.path().join("midjourney-bridge-staging");
    for i in 0..2 {
        let path = Path::new(p["paths"][i].as_str().unwrap());
        assert_eq!(path.parent(), Some(dir.as_path()));
        assert_eq!(fs::read(path).unwrap(), STANDARD.decode(PNG).unwrap());
    }
    let image = json!({"dataBase64":PNG});
    for images in [json!([]), json!(vec![image.clone(); 9]), json!([image, {}])] {
        assert_eq!(
            f.post("commit", json!({"images":images})).await.status(),
            400
        );
        assert!(rx.try_recv().is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    }
    assert_eq!(
        f.post("commit", json!({"images":[image],"promptId":"unknown"}))
            .await
            .status(),
        200
    );
    assert!(rx.try_recv().unwrap()["params"].get("spaceDir").is_none());
}
