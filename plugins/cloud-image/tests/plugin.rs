//! Drives the real binary over stdio against a loopback mock provider.
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value as V};
use std::{
    fs,
    io::{BufRead, BufReader, Cursor, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc::{channel, Receiver},
    thread,
    time::Duration,
};

const GOOGLE_KEY: &str = "google-secret-1234";
const OPENAI_KEY: &str = "openai-secret-5678";

struct Plugin {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    seen: String,
    next: u64,
}
impl Plugin {
    fn new() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_sietch-plugin-cloud-image"))
            .env("NO_PROXY", "127.0.0.1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            stdin: child.stdin.take(),
            stdout: BufReader::new(child.stdout.take().unwrap()),
            child,
            seen: String::new(),
            next: 0,
        }
    }
    fn raw(&mut self, line: &str) {
        writeln!(self.stdin.as_mut().unwrap(), "{line}").unwrap();
    }
    fn send(&mut self, method: &str, params: V) -> u64 {
        self.next += 1;
        let id = self.next;
        self.raw(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}).to_string());
        id
    }
    fn read(&mut self) -> V {
        let mut line = String::new();
        assert!(self.stdout.read_line(&mut line).unwrap() > 0, "plugin EOF");
        self.seen.push_str(&line);
        serde_json::from_str(&line).unwrap()
    }
    fn wait(&mut self, id: u64) -> V {
        loop {
            let v = self.read();
            if v["id"] == id {
                return v;
            }
            assert_eq!(v["method"], "plugin.progress");
        }
    }
    fn call(&mut self, method: &str, params: V) -> V {
        let id = self.send(method, params);
        self.wait(id)
    }
    /// Closes stdin and returns everything the process ever printed.
    fn finish(mut self) -> String {
        drop(self.stdin.take());
        self.stdout.read_to_string(&mut self.seen).unwrap();
        let mut stderr = self.child.stderr.take().unwrap();
        stderr.read_to_string(&mut self.seen).unwrap();
        assert!(self.child.wait().unwrap().success());
        assert!(!self.seen.contains(GOOGLE_KEY) && !self.seen.contains(OPENAI_KEY));
        self.seen
    }
}

struct Captured {
    head: String,
    body: Vec<u8>,
}
impl Captured {
    fn json(&self) -> V {
        serde_json::from_slice(&self.body).unwrap()
    }
    fn header(&self, name: &str) -> &str {
        self.head
            .lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim())
            .unwrap_or_default()
    }
}
fn receive(stream: &TcpStream) -> Captured {
    let mut reader = BufReader::new(stream);
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") {
        assert!(reader.read_line(&mut head).unwrap() > 0);
    }
    let mut req = Captured { head, body: vec![] };
    req.body = vec![0; req.header("content-length").parse().unwrap()];
    reader.read_exact(&mut req.body).unwrap();
    req
}
/// Serves one canned response per connection, in order.
fn serve(responses: Vec<(&'static str, V)>) -> (String, Receiver<Captured>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = channel();
    thread::spawn(move || {
        for (status, body) in responses {
            let (mut stream, _) = listener.accept().unwrap();
            tx.send(receive(&stream)).unwrap();
            let body = body.to_string();
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    (url, rx)
}

fn picture(format: image::ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(vec![]);
    image::DynamicImage::new_rgb8(2, 2)
        .write_to(&mut out, format)
        .unwrap();
    out.into_inner()
}
fn config(url: &str) -> V {
    json!({"googleApiKey":format!(" {GOOGLE_KEY} "),"openaiApiKey":OPENAI_KEY,
        "googleBaseUrl":format!("{url}/"),"openaiBaseUrl":format!("{url}/v1/"),
        "extraGoogleModels":"gemini-custom","extraOpenaiModels":"vendor/image-x"})
}
fn request(generator: &str, dir: &Path, config: &V) -> V {
    json!({"jobId":"job-1","generatorId":generator,"prompt":"a red fox","references":[],
        "aspectRatio":null,"imageSize":null,"params":{},"outputDir":dir,"config":config})
}
fn openai_ok(data: &[u8]) -> (&'static str, V) {
    (
        "200 OK",
        json!({"data":[{"b64_json":STANDARD.encode(data)}]}),
    )
}
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn describe_reports_models_without_secrets() {
    let mut p = Plugin::new();
    let empty = p.call("plugin.describe", json!({"config":null}))["result"].take();
    assert_eq!(empty["healthy"], true);
    let list = empty["generators"].as_array().unwrap();
    assert_eq!(
        list.iter()
            .map(|g| g["generatorId"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "gemini-nano-banana-3",
            "gpt-image-2.6-flare",
            "gpt-image-2.6-sunburst"
        ]
    );
    assert!(list.iter().all(|g| g["available"] == false));
    for d in empty["doctor"].as_array().unwrap() {
        assert!(d["ok"] == false && d["detail"] == "Not configured");
    }

    let extras = format!(
        " gemini-custom,gemini-custom\r\nvendor/model.v2, bad id,sneaky:id,../up,a//b,,gpt-image-2.6-flare,{OPENAI_KEY}"
    );
    let full = p.call(
        "plugin.describe",
        json!({"config":{"googleApiKey":GOOGLE_KEY,"openaiApiKey":"  ",
            "extraGoogleModels":extras,"extraOpenaiModels":"gemini-custom\nopen-x"}}),
    )["result"]
        .take();
    let list = full["generators"].as_array().unwrap();
    let ids: Vec<_> = list
        .iter()
        .map(|g| g["generatorId"].as_str().unwrap())
        .collect();
    // The unconfigured OpenAI key is unknown here, so its lookalike is a plain ID.
    assert_eq!(
        ids[3..],
        ["gemini-custom", "vendor~model.v2", OPENAI_KEY, "open-x"]
    );
    for g in list {
        assert_eq!(g["cloud"], true);
        assert_eq!(g["available"], g["provider"] == "google");
        assert_eq!(g["acceptedReferenceKinds"], json!(["image", "mask"]));
        assert_eq!(g["maxReferences"], 8);
        assert_eq!(g["supportsReferences"], true);
    }
    assert_eq!(list[0]["label"], "API · Nano Banana 3");
    assert_eq!(list[4]["label"], "API · vendor/model.v2");
    assert_eq!(full["doctor"][0]["detail"], "Configured");
    assert_eq!(full["doctor"][1]["detail"], "Not configured");
    p.seen.clear();

    // Once configured, a key pasted into the model list is dropped.
    let safe = p.call(
        "plugin.describe",
        json!({"config":{"googleApiKey":GOOGLE_KEY,"openaiApiKey":OPENAI_KEY,
            "extraGoogleModels":extras,"extraOpenaiModels":format!("x-{OPENAI_KEY},{GOOGLE_KEY}/y,open-x")}}),
    );
    let list = safe["result"]["generators"].as_array().unwrap();
    assert_eq!(list.len(), 6);
    assert_eq!(list[5]["generatorId"], "open-x");
    p.finish();
}

#[test]
fn gemini_sends_references_and_decodes_both_spellings() {
    let dir = tempfile::tempdir().unwrap();
    let (png, jpg) = (
        picture(image::ImageFormat::Png),
        picture(image::ImageFormat::Jpeg),
    );
    let answer = |key: &str, data: &[u8]| {
        let image = json!({ key: {"data":STANDARD.encode(data)} });
        (
            "200 OK",
            json!({"candidates":[{"content":{"parts":[{"text":"Here"},image]}}]}),
        )
    };
    let (url, rx) = serve(vec![
        answer("inlineData", &jpg),
        answer("inline_data", &png),
    ]);
    // Wrong extension and declared MIME type: the content decides.
    let (a, b) = (dir.path().join("a.png"), dir.path().join("mask.png"));
    fs::write(&a, &jpg).unwrap();
    fs::write(&b, &png).unwrap();
    let mut r = request(
        "gemini-nano-banana-3",
        &dir.path().join("one"),
        &config(&url),
    );
    r["aspectRatio"] = json!("16:9");
    r["imageSize"] = json!("2K");
    r["params"] = json!({"aspectRatio":"1:1","note":"kept"});
    r["references"] = json!([
        {"id":"a","path":a,"mimeType":"image/png","mediaKind":"image","maskForId":null},
        {"id":"b","path":b,"mimeType":"image/png","mediaKind":"mask","maskForId":"a"}]);
    let mut p = Plugin::new();
    let out = p.call("plugin.generate", r)["result"].take();
    let path = Path::new(out["path"].as_str().unwrap());
    assert!(path.ends_with("one/generated.jpg") && fs::read(path).unwrap() == jpg);
    assert_eq!(out["mimeType"], "image/jpeg");
    assert_eq!(out["mediaKind"], "image");
    assert_eq!(out["method"], "API · Nano Banana 3");
    assert_eq!(out["model"], "gemini-nano-banana-3");
    assert_eq!(
        out["params"],
        json!({"aspectRatio":"16:9","imageSize":"2K","note":"kept"})
    );
    let got = rx.recv().unwrap();
    assert!(got
        .head
        .starts_with("POST /v1beta/models/gemini-nano-banana-3:generateContent HTTP/1.1"));
    assert_eq!(got.header("x-goog-api-key"), GOOGLE_KEY);
    assert!(!got.head.contains(OPENAI_KEY));
    assert_eq!(
        got.json(),
        json!({"contents":[{"role":"user","parts":[
            {"text":"[Reference Image 1 (@1)]"},
            {"inlineData":{"mimeType":"image/jpeg","data":STANDARD.encode(&jpg)}},
            {"text":"[Reference Image 2 (@2)]"},
            {"inlineData":{"mimeType":"image/png","data":STANDARD.encode(&png)}},
            {"text":"a red fox"}]}],
            "generationConfig":{"responseModalities":["TEXT","IMAGE"],
                "imageConfig":{"imageSize":"2K","aspectRatio":"16:9"}}})
    );

    // Custom model, automatic ratio, snake_case response.
    let r = request("gemini-custom", &dir.path().join("two"), &config(&url));
    let out = p.call("plugin.generate", r)["result"].take();
    assert_eq!(out["mimeType"], "image/png");
    assert_eq!(out["method"], "API · gemini-custom");
    let got = rx.recv().unwrap();
    assert!(got
        .head
        .starts_with("POST /v1beta/models/gemini-custom:generateContent "));
    assert_eq!(
        got.json()["generationConfig"]["imageConfig"],
        json!({"imageSize":"1K"})
    );
    p.finish();
}

#[test]
fn openai_generates_with_builtin_and_custom_models() {
    let dir = tempfile::tempdir().unwrap();
    let webp = picture(image::ImageFormat::WebP);
    let (url, rx) = serve(vec![openai_ok(&webp), openai_ok(b"opaque")]);
    let mut p = Plugin::new();
    let mut r = request(
        "gpt-image-2.6-flare",
        &dir.path().join("one"),
        &config(&url),
    );
    r["aspectRatio"] = json!("4:5");
    let out = p.call("plugin.generate", r)["result"].take();
    assert!(out["path"].as_str().unwrap().ends_with("generated.webp"));
    assert_eq!(out["params"]["size"], "816x1024");
    let got = rx.recv().unwrap();
    assert!(got.head.starts_with("POST /v1/images/generations "));
    assert_eq!(
        got.header("authorization"),
        format!("Bearer {}", OPENAI_KEY)
    );
    assert_eq!(
        got.json(),
        json!({"model":"gpt-image-2.6-flare","prompt":"a red fox","size":"816x1024"})
    );

    let mut r = request("vendor~image-x", &dir.path().join("two"), &config(&url));
    r["params"] = json!({"aspectRatio":"16:9","imageSize":"4K"});
    let out = p.call("plugin.generate", r)["result"].take();
    assert_eq!(out["model"], "vendor/image-x");
    assert!(out["path"].as_str().unwrap().ends_with("generated.png"));
    assert_eq!(
        rx.recv().unwrap().json(),
        json!({"model":"vendor/image-x","prompt":"a red fox","size":"4096x2304"})
    );
    p.finish();
}

#[test]
fn openai_edits_send_multipart_references() {
    let dir = tempfile::tempdir().unwrap();
    let png = picture(image::ImageFormat::Png);
    let (url, rx) = serve(vec![openai_ok(&png)]);
    let mut references = vec![];
    for name in ["first.png", "second.png"] {
        let path = dir.path().join(name);
        fs::write(&path, &png).unwrap();
        references.push(json!({"id":name,"path":path,"mimeType":"image/png","mediaKind":"image"}));
    }
    let mut r = request(
        "gpt-image-2.6-sunburst",
        &dir.path().join("out"),
        &config(&url),
    );
    r["references"] = json!(references);
    let mut p = Plugin::new();
    let out = p.call("plugin.generate", r)["result"].take();
    assert_eq!(fs::read(out["path"].as_str().unwrap()).unwrap(), png);
    assert_eq!(out["method"], "API · GPT Image 2.6 Sunburst");
    let got = rx.recv().unwrap();
    assert!(got.head.starts_with("POST /v1/images/edits "));
    assert_eq!(
        got.header("authorization"),
        format!("Bearer {}", OPENAI_KEY)
    );
    let boundary = got
        .header("content-type")
        .strip_prefix("multipart/form-data; boundary=")
        .unwrap();
    let text = String::from_utf8_lossy(&got.body);
    let parts: Vec<_> = text.split(&format!("--{boundary}")).collect();
    let find = |needle: &str| parts.iter().filter(|p| p.contains(needle)).count();
    assert_eq!(find("name=\"image[]\""), 2);
    assert_eq!(
        find("name=\"image[]\"; filename=\"second.png\"\r\nContent-Type: image/png"),
        1
    );
    assert_eq!(find("name=\"model\"\r\n\r\ngpt-image-2.6-sunburst\r\n"), 1);
    assert_eq!(find("name=\"size\"\r\n\r\nauto\r\n"), 1);
    assert_eq!(
        find("name=\"prompt\"\r\n\r\n@1 = input image 1\n@2 = input image 2\na red fox\r\n"),
        1
    );
    assert!(contains(&got.body, &png));
    p.finish();
}

#[test]
fn failures_are_clean_and_never_leak_keys() {
    let dir = tempfile::tempdir().unwrap();
    let leak =
        json!({"error":{"message":format!("Incorrect API key: {OPENAI_KEY} / {GOOGLE_KEY}")}});
    let (url, _rx) = serve(vec![
        ("401 Unauthorized", leak.clone()),
        ("403 Forbidden", leak.clone()),
        ("200 OK", leak),
        ("200 OK", json!({"data":[{"b64_json":"%%%"}]})),
    ]);
    let mut p = Plugin::new();
    let cfg = config(&url);
    let out = dir.path().join("out");
    let mut fail = |r: V, expected: &str| {
        let v = p.call("plugin.generate", r);
        let message = v["error"]["message"].as_str().unwrap();
        assert!(message.contains(expected), "{message}");
    };
    let flare = "gpt-image-2.6-flare";
    let gemini = "gemini-nano-banana-3";
    fail(
        request(flare, &out, &cfg),
        "gpt-image-2.6-flare returned 401 Unauthorized",
    );
    fail(
        request(gemini, &out, &cfg),
        "gemini-nano-banana-3 returned 403 Forbidden",
    );
    fail(request(flare, &out, &cfg), "Provider returned no image");
    fail(request(flare, &out, &cfg), "invalid image data");

    // Local failures. The mock server is gone, so none of these reach it.
    fail(request("nope", &out, &cfg), "Unknown generatorId");
    fail(
        request(flare, &out, &json!({"googleApiKey":GOOGLE_KEY})),
        "Configure provider API key",
    );
    for (key, value, expected) in [
        ("aspectRatio", json!("wide"), "Invalid aspect ratio"),
        ("imageSize", json!("8K"), "Invalid imageSize"),
        ("jobId", json!(""), "Invalid generation parameters"),
        (
            "references",
            json!([{"path":dir.path().join("missing.png"),"mediaKind":"image"}]),
            "Cannot open reference missing.png",
        ),
        (
            "references",
            json!(vec![json!({"path":"x.png","mediaKind":"image"}); 9]),
            "Too many references",
        ),
    ] {
        let mut r = request(gemini, &out, &cfg);
        r[key] = value;
        fail(r, expected);
    }
    let mut bad = cfg.clone();
    bad["openaiBaseUrl"] = json!(format!("ftp://user:{OPENAI_KEY}@host"));
    fail(request(flare, &out, &bad), "Invalid openaiBaseUrl");
    // Connection failures omit the URL, which may embed credentials.
    let bad = config(&format!("http://user:{OPENAI_KEY}@127.0.0.1:1"));
    fail(
        request(flare, &out, &bad),
        "gpt-image-2.6-flare request failed",
    );
    assert!(!out.exists());
    p.finish();
}

#[test]
fn cancel_shutdown_and_protocol_errors() {
    let dir = tempfile::tempdir().unwrap();
    // Accepts requests but never answers.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let accept = || {
        let (stream, _) = listener.accept().unwrap();
        receive(&stream);
        stream
    };
    let closed = |mut stream: TcpStream| {
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        // EOF or reset, but not a timeout.
        match stream.read(&mut [0]) {
            Ok(n) => assert_eq!(n, 0),
            Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::ConnectionReset),
        }
    };
    let out = dir.path().join("out");
    let r = request("gpt-image-2.6-flare", &out, &config(&url));
    let mut p = Plugin::new();

    p.raw("not json");
    assert_eq!(p.read()["error"]["code"], -32700);
    p.raw(r#"{"id":1}"#);
    assert_eq!(p.read()["error"]["code"], -32600);
    assert_eq!(p.call("plugin.nope", json!({}))["error"]["code"], -32601);
    assert_eq!(
        p.call("plugin.unload", json!({}))["result"]["unloaded"],
        true
    );
    assert_eq!(
        p.call("plugin.cancel", json!({"jobId":"ghost"}))["result"]["cancelled"],
        false
    );

    let first = p.send("plugin.generate", r.clone());
    let stream = accept();
    let duplicate = p.call("plugin.generate", r.clone());
    assert_eq!(duplicate["error"]["message"], "Duplicate jobId");
    p.send("plugin.cancel", json!({"jobId":"job-1"}));
    let replies = [p.read(), p.read()];
    let find = |id: u64| replies.iter().find(|v| v["id"] == id).unwrap();
    assert_eq!(find(first)["error"]["code"], -32800);
    assert_eq!(find(first + 2)["result"]["cancelled"], true);
    closed(stream);

    // The ID is free again, and shutdown cancels the running job before replying.
    let second = p.send("plugin.generate", r);
    let stream = accept();
    let shutdown = p.send("plugin.shutdown", json!({}));
    assert_eq!(p.wait(second)["error"]["code"], -32800);
    assert_eq!(p.wait(shutdown)["result"]["ok"], true);
    assert!(p.child.wait().unwrap().success());
    closed(stream);
    assert!(!out.exists());
    p.finish();
}
