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
    assert_eq!(
        call("save_recipe", sample("first"))?["refreshDescribe"],
        true
    );
    call(
        "save_recipe",
        json!({"recipe":sample("second").to_string(),"setDefault":true}),
    )?;
    assert_eq!(call("list_recipes", V::Null)?["default"], "second");
    let deleted = call("delete_recipe", json!({"name":"second"}))?;
    assert_eq!(deleted["refreshDescribe"], true);
    assert_eq!(deleted["default"], "first");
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
        let (g, _) = recipes::apply_bindings(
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

#[test]
fn sequential_batch() -> Result<()> {
    let _lock = NETWORK.lock().unwrap();
    let tmp = tempdir()?;
    let dir = tmp.path();
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let config = json!({"serverUrl":format!("http://{}",listener.local_addr()?),"autoStart":false,"recipesPath":dir.join("store")});
    let mut recipe = sample("batch");
    recipe["workflow"]["2"] =
        json!({"class_type":"EmptyLatentImage","inputs":{"width":512,"height":512,"batch_size":3}});
    recipe["bindings"]["batchCount"] = json!({"node":"2","input":"batch_size"});
    catalog::query(&config, "save_recipe", &recipe)?;
    let request = serde_json::from_value(
        json!({"jobId":"job","generatorId":"workflow","prompt":"sky","outputDir":dir,"config":config,"params":{"batchCount":3,"seed":42,"overrides":{"batchCount":3}}}),
    )?;
    let mock = thread::spawn(move || -> Result<()> {
        let serve = |route: &str, body: &str| http(listener.accept()?.0, route, body);
        serve("GET /system_stats", "{}")?;
        for seed in 42..45 {
            let mut ws = tungstenite::accept(listener.accept()?.0).unwrap();
            let id = format!("pid{seed}");
            let prompt = serve("POST /prompt", &json!({"prompt_id":id}).to_string())?;
            let data: V = serde_json::from_str(prompt.split_once("\r\n\r\n").unwrap().1)?;
            assert_eq!(data["prompt"]["1"]["inputs"]["noise"], seed);
            assert_eq!(data["prompt"]["2"]["inputs"]["batch_size"], 1);
            ws.send(Message::text(
                json!({"type":"executing","data":{"node":null,"prompt_id":id}}).to_string(),
            ))?;
            serve(
                &format!("GET /history/{id}"),
                &json!({id:{"outputs":{"1":{"images":[{"filename":"same.png"}]}}}}).to_string(),
            )?;
            serve("GET /view?filename=same.png", &seed.to_string())?;
        }
        Ok(())
    });
    let result = generate(request, &AtomicBool::new(false))?;
    mock.join().unwrap()?;
    assert_eq!(result["seed"], 42);
    assert_eq!(result["metadata"]["outputCount"], 3);
    assert_eq!(result["path"], json!(dir.join("output_001.png")));
    assert_eq!(
        result["extraPaths"],
        json!([dir.join("output_002.png"), dir.join("output_003.png")])
    );
    for n in 1..=3 {
        assert_eq!(
            fs::read_to_string(dir.join(format!("output_{n:03}.png")))?,
            (41 + n).to_string()
        );
    }
    Ok(())
}

#[test]
fn concise_execution_errors() {
    let mut d = json!({"node_type":"SpectrumKSampler","node_id":"245","exception_type":"RuntimeError","exception_message":"  bad\n  shape  ","current_inputs":"tensor".repeat(2000),"traceback":["long traceback"]});
    let expected = "ComfyUI SpectrumKSampler(#245): RuntimeError: bad shape";
    assert_eq!(client::format_comfy_error(&d), expected);
    assert_eq!(
        client::format_comfy_error(
            &json!({"messages":[["execution_start",{}],["execution_error",d]]})
        ),
        expected
    );
    d["exception_message"] = json!("한".repeat(400));
    let line = client::format_comfy_error(&d);
    assert_eq!(line.chars().count(), 280);
    assert!(line.ends_with("한…"));
}

fn run_mock(mode: &'static str) -> Result<()> {
    let _lock = NETWORK.lock().unwrap();
    let tmp = tempdir()?;
    let dir = tmp.path();
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let config = json!({"serverUrl":format!("http://{}",listener.local_addr()?),"autoStart":false,"recipesPath":dir.join("store")});
    let mut recipe = sample("a");
    recipe["workflow"]["2"] =
        json!({"class_type":"CheckpointLoader","inputs":{"ckpt_name":"base"}});
    recipe["workflow"]["3"] = json!({"class_type":"Example","inputs":{"model":["2",0],"cfg":2.0,"sampler_name":"s","scheduler":"t","steps":10}});
    recipe["bindings"]["batchCount"] = json!({"node":"3","input":"steps"});
    recipe["defaults"]["loras"] = json!([{"name":"a.pt","strength":0.25}]);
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
        for _ in 0..2 {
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
            assert_eq!(
                data["extra_data"],
                json!({"sietch":true,"preview_method":"taesd"})
            );
            assert_eq!(data["prompt"]["3"]["inputs"]["model"], json!(["4", 0]));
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
                ws.send(Message::binary(if mode == "video" {
                    let meta = br#"{"image_type":"image/png","prompt_id":"pid"}"#;
                    [&[0, 0, 0, 4, 0, 0, 0, meta.len() as u8], &meta[..], b"png"].concat()
                } else {
                    vec![0, 0, 0, 1, 0, 0, 0, 1, 255, 216, 255, 217]
                }))?;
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
        }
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
            assert_eq!(v["mimeType"], "video/mp4");
            assert_eq!(fs::read(dir.join("previews/preview_step002.png"))?, b"png");
        }
        assert_eq!(fs::read_to_string(v["path"].as_str().unwrap())?, "first");
        assert_eq!(
            fs::read_to_string(v["extraPaths"][0].as_str().unwrap())?,
            "second"
        );
        assert_eq!(
            v["metadata"],
            json!({"panelId":"studio","pluginId":"comfyui-headless","genHeight":128,"upscaleMode":"off","outputCount":4,"promptId":"pid","sampler":"s","scheduler":"t","recipe":"a"})
        );
        assert_eq!(v["jobId"], "job");
        assert_eq!(v["model"], "comfyui-headless:workflow (a)");
        assert_eq!(v["checkpoint"], "base");
        assert_eq!(v["loras"], json!([{"name":"a.pt","strength":0.25}]));
        assert_eq!(v["steps"], 1);
        assert_eq!(v["extraPaths"].as_array().unwrap().len(), 3);
        assert_eq!(v["cfg"], 2.0);
        assert!(v["seed"].as_i64().unwrap() >= 0);
        if mode == "ws" {
            assert_eq!(
                fs::read(dir.join("previews/preview_step001.jpg"))?,
                [255, 216, 255, 217]
            );
            assert_eq!(fs::read_dir(dir.join("previews"))?.count(), 2);
        }
        let info = catalog::query(&config, "inspect_nodes", &json!({"query":"FOO","limit":0}))?;
        assert_eq!(
            info,
            json!({"items":[{"name":"A","displayName":"FoO","category":null,"required":["x"],"optional":["y"]}],"total":2,"returned":1,"truncated":true})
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
            "--lowvram",
            "--preview-method",
            "taesd"
        ]
    );
    for extra in ["--preview-method latent2rgb", "--preview-method=none"] {
        config["extraArgs"] = json!(extra);
        let cmd = server::command(&config)?;
        assert_eq!(
            cmd.get_args().skip(6).collect::<Vec<_>>(),
            extra.split_whitespace().collect::<Vec<_>>()
        );
    }
    config["extraArgs"] = json!("--listen 0.0.0.0");
    assert!(server::command(&config).is_err());
    config["extraArgs"] = V::Null;
    config["serverUrl"] = json!("http://example.invalid:8188");
    assert!(server::command(&config).is_err());
    Ok(())
}

#[test]
fn lora_catalog_and_studio() -> Result<()> {
    let tmp = tempdir()?;
    let root = tmp.path();
    for sub in ["comfy", "custom_nodes", "models/loras/sub/nested"] {
        fs::create_dir_all(root.join(sub))?
    }
    fs::write(root.join("main.py"), "")?;
    for file in [
        "a.pt",
        "sub/nested/b.CKPT",
        "sub/nested/a.safetensors",
        "skip.txt",
    ] {
        fs::write(root.join("models/loras").join(file), "")?
    }
    let c =
        json!({"comfyDir":root,"recipesPath":root.join("store"),"serverUrl":"http://127.0.0.1:1"});
    let list = catalog::query(&c, "list_loras", &json!({"query":"NEST","limit":1}))?;
    let folder = Path::new("sub").join("nested");
    assert_eq!(
        list,
        json!({"items":[{"name":folder.join("a.safetensors"),"folder":"sub","folderBaseModel":"sub","label":"a.safetensors","trainedWords":[],"hasPreview":false,"modelName":null,"baseModel":"sub"}],"folders":["sub"],"baseModels":["sub"],"returned":1,"total":2,"truncated":true})
    );
    let d = catalog::query(&c, "describe", &V::Null)?;
    assert_eq!(
        d["panels"],
        json!([{"id":"studio","title":"로컬 스튜디오","entry":"ui/index.html","minWidth":340,"minHeight":240,"peerPlugins":["local-inference"]},{"id":"loras","title":"로라 매니저","entry":"ui/loras.html","minWidth":340,"minHeight":260}])
    );
    let schema = d["generators"][0]["paramsSchema"].as_array().unwrap();
    assert_eq!(
        schema.iter().find(|f| f["kind"] == "loras").unwrap()["options"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    Ok(())
}

#[test]
fn lora_chain_and_provenance() -> Result<()> {
    let mut raw = json!({"name":"test","mediaKind":"image","bindings":{},"workflow":{
      "2":{"class_type":"UNETLoader","inputs":{"unet_name":"base"}},
      "9":{"class_type":"CLIPLoader","inputs":{}},
      "10":{"class_type":"Example","inputs":{"model":["2",0],"clip":["9",0],"steps":99}},
      "aux":{"class_type":"Example","inputs":{"model":["2",0],"other":["2",1],"cfg":3.5,"steps":12,"sampler_name":"s","scheduler":"t"}},
      "8":{"class_type":"LoraLoader","inputs":{"clip":["9",0],"lora_name":"c.pt","strength_model":0.3,"data":json!([{"file":"d.ckpt"}]).to_string()}}
    },"defaults":{"loras":[{"name":"a.pt","strength":1},{"enabled":false,"name":"x","strength":1},{"name":"b.pt","strength":-0.5}]}});
    let tmp = tempdir()?;
    let path = tmp.path().join("store");
    recipes::action(&path, "save_recipe", &raw)?;
    let listed = recipes::action(&path, "list_recipes", &V::Null)?;
    assert_eq!(
        listed["recipes"][0]["embeddedLoras"],
        json!(["c.pt", "d.ckpt"])
    );
    assert_eq!(
        listed["recipes"][0]["defaultLoras"],
        raw["defaults"]["loras"]
    );
    let run = |value: &V, p: V| {
        recipes::apply_bindings(&serde_json::from_value(value.clone())?, "", &p, &V::Null, 0)
    };
    let (g, l) = run(&raw, V::Null)?;
    assert_eq!(g["11"]["inputs"]["model"], json!(["2", 0]));
    assert_eq!(g["11"]["inputs"]["clip"], json!(["9", 0]));
    assert_eq!(
        g["12"],
        json!({"class_type":"LoraLoader","inputs":{"model":["11",0],"clip":["11",1],"lora_name":"b.pt","strength_model":-0.5,"strength_clip":-0.5}})
    );
    for id in ["10", "aux"] {
        assert_eq!(g[id]["inputs"]["model"], json!(["12", 0]))
    }
    for id in ["10", "8"] {
        assert_eq!(g[id]["inputs"]["clip"], json!(["12", 1]))
    }
    assert_eq!(g["aux"]["inputs"]["other"], json!(["2", 1]));
    assert_eq!(
        client::extract_provenance(&g, &l),
        json!({"checkpoint":"base","steps":12,"cfg":3.5,"sampler":"s","scheduler":"t","loras":[{"name":"a.pt","strength":1.0},{"name":"b.pt","strength":-0.5},{"name":"c.pt","strength":0.3}]})
    );
    assert_eq!(run(&raw, json!({"loras":[]}))?.0, raw["workflow"]);
    for bad in [
        json!(null),
        json!([{"name":" ","strength":0}]),
        json!([{"name":"a","strength":6}]),
        json!([{"enabled":1}]),
    ] {
        assert!(run(&raw, json!({"loras":bad})).is_err())
    }
    raw["workflow"]["2"]["class_type"] = json!("CheckpointLoaderSimple");
    assert_eq!(
        run(&raw, V::Null)?.0["11"]["inputs"]["clip"],
        json!(["2", 1])
    );
    raw["workflow"]["2"]["class_type"] = json!("Other");
    assert!(run(&raw, V::Null).is_err());
    raw["loraHook"] = json!({"model":["2",1]});
    let (g, _) = run(&raw, V::Null)?;
    assert_eq!(g["11"]["class_type"], "LoraLoaderModelOnly");
    assert!(g["12"]["inputs"].get("clip").is_none());
    assert_eq!(g["aux"]["inputs"]["other"], json!(["12", 0]));
    raw["loraHook"]["clip"] = json!(["9", 0]);
    assert_eq!(
        run(&raw, V::Null)?.0["10"]["inputs"]["clip"],
        json!(["12", 1])
    );
    Ok(())
}

#[cfg(windows)]
#[test]
fn portable_python_arguments() -> Result<()> {
    let tmp = tempdir()?;
    let dir = tmp.path();
    for name in ["comfy", "custom_nodes", "PyThOn_EmBeDeD"] {
        fs::create_dir(dir.join(name))?;
    }
    fs::write(dir.join("main.py"), "")?;
    let python = dir.join("PyThOn_EmBeDeD/python.exe");
    fs::write(&python, "")?;
    for extra in ["", "--windows-standalone-build"] {
        let config = json!({"comfyDir":dir,"pythonPath":python,"extraArgs":extra});
        let cmd = server::command(&config)?;
        let args = cmd
            .get_args()
            .map(|s| s.to_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(&args[..4], ["-I", "-W", "ignore::FutureWarning", "main.py"]);
        assert_eq!(
            args.iter()
                .filter(|&&s| s == "--windows-standalone-build")
                .count(),
            1
        );
    }
    Ok(())
}

#[test]
fn tag_ranking_quotes_and_refresh() -> Result<()> {
    let tmp = tempdir()?;
    let path = tmp.path().join("tags.csv");
    let data="name,category,post_count,description\r\nlong_hair,0,12,\"긴머리, \"\"머리\"\"\"\r\nlong_hair_blue,4,50,blue\r\nvery_long_hair,0,90,hair\r\nsky,1,100,\"long hair\r\nblue\"\r\n";
    fs::write(&path, data)?;
    let c = json!({"tagsPath":path});
    let search = |q: &str| tags::search(&c, &json!({"query":q}));
    assert_eq!(search("")?["items"][0]["name"], "sky");
    let r = search("LONG HAIR")?;
    assert_eq!(r["total"], 4);
    assert_eq!(
        r["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["long_hair", "long_hair_blue", "very_long_hair", "sky"]
    );
    assert_eq!(
        search("긴머리")?["items"][0]["description"],
        "긴머리, \"머리\""
    );
    fs::write(&path, format!("{data}new,1,200,added\n"))?;
    assert_eq!(search("")?["items"][0]["postCount"], 200);
    Ok(())
}

#[test]
fn sidecar_and_preview_boundary() -> Result<()> {
    let tmp = tempdir()?;
    let dir = tmp.path();
    for sub in [
        "comfy",
        "custom_nodes",
        "models/loras/group/sub",
        "models/checkpoints/nested",
        "models/diffusion_models",
        "user/default/workflows/dir",
    ] {
        fs::create_dir_all(dir.join(sub))?
    }
    fs::write(dir.join("main.py"), "")?;
    let model = dir.join("models/loras/group/sub/test.pt");
    fs::write(&model, "")?;
    fs::write(
        model.with_extension("metadata.json"),
        r#"{"model_name":"label","civitai":{"baseModel":"Family","trainedWords":["trigger",1]}}"#,
    )?;
    fs::write(model.with_extension("preview.jpg"), [1, 2, 3])?;
    let c = json!({"comfyDir":dir});
    let r = catalog::query(
        &c,
        "list_loras",
        &json!({"folder":"group","query":"TRIG","baseModel":"family"}),
    )?;
    assert_eq!(r["total"], 1);
    let item = &r["items"][0];
    assert_eq!(item["trainedWords"], json!(["trigger"]));
    assert_eq!(item["modelName"], "label");
    assert_eq!(item["hasPreview"], true);
    let preview = |name: &V| catalog::query(&c, "lora_preview", &json!({"name":name}));
    assert_eq!(
        preview(&item["name"])?["dataUrl"],
        "data:image/jpeg;base64,AQID"
    );
    assert!(preview(&json!("../test.pt")).is_err());
    assert!(preview(&json!("group\\..\\test.pt")).is_err());
    assert!(preview(&json!(model)).is_err());
    let image = fs::File::create(model.with_extension("preview.jpg"))?;
    image.set_len(4 * 1024 * 1024)?;
    assert!(preview(&item["name"])?["dataUrl"].is_string());
    image.set_len(4 * 1024 * 1024 + 1)?;
    assert!(preview(&item["name"])?["dataUrl"].is_null());
    let outside = dir.join("outside.png");
    fs::write(&outside, "data")?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, model.with_extension("png"))?;
    #[cfg(windows)]
    let _ = std::os::windows::fs::symlink_file(&outside, model.with_extension("png"));
    assert!(preview(&item["name"])?["dataUrl"].is_null());
    for p in [
        "models/checkpoints/nested/a.ckpt",
        "models/diffusion_models/b.gguf",
        "user/default/workflows/dir/work.json",
    ] {
        fs::write(dir.join(p), "")?
    }
    let models = catalog::query(&c, "list_models", &V::Null)?;
    assert_eq!(
        models["checkpoints"][0],
        json!(Path::new("nested").join("a.ckpt"))
    );
    assert_eq!(models["diffusionModels"][0], "b.gguf");
    assert_eq!(
        catalog::query(&c, "list_workflows", &V::Null)?["items"][0]["name"],
        "dir/work.json"
    );
    Ok(())
}

#[test]
fn controls_and_shared_upscale() -> Result<()> {
    let tmp = tempdir()?;
    let path = tmp.path().join("store");
    let mut raw = json!({"name":"test","mediaKind":"image","bindings":{},"workflow":{
    "a":{"class_type":"Loader","inputs":{"ckpt_name":"original"}},
    "b":{"class_type":"Sampler","inputs":{"steps":16,"cfg":5,"sampler_name":"s","scheduler":"t"}},
    "c":{"class_type":"Latent","inputs":{"width":512,"height":768,"batch_size":2}},
    "d":{"class_type":"ImageScaleBy","inputs":{"image":["b",1]}},
    "e":{"class_type":"SaveImage","inputs":{"images":["d",0]}},
    "f":{"class_type":"PreviewImage","inputs":{"images":["d",0]}}
    }});
    recipes::action(&path, "save_recipe", &raw)?;
    let listing = recipes::action(&path, "list_recipes", &V::Null)?;
    assert_eq!(
        listing["recipes"][0]["controls"],
        json!({"checkpoint":"original","checkpointKind":"checkpoint","steps":16,"cfg":5,"sampler":"s","scheduler":"t","width":512,"height":768,"batchCount":2,"hasUpscale":true})
    );
    let run = |r: &V, p: V| {
        recipes::apply_bindings(&serde_json::from_value(r.clone())?, "", &p, &V::Null, 0)
    };
    assert_eq!(
        run(&raw, json!({"steps":null,"upscaleEnabled":true}))?.0,
        raw["workflow"]
    );
    let (graph, _) = run(
        &raw,
        json!({"checkpoint":"other","steps":32,"cfg":2.5,"sampler":"p","scheduler":"q","width":640,"upscaleEnabled":false}),
    )?;
    assert_eq!(graph["a"]["inputs"]["ckpt_name"], "other");
    assert_eq!(
        graph["b"]["inputs"],
        json!({"steps":32,"cfg":2.5,"sampler_name":"p","scheduler":"q"})
    );
    assert_eq!(graph["c"]["inputs"]["width"], 640);
    assert!(graph.get("d").is_none());
    for id in ["e", "f"] {
        assert_eq!(graph[id]["inputs"]["images"], json!(["b", 1]));
    }
    raw["workflow"]["g"] = json!({"class_type":"Other","inputs":{"link":["d",0]}});
    assert!(run(&raw, json!({"upscaleEnabled":false}))?
        .0
        .get("d")
        .is_some());
    Ok(())
}

#[test]
fn warm_unavailable() -> Result<()> {
    let _guard = NETWORK.lock().unwrap();
    let tmp = tempdir()?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let config =
        json!({"serverUrl":format!("http://{}",listener.local_addr()?), "comfyDir":tmp.path()});
    let mock = thread::spawn(move || http(listener.accept()?.0, "GET /system_stats", "null"));
    assert_eq!(
        catalog::query(&config, "warm_server", &V::Null)?,
        json!({"status":"unavailable"})
    );
    mock.join().unwrap()?;
    Ok(())
}

#[test]
fn managed_fixture() {
    if std::env::var_os("SIETCH_TEST_CHILD").is_some() {
        thread::sleep(Duration::from_secs(20));
    }
}

#[test]
fn managed_warm_reuse_and_unload() -> Result<()> {
    let _guard = NETWORK.lock().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let config = json!({"serverUrl":format!("http://{}",listener.local_addr()?)});
    let mock = thread::spawn(move || -> Result<()> {
        for response in ["null", "null", "{}"] {
            http(listener.accept()?.0, "GET /system_stats", response)?;
        }
        let body = http(listener.accept()?.0, "POST /free", "{}")?;
        assert!(body.contains("\"free_memory\":true") && body.contains("\"unload_models\":true"));
        http_status(listener.accept()?.0, "POST /free", "503 Error", "")?;
        Ok(())
    });
    server::install_fixture(server::base(&config))?;
    assert_eq!(
        catalog::query(&config, "warm_server", &V::Null)?["status"],
        "starting"
    );
    server::ready(&config, &AtomicBool::new(false), None)?;
    let pid = server::managed_pid().unwrap();
    server::unload(0)?;
    assert_eq!(server::managed_pid(), Some(pid));
    server::unload(0)?;
    assert_eq!(server::managed_pid(), None);
    mock.join().unwrap()
}

#[test]
fn external_server_lifecycle() -> Result<()> {
    let _guard = NETWORK.lock().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let config = json!({"serverUrl":format!("http://{}",listener.local_addr()?),"autoStart":false});
    let mock = thread::spawn(move || -> Result<()> {
        http(listener.accept()?.0, "GET /system_stats", "{}")?;
        http(listener.accept()?.0, "GET /system_stats", "{}")?;
        for _ in 0..2 {
            let request = http(listener.accept()?.0, "POST /free", "{}")?;
            assert!(
                request.contains("\"free_memory\":true")
                    && request.contains("\"unload_models\":true")
            );
        }
        http(listener.accept()?.0, "GET /system_stats", "{}")?;
        Ok(())
    });
    let call = |a| catalog::query(&config, a, &V::Null);
    assert_eq!(call("warm_server")?, json!({"status":"ready"}));
    let started = call("start_server")?;
    assert_eq!(started["managed"], false);
    assert_eq!(started["online"], true);
    assert_eq!(call("free_vram")?, json!({"freed":true}));
    assert_eq!(call("stop_server")?, json!({"stopped":true,"online":true}));
    mock.join().unwrap()
}

#[test]
fn saved_recipe_guides() -> Result<()> {
    let tmp = tempdir()?;
    let path = tmp.path().join("store");
    let cfg = json!({"recipesPath":path,"serverUrl":"http://127.0.0.1:1"});
    let mut raw = sample("scene");
    raw["promptGuide"] = json!({"summary":"shot","content":"pan"});
    recipes::action(&path, "save_recipe", &raw)?;
    let describe = || catalog::query(&cfg, "describe", &V::Null);
    let first = describe()?;
    let generator = &first["generators"][0];
    assert_eq!(
        generator["paramsSchema"][0]["options"][0]["guideId"],
        "scene"
    );
    let guide = &generator["promptGuides"]["scene"];
    assert_eq!(guide["content"], "pan");
    assert_eq!(guide["revision"].as_str().unwrap().len(), 16);
    raw["promptGuide"] = json!({"id":"film","revision":"v2","summary":"take","content":"tilt"});
    recipes::action(&path, "save_recipe", &raw)?;
    assert_eq!(
        describe()?["generators"][0]["promptGuides"]["film"],
        raw["promptGuide"]
    );
    Ok(())
}

#[test]
fn prompt_style_is_explicit_or_inferred() -> Result<()> {
    let tmp = tempdir()?;
    let path = tmp.path().join("store");
    let call = |a, p: V| recipes::action(&path, a, &p);
    let styles = |name: &str, style: V, guide: V| -> Result<(V, V)> {
        let mut raw = sample(name);
        raw["promptStyle"] = style;
        raw["promptGuide"] = guide;
        call("save_recipe", raw)?;
        let got = call("get_recipe", json!({"name":name}))?;
        let list = call("list_recipes", V::Null)?;
        let entry = list["recipes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == name)
            .unwrap();
        for key in ["promptStyle", "explicitPromptStyle"] {
            assert_eq!(got[key], entry[key], "{name} {key}");
        }
        // The recipe itself holds only what was saved.
        assert_eq!(got["recipe"]["promptStyle"], got["explicitPromptStyle"]);
        Ok((
            got["promptStyle"].clone(),
            got["explicitPromptStyle"].clone(),
        ))
    };
    let moss = json!({"summary":"Describe one scene in natural language","content":"Describe the subject and action first, then the setting, camera angle, light and materials. Quote any visible text."});
    let pixel = json!({"summary":"Anima tags with 4x PiD decode","content":"Use comma-separated subject, appearance, composition and background tags. Select base size. PiD outputs 4x per axis."});
    for (name, style, guide, expected, explicit) in [
        ("MOSS", V::Null, moss.clone(), "natural", V::Null),
        (
            "ANIMA-PixelDecoder",
            V::Null,
            pixel.clone(),
            "tags",
            V::Null,
        ),
        ("ANIMA", V::Null, V::Null, "tags", V::Null),
        (
            "korean",
            V::Null,
            json!("장면을 자연어로 쓰세요"),
            "natural",
            V::Null,
        ),
        ("MOSS", json!("tags"), moss.clone(), "tags", json!("tags")),
        (
            "ANIMA",
            json!("natural"),
            pixel,
            "natural",
            json!("natural"),
        ),
        ("MOSS", json!(" "), moss, "natural", V::Null),
    ] {
        assert_eq!(
            styles(name, style, guide)?,
            (json!(expected), explicit),
            "{name}"
        );
    }
    assert!(styles("bad", json!("prose"), V::Null).is_err());
    Ok(())
}
#[test]
fn sampling_offline() -> Result<()> {
    let config = json!({"serverUrl":"http://127.0.0.1:1","autoStart":true});
    let v = catalog::query(&config, "list_sampling_options", &V::Null)?;
    assert_eq!(v["source"], "fallback");
    assert_eq!(v["samplers"].as_array().unwrap().len(), 26);
    assert_eq!(v["schedulers"].as_array().unwrap().len(), 9);
    assert_eq!(v["samplers"][25], "uni_pc_bh2");
    assert_eq!(v["schedulers"][8], "kl_optimal");
    Ok(())
}

#[test]
fn sampling_live_and_split_nodes() -> Result<()> {
    for split in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let config = json!({"serverUrl":format!("http://{}",listener.local_addr()?)});
        let mock = thread::spawn(move || -> Result<()> {
            http(listener.accept()?.0, "GET /system_stats", "{}")?;
            if split {
                http_status(
                    listener.accept()?.0,
                    "GET /object_info/KSampler ",
                    "404 Not Found",
                    "{}",
                )?;
                http(
                    listener.accept()?.0,
                    "GET /object_info/KSamplerSelect ",
                    r#"{"KSamplerSelect":{"input":{"required":{"sampler_name":[["custom"]]}}}}"#,
                )?;
                http(
                    listener.accept()?.0,
                    "GET /object_info/BasicScheduler ",
                    r#"{"BasicScheduler":{"input":{"required":{"scheduler":["COMBO",{"options":["sched"]}]}}}}"#,
                )?;
            } else {
                http(
                    listener.accept()?.0,
                    "GET /object_info/KSampler ",
                    r#"{"KSampler":{"input":{"required":{"sampler_name":[["custom"]],"scheduler":[["sched"]]}}}}"#,
                )?;
            }
            http(listener.accept()?.0, "GET /system_stats", "{}")?;
            Ok(())
        });
        for _ in 0..2 {
            let v = catalog::query(&config, "list_sampling_options", &V::Null)?;
            assert_eq!(
                v,
                json!({"source":"live","samplers":["custom"],"schedulers":["sched"]})
            );
        }
        mock.join().unwrap()?;
        assert_eq!(
            catalog::query(&config, "list_sampling_options", &V::Null)?["source"],
            "fallback"
        );
    }
    Ok(())
}

#[test]
fn sha256_vectors() -> Result<()> {
    for (input, expected) in [
        (
            "",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        (
            "abc",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
        (
            "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
        ),
    ] {
        assert_eq!(sha256::digest(input.as_bytes())?, expected);
    }
    assert_eq!(
        sha256::digest(io::repeat(b'a').take(1_000_000))?,
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
    Ok(())
}

#[test]
fn lora_details() -> Result<()> {
    let tmp = tempdir()?;
    let dir = tmp.path();
    let root = dir.join("models/loras");
    fs::create_dir_all(root.join("sub"))?;
    fs::create_dir_all(dir.join("custom_nodes"))?;
    fs::create_dir_all(dir.join("comfy"))?;
    fs::write(dir.join("main.py"), "")?;
    let file = root.join("sub/test.safetensors");
    let meta = json!({"__metadata__":{"ss_trained_words":"alpha, beta","ss_base_model_version":"SDXL","ss_output_name":"Test","modelspec.description":"desc","ss_tag_frequency":r#"{"a":{"blue":4,"red":5},"b":{"blue":3}}"#}});
    let header = serde_json::to_vec(&meta)?;
    let mut bytes = (header.len() as u64).to_le_bytes().to_vec();
    bytes.extend(header);
    bytes.extend([0xff; 100]);
    fs::write(&file, &bytes)?;
    fs::write(file.with_extension("civitai.info"),json!({"modelId":12,"id":34,"model":{"name":"Model"},"name":"V1","trainedWords":["beta"],"images":[{"url":"https://example.org/a"}]}).to_string())?;
    fs::write(file.with_extension("json"), r#"{"baseModel":"XL"}"#)?;
    let c = json!({"comfyDir":dir});
    let query = |name: &str| catalog::query(&c, "lora_detail", &json!({"name":name}));
    let v = query("sub/test.safetensors")?;
    assert_eq!(v["sizeBytes"], bytes.len());
    assert_eq!(v["fileName"], "test.safetensors");
    assert_eq!(v["folder"], "sub");
    assert_eq!(v["title"], "Test");
    assert_eq!(v["description"], "desc");
    assert_eq!(v["baseModel"], "SDXL");
    assert_eq!(v["trainedWords"], json!(["beta", "alpha"]));
    assert_eq!(v["topTags"], json!(["blue", "red"]));
    assert_eq!(
        v["civitai"],
        json!({"modelId":12,"versionId":34,"url":"https://civitai.com/models/12?modelVersionId=34","modelName":"Model","versionName":"V1","baseModel":"XL","trainedWords":["beta"],"previewUrl":"https://example.org/a"})
    );
    assert!(v["sha256"].is_null() && v["civitaiError"].is_null());
    assert_eq!(fs::read(&file)?, bytes);
    for path in [
        "../test.pt",
        r"..\test.pt",
        "sub/../sub/test.safetensors",
        file.to_str().unwrap(),
    ] {
        assert!(query(path).is_err());
    }
    fs::write(root.join("bad.safetensors"), u64::MAX.to_le_bytes())?;
    fs::write(root.join("bad.txt"), "trigger")?;
    assert_eq!(
        query("bad.safetensors")?["trainedWords"],
        json!(["trigger"])
    );
    Ok(())
}

#[test]
fn civitai_cache() -> Result<()> {
    let tmp = tempdir()?;
    let cache = tmp.path().join("cache.json");
    let file = tmp.path().join("lora.pt");
    fs::write(&file, b"abc")?;
    let mut hash = None;
    let missing = lora::cached(&cache, "key", &file, &mut hash, |_| Ok(None))?;
    assert!(missing.is_null());
    assert_eq!(hash.as_deref(), Some(sha256::digest(&b"abc"[..])?.as_str()));
    assert!(lora::cached(&cache, "key", &file, &mut None, |_| panic!())?.is_null());
    assert!(lora::cached(&cache, "new", &file, &mut None, |_| bail!("timeout")).is_err());
    let found = json!({"modelId":5,"id":7});
    lora::cached(&cache, "new", &file, &mut None, |_| Ok(Some(found.clone())))?;
    assert_eq!(
        lora::cached(&cache, "new", &file, &mut None, |_| panic!())?,
        found
    );
    Ok(())
}

fn studio_config(dir: &Path) -> Result<V> {
    for sub in [
        "comfy",
        "custom_nodes",
        "models/checkpoints",
        "models/upscale_models",
    ] {
        fs::create_dir_all(dir.join(sub))?;
    }
    fs::write(dir.join("main.py"), "")?;
    Ok(
        json!({"serverUrl":"http://127.0.0.1:1","comfyDir":dir,"recipesPath":dir.join("recipes.json"),"autoStart":false}),
    )
}

fn mock_studio(
    c: &mut V,
    responses: Vec<(&'static str, V)>,
) -> Result<thread::JoinHandle<Result<()>>> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    c["serverUrl"] = json!(format!("http://{}", listener.local_addr()?));
    Ok(thread::spawn(move || {
        for (path, data) in responses {
            http(listener.accept()?.0, path, &data.to_string())?;
        }
        Ok(())
    }))
}

#[test]
fn studio_crud_and_space_priority() -> Result<()> {
    let t = tempdir()?;
    let c = studio_config(t.path())?;
    let space = t.path().join("art");
    fs::create_dir(&space)?;
    let call = |a, p: V| catalog::query(&c, a, &p);
    call("save_recipe", sample("first"))?;
    let mut other = sample("other");
    other["family"] = json!("anything");
    other["promptStyle"] = json!("natural");
    other["sizes"] = json!([[512, 768]]);
    other["exposedControls"] = json!([{"id":"gain","type":"range","label":"Gain"}]);
    call("save_recipe", other.clone())?;
    let update = call(
        "update_recipe_defaults",
        json!({"name":"other","defaults":{"width":640}}),
    )?;
    assert_eq!(
        update["recipe"]["defaults"],
        json!({"height":128,"width":640})
    );
    assert_eq!(
        call("get_recipe", json!({"name":"other"}))?["recipe"],
        update["recipe"]
    );
    call(
        "set_active_recipe",
        json!({"spaceDir":space,"recipe":"other"}),
    )?;
    let store = recipes::load(&recipes::store_path(&c))?;
    let out = space.join("scratch/jobs/1");
    assert_eq!(store.resolve(&V::Null, &out)?.name, "other");
    assert_eq!(
        store.resolve(&json!({"recipe":"first"}), &out)?.name,
        "first"
    );
    assert_eq!(
        store.resolve(&V::Null, &t.path().join("artist"))?.name,
        "first"
    );
    call("save_recipe", other)?;
    let backup = recipes::load(&t.path().join("recipes.json.bak"))?;
    assert_eq!(backup.recipes["other"].defaults["width"], 640);
    let listed = call("list_recipes", V::Null)?;
    assert_eq!(listed["recipes"][0]["promptStyle"], "tags");
    assert_eq!(listed["recipes"][1]["capabilities"]["hasSize"], true);
    call("delete_recipe", json!({"name":"other"}))?;
    assert!(recipes::load(&recipes::store_path(&c))?
        .space_active
        .is_empty());
    Ok(())
}

fn studio_info() -> V {
    json!({
    "Loader":{"display_name":"Custom Loader","category":"load","input":{"required":{"choice":[["one.safetensors","two.gguf"]]},"optional":{"gain":["FLOAT",{"default":1,"min":0,"max":2,"step":0.1,"tooltip":"Weight"}]}},"output":["MODEL","VAE"],"output_name":["model","vae"]},
    "Sample":{"input":{"required":{"model":["MODEL"],"method":["COMBO",{"options":["custom"]}],"schedule":[["short","long"]]}},"output":["IMAGE"]},
    "UpscaleModelLoader":{"input":{"required":{"model_name":[["4x.png.pth"]]}}}
    })
}
fn studio_raw() -> V {
    json!({"name":"custom","mediaKind":"image","bindings":{"checkpoint":{"node":"1","input":"choice"},"sampler":{"node":"2","input":"method"},"scheduler":{"node":"2","input":"schedule"}},
 "workflow":{"1":{"class_type":"Loader","inputs":{"choice":"one.safetensors"}},"2":{"class_type":"Sample","inputs":{"model":["1",0],"method":"custom","schedule":"short"}}}})
}

#[test]
fn studio_live_schema_and_options() -> Result<()> {
    let tmp = tempdir()?;
    let mut c = studio_config(tmp.path())?;
    let mut info = studio_info();
    info["Huge"] = json!({"input":{"required":{"list":[(0..500).collect::<Vec<_>>() ]}}});
    let mock = mock_studio(&mut c, vec![("GET /object_info ", info); 3])?;
    let run = |a, p: V| catalog::query(&c, a, &p);
    let exact = run("inspect_nodes", json!({"exact":"Loader"}))?;
    let item = &exact["items"][0];
    assert_eq!(
        item["outputs"][1],
        json!({"index":1,"name":"vae","type":"VAE"})
    );
    assert_eq!(item["inputs"]["optional"]["gain"]["tooltip"], "Weight");
    assert_eq!(
        item["inputs"]["required"]["choice"]["options"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let big = run("inspect_nodes", json!({"names":["Huge","Sample"]}))?;
    assert_eq!(
        big["items"][0]["inputs"]["required"]["list"]["optionsTotal"],
        500
    );
    assert_eq!(
        big["items"][0]["inputs"]["required"]["list"]["options"]
            .as_array()
            .unwrap()
            .len(),
        60
    );
    run("save_recipe", studio_raw())?;
    let options = run("list_node_options", json!({"recipe":"custom"}))?;
    assert_eq!(options["source"], "live");
    assert_eq!(options["models"][1]["precision"], "GGUF");
    assert_eq!(options["samplers"], json!(["custom"]));
    assert_eq!(options["schedulers"], json!(["short", "long"]));
    assert_eq!(options["upscalers"], json!(["4x.png.pth"]));
    mock.join().unwrap()
}

#[test]
fn studio_validation() -> Result<()> {
    let tmp = tempdir()?;
    let mut c = studio_config(tmp.path())?;
    let mock = mock_studio(&mut c, vec![("GET /object_info ", studio_info()); 2])?;
    let mut raw = studio_raw();
    let v = catalog::query(&c, "validate_recipe", &json!({"recipe":raw.to_string()}))?;
    assert_eq!(v["serverChecked"], true);
    assert_eq!(v["ok"], true, "{v}");
    raw["workflow"]["2"]["inputs"] =
        json!({"model":["1",1],"wrong":["1",3],"bad":["99",0],"broken":["1",-1]});
    raw["workflow"]["3"] = json!({"class_type":"Absent","inputs":{"ckpt_name":"missing.ckpt"}});
    raw["exposedControls"] = json!([{"id":"missing","type":"toggle"}]);
    let v = catalog::query(&c, "validate_recipe", &json!({"recipe":raw}))?;
    assert_eq!(v["ok"], false);
    assert_eq!(v["invalidLinks"].as_array().unwrap().len(), 4);
    assert_eq!(v["missingNodes"], json!(["Absent"]));
    assert_eq!(v["missingModels"], json!(["missing.ckpt"]));
    assert!(v["errors"].as_array().unwrap().len() >= 3);
    mock.join().unwrap()?;
    fs::write(tmp.path().join("models/checkpoints/one.safetensors"), "")?;
    let offline = catalog::query(
        &c,
        "validate_recipe",
        &json!({"recipe":studio_raw(),"checkServer":false}),
    )?;
    assert_eq!(offline["serverChecked"], false);
    assert_eq!(offline["ok"], true);
    Ok(())
}

fn error_text(v: &V) -> String {
    v["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(V::as_str)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn validation_required_inputs_and_ranges() -> Result<()> {
    let tmp = tempdir()?;
    let mut c = studio_config(tmp.path())?;
    let info = json!({
        "Loader":{"input":{"required":{}},"output":["PID"]},
        "Decode":{"input":{
            "required":{"pid_model":["PID"],"steps":["INT",{"default":4,"min":1,"max":8}],"sigma":["FLOAT",{"min":0.0,"max":1.0}],"seed":["INT",{"min":0,"max":u64::MAX}],"text":["STRING",{"forceInput":true}]},
            "optional":{"extra":["IMAGE",{"forceInput":true}],"gain":["FLOAT",{"max":2}]}},"output":["IMAGE"]},
        "Grow":{"input":{"required":{
            "images":["COMFY_AUTOGROW_V3",{"template":{"input":{"required":{"image":["IMAGE",{}]}},"prefix":"image","min":1,"max":4}}],
            "rows":["COMFY_DYNAMICGROUP_V3",{"min":0,"max":4,"template":{}}]}},"output":["IMAGE"]}
    });
    let valid = json!({"name":"pid","mediaKind":"image","bindings":{"seed":{"node":"2","input":"seed"},"prompt":{"node":"2","input":"text"},"steps":{"node":"2","input":"steps"}},"workflow":{
        "1":{"class_type":"Loader","inputs":{}},
        "2":{"class_type":"Decode","inputs":{"pid_model":["1",0],"steps":8,"sigma":0,"seed":-1,"text":null}},
        "3":{"class_type":"Grow","inputs":{"images.image0":["2",0]}}
    }});
    let mut cases = vec![(valid.clone(), "")];
    let mut case = |edit: &dyn Fn(&mut V), expected| {
        let mut raw = valid.clone();
        edit(&mut raw);
        cases.push((raw, expected));
    };
    let inputs = |raw: &mut V, key: &str, v: V| raw["workflow"]["2"]["inputs"][key] = v;
    case(
        &|r| {
            let node = r["workflow"]["2"]["inputs"].as_object_mut().unwrap();
            node.remove("pid_model");
        },
        "Missing required input 2.pid_model (Decode)",
    );
    case(
        &|r| inputs(r, "pid_model", V::Null),
        "Missing required input 2.pid_model (Decode)",
    );
    case(
        &|r| r["workflow"]["3"]["inputs"] = json!({}),
        "Missing required input 3.images (Grow)",
    );
    case(
        &|r| inputs(r, "steps", json!(99)),
        "2.steps (Decode): 99 is above the maximum 8",
    );
    case(
        &|r| inputs(r, "steps", json!("0")),
        "2.steps (Decode): \"0\" is below the minimum 1",
    );
    case(
        &|r| inputs(r, "sigma", json!(-0.5)),
        "2.sigma (Decode): -0.5 is below the minimum 0.0",
    );
    case(
        &|r| inputs(r, "gain", json!(2.5)),
        "2.gain (Decode): 2.5 is above the maximum 2",
    );
    case(
        &|r| r["defaults"] = json!({"steps":99}),
        "defaults.steps for 2.steps (Decode): 99 is above the maximum 8",
    );
    // Linked numbers and nulls that a saved default fills are fine.
    case(&|r| inputs(r, "steps", json!(["1", 0])), "");
    case(
        &|r| {
            inputs(r, "steps", V::Null);
            r["defaults"] = json!({"steps":4});
        },
        "",
    );
    // A type mismatch on the linked INT is reported as a link problem instead.
    let mock = mock_studio(&mut c, vec![("GET /object_info ", info); cases.len()])?;
    for (raw, expected) in &cases {
        let v = catalog::query(&c, "validate_recipe", &json!({"recipe":raw}))?;
        assert_eq!(error_text(&v), *expected, "{v}");
        let linked = raw["workflow"]["2"]["inputs"]["steps"].is_array();
        assert_eq!(v["ok"], expected.is_empty() && !linked, "{v}");
    }
    mock.join().unwrap()?;
    // Without a server there is no schema to check against.
    let v = catalog::query(
        &c,
        "validate_recipe",
        &json!({"recipe":cases[1].0,"checkServer":false}),
    )?;
    assert_eq!(v["ok"], true);
    Ok(())
}

#[test]
fn inspect_searches_every_label() -> Result<()> {
    let tmp = tempdir()?;
    let mut c = studio_config(tmp.path())?;
    let info = json!({
        "AnimaPiDDecode":{"display_name":"Anima PiD Decode (4x SR)","category":"Anima/PiD","description":"One-step PixelDecoder","input":{}},
        "Other":{"description":null,"input":{}}
    });
    let queries = [
        "pixeldecoder",
        "animapidd",
        "decode (4X",
        "anima/pid",
        " PixelDecoder ",
    ];
    let mock = mock_studio(
        &mut c,
        queries
            .iter()
            .flat_map(|_| {
                [
                    ("GET /system_stats ", json!({})),
                    ("GET /object_info ", info.clone()),
                ]
            })
            .collect(),
    )?;
    let _lock = NETWORK.lock().unwrap();
    for query in queries {
        let v = catalog::query(&c, "inspect_nodes", &json!({"query":query}))?;
        assert_eq!(v["total"], 1, "{query}");
        assert_eq!(v["items"][0]["name"], "AnimaPiDDecode");
        assert_eq!(v["items"][0]["displayName"], "Anima PiD Decode (4x SR)");
    }
    mock.join().unwrap()
}

#[test]
fn prompt_guide_accepts_text() -> Result<()> {
    let tmp = tempdir()?;
    let path = tmp.path().join("store");
    let guide = |v: V| -> Result<V> {
        let mut raw = sample("scene");
        raw["promptGuide"] = v;
        recipes::action(&path, "save_recipe", &raw)?;
        let saved = recipes::action(&path, "get_recipe", &json!({"name":"scene"}))?;
        Ok(saved["recipe"]["promptGuide"].clone())
    };
    let text = "\n  Tags first.  \nThen the scene.";
    let saved = guide(json!(text))?;
    assert_eq!(saved["summary"], "Tags first.");
    assert_eq!(saved["content"], text);
    let long = guide(json!("한".repeat(200)))?;
    let summary = long["summary"].as_str().unwrap();
    assert_eq!(summary.chars().count(), 120);
    assert!(summary.ends_with("한…"));
    assert_eq!(
        guide(json!({"summary":"a","content":"b"}))?["summary"],
        json!("a")
    );
    assert!(guide(json!(" \n"))?.is_null());
    assert!(guide(V::Null)?.is_null());
    let err = guide(json!({"summary":"a"})).unwrap_err().to_string();
    assert!(
        err.contains("promptGuide") && err.contains("content"),
        "{err}"
    );
    Ok(())
}

#[test]
fn preview_frames() {
    let frame = |kind: u32, word: u32, rest: &[u8]| {
        [&kind.to_be_bytes()[..], &word.to_be_bytes(), rest].concat()
    };
    let parse = |b: &[u8]| client::preview_frame(b, "pid").map(|(ext, i)| (ext, i.to_vec()));
    assert_eq!(
        parse(&frame(1, 1, b"jpeg")),
        Some(("jpg", b"jpeg".to_vec()))
    );
    assert_eq!(parse(&frame(1, 2, b"png")), Some(("png", b"png".to_vec())));
    let tagged = |meta: V| {
        let meta = meta.to_string();
        frame(4, meta.len() as u32, &[meta.as_bytes(), b"data"].concat())
    };
    for (mime, ext) in [("image/jpeg", "jpg"), ("image/png", "png")] {
        assert_eq!(
            parse(&tagged(json!({"image_type":mime,"prompt_id":"pid"}))),
            Some((ext, b"data".to_vec()))
        );
    }
    for bad in [
        tagged(json!({"image_type":"image/png","prompt_id":"other"})),
        tagged(json!({"image_type":"image/webp"})),
        frame(4, u32::MAX, b"{}data"),
        frame(4, 2, b"{}"),
        frame(1, 9, b"data"),
        frame(1, 1, b""),
        frame(3, 1, b"text"),
        vec![0, 0, 0, 4],
        vec![],
    ] {
        assert_eq!(parse(&bad), None, "{bad:?}");
    }
}

#[test]
fn doctor_distinguishes_managed_standby_from_unreachable_servers() -> Result<()> {
    let tmp = tempdir()?;
    let mut c = studio_config(tmp.path())?;
    c["pythonPath"] = json!(std::env::current_exe()?);
    let check = |config: &V, ok: bool, status: &str| -> Result<()> {
        let report = catalog::query(config, "doctor", &V::Null)?;
        assert_eq!(report["healthy"], ok);
        let server = report["doctor"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["name"] == "Server")
            .unwrap();
        assert_eq!(server["ok"], ok);
        assert!(server["detail"].as_str().unwrap().ends_with(status));
        Ok(())
    };
    check(&c, false, "연결 불가")?;
    c["autoStart"] = json!(true);
    check(&c, true, "대기 중 (생성 시 자동 시작)")?;
    c["serverUrl"] = json!("http://127.0.0.2:1");
    check(&c, false, "연결 불가")?;
    c["serverUrl"] = json!("http://localhost:1");
    c["pythonPath"] = json!(tmp.path().join("missing"));
    check(&c, false, "연결 불가")
}

#[test]
fn doctor_reports_models_dir() -> Result<()> {
    let tmp = tempdir()?;
    let c = studio_config(tmp.path())?;
    let doctor = catalog::query(&c, "doctor", &V::Null)?;
    let models = tmp.path().join("models");
    assert_eq!(doctor["modelsDir"], json!(models));
    assert!(doctor["doctor"].as_array().unwrap().iter().any(|v| {
        v["name"] == "modelsDir" && v["ok"] == true && v["detail"] == doctor["modelsDir"]
    }));
    fs::rename(&models, tmp.path().join("hidden"))?;
    assert_eq!(
        catalog::query(&c, "doctor", &V::Null)?["modelsDir"],
        V::Null
    );
    Ok(())
}

#[test]
fn preview_method_follows_server_flags() -> Result<()> {
    let stats = |args: V| json!({"system":{"argv":args}});
    for (args, method, note) in [
        (json!(["main.py"]), "taesd", "Requested per prompt"),
        (V::Null, "taesd", "Requested per prompt"),
        (
            json!(["main.py", "--preview-method", "taesd"]),
            "default",
            "taesd",
        ),
        (json!(["--preview-method=none"]), "default", "Off"),
    ] {
        let stats = stats(args);
        assert_eq!(server::preview_method(&stats), method);
        assert!(server::preview_note("", &stats).contains(note));
    }
    let tmp = tempdir()?;
    let mut c = studio_config(tmp.path())?;
    let mock = mock_studio(
        &mut c,
        vec![("GET /system_stats ", stats(json!(["main.py"]))); 2],
    )?;
    let status = catalog::query(&c, "comfyui_url", &V::Null)?;
    let doctor = catalog::query(&c, "doctor", &V::Null)?;
    mock.join().unwrap()?;
    assert_eq!(status["managed"], false);
    let note = status["livePreview"].as_str().unwrap();
    assert!(note.starts_with("External server. Requested per prompt"));
    let checks = doctor["doctor"].as_array().unwrap();
    assert!(checks.iter().any(|v| v["name"] == "Server"
        && v["ok"] == true
        && v["detail"].as_str().unwrap().ends_with("실행 중")));
    assert!(checks
        .iter()
        .any(|v| v["name"] == "Live preview" && v["detail"] == note));
    Ok(())
}

#[test]
fn empty_default_loras_replace_the_saved_stack() -> Result<()> {
    let tmp = tempdir()?;
    let path = tmp.path().join("store");
    let mut raw = sample("a");
    raw["loraHook"] = json!({"model":["1",0]});
    raw["defaults"]["loras"] = json!([{"name":"a.pt","strength":0.5}]);
    recipes::action(&path, "save_recipe", &raw)?;
    recipes::action(
        &path,
        "update_recipe_defaults",
        &json!({"name":"a","defaults":{"loras":[]}}),
    )?;
    let recipe = &recipes::action(&path, "list_recipes", &V::Null)?["recipes"][0];
    assert_eq!(recipe["defaults"]["loras"], json!([]));
    assert_eq!(recipe["defaultLoras"], json!([]));
    assert_eq!(recipe["defaults"]["height"], 128);
    Ok(())
}

#[test]
fn studio_starter_models_and_preview() -> Result<()> {
    let tmp = tempdir()?;
    let c = studio_config(tmp.path())?;
    let dir = tmp.path().join("models/checkpoints/art");
    fs::create_dir(&dir)?;
    fs::write(dir.join("scene_FP16.safetensors"), "")?;
    fs::write(
        dir.join("scene_FP16.metadata.json"),
        r#"{"preview_url":"cover.png","base_model":"Scene"}"#,
    )?;
    fs::write(dir.join("cover.png"), "image")?;
    fs::write(tmp.path().join("models/upscale_models/4x.pth"), "")?;
    let call = |a, p: V| catalog::query(&c, a, &p);
    let recipe = call("create_starter_recipe", json!({}))?["recipe"].take();
    assert_eq!(recipe["workflow"].as_object().unwrap().len(), 7);
    assert_eq!(recipe["bindings"].as_object().unwrap().len(), 11);
    assert_eq!(recipe["loraHook"]["clip"], json!(["1", 1]));
    assert_eq!(recipe["defaults"]["loras"], json!([]));
    assert_eq!(
        call("create_starter_recipe", json!({}))?["recipe"]["name"],
        "Starter 2"
    );
    assert_eq!(
        call("validate_recipe", json!({"recipe":recipe}))?["ok"],
        true
    );
    let opts = call("list_node_options", V::Null)?;
    assert_eq!(opts["source"], "fallback");
    assert_eq!(opts["samplers"][0], "euler");
    let m = &opts["models"][0];
    assert_eq!(m["label"], "scene_FP16");
    assert_eq!(m["precision"], "FP16");
    assert_eq!(m["baseModel"], "Scene");
    assert_eq!(m["hasPreview"], true);
    assert_eq!(
        call("model_preview", json!({"name":m["name"]}))?["dataUrl"],
        "data:image/png;base64,aW1hZ2U="
    );
    assert!(call("model_preview", json!({"name":"../evil.ckpt"})).is_err());
    assert_eq!(
        call("list_upscalers", V::Null)?["upscalers"],
        json!(["4x.pth"])
    );
    assert_eq!(call("comfyui_url", V::Null)?["running"], false);
    Ok(())
}

#[test]
fn studio_upscale_modes() -> Result<()> {
    let mut raw = json!({"name":"image","mediaKind":"image","bindings":{},"workflow":{
    "1":{"class_type":"Decode","inputs":{}},
    "2":{"class_type":"UpscaleModelLoader","inputs":{"model_name":"old.pth"}},
    "3":{"class_type":"ImageUpscaleWithModel","inputs":{"image":["1",1],"upscale_model":["2",0]}},
    "4":{"class_type":"ImageScaleBy","inputs":{"image":["3",0]}},
    "5":{"class_type":"SaveImage","inputs":{"images":["4",0]}}
    }});
    let run = |r: &V, p: V| -> Result<V> {
        Ok(recipes::apply_bindings(&serde_json::from_value(r.clone())?, "", &p, &V::Null, 1)?.0)
    };
    assert_eq!(
        run(
            &raw,
            json!({"upscaleMode":"workflow","upscaleEnabled":false})
        )?,
        raw["workflow"]
    );
    let off = run(&raw, json!({"upscaleMode":"off"}))?;
    assert_eq!(off["5"]["inputs"]["images"], json!(["1", 1]));
    assert_eq!(off.as_object().unwrap().len(), 2);
    let g = run(
        &raw,
        json!({"upscaleMode":"model","upscaleModel":"4x-new.pth","upscaleTargetScale":2.0}),
    )?;
    let get = |link: &V| &g[link[0].as_str().unwrap()];
    let scale = get(&g["5"]["inputs"]["images"]);
    assert_eq!(scale["inputs"]["scale_by"], 0.5);
    let up = get(&scale["inputs"]["image"]);
    assert_eq!(up["inputs"]["image"], json!(["1", 1]));
    assert_eq!(
        get(&up["inputs"]["upscale_model"])["inputs"]["model_name"],
        "4x-new.pth"
    );
    assert_eq!(g.as_object().unwrap().len(), 5);
    assert!(run(&raw, json!({"upscaleMode":"model"})).is_err());
    assert!(run(
        &raw,
        json!({"upscaleMode":"model","upscaleModel":"a","upscaleScale":9})
    )
    .is_err());
    raw["workflow"]["4"]["class_type"] = json!("Custom");
    raw["outputHook"] = json!({"node":"5","input":"images","upscaleNode":"4","preUpscale":["1",1]});
    let g = run(
        &raw,
        json!({"upscaleMode":"model","upscaleModel":"2x.pth","upscaleScale":2}),
    )?;
    assert_eq!(g.as_object().unwrap().len(), 4);
    assert_eq!(
        g[g["5"]["inputs"]["images"][0].as_str().unwrap()]["inputs"]["image"],
        json!(["1", 1])
    );
    Ok(())
}

#[test]
fn studio_png_and_history() -> Result<()> {
    use base64::Engine;
    let tmp = tempdir()?;
    let mut c = studio_config(tmp.path())?;
    let g = catalog::query(
        &c,
        "create_starter_recipe",
        &json!({"checkpoint":"base.ckpt"}),
    )?["recipe"]["workflow"]
        .take();
    for (kind, header) in [
        (b"tEXt", b"prompt\0".as_slice()),
        (b"iTXt", b"prompt\0\0\0\0\0".as_slice()),
    ] {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let text = [header, g.to_string().as_bytes()].concat();
        png.extend((text.len() as u32).to_be_bytes());
        png.extend(kind);
        png.extend(text);
        png.extend([0; 4]);
        let out = catalog::query(
            &c,
            "import_workflow",
            &json!({"base64Png":base64::engine::general_purpose::STANDARD.encode(png),"filename":"sample.png"}),
        )?;
        assert_eq!(out["suggestedName"], "sample");
        assert_eq!(out["workflow"], g);
        assert_eq!(out["suggestedBindings"]["negativePrompt"]["node"], "3");
        assert_eq!(out["suggestedLoraHook"]["model"], json!(["1", 0]));
    }
    let ui = catalog::query(
        &c,
        "import_workflow",
        &json!({"content":"{\"nodes\":[],\"links\":[]}"}),
    )?;
    assert_eq!(ui["format"], "ui");
    assert!(ui["message"].as_str().unwrap().contains("ComfyUI"));
    let history = json!({"aaa":{"prompt":[10,"aaa",g,{}]},"bbb":{"prompt":[11,"bbb",g,{"sietch":true}]},"ccc":{"prompt":[12,"ccc",{},{}]},"zzz":{"prompt":[3,"zzz",g,{}]}});
    let mock = mock_studio(
        &mut c,
        vec![
            ("GET /history?max_items=20 ", history),
            ("GET /object_info ", studio_info()),
        ],
    )?;
    let result = catalog::query(&c, "import_last_run", &V::Null)?;
    assert_eq!(result["promptId"], "aaa");
    assert_eq!(result["suggestedName"], "base");
    mock.join().unwrap()
}

#[test]
fn generation_settings_record_applied_inputs() -> Result<()> {
    let mut raw = sample("resize");
    raw["defaults"]["upscaleTargetScale"] = json!(2);
    raw["workflow"]["2"] = json!({"class_type":"ImageScaleBy","inputs":{"image":["1",0]}});
    raw["workflow"]["3"] = json!({"class_type":"SaveImage","inputs":{"images":["2",0]}});
    let recipe = serde_json::from_value(raw)?;
    let settings =
        |params: V| -> Result<V> { Ok(recipes::prepare_run(&recipe, "", &params, &V::Null, 1)?.2) };
    let meta = settings(
        json!({"width":512,"overrides":{"width":768,"negativePrompt":"  fog  "},
        "upscaleMode":"model","upscaleModel":"4x.pth","upscaleScale":1.5}),
    )?;
    assert_eq!(
        meta,
        json!({"recipe":"resize","negativePrompt":"fog","genWidth":768,"genHeight":128,
        "upscaleMode":"model","upscaleModel":"4x.pth","upscaleTargetScale":1.5})
    );
    assert_eq!(settings(V::Null)?["upscaleMode"], "workflow");
    let native =
        settings(json!({"upscaleMode":"model","upscaleModel":"4x.pth","upscaleScale":null}))?;
    assert!(native.get("upscaleTargetScale").is_none());
    assert_eq!(
        settings(json!({"upscaleEnabled":false,"negativePrompt":" ","upscaleModel":"unused"}))?,
        json!({"recipe":"resize","genHeight":128,"upscaleMode":"off"})
    );
    Ok(())
}

#[test]
fn executing_node_phases() {
    for (class, stage, label) in [
        ("CheckpointLoaderSimple", "loading", "모델 불러오는 중…"),
        ("CLIPTextEncode", "encoding", "프롬프트 처리 중…"),
        ("KSamplerAdvanced", "sampling", "샘플링 중…"),
        ("ImageUpscaleWithModel", "upscaling", "업스케일 중…"),
        ("ImageScaleBy", "upscaling", "업스케일 중…"),
        ("PiDImageDecode", "upscaling", "업스케일 중…"),
        ("ResShiftSampler", "upscaling", "업스케일 중…"),
        ("VAEDecodeTiled", "decoding", "디코딩 중…"),
        ("SaveImage", "saving", "저장 중…"),
        ("Other", "executing", "생성 중…"),
    ] {
        assert_eq!(client::node_phase(class), (stage, label));
    }
}

type Seen = Arc<Mutex<Vec<(String, String)>>>;
/// Answers one request per entry and records the route and body of each in a shared order.
fn mock_llm(
    seen: &Seen,
    responses: Vec<(&'static str, &'static str, V)>,
) -> Result<(String, thread::JoinHandle<Result<()>>)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}", listener.local_addr()?);
    let seen = seen.clone();
    let worker = thread::spawn(move || {
        for (route, status, data) in responses {
            let stream = listener.accept()?.0;
            // Held while answering, so the next server cannot record its request first.
            let mut seen = seen.lock().unwrap();
            let request = http_status(stream, route, status, &data.to_string())?;
            let body = request.split_once("\r\n\r\n").unwrap().1.to_owned();
            seen.push((route.into(), body));
        }
        Ok(())
    });
    Ok((url, worker))
}
fn reply(content: &str) -> V {
    json!({"message":{"role":"assistant","content":content}})
}
/// Runs one CPU-only rewrite and returns its result with the request sent to Ollama.
fn rewrite_once(mut config: V, params: V, status: &'static str, body: V) -> Result<(Result<V>, V)> {
    let seen = Seen::default();
    let (url, ollama) = mock_llm(&seen, vec![("POST /api/chat", status, body)])?;
    // The trailing slash must not end up in the path.
    config["ollamaUrl"] = json!(url + "/");
    config["promptLlmMode"] = json!("cpu-only");
    config["promptLlmModel"] = json!("qwen3:8b");
    let result = catalog::query(&config, "rewrite_prompt", &params);
    ollama.join().unwrap()?;
    let sent = serde_json::from_str(&seen.lock().unwrap()[0].1)?;
    Ok((result, sent))
}

#[test]
fn rewrite_releases_comfy_before_ollama() -> Result<()> {
    let _guard = NETWORK.lock().unwrap();
    let seen = Seen::default();
    let (comfy_url, comfy) = mock_llm(&seen, vec![("POST /free", "200 OK", json!({}))])?;
    let (url, ollama) = mock_llm(
        &seen,
        vec![("POST /api/chat", "200 OK", reply("a red fox"))],
    )?;
    let model = "qwen3:8b";
    let config = json!({"serverUrl":comfy_url,"ollamaUrl":url,"promptLlmModel":model});
    let result = catalog::query(&config, "rewrite_prompt", &json!({"prompt":"붉은 여우"}))?;
    comfy.join().unwrap()?;
    ollama.join().unwrap()?;
    assert_eq!(
        result,
        json!({"prompt":"a red fox","originalPrompt":"붉은 여우","model":model,"mode":"gpu-unload","usedVision":false})
    );
    let seen = seen.lock().unwrap();
    let routes: Vec<_> = seen.iter().map(|(route, _)| route.as_str()).collect();
    assert_eq!(routes, ["POST /free", "POST /api/chat"]);
    let free: V = serde_json::from_str(&seen[0].1)?;
    assert_eq!(free, json!({"unload_models":true,"free_memory":true}));
    let sent: V = serde_json::from_str(&seen[1].1)?;
    assert_eq!(sent["model"], model);
    assert_eq!(sent["think"], false);
    assert_eq!(sent["stream"], false);
    assert_eq!(sent["keep_alive"], 0);
    assert_eq!(sent["options"], json!({"temperature":0.4}));
    assert_eq!(
        sent["messages"][1],
        json!({"role":"user","content":"붉은 여우"})
    );
    Ok(())
}

#[test]
fn rewrite_ignores_comfy_failures() -> Result<()> {
    let _guard = NETWORK.lock().unwrap();
    let seen = Seen::default();
    let (comfy_url, comfy) = mock_llm(&seen, vec![("POST /free", "503 Error", json!({}))])?;
    let (url, ollama) = mock_llm(&seen, vec![("POST /api/chat", "200 OK", reply("fox"))])?;
    let config = json!({"serverUrl":comfy_url,"ollamaUrl":url,"promptLlmModel":"qwen3:8b"});
    let result = catalog::query(&config, "rewrite_prompt", &json!({"prompt":"여우"}))?;
    assert_eq!(result["prompt"], "fox");
    comfy.join().unwrap()?;
    ollama.join().unwrap()
}

#[test]
fn rewrite_on_cpu_keeps_comfy_loaded() -> Result<()> {
    let _guard = NETWORK.lock().unwrap();
    let comfy = TcpListener::bind("127.0.0.1:0")?;
    comfy.set_nonblocking(true)?;
    let config = json!({"serverUrl":format!("http://{}",comfy.local_addr()?)});
    server::remember(&config);
    let params = json!({"prompt":"여우","model":"other:4b"});
    let (result, sent) = rewrite_once(config, params, "200 OK", reply("fox"))?;
    assert_eq!(result?["mode"], "cpu-only");
    assert_eq!(sent["model"], "other:4b");
    assert_eq!(sent["options"], json!({"temperature":0.4,"num_gpu":0}));
    assert_eq!(
        comfy.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    Ok(())
}

#[test]
fn rewrite_follows_recipe_style_and_guide() -> Result<()> {
    let tmp = tempdir()?;
    let path = tmp.path().join("store");
    let mut raw = sample("booru");
    raw["promptStyle"] = json!("tags");
    raw["promptGuide"] = json!({"summary":"short","content":"Start with quality tags."});
    recipes::action(&path, "save_recipe", &raw)?;
    raw = sample("prose");
    raw["promptStyle"] = json!("natural");
    recipes::action(&path, "save_recipe", &raw)?;
    let system = |mut params: V| -> Result<String> {
        params["prompt"] = json!("여우");
        let config = json!({"recipesPath":path});
        let (result, sent) = rewrite_once(config, params, "200 OK", reply("fox"))?;
        result?;
        Ok(sent["messages"][0]["content"].as_str().unwrap().to_owned())
    };
    let guide = "Follow this recipe-specific prompt guide:\n";
    let (tags, natural) = ("comma-separated English", "natural English");

    let text = system(json!({"recipe":"booru"}))?;
    assert!(text.contains(tags) && !text.contains(natural));
    assert!(text.ends_with(&format!("\n\n{guide}Start with quality tags.")));
    let text = system(json!({"recipe":"prose"}))?;
    assert!(text.contains(natural) && !text.contains(tags) && !text.contains(guide));
    // Explicit values win, and stand in for recipes this plugin does not know.
    let text = system(json!({"recipe":"booru","promptStyle":"natural","promptGuide":"One shot."}))?;
    assert!(text.contains(natural) && text.ends_with(&format!("{guide}One shot.")));
    let text = system(
        json!({"recipe":"gone","promptStyle":"tags","promptGuide":{"summary":"s","content":"Full."}}),
    )?;
    assert!(text.contains(tags) && text.ends_with(&format!("{guide}Full.")));
    let text = system(json!({"promptGuide":{"example":"free form"}}))?;
    assert!(text.contains(natural) && text.contains(r#"{"example":"free form"}"#));
    Ok(())
}

#[test]
fn rewrite_forwards_bare_images() -> Result<()> {
    let list = json!([
        "data:image/png;base64,AAAA",
        "",
        "  BBBB ",
        "data:image/jpeg;base64,",
        "C",
        "D",
        "E"
    ]);
    for images in [list.clone(), json!(list.to_string())] {
        let params = json!({"prompt":"여우","images":images});
        let (result, sent) = rewrite_once(json!({}), params, "200 OK", reply("fox"))?;
        assert_eq!(result?["usedVision"], true);
        assert_eq!(
            sent["messages"][1]["images"],
            json!(["AAAA", "BBBB", "C", "D"])
        );
        let system = sent["messages"][0]["content"].as_str().unwrap();
        assert!(system.contains("Reference image(s) are attached"));
    }
    for images in [json!([" "]), json!("[]"), json!("")] {
        let params = json!({"prompt":"여우","images":images});
        let (result, sent) = rewrite_once(json!({}), params, "200 OK", reply("fox"))?;
        assert_eq!(result?["usedVision"], false);
        assert!(sent["messages"][1].get("images").is_none());
        let system = sent["messages"][0]["content"].as_str().unwrap();
        assert!(!system.contains("Reference image"));
    }
    Ok(())
}

#[test]
fn rewrite_cleans_answers_and_explains_errors() -> Result<()> {
    let run = |params: V, status, body| -> Result<Result<V>> {
        Ok(rewrite_once(json!({}), params, status, body)?.0)
    };
    let draft = json!({"prompt":"여우"});
    let messy = reply("<think>\nplan\n</think>\n```text\na red fox\n```\n");
    assert_eq!(run(draft.clone(), "200 OK", messy)??["prompt"], "a red fox");
    let error = |params: &V, status, body| -> Result<String> {
        Ok(format!(
            "{:#}",
            run(params.clone(), status, body)?.unwrap_err()
        ))
    };
    assert!(error(&draft, "200 OK", reply("<think>x</think>"))?.contains("empty prompt"));
    let missing = error(&draft, "404 Not Found", json!({"error":"model not found"}))?;
    assert!(missing.contains("qwen3:8b") && missing.contains("not installed"));
    let failed = error(&draft, "500 Error", json!({"error":"out of memory"}))?;
    assert_eq!(failed, "Ollama request failed (out of memory)");
    let blind = error(
        &json!({"prompt":"여우","images":["AAAA"]}),
        "400 Bad Request",
        json!({"error":"no image support"}),
    )?;
    assert!(blind.contains("vision model") && blind.contains("no image support"));

    let call = |config: V, params: V| {
        let result = catalog::query(&config, "rewrite_prompt", &params);
        format!("{:#}", result.unwrap_err())
    };
    let offline = json!({"ollamaUrl":"http://127.0.0.1:1","promptLlmMode":"cpu-only","promptLlmModel":"qwen3:8b"});
    assert_eq!(
        call(offline.clone(), draft.clone()),
        "Cannot connect to Ollama (http://127.0.0.1:1)"
    );
    // Rejected before anything is unloaded.
    assert!(call(json!({"ollamaUrl":"ftp://host"}), draft.clone()).contains("ftp://host"));
    assert!(call(json!({}), json!({"prompt":" "})).contains("Missing prompt"));
    assert!(call(json!({}), json!({"prompt":"a","mode":"turbo"})).contains("mode"));
    assert!(call(json!({}), json!({"prompt":"a","promptStyle":"haiku"})).contains("promptStyle"));
    Ok(())
}

#[test]
fn unset_model_uses_an_installed_one() -> Result<()> {
    let tags = json!({"models":[
        {"name":"nomic-embed-text:latest"},
        {"name":"bge-m3:latest","capabilities":["embedding"]},
        {"name":"qwen3:8b","capabilities":["completion"]},
        {"name":"other:4b"}
    ]});
    let seen = Seen::default();
    let (url, ollama) = mock_llm(
        &seen,
        vec![
            ("GET /api/tags", "200 OK", tags.clone()),
            ("POST /api/chat", "200 OK", reply("fox")),
        ],
    )?;
    // Blank settings count as unset.
    let config = json!({"ollamaUrl":url,"promptLlmMode":"cpu-only","promptLlmModel":" "});
    let result = catalog::query(&config, "rewrite_prompt", &json!({"prompt":"여우"}))?;
    ollama.join().unwrap()?;
    assert_eq!(result["model"], "qwen3:8b");
    let sent: V = serde_json::from_str(&seen.lock().unwrap()[1].1)?;
    assert_eq!(sent["model"], "qwen3:8b");

    let (url, ollama) = mock_llm(
        &Seen::default(),
        vec![
            ("GET /api/tags", "200 OK", tags),
            (
                "POST /api/show",
                "200 OK",
                json!({"capabilities":["completion"]}),
            ),
        ],
    )?;
    let status = catalog::query(&json!({"ollamaUrl":url}), "prompt_llm_status", &V::Null)?;
    ollama.join().unwrap()?;
    assert_eq!(status["model"], "qwen3:8b");
    assert_eq!(status["modelInstalled"], true);

    let none = || ("GET /api/tags", "200 OK", json!({"models":[]}));
    let (url, ollama) = mock_llm(&Seen::default(), vec![none(), none()])?;
    let config = json!({"ollamaUrl":url});
    let status = catalog::query(&config, "prompt_llm_status", &V::Null)?;
    assert_eq!(status["available"], true);
    assert_eq!(status["model"], "");
    assert_eq!(status["modelInstalled"], false);
    let error = catalog::query(&config, "rewrite_prompt", &json!({"prompt":"여우"})).unwrap_err();
    assert!(error.to_string().contains("ollama pull"));
    assert_eq!(status["error"], error.to_string());
    ollama.join().unwrap()
}

#[test]
fn prompt_llm_status_reports_vision() -> Result<()> {
    let tags = json!({"models":[{"name":"eye:latest"},{"name":"other:4b"}]});
    let probe = |model: &str, responses| -> Result<V> {
        let (url, ollama) = mock_llm(&Seen::default(), responses)?;
        let config = json!({"ollamaUrl":url,"promptLlmModel":model});
        let status = catalog::query(&config, "prompt_llm_status", &V::Null)?;
        ollama.join().unwrap()?;
        Ok(status)
    };
    for (details, vision) in [
        (json!({"capabilities":["completion","Vision"]}), true),
        (json!({"capabilities":["completion"]}), false),
        (json!({"model_info":{"x.vision.block_count":2}}), true),
        (json!({"model_info":{"x.block_count":2}}), false),
    ] {
        let status = probe(
            "eye",
            vec![
                ("GET /api/tags", "200 OK", tags.clone()),
                ("POST /api/show", "200 OK", details),
            ],
        )?;
        assert_eq!(status["available"], true);
        assert_eq!(status["modelInstalled"], true);
        assert_eq!(status["supportsVision"], vision);
        assert_eq!(status["mode"], "gpu-unload");
        assert_eq!(status["installedModels"], json!(["eye:latest", "other:4b"]));
        assert!(status.get("error").is_none());
    }
    // An unknown model is not looked up.
    let status = probe("other", vec![("GET /api/tags", "200 OK", tags.clone())])?;
    assert_eq!(status["available"], true);
    assert_eq!(status["modelInstalled"], false);
    let status = probe(
        "eye",
        vec![
            ("GET /api/tags", "200 OK", tags),
            ("POST /api/show", "500 Error", json!({})),
        ],
    )?;
    assert_eq!(status["modelInstalled"], true);
    assert!(status["error"].is_string());
    Ok(())
}

#[test]
fn prompt_llm_status_survives_offline() -> Result<()> {
    for url in ["http://127.0.0.1:1", "not a url"] {
        let config = json!({"ollamaUrl":url,"promptLlmModel":"eye","promptLlmMode":"cpu-only"});
        let mut status = catalog::query(&config, "prompt_llm_status", &V::Null)?;
        let error = status["error"].take();
        assert!(error.as_str().unwrap().contains(url));
        assert_eq!(
            status,
            json!({"available":false,"ollamaUrl":url,"model":"eye","modelInstalled":false,"supportsVision":false,"mode":"cpu-only","installedModels":[],"error":null})
        );
    }
    Ok(())
}

#[test]
fn prompt_llm_declarations() -> Result<()> {
    let config =
        json!({"serverUrl":"http://127.0.0.1:1","recipesPath":tempdir()?.path().join("store")});
    let described = catalog::query(&config, "describe", &V::Null)?;
    let actions = described["actions"].as_array().unwrap();
    let find = |id: &str| actions.iter().find(|a| a["id"] == id).unwrap();
    assert_eq!(find("rewrite_prompt")["resourceGroup"], "gpu-vram");
    // Probing must never evict whoever owns the GPU.
    assert!(find("prompt_llm_status").get("resourceGroup").is_none());
    let settings = described["settingsSchema"].as_array().unwrap();
    for key in ["ollamaUrl", "promptLlmModel", "promptLlmMode"] {
        assert!(settings.iter().any(|s| s["key"] == key), "{key}");
    }
    Ok(())
}

fn manager_fixture() -> Result<(tempfile::TempDir, V, PathBuf)> {
    let tmp = tempdir()?;
    let c = studio_config(tmp.path())?;
    let root = tmp.path().join("models/loras");
    fs::create_dir_all(root.join("Anima"))?;
    fs::create_dir_all(root.join("recipes"))?;
    fs::write(root.join("recipes/ignored.pt"), "")?;
    fs::write(root.join("root.pt"), "")?;
    fs::write(
        root.join("root.civitai.info"),
        json!({"modelId":41,"id":45,"name":"other","baseModel":"XL","model":{"name":"Root model"}})
            .to_string(),
    )?;
    fs::write(root.join("Anima/foo.safetensors"), "data")?;
    fs::write(root.join("Anima/foo.metadata.json"),json!({"model_name":"Clouds","base_model":"Anima","sha256":"ABCD","notes":"summer","preview_url":"old","from_civitai":true,"custom":123,"civitai":{"id":42,"modelId":12,"name":"v1","trainedWords":["sky"],"unknown":true}}).to_string())?;
    fs::write(root.join("Anima/foo.preview.png"), "preview")?;
    Ok((tmp, c, root))
}
#[test]
fn manager_keys_and_actions() -> Result<()> {
    let (tmp, mut c, _) = manager_fixture()?;
    let dir = tmp.path();
    let file = dir.join("custom_nodes/comfyui-lora-manager/settings.json");
    fs::create_dir_all(file.parent().unwrap())?;
    fs::write(&file, r#"{"civitai_api_key":" local-secret "}"#)?;
    let resolve = |v: &V, env| lora_manager::resolve_key(v, dir, env, None);
    assert_eq!(
        resolve(&c, Some(" ")),
        (Some("local-secret".into()), "lora-manager")
    );
    assert_eq!(
        resolve(&c, Some(" env-secret ")),
        (Some("env-secret".into()), "env")
    );
    c["civitaiApiKey"] = json!(" plugin-secret ");
    assert_eq!(
        resolve(&c, Some("env-secret")),
        (Some("plugin-secret".into()), "plugin")
    );
    let info = catalog::query(&c, "lora_manager_info", &json!({}))?;
    assert_eq!(info["folders"], json!(["", "Anima"]));
    assert_eq!(info["apiKeySource"], "plugin");
    assert_eq!(info["hasApiKey"], true);
    let describe = catalog::query(&c, "describe", &json!({}))?;
    for v in [&info, &describe] {
        assert!(!v.to_string().contains("-secret"));
    }
    assert_eq!(describe["panels"][1]["id"], "loras");
    for id in [
        "lora_manager_info",
        "list_lora_library",
        "update_lora_metadata",
        "set_lora_preview",
        "manage_lora",
        "civitai_lookup",
        "civitai_download",
        "list_lora_recipes",
        "lora_recipe_preview",
        "save_lora_recipe",
        "delete_lora_recipe",
    ] {
        let action = describe["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == id)
            .unwrap();
        assert!(action.get("resourceGroup").is_none());
    }
    Ok(())
}
#[test]
fn manager_library_and_edit() -> Result<()> {
    let (_tmp, c, root) = manager_fixture()?;
    let list = |p| catalog::query(&c, "list_lora_library", &p);
    let all = list(json!({"folder":"__all__","limit":0}))?;
    assert_eq!(all["total"], 2);
    assert_eq!(all["items"].as_array().unwrap().len(), 1);
    assert_eq!(all["baseModels"], json!(["Anima", "XL"]));
    assert_eq!(
        list(json!({"offset":1}))?["items"][0]["title"],
        "Root model"
    );
    assert_eq!(list(json!({"folder":""}))?["total"], 1);
    assert_eq!(
        list(json!({"folder":"Anima","baseModel":"XL"}))?["total"],
        0
    );
    for q in ["CLOUD", "Foo", "SKY", "suMM", "anima"] {
        let found = list(json!({"folder":"Anima","baseModel":"anima","query":q}))?;
        let i = &found["items"][0];
        assert_eq!(i["sizeBytes"], 4);
        assert_eq!(i["hasPreview"], true);
        assert_eq!(
            i["civitai"]["url"],
            "https://civitai.com/models/12?modelVersionId=42"
        );
    }
    let updated = catalog::query(
        &c,
        "update_lora_metadata",
        &json!({"name":"Anima/foo.safetensors","title":"Blue","baseModel":"SD","notes":"winter","trainedWords":" one, two ,"}),
    )?;
    assert_eq!(updated["item"]["trainedWords"], json!(["one", "two"]));
    let m: V = serde_json::from_slice(&fs::read(root.join("Anima/foo.metadata.json"))?)?;
    assert_eq!(m["model_name"], "Blue");
    assert_eq!(m["base_model"], "SD");
    assert_eq!(m["notes"], "winter");
    assert_eq!(m["custom"], 123);
    assert_eq!(m["sha256"], "ABCD");
    assert_eq!(m["preview_url"], "old");
    assert_eq!(m["civitai"]["unknown"], true);
    Ok(())
}
#[test]
fn manager_set_and_clear_preview() -> Result<()> {
    let (_tmp, c, root) = manager_fixture()?;
    let run = |action, p| catalog::query(&c, action, &p);

    // Add thumbnail to a LoRA without metadata.json or existing preview.
    let added = run(
        "set_lora_preview",
        json!({"name":"root.pt","previewBase64":"data:image/webp;base64,YWJj"}),
    )?;
    assert_eq!(added["ok"], true);
    assert_eq!(added["item"]["hasPreview"], true);
    assert!(added["item"]["previewModified"].as_u64().unwrap() > 0);
    assert!(root.join("root.webp").is_file());
    assert!(!root.join("root.metadata.json").exists());
    assert_eq!(
        run("lora_preview", json!({"name":"root.pt"}))?["dataUrl"],
        "data:image/webp;base64,YWJj"
    );

    // Replace existing preview sidecars on a LoRA with metadata.json.
    fs::write(root.join("Anima/foo.png"), "stale-png")?;
    fs::write(root.join("Anima/foo.preview.jpeg"), "stale-preview-jpeg")?;
    let replaced = run(
        "set_lora_preview",
        json!({"name":"Anima/foo.safetensors","previewBase64":"data:image/jpeg;base64,AQID"}),
    )?;
    assert_eq!(replaced["item"]["hasPreview"], true);
    assert!(root.join("Anima/foo.jpg").is_file());
    for stale in ["preview.png", "png", "preview.jpeg"] {
        assert!(!root.join(format!("Anima/foo.{stale}")).exists());
    }
    assert_eq!(
        run("lora_preview", json!({"name":"Anima/foo.safetensors"}))?["dataUrl"],
        "data:image/jpeg;base64,AQID"
    );
    let m: V = serde_json::from_slice(&fs::read(root.join("Anima/foo.metadata.json"))?)?;
    assert_eq!(m["custom"], 123);
    assert!(m["preview_url"]
        .as_str()
        .unwrap()
        .ends_with("/Anima/foo.jpg"));

    // Clear thumbnail removes sidecars and clears preview_url in metadata.json.
    let cleared = run(
        "set_lora_preview",
        json!({"name":"Anima/foo.safetensors","clearPreview":true,"previewBase64":null}),
    )?;
    assert_eq!(cleared["item"]["hasPreview"], false);
    assert_eq!(cleared["item"]["previewModified"], 0);
    assert!(!root.join("Anima/foo.jpg").exists());
    assert!(run("lora_preview", json!({"name":"Anima/foo.safetensors"}))?["dataUrl"].is_null());
    let m: V = serde_json::from_slice(&fs::read(root.join("Anima/foo.metadata.json"))?)?;
    assert!(m["preview_url"].is_null());
    assert_eq!(m["custom"], 123);

    // Invalid requests are rejected without modifying files.
    for bad in [
        json!({"name":"root.pt"}),
        json!({"name":"root.pt","previewBase64":"data:image/svg+xml;base64,YWJj"}),
        json!({"name":"root.pt","previewBase64":"A".repeat(5_592_408)}),
        json!({"name":"../root.pt","previewBase64":"data:image/png;base64,YWJj"}),
        json!({"name":"missing.safetensors","previewBase64":"data:image/png;base64,YWJj"}),
    ] {
        assert!(run("set_lora_preview", bad).is_err());
    }
    assert!(root.join("root.webp").is_file());
    Ok(())
}
#[test]
fn base_model_names() {
    let name = |raw: &str, folder: &str| normalize_base_model(Some(raw), folder);
    for (family, aliases) in [
        (
            "MOSS",
            &[
                "MOSS",
                " moss image ",
                "MOSS Image Base",
                "MOSS-Image",
                "MOSS-Image-SFT-v2",
                "MOSS SFT 8B",
            ][..],
        ),
        (
            "MiniMax H3",
            &[
                "H3",
                "minimax h3",
                "MiniMax-H3",
                "MiniMaxH3",
                "H3 Ref2VA",
                "H3_FL2VA",
            ],
        ),
        ("Krea 2", &["Krea2", "Krea 2", "krea-2", "krea_2", "Kroma"]),
        (
            "Qwen 2.1",
            &[
                "Qwen2.1",
                "Qwen 2.1",
                "Qwen-Image",
                "qwen_image",
                "Qwen-Image-2.1",
                "Qwen Image 2.1",
            ],
        ),
        (
            "Anima",
            &[
                "anima",
                "Anima Base",
                "Anima 29B",
                "Anima/style",
                r"Anima\style",
            ],
        ),
        ("LTX 2.5", &["LTX-2.5", "LTX 2.5", "LTX2.5"]),
        (
            "Ideogram 4.6",
            &["Ideogram 4.6", "Ideogram4.6", "Ideogram 4"],
        ),
    ] {
        for alias in aliases {
            assert_eq!(name(alias, "").as_deref(), Some(family), "{alias}");
            assert_eq!(
                normalize_base_model(None, alias).as_deref(),
                Some(family),
                "{alias}"
            );
        }
    }
    for other in [
        "SDXL 1.0",
        "Pony",
        "Illustrious",
        "Flux.1 D",
        "Wan Video 2.2",
        "Animagine XL",
        "Qwen 2",
        "Krea 1",
        "LTX 2.3",
    ] {
        assert_eq!(name(&format!(" {other} "), "MOSS").as_deref(), Some(other));
    }
    for generic in ["", " ", "unknown", "Other", "CUSTOM", "Unspecified"] {
        assert_eq!(name(generic, "MOSS/sub").as_deref(), Some("MOSS"));
        assert_eq!(name(generic, r"Anima\style").as_deref(), Some("Anima"));
        assert_eq!(name(generic, "mine/x").as_deref(), Some("mine"));
        let rootless = (!generic.trim().is_empty()).then_some("Unknown");
        assert_eq!(name(generic, "").as_deref(), rootless);
        assert_eq!(name(generic, "other").as_deref(), rootless);
    }
    assert_eq!(normalize_base_model(None, ""), None);
    assert_eq!(
        resolve_base_model(&[Some("Unknown"), None, Some("Pony")], "MOSS").as_deref(),
        Some("Pony")
    );
    assert!(matches_base_model(None, None));
    assert!(matches_base_model(Some("moss image"), Some("MOSS")));
    assert!(matches_base_model(Some("sdxl 1.0"), Some("SDXL 1.0")));
    assert!(!matches_base_model(Some("Other"), Some("MOSS")));
    assert!(!matches_base_model(Some("MOSS"), None));
}
#[test]
fn base_model_filters() -> Result<()> {
    let tmp = tempdir()?;
    let c = studio_config(tmp.path())?;
    let root = tmp.path().join("models/loras");
    for (file, base) in [
        ("MOSS/a", Some("MOSS Image")),
        ("MOSS/b", Some("MOSS Image Base")),
        ("MOSS/c", Some("Unknown")),
        ("MOSS/sub/d", None),
        ("H3/e", Some("MiniMax H3")),
        ("H3/f", Some("Other")),
        ("Anima/style/g", None),
        ("Anima/h", Some("SDXL 1.0")),
        ("loose", None),
        ("odd", Some("Unknown")),
    ] {
        let path = root.join(format!("{file}.safetensors"));
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&path, "")?;
        if let Some(base) = base {
            fs::write(
                path.with_extension("metadata.json"),
                json!({"base_model":base}).to_string(),
            )?;
        }
    }
    let run = |action, p| catalog::query(&c, action, &p);
    let all = json!(["Anima", "MOSS", "MiniMax H3", "SDXL 1.0", "Unknown"]);
    for action in ["list_loras", "list_lora_library"] {
        assert_eq!(run(action, json!({}))?["baseModels"], all, "{action}");
        for (base, total) in [
            ("MOSS", 4),
            ("MOSS Image", 4),
            ("h3", 2),
            ("Anima/style", 1),
            ("Unknown", 1),
            ("Other", 1),
            ("Pony", 0),
        ] {
            let found = run(action, json!({"baseModel":base}))?;
            assert_eq!(found["total"], total, "{action} {base}");
        }
    }
    let library = run("list_lora_library", json!({"query":"loose"}))?;
    assert_eq!(library["items"][0]["baseModel"], "");
    // The picker only offers the families inside the selected folder.
    let picker = |p| run("list_loras", p);
    assert_eq!(
        picker(json!({"folder":"MOSS","baseModel":"Pony"}))?["baseModels"],
        json!(["MOSS"])
    );
    assert_eq!(
        picker(json!({"folder":"Anima"}))?["baseModels"],
        json!(["Anima", "SDXL 1.0"])
    );
    let detail = run("lora_detail", json!({"name":"MOSS/sub/d.safetensors"}))?;
    assert_eq!(detail["baseModel"], "MOSS");

    // Edits and recipes keep the given name on disk.
    let edited = run(
        "update_lora_metadata",
        json!({"name":"loose.safetensors","baseModel":"MOSS-Image"}),
    )?;
    assert_eq!(edited["item"]["baseModel"], "MOSS");
    let raw = |path: PathBuf| -> Result<V> { Ok(serde_json::from_slice(&fs::read(path)?)?) };
    assert_eq!(
        raw(root.join("loose.metadata.json"))?["base_model"],
        "MOSS-Image"
    );
    let stack = json!([{"localPath":"MOSS/a.safetensors"}]);
    let saved = run(
        "save_lora_recipe",
        json!({"title":"Old","baseModel":"MOSS Image","loras":stack}),
    )?;
    assert_eq!(saved["recipe"]["baseModel"], "MOSS");
    let id = saved["recipe"]["id"].as_str().unwrap();
    run(
        "save_lora_recipe",
        json!({"id":id,"title":"Renamed","loras":stack}),
    )?;
    assert_eq!(
        raw(root.join(format!("recipes/{id}.recipe.json")))?["base_model"],
        "MOSS Image"
    );
    for (base, total) in [("MOSS", 1), ("MOSS Image", 1), ("Anima", 0)] {
        let list = run("list_lora_recipes", json!({"baseModel":base}))?;
        assert_eq!(list["items"].as_array().unwrap().len(), total);
        assert_eq!(list["baseModels"], json!(["MOSS"]));
    }
    Ok(())
}
#[test]
fn manager_move_rename_delete() -> Result<()> {
    let (_tmp, c, root) = manager_fixture()?;
    let name = "Anima/foo.safetensors";
    let run = |p| catalog::query(&c, "manage_lora", &p);
    assert!(run(json!({"op":"move","name":name,"targetFolder":"recipes"})).is_err());
    for bad in ["../x", "/x", "C:/x", "x:y", r"..\x", "a/../../b", "foo/.. "] {
        assert!(run(json!({"op":"move","name":name,"targetFolder":bad})).is_err());
        assert!(run(json!({"op":"rename","name":name,"newName":bad})).is_err());
        assert!(run(json!({"op":"delete","name":format!("{bad}/foo.pt")})).is_err());
    }
    for ext in [
        "json",
        "txt",
        "civitai.info",
        "jpeg",
        "png",
        "jpg",
        "webp",
        "preview.jpg",
        "preview.webp",
    ] {
        fs::write(root.join(format!("Anima/foo.{ext}")), ext)?;
    }
    fs::write(root.join("foo.txt"), "collision")?;
    assert!(run(json!({"op":"move","name":name,"targetFolder":""})).is_err());
    assert!(root.join(name).is_file());
    let moved = run(json!({"op":"move","name":name,"targetFolder":r"new\sub"}))?;
    assert_eq!(moved["newName"], "new/sub/foo.safetensors");
    let renamed = run(json!({"op":"rename","name":moved["newName"],"newName":"bar.pt"}))?;
    assert_eq!(renamed["newName"], "new/sub/bar.safetensors");
    let m: V = serde_json::from_slice(&fs::read(root.join("new/sub/bar.metadata.json"))?)?;
    assert_eq!(m["file_name"], "bar");
    assert!(m["file_path"]
        .as_str()
        .unwrap()
        .ends_with("/new/sub/bar.safetensors"));
    assert!(m["preview_url"].as_str().unwrap().contains("/new/sub/bar."));
    let result = run(json!({"op":"delete","name":renamed["newName"]}))?;
    assert_eq!(result["deleted"].as_array().unwrap().len(), 12);
    assert_eq!(fs::read_dir(root.join("new/sub"))?.count(), 0);
    Ok(())
}
#[test]
fn manager_recipes() -> Result<()> {
    let (_tmp, c, root) = manager_fixture()?;
    let run = |action, p| catalog::query(&c, action, &p);
    let stack = json!([{"localPath":r"Anima\foo.safetensors","strength":0.6},{"fileName":"root","modelVersionId":45,"hash":"abcd"},{"fileName":"foo","modelVersionId":45},{"fileName":"FOO.safetensors"},{"fileName":"lost","exclude":true}]);
    let result = run(
        "save_lora_recipe",
        json!({"title":"Cloud test","tags":["summer"],"baseModel":"Anima","prompt":"a","negativePrompt":"b","loras":stack,"previewBase64":"data:image/png;base64,YWJj"}),
    )?;
    let recipe = &result["recipe"];
    let id = recipe["id"].as_str().unwrap();
    let path = root.join(format!("recipes/{id}.recipe.json"));
    let mut raw: V = serde_json::from_slice(&fs::read(&path)?)?;
    assert_eq!(
        raw["gen_params"],
        json!({"prompt":"a","negative_prompt":"b"})
    );
    assert_eq!(
        raw["loras"][0],
        json!({"file_name":"foo","hash":"ABCD","strength":0.6,"modelVersionId":42,"modelName":"Clouds","modelVersionName":"v1","isDeleted":false,"exclude":false})
    );
    // Compare after the same JSON round trip as disk storage for fractional timestamps.
    let persisted: V = serde_json::from_slice(&serde_json::to_vec(recipe)?)?;
    for q in ["test", "SUMMER", "clouds", "LOST"] {
        let list = run("list_lora_recipes", json!({"query":q,"baseModel":"anima"}))?;
        assert_eq!(list["items"][0], persisted);
    }
    let items = &recipe["loras"];
    for i in [0, 1, 3] {
        assert_eq!(items[i]["localPath"], "Anima/foo.safetensors");
    }
    assert_eq!(items[2]["localPath"], "root.pt");
    assert_eq!(items[4]["missing"], true);
    let p = json!({"id":id});
    assert_eq!(
        run("lora_recipe_preview", p.clone())?["dataUrl"],
        "data:image/png;base64,YWJj"
    );
    raw["other"] = json!(42);
    fs::write(&path, raw.to_string())?;
    run(
        "save_lora_recipe",
        json!({"id":id,"title":"updated","loras":stack}),
    )?;
    let after: V = serde_json::from_slice(&fs::read(&path)?)?;
    assert_eq!(after["created_date"], raw["created_date"]);
    assert_eq!(after["other"], 42);
    assert_eq!(after["file_path"], raw["file_path"]);
    for ext in ["jpg", "jpeg", "webp"] {
        fs::write(root.join(format!("recipes/{id}.{ext}")), "old")?;
    }
    let cleared = run(
        "save_lora_recipe",
        json!({"id":id,"title":"updated","loras":stack,"clearPreview":true,"previewBase64":null}),
    )?;
    assert_eq!(cleared["recipe"]["hasPreview"], false);
    assert_eq!(
        serde_json::from_slice::<V>(&fs::read(&path)?)?["file_path"],
        ""
    );
    assert!(run("lora_recipe_preview", p.clone())?["dataUrl"].is_null());
    for ext in ["jpg", "jpeg", "webp", "png"] {
        assert!(!root.join(format!("recipes/{id}.{ext}")).exists());
    }
    run(
        "save_lora_recipe",
        json!({"id":id,"title":"updated","loras":stack,"clearPreview":true,"previewBase64":"YWJj"}),
    )?;
    assert_eq!(
        run("lora_recipe_preview", p.clone())?["dataUrl"],
        "data:image/jpeg;base64,YWJj"
    );
    for action in [
        "save_lora_recipe",
        "delete_lora_recipe",
        "lora_recipe_preview",
    ] {
        assert!(run(action, json!({"id":"../bad","title":"x","loras":stack})).is_err());
    }
    run("delete_lora_recipe", p.clone())?;
    assert!(!path.exists());
    assert_eq!(run("lora_recipe_preview", p)?["dataUrl"], V::Null);
    Ok(())
}

#[test]
fn manager_civitai_thumbnail_urls() {
    use lora_manager::civitai_thumb_url;
    for host in ["image.civitai.com", "image.civitai.red"] {
        let base = format!("https://{host}/account/image-id");
        let original = format!("{base}/original=true/photo%20one.png?token=abc&x=2");
        let resized = format!("{base}/width=450/photo%20one.png?token=abc&x=2");
        assert_eq!(civitai_thumb_url(&original, false), resized);
        assert_eq!(civitai_thumb_url(&resized, false), resized);
        for ext in ["mp4", "webm"] {
            let video = format!("{base}/original=true/clip.v1.{ext}?x=2");
            assert_eq!(
                civitai_thumb_url(&video, true),
                format!("{base}/anim=false,transcode=true,width=450/clip.v1.jpeg?x=2")
            );
        }
    }
    for url in [
        "http://127.0.0.1:9000/original=true/photo.jpg",
        "https://image.civitai.com.example.org/original=true/video.mp4",
        "https://civitai.com/original=true/a.png",
    ] {
        assert_eq!(civitai_thumb_url(url, false), url);
        assert_eq!(civitai_thumb_url(url, true), url);
    }
}

#[test]
fn manager_civitai_preview_priority() {
    use lora_manager::preview_url;
    let base = "https://image.civitai.red/files/id";
    let original = format!("{base}/original=true/photo.png");
    let thumb = format!("{base}/width=450/photo.png");
    let frame = format!("{base}/anim=false,transcode=true,width=450/clip.jpeg");
    for video in [
        json!({"url":format!("{base}/original=true/clip.MP4")}),
        json!({"url":format!("{base}/original=true/clip.webm")}),
        json!({"type":"Video","url":format!("{base}/original=true/clip")}),
    ] {
        let only = json!({"images":[video]});
        let preview = preview_url(&only).unwrap();
        assert_eq!(preview.candidates().collect::<Vec<_>>(), [frame.as_str()]);
        let mixed = json!({"images":[video,{"url":original}]});
        let preview = preview_url(&mixed).unwrap();
        assert_eq!(
            preview.candidates().collect::<Vec<_>>(),
            [thumb.as_str(), original.as_str()]
        );
    }
    let mock = json!({"images":[{"url":"http://127.0.0.1:9000/preview.webp"}]});
    assert_eq!(preview_url(&mock).unwrap().candidates().count(), 1);
    assert!(preview_url(&json!({"images":[]})).is_none());
}

#[test]
fn manager_civitai_preview_format() {
    use lora_manager::image_extension;
    let url = "https://image.civitai.com/id/width=450/photo.png?token=x";
    assert!(image_extension(url, b"  <html>error</html>").is_none());
    assert_eq!(
        image_extension(url, b"\xff\xd8\xff\xe0").as_deref(),
        Some("jpeg")
    );
    assert_eq!(
        image_extension(url, b"RIFF1234WEBP").as_deref(),
        Some("webp")
    );
    assert_eq!(
        image_extension(
            "https://image.civitai.red/id/frame.jpeg",
            b"\x89PNG\r\n\x1a\n"
        )
        .as_deref(),
        Some("png")
    );
    assert_eq!(
        image_extension("https://image.civitai.red/id/frame.jpeg?token=x", b"image").as_deref(),
        Some("jpeg")
    );
}

#[test]
fn manager_civitai_sites() -> Result<()> {
    use lora_manager::{authorize_asset, parse_id, preferred_site};
    use url::Url;

    for host in [
        "civitai.red",
        "www.civitai.red",
        "civitai.com",
        "www.civitai.com",
    ] {
        let site = if host.ends_with(".red") {
            "https://civitai.red"
        } else {
            "https://civitai.com"
        };
        for (path, expected) in [
            ("models/12", (Some(12), None)),
            ("models/12/slug?modelVersionId=42", (Some(12), Some(42))),
            ("api/download/models/42?format=SafeTensor", (None, Some(42))),
        ] {
            let url = format!("https://{host}/{path}");
            assert_eq!(parse_id(&url)?, expected);
            assert_eq!(preferred_site(&json!({"urlOrId":url})), site);
            assert!(authorize_asset(&Url::parse(&url)?)?);
        }
    }
    assert_eq!(
        preferred_site(&json!({"urlOrId":"version:42"})),
        "https://civitai.com"
    );
    assert_eq!(
        preferred_site(&json!({"versionId":42,"site":"https://civitai.red"})),
        "https://civitai.red"
    );
    for host in [
        "image.civitai.red",
        "cdn.civitai.com",
        "files.www.civitai.red",
    ] {
        let url = format!("https://{host}/models/12");
        assert!(parse_id(&url).is_err());
        assert!(!authorize_asset(&Url::parse(&url)?)?);
    }
    for origin in [
        "http://civitai.red",
        "https://civitai.red:8443",
        "https://civitai.red.example.org",
        "https://fakecivitai.red",
        "https://civitai.com@evil.example",
    ] {
        let url = format!("{origin}/models/12");
        assert!(parse_id(&url).is_err());
        assert!(!authorize_asset(&Url::parse(&url)?).unwrap_or(false));
    }
    Ok(())
}

#[test]
fn manager_civitai_fallback() -> Result<()> {
    use lora_manager::with_red_fallback;
    for path in [
        "api/v1/models/12",
        "api/v1/model-versions/42",
        "api/download/models/42?type=Model&name=a%20b",
    ] {
        let first = format!("https://www.civitai.com/{path}");
        let mut attempted = vec![];
        let response = with_red_fallback(&first, |url| {
            attempted.push(url.to_owned());
            ensure!(url != first, "mock 404");
            Ok("success")
        })?;
        assert_eq!(response, "success");
        assert_eq!(attempted, [first, format!("https://civitai.red/{path}")]);
    }
    for url in [
        "https://civitai.red/models/12",
        "https://cdn.civitai.com/file",
        "http://127.0.0.1:1234/api/v1/models/12",
        "https://civitai.com.example.org/file",
    ] {
        let mut attempts = 0;
        let result: Result<()> = with_red_fallback(url, |_| {
            attempts += 1;
            bail!("mock error")
        });
        assert!(result.is_err());
        assert_eq!(attempts, 1);
    }
    let url = "https://civitai.com/api/v1/models/12";
    assert_eq!(
        with_red_fallback(url, |endpoint| Ok(endpoint.to_owned()))?,
        url
    );
    Ok(())
}

#[test]
fn manager_civitai() -> Result<()> {
    use lora_manager::parse_id;
    for link in [
        "12",
        "https://civitai.com/models/12",
        "https://civitai.com/models/12/slug",
    ] {
        assert_eq!(parse_id(link)?, (Some(12), None));
    }
    assert_eq!(
        parse_id("https://civitai.com/models/12/slug?modelVersionId=42")?,
        (Some(12), Some(42))
    );
    for link in ["version:42", "https://civitai.com/api/download/models/42"] {
        assert_eq!(parse_id(link)?, (None, Some(42)));
    }
    assert!(parse_id("https://example.com/models/12").is_err());
    let (_tmp, mut c, root) = manager_fixture()?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let base = format!("http://{}", listener.local_addr()?);
    let secret = "test-only-credential";
    c["civitaiApiKey"] = json!(secret);
    c["civitaiApiBase"] = json!(base);
    let version = json!({"id":42,"modelId":12,"name":"v1","baseModel":"Anima","trainedWords":["sky"],"images":[{"type":"video","url":format!("{base}/video.mp4")},{"url":format!("{base}/thumb.webp")}],
 "files":[{"name":"other.pt"},{"primary":true,"name":"foo.safetensors","sizeKB":1,"hashes":{"SHA256":"abcd"},"downloadUrl":format!("{base}/file")}]});
    let mut other = version.clone();
    other["id"] = json!(45);
    other["files"][1]["hashes"]["SHA256"] = json!("different");
    let model = json!({"id":12,"name":"Clouds","type":"LORA","description":"Example","modelVersions":[version,other]});
    let mock = thread::spawn(move || -> Result<()> {
        let v = version.to_string();
        let m = model.to_string();
        let oversized = "x".repeat(1536 * 1024 + 1);
        for (route, body) in [
            ("/api/v1/model-versions/42", v.as_str()),
            ("/api/v1/models/12", m.as_str()),
            ("/thumb.webp", "image"),
            ("/api/v1/models/12", &m),
            ("/thumb.webp", &oversized),
            ("/api/v1/models/12", &m),
            ("/thumb.webp", ""),
            ("/api/v1/model-versions/42", &v),
            ("/api/v1/models/12", &m),
            ("/file", "weights"),
            ("/thumb.webp", "image"),
            ("/api/v1/model-versions/42", &v),
            ("/api/v1/models/12", &m),
            ("/api/v1/model-versions/42", &v),
            ("/api/v1/models/12", &m),
            ("/file", "replacement"),
            ("/thumb.webp", "image"),
            ("/api/v1/model-versions/42", &v),
            ("/api/v1/models/12", &m),
            ("/file", ""),
        ] {
            let request = http(listener.accept()?.0, "GET ", body)?;
            ensure!(
                request.starts_with(&format!("GET {route} ")),
                "Unexpected mock route"
            );
            ensure!(
                request.contains(&format!("Authorization: Bearer {secret}")),
                "Missing authorization"
            );
        }
        Ok(())
    });
    let lookup = catalog::query(&c, "civitai_lookup", &json!({"urlOrId":"version:42"}))?;
    assert_eq!(lookup["selectedVersionId"], 42);
    assert_eq!(
        lookup["versions"][0]["previewUrl"],
        format!("{base}/thumb.webp")
    );
    assert_eq!(
        lookup["versions"][0]["previewDataUrl"],
        "data:image/webp;base64,aW1hZ2U="
    );
    assert!(lookup["versions"][1].get("previewDataUrl").is_none());
    for host in ["civitai.com", "www.civitai.red"] {
        let without_image = catalog::query(
            &c,
            "civitai_lookup",
            &json!({"urlOrId":format!("https://{host}/models/12?modelVersionId=45")}),
        )?;
        assert_eq!(without_image["site"], base);
        assert_eq!(without_image["selectedVersionId"], 45);
        assert_eq!(
            without_image["versions"][1]["previewUrl"],
            format!("{base}/thumb.webp")
        );
        assert!(without_image["versions"][1]["previewDataUrl"].is_null());
    }
    assert_eq!(
        lookup["versions"][0]["installedPath"],
        "Anima/foo.safetensors"
    );
    assert_eq!(lookup["versions"][1]["installedPath"], "root.pt");
    assert_eq!(lookup["versions"][0]["sizeBytes"], 1024);
    let download = |name| {
        catalog::query(
            &c,
            "civitai_download",
            &json!({"versionId":42,"folder":"new","fileName":name,"jobId":"test-job"}),
        )
    };
    let response = download("new")?;
    let name = "new/new.safetensors";
    assert_eq!(response["name"], name);
    assert_eq!(fs::read(root.join(name))?, b"weights");
    assert_eq!(fs::read(root.join("new/new.webp"))?, b"image");
    let raw = fs::read_to_string(root.join("new/new.metadata.json"))?;
    let meta: V = serde_json::from_str(&raw)?;
    assert_eq!(meta["model_name"], "Clouds");
    assert_eq!(meta["file_name"], "new");
    assert_eq!(meta["sha256"], "abcd");
    assert_eq!(meta["from_civitai"], true);
    assert_eq!(meta["civitai"]["id"], 42);
    assert!(download("new").is_err());
    assert_eq!(fs::read(root.join(name))?, b"weights");
    catalog::query(
        &c,
        "civitai_download",
        &json!({"versionId":42,"folder":"new","fileName":"new","overwrite":true,"jobId":"replace"}),
    )?;
    assert_eq!(fs::read(root.join(name))?, b"replacement");
    assert!(!root.join("new/new.safetensors.part").exists());
    let failure = download("bad").unwrap_err();
    assert!(!root.join("new/bad.safetensors.part").exists());
    assert!(!root.join("new/bad.safetensors").exists());
    mock.join().unwrap()?;
    PROGRESS_EVENTS.with(|events| {
        let events = events.borrow();
        assert!(events
            .iter()
            .any(|e| e["params"]["stage"] == "loras_changed" && e["params"]["message"] == name));
        assert!(events
            .iter()
            .any(|e| e["params"]["jobId"] == "test-job" && e["params"]["percent"] == 100.0));
        for job in ["test-job", "replace"] {
            assert!(events.windows(2).any(|pair| {
                let [before, after] = [&pair[0]["params"], &pair[1]["params"]];
                before["jobId"] == job
                    && before["stage"] == "civitai_download"
                    && before["percent"] == 100.0
                    && after["jobId"] == job
                    && after["stage"] == "done"
                    && after["percent"] == 100.0
                    && after["message"] == name
            }));
        }
        for path in [name, "new/bad.safetensors"] {
            assert!(events.iter().any(|e| e["params"]["jobId"] == "test-job"
                && e["params"]["stage"] == "error"
                && e["params"]["message"] == path));
        }
        assert!(!format!("{events:?}{failure:#}{lookup}{raw}{response}").contains(secret));
    });
    Ok(())
}
#[test]
fn manager_symlink_escape() -> Result<()> {
    let (tmp, c, root) = manager_fixture()?;
    let outside = tmp.path().join("outside");
    fs::create_dir(&outside)?;
    fs::write(outside.join("escape.pt"), "data")?;
    let link = root.join("unsafe");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link)?;
    #[cfg(windows)]
    if let Err(err) = std::os::windows::fs::symlink_dir(&outside, &link) {
        if err.raw_os_error() == Some(1314) {
            return Ok(());
        }
        return Err(err.into());
    }
    assert!(catalog::query(
        &c,
        "manage_lora",
        &json!({"op":"delete","name":"unsafe/escape.pt"})
    )
    .is_err());
    assert!(catalog::query(
        &c,
        "manage_lora",
        &json!({"op":"move","name":"root.pt","targetFolder":"unsafe"})
    )
    .is_err());
    assert!(outside.join("escape.pt").exists());
    assert_eq!(
        catalog::query(&c, "list_lora_library", &json!({}))?["total"],
        2
    );
    Ok(())
}

#[test]
fn manager_preview_limits_and_paths() -> Result<()> {
    let (tmp, c, root) = manager_fixture()?;
    let dir = root.join("recipes");
    let preview = || catalog::query(&c, "lora_recipe_preview", &json!({"id":"sample"}));
    let recipe = dir.join("sample.recipe.json");
    let write_path = |file: &Path| fs::write(&recipe, json!({"file_path":file}).to_string());
    let outside = tmp.path().join("photo.png");
    fs::write(&outside, "abc")?;
    write_path(&outside)?;
    assert!(preview()?["dataUrl"].is_null());
    write_path(Path::new("../../../photo.png"))?;
    assert!(preview()?["dataUrl"].is_null());
    fs::create_dir(dir.join("images"))?;
    let inside = dir.join("images/thumb.webp");
    fs::write(&inside, "abc")?;
    write_path(&inside)?;
    assert_eq!(preview()?["dataUrl"], "data:image/webp;base64,YWJj");
    fs::File::create(&inside)?.set_len(2 * 1024 * 1024 + 1)?;
    assert!(preview()?["dataUrl"].is_null());
    let invalid = json!({"id":"other","title":"test","loras":[{"fileName":"lost"}],"previewBase64":"A".repeat(5_592_408)});
    assert!(catalog::query(&c, "save_lora_recipe", &invalid).is_err());
    assert!(!dir.join("other.jpg").exists());
    assert!(!dir.join("other.recipe.json").exists());
    Ok(())
}

fn reference_recipe() -> V {
    let mut raw = studio_raw();
    raw["refHook"] = json!({
        "model":["1",0], "classType":"ReferenceFilter",
        "imageInputs":["image_1","image_2"], "maskInputs":["mask_1","mask_2"],
        "extraNodes":{"helper":{"class_type":"Helper","inputs":{"source":["1",0]}}},
        "inputs":{"aux":["$extra:helper",2],"existing":["1",1],"gain":0.1,"fixed":true},
        "paramMap":{"refStrength":"gain","refMode":"mode","unset":"fixed"}
    });
    raw["defaults"] = json!({"refStrength":0.4,"refMode":"balanced"});
    raw["exposedControls"] = json!([{"id":"refStrength","type":"range"}]);
    raw
}

#[test]
fn reference_hook_inactive() -> Result<()> {
    let raw = reference_recipe();
    let recipe: recipes::Recipe = serde_json::from_value(raw.clone())?;
    for refs in [
        V::Null,
        json!({}),
        json!({"mask":"mask.png","video":"clip.mp4"}),
    ] {
        let (graph, _, settings) = recipes::prepare_run(
            &recipe,
            "",
            &json!({"image":"not-uploaded.png","overrides":{"refStrength":0.8}}),
            &refs,
            0,
        )?;
        assert_eq!(graph, raw["workflow"]);
        assert!(settings.get("refStrength").is_none() && settings.get("refMode").is_none());
    }
    assert!(recipes::prepare_run(
        &recipe,
        "",
        &json!({"overrides":{"unknown":1}}),
        &V::Null,
        0
    )
    .is_err());
    Ok(())
}

#[test]
fn reference_hook_images_and_controls() -> Result<()> {
    let mut raw = reference_recipe();
    raw["workflow"]["consumer"] = json!({"class_type":"Other","inputs":{"base":["1",0]}});
    let recipe = serde_json::from_value(raw)?;
    let (graph, _, settings) = recipes::prepare_run(
        &recipe,
        "",
        &json!({"overrides":{"refStrength":0.8,"unset":null}}),
        &json!({"image":"first.png","image2":"second.png","image3":"ignored.png"}),
        1,
    )?;
    assert_eq!(graph.as_object().unwrap().len(), 7);
    let link = &graph["2"]["inputs"]["model"];
    assert_eq!(link[1], 0);
    assert_eq!(graph["consumer"]["inputs"]["base"], *link);
    let filter = &graph[link[0].as_str().unwrap()];
    assert_eq!(filter["class_type"], "ReferenceFilter");
    let inputs = &filter["inputs"];
    assert_eq!(inputs["model"], json!(["1", 0]));
    assert_eq!(inputs["existing"], json!(["1", 1]));
    assert_eq!(inputs["aux"][1], 2);
    let helper = &graph[inputs["aux"][0].as_str().unwrap()];
    assert_eq!(helper["class_type"], "Helper");
    assert_eq!(helper["inputs"]["source"], json!(["1", 0]));
    for (index, file) in [(1, "first.png"), (2, "second.png")] {
        let image = &inputs[format!("image_{index}")];
        assert_eq!(image[1], 0);
        assert_eq!(inputs[format!("mask_{index}")], json!([image[0], 1]));
        assert_eq!(
            graph[image[0].as_str().unwrap()],
            json!({"class_type":"LoadImage","inputs":{"image":file}})
        );
    }
    assert_eq!(inputs["gain"], 0.8);
    assert_eq!(inputs["mode"], "balanced");
    assert_eq!(inputs["fixed"], true);
    assert_eq!(settings["refStrength"], 0.8);
    assert_eq!(settings["refMode"], "balanced");
    assert!(settings.get("unset").is_none());
    Ok(())
}

#[test]
fn reference_hook_follows_loras() -> Result<()> {
    let mut raw = reference_recipe();
    raw["loraHook"] = json!({"model":["1",0]});
    raw["refHook"]["modelInput"] = json!("upstream");
    raw["refHook"]["modelOutput"] = json!(3);
    let recipe = serde_json::from_value(raw)?;
    let (graph, _) = recipes::apply_bindings(
        &recipe,
        "",
        &json!({"loras":[{"name":"example.pt","strength":0.75}]}),
        &json!({"image":"only.png"}),
        1,
    )?;
    let link = &graph["2"]["inputs"]["model"];
    assert_eq!(link[1], 3);
    let filter = &graph[link[0].as_str().unwrap()];
    assert_eq!(filter["class_type"], "ReferenceFilter");
    assert!(filter["inputs"].get("image_2").is_none());
    assert_eq!(filter["inputs"]["gain"], 0.4);
    let lora = &graph[filter["inputs"]["upstream"][0].as_str().unwrap()];
    assert_eq!(lora["class_type"], "LoraLoaderModelOnly");
    assert_eq!(lora["inputs"]["model"], json!(["1", 0]));
    Ok(())
}

#[test]
fn reference_hook_capabilities_and_validation() -> Result<()> {
    let tmp = tempdir()?;
    let mut c = studio_config(tmp.path())?;
    let raw = reference_recipe();
    catalog::query(&c, "save_recipe", &json!({"recipe":raw}))?;
    let list = catalog::query(&c, "list_recipes", &json!({}))?;
    let entry = &list["recipes"][0];
    assert_eq!(entry["capabilities"]["hasImage"], true);
    assert_eq!(entry["capabilities"]["hasMask"], false);
    let saved = catalog::query(&c, "get_recipe", &json!({"name":"custom"}))?;
    assert_eq!(entry["refHook"], saved["recipe"]["refHook"]);
    assert_eq!(entry["refHook"]["classType"], "ReferenceFilter");
    assert_eq!(entry["refHook"]["modelInput"], "model");
    assert_eq!(entry["refHook"]["modelOutput"], 0);
    let mut info = studio_info();
    info["Helper"] = json!({});
    info["ReferenceFilter"] = json!({});
    let server = mock_studio(
        &mut c,
        vec![
            ("GET /object_info ", studio_info()),
            ("GET /object_info ", info),
        ],
    )?;
    let validate = |r: &V, server: bool| {
        catalog::query(
            &c,
            "validate_recipe",
            &json!({"recipe":r,"checkServer":server}),
        )
    };
    assert_eq!(
        validate(&raw, true)?["missingNodes"],
        json!(["Helper", "ReferenceFilter"])
    );
    let valid = validate(&raw, true)?;
    assert_eq!(valid["ok"], true, "{valid}");
    server.join().unwrap()?;
    for (key, value) in [
        ("model", json!(["absent", 0])),
        ("classType", json!(" ")),
        ("imageInputs", json!([])),
        ("inputs", json!({"aux":["$extra:missing",0]})),
    ] {
        let mut bad = raw.clone();
        bad["refHook"][key] = value;
        let report = validate(&bad, false)?;
        assert!(error_text(&report).contains("refHook"), "{report}");
        let recipe = serde_json::from_value(bad)?;
        assert!(recipes::prepare_run(&recipe, "", &V::Null, &json!({"image":"a.png"}), 0).is_err());
    }
    Ok(())
}
