use super::*;
use std::{
    io::{BufReader, Read},
    net::{TcpListener, TcpStream},
    time::Duration,
};
use tempfile::tempdir;
use tungstenite::Message;

fn sample(name: &str) -> V {
    json!({"name":name,"mediaKind":"image","workflow":{"1":{"class_type":"Example","inputs":{"keep":1}}},"bindings":{
"prompt":{"node":"1","input":"text"},"negativePrompt":{"node":"1","input":"neg"},
"seed":{"node":"1","input":"noise"},"batchCount":{"node":"1","input":"size"},
"image":{"node":"1","input":"image"},"mask":{"node":"1","input":"mask"},
"gain":{"node":"1","input":"scale"},"width":{"node":"1","input":"w"},"height":{"node":"1","input":"h"}
},"defaults":{"height":128}})
}

#[test]
fn crud_and_corruption() -> Result<()> {
    let tmp = tempdir()?;
    let path = tmp.path().join("store");
    let call = |a, p: V| recipes::action(&path, a, &p);
    assert_eq!(call("list_recipes", V::Null)?["recipes"], json!([]));
    call("save_recipe", sample("first"))?;
    call(
        "save_recipe",
        json!({"recipe":sample("second").to_string(),"setDefault":true}),
    )?;
    assert_eq!(call("list_recipes", V::Null)?["default"], "second");
    assert_eq!(
        call("delete_recipe", json!({"name":"second"}))?["default"],
        "first"
    );
    fs::write(&path, "bad")?;
    assert!(recipes::load(&path).is_err());
    assert!(call("save_recipe", sample("other")).is_err());
    assert_eq!(fs::read_to_string(path)?, "bad");
    Ok(())
}
#[test]
fn concurrent_saves() -> Result<()> {
    let tmp = tempdir()?;
    let path = tmp.path().join("store");
    thread::scope(|s| {
        for i in 0..20 {
            let p = &path;
            s.spawn(move || recipes::action(p, "save_recipe", &sample(&i.to_string())).unwrap());
        }
    });
    assert_eq!(recipes::load(&path)?.recipes.len(), 20);
    assert_eq!(fs::read_dir(tmp.path())?.count(), 1);
    Ok(())
}
#[test]
fn inject() -> Result<()> {
    let r = serde_json::from_value(sample("a"))?;
    for custom in [json!({"gain":0.25}), json!(r#"{"gain":0.25}"#)] {
        let g = recipes::apply_bindings(
            &r,
            "sky",
            &json!({"negativePrompt":"cloud","batchCount":2,"width":512,"overrides":custom}),
            &json!({"image":"a","mask":"b"}),
            42,
        )?;
        assert_eq!(
            g["1"]["inputs"],
            json!({"keep":1,"text":"sky","neg":"cloud","noise":42,"size":2,"w":512,"h":128,"scale":0.25,"image":"a","mask":"b"})
        )
    }
    for p in [
        json!({"batchCount":9}),
        json!({"overrides":"{"}),
        json!({"overrides":{"typo":1}}),
    ] {
        assert!(recipes::apply_bindings(&r, "", &p, &V::Null, 0).is_err())
    }
    let mut bad = sample("a");
    bad["bindings"]["gain"]["node"] = json!("missing");
    assert!(
        recipes::apply_bindings(&serde_json::from_value(bad)?, "", &V::Null, &V::Null, 0).is_err()
    );
    Ok(())
}
#[test]
fn import() -> Result<()> {
    let tmp = tempdir()?;
    let path = tmp.path().join("input");
    let read = || catalog::query(&V::Null, "import_workflow", &json!({"path":path}));
    let g = sample("a")["workflow"].clone();
    fs::write(&path, g.to_string())?;
    assert_eq!(read()?["workflow"], g);
    fs::write(
        &path,
        json!({"nodes":[{"id":7,"type":"Test","widgets_values":[1]},{"mode":2},{"mode":4}]})
            .to_string(),
    )?;
    let v = read()?;
    assert_eq!(v["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(v["nodes"][0]["widgets_values"], json!([1]));
    Ok(())
}
#[test]
fn discovery_overrides() -> Result<()> {
    let tmp = tempdir()?;
    let p = tmp.path();
    for sub in [
        "comfy",
        "custom_nodes/a",
        "custom_nodes/.hidden",
        "custom_nodes/b.disabled",
        "custom_nodes/__pycache__",
    ] {
        fs::create_dir_all(p.join(sub))?
    }
    fs::write(p.join("main.py"), "")?;
    let c = json!({"comfyDir":p,"pythonPath":std::env::current_exe()?});
    assert_eq!(discovery::dir(&c).unwrap(), p);
    assert_eq!(discovery::count(p)?, 1);
    assert_eq!(
        discovery::python(&c, Some(p)).unwrap(),
        std::env::current_exe()?
    );
    Ok(())
}

fn http(stream: TcpStream, route: &str, body: &str) -> Result<String> {
    http_status(stream, route, "200 OK", body)
}

fn http_status(mut stream: TcpStream, route: &str, status: &str, body: &str) -> Result<String> {
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut reader = BufReader::new(&stream);
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") {
        ensure!(reader.read_line(&mut head)? > 0, "Unexpected EOF")
    }
    ensure!(head.starts_with(route), "Expected {route}, got {head}");
    let len = head
        .lines()
        .find_map(|l| {
            l.to_lowercase()
                .strip_prefix("content-length: ")?
                .parse()
                .ok()
        })
        .unwrap_or(0);
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes)?;
    write!(stream,"HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{body}",body.len())?;
    Ok(format!("{head}{}", String::from_utf8(bytes)?))
}

static NETWORK: Mutex<()> = Mutex::new(());

#[test]
fn unload_offline_external_server() -> Result<()> {
    let _lock = NETWORK.lock().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0")?;
    server::remember(&json!({"serverUrl":format!("http://{}",listener.local_addr()?)}));
    drop(listener);
    assert_eq!(server::unload(0)?, json!({"unloaded":true,"activeJobs":0}));
    Ok(())
}

#[test]
fn unload_preserves_http_errors() -> Result<()> {
    let _lock = NETWORK.lock().unwrap();
    for status in [403, 503] {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        server::remember(&json!({"serverUrl":format!("http://{}",listener.local_addr()?)}));
        let mock = thread::spawn(move || -> Result<()> {
            http_status(
                listener.accept()?.0,
                "POST /free",
                &format!("{status} Error"),
                "",
            )?;
            Ok(())
        });
        let err = server::unload(0).unwrap_err();
        mock.join().unwrap()?;
        assert!(
            matches!(err.downcast_ref::<ureq::Error>(), Some(ureq::Error::Status(code,_)) if *code == status)
        );
    }
    Ok(())
}

#[test]
fn prefer_saved_media_across_nodes_or_fall_back_to_previews() -> Result<()> {
    let preview = json!({"filename":"preview.png","type":"temp"});
    let mut outputs = json!({"1":{"images":[preview]}});
    assert_eq!(client::output_candidates(&outputs)?, vec![&preview]);
    let video = json!({"filename":"movie.mp4"});
    outputs["2"] = json!({"videos":[video]});
    assert_eq!(client::output_candidates(&outputs)?, vec![&video]);
    let saved = json!({"filename":"final.gif","type":"output"});
    outputs["3"] = json!({"gifs":[saved]});
    assert_eq!(client::output_candidates(&outputs)?, vec![&video, &saved]);
    Ok(())
}

fn run_mock(mode: &'static str) -> Result<()> {
    let _lock = NETWORK.lock().unwrap();
    let tmp = tempdir()?;
    let dir = tmp.path();
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let config = json!({"serverUrl":format!("http://{}",listener.local_addr()?),"autoStart":false,"recipesPath":dir.join("store")});
    let mut recipe = sample("a");
    if mode == "video" {
        recipe["mediaKind"] = json!("video")
    }
    catalog::query(&config, "save_recipe", &recipe)?;
    fs::write(dir.join("ref.png"), "refdata")?;
    let r = serde_json::from_value(
        json!({"jobId":"job","generatorId":"workflow","prompt":"sky","outputDir":dir,"config":config,"params":{"batchCount":2,"seed":-1},"references":[{"mediaKind":"image","path":dir.join("ref.png")}]}),
    )?;
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let mock = thread::spawn(move || -> Result<()> {
        let accept = || listener.accept().unwrap().0;
        let serve = |route, body: &str| http(accept(), route, body);
        serve("GET /system_stats", "{}")?;
        let form = serve("POST /upload/image", r#"{"name":"uploaded.png"}"#)?;
        assert!(
            form.contains("multipart/form-data")
                && form.contains("refdata")
                && form.contains("overwrite\"\r\n\r\ntrue")
        );
        let sock = accept();
        let mut ws = if mode == "poll" {
            drop(sock);
            None
        } else {
            Some(tungstenite::accept(sock).unwrap())
        };
        let prompt = serve("POST /prompt", r#"{"prompt_id":"pid"}"#)?;
        let data: V = serde_json::from_str(prompt.split_once("\r\n\r\n").unwrap().1)?;
        assert_eq!(data["client_id"], "job");
        assert_eq!(data["prompt"]["1"]["inputs"]["image"], "uploaded.png");
        assert_eq!(data["prompt"]["1"]["inputs"]["text"], "sky");
        if mode == "cancel" {
            thread::sleep(Duration::from_millis(150));
            flag.store(true, Ordering::SeqCst);
            serve("POST /interrupt", "{}")?;
            assert!(serve("POST /queue", "{}")?.contains(r#"{"delete":["pid"]}"#));
            return Ok(());
        }
        if let Some(ws) = &mut ws {
            if mode == "error" {
                ws.send(Message::text(r#"{"type":"execution_error","data":{"prompt_id":"pid","exception_message":"bad graph"}}"#))?;
                return Ok(());
            }
            for msg in [
                json!({"type":"executing","data":{"node":"1"}}),
                json!({"type":"progress","data":{"value":1,"max":2}}),
            ] {
                ws.send(Message::text(msg.to_string()))?
            }
            ws.send(Message::binary(vec![
                0, 0, 0, 1, 0, 0, 0, 1, 255, 216, 255, 217,
            ]))?;
            ws.send(Message::text(
                r#"{"type":"executing","data":{"node":null,"prompt_id":"pid"}}"#,
            ))?;
        }
        serve(
            "GET /history/pid",
            if mode == "video" {
                r#"{"pid":{"outputs":{"1":{"gifs":[{"filename":"one.mp4","subfolder":"sub"}],"videos":[{"filename":"two.webm"}]}}}}"#
            } else {
                r#"{"pid":{"outputs":{"0":{"images":[{"filename":"preview.png","type":"temp"}]},"1":{"images":[{"filename":"one a.png","subfolder":"sub","type":"output"},{"filename":"two.png"}]}}}}"#
            },
        )?;
        let view = serve("GET /view?filename=one", "first")?;
        assert!(view.contains("subfolder=sub&type=output"));
        serve("GET /view?filename=two", "second")?;
        serve("GET /system_stats", "{}")?;
        serve(
            "GET /object_info",
            r#"{"A":{"display_name":"FoO","input":{"required":{"x":["INT"]},"optional":{"y":["STRING"]}}},"B":{"category":"foo"},"C":{}}"#,
        )?;
        let free = serve("POST /free", "{}")?;
        assert!(free.contains("\"unload_models\":true") && free.contains("\"free_memory\":true"));
        Ok(())
    });
    let res = generate(r, &cancel);
    if mode == "error" {
        assert!(res.unwrap_err().to_string().contains("bad graph"))
    } else if mode == "cancel" {
        assert_eq!(res.unwrap_err().to_string(), "Cancelled")
    } else {
        let v = res?;
        if mode == "video" {
            assert_eq!(v["mediaKind"], "video");
            assert_eq!(v["mimeType"], "video/mp4")
        }
        assert_eq!(fs::read_to_string(v["path"].as_str().unwrap())?, "first");
        assert_eq!(
            fs::read_to_string(v["extraPaths"][0].as_str().unwrap())?,
            "second"
        );
        assert_eq!(v["metadata"]["outputCount"], 2);
        assert!(v["seed"].as_i64().unwrap() >= 0);
        if mode == "ws" {
            assert_eq!(
                fs::read(dir.join("previews/preview_step001.jpg"))?,
                [255, 216, 255, 217]
            );
            assert_eq!(fs::read_dir(dir.join("previews"))?.count(), 1);
        }
        let info = catalog::query(&config, "inspect_nodes", &json!({"query":"FOO","limit":0}))?;
        assert_eq!(
            info,
            json!({"items":[{"name":"A","category":null,"required":["x"],"optional":["y"]}],"total":2,"returned":1,"truncated":true})
        );
        assert_eq!(server::unload(1)?["unloaded"], false);
        assert_eq!(server::unload(0)?["unloaded"], true);
    }
    mock.join().unwrap()
}
#[test]
fn live_preview_batch() -> Result<()> {
    run_mock("ws")
}
#[test]
fn poll_fallback() -> Result<()> {
    run_mock("poll")
}
#[test]
fn cancel_job() -> Result<()> {
    run_mock("cancel")
}

#[test]
fn execution_error() -> Result<()> {
    run_mock("error")
}
#[test]
fn video_batch() -> Result<()> {
    run_mock("video")
}
#[test]
fn managed_command() -> Result<()> {
    let tmp = tempdir()?;
    let p = tmp.path();
    fs::write(p.join("main.py"), "")?;
    fs::create_dir(p.join("comfy"))?;
    fs::create_dir(p.join("custom_nodes"))?;
    let mut config = json!({"comfyDir":p,"pythonPath":std::env::current_exe()?,"serverUrl":"http://localhost:1234","extraArgs":"--lowvram"});
    let cmd = server::command(&config)?;
    assert_eq!(cmd.get_current_dir(), Some(p));
    assert_eq!(
        cmd.get_args().collect::<Vec<_>>(),
        [
            "main.py",
            "--listen",
            "localhost",
            "--port",
            "1234",
            "--disable-auto-launch",
            "--lowvram"
        ]
    );
    config["extraArgs"] = json!("--listen 0.0.0.0");
    assert!(server::command(&config).is_err());
    config["extraArgs"] = V::Null;
    config["serverUrl"] = json!("http://example.invalid:8188");
    assert!(server::command(&config).is_err());
    Ok(())
}
