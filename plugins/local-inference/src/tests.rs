use super::*;
fn request(p: V) -> Request {
    serde_json::from_value(
        json!({"generatorId":"sd-cpp","jobId":"j","prompt":"test","params":p,"outputDir":"out"}),
    )
    .unwrap()
}
fn paths() -> catalog::Paths {
    catalog::Paths {
        h3: Some("h3-studio".into()),
        sd: Some("sd-cli".into()),
        root: Some("models".into()),
    }
}
fn has(plan: &Plan, k: &str, v: &str) -> bool {
    plan.args.windows(2).any(|pair| pair == [k, v])
}
#[test]
fn messages() {
    let req = parse(r#"{"jsonrpc":"2.0","method":"plugin.describe","id":"a"}"#).unwrap();
    let result = response(req["id"].clone(), Ok(json!({"healthy":true})), 0);
    assert_eq!(
        result,
        json!({"jsonrpc":"2.0","id":"a","result":{"healthy":true}})
    );
    assert_eq!(parse("{").unwrap_err()["error"]["code"], -32700);
    assert_eq!(parse("{}").unwrap_err()["error"]["code"], -32600);
    let n = notification("j", "preview", Some(25.), "a\nb", Some(Path::new("x.png")));
    assert_eq!(n.to_string().lines().count(), 1);
    assert_eq!(
        n,
        json!({"jsonrpc":"2.0","method":"plugin.progress","params":{"jobId":"j","stage":"preview","percent":25.0,"message":"a\nb","previewPath":"x.png"}})
    )
}
#[test]
fn references() {
    let tags = ["<Picture 1>".to_owned(), "<Video 1>".to_owned()];
    assert_eq!(
        h3::translate("장면 @2 @1, @10 @0", &tags),
        "장면 <Video 1> <Picture 1>, @10 @0"
    );
    assert_eq!(h3::translate("<Video 1> @1", &tags), "<Video 1> @1");
}
#[test]
fn h3_args() {
    let mut r = request(
        json!({"preset":"turbo4","frames":90,"size":"960x960","seed":42,"audio":"on","checkpoint":"dit","dryRun":true}),
    );
    r.prompt = "@1 @2 @3".into();
    r.references=serde_json::from_value(json!([{"mediaKind":"video","path":"v"},{"mediaKind":"image","path":"p"},{"mediaKind":"video","path":"q"}])).unwrap();
    let l = serde_json::from_value::<Vec<Lora>>(
        json!([{"name":"a","strength":0.6,"mode":"fold"},{"name":"b","strength":1}]),
    )
    .unwrap();
    let plan = h3::build(&r, &paths(), &l).unwrap();
    for (k, v) in [
        ("--prompt", "<Video 1> <Picture 1> <Video 2>"),
        ("--preset", "turbo4"),
        ("--frames", "90"),
        ("--size", "960x960"),
        ("--seed", "42"),
        ("--lora", "a:0.6:fold"),
        ("--lora", "b:1"),
        ("--ref-video", "q"),
        ("--ref-image", "p"),
        ("--checkpoint", "dit"),
        ("--audio", "generate"),
        ("--dry-run", "--json"),
    ] {
        assert!(has(&plan, k, v), "{k} {v}")
    }
    assert!(has(
        &plan,
        "--save-preview",
        r.output_dir.join("previews").to_str().unwrap()
    ));
}
#[test]
fn sd_models() {
    for (name, flag) in [
        ("checkpoints/s.ckpt", "-m"),
        ("checkpoints/a.safetensors", "-m"),
        ("unet/a.safetensors", "--diffusion-model"),
        ("diffusion_models/a.safetensors", "--diffusion-model"),
        ("x.gguf", "--diffusion-model"),
    ] {
        let plan = sdcpp::build(&request(json!({"checkpoint":name})), &paths(), &[]).unwrap();
        assert!(has(
            &plan,
            flag,
            Path::new("models").join(name).to_str().unwrap()
        ));
        assert!(plan.recipe["seed"].is_u64());
    }
}
#[test]
fn inpaint() {
    let mut r = request(
        json!({"checkpoint":"x.gguf","textEncoder":"encoder.gguf","textEncoderFlag":"--t5xxl","vae":"v","width":1024,"height":1024}),
    );
    r.aspect_ratio = Some("16:9".into());
    r.image_size = Some("2K".into());
    r.references=serde_json::from_value(json!([{"mediaKind":"mask","path":"m","maskForId":"1"},{"mediaKind":"image","path":"i","id":"1"}])).unwrap();
    let plan = sdcpp::build(
        &r,
        &paths(),
        &[Lora {
            name: "ink.safetensors".into(),
            strength: 0.7,
            mode: None,
        }],
    )
    .unwrap();
    for (k, v) in [
        ("-i", "i"),
        ("--mask", "m"),
        ("-p", "test <lora:ink:0.7>"),
        ("-W", "2048"),
        ("-H", "1152"),
    ] {
        assert!(has(&plan, k, v))
    }
    for flag in ["--vae", "--t5xxl", "--lora-model-dir"] {
        assert!(plan.args.iter().any(|a| a == flag))
    }
    r.params["width"] = json!(768);
    assert!(has(&sdcpp::build(&r, &paths(), &[]).unwrap(), "-W", "768"));
}
#[test]
fn progress_lines() {
    for line in [
        "dit_load resident=18/50",
        "schedule shift=12/3",
        "dit_stream resident=11/50 streamed=39/50",
        "blocks 11/50",
        "resident 18/50",
        "12/3",
        "3/6",
    ] {
        assert_eq!(runner::percent(line), None, "{line}");
    }
    for line in [
        "step 3/6",
        "steps 3/6",
        "3/6 steps",
        "| 3/6 [",
        "sampling 3/6",
        "iteration 3/6",
        "resident=18/50 step 3/6",
    ] {
        assert_eq!(runner::percent(line), Some(50.), "{line}");
    }
    assert_eq!(runner::percent("render 47.5%"), Some(47.5));
    assert_eq!(runner::percent("0/0"), None);
}
#[test]
fn unload_reports_active_jobs() {
    for count in [0, 2] {
        assert_eq!(
            unload(count),
            json!({"unloaded":count == 0,"activeJobs":count})
        );
    }
}

#[test]
fn filtered_loras() {
    let models = || {
        json!({"loras":[
            {"file_name":"Blue","path":"dir/a"},
            {"file_name":"b","path":"Blue/dir/b"},
            {"file_name":"c","path":"dir/c"}
        ]})
    };
    let result = catalog::list_catalog(
        "list_loras",
        &json!({"query":"bLuE","kind":"H3","limit":1}),
        None,
        models,
    )
    .unwrap();
    assert_eq!(
        result,
        json!({"query":"bLuE","limit":1,"h3":{
            "items":[{"label":"Blue","value":"dir/a","hint":"dir"}],
            "total":2,"returned":1,"truncated":true
        }})
    );
    let all = catalog::list_catalog("list_loras", &V::Null, None, models).unwrap();
    assert_eq!(all["limit"], 30);
    assert!(all.get("query").is_none());
    assert_eq!(all["h3"]["returned"], 3);
    assert_eq!(
        all["sdCpp"],
        json!({"items":[],"total":0,"returned":0,"truncated":false})
    );
}

#[test]
fn filtered_models() {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("target/list-{}", std::process::id()));
    for path in [
        "checkpoints/Red-sample.gguf",
        "checkpoints/red-sample2.ckpt",
        "checkpoints/other.ckpt",
        "vae/RED-sample.ckpt",
    ] {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, []).unwrap();
    }
    let result = catalog::query(
        &json!({"modelsRoot":root}),
        "list_models",
        &json!({"kind":"SDcpp","query":"rEd-sample","limit":-1}),
    )
    .unwrap();
    fs::remove_dir_all(root).unwrap();
    assert_eq!(result["limit"], 1);
    assert!(result.get("h3").is_none());
    let sd = &result["sdCpp"];
    for (key, total) in [("checkpoints", 2), ("vaes", 1), ("textEncoders", 0)] {
        let page = &sd[key];
        assert_eq!(page["total"], total);
        assert_eq!(page["returned"], total.min(1));
        assert_eq!(page["items"].as_array().unwrap().len(), total.min(1));
        assert_eq!(page["truncated"], total > 1);
    }
    let result = catalog::list_catalog(
        "list_models",
        &json!({"query":"BLUE","kind":"h3","limit":501}),
        None,
        || {
            json!({"dits":[
                {"file_name":"a","path":"dir/a","baked_lora":"blue"}
            ]})
        },
    )
    .unwrap();
    assert_eq!(result["limit"], 500);
    assert_eq!(result["h3"]["checkpoints"]["returned"], 1);
    assert!(result.get("sdCpp").is_none());
}

#[test]
fn filtered_nested_loras_are_sorted_before_limiting() {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("target/nested-{}", std::process::id()));
    for rel in [
        "z/Tone.gguf",
        "b/sub/tone.ckpt",
        "a/TONE/x.GGUF",
        "a/other.ckpt",
        "a/tone.txt",
    ] {
        let file = root.join("loras").join(rel);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, []).unwrap();
    }
    let list = |limit: usize| {
        catalog::list_catalog(
            "list_loras",
            &json!({"kind":"sdCpp","query":"tOnE","limit":limit}),
            Some(&root),
            || panic!("unexpected H3 probe"),
        )
        .unwrap()
    };
    let short = list(2);
    let full = list(3);
    fs::remove_dir_all(root).unwrap();
    for (result, returned) in [(&short, 2), (&full, 3)] {
        let page = &result["sdCpp"];
        assert_eq!(page["total"], 3);
        assert_eq!(page["returned"], returned);
        assert_eq!(page["truncated"], returned < 3);
        let labels: Vec<_> = page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["label"].as_str().unwrap())
            .collect();
        assert_eq!(
            labels,
            &[
                "loras/a/TONE/x.GGUF",
                "loras/b/sub/tone.ckpt",
                "loras/z/Tone.gguf"
            ][..returned]
        );
    }
}

#[test]
fn local_catalog() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("target/catalog-{}", std::process::id()));
    fs::create_dir_all(root.join("loras/style")).unwrap();
    for path in ["style/a.safetensors", "b.GGUF", "skip.txt", "c.ckpt"] {
        fs::write(root.join("loras").join(path), []).unwrap()
    }
    let list = catalog::scan(Some(&root), &["loras"]);
    assert_eq!(list.len(), 3);
    assert_eq!(list[2]["hint"], "loras/style");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn portable_discovery_prefers_populated_models_dir() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("target/discover-{}", std::process::id()));
    let empty_models = base.join("ComfyUI/models");
    let full_models = base.join("ComfyUI-Easy-Install/ComfyUI/models");
    fs::create_dir_all(empty_models.join("checkpoints")).unwrap();
    fs::create_dir_all(empty_models.join("loras")).unwrap();
    fs::create_dir_all(full_models.join("diffusion_models")).unwrap();
    fs::write(full_models.join("diffusion_models/model.safetensors"), []).unwrap();

    let picked = catalog::pick_best_models_dir(std::slice::from_ref(&base)).unwrap();
    assert_eq!(picked, full_models);
    assert!(catalog::score_models_dir(&full_models) > catalog::score_models_dir(&empty_models));
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn declarative_profiles_lifecycle_and_override() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("target/profiles-{}.json", std::process::id()));
    let _ = fs::remove_file(&path);

    let saved = profiles::save(
        &path,
        &json!({
            "name": "main-h3",
            "generatorId": "h3-ref2va",
            "description": "Primary Ref2VA profile",
            "setDefault": true,
            "params": {
                "preset": "pika",
                "checkpoint": "D:/models/custom_baked.safetensors",
                "skipPresetLora": true,
                "loras": [{"name":"saved","strength":0.5}],
                "frames": 120
            }
        }),
    )
    .unwrap();
    assert_eq!(saved["defaults"]["h3-ref2va"], "main-h3");

    let (merged, used) =
        profiles::resolve_params(&path, "h3-ref2va", &json!({"seed": 42, "teacache": true}))
            .unwrap();
    assert_eq!(used.as_deref(), Some("main-h3"));
    assert_eq!(merged["checkpoint"], "D:/models/custom_baked.safetensors");
    assert_eq!(merged["frames"], 120);
    assert_eq!(merged["loras"][0]["name"], "saved");
    let (explicit, _) = profiles::resolve_params(
        &path,
        "h3-ref2va",
        &json!({"loras":[],"checkpoint":null,"skipPresetLora":false,"preset":"","frames":0}),
    )
    .unwrap();
    assert_eq!(explicit["loras"], json!([]));
    assert_eq!(explicit.get("checkpoint"), Some(&V::Null));
    assert_eq!(explicit["skipPresetLora"], false);
    assert_eq!(explicit["preset"], "");
    assert_eq!(explicit["frames"], 0);
    assert_eq!(merged["seed"], 42);
    assert_eq!(merged["skipPresetLora"], true);

    let r = request(merged);
    let extra = [Lora {
        name: "style.safetensors".into(),
        strength: 0.6,
        mode: Some("fold".into()),
    }];
    let plan = h3::build(&r, &paths(), &extra).unwrap();
    assert!(has(
        &plan,
        "--checkpoint",
        "D:/models/custom_baked.safetensors"
    ));
    assert!(has(&plan, "--teacache", "on"));
    let lora_vals: Vec<&str> = plan
        .args
        .windows(2)
        .filter(|w| w[0] == "--lora")
        .map(|w| w[1].as_str())
        .collect();
    assert_eq!(lora_vals, vec!["none", "style.safetensors:0.6:fold"]);

    let listed = profiles::list(&path).unwrap();
    assert_eq!(listed["profiles"].as_array().unwrap().len(), 1);

    assert_eq!(saved["refreshDescribe"], true);
    let deleted = profiles::delete(&path, &json!({"name": "main-h3"})).unwrap();
    assert_eq!(deleted["refreshDescribe"], true);
    assert!(profiles::load(&path).unwrap().profiles.is_empty());
    let _ = fs::remove_file(&path);
}

#[test]
fn probe_deadline_includes_inherited_stdout() {
    use std::time::{Duration, Instant};
    const MODE: &str = "TEST_PROBE_DEPTH";
    let exe = std::env::current_exe().unwrap();
    let args = [
        "--exact",
        "tests::probe_deadline_includes_inherited_stdout",
        "--nocapture",
    ];
    match std::env::var(MODE).as_deref() {
        Ok("holder") => thread::sleep(Duration::from_secs(10)),
        Ok("parent") => {
            // Exit while the grandchild still owns the probe's stdout.
            #[expect(
                clippy::zombie_processes,
                reason = "simulate an orphan holding the pipe"
            )]
            let _holder = std::process::Command::new(exe)
                .args(args)
                .env(MODE, "holder")
                .spawn()
                .unwrap();
        }
        _ => {
            let mut cmd = runner::command(&exe);
            cmd.args(args).env(MODE, "parent");
            let start = Instant::now();
            assert_eq!(
                runner::probe(cmd).unwrap_err().to_string(),
                "diagnostic timed out"
            );
            assert!(start.elapsed() < Duration::from_secs(6));
        }
    }
}

#[cfg(windows)]
#[test]
fn dropping_job_terminates_child() {
    use std::time::{Duration, Instant};
    const CHILD: &str = "TEST_JOB_CHILD";
    if std::env::var_os(CHILD).is_some() {
        thread::sleep(Duration::from_secs(10));
        return;
    }
    let mut child = runner::command(&std::env::current_exe().unwrap())
        .args(["--exact", "tests::dropping_job_terminates_child"])
        .env(CHILD, "1")
        .spawn()
        .unwrap();
    let job = windows::Job::attach(&child).unwrap();
    assert!(child.try_wait().unwrap().is_none());
    let start = Instant::now();
    drop(job);
    // Windows can report exit code zero for kill-on-close.
    child.wait().unwrap();
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[test]
fn cancels_descendants_holding_pipes() {
    use std::time::{Duration, Instant};
    const MODE: &str = "SIETCH_TEST_CHILD_DEPTH";
    let exe = std::env::current_exe().unwrap();
    let mut cmd = runner::command(&exe);
    cmd.args([
        "--exact",
        "tests::cancels_descendants_holding_pipes",
        "--nocapture",
    ]);
    match std::env::var(MODE).as_deref() {
        Ok("2") => {
            thread::sleep(Duration::from_secs(10));
            return;
        }
        Ok("1") => {
            cmd.env(MODE, "2")
                .stdout(std::process::Stdio::inherit())
                .stderr(std::process::Stdio::inherit());
            // Stay in the original child process group on Unix.
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                let pgid = std::process::id() as i32;
                cmd.process_group(pgid);
            }
            cmd.status().unwrap();
            return;
        }
        _ => {}
    }
    cmd.env(MODE, "1");
    let cancel = AtomicBool::new(false);
    let plan = sdcpp::build(&request(json!({"checkpoint":"stub.ckpt"})), &paths(), &[]).unwrap();
    let mut plan = plan;
    let dir = job_dir("cancel");
    plan.output = dir.join("result");
    let start = Instant::now();
    thread::scope(|scope| {
        scope.spawn(|| {
            thread::sleep(Duration::from_millis(500));
            cancel.store(true, Ordering::SeqCst);
        });
        let error = runner::run(cmd, "cancel-test", &cancel, &plan).unwrap_err();
        assert_eq!(error.to_string(), "Cancelled");
    });
    fs::remove_dir_all(dir).unwrap();
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn resolved_recipe() {
    let mut recipe =
        json!({"params":{"frames":169,"preset":"pika"},"loras":[{"name":"user","strength":1}]});
    h3::enrich(&mut recipe, r#"{"resolved":{"loras":[]}}"#).unwrap();
    assert_eq!(recipe["loras"][0]["name"], "user");
    let before = recipe.clone();
    assert!(h3::enrich(&mut recipe, "{}").is_err());
    assert_eq!(recipe, before);
    h3::enrich(
        &mut recipe,
        &json!({"resolved":{
            "checkpoint":"dir/model.bin","frames":175,"width":1312,"height":736,
            "loras":[{"path":"dir/adapter","strength":0.75,"mode":"branch","from_preset":true}],
            "steps":8,"cfg":2.5,"text_encoder":"encoder","video_vae":"vae"
        }})
        .to_string(),
    )
    .unwrap();
    assert_eq!(recipe["checkpoint"], "dir/model.bin");
    assert_eq!(
        recipe["loras"],
        json!([{"name":"dir/adapter","strength":0.75,"mode":"branch"}])
    );
    assert_eq!(
        recipe["summary"],
        "H3 pika \u{b7} model.bin \u{b7} 175f \u{b7} 1312x736"
    );
    assert_eq!(recipe["steps"], 8);
    assert_eq!(recipe["cfg"], 2.5);
    assert_eq!(
        recipe["params"],
        json!({"frames":169,"preset":"pika","resolvedFrames":175,"resolvedSize":"1312x736","textEncoder":"encoder","videoVae":"vae"})
    );
}

#[test]
fn preview_progress() {
    for prefix in ["preview_tae", "preview_stepx0"] {
        for (index, expected) in [17., 33., 50., 67., 83., 95.].into_iter().enumerate() {
            assert_eq!(
                runner::preview_percent(&format!("{prefix}_step{index:02}"), 6.),
                Some(expected)
            );
        }
    }
    assert_eq!(
        runner::preview_percent("preview_decodeDONE_step00", 6.),
        Some(100.)
    );
}

#[test]
fn complete_webp_supersedes_png() {
    let dir = job_dir("preview");
    let mut previews = runner::Previews::default();
    let png = b"\x89PNG\r\n\x1a\nIEND\xaeB\x60\x82";
    let webp = b"RIFF\x08\0\0\0WEBPdata";
    let still = dir.join("preview_stepx0_step00.png");
    let moving = dir.join("preview_tae_step01.webp");
    fs::write(&still, &png[..12]).unwrap();
    fs::write(&moving, &webp[..15]).unwrap();
    fs::write(dir.join("bad.webp"), png).unwrap();
    fs::write(dir.join("preview.webp.tmp"), webp).unwrap();
    previews.poll(&dir, |_, _| panic!("incomplete preview"));
    fs::write(&still, png).unwrap();
    fs::write(&moving, b"RIFF\x08\0\0\0WAVEdata").unwrap();
    let mut events = Vec::new();
    previews.poll(&dir, |_, path| events.push(path.map(Path::to_owned)));
    fs::write(&moving, webp).unwrap();
    previews.poll(&dir, |_, path| events.push(path.map(Path::to_owned)));
    fs::write(dir.join("preview_stepx0_step02.png"), png).unwrap();
    fs::write(dir.join("preview_done_step00.png"), png).unwrap();
    previews.poll(&dir, |_, path| events.push(path.map(Path::to_owned)));
    assert_eq!(events, vec![Some(still), Some(moving), None]);
    fs::remove_dir_all(dir).unwrap();
}

fn job_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("job-{tag}-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    dir
}

#[test]
fn bounded_run_log() {
    const CHILD: &str = "TEST_RUN_LOG_CHILD";
    if let Ok(mode) = std::env::var(CHILD) {
        println!("stdout marker");
        eprintln!("stderr marker");
        if mode == "long" {
            println!("{}", "x".repeat(runner::LOG_LIMIT + 1));
            println!("final timing summary");
        }
        return;
    }
    let dir = job_dir("log");
    let mut plan = sdcpp::build(&request(json!({"checkpoint":"stub"})), &paths(), &[]).unwrap();
    plan.output = dir.join("result");
    let log = dir.join("run.log");
    for mode in ["long", "short", "blocked"] {
        if mode == "blocked" {
            fs::remove_file(&log).unwrap();
            fs::create_dir(&log).unwrap();
        }
        let mut cmd = runner::command(&std::env::current_exe().unwrap());
        cmd.args(["--exact", "tests::bounded_run_log", "--nocapture"])
            .env(CHILD, mode);
        runner::run(cmd, "log", &AtomicBool::new(false), &plan).unwrap();
        if mode == "blocked" {
            assert!(log.is_dir());
            continue;
        }
        let data = fs::read_to_string(&log).unwrap();
        if mode == "long" {
            assert_eq!(data.len(), runner::LOG_LIMIT);
            assert!(data.contains("stdout marker"));
            assert!(data.contains("[log truncated]"));
            assert!(data.contains("final timing summary"));
        } else {
            assert!(
                data.len() < 4096
                    && data.contains("stdout marker")
                    && data.contains("stderr marker")
            );
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn concurrent_profile_updates() {
    let dir = job_dir("concurrent");
    let path = &dir.join("store");
    let barrier = &std::sync::Barrier::new(12);
    thread::scope(|scope| {
        for i in 0..12 {
            scope.spawn(move || {
                let profile =
                    |name| json!({"name":name,"generatorId":request(V::Null).generator_id});
                let temp = profile(format!("temp{i}"));
                barrier.wait();
                profiles::save(path, &temp).unwrap();
                profiles::save(path, &profile(format!("keep{i}"))).unwrap();
                profiles::delete(path, &temp).unwrap();
            });
        }
    });
    let store = profiles::load(path).unwrap();
    assert_eq!(store.profiles.len(), 12);
    for i in 0..12 {
        assert!(store.profiles.contains_key(&format!("keep{i}")));
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn profile_resolution_rejects_corrupt_or_unreadable_store() {
    let dir = job_dir("corrupt");
    let path = dir.join("store");
    let req = request(json!({}));
    let resolve = |path: &Path| profiles::resolve_params(path, &req.generator_id, &req.params);
    assert!(resolve(&path).is_ok());
    fs::write(&path, "{").unwrap();
    assert!(resolve(&path).is_err());
    assert!(resolve(&dir).is_err());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn run_bounds_inherited_pipes() {
    use std::time::{Duration, Instant};
    let exe = std::env::current_exe().unwrap();
    let mut cmd = runner::command(&exe);
    cmd.args([
        "--exact",
        "tests::probe_deadline_includes_inherited_stdout",
        "--nocapture",
    ])
    .env("TEST_PROBE_DEPTH", "parent");
    let dir = job_dir("drain");
    let mut plan = sdcpp::build(&request(json!({"checkpoint":"stub"})), &paths(), &[]).unwrap();
    plan.output = dir.join("result");
    let start = Instant::now();
    runner::run(cmd, "drain", &AtomicBool::new(false), &plan).unwrap();
    assert!(start.elapsed() < Duration::from_secs(5));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn describe_reports_generator_capabilities() {
    let desc = catalog::query(&json!({}), "describe", &V::Null).unwrap();
    let generators = desc["generators"].as_array().unwrap();
    for (index, id, kinds, limit) in [
        (0, "h3-ref2va", json!(["image", "video"]), None),
        (1, "sd-cpp", json!(["image", "mask"]), Some(json!(8))),
    ] {
        let spec = generators.iter().find(|g| g["generatorId"] == id).unwrap();
        if index == 0 {
            assert_eq!(spec["promptGuide"]["revision"], "h3-v1");
            assert!(spec["promptGuide"]["content"]
                .as_str()
                .unwrap()
                .starts_with(
                    "Applies only to MiniMax H3 video generation; ignore other models' syntax."
                ));
        } else {
            assert!(spec.get("promptGuide").is_none());
        }
        assert!(spec["available"].is_boolean());
        assert_eq!(spec["available"], desc["doctor"][index]["ok"]);
        assert_eq!(spec["acceptedReferenceKinds"], kinds);
        assert_eq!(spec.get("maxReferences"), limit.as_ref());
    }
}

#[test]
fn sd_batch_controls_and_previews() {
    let mut r = request(
        json!({"checkpoint":"x","batchCount":4,"cfg":1.0,"referenceMode":"ref",
        "sampler":"er_sde","scheduler":"simple","sigmas":"1,0","guidance":0.5,"flowShift":2,
        "cacheMode":"spectrum","cacheOption":"a=1","attnType":"flash","offloadToCpu":true,"vaeTiling":true,
        "textEncoder":"encoder","clipL":"a","t5xxl":"b","uncondModel":"c"}),
    );
    r.references = serde_json::from_value(
        json!([{"mediaKind":"image","path":"one"},{"mediaKind":"image","path":"two"}]),
    )
    .unwrap();
    let plan = sdcpp::build(&r, &paths(), &[]).unwrap();
    for (flag, value) in [
        ("-b", "4"),
        ("-r", "one"),
        ("-r", "two"),
        ("--cfg-scale", "1"),
        ("--sampling-method", "er_sde"),
        ("--scheduler", "simple"),
        ("--guidance", "0.5"),
        ("--flow-shift", "2"),
        ("--sigmas", "1,0"),
        ("--cache-mode", "spectrum"),
        ("--cache-option", "a=1"),
        ("--attn-type", "flash"),
        ("--preview", "proj"),
        ("--preview-interval", "2"),
    ] {
        assert!(has(&plan, flag, value), "{flag}");
    }
    for flag in [
        "--llm",
        "--clip_l",
        "--t5xxl",
        "--uncond-diffusion-model",
        "--offload-to-cpu",
        "--vae-tiling",
    ] {
        assert!(plan.args.iter().any(|x| x == flag));
    }
    assert!(!plan.args.iter().any(|x| x == "-i"));
    assert!(plan.output.ends_with("sd_output_%03d.png"));
    let dir = r.output_dir.join("previews");
    assert_eq!(plan.preview.as_ref(), Some(&dir));
    assert!(has(
        &plan,
        "--preview-path",
        dir.join("preview_step%03d.png").to_str().unwrap()
    ));
    for n in [0, 9] {
        r.params["batchCount"] = json!(n);
        assert!(sdcpp::build(&r, &paths(), &[]).is_err());
    }
    r.params = json!({"checkpoint":"x","cfg":0,"cacheMode":"none","attnType":"auto"});
    assert!(sdcpp::build(&r, &paths(), &[]).is_err());
    r.references.clear();
    let plan = sdcpp::build(&r, &paths(), &[]).unwrap();
    assert!(plan.output.ends_with("sd_output.png"));
    assert!(!plan
        .args
        .iter()
        .any(|x| x == "--cache-mode" || x == "--attn-type"));
}

#[test]
fn sorted_batch_outputs_only() {
    let dir = job_dir("batch");
    for name in [
        "sd_output_002.png",
        "sd_output_001.png",
        "run.log",
        "sd_output.png",
        "sd_output_001.png.tmp",
    ] {
        fs::write(dir.join(name), "data").unwrap();
    }
    assert_eq!(
        sdcpp::batch_files(&dir).unwrap(),
        [dir.join("sd_output_001.png"), dir.join("sd_output_002.png")]
    );
    fs::remove_dir_all(dir).unwrap();
}
