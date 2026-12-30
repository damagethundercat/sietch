use crate::{bridge::Backend, settings::Settings, store::Store, *};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};
fn fixture() -> (tempfile::TempDir, Store, SpaceBoard, Arc<Mutex<Vec<u64>>>) {
    let temp = tempfile::tempdir().unwrap();
    let changes = Arc::new(Mutex::new(vec![]));
    let log = changes.clone();
    let store = Store::new(Arc::new(move |b| log.lock().unwrap().push(b.seq)));
    let board = store
        .open(&temp.path().join("공간"), Some("Space".into()))
        .unwrap();
    image::RgbaImage::new(4, 2)
        .save(Path::new(&board.scratch_dir).join("sample.png"))
        .unwrap();
    (temp, store, board, changes)
}
#[test]
fn claude_initialize_catalog() {
    let levels = ["low", "medium", "high", "xhigh", "max"];
    let message = json!({"type":"control_response","response":{
        "subtype":"success","request_id":"1","response":{"models":[
            {"value":"default","resolvedModel":"claude-opus-5-6","displayName":"Default (recommended)","supportedEffortLevels":levels},
            {"value":"opus","resolvedModel":"claude-opus-5-6","displayName":"Opus 5.6","supportedEffortLevels":levels},
            {"value":"sonnet","resolvedModel":"claude-sonnet-5-6","displayName":"Sonnet 5.6","supportedEffortLevels":levels},
            {"value":"fable","resolvedModel":"claude-fable-5-2","displayName":"Fable 5.2","supportedEffortLevels":levels},
            {"value":"haiku","resolvedModel":"claude-haiku-5-5","displayName":"Haiku 5.5","supportedEffortLevels":levels},
            {"value":"claude-opus-5-5","overflow":true},
            {"value":"claude-opus-4-6","overflow":true},
            {"value":"opus"},{"value":"  "}
        ]}
    }});
    let models = settings::parse_claude_models(&format!("noise\n{{}}\n{message}\n"));
    assert_eq!(
        models
            .iter()
            .map(|m| (m.slug.as_str(), m.display_name.as_str()))
            .collect::<Vec<_>>(),
        [
            ("opus", "Claude Opus 5.6"),
            ("sonnet", "Claude Sonnet 5.6"),
            ("fable", "Claude Fable 5.2"),
            ("haiku", "Claude Haiku 5.5")
        ]
    );
    for model in models {
        assert_eq!(model.reasoning_efforts, levels);
        assert_eq!(model.default_reasoning_effort, "medium");
    }
}

#[test]
fn claude_initialize_fallbacks() {
    for invalid in [
        "",
        "not JSON",
        "{}",
        r#"{"type":"control_response","response":{"subtype":"error","response":{"models":[{"value":"opus"}]}}}"#,
    ] {
        assert!(settings::parse_claude_models(invalid).is_empty());
    }
    let message = json!({"type":"control_response","response":{"subtype":"success","response":{"models":[
        {"value":"a","displayName":" Claude A ","supportedEffortLevels":["max","high","high","bad!",""]},
        {"value":"b","displayName":"cLaUdE B","supportedEffortLevels":["max"]},
        {"value":"c","displayName":" ","resolvedModel":"C","supportedEffortLevels":[]},
        {"value":"d","supportsEffort":false},
        {"value":"e"}
    ]}}});
    let m = settings::parse_claude_models(&message.to_string());
    assert_eq!(m[0].display_name, "Claude A");
    assert_eq!(m[0].reasoning_efforts, ["max", "high"]);
    assert_eq!(m[0].default_reasoning_effort, "high");
    assert_eq!(m[1].display_name, "cLaUdE B");
    assert_eq!(m[1].default_reasoning_effort, "max");
    assert_eq!(m[2].display_name, "Claude C");
    assert_eq!(m[2].reasoning_efforts, ["low", "medium", "high"]);
    assert_eq!(m[3].display_name, "Claude d");
    assert!(m[3].reasoning_efforts.is_empty());
    assert_eq!(m[3].default_reasoning_effort, "");
    assert_eq!(m[4].reasoning_efforts, ["low", "medium", "high"]);
}

#[test]
fn external_urls_are_http_only() {
    for url in ["https://example.org/?x=1&y=2", "http://localhost:8080/"] {
        assert!(store::validated_external_url(url).is_ok());
    }
    for url in [
        "file:///test",
        "javascript:alert(1)",
        "https:///missing",
        "https://",
        "https://example.org/a\nb",
        "http://host/a b",
        "https://host/\"",
        "https://host/'",
    ] {
        assert!(store::validated_external_url(url).is_err(), "{url:?}");
    }
}

#[test]
fn quicktime_import_preserves_mov() {
    let (_tmp, store, b, _) = fixture();
    for (name, brand) in [("clip.mp4", b"qt  "), ("clip.MOV", b"isom")] {
        let data = [
            b"\0\0\0\x10ftyp".as_slice(),
            brand,
            b"\0\0\0\0\0\0\0\x08mdat\0\0\0\x08moov",
        ]
        .concat();
        let a = store
            .commit(&b.space_dir, name.into(), data, Import::default())
            .unwrap();
        assert_eq!(a.mime_type, "video/quicktime");
        assert_eq!(a.media_kind, MediaKind::Video);
        assert!(a.filename.ends_with(".mov"));
        assert_eq!(
            store.external_artifact_path(&b.space_dir, &a.id).unwrap(),
            a.file_path
        );
    }
    assert!(store
        .external_artifact_path(&b.space_dir, "missing")
        .is_err());
}

#[test]
fn board_lifecycle() {
    let (tmp, store, b, changes) = fixture();
    let d = &b.space_dir;
    assert!(Path::new(d).join("board.json").exists() && Path::new(&b.assets_dir).is_dir());
    let src = Path::new(&b.scratch_dir).join("sample.png");
    let a = store.file(d, &src, Import::default()).unwrap();
    assert_eq!(
        (a.x, a.y, a.w, a.h, a.width, a.height),
        (80., 80., 330. * 2_f64.sqrt(), 165. * 2_f64.sqrt(), 4, 2)
    );
    assert!(Path::new(&a.file_path).exists());
    let opts = Import {
        parent_ids: Some(vec![a.id.clone()]),
        ..Default::default()
    };
    let c = store.file(d, &src, opts.clone()).unwrap();
    let e = store.file(d, &src, opts).unwrap();
    assert_eq!((c.x, c.y), (a.x + a.w + 64., 80.));
    assert!(e.y >= c.y + c.h);
    assert_eq!(
        store::list_spaces(tmp.path(), vec![]).unwrap()[0].artifact_count,
        3
    );
    let mv = |id| Move {
        id,
        x: 12.,
        y: 13.,
        w: Some(300.),
        h: None,
    };
    let moved = store
        .edit(d, false, vec![mv(c.id.clone())], vec![e.id])
        .unwrap();
    assert_eq!(moved.artifacts.len(), 2);
    assert_eq!(moved.artifacts[1].x, 12.);
    let n = store.note(d, Move::default(), "a".into()).unwrap();
    let n = store.note(d, mv(n.id), "b".into()).unwrap();
    assert_eq!(n.text, "b");
    assert_eq!(
        store
            .edit(
                d,
                true,
                vec![Move {
                    id: n.id.clone(),
                    x: 99.,
                    ..Default::default()
                }],
                vec![]
            )
            .unwrap()
            .notes[0]
            .x,
        99.
    );
    assert!(store
        .edit(d, true, vec![], vec![n.id])
        .unwrap()
        .notes
        .is_empty());
    assert_eq!(*changes.lock().unwrap(), (0..=8).collect::<Vec<_>>());
    assert!(store
        .commit(d, "bad.png".into(), vec![1, 2], Import::default())
        .is_err());
}
#[tokio::test]
async fn bridge_roundtrip() {
    let (tmp, store, b, changes) = fixture();
    let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let app = Backend::start(
        store,
        Settings::new(tmp.path().into()),
        Arc::new(move |e| tx.send(e).unwrap()),
    )
    .await
    .unwrap();
    let (cancel, _rx) = tokio::sync::oneshot::channel();
    app.begin_run(
        RunLogEntry {
            run_id: "run".into(),
            space_dir: b.space_dir.clone(),
            status: "running".into(),
            prompt: format!("raw {}", app.token),
            ..Default::default()
        },
        cancel,
    )
    .unwrap();
    let c = reqwest::Client::builder().no_proxy().build().unwrap();
    let context = || c.get(format!("{}/context", app.url));
    assert_eq!(
        context().bearer_auth("bad").send().await.unwrap().status(),
        401
    );
    let post = |p: &str, v: Value| {
        c.post(format!("{}/{p}", app.url))
            .bearer_auth(&app.token)
            .json(&v)
            .send()
    };
    let n = post("note", json!({"text":"안녕"}))
        .await
        .unwrap()
        .json::<CanvasNote>()
        .await
        .unwrap();
    app.store
        .open(&tmp.path().join("other"), Some("other".into()))
        .unwrap();
    let p = post(
        "pending",
        json!({"runId":"run","label":"Preview","stage":"draft","parentIds":["original"]}),
    )
    .await
    .unwrap()
    .json::<Value>()
    .await
    .unwrap();
    let pid = p["pendingId"].as_str().unwrap();
    assert!(
        matches!(events.try_recv(),Ok(AgentEvent::ArtifactPending{pending_id,stage:Some(ArtifactStage::Draft),..}) if pending_id==pid)
    );
    let progress = format!("pending/{pid}/progress");
    for (target, expected) in [
        (json!({"spaceDir":b.space_dir,"percent":42.5}), 42.5),
        (json!({"runId":"run","percent":123}), 100.0),
        (json!({"runId":"run","percent":-1}), 0.0),
    ] {
        let mut body = target;
        body["stage"] = json!("render");
        body["message"] = json!("frame");
        body["previewPath"] = json!("scratch/sample.png");
        let reply = post(&progress, body).await.unwrap();
        assert_eq!(reply.status(), 200);
        assert_eq!(reply.json::<Value>().await.unwrap(), json!({"ok":true}));
        let AgentEvent::ArtifactPendingProgress {
            run_id,
            pending_id,
            space_dir,
            percent,
            stage,
            message,
            preview_path,
        } = events.try_recv().unwrap()
        else {
            panic!("expected progress")
        };
        assert_eq!(run_id, "run");
        assert_eq!(pending_id, pid);
        assert_eq!(space_dir, b.space_dir);
        assert_eq!(percent, Some(expected));
        assert_eq!(stage.as_deref(), Some("render"));
        assert_eq!(message.as_deref(), Some("frame"));
        assert_eq!(
            Path::new(&preview_path.unwrap()),
            Path::new(&b.scratch_dir).join("sample.png")
        );
    }
    assert_eq!(
        post("pending/unknown/progress", json!({"runId":"run"}))
            .await
            .unwrap()
            .status(),
        400
    );
    for preview in ["../other/board.json", "scratch"] {
        assert_eq!(
            post(&progress, json!({"runId":"run","previewPath":preview}))
                .await
                .unwrap()
                .status(),
            400
        );
    }
    let a=post("commit",json!({"runId":"run","pendingId":pid,"method":"Python","summary":"합성","stage":"draft","path":"scratch/sample.png","mediaKind":"mask","maskForId":"original","parentIds":["original"],"prompt":"paint"})).await.unwrap().json::<CanvasArtifact>().await.unwrap();
    assert!(
        matches!(events.try_recv(),Ok(AgentEvent::ArtifactCommitted{run_id,artifact,pending_id:Some(p)}) if p==pid && run_id=="run" && artifact.id==a.id)
    );
    assert!(
        matches!(events.try_recv(),Ok(AgentEvent::ArtifactPendingDone{pending_id,artifact_id:Some(id),..}) if pending_id==pid && id==a.id)
    );
    assert_eq!(
        post(&progress, json!({"runId":"run"}))
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(a.recipe.unwrap().prompt.unwrap(), "paint");
    assert_eq!(a.mask_for_id.unwrap(), "original");
    app.store
        .select(
            &b.space_dir,
            SelectionSnapshot {
                section_ids: vec![],
                artifact_ids: vec![a.id.clone()],
                note_ids: vec![n.id.clone()],
            },
        )
        .unwrap();
    let (cancel, _reference_rx) = tokio::sync::oneshot::channel();
    app.begin_run(
        RunLogEntry {
            run_id: "manifest".into(),
            space_dir: b.space_dir.clone(),
            status: "running".into(),
            references: vec![
                RunReference {
                    alias: "@mask2".into(),
                    kind: "mask".into(),
                    artifact_id: Some(a.id.clone()),
                    ..Default::default()
                },
                RunReference {
                    alias: "@note3".into(),
                    kind: "note".into(),
                    note_id: Some(n.id.clone()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
        cancel,
    )
    .unwrap();
    assert_eq!(
        runs::get(&b.space_dir, "manifest").unwrap().references[0].alias,
        "@mask2"
    );
    let compact = context()
        .bearer_auth(&app.token)
        .query(&[("runId", "manifest")])
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(compact["references"][0]["alias"], "@mask2");
    assert_eq!(compact["selectedArtifacts"][0]["id"], a.id);
    assert_eq!(compact["selectedNotes"][0]["id"], n.id);
    app.runs.lock().unwrap().remove("manifest");
    let ctx = context()
        .bearer_auth(&app.token)
        .query(&[("spaceDir", &b.space_dir)])
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(ctx.get("board").is_none() && ctx.get("allArtifacts").is_none());
    assert_eq!(ctx["allAvailable"], true);
    let full = context()
        .bearer_auth(&app.token)
        .query(&[("runId", "run"), ("all", "1")])
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(full["board"]["artifacts"].is_array());
    assert!(full.get("selectedArtifacts").is_none());
    let card = &full["board"]["artifacts"][0];
    assert_eq!(card["id"], a.id);
    assert!(card.get("recipe").is_none() && card.get("filePath").is_none());
    let raw = context()
        .bearer_auth(&app.token)
        .query(&[("runId", "run"), ("all", "1"), ("full", "1")])
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(raw["board"]["artifacts"][0]["filePath"], a.file_path);
    assert!(raw["board"]["artifacts"][0]["recipe"].is_object());
    assert_eq!(full["selection"]["artifactIds"], json!([]));
    assert_eq!(full["selectedNotes"], json!([]));
    assert_eq!(ctx["selectedArtifacts"][0]["id"], a.id);
    assert_eq!(ctx["selectedNotes"][0]["text"], "안녕");
    assert_eq!(*changes.lock().unwrap(), vec![0, 1, 0, 2]);
    // A real edit should preserve the draft as a separate card.
    image::RgbaImage::new(5, 2)
        .save(Path::new(&b.scratch_dir).join("sample.png"))
        .unwrap();
    let final_art=post("commit",json!({"runId":"run","path":"scratch/sample.png","parentIds":[a.id],"stage":"final","summary":"완성","method":"Python"})).await.unwrap().json::<CanvasArtifact>().await.unwrap();
    let board = std::fs::read(Path::new(&b.space_dir).join("board.json")).unwrap();
    let mut saved: Value = serde_json::from_slice(&board).unwrap();
    let recipe = &saved["artifacts"][0]["recipe"];
    assert_eq!(recipe["stage"], "draft");
    assert_eq!(recipe["method"], "Python");
    assert_eq!(recipe["summary"], "합성");
    assert_eq!(recipe["runId"], "run");
    assert_eq!(recipe["provider"], "codex");
    assert_eq!(saved["artifacts"][1]["recipe"]["stage"], "final");
    saved["artifacts"][0]["recipe"] = json!({"createdBy":"agent","prompt":"old"});
    let legacy: SpaceBoard = serde_json::from_value(saved).unwrap();
    let old = legacy.artifacts[0].recipe.as_ref().unwrap();
    assert!(
        old.stage.is_none()
            && old.method.is_none()
            && old.summary.is_none()
            && old.run_id.is_none()
    );
    assert_eq!(runs::get(&b.space_dir, "run").unwrap().status, "running");
    let completed = json!({
        "type":"turn.completed",
        "usage":{"input_tokens":100,"cached_input_tokens":80,"output_tokens":21,"reasoning_output_tokens":5}
    });
    let AgentEvent::Finished { usage, .. } = codex::parse(&completed.to_string(), "run").unwrap()
    else {
        panic!()
    };
    app.emit_event(AgentEvent::Finished {
        account_id: None,
        usage,
        run_id: "run".into(),
        thread_id: Some("thread".into()),
    });
    let log = runs::get(&b.space_dir, "run").unwrap();
    assert_eq!(
        log.usage,
        Some(RunLogUsage {
            input_tokens: 100,
            cached_input_tokens: 80,
            output_tokens: 21,
            reasoning_output_tokens: Some(5),
            total_tokens: 121,
            context_tokens: Some(121),
            context_window: Some(272_000),
        })
    );
    assert_eq!(log.status, "done");
    assert_eq!(log.prompt, "raw [redacted]");
    assert_eq!(log.committed_artifact_ids, [a.id, final_art.id]);
    assert_eq!(log.thread_id.as_deref(), Some("thread"));
}
#[test]
fn jsonl() {
    let event =
        |v: Value| serde_json::to_value(codex::parse(&v.to_string(), "r").unwrap()).unwrap();
    assert_eq!(
        event(json!({"type":"thread.started","thread_id":"t"})),
        json!({"kind":"thread","runId":"r","threadId":"t"})
    );
    let cmd = json!({"id":"c","type":"command_execution","command":"echo","exit_code":0,"aggregated_output":"hello"});
    assert_eq!(
        event(json!({"type":"item.started","item":cmd}))["kind"],
        "command_start"
    );
    assert_eq!(
        event(json!({"type":"item.completed","item":cmd}))["exitCode"],
        0
    );
    assert_eq!(
        event(json!({"type":"item.completed","item":{"type":"agent_message","text":"yes"}}))
            ["kind"],
        "message_done"
    );
    assert_eq!(
        event(json!({"type":"turn.failed","error":{"message":"bad"}}))["message"],
        "bad"
    );
    assert!(codex::parse("invalid", "r").is_none());
}
#[tokio::test]
async fn settings_and_cli() {
    let tmp = tempfile::tempdir().unwrap();
    let s = Settings::new(tmp.path().into());
    s.update(SettingsUpdate {
        gemini_api_key: Some("secret-example-1234".into()),
        ..Default::default()
    })
    .unwrap();
    let view = s.get().await.unwrap();
    eprintln!("Codex probe: {:?}", view.codex_version);
    eprintln!(
        "AGY probe: {:?}, {} models",
        view.agy_version,
        view.agy_models.len()
    );
    if view.agy_available {
        assert!(!view.agy_models.is_empty());
    }
    assert_eq!(view.gemini_api_key_hint.as_deref(), Some("****1234"));
    assert!(!std::fs::read_to_string(tmp.path().join("settings.json"))
        .unwrap()
        .contains("secret-example"));
    assert!(!serde_json::to_string(&view)
        .unwrap()
        .contains("secret-example"));
}
#[test]
fn concurrent_edits_keep_every_note() {
    let (_temp, store, b, changes) = fixture();
    std::thread::scope(|scope| {
        for i in 0..12 {
            let store = &store;
            let d = &b.space_dir;
            scope.spawn(move || store.note(d, Move::default(), i.to_string()).unwrap());
        }
    });
    assert_eq!(store.board(&b.space_dir).unwrap().notes.len(), 12);
    assert_eq!(*changes.lock().unwrap(), (0..=12).collect::<Vec<_>>());
}

#[test]
fn model_cache_and_legacy_config() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let models = || settings::model_options(Some(home));
    assert!(!models().is_empty());
    let path = home.join("models_cache.json");
    fs::write(&path, b"invalid").unwrap();
    assert!(!models().is_empty());
    fs::write(
        path,
        json!({"models":[
            {"slug":"hidden","visibility":"hide"},
            {"slug":"a","visibility":"list","display_name":"Alpha","default_reasoning_level":"high",
            "supported_reasoning_levels":[{"effort":"high"},"low","high",null,"bad!"]},
            {"slug":"a","visibility":"list"},
            {"slug":"b","visibility":"list"}
        ]})
        .to_string(),
    )
    .unwrap();
    let list = models();
    assert_eq!(list.len(), 2);
    assert_eq!(
        serde_json::to_value(&list[0]).unwrap(),
        json!({"slug":"a","displayName":"Alpha","defaultReasoningEffort":"high","reasoningEfforts":["high","low"]})
    );
    assert_eq!(list[1].default_reasoning_effort, "medium");
    fs::write(home.join("config.json"), r#"{"codexModel":"saved"}"#).unwrap();
    let settings = Settings::new(home.into());
    let cfg = settings.config().unwrap();
    assert_eq!(cfg.codex_model, "saved");
    assert_eq!(cfg.codex_reasoning_effort, "medium");
    assert_eq!(cfg.codex_access_mode, AgentAccessMode::Auto);
    settings
        .update(
            serde_json::from_value(
                json!({"codexReasoningEffort":"high","codexAccessMode":"read-only"}),
            )
            .unwrap(),
        )
        .unwrap();
    let cfg = settings.config().unwrap();
    assert_eq!(cfg.codex_reasoning_effort, "high");
    assert_eq!(cfg.codex_access_mode, AgentAccessMode::Plan);
    assert_eq!(cfg.codex_model, "saved");
}

#[test]
fn workspace_files() {
    use std::{
        fs,
        time::{Duration, UNIX_EPOCH},
    };
    let (_tmp, store, b, _) = fixture();
    let scratch = Path::new(&b.scratch_dir);
    let assets = Path::new(&b.assets_dir);
    fs::create_dir_all(scratch.join("sub/deep")).unwrap();
    fs::create_dir_all(assets.join("skip")).unwrap();
    for path in [
        scratch.join("sub/code.py"),
        scratch.join("sub/deep/skip.txt"),
        scratch.join(".hidden"),
        scratch.join("a.tmp"),
        assets.join("clip.MOV"),
        assets.join("skip/a.png"),
    ] {
        fs::write(path, b"abc").unwrap();
    }
    for (path, secs) in [
        (assets.join("clip.MOV"), 200),
        (scratch.join("sub/code.py"), 100),
    ] {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }
    let files = store.list_workspace_files(&b.space_dir).unwrap();
    assert_eq!(files.len(), 3);
    assert!(files
        .windows(2)
        .all(|w| w[0].modified_at > w[1].modified_at));
    assert!(files[0].is_media && files[0].mime_type == "image/png");
    assert!(files[1].is_media && files[1].mime_type == "video/quicktime");
    assert_eq!(files[1].scope, "assets");
    assert_eq!(files[1].relative_path, "clip.MOV");
    assert_eq!(files[2].scope, "scratch");
    assert_eq!(files[2].relative_path, "sub/code.py");
    assert_eq!(files[2].size_bytes, 3);
    assert!(!files[2].is_media && files[2].mime_type == "text/plain");
    assert!(Path::new(&files[2].file_path).is_absolute());
}

#[test]
fn selection_roundtrip() {
    let (tmp, store, b, _) = fixture();
    assert!(store
        .selection(&b.space_dir)
        .unwrap()
        .artifact_ids
        .is_empty());
    let selection = SelectionSnapshot {
        section_ids: vec![],
        artifact_ids: vec!["b".into(), "a".into()],
        note_ids: vec!["n".into()],
    };
    store.select(&b.space_dir, selection).unwrap();
    let actual = store.selection(&format!("{}/.", b.space_dir)).unwrap();
    assert_eq!(actual.artifact_ids, ["b", "a"]);
    assert_eq!(actual.note_ids, ["n"]);
    assert!(store
        .selection(tmp.path().to_str().unwrap())
        .unwrap()
        .note_ids
        .is_empty());
}

#[test]
fn access_modes_and_prompt() {
    use AgentAccessMode::*;
    for (key, mode) in [
        ("default", Default),
        ("plan", Plan),
        ("accept-edits", AcceptEdits),
        ("auto", Auto),
        ("full-access", FullAccess),
    ] {
        assert_eq!(serde_json::to_value(mode).unwrap(), key);
        assert_eq!(
            serde_json::from_value::<AgentAccessMode>(json!(key)).unwrap(),
            mode
        );
        let prompt = codex::mode_prompt(mode, "context".into());
        if mode == Plan {
            assert!(prompt.starts_with("Mode: Plan only.") && prompt.ends_with("\ncontext"));
            for verb in bridge_policy::verbs(true) {
                assert!(prompt.contains(verb));
            }
        } else {
            assert_eq!(prompt, "context");
        }
    }
    for (key, mode) in [("read-only", Plan), ("workspace-write", Auto)] {
        assert_eq!(
            serde_json::from_value::<AgentAccessMode>(json!(key)).unwrap(),
            mode
        );
    }
}

#[test]
fn fast_mode_settings_and_profile_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("config.json"), r#"{"codexModel":"old"}"#).unwrap();
    let settings = Settings::new(tmp.path().into());
    let legacy = settings.config().unwrap();
    assert_eq!(legacy.codex_model, "old");
    assert!(!legacy.codex_fast_mode && !legacy.claude_fast_mode);
    for (update, expected) in [
        (json!({"codexFastMode":true}), (true, false)),
        (json!({"claudeFastMode":true}), (true, true)),
        (json!({"codexFastMode":false}), (false, true)),
        (json!({"claudeFastMode":false}), (false, false)),
    ] {
        settings
            .update(serde_json::from_value(update).unwrap())
            .unwrap();
        let cfg = settings.config().unwrap();
        assert_eq!((cfg.codex_fast_mode, cfg.claude_fast_mode), expected);
    }

    let mut profile = json!({
        "id":"test", "name":"Test", "provider":"codex", "model":"gpt",
        "reasoningEffort":"medium", "accessMode":"auto"
    });
    for fast in [None, Some(true), Some(false)] {
        if let Some(value) = fast {
            profile["fastMode"] = json!(value);
        }
        let parsed: AgentProfile = serde_json::from_value(profile.clone()).unwrap();
        assert_eq!(parsed.fast_mode, fast);
        assert_eq!(serde_json::to_value(parsed).unwrap(), profile);
    }
}

#[test]
fn codex_fast_mode_exec_and_resume() {
    for (default, fast_mode, expected) in [
        (false, None, false),
        (true, None, true),
        (false, Some(true), true),
        (true, Some(false), false),
    ] {
        let cfg = settings::Config {
            codex_fast_mode: default,
            ..Default::default()
        };
        let opts = AgentRunOptions {
            fast_mode,
            ..Default::default()
        };
        for thread in [None, Some("thread")] {
            let args = codex::exec_args(&cfg, &opts, thread, "dir").unwrap();
            if expected {
                assert!(args
                    .windows(2)
                    .any(|w| w == ["-c", r#"service_tier="fast""#]));
            } else {
                assert!(!args.iter().any(|arg| arg.contains("service_tier")));
            }
        }
    }
}

#[test]
fn codex_exec_and_resume() {
    let cfg = settings::Config {
        codex_model: "saved".into(),
        codex_reasoning_effort: "low".into(),
        codex_access_mode: AgentAccessMode::Plan,
        ..Default::default()
    };
    for (mode, sandbox) in [
        (AgentAccessMode::Default, "read-only"),
        (AgentAccessMode::Plan, "read-only"),
        (AgentAccessMode::AcceptEdits, "workspace-write"),
        (AgentAccessMode::Auto, "workspace-write"),
        (AgentAccessMode::FullAccess, "danger-full-access"),
    ] {
        let opts = AgentRunOptions {
            account_id: None,
            profile_id: None,
            auto_failover: None,
            references: vec![],
            handoff_context: None,
            provider: None,
            model: Some("chosen".into()),
            reasoning_effort: Some("high".into()),
            access_mode: Some(mode),
            ..Default::default()
        };
        for thread in [None, Some("thread")] {
            let args = codex::exec_args(&cfg, &opts, thread, "dir").unwrap();
            let pair = |flag: &str, value: &str| args.windows(2).any(|w| w == [flag, value]);
            #[cfg(not(target_os = "macos"))]
            assert!(!pair("-c", "sandbox_workspace_write.network_access=true"));
            #[cfg(target_os = "macos")]
            assert_eq!(
                pair("-c", "sandbox_workspace_write.network_access=true"),
                sandbox == "workspace-write"
            );
            assert_eq!(args[0], "exec");
            assert!(pair("-m", "chosen") && pair("-c", r#"model_reasoning_effort="high""#));
            if thread.is_some() {
                assert!(
                    pair("resume", "thread") && pair("-c", &format!("sandbox_mode=\"{sandbox}\""))
                );
                assert!(!args.iter().any(|a| a == "-s" || a == "-C"));
            } else {
                assert!(pair("-s", sandbox) && pair("-C", "dir"));
                assert!(!args.iter().any(|a| a.starts_with("sandbox_mode=")));
            }
        }
    }
    let mut opts = AgentRunOptions {
        account_id: None,
        profile_id: None,
        auto_failover: None,
        references: vec![],
        handoff_context: None,
        provider: None,
        model: Some(" ".into()),
        reasoning_effort: Some("".into()),
        access_mode: None,
        ..Default::default()
    };
    let args = codex::exec_args(&cfg, &opts, None, "dir").unwrap();
    assert!(args.windows(2).any(|w| w == ["-m", "saved"]));
    assert!(args.windows(2).any(|w| w == ["-s", "read-only"]));
    assert!(args
        .windows(2)
        .any(|w| w == ["-c", r#"model_reasoning_effort="low""#]));
    opts.reasoning_effort = Some("high\"\nfoo=\"bar".into());
    assert!(codex::exec_args(&cfg, &opts, None, "dir").is_err());
}

#[test]
fn agy_models_group_order_and_defaults() {
    let models=settings::parse_agy_models("gemini-4-neon-high\tGemini Neon (High)\ngemini-4-neon-medium\tGemini Neon (Medium)\ngemini-4-neon-xhigh\tGemini Neon (XHigh)\ngemini-4-neon-low\tGemini Neon (Low)\nclaude-opus-5-5-low\tClaude Opus 5.5 (Low)\nclaude-opus-5-5-high\tClaude Opus 5.5 (High)\nclaude-opus-5-5-medium\tClaude Opus 5.5 (Medium)\ngemini-pro-orchestrator-neon\tOrchestrator (Neon)\ninvalid\na-high\tA (High)\na-high\tA (High)\nb-low\tB (Low)");
    assert_eq!(models.len(), 5);
    assert_eq!(models[0].slug, "gemini-4-neon");
    assert_eq!(models[0].display_name, "Gemini Neon");
    assert_eq!(
        models[0].reasoning_efforts,
        ["low", "medium", "high", "xhigh"]
    );
    assert_eq!(models[0].default_reasoning_effort, "medium");
    assert_eq!(models[1].slug, "claude-opus-5-5");
    assert_eq!(models[1].reasoning_efforts, ["low", "medium", "high"]);
    assert_eq!(models[2].slug, "gemini-pro-orchestrator-neon");
    assert_eq!(models[2].display_name, "Orchestrator (Neon)");
    assert!(
        models[2].reasoning_efforts.is_empty() && models[2].default_reasoning_effort.is_empty()
    );
    assert_eq!(models[3].reasoning_efforts, ["high"]);
    assert_eq!(models[3].default_reasoning_effort, "high");
    assert_eq!(models[4].default_reasoning_effort, "low");
}

#[test]
fn agy_updates() {
    use AgentEvent::*;
    let mut titles = std::collections::HashMap::new();
    let mut event = |u: Value| agy::update("run", &u, &mut titles);
    assert!(
        matches!(event(json!({"sessionUpdate":"agent_thought_chunk","content":{"text":"think"}})),Some(Thinking{run_id,text,delta:None}) if run_id=="run" && text=="think")
    );
    assert!(
        matches!(event(json!({"sessionUpdate":"agent_message_chunk","content":{"text":"reply"}})),Some(MessageDelta{text,..}) if text=="reply")
    );
    for (status, code) in [("completed", 0), ("failed", 1)] {
        assert!(
            matches!(event(json!({"sessionUpdate":"tool_call","toolCallId":"t","title":"ls"})),Some(CommandStart{id,command,..}) if id=="t" && command=="ls")
        );
        assert!(event(
            json!({"sessionUpdate":"tool_call_update","toolCallId":"t","status":"in_progress"})
        )
        .is_none());
        assert!(
            matches!(event(json!({"sessionUpdate":"tool_call_update","toolCallId":"t","status":status,"rawOutput":"log"})),Some(CommandEnd{command,exit_code,output,..}) if command=="ls" && exit_code==Some(code) && output.as_deref()==Some("log"))
        );
    }
}

#[test]
fn agy_permission_matrix() {
    use AgentAccessMode::*;
    for (mode, allowed) in [
        (Default, 2),
        (Plan, 2),
        (AcceptEdits, 3),
        (Auto, 5),
        (FullAccess, 5),
    ] {
        for (i, kind) in ["read", "search", "edit", "execute", "other"]
            .iter()
            .enumerate()
        {
            let params = json!({"toolCall":{"kind":kind},"options":[{"kind":"allow_always","optionId":"forever"},{"kind":"reject_once","optionId":"no"},{"kind":"allow_once","optionId":"yes"}]});
            assert_eq!(
                agy::permission(mode, &params)["outcome"]["optionId"],
                if i < allowed { "yes" } else { "no" }
            );
        }
    }
    let allowed = |mode, cmd: &str| {
        let p = json!({"toolCall":{"kind":"execute","rawInput":{"command":cmd}},"options":[{"optionId":"allow"}]});
        agy::permission(mode, &p)["outcome"]["optionId"] == "allow"
    };
    assert!(allowed(Plan, "sietch-bridge guide x"));
    assert!(allowed(Plan, "sietch-bridge action demo.inspect"));
    assert!(!allowed(Plan, "sietch-bridge generate --prompt x"));
    assert!(allowed(Default, "sietch-bridge generate --prompt x"));
    for suffix in [
        "; ls", "| cat", "&& echo", "$(ls)", "`ls`", "> out", "< in", "\nls", "\rwhoami",
    ] {
        assert!(!allowed(
            AcceptEdits,
            &format!("sietch-bridge context{suffix}")
        ));
    }
    let p = json!({"options":[{"optionId":"allow"}]});
    assert_eq!(agy::permission(Auto, &p)["outcome"]["optionId"], "allow");
    assert_eq!(agy::permission(Plan, &p)["outcome"]["outcome"], "cancelled");
}

#[test]
fn agy_legacy_and_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("settings.json"),r#"{"codexPath":"codex","codexModel":"gpt","codexReasoningEffort":"low","codexAccessMode":"plan"}"#).unwrap();
    let s = Settings::new(tmp.path().into());
    let legacy = s.config().unwrap();
    assert_eq!(legacy.agy_access_mode, AgentAccessMode::Auto);
    assert_eq!(legacy.agy_reasoning_effort, "medium");
    s.update(serde_json::from_value(json!({"agyPath":" agy ","agyModel":"gemini-4-neon","agyReasoningEffort":"high","agyAccessMode":"accept-edits"})).unwrap()).unwrap();
    s.update(SettingsUpdate {
        codex_model: Some("new".into()),
        ..Default::default()
    })
    .unwrap();
    let c = s.config().unwrap();
    assert_eq!(c.codex_path, "codex");
    assert_eq!(c.codex_model, "new");
    assert_eq!(c.codex_reasoning_effort, "low");
    assert_eq!(c.codex_access_mode, AgentAccessMode::Plan);
    assert_eq!(c.agy_path, "agy");
    assert_eq!(c.agy_model, "gemini-4-neon");
    assert_eq!(c.agy_reasoning_effort, "high");
    assert_eq!(c.agy_access_mode, AgentAccessMode::AcceptEdits);
}

#[test]
fn balanced_sizes() {
    for (x, y) in [(3, 4), (1, 1), (16, 9), (21, 9), (9, 16)] {
        let (w, h) = store::card_size(x, y, MediaKind::Image);
        assert!((w / h - x as f64 / y as f64).abs() < 1e-10);
        assert!((w * h - 330. * 330.).abs() < 1e-6);
        if x > y {
            assert!(w > 430. && h > 210.)
        }
    }
    assert_eq!(store::card_size(0, 0, MediaKind::Video), (384., 216.));
    assert_eq!(store::card_size(0, 1, MediaKind::Image), (320., 320.));
}
#[test]
fn agy_image_tools() {
    for u in [
        json!({"name":"generate_image"}),
        json!({"title":"Image-Generator"}),
        json!({"title":"invoke_subagent","rawInput":{"TypeName":"image-generator"}}),
        json!({"name":"subagent","rawInput":json!({"typeName":"IMAGE-GENERATOR"}).to_string()}),
    ] {
        assert!(agy::detect_image_generation(&u));
    }
    for name in ["run_command", "read_file", "update_steps"] {
        assert!(!agy::detect_image_generation(
            &json!({"title":name,"rawInput":{"typeName":"image-generator"}})
        ));
    }
}
#[tokio::test]
async fn logs_and_pending_cleanup() {
    use AgentEvent::*;
    let (tmp, store, b, _) = fixture();
    let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let app = Backend::start(
        store,
        Settings::new(tmp.path().into()),
        Arc::new(move |e| tx.send(e).unwrap()),
    )
    .await
    .unwrap();
    let d = &b.space_dir;
    for id in ["a", "b"] {
        let run_id = id.to_string();
        let (cancel, _rx) = tokio::sync::oneshot::channel();
        app.begin_run(
            RunLogEntry {
                run_id: run_id.clone(),
                space_dir: d.clone(),
                started_at: format!("2026-01-0{}T00:00:00Z", if id == "a" { 1 } else { 2 }),
                ..Default::default()
            },
            cancel,
        )
        .unwrap();
        for (text, delta) in [
            ("o", Some(true)),
            ("ne", Some(true)),
            ("two", Some(false)),
            ("three", None),
        ] {
            app.emit_event(Thinking {
                delta,
                run_id: run_id.clone(),
                text: text.into(),
            })
        }
        for text in ["be", "fore"] {
            app.emit_event(MessageDelta {
                run_id: run_id.clone(),
                text: text.into(),
            });
        }
        app.emit_event(CommandStart {
            run_id: run_id.clone(),
            id: "cmd".into(),
            command: "test".into(),
        });
        app.emit_event(CommandEnd {
            run_id: run_id.clone(),
            id: "cmd".into(),
            command: "test".into(),
            output: Some("가".repeat(5000)),
            exit_code: Some(0),
        });
        app.emit_event(MessageDelta {
            run_id: run_id.clone(),
            text: "partial".into(),
        });
        assert_eq!(
            app.runs.lock().unwrap()[id].log.response_text,
            "before\n\npartial"
        );
        app.emit_event(MessageDone {
            run_id: run_id.clone(),
            text: app.token.clone(),
        });
        app.emit_pending(id, "pid", d, vec![], "preview".into(), None, None);
        if id == "a" {
            app.cancel(id)
        } else {
            app.emit_event(Error {
                error_kind: None,
                run_id,
                message: app.token.clone(),
            })
        }
        app.finish_pending(id, "pid", None);
    }
    let mut count = 0;
    while let Ok(e) = events.try_recv() {
        if matches!(
            e,
            ArtifactPendingDone {
                artifact_id: None,
                ..
            }
        ) {
            count += 1
        }
    }
    assert_eq!(count, 2);
    std::fs::write(Path::new(d).join("runs/bad.json"), "{").unwrap();
    let logs = runs::list(d).unwrap();
    assert_eq!(logs.len(), 2);
    assert_eq!(logs[0].status, "error");
    assert_eq!(logs[1].status, "cancelled");
    assert_eq!(logs[0].error.as_deref(), Some("[redacted]"));
    assert_eq!(logs[0].response_text, "[redacted]");
    assert_eq!(logs[0].thinking, ["one\ntwo\nthree"]);
    assert_eq!(logs[0].commands.len(), 1);
    assert_eq!(
        logs[0].commands[0].output.as_ref().unwrap().chars().count(),
        4096
    );
    for id in ["../runs/a", r"..\runs\a", "a/b", "..", "C:a"] {
        assert!(runs::get(d, id).is_err())
    }
}

#[test]
fn sessions_roundtrip_and_redaction() {
    let (_tmp, _store, b, _) = fixture();
    let d = &b.space_dir;
    assert!(runs::read_sessions(d).unwrap().is_none());
    let payload = json!({
        "activeSessionId": "agent-1",
        "sessions": [{
            "id": "agent-1",
            "provider": "antigravity",
            "title": "에이전트",
            "threadId": "thr-1",
            "turns": [{"id": "t1", "role": "user", "text": "secret-token-123", "refs": []}]
        }]
    });
    runs::write_sessions(d, &payload, "secret-token-123").unwrap();
    let loaded = runs::read_sessions(d).unwrap().unwrap();
    assert_eq!(loaded["activeSessionId"], "agent-1");
    assert_eq!(loaded["sessions"][0]["threadId"], "thr-1");
    assert_eq!(loaded["sessions"][0]["turns"][0]["text"], "[redacted]");
}

#[test]
fn parentless_placement_near_rightmost_cluster() {
    let (_tmp, store, b, _) = fixture();
    let d = &b.space_dir;
    let src = Path::new(&b.scratch_dir).join("sample.png");
    let left = store
        .file(
            d,
            &src,
            Import {
                x: Some(-468.),
                y: Some(80.),
                ..Default::default()
            },
        )
        .unwrap();
    let cluster = store
        .file(
            d,
            &src,
            Import {
                x: Some(2594.),
                y: Some(422.),
                ..Default::default()
            },
        )
        .unwrap();
    let orphan = store.file(d, &src, Import::default()).unwrap();
    assert!(orphan.x > left.x + 1000.);
    assert_eq!(orphan.x, cluster.x + cluster.w + 64.);
    assert_eq!(orphan.y, cluster.y);
    let second = store
        .file(
            d,
            &src,
            Import {
                x: Some(orphan.x),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(second.x, orphan.x);
    assert!(second.y >= orphan.y + orphan.h + 32.);
}

#[tokio::test]
async fn bridge_utf8_charset_and_summary_label() {
    #[cfg_attr(not(windows), allow(unused_variables))]
    let (tmp, store, b, _) = fixture();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let c = reqwest::Client::builder().no_proxy().build().unwrap();

    let ctx_res = c
        .get(format!("{}/context", app.url))
        .bearer_auth(&app.token)
        .send()
        .await
        .unwrap();
    assert_eq!(
        ctx_res
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/json; charset=utf-8")
    );

    let commit_res = c
        .post(format!("{}/commit", app.url))
        .bearer_auth(&app.token)
        .json(&json!({
            "path": "scratch/sample.png",
            "summary": "최종 · 오래된 잡지 종이 곱하기 72%\n세부 설명",
            "stage": "final",
            "method": "Python 합성"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        commit_res
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/json; charset=utf-8")
    );
    let art: CanvasArtifact = commit_res.json().await.unwrap();
    assert_eq!(
        art.label.as_deref(),
        Some("최종 · 오래된 잡지 종이 곱하기 72%")
    );
    assert!(art.file_path.contains("공간"));

    let explicit_res = c
        .post(format!("{}/commit", app.url))
        .bearer_auth(&app.token)
        .json(&json!({
            "path": "scratch/sample.png",
            "label": "직접 지정 라벨",
            "summary": "요약 텍스트"
        }))
        .send()
        .await
        .unwrap();
    let explicit: CanvasArtifact = explicit_res.json().await.unwrap();
    assert_eq!(explicit.label.as_deref(), Some("직접 지정 라벨"));

    #[cfg(windows)]
    {
        let script = format!(
            "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; \
             $r=Invoke-RestMethod -Uri '{}/context?all=1' -Headers @{{Authorization='Bearer {}'}}; \
             Write-Output ($r.spaceDir + '|' + $r.board.artifacts[0].label)",
            app.url, app.token
        );
        let out = tokio::process::Command::new("powershell.exe")
            .creation_flags(0x08000000)
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .await
            .unwrap();
        assert!(out.status.success());
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(
            text.contains(&b.space_dir) && text.contains("최종 · 오래된 잡지 종이 곱하기 72%"),
            "PowerShell decoded unexpectedly: {text}"
        );
    }
}

#[test]
fn codex_reasoning_view_image_and_tools_hint() {
    let parse =
        |v: Value| serde_json::to_value(codex::parse(&v.to_string(), "r").unwrap()).unwrap();
    assert_eq!(
        parse(json!({
            "type": "item.completed",
            "item": {"id": "item_1", "type": "reasoning", "summary": ["첫 단계", {"text": "둘째 단계"}]}
        })),
        json!({"kind": "thinking", "runId": "r", "text": "첫 단계\n둘째 단계"})
    );
    assert!(codex::parse(
        &json!({"type": "item.started", "item": {"id": "item_1", "type": "reasoning", "summary": []}}).to_string(),
        "r"
    )
    .is_none());
    assert_eq!(
        parse(json!({
            "type": "item.completed",
            "item": {
                "id": "item_2",
                "type": "agent_message",
                "phase": "commentary",
                "content": [{"type": "Text", "text": "중간 진행 공유"}]
            }
        })),
        json!({"kind": "thinking", "runId": "r", "text": "중간 진행 공유"})
    );
    assert_eq!(
        parse(json!({
            "type": "item.completed",
            "item": {
                "id": "item_3",
                "type": "image_view",
                "path": "file:///D:/Spaces/%EC%B2%AB%20%EB%B2%88%EC%A7%B8/scratch/pv45.png"
            }
        })),
        json!({
            "kind": "command_end",
            "runId": "r",
            "id": "item_3",
            "command": "view_image D:/Spaces/첫 번째/scratch/pv45.png",
            "exitCode": 0
        })
    );
    assert_eq!(
        parse(json!({
            "type": "item.started",
            "item": {"id": "item_4", "type": "imageView", "path": "/tmp/a.png"}
        })),
        json!({
            "kind": "command_start",
            "runId": "r",
            "id": "item_4",
            "command": "view_image /tmp/a.png"
        })
    );
    let (tmp, _store, b, _) = fixture();
    let (msg, _) = codex::context(
        &b,
        &SelectionSnapshot::default(),
        &[],
        &[],
        false,
        false,
        "hi",
        &Settings::new(tmp.path().into()),
        false,
        &Default::default(),
        None,
        None,
        None,
        AgentProvider::Codex,
        &mut Default::default(),
    );
    assert!(msg.contains("sietch-bridge --help"));
    assert!(!msg.contains("Local media tools:"));
    // Agents no longer author prose about how a result was made.
    for old in ["--summary", "--method", "method", "Korean summary"] {
        assert!(!msg.contains(old), "{old}");
    }
    assert!(!msg.contains("--params-json"));
}

#[test]
fn thumbnails_generation_backfill_and_cleanup() {
    let (_tmp, store, b, changes) = fixture();
    let d = &b.space_dir;
    let small = store
        .file(
            d,
            &Path::new(&b.scratch_dir).join("sample.png"),
            Import::default(),
        )
        .unwrap();
    assert!(small.thumb_path.is_none());

    // Opaque 1200x800 gradient PNG -> should generate a smaller <=768px JPEG thumbnail.
    let mut opaque = image::RgbImage::new(1200, 800);
    for (x, y, p) in opaque.enumerate_pixels_mut() {
        *p = image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8]);
    }
    let big_path = Path::new(&b.scratch_dir).join("big.png");
    opaque.save(&big_path).unwrap();
    let big = store.file(d, &big_path, Import::default()).unwrap();
    let thumb = big.thumb_path.as_deref().expect("opaque thumb expected");
    assert!(thumb.ends_with(".jpg") && Path::new(thumb).is_file());
    std::fs::write(thumb, [0x41; 24]).unwrap();
    assert!(store.board(d).unwrap().artifacts[1].thumb_path.is_none());
    assert!(store.repair_thumbnail(d, "../escape").is_err());
    for header in [
        b"\x89PNG\r\n\x1a\n1234",
        b"\xff\xd8\xff\xe0abcdefgh",
        b"RIFF1234WEBP",
    ] {
        std::fs::write(thumb, header).unwrap();
        assert!(store.board(d).unwrap().artifacts[1].thumb_path.is_none());
    }
    let barrier = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                barrier.wait();
                assert_eq!(
                    store.repair_thumbnail(d, &big.id).unwrap().as_deref(),
                    Some(thumb)
                );
            });
        }
    });
    assert_eq!(store.backfill_state(d).1, 1);
    assert!(store.repair_thumbnail(d, &small.id).unwrap().is_none());
    let (tw, th) = image::image_dimensions(thumb).unwrap();
    assert_eq!(tw.max(th), 768);
    assert!(
        std::fs::metadata(thumb).unwrap().len() < std::fs::metadata(&big.file_path).unwrap().len()
    );
    assert_eq!(
        image::image_dimensions(&big.file_path).unwrap(),
        (1200, 800)
    );

    // Transparent 1200x800 PNG -> should generate a WebP thumbnail preserving alpha.
    let mut alpha = image::RgbaImage::new(1200, 800);
    for (x, y, p) in alpha.enumerate_pixels_mut() {
        *p = image::Rgba([
            (x % 256) as u8,
            (y % 256) as u8,
            200,
            if x < 600 { 128 } else { 255 },
        ]);
    }
    let alpha_path = Path::new(&b.scratch_dir).join("alpha.png");
    alpha.save(&alpha_path).unwrap();
    let alpha_art = store.file(d, &alpha_path, Import::default()).unwrap();
    let alpha_thumb = alpha_art
        .thumb_path
        .as_deref()
        .expect("alpha thumb expected");
    assert!(alpha_thumb.ends_with(".webp") && Path::new(alpha_thumb).is_file());

    // Remove thumb and verify open() backfills it.
    std::fs::remove_file(thumb).unwrap();
    assert!(store.board(d).unwrap().artifacts[1].thumb_path.is_none());
    let previous = changes.lock().unwrap().len();
    let reopened = store.open(Path::new(d), None).unwrap();
    assert!(reopened.artifacts[1].thumb_path.is_none());
    wait_for_backfill(&store, d);
    assert_eq!(changes.lock().unwrap().len(), previous + 1);
    assert!(store.board(d).unwrap().artifacts[1]
        .thumb_path
        .as_deref()
        .is_some_and(|p| Path::new(p).is_file()));

    // Deleting the artifact removes its thumb cache file.
    store.edit(d, false, vec![], vec![big.id]).unwrap();
    assert!(!Path::new(thumb).exists());
}

fn wait_for_backfill(store: &Store, d: &str) -> usize {
    let start = std::time::Instant::now();
    loop {
        let (running, attempts) = store.backfill_state(d);
        if !running {
            return attempts;
        }
        assert!(start.elapsed().as_secs() < 15);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn thumbnail_paths_and_failed_edits_preserve_sentinels() {
    use std::fs;
    for id in [
        "",
        ".",
        "..",
        "../escape",
        "a/b",
        r"a\b",
        "C:foo",
        "a.b",
        &"a".repeat(129),
    ] {
        assert!(!store::valid_artifact_id(id));
    }
    assert!(store::valid_artifact_id(&"A_0-".repeat(32)));
    let (_tmp, store, b, _) = fixture();
    let d = &b.space_dir;
    let root = Path::new(d);
    let a = store
        .file(
            d,
            &Path::new(&b.scratch_dir).join("sample.png"),
            Import::default(),
        )
        .unwrap();
    let thumb = root.join("thumbs").join(format!("{}.jpg", a.id));
    fs::write(&thumb, b"original").unwrap();
    store.fail_next_write(d);
    assert!(store.edit(d, false, vec![], vec![a.id.clone()]).is_err());
    assert_eq!(fs::read(&thumb).unwrap(), b"original");
    assert_eq!(store.board(d).unwrap().artifacts[0].id, a.id);
    let paths = [
        "sentinel.jpg",
        "assets/sentinel.png",
        "escape.jpg",
        "thumbs/unknown.webp",
    ];
    for p in paths {
        fs::write(root.join(p), b"safe").unwrap();
    }
    let ids = ["../sentinel", "../assets/sentinel", "../escape", "unknown"].map(String::from);
    store
        .update(d, |b| {
            for id in &ids[..2] {
                let mut item = a.clone();
                item.id = id.clone();
                b.artifacts.push(item);
            }
            Ok(())
        })
        .unwrap();
    assert!(store.board(d).unwrap().artifacts[1..]
        .iter()
        .all(|a| a.thumb_path.is_none()));
    store.edit(d, false, vec![], ids.to_vec()).unwrap();
    for p in paths {
        assert_eq!(fs::read(root.join(p)).unwrap(), b"safe");
    }
}

#[test]
fn linked_thumbs_directory_is_rejected() {
    use std::fs;
    let (tmp, store, b, _) = fixture();
    let d = &b.space_dir;
    let a = store
        .file(
            d,
            &Path::new(&b.scratch_dir).join("sample.png"),
            Import::default(),
        )
        .unwrap();
    let link = Path::new(d).join("thumbs");
    fs::remove_dir(&link).unwrap();
    let sentinel = tmp.path().join(format!("{}.jpg", a.id));
    fs::write(&sentinel, b"safe").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(tmp.path(), &link).unwrap();
    #[cfg(windows)]
    if std::os::windows::fs::symlink_dir(tmp.path(), &link).is_err() {
        assert!(std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&link)
            .arg(tmp.path())
            .status()
            .unwrap()
            .success());
    }
    assert!(store.open(Path::new(d), None).is_err());
    fs::copy(
        Path::new(&b.scratch_dir).join("sample.png"),
        tmp.path().join("escaped.png"),
    )
    .unwrap();
    assert!(codex::validated_images(d, &["thumbs/escaped.png".into()]).is_err());
    assert!(store.repair_thumbnail(d, &a.id).is_err());
    assert!(store.board(d).unwrap().artifacts[0].thumb_path.is_none());
    store.edit(d, false, vec![], vec![a.id]).unwrap();
    assert_eq!(fs::read(sentinel).unwrap(), b"safe");
    fs::remove_dir(link)
        .or_else(|_| fs::remove_file(Path::new(d).join("thumbs")))
        .unwrap();
}

#[test]
fn command_outputs_are_bounded_and_mcp_images_redacted() {
    let output = |item: Value| {
        let line = json!({"type":"item.completed","item":item}).to_string();
        let AgentEvent::CommandEnd {
            output: Some(s), ..
        } = codex::parse(&line, "r").unwrap()
        else {
            panic!()
        };
        s
    };
    let blob = "YWJj".repeat(100_000);
    let preview = output(
        json!({"type":"mcp_tool_call","id":"x","result":{"content":[{"data":blob,"other":blob,"inlineData":{"value":"private"},"text":"ok"}]}}),
    );
    assert!(preview.contains("ok") && preview.contains("[redacted]"));
    assert!(!preview.contains("YWJj") && !preview.contains("private"));
    assert!(preview.chars().count() <= 4096);
    for item in [
        json!({"type":"command_execution","command":"echo","id":"x","aggregated_output":"\u{1f642}".repeat(5000)}),
        json!({"type":"mcp_tool_call","id":"x","result":"\u{1f642}".repeat(5000)}),
    ] {
        assert_eq!(output(item).chars().count(), 4096);
    }
}

#[test]
fn probe_timeout_reaps_sleeping_child() {
    use std::time::{Duration, Instant};
    #[cfg(windows)]
    let (bin, args) = ("ping.exe", vec!["-n", "10", "127.0.0.1"]);
    #[cfg(unix)]
    let (bin, args) = ("sleep", vec!["10"]);
    let start = Instant::now();
    assert!(codex::run_probe_with_timeout(bin, &args, Duration::from_millis(150)).is_none());
    assert!((Duration::from_millis(150)..Duration::from_secs(3)).contains(&start.elapsed()));
}

#[test]
fn backfill_caches_negative_results_until_asset_changes() {
    let (_tmp, store, b, _) = fixture();
    let d = &b.space_dir;
    let src = Path::new(&b.scratch_dir).join("flat.png");
    image::RgbImage::new(800, 16).save(&src).unwrap();
    let a = store.file(d, &src, Import::default()).unwrap();
    assert!(a.thumb_path.is_none());
    store.open(Path::new(d), None).unwrap();
    assert_eq!(wait_for_backfill(&store, d), 0);
    // A fresh Store sees a legacy asset without any cached outcome.
    let store = Store::new(Arc::new(|_| {}));
    for expected in [1, 1, 2] {
        if expected == 2 {
            image::RgbImage::new(800, 32).save(&a.file_path).unwrap();
        }
        store.open(Path::new(d), None).unwrap();
        assert_eq!(wait_for_backfill(&store, d), expected);
    }
}

#[test]
fn codex_app_server_auth() {
    use settings::codex_live_auth;
    let status = codex_live_auth(&json!({"id":2,"result":{"account":{
        "type":"chatgpt","email":"test@example.org","planType":"team"
    }}}))
    .unwrap();
    assert!(status.logged_in);
    assert_eq!(status.account.as_deref(), Some("test@example.org"));
    assert_eq!(status.plan.as_deref(), Some("team"));
    assert_eq!(status.method.as_deref(), Some("chatgpt"));
    let api = codex_live_auth(&json!({"id":2,"result":{"account":{"type":"apiKey"}}})).unwrap();
    assert_eq!(api.method.as_deref(), Some("api-key"));
    let logged_out =
        codex_live_auth(&json!({"id":2,"result":{"account":null,"requiresOpenaiAuth":true}}))
            .unwrap();
    assert!(!logged_out.logged_in);
    assert_eq!(
        logged_out.detail.as_deref(),
        Some("OAuth 로그인이 필요합니다")
    );
    assert!(codex_live_auth(&json!({"id":2,"error":{"code":-32601}})).is_none());
    assert!(codex_live_auth(&json!({"id":2,"result":{"requiresOpenaiAuth":true}})).is_none());
}

#[test]
fn codex_app_server_limits() {
    use settings::codex_live_usage;
    let usage = codex_live_usage(&json!({"id":3,"result":{"rateLimits":{
        "planType":"team",
        "primary":{"usedPercent":0,"windowDurationMins":300,"resetsAt":0},
        "secondary":{"usedPercent":69.5,"windowDurationMins":10080}
    }}}))
    .unwrap();
    assert_eq!(usage.plan.as_deref(), Some("team"));
    assert_eq!(usage.windows.len(), 2);
    assert_eq!(usage.windows[0].label, "5시간 한도");
    assert_eq!(usage.windows[0].remaining_pct, 100.);
    assert_eq!(
        usage.windows[0].resets_at.as_deref(),
        Some("1970-01-01T00:00:00+00:00")
    );
    assert_eq!(usage.windows[1].label, "주간 한도");
    assert_eq!(usage.windows[1].window_minutes, Some(10080));
    assert_eq!(usage.windows[1].remaining_pct, 30.5);
    let fallback = codex_live_usage(&json!({"id":3,"result":{"rateLimits":{},
        "rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":110,"windowDurationMins":45}}}
    }}))
    .unwrap();
    assert_eq!(fallback.windows[0].label, "45분 한도");
    assert_eq!(fallback.windows[0].remaining_pct, 0.);
    assert!(codex_live_usage(&json!({"id":3,"result":{"rateLimits":{}}})).is_none());
}

#[test]
fn codex_unavailable_cli_uses_isolated_sessions() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = Settings::new(tmp.path().into());
    settings
        .add_account(AgentProvider::Codex, "Backup".into())
        .unwrap();
    let mut cfg = settings.config().unwrap();
    cfg.codex_path = tmp
        .path()
        .join("missing-cli")
        .to_string_lossy()
        .into_owned();
    let account = cfg.accounts.last().unwrap();
    let sessions = Path::new(account.config_dir.as_ref().unwrap()).join("sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let event = json!({"type":"event_msg","payload":{"type":"token_count",
        "rate_limits":{"primary":{"used_percent":25,"window_minutes":300}}}});
    std::fs::write(sessions.join("rollout.jsonl"), event.to_string()).unwrap();
    let usage = settings.account_usage(&cfg, account);
    assert_eq!(usage.windows[0].remaining_pct, 75.);
}

#[test]
fn provider_usage_snapshots() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("2026/12/20");
    std::fs::create_dir_all(&dir).unwrap();
    assert!(settings::codex_usage(tmp.path()).is_none());
    let event = json!({"timestamp":"2026-12-20T00:00:00Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"plan_type":"plus","primary":{"used_percent":12.5,"window_minutes":300,"resets_at":0},"secondary":{"used_percent":110,"window_minutes":10080}}}});
    let mut old = event.clone();
    old["payload"]["rate_limits"]["plan_type"] = json!("old");
    std::fs::write(
        dir.join("rollout.jsonl"),
        format!("{old}\n{event}\n{}", "x".repeat(65450)),
    )
    .unwrap();
    old["timestamp"] = json!("2026-12-20T05:00:00+09:00");
    std::fs::write(dir.join("z-newer-file.jsonl"), old.to_string()).unwrap();
    let mut hidden = event.clone();
    hidden["timestamp"] = json!("2027-01-01T00:00:00Z");
    std::fs::write(
        dir.join("large.jsonl"),
        format!("{hidden}\n{}", "x".repeat(262144)),
    )
    .unwrap();
    let u = settings::codex_usage(tmp.path()).unwrap();
    assert_eq!(u.windows[0].window_minutes, Some(300));
    assert_eq!(u.windows[1].window_minutes, Some(10080));
    assert_eq!(u.plan.as_deref(), Some("plus"));
    assert_eq!(u.updated_at.as_deref(), Some("2026-12-20T00:00:00Z"));
    assert_eq!(u.windows[0].remaining_pct, 87.5);
    assert_eq!(u.windows[0].label, "5시간 한도");
    assert_eq!(
        u.windows[0].resets_at.as_deref(),
        Some("1970-01-01T00:00:00+00:00")
    );
    assert_eq!(u.windows[1].label, "주간 한도");
    assert_eq!(u.windows[1].remaining_pct, 0.);
    let agy = json!({"command":{"data":{"groups":[{"name":"Gemini","buckets":[{"id":"a","window":"5h","remaining_fraction":0.75,"reset_time":"2026-12-21T00:00:00Z"},{"id":"b","window":"weekly","remaining_fraction":1.1}]}]}}});
    let u = settings::parse_agy_usage(&agy.to_string()).unwrap();
    assert_eq!(u.windows[0].window_minutes, Some(300));
    assert_eq!(u.windows[1].window_minutes, Some(10080));
    assert_eq!(u.windows[0].used_pct, 25.);
    assert_eq!(u.windows[0].label, "Gemini · 5h");
    assert_eq!(u.windows[1].label, "Gemini · 주간");
    assert_eq!(u.windows[1].remaining_pct, 100.);
    assert!(settings::parse_agy_usage("{}").is_none());

    // A valid event below sixteen newer 256 KiB files exceeds the 4 MiB scan budget.
    let bounded = tmp.path().join("bounded");
    std::fs::create_dir(&bounded).unwrap();
    std::fs::write(bounded.join("a.jsonl"), event.to_string()).unwrap();
    for n in 0..16 {
        std::fs::File::create(bounded.join(format!("z{n}.jsonl")))
            .unwrap()
            .set_len(256 * 1024)
            .unwrap();
    }
    assert!(settings::codex_usage(&bounded).is_none());
}
#[test]
fn mp4_track_dimensions_and_rotation() {
    fn atom(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&((body.len() + 8) as u32).to_be_bytes()[..], name, body].concat()
    }
    fn track(handler: &[u8; 4], tkhd: &[u8]) -> Vec<u8> {
        let mut hdlr = vec![0; 8];
        hdlr.extend_from_slice(handler);
        atom(
            b"trak",
            &[atom(b"tkhd", tkhd), atom(b"mdia", &atom(b"hdlr", &hdlr))].concat(),
        )
    }
    let file = |tracks: &[u8]| {
        [
            atom(b"ftyp", &[]),
            atom(b"mdat", &[]),
            atom(b"moov", tracks),
        ]
        .concat()
    };
    assert_eq!(store::media(&file(&[])).unwrap(), ("video/mp4", 320, 180));
    let sized = |handler: &[u8; 4], enabled: bool, w: u32, h: u32| {
        let mut header = [0; 84];
        header[3] = u8::from(enabled);
        header[76..80].copy_from_slice(&(w << 16).to_be_bytes());
        header[80..].copy_from_slice(&(h << 16).to_be_bytes());
        track(handler, &header)
    };
    let mixed = [
        sized(b"soun", true, 4096, 4096),
        sized(b"sbtl", true, 4096, 4096),
        sized(b"text", true, 4096, 4096),
        sized(b"vide", false, 3840, 2160),
        sized(b"vide", true, 320, 180),
        sized(b"vide", true, 1080, 1920),
    ]
    .concat();
    assert_eq!(
        store::media(&file(&mixed)).unwrap(),
        ("video/mp4", 1080, 1920)
    );
    for (v, w, h, rotate) in [
        (0, 1080u32, 1080u32, false),
        (1, 1920, 1080, false),
        (0, 1920, 1080, true),
        (1, 720, 1280, false),
    ] {
        let offset = if v == 0 { 76 } else { 88 };
        let mut header = vec![0; offset + 8];
        header[0] = v;
        header[offset..offset + 4].copy_from_slice(&(w << 16).to_be_bytes());
        header[offset + 4..].copy_from_slice(&(h << 16).to_be_bytes());
        if rotate {
            header[offset - 32..offset - 28].copy_from_slice(&65536i32.to_be_bytes());
            header[offset - 24..offset - 20].copy_from_slice(&(-65536i32).to_be_bytes());
        }
        let tracks = [
            atom(b"trak", &atom(b"tkhd", &[0; 84])),
            track(b"vide", &header),
        ]
        .concat();
        let (_, x, y) = store::media(&file(&tracks)).unwrap();
        assert_eq!((x, y), if rotate { (h, w) } else { (w, h) });
        let (cw, ch) = store::card_size(x, y, MediaKind::Video);
        assert!((cw / ch - x as f64 / y as f64).abs() < 1e-10);
    }
}
#[test]
fn resume_context_and_image_calls() {
    let (tmp, store, b, _) = fixture();
    let a = store
        .file(
            &b.space_dir,
            &Path::new(&b.scratch_dir).join("sample.png"),
            Import::default(),
        )
        .unwrap();
    let b = store.board(&b.space_dir).unwrap();
    let s = SelectionSnapshot {
        section_ids: vec![],
        artifact_ids: vec![a.id],
        ..Default::default()
    };
    let settings = Settings::new(tmp.path().into());
    let keys = [codex::attachment_key(&a.file_path).unwrap()]
        .into_iter()
        .collect();
    let ctx = |resume| {
        codex::context(
            &b,
            &s,
            &[],
            &[],
            false,
            false,
            "go",
            &settings,
            resume,
            &keys,
            None,
            None,
            None,
            AgentProvider::Codex,
            &mut Default::default(),
        )
    };
    let (full, images) = ctx(false);
    assert_eq!(images.len(), 1);
    assert!(full.contains("pending") && full.contains("progress"));
    let handoff = "한".repeat(4001);
    let with_handoff = |resume| {
        codex::context(
            &b,
            &s,
            &[],
            &[],
            false,
            false,
            "go",
            &settings,
            resume,
            &keys,
            None,
            Some(&handoff),
            None,
            AgentProvider::Codex,
            &mut Default::default(),
        )
        .0
    };
    assert!(with_handoff(false).ends_with(&format!("Previous conversation handoff (from earlier provider/session in this chat):\n{}\n\nUser request:\ngo","한".repeat(4000))));
    assert_eq!(with_handoff(true), ctx(true).0);
    let (short, images) = ctx(true);
    assert!(
        images.is_empty()
            && short.contains(r#""previouslyAttached":true"#)
            && short.contains(r#""attached":false"#)
    );
    assert!(!short.contains("Selected notes: []"));
    assert!(!short.contains("runId") && !short.contains("Invoke-RestMethod"));
    let modified = std::fs::metadata(&a.file_path).unwrap().modified().unwrap();
    let mut bytes = std::fs::read(&a.file_path).unwrap();
    bytes[10] ^= 1;
    std::fs::write(&a.file_path, bytes).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&a.file_path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_eq!(
        std::fs::metadata(&a.file_path).unwrap().modified().unwrap(),
        modified
    );
    assert_eq!(ctx(true).1.len(), 1);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&a.file_path)
        .unwrap()
        .set_len(8 * 1024 * 1024 + 1)
        .unwrap();
    for provider in [AgentProvider::Claude, AgentProvider::Antigravity] {
        let (msg, images) = codex::context(
            &b,
            &s,
            &[],
            &[],
            false,
            false,
            "go",
            &settings,
            true,
            &Default::default(),
            Some("tools"),
            None,
            None,
            provider,
            &mut Default::default(),
        );
        assert!(images.is_empty() && msg.contains(r#""attached":false"#) && msg.contains("tools"));
    }
    for phase in ["item.started", "item.updated", "item.completed"] {
        for call in [
            json!({"type":"custom_tool_call","name":"view_image","input":{"path":"a.png"}}),
            json!({"type":"tool_call","function":{"name":"image_view","arguments":"{\"path\":\"a.png\"}"}}),
            json!({"type":"imageView","path":"a.png"}),
        ] {
            let event = codex::parse(&json!({"type":phase,"item":call}).to_string(), "r").unwrap();
            let v = serde_json::to_value(event).unwrap();
            assert_eq!(v["command"], "view_image a.png");
            assert_eq!(
                v["kind"],
                if phase == "item.completed" {
                    "command_end"
                } else {
                    "command_start"
                }
            );
        }
    }
}

#[test]
fn thumbnail_sources_are_contained_and_bounded() {
    use std::fs;
    let (tmp, store, b, _) = fixture();
    let d = &b.space_dir;
    let src = Path::new(&b.scratch_dir).join("large.png");
    image::RgbImage::new(1024, 20).save(&src).unwrap();
    let a = store.file(d, &src, Import::default()).unwrap();
    let outside = tmp.path().join("outside");
    fs::rename(&b.assets_dir, &outside).unwrap();
    // Use a new store to avoid a cached negative from import.
    let store = Store::new(Arc::new(|_| {}));
    let reject = || {
        assert!(store.repair_thumbnail(d, &a.id).is_err());
        store.open(Path::new(d), None).unwrap();
        assert_eq!(wait_for_backfill(&store, d), 0);
        assert!(store.board(d).unwrap().artifacts[0].thumb_path.is_none());
    };
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &b.assets_dir).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&b.assets_dir)
        .arg(&outside)
        .status()
        .unwrap()
        .success());
    assert!(store.external_artifact_path(d, &a.id).is_err());
    reject();
    #[cfg(unix)]
    fs::remove_file(&b.assets_dir).unwrap();
    #[cfg(windows)]
    fs::remove_dir(&b.assets_dir).unwrap();
    fs::create_dir(&b.assets_dir).unwrap();
    let target = outside.join(&a.filename);
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &a.file_path).unwrap();
    #[cfg(windows)]
    if let Err(e) = std::os::windows::fs::symlink_file(&target, &a.file_path) {
        assert_eq!(e.raw_os_error(), Some(1314));
        eprintln!("No file symlink privilege, exercising a junction at the file path");
        assert!(std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&a.file_path)
            .arg(&outside)
            .status()
            .unwrap()
            .success());
    }
    assert!(store.external_artifact_path(d, &a.id).is_err());
    reject();
    fs::remove_file(&a.file_path)
        .or_else(|_| fs::remove_dir(&a.file_path))
        .unwrap();
    fs::File::create(&a.file_path)
        .unwrap()
        .set_len(64 * 1024 * 1024 + 1)
        .unwrap();
    reject();
    assert_eq!(fs::read(target).unwrap(), fs::read(src).unwrap());
    // Highly compressible but over the decoder's maximum dimension.
    let wide = image::RgbImage::from_fn(16385, 4, |x, y| {
        image::Rgb([(x * x) as u8, (x * y) as u8, (x >> 4) as u8])
    });
    wide.save(&a.file_path).unwrap();
    assert!(store.repair_thumbnail(d, &a.id).unwrap().is_none());
    assert!(store.board(d).unwrap().artifacts[0].thumb_path.is_none());
}

#[test]
fn nested_image_calls_have_distinct_log_ids() {
    let parse = |path: &str| {
        let item = json!({"type":"tool_call","tool_call":{"function":{"name":"view_image"},"arguments":{"path":path}}});
        let line = json!({"type":"item.updated","item":item});
        let AgentEvent::CommandStart { id, command, .. } =
            codex::parse(&line.to_string(), "r").unwrap()
        else {
            panic!()
        };
        assert_eq!(command, format!("view_image {path}"));
        id
    };
    assert_ne!(parse("assets/ref.png"), parse("assets/other.png"));
    assert_eq!(parse("assets/ref.png"), parse("assets/ref.png"));
}

#[test]
fn list_retains_latest_two_hundred_runs() {
    let (_tmp, _store, b, _) = fixture();
    let dir = Path::new(&b.space_dir).join("runs");
    std::fs::create_dir_all(&dir).unwrap();
    for n in 0..201 {
        let id = format!("{n:03}");
        let log = RunLogEntry {
            run_id: id.clone(),
            started_at: id.clone(),
            ..Default::default()
        };
        std::fs::write(
            dir.join(format!("{id}.json")),
            serde_json::to_vec(&log).unwrap(),
        )
        .unwrap();
    }
    let logs = runs::list(&b.space_dir).unwrap();
    assert_eq!(logs.len(), 200);
    assert_eq!(logs[0].run_id, "200");
    assert_eq!(logs[199].run_id, "001");
}

#[tokio::test]
async fn attachment_cache_only_commits_successful_matching_turns() {
    let (tmp, store, b, _) = fixture();
    let a = store
        .file(
            &b.space_dir,
            &Path::new(&b.scratch_dir).join("sample.png"),
            Import::default(),
        )
        .unwrap();
    let b = store.board(&b.space_dir).unwrap();
    let s = SelectionSnapshot {
        section_ids: vec![],
        artifact_ids: vec![a.id],
        ..Default::default()
    };
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let retry = |thread: &str| {
        let keys = app
            .attached
            .lock()
            .unwrap()
            .get(thread)
            .cloned()
            .unwrap_or_default();
        codex::context(
            &b,
            &s,
            &[],
            &[],
            false,
            false,
            "retry",
            &app.settings,
            true,
            &keys,
            None,
            None,
            None,
            AgentProvider::Codex,
            &mut Default::default(),
        )
        .1
    };
    for id in ["failed", "cancelled", "success", "changed"] {
        let thread = if id == "changed" {
            "unexpected"
        } else {
            "thread"
        };
        let (tx, _rx) = tokio::sync::oneshot::channel();
        app.begin_run(
            RunLogEntry {
                run_id: id.into(),
                thread_id: Some("thread".into()),
                space_dir: b.space_dir.clone(),
                ..Default::default()
            },
            tx,
        )
        .unwrap();
        app.runs.lock().unwrap().get_mut(id).unwrap().pending_images =
            vec![codex::attachment_key(&a.file_path).unwrap()];
        app.emit_event(AgentEvent::Thread {
            account_id: None,
            run_id: id.into(),
            thread_id: thread.into(),
        });
        assert_eq!(retry(thread).len(), 1);
        let finish = || {
            app.emit_event(AgentEvent::Finished {
                account_id: None,
                run_id: id.into(),
                thread_id: Some(thread.into()),
                usage: None,
            })
        };
        match id {
            "failed" => app.emit_event(AgentEvent::Error {
                error_kind: None,
                run_id: id.into(),
                message: "failed".into(),
            }),
            "cancelled" => {
                app.cancel(id);
                finish();
            }
            _ => finish(),
        }
        assert_eq!(retry(thread).is_empty(), id == "success");
    }
}

// Reuse this test binary as a portable stdio child. No shell or external interpreter.
#[test]
fn plugin_stdio_child() {
    use std::io::{BufRead, Write};
    if std::env::var_os("SIETCH_TEST_CHILD").is_none() {
        return;
    }
    let send = |v: Value| {
        println!("\n{v}");
        std::io::stdout().flush().unwrap();
    };
    let mut describe_count = 0;
    let mut held = None;
    for line in std::io::stdin().lock().lines() {
        let q: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let p = &q["params"];
        if Path::new("check-cloud-keys").exists()
            && matches!(
                q["method"].as_str(),
                Some("plugin.describe" | "plugin.generate")
            )
        {
            assert!(p["config"]["googleApiKey"] == "mock-google-secret");
            assert!(p["config"]["openaiApiKey"] == "mock-openai-secret");
            eprintln!("mock credential echo {}", p["config"]["googleApiKey"]);
        }
        let result = match q["method"].as_str().unwrap() {
            "plugin.describe" => {
                assert_eq!(p["hostPlatform"], std::env::consts::OS);
                assert!(Path::new("sietch-plugin.json").exists());
                eprintln!("mock ready");
                if Path::new("block-describe").exists() {
                    std::fs::write("describing", "").unwrap();
                    while Path::new("block-describe").exists() {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                }
                let paths = |count, category: &str| {
                    (0..count).map(|n|json!({
                    "value":format!(r"D:\private-library\collections\{category}\very-long-model-name-version-{n}.safetensors"),
                    "label":format!("Variant {n}"),"hint":format!("Group {}",n%2)
                })).collect::<Vec<_>>()
                };
                let files = paths(6, "base");
                let mut description = json!({"healthy":true,"doctor":[{"name":"mock","ok":true,"detail":"ok"}],
                    "generators":[{"generatorId":"draw","label":"Mock Draw","supportsReferences":true,"supportsMask":true,"paramsSchema":[
                        {"key":"choice","kind":"select","label":"Choice","defaultValue":"0","options":(0..9).map(|n|json!({"value":n.to_string(),"label":format!("Item {n}")})).collect::<Vec<_>>()},
                        {"key":"base","label":"Base","kind":"select","required":true,"defaultValue":files[0]["value"],"options":files},
                        {"key":"styles","label":"Styles","kind":"loras","options":paths(26,"styles")},
                        {"key":"mode","label":"Mode","kind":"select","options":[{"value":"a","label":"A"},{"value":"b","label":"B"}]},
                        {"key":"iterations","label":"Iterations","kind":"number","min":1,"max":100,"step":1,"defaultValue":20},
                        {"key":"long","label":"Long","kind":"select","options":[{"value":"x".repeat(241),"label":"X"}]},
                        {"key":"file","label":"File","kind":"select","options":[{"value":"/a","label":"A"}]}
                    ]},{"generatorId":"offline","label":"Unavailable","available":false}],"actions":[{"id":"echo","label":"Echo","description":"echo","resourceGroup":std::env::var("SIETCH_TEST_GROUP").ok(),"paramsSchema":[{"key":"message","kind":"text","label":"Message"}]}]});
                if let Ok(data) = std::fs::read("action-specs.json") {
                    description["actions"] = serde_json::from_slice(&data).unwrap();
                }
                describe_count += 1;
                description["doctor"][0]["detail"] =
                    json!(format!("{}:{describe_count}", std::process::id()));
                if let Ok(data) = std::fs::read("reference-specs.json") {
                    description["generators"] = serde_json::from_slice(&data).unwrap();
                }
                if Path::new("updated").exists() {
                    description["panels"] = json!([{"id":"second","title":"Updated","entry":"ui/app.html","peerPlugins":["engine2","a-b","engine2"]}]);
                    description["actions"][0]["label"] = json!("Updated");
                }
                description
            }
            "plugin.unload" => {
                std::fs::write("unloaded", "yes").unwrap();
                json!({"unloaded":true})
            }
            "plugin.action" if p["params"]["hook"].is_string() => {
                let payload = &p["params"];
                assert_eq!(p["spaceDir"], payload["spaceDir"]);
                let mut log = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open("events.jsonl")
                    .unwrap();
                writeln!(log, "{}", payload).unwrap();
                match payload["label"].as_str() {
                    Some("cancel") => json!({"cancel":true,"reason":"Rejected"}),
                    Some("slow") => continue,
                    _ => {
                        json!({"label":"  updated  ","annotation":"hook note","metadata":{"extra":1},"stage":"draft","runId":"bad","sourcePath":"bad"})
                    }
                }
            }
            "plugin.action" => match p["params"]["op"].as_str() {
                Some("refresh") => {
                    std::fs::write("updated", "").unwrap();
                    json!({"refreshDescribe":true})
                }
                Some("exit") => std::process::exit(17),
                Some("release") => {
                    let id = held.take().unwrap();
                    send(
                        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":"cancelled"}}),
                    );
                    json!(true)
                }
                Some("hold") => {
                    held = Some(q["id"].clone());
                    continue;
                }
                Some("logs") => {
                    for n in 0..240 {
                        eprintln!("line {n}");
                    }
                    json!(true)
                }
                _ => p.clone(),
            },
            "plugin.cancel" if Path::new("defer-cancel").exists() => {
                std::fs::write("cancel-received", "").unwrap();
                json!({"cancelled":true})
            }
            "plugin.cancel" => {
                if let Some(id) = held.take() {
                    send(
                        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":"cancelled"}}),
                    );
                }
                json!({"cancelled":true})
            }
            "plugin.generate" => {
                if Path::new("check-cloud-keys").exists() {
                    assert_eq!(p["generatorId"], generate::GEMINI);
                    let path = Path::new(p["outputDir"].as_str().unwrap()).join("cloud.png");
                    image::RgbaImage::new(4, 2).save(path).unwrap();
                    send(json!({"jsonrpc":"2.0","id":q["id"],"result":{"path":"cloud.png"}}));
                    continue;
                }
                assert_eq!(p["generatorId"], "draw");
                let dir = Path::new(p["outputDir"].as_str().unwrap());
                assert!(dir.is_dir());
                send(
                    json!({"jsonrpc":"2.0","method":"plugin.progress","params":{"jobId":p["jobId"],"stage":"drawing","percent":42}}),
                );
                if p["params"]["trace"] == true {
                    std::fs::write(dir.join(p["jobId"].as_str().unwrap()), "").unwrap();
                }
                if p["params"]["hold"] == true {
                    held = Some(q["id"].clone());
                    continue;
                }
                if p["params"]["batchCount"] == 3 {
                    for name in ["a.png", "b.png", "c.png"] {
                        image::RgbaImage::new(4, 2).save(dir.join(name)).unwrap();
                    }
                    std::fs::write(dir.join("run.log"), "kept").unwrap();
                    send(
                        json!({"jsonrpc":"2.0","id":q["id"],"result":{"path":"a.png","extraPaths":["b.png","c.png"],"metadata":{"tag":"ok"}}}),
                    );
                    continue;
                }
                if p["params"]["probe"] == true {
                    send(json!({"jsonrpc":"2.0","id":q["id"],"result":{"path":"probe.png"}}));
                    continue;
                }
                if let Some(marker) = p["params"]["invalid"].as_str() {
                    std::fs::create_dir(dir.join("previews")).unwrap();
                    for name in ["run.log", "previews/frame.png", "bad.png"] {
                        std::fs::write(dir.join(name), marker).unwrap();
                    }
                    send(json!({"jsonrpc":"2.0","id":q["id"],"result":{"path":"bad.png"}}));
                    continue;
                }
                let refs = p["references"].as_array().unwrap();
                assert_eq!(refs[0]["mediaKind"], "video");
                assert_eq!(refs[1]["mediaKind"], "image");
                assert_eq!(refs[2]["mediaKind"], "mask");
                assert_eq!(refs[2]["maskForId"], refs[1]["id"]);
                let input = if p["jobId"] == "job" {
                    assert_eq!(refs.len(), 5);
                    assert_eq!(refs[3]["mimeType"], "image/png");
                    assert_eq!(refs[4]["mediaKind"], "image");
                    assert!(refs[3]["path"].as_str().unwrap().ends_with("sample.png"));
                    assert!(refs[4]["path"].as_str().unwrap().ends_with("temporary.png"));
                    &refs[4]
                } else {
                    &refs[1]
                };
                std::fs::copy(input["path"].as_str().unwrap(), dir.join("result.png")).unwrap();
                if p["params"]["bare"] == true {
                    send(
                        json!({"jsonrpc":"2.0","id":q["id"],"result":{"path":"result.png","method":" "}}),
                    );
                    continue;
                }
                json!({"path":"result.png","mediaKind":"image","model":"draw-v2","metadata":{"nested":{"values":[1,true]}},"label":"Result","method":"Mock process","summary":"Done","checkpoint":"weights","loras":[{"name":"style","strength":0.75}],"seed":99,"steps":8,"cfg":3.5,"params":p["params"],"command":"draw"})
            }
            _ => panic!(),
        };
        send(json!({"jsonrpc":"2.0","id":q["id"],"result":result}));
    }
    if std::env::var_os("SIETCH_TEST_HANG").is_some() {
        std::thread::sleep(std::time::Duration::from_secs(15));
    }
}
fn mock_manifest(dir: &Path) -> Value {
    let m = json!({"id":"mock_1-a","version":"1","name":"Mock","protocolVersion":1,"capabilities":["generate"],"platforms":[],"backend":{"type":"stdio-jsonrpc","command":{"default":std::env::current_exe().unwrap()},"args":["--exact","tests::plugin_stdio_child","--nocapture"],"env":{"SIETCH_TEST_CHILD":"1"}}});
    std::fs::write(dir.join("sietch-plugin.json"), m.to_string()).unwrap();
    m
}
const MOCK: &str = "mock_1-a";
#[tokio::test]
async fn plugin_registry_and_lifecycle() {
    use plugins::PluginManager;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let manifest = mock_manifest(dir);
    let path = dir.join("sietch-plugin.json");
    let manager = || PluginManager::new(dir.join("settings"), Arc::new(|_| {}), Arc::new(|_| {}));
    let host = manager();
    for (key, bad) in [
        ("id", json!("")),
        ("id", json!("../bad")),
        ("protocolVersion", json!(3)),
        ("backend", json!({"type":"http","command":"foo"})),
    ] {
        let mut m = manifest.clone();
        m[key] = bad;
        std::fs::write(&path, m.to_string()).unwrap();
        assert!(host.install(dir).await.is_err());
    }
    assert!(host.list().is_empty());
    let mut other = manifest.clone();
    other["platforms"] = json!(["other"]);
    other["backend"]["command"] = json!("missing");
    std::fs::write(&path, other.to_string()).unwrap();
    let info = host.install(dir).await.unwrap();
    assert_eq!(info.status, PluginStatus::Unsupported);
    assert!(!info.supported);
    assert!(host.prompt_summary().is_none());
    mock_manifest(dir);
    let info = host.reload(MOCK).await.unwrap();
    assert_eq!(info.status, PluginStatus::Running, "{:?}", host.logs(MOCK));
    assert!(info.healthy && info.doctor[0].ok);
    let config = json!({"folder":"test"});
    host.update_config(MOCK, config.clone()).await.unwrap();
    assert_eq!(
        host.run_action(MOCK, "echo", json!({}), None)
            .await
            .unwrap()["config"],
        config
    );
    host.set_enabled(MOCK, false).await.unwrap();
    assert!(host.prompt_summary().is_none());
    let fresh = manager();
    fresh.start_all().await;
    let info = &fresh.list()[0];
    assert_eq!(info.status, PluginStatus::Disabled);
    assert_eq!(info.config, config);
    fresh.set_enabled(MOCK, true).await.unwrap();
    fresh.stop_all().await;
    assert_eq!(fresh.list()[0].status, PluginStatus::Stopped);
    fresh.start_all().await;
    assert_eq!(fresh.list()[0].status, PluginStatus::Idle);
    fresh
        .run_action(MOCK, "echo", json!({"op":"logs"}), None)
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while !fresh.logs(MOCK).unwrap().iter().any(|s| s == "line 239") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(fresh.logs(MOCK).unwrap().len(), 200);
    let (a, b) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(
            fresh.run_action(MOCK, "echo", json!({"op":"hold"}), None),
            fresh.run_action(MOCK, "echo", json!({"op":"exit"}), None)
        )
    })
    .await
    .unwrap();
    assert!(a.is_err() && b.is_err());
    assert_eq!(fresh.list()[0].status, PluginStatus::Error);
    fresh.remove(MOCK).await.unwrap();
    assert!(path.exists() && fresh.list().is_empty());
    assert_eq!(
        serde_json::from_slice::<Value>(&std::fs::read(dir.join("settings/plugins.json")).unwrap())
            .unwrap(),
        json!([])
    );
}
#[tokio::test]
async fn plugin_bridge_generation_and_prompt() {
    let (tmp, store, b, _) = fixture();
    mock_manifest(tmp.path());
    let d = &b.space_dir;
    let src = Path::new(&b.scratch_dir).join("sample.png");
    let image = store.file(d, &src, Import::default()).unwrap();
    let mask = store
        .file(
            d,
            &src,
            Import {
                media_kind: Some(MediaKind::Mask),
                mask_for_id: Some(image.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    let video = store
        .commit(
            d,
            "ref.mp4".into(),
            b"\0\0\0\x08ftyp\0\0\0\x08mdat\0\0\0\x08moov".to_vec(),
            Import::default(),
        )
        .unwrap();
    let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let (ptx, mut progress) = tokio::sync::mpsc::unbounded_channel();
    let (changes, mut changed) = tokio::sync::mpsc::unbounded_channel();
    let app = Backend::start_with_callbacks(
        store,
        Settings::new(tmp.path().into()),
        Arc::new(move |e| tx.send(e).unwrap()),
        Arc::new(move |e| changes.send(e).unwrap()),
        Arc::new(move |e| ptx.send(e).unwrap()),
    )
    .await
    .unwrap();
    let s = SelectionSnapshot::default();
    let keys = Default::default();
    let prompt = |resume: bool| {
        let (mut snapshot, summary) = app.tool_context(&b.space_dir, resume.then_some("thread"));
        let msg = codex::context(
            &b,
            &s,
            &[],
            &[],
            false,
            false,
            "go",
            &app.settings,
            resume,
            &keys,
            summary.as_deref(),
            None,
            None,
            AgentProvider::Codex,
            &mut snapshot,
        )
        .0;
        if resume {
            app.announced
                .lock()
                .unwrap()
                .insert("thread".into(), snapshot);
        }
        msg
    };
    assert_eq!(
        prompt(false),
        codex::context(
            &b,
            &s,
            &[],
            &[],
            false,
            false,
            "go",
            &app.settings,
            false,
            &keys,
            None,
            None,
            None,
            AgentProvider::Codex,
            &mut Default::default(),
        )
        .0
    );
    app.plugins.install(tmp.path()).await.unwrap();
    assert_eq!(changed.try_recv().unwrap()[0].status, PluginStatus::Running);
    assert!(prompt(false).contains("Tools: mock_1-a:draw"));
    assert!(prompt(false).contains("mock_1-a.echo"));
    assert!(prompt(true).contains("Tools:"));
    assert!(!prompt(true).contains("Tools:"));
    let (cancel, _rx) = tokio::sync::oneshot::channel();
    app.begin_run(
        RunLogEntry {
            run_id: "run".into(),
            space_dir: d.clone(),
            status: "running".into(),
            ..Default::default()
        },
        cancel,
    )
    .unwrap();
    let c = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .unwrap();
    let url = format!("{}/plugins", app.url);
    assert_eq!(c.get(&url).send().await.unwrap().status(), 401);
    let list = c
        .get(url)
        .bearer_auth(&app.token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(list[0]["generators"][0]["modelId"], "mock_1-a:draw");
    for suffix in ["", "/mock_1-a"] {
        for full in [false, true] {
            let response = c
                .get(format!(
                    "{}/plugins{suffix}{}",
                    app.url,
                    if full { "?full=true" } else { "" }
                ))
                .bearer_auth(&app.token)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 200);
            let data = response.json::<Value>().await.unwrap();
            let item = if suffix.is_empty() { &data[0] } else { &data };
            for key in ["config", "settingsSchema", "path"] {
                assert!(item.get(key).is_none());
            }
            let field = &item["generators"][0]["paramsSchema"][0];
            assert_eq!(field["defaultValue"], "0");
            if full {
                assert_eq!(field["options"].as_array().unwrap().len(), 9);
            } else {
                assert!(field.get("options").is_none());
                assert_eq!(field["optionsCount"], 9);
                assert_eq!(
                    field["optionsPreview"],
                    json!(["Item 0", "Item 1", "Item 2"])
                );
            }
        }
    }
    assert_eq!(
        c.get(format!("{}/plugins/missing", app.url))
            .bearer_auth(&app.token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let post = |route: &str, v: Value| {
        c.post(format!("{}/{route}", app.url))
            .bearer_auth(&app.token)
            .json(&v)
            .send()
    };
    assert!(app.plugins.find_generator("mock_1-a:offline").is_none());
    let unavailable =
        serde_json::from_value(json!({"modelId":"mock_1-a:offline","prompt":"test"})).unwrap();
    let err = app.generate(d, unavailable, false).await.err().unwrap();
    assert!(err.to_string().contains("inactive plugin generator"));
    let echo = post(
        "plugins/mock_1-a/echo",
        json!({"runId":"run","params":{"value":5,"nested":[{"base64":"A".repeat(17000)}]}}),
    )
    .await
    .unwrap()
    .json::<Value>()
    .await
    .unwrap();
    assert!(echo.get("config").is_none());
    assert_eq!(echo["spaceDir"], *d);
    assert_eq!(echo["params"]["value"], 5);
    assert_eq!(
        echo["params"]["nested"][0]["base64"]["encodedLength"],
        17000
    );
    assert!(app
        .plugins
        .prompt_summary_for_space(d)
        .unwrap()
        .starts_with("Tools: mock_1-a.echo (+1 more)"));
    let temporary = Path::new(&b.scratch_dir).join("temporary.png");
    image::RgbImage::new(7, 5).save(&temporary).unwrap();
    let before = app.store.board(d).unwrap().artifacts.len();
    let result=post("generate",json!({"modelId":"mock_1-a:draw","refFiles":["scratch/sample.png","scratch/temporary.png"],"runId":"run","stage":"draft","prompt":"hello","aspectRatio":"3:2","imageSize":"2K","jobId":"job","params":{"foo":1},"parentIds":[video.id,image.id,mask.id]})).await.unwrap();
    let text = result.text().await.unwrap();
    let a: Value = serde_json::from_str(&text).unwrap_or_else(|_| panic!("{text}"));
    assert!(app
        .plugins
        .prompt_summary_for_space(d)
        .unwrap()
        .starts_with("Tools: mock_1-a:draw, mock_1-a.echo"));
    assert_eq!(app.store.board(d).unwrap().artifacts.len(), before + 1);
    assert_eq!(a["parentIds"], json!([video.id, image.id, mask.id]));
    assert_eq!(
        std::fs::read(a["filePath"].as_str().unwrap()).unwrap(),
        std::fs::read(&temporary).unwrap()
    );
    let recipe = &a["recipe"];
    let saved: Value =
        serde_json::from_slice(&std::fs::read(Path::new(d).join("board.json")).unwrap()).unwrap();
    assert!(saved["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == a["id"]
            && item["recipe"]["jobId"] == "job"
            && item["recipe"]["metadata"] == recipe["metadata"]));
    assert_eq!(
        recipe,
        &json!({"jobId":"job","provider":"plugin:mock_1-a","pluginId":MOCK,"model":"draw-v2","metadata":{"nested":{"values":[1,true]}},"checkpoint":"weights","loras":[{"name":"style","strength":0.75}],"seed":99,"steps":8,"cfg":3.5,"params":{"foo":1},"command":"draw","method":"Mock process","summary":"Done","prompt":"hello","aspectRatio":"3:2","imageSize":"2K","createdBy":"agent","stage":"draft","runId":"run"})
    );
    assert!(Path::new(a["filePath"].as_str().unwrap()).is_file());
    let e = progress.try_recv().unwrap();
    assert_eq!(e.plugin_id, MOCK);
    assert_eq!(e.job_id, "job");
    assert_eq!(e.space_dir, *d);
    assert_eq!(e.run_id.as_deref(), Some("run"));
    assert_eq!(e.percent, Some(42.));
    assert!(
        matches!(events.try_recv().unwrap(),AgentEvent::ArtifactPending{pending_id,method,..} if Some(&pending_id)==e.pending_id.as_ref()&&method.as_deref()==Some("Mock Draw"))
    );
    let request = tokio::spawn(post(
        "generate",
        json!({"modelId":"mock_1-a:draw","spaceDir":d,"jobId":"waiting","prompt":"wait","params":{"hold":true}}),
    ));
    let event = tokio::time::timeout(std::time::Duration::from_secs(5), progress.recv())
        .await
        .unwrap()
        .unwrap();
    app.plugins.cancel_job(MOCK, &event.job_id).await.unwrap();
    assert!(request
        .await
        .unwrap()
        .unwrap()
        .text()
        .await
        .unwrap()
        .contains("cancelled"));
    // Neither the agent nor the plugin describes the work, so the host names the method.
    let bare: Value = post(
        "generate",
        json!({"modelId":"mock_1-a:draw","spaceDir":d,"prompt":"plain","params":{"bare":true},"parentIds":[video.id,image.id,mask.id]}),
    )
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(bare["recipe"]["method"], "Mock Draw");
    assert!(bare["recipe"].get("summary").is_none_or(Value::is_null));
    app.runs
        .lock()
        .unwrap()
        .get_mut("run")
        .unwrap()
        .log
        .blind_mode = true;
    for (route, body) in [
        (
            "generate",
            json!({"runId":"run","modelId":"mock_1-a:draw","parentIds":[video.id,image.id,mask.id],"prompt":"secret","params":{"caption":"secret"}}),
        ),
        (
            "commit?runId=run",
            json!({"path":"scratch/sample.png","prompt":"secret","summary":"secret","command":"secret","metadata":{"nested":[{"positive":"secret"}]}}),
        ),
    ] {
        let card = post(route, body)
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        for key in ["filename", "filePath", "label"] {
            assert_eq!(card[key], "", "{route} {key}");
        }
        assert!(card["thumbPath"].is_null());
        for key in ["prompt", "summary", "command"] {
            assert!(card["recipe"][key].is_null());
        }
        assert!(!card.to_string().contains("secret"));
        assert!(app
            .store
            .board(d)
            .unwrap()
            .artifacts
            .iter()
            .any(|a| a.id == card["id"] && !a.file_path.is_empty()));
    }
    app.plugins.stop_all().await;
}

#[tokio::test]
async fn plugin_startup_isolates_failures_and_forces_shutdown() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut m = mock_manifest(dir);
    m["backend"]["env"]["SIETCH_TEST_HANG"] = json!("1");
    std::fs::write(dir.join("sietch-plugin.json"), m.to_string()).unwrap();
    let registry = json!([
    {"id":"missing","path":dir.join("gone"),"enabled":true,"config":{}},
    {"id":MOCK,"path":dir,"enabled":true,"config":{}}
    ]);
    std::fs::write(dir.join("plugins.json"), registry.to_string()).unwrap();
    let host = plugins::PluginManager::new(dir.into(), Arc::new(|_| {}), Arc::new(|_| {}));
    host.start_all().await;
    let list = host.list();
    assert_eq!(list.len(), 2);
    assert!(list
        .iter()
        .any(|p| p.id == "missing" && p.status == PluginStatus::Error && p.error.is_some()));
    assert!(host.find_generator("mock_1-a:draw").is_some());
    tokio::time::timeout(std::time::Duration::from_secs(8), host.stop_all())
        .await
        .unwrap();
    assert!(host
        .logs(MOCK)
        .unwrap()
        .iter()
        .any(|line| line.contains("stopping process tree")));
    assert!(host.find_generator("mock_1-a:draw").is_none());
}

fn test_manager(dir: &Path) -> plugins::PluginManager {
    plugins::PluginManager::new(dir.into(), Arc::new(|_| {}), Arc::new(|_| {}))
}
async fn install_probe(host: &plugins::PluginManager, root: &Path, id: &str, idle: u64) {
    let dir = root.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let mut m = mock_manifest(&dir);
    m["id"] = json!(id);
    m["resourceGroup"] = json!("gpu-vram");
    m["idleTimeoutSecs"] = json!(idle);
    std::fs::write(dir.join("sietch-plugin.json"), m.to_string()).unwrap();
    assert_eq!(
        host.install(&dir).await.unwrap().status,
        PluginStatus::Running
    );
}
#[tokio::test]
async fn diagnose_refreshes_doctor_without_restarting_plugin() {
    let tmp = tempfile::tempdir().unwrap();
    let (tx, changes) = std::sync::mpsc::channel();
    let host = plugins::PluginManager::new(
        tmp.path().into(),
        Arc::new(move |list| {
            let _ = tx.send(list);
        }),
        Arc::new(|_| {}),
    );
    install_probe(&host, tmp.path(), "probe", 0).await;
    let before = host.info("probe").unwrap();
    let pid = before.doctor[0].detail.strip_suffix(":1").unwrap();
    let refreshed = host.diagnose("probe").await.unwrap();
    assert_eq!(refreshed.doctor[0].detail, format!("{pid}:2"));
    assert_eq!(refreshed.reload_seq, before.reload_seq);
    let stored = host.info("probe").unwrap();
    assert_eq!(stored.doctor[0].detail, refreshed.doctor[0].detail);
    assert_eq!(stored.reload_seq, before.reload_seq);
    let broadcast = changes.try_iter().last().unwrap();
    assert_eq!(broadcast[0].doctor[0].detail, refreshed.doctor[0].detail);
    host.stop_all().await;
}

async fn generate_probe(host: &plugins::PluginManager, root: &Path, id: &str) {
    host.generate(
        id,
        "draw",
        plugins::PluginGenerateRequest {
            job_id: "probe".into(),
            prompt: String::new(),
            references: vec![],
            aspect_ratio: None,
            image_size: None,
            params: json!({"probe":true}),
            output_dir: root.into(),
        },
        plugins::ProgressContext {
            space_dir: String::new(),
            run_id: None,
            pending_id: None,
        },
    )
    .await
    .unwrap();
}
#[tokio::test]
async fn plugin_space_pruning_and_promotion() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join("plugin_usage.json"),
        json!({"legacy":{"a":99}}).to_string(),
    )
    .unwrap();
    let host = test_manager(tmp.path());
    for id in ["a", "b", "c", "d"] {
        install_probe(&host, tmp.path(), id, 0).await;
    }
    assert!(host
        .prompt_summary_for_space("one")
        .unwrap()
        .contains("b:draw"));
    assert_eq!(
        host.prompt_summary_for_space("legacy"),
        host.prompt_summary()
    );
    host.record_usage("stale", "removed");
    assert_eq!(
        host.prompt_summary_for_space("stale"),
        host.prompt_summary()
    );
    assert!(host
        .prompt_summary()
        .unwrap()
        .starts_with("Tools: a:draw, b:draw, c:draw, d:draw, a.echo, b.echo (+2 more)"));
    host.record_usage("one", "a:draw");
    let mut frozen = None;
    let summary = host.thread_summary("one", &mut frozen).unwrap();
    assert!(summary.contains("Tools: a:draw (+7 more)"));
    assert!(!summary.contains("b:draw"));
    assert!(host
        .prompt_summary_for_space("two")
        .unwrap()
        .contains("b:draw"));
    for id in ["b", "c", "d"] {
        host.run_action(id, "echo", json!({}), Some("one".into()))
            .await
            .unwrap();
        assert!(host
            .prompt_summary_for_space("one")
            .unwrap()
            .contains(&format!("{id}.echo")));
    }
    assert_eq!(host.thread_summary("one", &mut frozen).unwrap(), summary);
    assert!(host
        .prompt_summary_for_space("one")
        .unwrap()
        .starts_with("Tools: d.echo, c.echo, b.echo (+5 more)"));
    host.stop_all().await;
    let fresh = test_manager(tmp.path());
    fresh.start_all().await;
    assert!(fresh
        .prompt_summary_for_space("one")
        .unwrap()
        .contains("(+5 more)"));
    fresh.stop_all().await;
}
#[tokio::test]
async fn plugin_resource_handoff() {
    let tmp = tempfile::tempdir().unwrap();
    let host = test_manager(tmp.path());
    for id in ["a", "b"] {
        install_probe(&host, tmp.path(), id, 0).await;
    }
    let marker = tmp.path().join("a/unloaded");
    generate_probe(&host, tmp.path(), "a").await;
    generate_probe(&host, tmp.path(), "a").await;
    assert!(!marker.exists());
    generate_probe(&host, tmp.path(), "b").await;
    assert!(marker.exists());
    host.stop_all().await;
}
#[tokio::test]
async fn plugin_idle_wakes_for_actions_and_generation() {
    use std::time::Duration;
    let tmp = tempfile::tempdir().unwrap();
    let host = test_manager(tmp.path());
    install_probe(&host, tmp.path(), "a", 1).await;
    let settings = Settings::new(tmp.path().into());
    let mut snapshot = codex::Announcement::default();
    let mut turn = |resume| {
        codex::context(
            &Default::default(),
            &Default::default(),
            &[],
            &[],
            false,
            false,
            "go",
            &settings,
            resume,
            &Default::default(),
            host.prompt_summary().as_deref(),
            None,
            None,
            AgentProvider::Codex,
            &mut snapshot,
        )
        .0
    };
    assert!(turn(false).contains("a.echo"));
    for action in [true, false] {
        tokio::time::timeout(Duration::from_secs(6), async {
            while host.list()[0].status != PluginStatus::Idle {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap();
        assert!(tmp.path().join("a/unloaded").exists());
        assert!(host.find_generator("a:draw").is_some());
        assert!(host.prompt_summary().unwrap().contains("a.echo"));
        assert!(host.list()[0].healthy && !host.list()[0].doctor.is_empty());
        if action {
            host.run_action("a", "echo", json!({}), None).await.unwrap();
        } else {
            generate_probe(&host, tmp.path(), "a").await;
        }
        assert_eq!(host.list()[0].status, PluginStatus::Running);
        assert_eq!(turn(true), "go");
    }
    host.stop_all().await;
}

#[test]
fn plugin_job_cleanup_preserves_logs_and_external_files() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let jobs = tmp.path().canonicalize().unwrap();
    let dir = jobs.join("job");
    let previews = dir.join("previews");
    fs::create_dir_all(&previews).unwrap();
    fs::write(previews.join("frame.png"), b"preview").unwrap();
    let media = dir.join("result.mp4");
    fs::write(&media, b"duplicate").unwrap();
    let log = dir.join("run.log");
    fs::write(&log, b"diagnostics").unwrap();
    generate::cleanup_plugin_job(&jobs, &dir, std::slice::from_ref(&media));
    assert!(!media.exists() && !previews.exists());
    assert_eq!(fs::read(&log).unwrap(), b"diagnostics");
    generate::cleanup_plugin_job(&jobs, &dir, std::slice::from_ref(&log));
    fs::remove_file(log).unwrap();
    let outside = jobs.join("original.mp4");
    fs::write(&outside, b"original").unwrap();
    generate::cleanup_plugin_job(&jobs, &dir, &[dir.join("../original.mp4")]);
    assert!(outside.exists());
    assert!(!dir.exists());
}

#[tokio::test]
async fn reused_plugin_job_id_retains_failed_import_diagnostics() {
    use std::fs;
    let (tmp, store, board, _) = fixture();
    mock_manifest(tmp.path());
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    app.plugins.install(tmp.path()).await.unwrap();
    for marker in ["first", "second"] {
        let req = serde_json::from_value(json!({"modelId":"mock_1-a:draw","jobId":"repeat","prompt":"test","params":{"invalid":marker}})).unwrap();
        assert!(app.generate(&board.space_dir, req, false).await.is_err());
    }
    assert!(!tmp.path().join("plugin_usage.json").exists());
    app.plugins.stop_all().await;
    let jobs = Path::new(&board.scratch_dir).join(".plugin-jobs");
    let mut markers = Vec::new();
    for entry in fs::read_dir(jobs).unwrap() {
        let dir = entry.unwrap().path();
        assert_ne!(dir.file_name().unwrap(), "repeat");
        let log = fs::read_to_string(dir.join("run.log")).unwrap();
        for name in ["bad.png", "previews/frame.png"] {
            assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), log);
        }
        markers.push(log);
    }
    markers.sort();
    assert_eq!(markers, ["first", "second"]);
}

#[test]
fn redirected_plugin_job_paths_are_rejected() {
    use std::fs;
    for component in ["scratch", ".plugin-jobs", "execution", "previews"] {
        let (tmp, _, board, _) = fixture();
        let scratch = Path::new(&board.scratch_dir);
        let (jobs, dir) = generate::allocate_plugin_job(scratch).unwrap();
        let previews = dir.join("previews");
        fs::create_dir(&previews).unwrap();
        let media = previews.join("result.png");
        fs::write(&media, b"original").unwrap();
        let link = match component {
            "scratch" => scratch,
            ".plugin-jobs" => &jobs,
            "execution" => &dir,
            _ => &previews,
        };
        let outside = tmp.path().join("outside");
        fs::rename(link, &outside).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, link).unwrap();
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(&outside)
            .status()
            .unwrap()
            .success());
        if matches!(component, "scratch" | ".plugin-jobs") {
            assert!(generate::allocate_plugin_job(scratch).is_err());
        }
        generate::cleanup_plugin_job(&jobs, &dir, std::slice::from_ref(&media));
        assert_eq!(fs::read(media).unwrap(), b"original");
    }
}

#[tokio::test]
async fn plugin_tool_discovery() {
    let (tmp, store, b, _) = fixture();
    let dir = tmp.path().join("private-install-sentinel");
    std::fs::create_dir(&dir).unwrap();
    mock_manifest(&dir);
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let get = |route: &str| {
        client
            .get(format!("{}/{}", app.url, route))
            .bearer_auth(&app.token)
            .send()
    };
    assert_eq!(get("tools").await.unwrap().text().await.unwrap(), "[]");
    app.plugins.install(&dir).await.unwrap();
    assert_eq!(get("tools/mock_1-a:offline").await.unwrap().status(), 404);
    assert!(!app.plugins.prompt_summary().unwrap().contains("offline"));
    let thread = "existing".to_string();
    let before = app.tool_context(&b.space_dir, Some(&thread)).1;
    app.plugins
        .update_config(MOCK, json!({"key":"secret-sentinel"}))
        .await
        .unwrap();
    assert_eq!(before, app.tool_context(&b.space_dir, Some(&thread)).1);
    let info = &app.plugins.list()[0];
    assert!(info.path.contains("private-install-sentinel"));
    assert_eq!(info.config["key"], "secret-sentinel");
    for route in [
        "plugins",
        "plugins?full=true",
        "plugins/mock_1-a",
        "plugins/mock_1-a?full=true",
        "tools",
        "tools/mock_1-a:draw",
        "tools/mock_1-a.echo",
    ] {
        let response = get(route).await.unwrap();
        assert_eq!(response.status(), 200);
        let body = response.text().await.unwrap();
        for private in [
            "\"doctor\"",
            "private-install-sentinel",
            "secret-sentinel",
            "\"settingsSchema\"",
            "\"config\"",
            "\"path\"",
        ] {
            assert!(!body.contains(private), "{route}: {private}");
        }
        let v: Value = serde_json::from_str(&body).unwrap();
        match route {
            "tools" => {
                assert_eq!(v.as_array().unwrap().len(), 2);
                assert_eq!(v[0]["id"], "mock_1-a:draw");
                assert_eq!(v[1]["endpoint"], "/plugins/mock_1-a/echo");
                assert_eq!(v[1]["readOnly"], false);
                assert_eq!(v[1]["touchesMedia"], true);
                assert!(!body.contains("label") && !body.contains("params"));
            }
            "tools/mock_1-a:draw" => {
                println!("generator contract: {} bytes", body.len());
                assert!(body.len() < 1200 && !body.contains('\\') && !body.contains("/a"));
                assert_eq!(v["endpoint"], "/generate");
                let params = &v["params"];
                assert_eq!(params["mode"], json!({"type":"select","enum":["a","b"]}));
                for (key, count) in [("base", 6), ("styles", 26), ("long", 1), ("file", 1)] {
                    assert_eq!(params[key]["catalog"], true);
                    assert_eq!(params[key]["optionsCount"], count);
                    assert!(params[key].get("enum").is_none());
                }
            }
            "tools/mock_1-a.echo" => assert_eq!(v["params"]["message"]["type"], "text"),
            _ => {}
        }
    }
    for (query, limit, total) in [
        ("", 20, 26),
        ("?q=gRoUp%201&limit=0", 1, 13),
        ("?q=VARIANT&limit=201", 200, 26),
        ("?q=VERSION-4.", 20, 1),
    ] {
        let page = get(&format!("tools/mock_1-a:draw/options/styles{query}"))
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(page["limit"], limit);
        assert_eq!(page["total"], total);
        assert_eq!(page["returned"], total.min(limit));
        assert_eq!(page["truncated"], total > limit);
    }
    for route in [
        "tools/missing",
        "tools/missing/options/base",
        "tools/mock_1-a:draw/options/missing",
    ] {
        assert_eq!(get(route).await.unwrap().status(), 404);
    }
    assert!(app
        .plugins
        .run_action(MOCK, "echo", json!({"op":"exit"}), Some(b.space_dir))
        .await
        .is_err());
    assert!(!tmp.path().join("plugin_usage.json").exists());
    app.plugins.stop_all().await;
    assert_eq!(get("tools/mock_1-a:draw").await.unwrap().status(), 404);
    assert_eq!(get("tools").await.unwrap().text().await.unwrap(), "[]");
}

async fn wait_for_probe(condition: impl Fn() -> bool) {
    use std::time::Duration;
    tokio::time::timeout(Duration::from_secs(5), async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("probe timed out");
}

fn start_probe(
    host: &plugins::PluginManager,
    root: &Path,
    key: &'static str,
    hold: bool,
) -> tokio::task::JoinHandle<anyhow::Result<()>> {
    let host = host.clone();
    let output_dir = root.to_owned();
    tokio::spawn(async move {
        host.generate(
            "a",
            "draw",
            plugins::PluginGenerateRequest {
                job_id: key.into(),
                prompt: String::new(),
                references: vec![],
                aspect_ratio: None,
                image_size: None,
                params: json!({"hold":hold,"probe":true,"trace":true}),
                output_dir,
            },
            plugins::ProgressContext {
                space_dir: String::new(),
                run_id: Some("linked".into()),
                pending_id: None,
            },
        )
        .await
        .map(|_| ())
    })
}

#[tokio::test]
async fn dropped_generation_holds_group_until_worker_exits() {
    use std::time::Duration;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let host = test_manager(root);
    install_probe(&host, root, "a", 0).await;
    std::fs::write(root.join("a/defer-cancel"), "").unwrap();
    let first = start_probe(&host, root, "first", true);
    wait_for_probe(|| root.join("first").exists()).await;
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    wait_for_probe(|| root.join("a/cancel-received").exists()).await;
    let second = start_probe(&host, root, "second", false);
    wait_for_probe(|| host.has_job_in_state("a", "second", "queued")).await;
    assert!(!root.join("second").exists());
    tokio::time::timeout(
        Duration::from_secs(3),
        host.run_action("a", "echo", json!({"op":"release"}), None),
    )
    .await
    .unwrap()
    .unwrap();
    tokio::time::timeout(Duration::from_secs(3), second)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(root.join("second").exists());
    host.stop_all().await;
}

#[tokio::test]
async fn cancel_queued_generation_without_dispatch() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let host = test_manager(root);
    install_probe(&host, root, "a", 0).await;
    let first = start_probe(&host, root, "first", true);
    wait_for_probe(|| root.join("first").exists()).await;
    let second = start_probe(&host, root, "second", false);
    wait_for_probe(|| host.has_job_in_state("a", "second", "queued")).await;
    assert!(host.cancel_job("a", "second").await.unwrap());
    assert_probe_cancelled(second).await;
    assert!(!first.is_finished());
    assert!(host.cancel_job("a", "first").await.unwrap());
    assert_probe_cancelled(first).await;
    assert!(!root.join("second").exists());
    host.stop_all().await;
}

async fn assert_probe_cancelled(task: tokio::task::JoinHandle<anyhow::Result<()>>) {
    let error = tokio::time::timeout(std::time::Duration::from_secs(3), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(error.to_string().contains("cancelled"), "{error}");
}

#[tokio::test]
async fn backend_cancel_reaches_running_and_queued_generations() {
    let (tmp, store, _, _) = fixture();
    let root = tmp.path();
    let app = Backend::start(store, Settings::new(root.into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let host = &app.plugins;
    install_probe(host, root, "a", 0).await;
    let first = start_probe(host, root, "first", true);
    wait_for_probe(|| root.join("first").exists()).await;
    let second = start_probe(host, root, "second", false);
    wait_for_probe(|| host.has_job_in_state("a", "second", "queued")).await;
    app.cancel("linked");
    assert_probe_cancelled(first).await;
    assert_probe_cancelled(second).await;
    assert!(!root.join("second").exists());
    host.stop_all().await;
}

#[tokio::test]
async fn blocked_reload_does_not_block_other_plugin_action() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let host = test_manager(root);
    for id in ["a", "b"] {
        install_probe(&host, root, id, 0).await;
    }
    let block = root.join("a/block-describe");
    std::fs::write(&block, "").unwrap();
    let manager = host.clone();
    let reload = tokio::spawn(async move { manager.reload("a").await });
    wait_for_probe(|| root.join("a/describing").exists()).await;
    let starting = start_probe(&host, root, "starting", false);
    wait_for_probe(|| host.has_job_in_state("a", "starting", "starting")).await;
    assert!(host.cancel_job("a", "starting").await.unwrap());
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        host.run_action("b", "echo", json!({}), None),
    )
    .await;
    std::fs::remove_file(block).unwrap();
    result.unwrap().unwrap();
    assert_eq!(reload.await.unwrap().unwrap().status, PluginStatus::Running);
    assert_probe_cancelled(starting).await;
    assert!(!root.join("starting").exists());
    host.stop_all().await;
}

#[tokio::test]
async fn action_joins_generation_group_when_declared() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let host = test_manager(root);
    install_probe(&host, root, "a", 0).await;
    let mut manifest = mock_manifest(root);
    manifest["id"] = json!("b");
    manifest["backend"]["env"]["SIETCH_TEST_GROUP"] = json!("gpu-vram");
    std::fs::write(root.join("sietch-plugin.json"), manifest.to_string()).unwrap();
    host.install(root).await.unwrap();
    let first = start_probe(&host, root, "first", true);
    wait_for_probe(|| root.join("first").exists()).await;
    let mut action = Box::pin(host.run_action("b", "echo", json!({}), None));
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(150), &mut action)
            .await
            .is_err()
    );
    assert!(host.cancel_job("a", "first").await.unwrap());
    assert_probe_cancelled(first).await;
    action.await.unwrap();
    assert!(root.join("a/unloaded").exists());
    host.stop_all().await;
}

#[tokio::test]
async fn plugin_reference_limits_before_dispatch() {
    let (tmp, store, b, _) = fixture();
    mock_manifest(tmp.path());
    let specs = json!([
        {"generatorId":"single","label":"Single","supportsReferences":true,"acceptedReferenceKinds":["image"],"maxReferences":1},
        {"generatorId":"none","label":"None","supportsReferences":false},
        {"generatorId":"legacy","label":"Legacy","supportsReferences":true}
    ]);
    std::fs::write(tmp.path().join("reference-specs.json"), specs.to_string()).unwrap();
    let d = &b.space_dir;
    let src = Path::new(&b.scratch_dir).join("sample.png");
    let image = store.file(d, &src, Import::default()).unwrap();
    let mask = store
        .file(
            d,
            &src,
            Import {
                media_kind: Some(MediaKind::Mask),
                mask_for_id: Some(image.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    let video = store
        .commit(
            d,
            "ref.mp4".into(),
            b"\0\0\0\x08ftyp\0\0\0\x08mdat\0\0\0\x08moov".to_vec(),
            Import::default(),
        )
        .unwrap();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    app.plugins.install(tmp.path()).await.unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    for route in ["tools", "tools/mock_1-a:single"] {
        let result: Value = client
            .get(format!("{}/{route}", app.url))
            .bearer_auth(&app.token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let spec = if route == "tools" {
            &result[0]
        } else {
            &result
        };
        assert_eq!(spec["acceptedReferenceKinds"], json!(["image"]));
        assert_eq!(spec["maxReferences"], 1);
    }
    for (generator, parents, message) in [
        ("none", json!([]), "does not accept reference inputs"),
        ("single", json!([image.id]), "Too many references"),
    ] {
        let req = serde_json::from_value(json!({"modelId":format!("{MOCK}:{generator}"),"prompt":"test","parentIds":parents,"refFiles":["scratch/sample.png"]})).unwrap();
        assert!(app
            .generate(d, req, false)
            .await
            .err()
            .unwrap()
            .to_string()
            .contains(message));
    }
    for (generator, parents, message) in [
        (
            "none",
            json!([image.id]),
            "Generator does not accept reference inputs",
        ),
        (
            "single",
            json!([video.id]),
            "Generator does not accept reference kind: video",
        ),
        (
            "single",
            json!([image.id, image.id]),
            "Too many references for generator",
        ),
        (
            "legacy",
            json!([mask.id]),
            "Generator does not accept reference kind: mask",
        ),
    ] {
        let req = serde_json::from_value(
            json!({"modelId":format!("{MOCK}:{generator}"),"prompt":"test","parentIds":parents}),
        )
        .unwrap();
        let error = app.generate(d, req, false).await.err().unwrap();
        assert_eq!(error.to_string(), message);
    }
    app.plugins.remove(MOCK).await.unwrap();
}

#[tokio::test]
async fn local_only_persists_and_blocks_external_requests() {
    let (tmp, store, b, _) = fixture();
    let d = &b.space_dir;
    assert!(!b.local_only);
    store.set_local_only(d, true).unwrap();
    assert!(store.open(Path::new(d), None).unwrap().local_only);
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    assert_eq!(
        title::generate(
            &app,
            d,
            AgentProvider::Claude,
            "@image1 /paint  hello   https://example.com world!",
            None
        )
        .await
        .unwrap(),
        "hello world"
    );
    app.settings
        .update(SettingsUpdate {
            harness: Some(settings::HarnessUpdate {
                auto_ai_title: Some(true),
                ..Default::default()
            }),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        title::generate(&app, d, AgentProvider::Claude, "hello", None)
            .await
            .unwrap_err()
            .to_string(),
        "로컬 전용 Space에서는 자동 제목 생성을 사용할 수 없습니다"
    );
    assert_eq!(
        app.generate(d, Generate::default(), false)
            .await
            .err()
            .unwrap()
            .to_string(),
        "Cloud models are unavailable in local-only Spaces."
    );
    assert_eq!(
        app.run(
            d.clone(),
            "test".into(),
            None,
            Default::default(),
            Default::default()
        )
        .unwrap_err()
        .to_string(),
        "External agents are unavailable in local-only Spaces."
    );
    assert!(!app.store.set_local_only(d, false).unwrap().local_only);
}

#[tokio::test]
async fn plugin_batch_import_and_cleanup() {
    let (tmp, store, b, _) = fixture();
    mock_manifest(tmp.path());
    let d = &b.space_dir;
    store.set_local_only(d, true).unwrap();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    app.plugins.install(tmp.path()).await.unwrap();
    let req = serde_json::from_value(
        json!({"modelId":"mock_1-a:draw","prompt":"test","params":{"batchCount":3}}),
    )
    .unwrap();
    let first = app.generate(d, req, false).await.unwrap();
    app.plugins.stop_all().await;
    let arts = app.store.board(d).unwrap().artifacts;
    assert_eq!(arts.len(), 3);
    assert_eq!(arts[0].id, first.id);
    for (i, a) in arts.iter().enumerate() {
        assert_eq!(a.y, first.y);
        if i > 0 {
            assert_eq!(a.x, arts[i - 1].x + arts[i - 1].w + 24.);
        }
        assert_eq!(
            a.recipe.as_ref().unwrap().metadata,
            Some(json!({"tag":"ok","batchIndex":i,"batchCount":3}))
        );
        assert!(Path::new(&a.file_path).is_file());
    }
    let dir = std::fs::read_dir(Path::new(&b.scratch_dir).join(".plugin-jobs"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    assert!(dir.join("run.log").is_file());
}

#[tokio::test]
async fn panel_assets_and_live_description() {
    use std::fs;
    let (tmp, store, _, _) = fixture();
    let dir = tmp.path();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let app = Backend::start_with_callbacks(
        store,
        Settings::new(dir.join("settings")),
        Arc::new(|_| {}),
        Arc::new(move |v| sink.lock().unwrap().push(v)),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    let mut manifest = mock_manifest(dir);
    let path = dir.join("sietch-plugin.json");
    for entry in ["../outside", "/root", "C:/bad", r"ui\bad", "ui/../bad"] {
        manifest["panels"] = json!([{"id":"view","title":"View","entry":entry}]);
        fs::write(&path, manifest.to_string()).unwrap();
        assert!(app.plugins.install(dir).await.is_err());
    }
    manifest["panels"] = json!([{"id":"view","title":"View","entry":"ui/app.html","minWidth":401}]);
    for invalid in ["", "../x", "a b", "a:b"] {
        manifest["panels"][0]["peerPlugins"] = json!([invalid]);
        fs::write(&path, manifest.to_string()).unwrap();
        let error = app.plugins.install(dir).await.unwrap_err();
        assert!(error.to_string().contains("Invalid peer plugin ID"));
    }
    manifest["panels"][0]["peerPlugins"] = json!(["b_2", "a-b", "b_2"]);
    fs::write(&path, manifest.to_string()).unwrap();
    let ui = dir.join("ui");
    fs::create_dir(&ui).unwrap();
    fs::write(ui.join("app.html"), "hello").unwrap();
    let info = app.plugins.install(dir).await.unwrap();
    assert_eq!(json!(info.panels[0])["peerPlugins"], json!(["b_2", "a-b"]));
    let mut empty = info.panels[0].clone();
    empty.peer_plugins.clear();
    assert!(json!(empty).get("peerPlugins").is_none());
    assert_eq!(info.panels[0].min_width, Some(401));
    assert_eq!(info.panels[0].id, format!("plugin:{MOCK}:view"));
    let url = app.panel_url(MOCK, "view").unwrap();
    assert!(!url.contains(&app.token));
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let response = client.get(&url).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert!(response.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .contains("connect-src 'self' data: blob:"));
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(response.text().await.unwrap(), "hello");
    let outside = dir.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret"), "hidden").unwrap();
    let link = ui.join("escape");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&link)
        .arg(&outside)
        .output()
        .unwrap()
        .status
        .success());
    for bad in [
        format!("{}/plugin-ui/bad/{MOCK}/view/app.html", app.url),
        url.replace("app.html", "..%2Foutside%2Fsecret"),
        url.replace("app.html", "escape/secret"),
    ] {
        assert_eq!(client.get(bad).send().await.unwrap().status(), 404);
    }
    let before = app.plugins.discovery();
    events.lock().unwrap().clear();
    app.plugins
        .run_action(MOCK, "echo", json!({"op":"refresh"}), None)
        .await
        .unwrap();
    let updated = app.plugins.info(MOCK).unwrap();
    assert_eq!(updated.panels[0].panel_id, "second");
    assert_eq!(
        json!(updated.panels[0])["peerPlugins"],
        json!(["engine2", "a-b"])
    );
    assert_eq!(
        events.lock().unwrap().last().unwrap()[0].actions[0].label,
        "Updated"
    );
    assert!(!Arc::ptr_eq(&before, &app.plugins.discovery()));
    assert!(app.panel_url(MOCK, "view").is_err());
    app.plugins.stop_all().await;
}
#[tokio::test]
async fn commit_promotes_and_inherits() {
    let (tmp, store, b, _) = fixture();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let post = |body: Value| {
        client
            .post(format!("{}/commit", app.url))
            .bearer_auth(&app.token)
            .json(&body)
            .send()
    };
    let draft:Value=post(json!({"path":"scratch/sample.png","stage":"draft","pluginId":"source","model":"m","checkpoint":"weights","seed":0,"steps":10,"cfg":2.5,"metadata":{"frames":20},"loras":[{"name":"style","strength":1}],"params":{"mode":"one"},"prompt":"test","jobId":"job"})).await.unwrap().error_for_status().unwrap().json().await.unwrap();
    let body = json!({"path":"scratch/sample.png","stage":"final","parentIds":[draft["id"]],"method":"edit","label":"Result","summary":"Done"});
    let promoted: Value = post(body.clone())
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(promoted["id"], draft["id"]);
    assert_eq!(promoted["recipe"]["stage"], "final");
    assert_eq!(promoted["label"], "Result");
    assert_eq!(app.store.board(&b.space_dir).unwrap().artifacts.len(), 1);
    image::RgbaImage::new(8, 4)
        .save(Path::new(&b.scratch_dir).join("sample.png"))
        .unwrap();
    let derived: Value = post(body)
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_ne!(derived["id"], draft["id"]);
    for key in [
        "model",
        "pluginId",
        "checkpoint",
        "seed",
        "steps",
        "cfg",
        "metadata",
        "params",
        "loras",
        "prompt",
        "jobId",
    ] {
        assert!(!draft["recipe"][key].is_null(), "{key}");
        for item in [&promoted, &derived] {
            assert_eq!(item["recipe"][key], draft["recipe"][key], "{key}");
        }
    }
}

#[tokio::test]
async fn guide_handshake_and_gpu_events() {
    let (tmp, store, b, _) = fixture();
    mock_manifest(tmp.path());
    let default = json!({"id":"default","revision":"d1","summary":"common","content":"base"});
    let recipe = json!({"id":"special","revision":"r2","summary":"specific","content":"recipe instructions"});
    std::fs::write(tmp.path().join("reference-specs.json"),json!([{"generatorId":"draw","label":"Draw","resourceGroup":"gpu-vram","promptGuide":default,"promptGuides":{"special":recipe},"paramsSchema":[{"key":"recipe","label":"Recipe","kind":"select","options":[{"label":"A","value":"alias","guideId":"special"}]}]}]).to_string()).unwrap();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    *app.plugins.gpu.lock().unwrap() = Some(Arc::new(move |e| sink.lock().unwrap().push(e)));
    let info = app.plugins.install(tmp.path()).await.unwrap();
    assert!(info.healthy, "{:?}", info.error);
    let client = reqwest::Client::new();
    let model = format!("{MOCK}:draw");
    let get = |path: &str| {
        client
            .get(format!("{}/tools{path}", app.url))
            .bearer_auth(&app.token)
            .send()
    };
    assert_eq!(
        get("").await.unwrap().json::<Value>().await.unwrap()[0]["hasPromptGuide"],
        true
    );
    let contract = get(&format!("/{model}"))
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(contract["promptGuide"], default);
    assert_eq!(contract["promptGuideKeys"]["special"], "specific");
    for key in ["alias", "special", "other"] {
        let g = get(&format!("/{model}/guide?key={key}"))
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(
            g["guide"],
            if key == "other" { &default } else { &recipe }.clone()
        );
    }
    app.store
        .section(
            &b.space_dir,
            Move {
                id: "results".into(),
                x: 2000.,
                y: 1000.,
                ..Default::default()
            },
            "Results".into(),
            None,
        )
        .unwrap();
    let request = |rev: &str| {
        client.post(format!("{}/generate",app.url)).bearer_auth(&app.token).json(&json!({"spaceDir":b.space_dir,"modelId":model,"guideRev":rev,"sectionId":"results","prompt":"sky","params":{"recipe":"alias","batchCount":3}})).send()
    };
    let first = request("stale").await.unwrap();
    assert_eq!(first.status(), 409);
    assert_eq!(
        first.json::<Value>().await.unwrap(),
        json!({"error":"prompt_guide_required","guideRev":"r2","guide":recipe})
    );
    assert!(events.lock().unwrap().is_empty());
    let response = request("r2").await.unwrap();
    assert_eq!(response.status(), 200, "{}", response.text().await.unwrap());
    let board = app.store.board(&b.space_dir).unwrap();
    let frame = &board.sections[0];
    assert!(!board.artifacts.is_empty());
    for card in board.artifacts {
        assert!(card.x >= frame.x + 32. && card.y >= frame.y + 32.);
        assert!(
            card.x + card.w <= frame.x + frame.w - 32.
                && card.y + card.h <= frame.y + frame.h - 32.
        );
    }
    assert_eq!(
        events
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.busy)
            .collect::<Vec<_>>(),
        [true, false]
    );
    app.plugins.stop_all().await;
}
#[tokio::test]
async fn panel_documents_and_storage() {
    let (tmp, store, b, _) = fixture();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let space = &b.space_dir;
    for scope in [None, Some("global")] {
        app.panel_storage(space, MOCK, scope, Some(("k".into(), json!({"nested":1}))))
            .unwrap();
        assert_eq!(
            app.panel_storage(space, MOCK, scope, None).unwrap()["k"]["nested"],
            1
        );
        assert!(app
            .panel_storage(space, "other", scope, None)
            .unwrap()
            .is_empty());
        assert!(app
            .panel_storage(space, MOCK, scope, Some(("k".into(), Value::Null)))
            .unwrap()
            .is_empty());
    }
    assert!(app.panel_storage(space, "../bad", None, None).is_err());
    assert!(app
        .write_plugin_doc(space, MOCK, "../bad", "", None)
        .is_err());
    assert!(app
        .read_plugin_doc(space, MOCK, "new.txt")
        .unwrap()
        .is_none());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    app.panels
        .changed
        .set(Arc::new(move |e| {
            let _ = tx.send(e);
        }))
        .ok()
        .unwrap();
    app.watch_space_docs(space).unwrap();
    let client = reqwest::Client::new();
    let url = format!("{}/docs/{MOCK}/src/a.frag", app.url);
    let put = |rev: Option<&str>| {
        client
            .put(&url)
            .bearer_auth(&app.token)
            .json(&json!({"spaceDir":space,"expectedRevision":rev,"content":"one"}))
            .send()
    };
    let doc = put(None)
        .await
        .unwrap()
        .json::<PluginDocSnapshot>()
        .await
        .unwrap();
    assert_eq!(doc.revision.len(), 16);
    assert_eq!(put(Some("wrong")).await.unwrap().status(), 409);
    assert_eq!(app.list_plugin_docs(space, MOCK).unwrap(), ["src/a.frag"]);
    for text in ["one", "two"] {
        if text == "two" {
            std::fs::write(
                Path::new(space).join("docs").join(MOCK).join("src/a.frag"),
                text,
            )
            .unwrap();
        }
        let event = tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(event.content, text);
        let read = client
            .get(&url)
            .query(&[("spaceDir", space)])
            .bearer_auth(&app.token)
            .send()
            .await
            .unwrap()
            .json::<PluginDocSnapshot>()
            .await
            .unwrap();
        assert_eq!(read.revision, event.revision);
    }
    assert_eq!(put(Some(&doc.revision)).await.unwrap().status(), 409);
}
#[tokio::test]
async fn panel_plugins_are_discoverable() {
    let (tmp, store, b, _) = fixture();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let dir = tmp.path().join("private-install-sentinel");
    std::fs::create_dir(&dir).unwrap();
    let manifest = |panels: Value| {
        let m = json!({"protocolVersion":1,"id":"glsl","name":"GLSL","version":"1","description":"실시간 패널",
            "backend":{"type":"ui-only"},"panels":panels});
        std::fs::write(dir.join("sietch-plugin.json"), m.to_string()).unwrap();
    };
    manifest(json!([{"id":"lab","title":"Lab","entry":"ui/index.html"}]));
    let readme = format!(
        "# GLSL\n\nWrite `docs/glsl/main.glsl` or `docs/glsl/controls.json`. See [SDK](../../docs/SDK.md).\n{}\nTAIL",
        "가나다라\n".repeat(1000)
    );
    std::fs::write(dir.join("README.md"), readme).unwrap();
    app.plugins.install(&dir).await.unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let get = |route: &str| {
        let request = client
            .get(format!("{}/{route}", app.url))
            .bearer_auth(&app.token);
        async move {
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            let body = response.text().await.unwrap();
            assert!(!body.contains("private-install-sentinel") && !body.contains("../"));
            (
                status,
                serde_json::from_str::<Value>(&body).unwrap_or_default(),
            )
        }
    };
    let (_, list) = get("tools").await;
    assert_eq!(
        list,
        json!([{"id":"panel:glsl","kind":"panel","pluginId":"glsl","panelId":"lab","title":"Lab",
            "uiOnly":true,"docPatterns":["main.glsl","controls.json"],"summary":"실시간 패널"}])
    );
    let (status, contract) = get("tools/panel:glsl").await;
    assert_eq!(status, 200);
    assert_eq!(get("tools/glsl").await.1, contract);
    assert_eq!(get("tools/panel:glsl:lab").await.1, contract);
    assert_eq!(get("tools/panel:missing").await.0, 404);
    assert_eq!(contract["openEndpoint"], "/panels/open");
    assert_eq!(
        contract["openBody"],
        json!({"pluginId":"glsl","panelId":"lab"})
    );
    let endpoints = &contract["endpoints"];
    assert_eq!(endpoints["writeDoc"]["url"], "/docs/glsl/{relPath}");
    assert_eq!(endpoints["snapshot"]["url"], "/panels/glsl/lab/snapshot");
    assert_eq!(
        endpoints["diagnostics"]["url"],
        "/panels/glsl/lab/diagnostics?spaceDir=<spaceDir>"
    );
    assert_eq!(contract["controls"]["types"][0], "range");
    let guide = contract["guide"].as_str().unwrap();
    assert!(guide.chars().count() <= 2400 && guide.ends_with("가나다라"));
    assert_eq!(contract["guideTruncated"], true);
    let (_, full) = get(&contract["guideEndpoint"].as_str().unwrap()[1..]).await;
    assert!(full["guide"].as_str().unwrap().ends_with("TAIL"));
    let summary = app.plugins.prompt_summary_for_space(&b.space_dir).unwrap();
    assert!(summary.starts_with("Panels: panel:glsl. GET /tools/panel:<pluginId>"));

    manifest(json!([
        {"id":"lab","title":"Lab","entry":"ui/index.html"},
        {"id":"two","title":"Two","entry":"ui/index.html"}
    ]));
    app.plugins.reload("glsl").await.unwrap();
    assert_eq!(get("tools").await.1[1]["id"], "panel:glsl:two");
    assert_eq!(get("tools/panel:glsl:two").await.1["panelId"], "two");
    assert_eq!(get("tools/panel:glsl").await.1["panelId"], "lab");

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    assert!(app
        .panels
        .open_request
        .set(Arc::new(move |e| tx.send(e).unwrap()))
        .is_ok());
    let open = |body: Value| {
        client
            .post(format!("{}/panels/open", app.url))
            .bearer_auth(&app.token)
            .json(&body)
            .send()
    };
    for body in [
        json!({"pluginId":"missing"}),
        json!({"pluginId":"glsl","panelId":"missing"}),
    ] {
        let res = open(body).await.unwrap();
        assert_eq!(res.status(), 404);
        assert!(res.json::<Value>().await.unwrap()["error"].is_string());
    }
    assert_eq!(
        open(json!({"pluginId":"glsl","panelId":"two"}))
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(rx.try_recv().unwrap().panel_id, "two");
    let (cancel, _slot_rx) = tokio::sync::oneshot::channel();
    app.begin_run(
        RunLogEntry {
            run_id: "slot-run".into(),
            space_dir: b.space_dir.clone(),
            ..Default::default()
        },
        cancel,
    )
    .unwrap();
    let slot = app.bind_slot("s".into(), "slot-run".into(), b.space_dir.clone());
    let res = client
        .post(format!("{}/panels/open", app.url))
        .bearer_auth(&app.token)
        .header("X-Sietch-Slot", "s")
        .json(&json!({"pluginId":"glsl","runId":"stale","spaceDir":"stale"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    drop(slot);
    let event = rx.try_recv().unwrap();
    assert_eq!(event.run_id.as_deref(), Some("slot-run"));
    assert_eq!(event.space_dir, b.space_dir);
    let (cancel, _rx) = tokio::sync::oneshot::channel();
    app.begin_run(
        RunLogEntry {
            run_id: "test-run".into(),
            space_dir: b.space_dir.clone(),
            ..Default::default()
        },
        cancel,
    )
    .unwrap();
    let path = helper::prepend_bin_to_path(tmp.path());
    let bin = tmp.path().join("bin");
    // Exercise the scripts even when Cargo has built the native helper.
    helper::materialize(&bin, None).unwrap();
    assert_eq!(std::env::split_paths(&path).next().unwrap(), bin);
    assert!(bin.join("sietch-bridge").is_file());
    #[cfg(windows)]
    assert!(
        !bin.join("sietch-bridge.ps1").exists()
            && tmp.path().join("lib/sietch-bridge.ps1").is_file()
            && bin.join("sietch-bridge.cmd").is_file()
    );
    let cli = |args: &[&str]| {
        #[cfg(windows)]
        let mut cmd = tokio::process::Command::new(bin.join("sietch-bridge.cmd"));
        #[cfg(unix)]
        let mut cmd = tokio::process::Command::new(bin.join("sietch-bridge"));
        cmd.env("PATH", &path)
            .env("SIETCH_API_URL", &app.url)
            .env("SIETCH_API_TOKEN", &app.token)
            .env("SIETCH_RUN_ID", "test-run");
        #[cfg(windows)]
        if args[0] == "layout" {
            // Preserve JSON quotes across cmd.exe and powershell.exe -File.
            cmd.args(&args[..2])
                .raw_arg(format!(r#""{}""#, args[2].replace('"', r#"\""#)));
        } else {
            cmd.args(args);
        }
        #[cfg(unix)]
        cmd.args(args);
        let token = &app.token;
        async move {
            let out = cmd.output().await.unwrap();
            for bytes in [&out.stdout, &out.stderr] {
                assert!(!String::from_utf8_lossy(bytes).contains(token));
            }
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            serde_json::from_slice::<Value>(&out.stdout).unwrap()
        }
    };
    assert_eq!(cli(&["context"]).await["spaceDir"], b.space_dir);
    assert_eq!(
        cli(&["tools", "panel:glsl"]).await["openEndpoint"],
        "/panels/open"
    );
    assert_eq!(cli(&["note", "한글 메모"]).await["text"], "한글 메모");
    let pending = cli(&["pending", "--label", "시안 A", "--stage", "draft"]).await;
    let pid = pending["pendingId"].as_str().unwrap();
    assert_eq!(
        cli(&["progress", pid, "--percent", "25", "--message", "작업 중"]).await["ok"],
        true
    );
    assert_eq!(
        cli(&["open-panel", "glsl"]).await,
        json!({"ok":true,"pluginId":"glsl","panelId":"lab","title":"Lab"})
    );
    let file = Path::new(&b.scratch_dir).join("sample.png");
    app.store
        .section(
            &b.space_dir,
            Move {
                id: "target".into(),
                x: 3000.,
                y: 4000.,
                ..Default::default()
            },
            "Target".into(),
            None,
        )
        .unwrap();
    let committed = cli(&[
        "commit",
        file.to_str().unwrap(),
        "--section",
        "target",
        "--pending",
        pid,
        "--label",
        "결과 A",
        "--stage",
        "final",
    ])
    .await;
    assert_eq!(committed["label"], "결과 A");
    assert_eq!(committed["x"], 3032.0);
    let card = committed["id"].as_str().unwrap();
    let frame = cli(&["section", "--title", "Group", "--artifact", card]).await;
    for (key, padding) in [("x", -36.), ("y", -36.), ("w", 72.), ("h", 72.)] {
        assert!(
            (frame[key].as_f64().unwrap() - committed[key].as_f64().unwrap() - padding).abs()
                < 0.001
        );
    }
    let explicit = cli(&[
        "section", "--title", "Manual", "--id", "manual", "--x", "-5", "--y", "88", "--w", "500",
        "--h", "360",
    ])
    .await;
    assert_eq!(explicit["x"], -5.0);
    assert_eq!(explicit["h"], 360.0);
    let before = app.store.board(&b.space_dir).unwrap();
    let moves = json!({
        "artifacts": [{"id":card,"x":42,"y":34,"w":0}],
        "notes": [{"id":before.notes[0].id,"x":1,"y":2,"h":0}],
        "sections": [{"id":"manual","x":4,"y":3,"w":0,"h":0}]
    })
    .to_string();
    let result = cli(&["layout", "--moves-json", &moves]).await;
    assert_eq!(result, json!({"ok":true,"seq":before.seq+1}));
    let after = app.store.board(&b.space_dir).unwrap();
    let moved = after.artifacts.iter().find(|a| a.id == card).unwrap();
    assert_eq!((moved.x, moved.w), (42., 1.));
    assert_eq!((after.notes[0].y, after.notes[0].h), (2., 1.));
    let manual = after.sections.iter().find(|s| s.id == "manual").unwrap();
    assert_eq!((manual.x, manual.w, manual.h), (4., 160., 120.));
    let event = rx.try_recv().unwrap();
    assert_eq!(
        json!(event),
        json!({"pluginId":"glsl","panelId":"lab","title":"Lab","spaceDir":b.space_dir,"runId":"test-run"})
    );
    app.plugins.set_enabled("glsl", false).await.unwrap();
    assert_eq!(
        open(json!({"pluginId":"glsl"})).await.unwrap().status(),
        404
    );
    assert!(rx.try_recv().is_err());
    assert_eq!(get("tools").await.1, json!([]));
    assert!(app.plugins.prompt_summary().is_none());
}
#[tokio::test]
async fn multi_command_usage_keeps_totals_and_bounds_context() {
    let (tmp, store, b, _) = fixture();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    // An explicit count wins over the estimate.
    for (run, explicit, expected) in [("est", None, 50_763), ("exact", Some(98_527), 98_527)] {
        let (tx, _rx) = tokio::sync::oneshot::channel();
        app.begin_run(
            RunLogEntry {
                run_id: run.into(),
                space_dir: b.space_dir.clone(),
                model: Some("gpt-6.3".into()),
                ..Default::default()
            },
            tx,
        )
        .unwrap();
        for i in 0..16 {
            app.emit_event(AgentEvent::CommandStart {
                run_id: run.into(),
                id: i.to_string(),
                command: "ls".into(),
            });
        }
        app.emit_event(AgentEvent::Finished {
            account_id: None,
            run_id: run.into(),
            thread_id: Some(run.into()),
            usage: Some(RunLogUsage {
                input_tokens: 859_299,
                output_tokens: 3_675,
                total_tokens: 862_974,
                context_tokens: explicit,
                ..Default::default()
            }),
        });
        let usage = runs::get(&b.space_dir, run).unwrap().usage.unwrap();
        assert_eq!(usage.input_tokens, 859_299);
        assert_eq!(usage.total_tokens, 862_974);
        assert_eq!(usage.context_tokens, Some(expected));
        assert_eq!(usage.context_window, Some(258_400));
    }
}
#[test]
fn webm_dimensions_come_from_the_video_track() {
    fn element(id: &[u8], data: &[u8]) -> Vec<u8> {
        let size = 0x4000 | data.len() as u16;
        [id, &size.to_be_bytes(), data].concat()
    }
    const SEGMENT: &[u8] = b"\x18\x53\x80\x67";
    let header = element(b"\x1a\x45\xdf\xa3", &element(b"\x42\x82", b"webm"));
    let audio = element(b"\xae", &element(b"\xe1", &element(b"\x9f", &[2])));
    let size = [
        element(b"\xb0", &1280u16.to_be_bytes()),
        element(b"\xba", &720u16.to_be_bytes()),
    ]
    .concat();
    let video = element(
        b"\xae",
        &[element(b"\x83", &[1]), element(b"\xe0", &size)].concat(),
    );
    let body = [
        element(b"\xec", &[0; 200]),
        element(b"\x15\x49\xa9\x66", &[]),
        element(b"\x16\x54\xae\x6b", &[audio.clone(), video].concat()),
    ]
    .concat();
    let known = [header.clone(), element(SEGMENT, &body)].concat();
    let live = [
        &header[..],
        SEGMENT,
        b"\x01\xff\xff\xff\xff\xff\xff\xff",
        &body,
        // An open-ended cluster follows the tracks.
        b"\x1f\x43\xb6\x75\xff\xe7\x81\x00",
    ]
    .concat();
    for file in [&known, &live] {
        assert_eq!(store::media(file).unwrap(), ("video/webm", 1280, 720));
    }
    let silent = [
        header.clone(),
        element(SEGMENT, &element(b"\x16\x54\xae\x6b", &audio)),
    ]
    .concat();
    assert_eq!(store::media(&silent).unwrap(), ("video/webm", 320, 180));
    // No cut may panic. Losing the height falls back.
    for end in header.len()..known.len() - 2 {
        assert_eq!(
            store::media(&known[..end]).unwrap(),
            ("video/webm", 320, 180)
        );
    }
}
#[tokio::test]
async fn ui_only_commit_media_snapshot() {
    let (tmp, store, b, changes) = fixture();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let mut m = mock_manifest(tmp.path());
    m["backend"] = json!({"type":"ui-only"});
    m["panels"] = json!([{"id":"view","title":"View","entry":"ui/index.html"}]);
    std::fs::write(tmp.path().join("sietch-plugin.json"), m.to_string()).unwrap();
    let info = app.plugins.install(tmp.path()).await.unwrap();
    assert_eq!(info.status, PluginStatus::Running);
    assert!(info.healthy && info.doctor[0].name == "ui-only");
    let diagnosed = app.plugins.diagnose(MOCK).await.unwrap();
    assert!(diagnosed.reload_seq > info.reload_seq);
    let session = app.panel_session(MOCK, "view").unwrap();
    let client = reqwest::Client::new();
    let data = std::fs::read(Path::new(&b.scratch_dir).join("sample.png")).unwrap();
    let upload = |url: &str, r: Option<String>| {
        let meta = json!({"spaceDir":b.space_dir,"pluginId":MOCK,"panelId":"view","requestId":r,"docPath":"a.frag","docRevision":"v1","uniforms":{"i":1},"metadata":{"extra":true},"stage":"draft"});
        let mut encoded = reqwest::Url::parse("http://localhost/").unwrap();
        encoded
            .query_pairs_mut()
            .append_pair("m", &meta.to_string());
        client
            .post(url)
            .header("Content-Type", "image/png")
            .header("X-Sietch-Meta", &encoded.query().unwrap()[2..])
            .body(data.clone())
            .send()
    };
    let count = changes.lock().unwrap().len();
    let artifact = upload(&session.commit_url, None)
        .await
        .unwrap()
        .json::<CanvasArtifact>()
        .await
        .unwrap();
    assert!(changes.lock().unwrap().len() > count);
    let recipe = artifact.recipe.unwrap();
    assert_eq!(recipe.created_by, "user");
    let meta = recipe.metadata.unwrap();
    assert_eq!(meta["extra"], true);
    assert_eq!(meta["docRevision"], "v1");
    let media = |range: &str| {
        client
            .get(format!("{}/{}", session.media_base_url, artifact.id))
            .query(&[("space", &b.space_dir)])
            .header("range", range)
            .send()
    };
    let res = media("bytes=1-8").await.unwrap();
    assert_eq!(res.status(), 206);
    assert_eq!(
        res.headers()["content-range"],
        format!("bytes 1-8/{}", data.len())
    );
    assert_eq!(res.bytes().await.unwrap(), &data[1..9]);
    assert_eq!(media("bytes=9999-").await.unwrap().status(), 416);
    let base = format!("{}/panels/{MOCK}/view", app.url);
    let diagnostics = || {
        client
            .get(format!("{base}/diagnostics"))
            .query(&[("spaceDir", &b.space_dir)])
            .bearer_auth(&app.token)
            .send()
    };
    assert_eq!(diagnostics().await.unwrap().status(), 404);
    app.report_panel_diagnostics(PanelDiagnosticsReport {
        space_dir: b.space_dir.clone(),
        plugin_id: MOCK.into(),
        panel_id: "view".into(),
        doc_path: None,
        ok: true,
        errors: vec![],
        fps: Some(30.),
        uniforms: None,
        updated_at: String::new(),
    });
    assert_eq!(diagnostics().await.unwrap().status(), 200);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    app.panels
        .request
        .set(Arc::new(move |e| {
            let _ = tx.send(e);
        }))
        .ok()
        .unwrap();
    let live = tokio::spawn(
        client
            .post(format!("{base}/snapshot"))
            .bearer_auth(&app.token)
            .json(&json!({"spaceDir":b.space_dir}))
            .send(),
    );
    let request = tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        upload(&session.snapshot_url, Some(request.request_id))
            .await
            .unwrap()
            .status(),
        200
    );
    let frame = live.await.unwrap().unwrap().json::<Value>().await.unwrap();
    assert_eq!(frame["diagnostics"]["ok"], true);
    assert_eq!(frame["docPath"], "a.frag");
    assert_eq!(
        std::fs::read(frame["path"].as_str().unwrap()).unwrap(),
        data
    );
}
#[tokio::test]
async fn codex_watermark_across_restart() {
    let (tmp, store, _, _) = fixture();
    let start = |store| Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}));
    let app = start(store).await.unwrap();
    let usage = |n| RunLogUsage {
        input_tokens: n,
        cached_input_tokens: n / 2,
        output_tokens: n / 2,
        reasoning_output_tokens: Some(n / 4),
        total_tokens: n + n / 2,
        ..Default::default()
    };
    app.usage_delta("t", false, &mut usage(100));
    let next = start(Store::new(Arc::new(|_| {}))).await.unwrap();
    for (n, expected) in [(140, 40), (160, 20), (8, 8)] {
        let mut counts = usage(n);
        next.usage_delta("t", true, &mut counts);
        assert_eq!(json!(counts), json!(usage(expected)));
    }
}

#[test]
fn workspace_state_is_atomic_and_bounded() {
    let (_tmp, _, board, _) = fixture();
    let dir = &board.space_dir;
    let file = Path::new(dir).join("workspaces.json");
    assert!(store::read_workspaces(dir).unwrap().is_none());
    let state = json!({"version":1,"workspaces":[{"id":"main"}]});
    store::write_workspaces(dir, &state).unwrap();
    assert_eq!(store::read_workspaces(dir).unwrap(), Some(state));
    assert!(store::read_workspaces(file.to_str().unwrap()).is_err());
    assert!(store::write_workspaces(file.to_str().unwrap(), &Value::Null).is_err());
    let limit = 2 * 1024 * 1024;
    let exact = Value::String("a".repeat(limit - 2));
    store::write_workspaces(dir, &exact).unwrap();
    assert_eq!(file.metadata().unwrap().len(), limit as u64);
    assert!(store::write_workspaces(dir, &Value::String("a".repeat(limit - 1))).is_err());
    assert_eq!(store::read_workspaces(dir).unwrap(), Some(exact));
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    assert!(store::read_workspaces(dir).is_err());
}

#[test]
fn space_skills_scan_only_local_visible_folders() {
    use std::fs;
    let (_tmp, _, board, _) = fixture();
    let dir = &board.space_dir;
    assert!(store::list_space_skills(dir).unwrap().is_empty());
    assert!(!Path::new(dir).join(".agents").exists());
    let root = std::path::PathBuf::from(store::ensure_space_skills_dir(dir).unwrap());
    assert_eq!(root, Path::new(dir).join(".agents/skills"));
    assert!(root.is_dir());
    fs::write(root.join("ignore"), "").unwrap();
    for (name, content) in [
        ("z", None),
        (".hidden", Some("")),
        ("c", Some("---\ndescription: unclosed\n")),
        (
            "a",
            Some("---\r\nname: a\r\ndescription: \" First \"\r\n---\r\n"),
        ),
        ("b", Some("---\ndescription: 'Second'\n---\n")),
        ("d", Some("body\ndescription: ignored")),
        ("e", Some("---\ndescription: plain text\n---")),
    ] {
        let folder = root.join(name);
        fs::create_dir(&folder).unwrap();
        if let Some(text) = content {
            fs::write(folder.join("SKILL.md"), text).unwrap();
        }
    }
    let entries = store::list_space_skills(dir).unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|e| (e.name.as_str(), e.has_skill_md, e.description.as_deref()))
            .collect::<Vec<_>>(),
        [
            ("a", true, Some("First")),
            ("b", true, Some("Second")),
            ("c", true, None),
            ("d", true, None),
            ("e", true, Some("plain text")),
            ("z", false, None)
        ]
    );
    assert_eq!(Path::new(&entries[0].path), root.join("a"));
    let item = json!(entries.last().unwrap());
    assert_eq!(item["hasSkillMd"], false);
    assert!(item.get("description").is_none());
    let missing = root.join("missing");
    assert!(store::ensure_space_skills_dir(missing.to_str().unwrap()).is_err());
    assert!(store::list_space_skills(missing.to_str().unwrap()).is_err());
}

#[tokio::test]
async fn panel_sdk_v2_static_assets() {
    let (tmp, store, _, _) = fixture();
    let app = Backend::start(
        store,
        Settings::new(tmp.path().join("settings")),
        Arc::new(|_| {}),
    )
    .await
    .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    for (ext, mime, marker) in [
        (
            "js",
            "application/javascript; charset=utf-8",
            "window.SietchPanel",
        ),
        ("css", "text/css; charset=utf-8", "--bg-sheet"),
    ] {
        let response = client
            .get(format!("{}/plugin-sdk/v2/sietch-panel.{ext}", app.url))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["content-type"], mime);
        assert_eq!(response.headers()["cache-control"], "no-store");
        let asset = response.text().await.unwrap();
        assert!(asset.contains(marker));
        if ext == "js" {
            assert!(asset.contains("window.SietchPanel = { connect, controls }"));
            assert!(asset.contains("parseShaderPragmas"));
        } else {
            assert!(asset.contains(":root[data-theme=\"light\"]"));
            assert!(asset.contains(":root[data-theme=\"liquid-glass\"]"));
            assert!(asset.contains(".sietch-controls-tray"));
        }
    }
}

#[tokio::test]
async fn marketplace_offline_and_validation() {
    use marketplace::*;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let manager = test_manager(root);
    assert!(!valid_id("../evil"));
    assert!(!valid_id("A/B"));
    for bad in [
        "../evil",
        "a/../evil",
        "/tmp/evil",
        r"..\evil",
        "C:/evil",
        "a:stream",
    ] {
        assert!(relative(bad).is_err());
    }
    assert!(
        list_catalog(root, &manager, Some("file:///etc/passwd"), true)
            .await
            .is_err()
    );
    assert!(
        install_from_marketplace(root, &manager, "../evil", None, |event| assert_eq!(
            event.stage,
            MarketplaceStage::Error
        ))
        .await
        .is_err()
    );
    let catalog = list_catalog(root, &manager, Some("http://127.0.0.1:0/"), true)
        .await
        .unwrap();
    assert!(catalog.offline_fallback);
    assert!(catalog
        .items
        .iter()
        .any(|i| i.id == "shader-lab" && !i.installed));
}

#[test]
fn marketplace_repository_subdir_and_checksum() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let repo = root.join("demo-main");
    let src = repo.join("plugins/demo");
    fs::create_dir_all(&src).unwrap();
    let other = repo.join("other");
    fs::write(&other, "abc").unwrap();
    marketplace::verify(
        &other,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    )
    .unwrap();
    assert!(marketplace::verify(&other, &"0".repeat(64)).is_err());
    fs::write(src.join("sietch-plugin.json"), "{}").unwrap();
    let archive = root.join("repo.tar.gz");
    assert!(std::process::Command::new("tar")
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(root)
        .arg("demo-main")
        .status()
        .unwrap()
        .success());
    let out = root.join("out");
    fs::create_dir(&out).unwrap();
    let plugin = marketplace::extract(&archive, &out, Some("plugins/demo")).unwrap();
    assert!(plugin.join("sietch-plugin.json").is_file());
    assert!(!out.join("demo-main/other").exists());
}

#[tokio::test]
async fn marketplace_archive_lifecycle() {
    use axum::{routing::get, Json, Router};
    use marketplace::*;
    use std::fs;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let manager = test_manager(root);
    let dev = root.join("developer");
    fs::create_dir(&dev).unwrap();
    let manifest = dev.join("sietch-plugin.json");
    let write = |version: &str| {
        fs::write(&manifest,json!({"protocolVersion":1,"id":"demo","version":version,"name":"Demo","backend":{"type":"ui-only"}}).to_string()).unwrap()
    };
    write("0.1.0");
    manager.install(&dev).await.unwrap();
    manager
        .update_config("demo", json!({"theme":"dark"}))
        .await
        .unwrap();
    let src = root.join("release");
    fs::create_dir(&src).unwrap();
    let mut m: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    m["version"] = json!("0.2.0");
    fs::write(src.join("sietch-plugin.json"), m.to_string()).unwrap();
    let archive = root.join("demo.tar.gz");
    assert!(std::process::Command::new("tar")
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(&src)
        .arg("sietch-plugin.json")
        .status()
        .unwrap()
        .success());
    let bytes = fs::read(archive).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let catalog = json!({"items":[{"id":"demo","name":"Demo","description":"demo","category":"viewer","version":"0.2.0","runtime":"ui-only","source":{"archives":{(std::env::consts::OS):{"url":format!("{url}/demo")}}}}]});
    let router = Router::new()
        .route("/", get(move || async move { Json(catalog) }))
        .route("/demo", get(move || async move { bytes }));
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let registry = Some(url.as_str());
    let catalog = list_catalog(root, &manager, registry, true).await.unwrap();
    assert!(!catalog.offline_fallback);
    let item = &catalog.items[0];
    assert!(item.installed && item.update_available && !item.managed);
    assert_eq!(item.installed_version.as_deref(), Some("0.1.0"));
    let stages = Mutex::new(Vec::new());
    let info = install_from_marketplace(root, &manager, "demo", registry, |e| {
        stages.lock().unwrap().push(e.stage)
    })
    .await
    .unwrap();
    use MarketplaceStage::*;
    assert_eq!(
        *stages.lock().unwrap(),
        [Downloading, Extracting, Registering, Done]
    );
    assert_eq!(info.config["theme"], "dark");
    let installed = root.join("plugins/demo");
    assert!(installed.join("sietch-plugin.json").is_file());
    let catalog = list_catalog(root, &manager, registry, false).await.unwrap();
    assert!(catalog.items[0].managed && !catalog.items[0].update_available);
    let updated = install_from_marketplace(root, &manager, "demo", registry, |_| {})
        .await
        .unwrap();
    assert_eq!(updated.config["theme"], "dark");
    uninstall_managed(root, &manager, "demo").await.unwrap();
    assert!(!installed.exists() && manager.info("demo").is_none());
    manager.install(&dev).await.unwrap();
    uninstall_managed(root, &manager, "demo").await.unwrap();
    assert!(manifest.is_file() && manager.info("demo").is_none());
    server.abort();
}

#[test]
fn provider_auth_parsers() {
    use settings::parse_auth;
    use AgentProvider::*;
    let c = parse_auth(
        Claude,
        true,
        r#"{"loggedIn":true,"authMethod":"claude.ai","email":"a@example.org","subscriptionType":"max","loginExpiresAt":"tomorrow"}"#,
        "",
    );
    assert_eq!(
        json!(c),
        json!({"provider":"claude","loggedIn":true,"method":"claude.ai","account":"a@example.org","plan":"max","expiresAt":"tomorrow"})
    );
    let c = parse_auth(Claude, false, r#"{"loggedIn":false}"#, "");
    assert!(!c.logged_in && c.detail.is_some());
    let codex = parse_auth(Codex, true, "", "Logged in using ChatGPT");
    assert_eq!(codex.method.as_deref(), Some("chatgpt"));
    let agy = parse_auth(
        Antigravity,
        true,
        "Signed in as a@example.org (Google OAuth).",
        "",
    );
    assert_eq!(agy.method.as_deref(), Some("google"));
    assert_eq!(agy.account.as_deref(), Some("a@example.org"));
    for p in [Codex, Antigravity] {
        assert!(!parse_auth(p, false, "", "").logged_in);
    }
    assert_eq!(
        settings::diagnostic("https://example.org/login?code=private\nfailed").as_deref(),
        Some("failed")
    );
}

#[test]
fn claude_settings_and_persisted_usage() {
    let temp = tempfile::tempdir().unwrap();
    let s = Settings::new(temp.path().to_owned());
    let cfg = s.config().unwrap();
    assert_eq!(cfg.claude_access_mode, AgentAccessMode::Auto);
    assert_eq!(cfg.claude_reasoning_effort, "medium");
    assert!(s
        .update(SettingsUpdate {
            claude_reasoning_effort: Some("bad value".into()),
            ..Default::default()
        })
        .is_err());
    s.update(
        serde_json::from_value(
            json!({"claudeModel":" sonnet ","claudeReasoningEffort":"","claudeAccessMode":"plan"}),
        )
        .unwrap(),
    )
    .unwrap();
    let cfg = s.config().unwrap();
    assert_eq!(cfg.claude_model, "sonnet");
    assert_eq!(cfg.claude_access_mode, AgentAccessMode::Plan);
    assert_eq!(cfg.claude_reasoning_effort, "");
    assert_eq!(
        s.account_usage(&cfg, cfg.default_account(AgentProvider::Claude))
            .status,
        "unavailable"
    );
    let usage = ProviderUsage {
        provider: AgentProvider::Claude,
        status: "available".into(),
        windows: vec![UsageWindow {
            id: "five_hour".into(),
            used_pct: 20.,
            remaining_pct: 80.,
            ..Default::default()
        }],
        ..Default::default()
    };
    s.record_usage(cfg.default_account(AgentProvider::Claude), &usage)
        .unwrap();
    let snapshot = json!(UsageSnapshot {
        claude: s.account_usage(&cfg, cfg.default_account(AgentProvider::Claude)),
        ..Default::default()
    });
    assert_eq!(snapshot["claude"], json!(usage));
    assert_eq!(snapshot["claude"]["windows"][0]["remainingPct"], 80.);
    assert!(snapshot.get("codex").is_some() && snapshot.get("antigravity").is_some());
    std::fs::write(temp.path().join("claude_usage_claude-default.json"), "bad").unwrap();
    assert_eq!(
        s.account_usage(&cfg, cfg.default_account(AgentProvider::Claude))
            .status,
        "unavailable"
    );
}

#[tokio::test]
async fn oauth_commands_reprobe_and_clear_usage_with_fake_cli() {
    let temp = tempfile::tempdir().unwrap();
    let settings = Settings::new(temp.path().into());
    #[cfg(windows)]
    let (name, script) = (
        "mock.cmd",
        r#"@echo off
if "%*"=="login status" (
 echo Logged in using ChatGPT
 exit /b 0
)
if "%*"=="login --status" (
 echo Signed in as a@example.org
 exit /b 0
)
if "%*"=="auth login --claudeai" (
 echo true>"%~dp0state"
 exit /b 0
)
if "%*"=="auth logout" (
 echo false>"%~dp0state"
 exit /b 0
)
if "%*"=="auth status --json" goto status
exit /b 1
:status
set /p logged=<"%~dp0state"
echo {"loggedIn":%logged%}
"#,
    );
    #[cfg(unix)]
    let (name, script) = (
        "mock",
        r#"#!/bin/sh
state="$(dirname "$0")/state"
case "$*" in
  "login status") echo "Logged in using ChatGPT";;
  "login --status") echo "Signed in as a@example.org";;
  "auth login --claudeai") echo true > "$state";;
  "auth logout") echo false > "$state";;
  "auth status --json") printf '{"loggedIn":%s}\n' "$(cat "$state")";;
  *) exit 1;;
esac
"#,
    );
    let path = temp.path().join(name);
    std::fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let path = path.to_string_lossy().into_owned();
    settings
        .update(SettingsUpdate {
            claude_path: Some(path.clone()),
            agy_path: Some(path.clone()),
            codex_path: Some(path),
            ..Default::default()
        })
        .unwrap();
    let provider = AgentProvider::Claude;
    assert!(
        settings
            .login_provider_oauth(provider)
            .await
            .unwrap()
            .logged_in
    );
    let auth = settings.provider_auth().await;
    assert!(auth.codex.logged_in && auth.antigravity.logged_in && auth.claude.logged_in);
    let cache = temp.path().join("claude_usage.json");
    std::fs::write(&cache, "{}").unwrap();
    assert!(
        !settings
            .logout_provider_oauth(provider)
            .await
            .unwrap()
            .logged_in
    );
    assert!(!cache.exists());
}

#[test]
fn artifact_annotation_edit() {
    let (_tmp, store, b, changes) = fixture();
    let d = &b.space_dir;
    let a = store
        .file(
            d,
            &Path::new(&b.scratch_dir).join("sample.png"),
            Import::default(),
        )
        .unwrap();
    store
        .update_artifact_label(d, &a.id, Some("agent".into()))
        .unwrap();
    for (annotation, expected) in [
        (Some(" test ".to_owned()), Some("test".to_owned())),
        (Some("한".repeat(300)), Some("한".repeat(240))),
        (Some("  ".into()), None),
        (None, None),
    ] {
        let board = store
            .update_artifact_annotation(d, &a.id, annotation)
            .unwrap();
        assert_eq!(board.artifacts[0].label.as_deref(), Some("agent"));
        assert_eq!(board.artifacts[0].annotation, expected);
        assert_eq!(store.board(d).unwrap().artifacts[0].annotation, expected);
        assert_eq!(changes.lock().unwrap().last(), Some(&board.seq));
    }
    assert!(store.update_artifact_annotation(d, "../bad", None).is_err());
    assert!(store
        .update_artifact_annotation(d, "missing", None)
        .is_err());
}

#[test]
fn artifact_label_edit() {
    let (_tmp, store, b, changes) = fixture();
    let d = &b.space_dir;
    let a = store
        .file(
            d,
            &Path::new(&b.scratch_dir).join("sample.png"),
            Import::default(),
        )
        .unwrap();
    for (label, expected) in [
        (Some(" test ".to_owned()), Some("test".to_owned())),
        (Some("한".repeat(300)), Some("한".repeat(240))),
        (Some("  ".into()), None),
        (None, None),
    ] {
        let board = store.update_artifact_label(d, &a.id, label).unwrap();
        assert_eq!(board.artifacts[0].label, expected);
        assert_eq!(store.board(d).unwrap().artifacts[0].label, expected);
        assert_eq!(changes.lock().unwrap().last(), Some(&board.seq));
    }
    assert!(store.update_artifact_label(d, "missing", None).is_err());
}

#[tokio::test]
async fn sharp_drop_clears_thread_state() {
    let (tmp, store, b, _) = fixture();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    for (run, count) in [("before", 40000), ("after", 19999)] {
        app.announced
            .lock()
            .unwrap()
            .insert("sid".into(), Default::default());
        app.attached
            .lock()
            .unwrap()
            .insert("sid".into(), Default::default());
        let (tx, _) = tokio::sync::oneshot::channel();
        app.begin_run(
            RunLogEntry {
                run_id: run.into(),
                space_dir: b.space_dir.clone(),
                provider: AgentProvider::Antigravity,
                ..Default::default()
            },
            tx,
        )
        .unwrap();
        app.emit_event(AgentEvent::Finished {
            account_id: None,
            run_id: run.into(),
            thread_id: Some("sid".into()),
            usage: Some(RunLogUsage {
                context_tokens: Some(count),
                ..Default::default()
            }),
        });
        assert_eq!(
            app.announced.lock().unwrap()["sid"].after_compaction,
            run == "after"
        );
        assert_eq!(
            app.attached.lock().unwrap().contains_key("sid"),
            run == "before"
        );
    }
}
#[tokio::test]
async fn helper_routes_and_error_bodies() {
    use axum::{
        http::{HeaderMap, Method, StatusCode, Uri},
        Json, Router,
    };
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    #[cfg(windows)]
    std::fs::write(bin.join("sietch-bridge.ps1"), "stale").unwrap();
    helper::materialize(&bin, None).unwrap();
    assert!(!bin.join("sietch-bridge.ps1").exists());
    let router=Router::new().fallback(|uri:Uri,method:Method,headers:HeaderMap,body:String|async move{
 let status=match uri.path(){"/generate"=>StatusCode::CONFLICT,"/plugins/foo/test"=>StatusCode::BAD_REQUEST,_=>StatusCode::OK};
 (status,Json(json!({"uri":uri.to_string(),"method":method.to_string(),"body":serde_json::from_str::<Value>(&body).ok(),"error":"prompt_guide_required","token":"hidden-token","slot":headers.get("x-sietch-slot").and_then(|v|v.to_str().ok()),"guideRev":"rev42"})))
 });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    for (args, route, status) in [
        (
            vec!["creator", "runtime"],
            "/creator/runtime?runId=run",
            200,
        ),
        (
            vec!["creator", "logs", "demo"],
            "/creator/plugins/demo/logs?runId=run",
            200,
        ),
        (
            vec!["creator", "install", "my path"],
            "/creator/plugins/install?runId=run",
            200,
        ),
        (
            vec!["creator", "reload", "demo"],
            "/creator/plugins/demo/reload?runId=run",
            200,
        ),
        (
            vec!["creator", "enable", "demo", "--disable"],
            "/creator/plugins/demo/enable?runId=run",
            200,
        ),
        (vec!["skill", "list"], "/skills", 200),
        (vec!["skill", "read", "demo"], "/skills/demo", 200),
        (vec!["swarm", "profiles"], "/swarm/profiles", 200),
        (
            vec![
                "swarm",
                "spawn",
                "--prompt",
                "test",
                "--profile",
                "abc",
                "--artifact",
                "a",
                "--artifact",
                "b",
                "--note",
                "n",
            ],
            "/swarm/spawn",
            200,
        ),
        (
            vec!["swarm", "wait", "--id", "a", "--id", "b", "--timeout", "5"],
            "/swarm/wait",
            200,
        ),
        (vec!["swarm", "stop", "a"], "/swarm/stop", 200),
        (
            vec!["swarm", "status", "--id", "a", "--id", "b"],
            "/swarm/status?runId=run&ids=a%2Cb",
            200,
        ),
        (vec!["context", "--all"], "/context?all=1&runId=run", 200),
        (
            vec!["guide", "foo", "--key", "k"],
            "/tools/foo/guide?key=k",
            200,
        ),
        (
            vec!["options", "foo", "field", "--q", "q", "--limit", "3"],
            "/tools/foo/options/field?q=q&limit=3",
            200,
        ),
        (
            vec![
                "generate",
                "--prompt",
                "p",
                "--model",
                "m",
                "--guide-rev",
                "r",
                "--section",
                "results",
                "--parent",
                "a",
                "--parent",
                "b",
            ],
            "/generate",
            409,
        ),
        (
            vec!["action", "foo", "test", "--params-json", "{}"],
            "/plugins/foo/test",
            400,
        ),
    ] {
        let exe = if cfg!(windows) {
            "sietch-bridge.cmd"
        } else {
            "sietch-bridge"
        };
        let native = tokio::process::Command::new(bin.join(exe));
        let mut commands = vec![native];
        if cfg!(windows) && matches!(args[0], "swarm" | "skill" | "creator") {
            let mut python = tokio::process::Command::new("python");
            python.args(["-c", helper::PYTHON]);
            commands.push(python);
        }
        for mut command in commands {
            let out = command
                .args(&args)
                .env("SIETCH_API_URL", &url)
                .env("SIETCH_API_TOKEN", "hidden-token")
                .env("SIETCH_RUN_ID", "run")
                .env("SIETCH_SESSION_SLOT", "slot-1")
                .output()
                .await
                .unwrap();
            let err = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.success(), status == 200, "{err}");
            let text = if status == 200 {
                String::from_utf8_lossy(&out.stdout)
            } else {
                assert!(err.contains(&status.to_string()), "{err}");
                err
            };
            assert!(
                !text.contains("hidden-token") && text.contains("[redacted]"),
                "{text}"
            );
            let data: Value = serde_json::from_str(&text[text.find('{').unwrap()..]).unwrap();
            assert_eq!(data["uri"], route);
            assert_eq!(data["guideRev"], "rev42");
            assert_eq!(data["slot"], "slot-1");
            match route {
                "/creator/plugins/install?runId=run" => {
                    assert_eq!(data["body"], json!({"path":"my path"}))
                }
                "/creator/plugins/demo/enable?runId=run" => {
                    assert_eq!(data["body"], json!({"enabled":false}))
                }
                "/creator/plugins/demo/reload?runId=run" => assert_eq!(data["body"], json!({})),
                "/swarm/spawn" => assert_eq!(
                    data["body"],
                    json!({"runId":"run","prompt":"test","profile":"abc","artifactIds":["a","b"],"noteIds":["n"]})
                ),
                "/swarm/wait" => assert_eq!(
                    data["body"],
                    json!({"runId":"run","workerIds":["a","b"],"timeoutSecs":5})
                ),
                "/swarm/stop" => assert_eq!(data["body"]["workerId"], "a"),
                _ => {}
            }
            assert_eq!(
                data["method"],
                if status == 200
                    && !(args[0] == "creator" && matches!(args[1], "install" | "reload" | "enable"))
                    && !matches!(route, "/swarm/spawn" | "/swarm/wait" | "/swarm/stop")
                {
                    "GET"
                } else {
                    "POST"
                }
            );
            if status == 409 {
                assert_eq!(data["body"]["parentIds"], json!(["a", "b"]));
                assert_eq!(data["body"]["guideRev"], "r");
                assert_eq!(data["body"]["sectionId"], "results");
            }
            if status == 400 {
                assert_eq!(data["body"]["params"], json!({}));
            }
        }
    }
    server.abort();
}

#[test]
fn sections_roundtrip_legacy() {
    let (_tmp, store, b, changes) = fixture();
    let d = &b.space_dir;
    let mut legacy = json!(b);
    legacy.as_object_mut().unwrap().remove("sections");
    std::fs::write(Path::new(d).join("board.json"), legacy.to_string()).unwrap();
    assert!(store.board(d).unwrap().sections.is_empty());
    let movement = |id: String, w| Move {
        id,
        x: 42.,
        y: 81.,
        w,
        h: None,
    };
    let first = store
        .section(d, movement(String::new(), None), " ".into(), None)
        .unwrap();
    assert_eq!((&*first.title, first.w, first.h), ("섹션", 640., 420.));
    let second = store
        .section(
            d,
            movement(first.id.clone(), Some(2.)),
            "  name ".into(),
            Some("red".into()),
        )
        .unwrap();
    assert_eq!(second.created_at, first.created_at);
    assert_eq!((&*second.title, second.w), ("name", 160.));
    let changed = store
        .edit_sections(
            d,
            vec![Move {
                x: 90.,
                h: Some(5.),
                ..movement(first.id.clone(), Some(300.))
            }],
            vec![],
        )
        .unwrap();
    assert_eq!(changed.sections.len(), 1);
    let a = &changed.sections[0];
    assert_eq!((a.x, a.w, a.h), (90., 300., 120.));
    assert!(store
        .edit_sections(d, vec![], vec![first.id])
        .unwrap()
        .sections
        .is_empty());
    assert_eq!(changes.lock().unwrap().len(), 5);
}

#[test]
fn derived_cards_wrap() {
    let (_tmp, store, b, _) = fixture();
    let data = std::fs::read(Path::new(&b.scratch_dir).join("sample.png")).unwrap();
    let mut parents = None;
    let mut cards: Vec<CanvasArtifact> = vec![];
    for _ in 0..11 {
        let a = store
            .commit(
                &b.space_dir,
                "sample.png".into(),
                data.clone(),
                Import {
                    parent_ids: parents,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(a.x <= 80. + 2200.);
        for p in &cards {
            assert!(a.x >= p.x + p.w || a.x + a.w <= p.x || a.y >= p.y + p.h || a.y + a.h <= p.y);
        }
        parents = Some(vec![a.id.clone()]);
        cards.push(a);
    }
    assert!(cards.last().unwrap().y > cards[0].y);
}

#[test]
fn scratch_usage_and_cleanup() {
    use std::fs;
    let (tmp, store, b, _) = fixture();
    let d = &b.space_dir;
    let root = Path::new(&b.scratch_dir);
    fs::create_dir(root.join("nested")).unwrap();
    fs::write(root.join("nested/data"), [0; 4096]).unwrap();
    fs::write(Path::new(&b.assets_dir).join("data"), [0; 11]).unwrap();
    fs::create_dir_all(Path::new(d).join("runs")).unwrap();
    fs::write(Path::new(d).join("runs/log"), [0; 8]).unwrap();
    let summary = store.storage_summary(d).unwrap();
    assert_eq!(summary.total_bytes, summary.scratch_bytes + 19);
    assert_eq!((summary.assets_count, summary.scratch_count), (1, 2));
    assert_eq!(summary.scratch_entries[0].relative_path, "nested");
    assert_eq!(summary.scratch_entries[0].size_bytes, 4096);
    for bad in [
        "",
        "..",
        "../assets",
        "/root",
        r"\root",
        r"C:\test",
        ".plugin-jobs",
        ".",
        "nested/../data",
    ] {
        assert!(store
            .delete_scratch_paths(d, vec!["sample.png".into(), bad.into()])
            .is_err());
    }
    let summary = store
        .delete_scratch_paths(d, vec!["nested".into(), "sample.png".into()])
        .unwrap();
    assert_eq!(summary.scratch_count, 0);
    let outside = tmp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), "safe").unwrap();
    fs::create_dir(root.join("folder")).unwrap();
    let link = root.join("folder").join("link");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&link)
        .arg(&outside)
        .output()
        .unwrap()
        .status
        .success());
    fs::write(Path::new(&b.assets_dir).join("match"), "safe").unwrap();
    let summary = store
        .cleanup_space_caches(
            d,
            CacheCleanupOptions {
                remove_duplicate_scratch: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(summary.duplicate_scratch_paths.is_empty());
    assert_eq!(summary.scratch_bytes, 0);
    for bad in ["folder", "folder/link", "folder/link/keep"] {
        assert!(store.delete_scratch_paths(d, vec![bad.into()]).is_err());
    }
    assert!(outside.join("keep").exists());
}

#[test]
fn manifest_prioritizes_explicit_images() {
    let (tmp, _, mut b, _) = fixture();
    let mut refs = vec![];
    for i in 0..6 {
        let path = tmp.path().join(format!("{i}.png"));
        std::fs::copy(Path::new(&b.scratch_dir).join("sample.png"), &path).unwrap();
        b.artifacts.push(CanvasArtifact {
            id: i.to_string(),
            file_path: path.to_string_lossy().into(),
            ..Default::default()
        });
        refs.push(RunReference {
            alias: format!("@image{}", 9 - i),
            artifact_id: Some(i.to_string()),
            kind: "image".into(),
            explicit: Some(i == 5),
            ..Default::default()
        });
    }
    b.artifacts[4].media_kind = MediaKind::Video;
    b.artifacts[4].width = 1920;
    b.artifacts[4].thumb_path = Some("preview".into());
    refs[4].alias = "@video3".into();
    refs[4].kind = "video".into();
    b.notes.push(CanvasNote {
        id: "memo".into(),
        ..Default::default()
    });
    refs.push(RunReference {
        alias: "@note6".into(),
        kind: "note".into(),
        note_id: Some("memo".into()),
        ..Default::default()
    });
    let (msg, images) = codex::context(
        &b,
        &Default::default(),
        &refs,
        &[],
        false,
        false,
        "go",
        &Settings::new(tmp.path().into()),
        true,
        &Default::default(),
        None,
        None,
        None,
        AgentProvider::Claude,
        &mut Default::default(),
    );
    assert_eq!(
        images,
        [5, 0, 1, 2].map(|i| b.artifacts[i].file_path.clone())
    );
    let selected: Value = serde_json::from_str(
        msg.split_once("Selected artifacts: ")
            .unwrap()
            .1
            .split_once('\n')
            .unwrap()
            .0,
    )
    .unwrap();
    assert_eq!(selected[0]["ref"], "@image9");
    assert_eq!(selected[3]["attached"], false);
    assert_eq!(selected[4]["ref"], "@video3");
    assert_eq!(selected[4]["attached"], false);
    assert_eq!(selected[4]["width"], 1920);
    assert_eq!(selected[4]["thumbPath"], "preview");
    assert!(msg.contains("@note6"));
}

#[test]
fn lightweight_title_models_and_cleanup() {
    use AgentProvider::*;
    let mut cfg = AppSettings::default();
    let model = |slug: &str, name: &str| CodexModelOption {
        slug: slug.into(),
        display_name: name.into(),
        default_reasoning_effort: String::new(),
        reasoning_efforts: vec![],
    };
    assert_eq!(title::pick_title_model(Claude, &cfg).unwrap(), "haiku");
    assert!(title::pick_title_model(Codex, &cfg).is_none());
    cfg.claude_models = vec![model("small", "Haiku")];
    cfg.codex_models = vec![model("mini", ""), model("best", "LUNA"), model("other", "")];
    cfg.agy_models = vec![model("flash", ""), model("helium-1", "")];
    for (p, name) in [
        (Claude, "small"),
        (Codex, "best"),
        (Antigravity, "helium-1"),
    ] {
        assert_eq!(title::pick_title_model(p, &cfg).unwrap(), name);
    }
    cfg.codex_models.remove(1);
    cfg.agy_models.pop();
    assert_eq!(title::pick_title_model(Codex, &cfg).unwrap(), "mini");
    assert_eq!(title::pick_title_model(Antigravity, &cfg).unwrap(), "flash");
    cfg.codex_models.remove(0);
    assert_eq!(title::pick_title_model(Codex, &cfg).unwrap(), "other");
    assert_eq!(
        title::clean_title("\n ## **『봄   풍경.』**\nnext").unwrap(),
        "봄 풍경"
    );
    assert_eq!(
        title::clean_title(&"봄".repeat(40)).unwrap(),
        "봄".repeat(28)
    );
    assert!(title::clean_title("### **").is_none());
}

#[test]
fn account_migration_and_crud() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(
        temp.path().join("settings.json"),
        r#"{"codexModel":"legacy"}"#,
    )
    .unwrap();
    let s = Settings::new(temp.path().into());
    let cfg = s.config().unwrap();
    assert!(cfg.auto_failover && cfg.agent_profiles.is_empty());
    assert_eq!(cfg.codex_model, "legacy");
    assert_eq!(cfg.accounts.len(), 4);
    assert!(cfg
        .accounts
        .iter()
        .all(|a| a.enabled && a.is_default == Some(true) && a.config_dir.is_none()));
    let p = AgentProvider::Codex;
    assert!(s.remove_account("codex-default").is_err());
    s.add_account(p, " Second ".into()).unwrap();
    let a = s.config().unwrap().accounts.pop().unwrap();
    let dir = Path::new(a.config_dir.as_ref().unwrap());
    assert!(dir.is_dir());
    s.update_account(&a.id, Some("New".into()), Some(false), Some(true))
        .unwrap();
    let c = s.config().unwrap();
    assert_eq!(c.default_account(p).label, "New");
    assert!(c.default_account(p).enabled);
    assert_eq!(
        c.accounts
            .iter()
            .filter(|a| a.is_default == Some(true))
            .count(),
        4
    );
    s.remove_account(&a.id).unwrap();
    assert!(!dir.exists());
    assert_eq!(s.config().unwrap().default_account(p).id, "codex-default");
}
#[test]
fn profiles_and_role_context() {
    let (tmp, _, b, _) = fixture();
    let s = Settings::new(tmp.path().into());
    let mut p:AgentProfile=serde_json::from_value(json!({"id":"","name":" Writer ","provider":"codex","model":"","accessMode":"plan","reasoningEffort":"high","systemPrompt":"가".repeat(4001)})).unwrap();
    s.upsert_profile(p.clone()).unwrap();
    p = s.config().unwrap().agent_profiles.pop().unwrap();
    assert_eq!(p.name, "Writer");
    assert_eq!(p.system_prompt.as_ref().unwrap().chars().count(), 4000);
    p.system_prompt = Some("Write clearly".into());
    s.upsert_profile(p.clone()).unwrap();
    assert_eq!(s.config().unwrap().agent_profiles.len(), 1);
    for resume in [false, true] {
        let (msg, _) = codex::context(
            &b,
            &Default::default(),
            &[],
            &[],
            false,
            false,
            "go",
            &s,
            resume,
            &Default::default(),
            None,
            None,
            p.system_prompt.as_deref(),
            p.provider,
            &mut Default::default(),
        );
        assert!(msg.contains("Role instructions:\nWrite clearly\n"));
    }
    s.update(SettingsUpdate {
        default_profile_id: Some(p.id.clone()),
        ..Default::default()
    })
    .unwrap();
    s.delete_profile(&p.id).unwrap();
    let c = s.config().unwrap();
    assert!(c.agent_profiles.is_empty() && c.default_profile_id.is_none());
}
#[test]
fn typed_agent_errors() {
    use AgentErrorKind::*;
    let typed = anyhow::Error::new(runs::ProviderFailure(Quota, "localized message".into()));
    assert_eq!(runs::provider_error_kind(&typed.context("wrapped")), Quota);
    for (msg, kind) in [
        ("Your workspace is out of credits", Quota),
        ("429", Quota),
        ("RATE LIMIT", Quota),
        ("401", Auth),
        ("cannot resume", ResumeMissing),
        ("connection reset", Other),
    ] {
        assert_eq!(runs::classify_error(msg, false), kind);
        assert_eq!(runs::classify_error(msg, true), Cancelled);
    }
}
#[tokio::test]
async fn quota_failover_uses_isolated_codex_home() {
    let (tmp, store, b, _) = fixture();
    let settings = Settings::new(tmp.path().into());
    settings
        .add_account(AgentProvider::Codex, "Backup".into())
        .unwrap();
    let backup = settings.config().unwrap().accounts.pop().unwrap();
    let home = backup.config_dir.unwrap();
    #[cfg(windows)]
    let (name, script) = (
        "fake.cmd",
        r#"@echo off
more >nul
if exist "%~dp0attempt" goto second
echo first>"%~dp0attempt"
echo {"type":"thread.started","thread_id":"first"}
echo {"type":"turn.failed","error":{"message":"Your workspace is out of credits"}}
exit /b 1
:second
if "%2"=="resume" exit /b 2
powershell.exe -NoProfile -NonInteractive -Command "[IO.File]::WriteAllText((Join-Path $env:CODEX_HOME 'home'),$env:CODEX_HOME)"
echo {"type":"thread.started","thread_id":"second"}
echo {"type":"turn.completed"}
exit /b 0
"#,
    );
    #[cfg(unix)]
    let (name, script) = (
        "fake",
        r#"#!/bin/sh
cat >/dev/null
root=$(dirname "$0")
if [ ! -e "$root/attempt" ]; then
 touch "$root/attempt"
 echo '{"type":"thread.started","thread_id":"first"}'
 echo '{"type":"turn.failed","error":{"message":"Your workspace is out of credits"}}'
 exit 1
fi
case "$*" in *resume*) exit 2;; esac
printf %s "$CODEX_HOME" > "$CODEX_HOME/home"
echo '{"type":"thread.started","thread_id":"second"}'
echo '{"type":"turn.completed"}'
"#,
    );
    let path = tmp.path().join(name);
    std::fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    settings
        .update(SettingsUpdate {
            codex_path: Some(path.to_string_lossy().into()),
            ..Default::default()
        })
        .unwrap();
    let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let app = Backend::start(
        store,
        settings,
        Arc::new(move |e| tx.send(json!(e)).unwrap()),
    )
    .await
    .unwrap();
    let id = app
        .run(
            b.space_dir.clone(),
            "test".into(),
            Some("old".into()),
            Default::default(),
            Default::default(),
        )
        .unwrap();
    let mut switched = false;
    loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(30), events.recv())
            .await
            .unwrap()
            .unwrap();
        match event["kind"].as_str().unwrap() {
            "started" => assert_eq!(event["accountId"], "codex-default"),
            "thinking" => switched = true,
            "error" => panic!("{event}"),
            "finished" => {
                assert!(switched);
                assert_eq!(event["threadId"], "second");
                assert_eq!(event["accountId"], backup.id);
                break;
            }
            _ => {}
        }
    }
    assert!(!Path::new(&home).join("home").exists());
    assert_eq!(
        std::fs::read_to_string(
            app.settings
                .dir()
                .join("runtime")
                .join("codex-isolated")
                .join(&backup.id)
                .join("home")
        )
        .unwrap(),
        app.settings
            .dir()
            .join("runtime")
            .join("codex-isolated")
            .join(&backup.id)
            .to_string_lossy()
    );
    assert_eq!(
        runs::get(&b.space_dir, &id).unwrap().account_id,
        Some(backup.id)
    );
}

#[test]
fn account_usage_and_external_directory_isolation() {
    let tmp = tempfile::tempdir().unwrap();
    let s = Settings::new(tmp.path().into());
    let p = AgentProvider::Claude;
    let usage = json!({"provider":"claude","status":"available","windows":[{"id":"five_hour","label":"5h","usedPct":20.0,"remainingPct":80.0}]});
    std::fs::write(tmp.path().join("claude_usage.json"), usage.to_string()).unwrap();
    s.add_account(p, "Backup".into()).unwrap();
    let c = s.config().unwrap();
    let a = c.accounts.last().unwrap();
    assert_eq!(
        s.account_usage(&c, c.default_account(p)).status,
        "available"
    );
    assert_eq!(s.account_usage(&c, a).status, "unavailable");
    s.update_account(&a.id, None, None, Some(true)).unwrap();
    let mut c = s.config().unwrap();
    assert_eq!(
        s.account_usage(&c, c.default_account(p)).status,
        "unavailable"
    );
    s.record_usage(a, &serde_json::from_value(usage).unwrap())
        .unwrap();
    let file = tmp.path().join(format!("claude_usage_{}.json", a.id));
    assert_eq!(
        std::fs::read(&file).unwrap(),
        std::fs::read(tmp.path().join("claude_usage.json")).unwrap()
    );
    let external = tempfile::tempdir().unwrap();
    c.accounts.last_mut().unwrap().config_dir = Some(external.path().to_string_lossy().into());
    std::fs::write(
        tmp.path().join("settings.json"),
        serde_json::to_vec(&c).unwrap(),
    )
    .unwrap();
    s.remove_account(&a.id).unwrap();
    assert!(!file.exists() && external.path().is_dir());
}
#[test]
fn agy_account_acp_flags_follow_subcommand() {
    let tmp = tempfile::tempdir().unwrap();
    let s = Settings::new(tmp.path().into());
    s.add_account(AgentProvider::Antigravity, "Backup".into())
        .unwrap();
    let cfg = s.config().unwrap();
    let a = cfg.accounts.last().unwrap();
    let dir = Path::new(a.config_dir.as_ref().unwrap());
    let mut cmd = tokio::process::Command::new("agy");
    a.apply(&mut cmd).unwrap();
    assert_eq!(cmd.as_std().get_args().count(), 0);
    assert_eq!(
        cmd.as_std().get_envs().filter(|(_, v)| v.is_none()).count(),
        6
    );
    cmd.args(["acp", "--stdio"]);
    a.apply_agy_acp(&mut cmd).unwrap();
    let args: Vec<_> = cmd.as_std().get_args().collect();
    assert_eq!(args.len(), 6);
    assert_eq!(args[0], "acp");
    assert_eq!(args[1], "--stdio");
    assert_eq!(args[2], "--gemini-dir");
    assert_eq!(args[3], dir.join("gemini"));
    assert_eq!(args[4], "--app-data-dir");
    assert_eq!(args[5], dir.join("app"));
    assert!(dir.join("gemini").is_dir() && dir.join("app").is_dir());
    let usage = s.account_usage(&cfg, a);
    assert_eq!(usage.status, "unavailable");
    assert_eq!(
        usage.note.as_deref(),
        Some("Antigravity 보조 계정은 CLI 개별 사용량 조회를 지원하지 않습니다.")
    );
}

fn enable_swarm(settings: &Settings) {
    settings
        .update(serde_json::from_value(json!({"harness":{"delegation":"available"}})).unwrap())
        .unwrap();
}
#[tokio::test]
async fn swarm_disabled_by_default() {
    let (tmp, store, _, _) = fixture();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let client = reqwest::Client::new();
    for route in ["profiles", "spawn", "status", "wait", "stop"] {
        let url = format!("{}/swarm/{route}", app.url);
        let req = if matches!(route, "profiles" | "status") {
            client.get(url)
        } else {
            client.post(url).json(&json!({}))
        };
        let response = req.bearer_auth(&app.token).send().await.unwrap();
        assert_eq!(response.status(), 403);
        assert_eq!(
            response.json::<Value>().await.unwrap()["error"],
            "Swarm delegation is disabled in Harness settings"
        );
    }
}
#[tokio::test]
async fn swarm_limits_and_cascading_cancel() {
    let (tmp, store, b, _) = fixture();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    enable_swarm(&app.settings);
    let begin = |id: &str, parent: Option<&str>| {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.begin_run(
            RunLogEntry {
                run_id: id.into(),
                parent_run_id: parent.map(str::to_owned),
                space_dir: b.space_dir.clone(),
                status: "running".into(),
                ..Default::default()
            },
            tx,
        )
        .unwrap();
        rx
    };
    let _lead = begin("lead", None);
    let children: Vec<_> = (0..4)
        .map(|i| begin(&format!("worker{i}"), Some("lead")))
        .collect();
    let post = |route: &str, data: Value| {
        reqwest::Client::new()
            .post(format!("{}/swarm/{route}", app.url))
            .bearer_auth(&app.token)
            .json(&data)
            .send()
    };
    for (parent, code) in [("lead", 429), ("worker0", 403), ("unknown", 403)] {
        let response = post("spawn", json!({"runId":parent,"prompt":"test"}))
            .await
            .unwrap();
        assert_eq!(response.status(), code);
        assert!(response.json::<Value>().await.unwrap()["error"].is_string());
    }
    for op in ["stop", "wait"] {
        assert_eq!(
            post(
                op,
                json!({"runId":"worker1","workerId":"worker0","workerIds":["worker0"]})
            )
            .await
            .unwrap()
            .status(),
            404
        );
    }
    let waiting = tokio::spawn(post("wait", json!({"runId":"lead"})));
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(!waiting.is_finished());
    app.cancel("lead");
    let result = tokio::time::timeout(std::time::Duration::from_secs(3), waiting)
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(result["timedOut"], false);
    assert_eq!(result["workers"].as_array().unwrap().len(), 4);
    for (i, rx) in children.into_iter().enumerate() {
        rx.await.unwrap();
        assert_eq!(
            runs::get(&b.space_dir, &format!("worker{i}"))
                .unwrap()
                .status,
            "cancelled"
        );
    }
}

#[tokio::test]
async fn swarm_fake_cli_lead_waits_for_both_workers() {
    let (tmp, store, b, _) = fixture();
    let settings = Settings::new(tmp.path().into());
    enable_swarm(&settings);
    settings.upsert_profile(serde_json::from_value(json!({"id":"power","name":"Power","provider":"codex","model":"","accessMode":"full-access","reasoningEffort":"high"})).unwrap()).unwrap();
    #[cfg(windows)]
    let (name, script) = (
        "swarm.cmd",
        r#"@echo off
findstr /C:"You are a delegated subagent" >nul
if not errorlevel 1 goto worker
call sietch-bridge swarm spawn --prompt first --profile power >nul || exit /b 1
call sietch-bridge swarm spawn --prompt second >nul || exit /b 1
call sietch-bridge swarm wait --timeout 15 >"%~dp0result.json" || exit /b 1
goto done
:worker
echo {"type":"item.completed","item":{"type":"agent_message","text":"verified"}}
:done
echo {"type":"turn.completed"}
exit /b 0
"#,
    );
    #[cfg(unix)]
    let (name, script) = (
        "swarm",
        r#"#!/bin/sh
set -e
if grep 'You are a delegated subagent' >/dev/null; then
 echo '{"type":"item.completed","item":{"type":"agent_message","text":"verified"}}'
else
 sietch-bridge swarm spawn --prompt first --profile power >/dev/null
 sietch-bridge swarm spawn --prompt second >/dev/null
 sietch-bridge swarm wait --timeout 15 >"$(dirname "$0")/result.json"
fi
echo '{"type":"turn.completed"}'
"#,
    );
    let path = tmp.path().join(name);
    std::fs::write(&path, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    settings
        .update(SettingsUpdate {
            codex_path: Some(path.to_string_lossy().into()),
            ..Default::default()
        })
        .unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Backend::start(
        store,
        settings,
        Arc::new(move |e| {
            let _ = tx.send(json!(e));
        }),
    )
    .await
    .unwrap();
    let lead = app
        .run(
            b.space_dir.clone(),
            "lead".into(),
            None,
            Default::default(),
            AgentRunOptions {
                blind_mode: true,
                access_mode: Some(AgentAccessMode::Default),
                ..Default::default()
            },
        )
        .unwrap();
    let mut started = vec![];
    loop {
        let e = tokio::time::timeout(std::time::Duration::from_secs(35), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_ne!(e["kind"], "error", "{e}");
        if e["kind"] == "started" && e["runId"] != lead {
            assert_eq!(e["parentRunId"], lead);
            assert_eq!(e["rootRunId"], lead);
            assert_eq!(e["provider"], "codex");
            started.push(e["runId"].clone());
        }
        if e["kind"] == "finished" && e["runId"] == lead {
            break;
        }
    }
    assert_eq!(started.len(), 2);
    let result: Value =
        serde_json::from_slice(&std::fs::read(tmp.path().join("result.json")).unwrap()).unwrap();
    assert_eq!(result["timedOut"], false);
    let workers = result["workers"].as_array().unwrap();
    assert_eq!(workers.len(), 2);
    for w in workers {
        assert!(started.contains(&w["runId"]));
        assert!(
            runs::get(&b.space_dir, w["runId"].as_str().unwrap())
                .unwrap()
                .blind_mode
        );
        assert_eq!(
            runs::get(&b.space_dir, w["runId"].as_str().unwrap())
                .unwrap()
                .access_mode,
            Some(AgentAccessMode::Default)
        );
        assert_eq!(w["status"], "done");
        assert_eq!(w["responseText"], "verified");
    }
    let status = reqwest::Client::new()
        .get(format!("{}/swarm/status?runId={lead}", app.url))
        .bearer_auth(&app.token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(status["workers"].as_array().unwrap().len(), workers.len());
    for (poll, result) in status["workers"].as_array().unwrap().iter().zip(workers) {
        assert!(poll.get("responseText").is_none());
        assert_eq!(poll["id"], result["runId"]);
        assert_eq!(poll["logPath"], result["logPath"]);
        assert!(Path::new(result["logPath"].as_str().unwrap()).is_file());
        assert!(poll["elapsedMs"].is_number());
    }
}

#[test]
fn section_placement_wraps_expands_and_keeps_unrelated_cards_outside() {
    let (_tmp, store, b, _) = fixture();
    let d = &b.space_dir;
    let image = Path::new(&b.scratch_dir).join("sample.png");
    let add = |opt| store.file(d, &image, opt).unwrap();
    let parent = add(Import::default());
    let section = |id: &str, x, w, h| {
        store
            .section(
                d,
                Move {
                    id: id.into(),
                    x,
                    y: 0.,
                    w: Some(w),
                    h: Some(h),
                },
                id.into(),
                None,
            )
            .unwrap()
    };
    section("outer", -2000., 1800., 1500.);
    section("inner", 32., parent.w + 100., parent.h + 100.);
    section("other", 2100., 160., 120.);
    let child = add(Import {
        parent_ids: Some(vec![parent.id.clone()]),
        ..Default::default()
    });
    assert!(child.y >= parent.y + parent.h + 32.);
    let explicit = add(Import {
        section_id: Some("other".into()),
        parent_ids: Some(vec![parent.id]),
        ..Default::default()
    });
    let independent = add(Import::default());
    let board = store.board(d).unwrap();
    for (id, card) in [("inner", child), ("other", explicit)] {
        let s = board.sections.iter().find(|s| s.id == id).unwrap();
        assert!(card.x >= s.x + 32. && card.y >= s.y + 32.);
        assert!(card.x + card.w + 32. <= s.x + s.w && card.y + card.h + 32. <= s.y + s.h);
    }
    for s in board.sections {
        assert!(
            independent.x >= s.x + s.w
                || independent.y >= s.y + s.h
                || independent.x + independent.w <= s.x
                || independent.y + independent.h <= s.y
        );
    }
}

#[test]
fn pasted_images_stay_in_scratch_and_validate_content_and_containment() {
    let (tmp, store, b, changes) = fixture();
    let d = &b.space_dir;
    let png = std::fs::read(Path::new(&b.scratch_dir).join("sample.png")).unwrap();
    let before = changes.lock().unwrap().len();
    let paste = |data: &[u8]| store.save_pasted_image(d, Some("../../bad.jpg"), "image/png", data);
    for invalid in [&[][..], b"bad", &vec![0; 16 * 1024 * 1024 + 1]] {
        assert!(paste(invalid).is_err());
    }
    assert!(store
        .save_pasted_image(d, None, "image/jpeg", &png)
        .is_err());
    let file = paste(&png).unwrap();
    assert!(
        file.is_media
            && file.relative_path.starts_with("scratch/pasted-")
            && file.name.ends_with(".png")
    );
    assert_eq!(file.scope, "scratch");
    assert_eq!(file.size_bytes, png.len() as u64);
    assert_eq!(std::fs::read(&file.file_path).unwrap(), png);
    assert_eq!(store.board(d).unwrap().seq, b.seq);
    assert_eq!(changes.lock().unwrap().len(), before);
    assert_eq!(std::fs::read_dir(&b.assets_dir).unwrap().count(), 0);
    assert_eq!(
        codex::validated_images(d, &[file.relative_path]).unwrap(),
        [file.file_path]
    );
    std::fs::write(tmp.path().join("outside.png"), png).unwrap();
    assert!(codex::validated_images(d, &["../outside.png".into()]).is_err());
    assert!(codex::validated_images(d, &["missing.png".into()]).is_err());
}

#[test]
fn harness_settings_roundtrip_and_compaction() {
    let (tmp, _, b, _) = fixture();
    let s = Settings::new(tmp.path().into());
    std::fs::write(tmp.path().join("settings.json"), "{}").unwrap();
    assert!(s.config().unwrap().context_window_overrides.is_empty());
    let update = |key: &str, n: u64| {
        s.update(SettingsUpdate {
            context_window_overrides: Some([(key.into(), n)].into()),
            custom_harness_prompt: Some(format!("  {}  ", "w".repeat(8001))),
            ..Default::default()
        })
    };
    for (key, n) in [(" ", 10000), ("m", 9999), ("m", 10000001)] {
        assert!(update(key, n).is_err());
    }
    update(" m ", 10000).unwrap();
    let p:AgentProfile=serde_json::from_value(json!({"id":"","name":"Writer","provider":"codex","model":"m","accessMode":"plan","reasoningEffort":"high","contextWindow":10000000})).unwrap();
    let mut invalid = p.clone();
    invalid.context_window = Some(9999);
    assert!(s.upsert_profile(invalid).is_err());
    s.upsert_profile(p).unwrap();
    let cfg = s.config().unwrap();
    assert_eq!(cfg.context_window_overrides["m"], 10000);
    assert_eq!(cfg.agent_profiles[0].context_window, Some(10000000));
    let mut cleared = cfg.agent_profiles[0].clone();
    cleared.context_window = None;
    s.upsert_profile(cleared).unwrap();
    let saved = s.config().unwrap();
    assert_eq!(saved.agent_profiles[0].context_window, None);
    assert_eq!(saved.context_window_overrides["m"], 10000);
    assert_eq!(cfg.custom_harness_prompt, "w".repeat(8000));
    for (resume, summary, expected) in [
        (false, None, true),
        (true, None, true),
        (true, Some("restored"), true),
    ] {
        let (msg, _) = codex::context(
            &b,
            &Default::default(),
            &[],
            &[],
            false,
            false,
            "go",
            &s,
            resume,
            &Default::default(),
            summary,
            None,
            Some("role"),
            AgentProvider::Codex,
            &mut Default::default(),
        );
        assert_eq!(
            msg.contains(&format!(
                "Custom workspace instructions:\n{}\n",
                "w".repeat(8000)
            )),
            expected
        );
        if !resume {
            assert!(msg.find("Custom workspace").unwrap() < msg.find("Role instructions").unwrap());
        }
    }
}

#[tokio::test]
async fn claude_steering_delivers_two_messages_and_closes_stdin_on_shutdown() {
    use std::time::Duration;
    let (tmp, store, b, _) = fixture();
    let settings = Settings::new(tmp.path().into());
    let script = r#"import json, sys, pathlib
def message():
    v=json.loads(sys.stdin.readline())
    assert v["type"]=="user" and v["message"]["role"]=="user"
    return v["message"]["content"]
first=message()
assert "initial" in first[0]["text"] and "sample.png" in first[0]["text"] and first[1]["type"]=="image"
print(json.dumps(dict(type="system",subtype="init",session_id="ready")),flush=True)
second=message()
assert "follow up" in second[0]["text"] and second[1]["type"]=="image"
print(json.dumps(dict(type="result",result="done")),flush=True)
assert sys.stdin.read()==""
pathlib.Path("clean-exit").touch()
"#;
    #[cfg(windows)]
    let path = {
        let path = tmp.path().join("mock.cmd");
        std::fs::write(tmp.path().join("mock.py"), script).unwrap();
        std::fs::write(&path, "@echo off\r\npython -u \"%~dp0mock.py\"\r\n").unwrap();
        path
    };
    #[cfg(unix)]
    let path = {
        use std::os::unix::fs::PermissionsExt;
        let path = tmp.path().join("mock");
        std::fs::write(&path, format!("#!/usr/bin/env python3\n{script}")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        path
    };
    settings
        .update(SettingsUpdate {
            claude_path: Some(path.to_string_lossy().into_owned()),
            ..Default::default()
        })
        .unwrap();
    let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let app = Backend::start(
        store,
        settings,
        Arc::new(move |e| {
            let _ = tx.send(e);
        }),
    )
    .await
    .unwrap();
    let steer = |id: &str| {
        app.steer_agent(id, "follow up".into(), vec!["scratch/sample.png".into()])
            .unwrap()
    };
    assert_eq!(steer("none").reason.as_deref(), Some("not_running"));
    assert!(app.steer_agent("none", " ".into(), vec![]).is_err());
    let (tx, _rx) = tokio::sync::oneshot::channel();
    app.begin_run(
        RunLogEntry {
            run_id: "other".into(),
            space_dir: b.space_dir.clone(),
            ..Default::default()
        },
        tx,
    )
    .unwrap();
    assert_eq!(steer("other").reason.as_deref(), Some("unsupported"));
    app.runs.lock().unwrap().get_mut("other").unwrap().steer_tx =
        Some(tokio::sync::mpsc::unbounded_channel().0);
    assert_eq!(steer("other").reason.as_deref(), Some("closed"));
    app.cancel("other");
    let run = app
        .run(
            b.space_dir.clone(),
            "initial".into(),
            None,
            Default::default(),
            AgentRunOptions {
                provider: Some(AgentProvider::Claude),
                extra_images: vec!["scratch/sample.png".into()],
                ..Default::default()
            },
        )
        .unwrap();
    let mut delivered = false;
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match events.recv().await.unwrap() {
                AgentEvent::Thread { run_id, .. } if run_id == run => {
                    assert!(steer(&run).delivered);
                }
                AgentEvent::UserSteered { run_id, text } => {
                    assert_eq!(run_id, run);
                    assert_eq!(text, "follow up");
                    delivered = true;
                }
                AgentEvent::Error {
                    run_id, message, ..
                } if run_id == run => panic!("{message}"),
                AgentEvent::Finished { run_id, .. } if run_id == run => break,
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    let marker = Path::new(&b.space_dir).join("clean-exit");
    assert!(delivered && !marker.exists());
    assert_eq!(steer(&run).reason.as_deref(), Some("not_running"));
    app.shutdown().await;
    assert!(marker.exists());
}

#[test]
fn native_helper_materialization() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    let native = tmp.path().join("built");
    let installed = bin.join(helper::NATIVE);
    std::fs::write(&native, "v1").unwrap();
    helper::materialize(&bin, None).unwrap();
    assert_ne!(std::fs::read(bin.join("sietch-bridge")).unwrap(), b"v1");
    assert_eq!(bin.join("sietch-bridge.cmd").exists(), cfg!(windows));

    helper::materialize(&bin, Some(&native)).unwrap();
    assert_eq!(std::fs::read(&installed).unwrap(), b"v1");
    #[cfg(windows)]
    {
        assert!(!bin.join("sietch-bridge.cmd").exists());
        let shim = std::fs::read_to_string(bin.join("sietch-bridge")).unwrap();
        assert_eq!(shim, helper::SHIM);
        assert!(shim.contains("/sietch-bridge.exe\"") && !shim.contains("powershell"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&installed).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }

    // Unchanged content is not rewritten, changed content of equal size is.
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let file = std::fs::File::options()
        .write(true)
        .open(&installed)
        .unwrap();
    file.set_modified(old).unwrap();
    drop(file);
    let modified = || std::fs::metadata(&installed).unwrap().modified().unwrap();
    helper::materialize(&bin, Some(&native)).unwrap();
    assert_eq!(modified(), old);
    std::fs::write(&native, "v2").unwrap();
    helper::materialize(&bin, Some(&native)).unwrap();
    assert_eq!(std::fs::read(&installed).unwrap(), b"v2");
    assert_ne!(modified(), old);

    // A missing native build falls back to scripts, without a stale .exe shadowing them.
    helper::materialize(&bin, Some(&tmp.path().join("missing"))).unwrap();
    assert_ne!(std::fs::read(bin.join("sietch-bridge")).unwrap(), b"v2");
    #[cfg(windows)]
    assert!(!installed.exists() && bin.join("sietch-bridge.cmd").exists());
}

#[cfg(windows)]
#[test]
fn native_helper_replaces_running_exe() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    let native = tmp.path().join("built.exe");
    let system = std::env::var("SystemRoot").unwrap();
    std::fs::copy(Path::new(&system).join("System32/PING.EXE"), &native).unwrap();
    helper::materialize(&bin, Some(&native)).unwrap();
    let mut running = std::process::Command::new(bin.join(helper::NATIVE))
        .args(["-n", "30", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::fs::write(&native, "v2").unwrap();
    let result = helper::materialize(&bin, Some(&native));
    let still_running = running.try_wait().unwrap().is_none();
    running.kill().unwrap();
    running.wait().unwrap();
    result.unwrap();
    assert!(still_running);
    assert_eq!(std::fs::read(bin.join(helper::NATIVE)).unwrap(), b"v2");
}

#[tokio::test]
async fn session_slot_rebinds_runs() {
    let (tmp, store, b, _) = fixture();
    let second = store
        .open(&tmp.path().join("second"), Some("Second".into()))
        .unwrap();
    let events = Arc::new(Mutex::new(vec![]));
    let sink = events.clone();
    let app = Backend::start(
        store,
        Settings::new(tmp.path().into()),
        Arc::new(move |e| sink.lock().unwrap().push(json!(e))),
    )
    .await
    .unwrap();
    let begin = |run: &str, dir: &str, parent: Option<&str>| {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.begin_run(
            RunLogEntry {
                run_id: run.into(),
                space_dir: dir.into(),
                parent_run_id: parent.map(Into::into),
                ..Default::default()
            },
            tx,
        )
        .unwrap();
        rx
    };
    // Turn 1 is still active, so a stale runId would silently hit the wrong run.
    let _turn1 = begin("turn1", &b.space_dir, None);
    let _worker1 = begin("worker1", &b.space_dir, Some("turn1"));
    let _turn2 = begin("turn2", &second.space_dir, None);
    let _worker2 = begin("worker2", &second.space_dir, Some("turn2"));
    let client = reqwest::Client::new();
    let call = |method: &str, route: &str, slot: Option<&str>, body: Value| {
        let mut req = client
            .request(method.parse().unwrap(), format!("{}{route}", app.url))
            .bearer_auth(&app.token);
        if let Some(slot) = slot {
            req = req.header("X-Sietch-Slot", slot);
        }
        if method != "GET" {
            req = req.json(&body);
        }
        async move {
            let res = req.send().await.unwrap();
            let status = res.status().as_u16();
            let text = res.text().await.unwrap();
            (
                status,
                serde_json::from_str::<Value>(&text).unwrap_or(json!(text)),
            )
        }
    };
    let context = |slot| call("GET", "/context?runId=turn1", slot, Value::Null);

    let first = app.bind_slot("s".into(), "turn1".into(), b.space_dir.clone());
    assert_eq!(context(Some("s")).await.1["spaceDir"], b.space_dir);
    let guard = app.bind_slot("s".into(), "turn2".into(), second.space_dir.clone());
    // The previous turn's guard must not unbind the new turn, even for the same run.
    drop(first);
    assert_eq!(context(Some("s")).await.1["spaceDir"], second.space_dir);
    assert_eq!(context(None).await.1["spaceDir"], b.space_dir);
    assert_eq!(context(Some("other")).await.0, 403);
    assert_eq!(
        call("GET", "/context?runId=missing", None, Value::Null)
            .await
            .0,
        403
    );

    let root = app.settings.dir().join("skills");
    skills::save(
        &root,
        Some(&second.space_dir),
        SkillScope::Space,
        "demo",
        "slot body",
    )
    .unwrap();
    let (_, index) = call("GET", "/skills?runId=turn1", Some("s"), Value::Null).await;
    assert_eq!(index[0]["slug"], "demo");
    let (_, detail) = call("GET", "/skills/demo?runId=turn1", Some("s"), Value::Null).await;
    assert_eq!(detail["content"], "slot body");
    assert_eq!(
        call("GET", "/skills/demo?runId=turn1", None, Value::Null)
            .await
            .0,
        404
    );
    // Every write below names the stale run and space.
    let stale = |mut body: Value| {
        body["runId"] = json!("turn1");
        body["spaceDir"] = json!(b.space_dir);
        body
    };
    let post = |route: &'static str, body: Value| call("POST", route, Some("s"), stale(body));
    let (_, pending) = post("/pending", json!({"label":"p"})).await;
    let pid = pending["pendingId"].as_str().unwrap().to_owned();
    let owner = || app.pending_run(&second.space_dir, &pid);
    assert_eq!(owner().as_deref(), Some("turn2"));
    assert_eq!(app.pending_run(&b.space_dir, &pid), None);
    let progress = format!("/pending/{pid}/progress");
    assert_eq!(
        call("POST", &progress, Some("s"), stale(json!({"percent":5})))
            .await
            .0,
        200
    );
    image::RgbaImage::new(4, 2)
        .save(Path::new(&second.scratch_dir).join("out.png"))
        .unwrap();
    let (status, card) = post("/commit", json!({"path":"scratch/out.png","pendingId":pid})).await;
    assert_eq!(status, 200, "{card}");
    assert_eq!(card["recipe"]["runId"], "turn2");
    assert_eq!(owner(), None);
    assert_eq!(post("/note", json!({"text":"n"})).await.0, 200);
    assert_eq!(post("/sections", json!({"title":"t"})).await.0, 200);
    let moves = json!({"artifacts":[{"id":card["id"],"x":7,"y":8}]});
    assert_eq!(post("/canvas/move", moves).await.0, 200);
    // Fails without a network call, after announcing the pending card.
    let body = json!({"prompt":"generated","modelId":"missing:model"});
    assert_eq!(post("/generate", body).await.0, 400);
    {
        let events = events.lock().unwrap();
        let card = events.iter().find(|e| e["label"] == "generated").unwrap();
        assert_eq!(card["runId"], "turn2");
        assert_eq!(card["spaceDir"], second.space_dir);
    }
    let doc = "/docs/glsl/slot.txt";
    let written = call("PUT", doc, Some("s"), stale(json!({"content":"x"}))).await;
    assert_eq!(written.0, 200, "{}", written.1);
    assert!(Path::new(&second.space_dir)
        .join("docs/glsl/slot.txt")
        .is_file());
    let board = app.store.board(&second.space_dir).unwrap();
    assert_eq!((board.notes.len(), board.sections.len()), (1, 1));
    assert_eq!(board.artifacts[0].x, 7.);
    let untouched = app.store.board(&b.space_dir).unwrap();
    assert!(untouched.artifacts.is_empty() && untouched.notes.is_empty());
    assert!(untouched.sections.is_empty());

    enable_swarm(&app.settings);
    let (_, status) = call("GET", "/swarm/status?runId=turn1", Some("s"), Value::Null).await;
    assert_eq!(status["workers"][0]["runId"], "worker2");
    // Resident processes may send no runId at all.
    let stop = |id: &str| call("POST", "/swarm/stop", Some("s"), json!({"workerId":id}));
    assert_eq!(stop("worker1").await.0, 404);
    assert_eq!(stop("worker2").await.0, 200);

    let again = app.bind_slot("s".into(), "turn2".into(), second.space_dir.clone());
    drop(guard);
    assert_eq!(context(Some("s")).await.1["spaceDir"], second.space_dir);
    drop(again);
    assert!(app.slots.lock().unwrap().is_empty());
    assert_eq!(context(Some("s")).await.0, 403);
    assert_eq!(stop("worker2").await.0, 403);
}
mod codex_server;

#[test]
fn skills_progressive_prompt() {
    let (tmp, _store, b, _) = fixture();
    let settings = Settings::new(tmp.path().into());
    let g = settings.dir().join("skills");
    let d = skills::save(
        &g,
        None,
        SkillScope::Global,
        "paint",
        "---\ndescription: Short\n---\nPrivate body",
    )
    .unwrap();
    let mut snapshot = codex::Announcement::default();
    let ctx = |prompt: &str, resume, snapshot: &mut codex::Announcement| {
        codex::context(
            &b,
            &Default::default(),
            &[],
            &[],
            false,
            false,
            prompt,
            &settings,
            resume,
            &Default::default(),
            None,
            None,
            None,
            AgentProvider::Codex,
            snapshot,
        )
        .0
    };
    let fresh = ctx("go", false, &mut snapshot);
    assert!(fresh.contains("- paint: Short") && fresh.contains("sietch-bridge skill list"));
    assert!(!fresh.contains("Private body"));
    for prompt in [
        "go",
        "foo/paint https://test/paint /paint/file /painted /missing",
    ] {
        let warm = ctx(prompt, true, &mut snapshot);
        assert!(
            !warm.contains("Available skills")
                && !warm.contains("Invoked skills")
                && !warm.contains("Private body")
        );
    }
    snapshot.compact();
    let restored = ctx("go", true, &mut snapshot);
    assert!(restored.contains("- paint: Short") && restored.contains("sietch-bridge --help"));
    assert_eq!(ctx("go", true, &mut snapshot), "go");
    for resume in [true, false] {
        let msg = ctx("/paint\u{B85C} /paint, /PAINT!", resume, &mut snapshot);
        assert!(msg.contains(&d.entry.path) && msg.contains("Invoked skills:"));
        assert_eq!(msg.matches("Private body").count(), 1);
    }
}

#[tokio::test]
async fn blind_mode_hides_canvas_media_and_prompts_but_preserves_settings() {
    let (tmp, store, board, _) = fixture();
    let a = store.commit(&board.space_dir, "secret.png".into(),
        std::fs::read(Path::new(&board.scratch_dir).join("sample.png")).unwrap(),
        Import {
            label: Some("secret label".into()),
            recipe: Some(ArtifactRecipe {
                prompt: Some("secret prompt".into()),
                summary: Some("secret summary".into()),
                command: Some("secret command".into()),
                model: Some("model-a".into()),
                params: Some(json!({"prompt":"secret","negativePrompt":"secret","seed":42,"steps":20,"cfg":6.5,"loras":["style"]})),
                metadata: Some(json!({"nodes":[{"text":"secret","negative_prompt":"secret","caption":"secret","positive":"secret","negative":"secret","positivePrompt":"secret","sampler":"euler"}]})),
                ..Default::default()
            }),
            ..Default::default()
        }).unwrap();
    let mut b = store.board(&board.space_dir).unwrap();
    b.artifacts[0].thumb_path = Some("secret-thumb.png".into());
    let selection = SelectionSnapshot {
        section_ids: vec![],
        artifact_ids: vec![a.id.clone()],
        ..Default::default()
    };
    let settings = Settings::new(tmp.path().into());
    for resumed in [false, true] {
        let (prompt, images) = codex::context(
            &b,
            &selection,
            &[],
            std::slice::from_ref(&a.file_path),
            true,
            false,
            "settings",
            &settings,
            resumed,
            &Default::default(),
            None,
            Some("secret handoff"),
            None,
            AgentProvider::Codex,
            &mut Default::default(),
        );
        assert!(images.is_empty());
        assert!(prompt.contains("BLIND MODE ACTIVE:"));
        assert!(prompt.contains(r#""blindRedacted":true"#));
        assert!(prompt.contains(&a.id));
        for hidden in [
            "filePath",
            "thumbPath",
            r#""label""#,
            "assetsDir",
            &b.assets_dir,
            "secret",
        ] {
            assert!(!prompt.contains(hidden), "{hidden}");
        }
    }
    let app = Backend::start(store, settings, Arc::new(|_| {}))
        .await
        .unwrap();
    let (tx, _rx) = tokio::sync::oneshot::channel();
    app.begin_run(
        RunLogEntry {
            run_id: "blind".into(),
            space_dir: b.space_dir.clone(),
            blind_mode: true,
            selected_artifact_ids: selection.artifact_ids,
            status: "running".into(),
            ..Default::default()
        },
        tx,
    )
    .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    for suffix in ["", "&all=1", "&all=1&full=1", "&all=true&full=true"] {
        let ctx = client
            .get(format!("{}/context?runId=blind{suffix}", app.url))
            .bearer_auth(&app.token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(ctx["blindMode"], true);
        assert_eq!(ctx.get("assetsDir"), Some(&Value::Null));
        assert!(!ctx.to_string().contains("secret"));
        if suffix == "&all=1" {
            assert!(ctx.get("selectedArtifacts").is_none());
            assert_eq!(ctx["board"]["artifacts"][0]["model"], "model-a");
            assert!(ctx["board"]["artifacts"][0].get("recipe").is_none());
            continue;
        }
        let selected = &ctx["selectedArtifacts"][0];
        assert_eq!(selected["filePath"], "");
        assert_eq!(selected["label"], "");
        assert!(selected["thumbPath"].is_null());
        let recipe = &selected["recipe"];
        assert!(recipe["prompt"].is_null());
        assert_eq!(recipe["model"], "model-a");
        assert_eq!(
            recipe["params"],
            json!({"seed":42,"steps":20,"cfg":6.5,"loras":["style"]})
        );
        assert_eq!(recipe["metadata"], json!({"nodes":[{"sampler":"euler"}]}));
        if !suffix.is_empty() {
            assert!(ctx["board"]["assetsDir"].is_null());
            assert_eq!(&ctx["board"]["artifacts"][0], selected);
        }
    }
    assert_eq!(
        app.store.board(&b.space_dir).unwrap().artifacts[0].file_path,
        a.file_path
    );
}

#[tokio::test]
async fn harness_preview_and_turn_deltas() {
    let (tmp, store, mut board, _) = fixture();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let preview = |blind| {
        app.preview_agent_harness(
            Some(board.space_dir.clone()),
            Some(AgentProvider::Codex),
            None,
            Some(blind),
            None,
        )
        .unwrap()
    };
    let p = preview(false);
    assert_eq!(p.layers.len(), 8);
    assert_eq!(
        p.isolation.iter().map(|i| i.isolated).collect::<Vec<_>>(),
        [true, true, false, false]
    );
    assert_eq!(p.fresh_chars, p.rendered_fresh.chars().count());
    assert!((450..=700).contains(&p.fresh_chars));
    assert_eq!(p.fresh_est_tokens, p.rendered_fresh.len().div_ceil(4));
    assert_eq!((p.resumed_chars, p.resumed_est_tokens), (0, 0));
    assert!(preview(true).rendered_resumed.contains("BLIND MODE ACTIVE"));
    assert!(p.layers.iter().all(
        |l| l.chars == l.content.chars().count() && l.est_tokens == l.content.len().div_ceil(4)
    ));
    board.artifacts.push(CanvasArtifact {
        id: "image".into(),
        label: Some("hidden".into()),
        ..Default::default()
    });
    board.notes.push(CanvasNote {
        id: "note".into(),
        text: "abc".into(),
        ..Default::default()
    });
    let mut snapshot = codex::Announcement::default();
    let mut turn = |resume, selection: &SelectionSnapshot, role: Option<&str>, blind| {
        codex::context(
            &board,
            selection,
            &[],
            &[],
            blind,
            false,
            "go",
            &app.settings,
            resume,
            &Default::default(),
            None,
            None,
            role,
            AgentProvider::Codex,
            &mut snapshot,
        )
        .0
    };
    let empty = SelectionSnapshot::default();
    assert_eq!(
        turn(false, &empty, None, false),
        format!("{}\nUser request:\ngo", p.rendered_fresh)
    );
    let warm = turn(true, &empty, None, false);
    assert_eq!(warm, "go");
    assert!(!warm.contains("SIETCH_RUN_ID"));
    let selected = SelectionSnapshot {
        section_ids: vec![],
        artifact_ids: vec!["image".into()],
        note_ids: vec!["note".into()],
    };
    let change = turn(true, &selected, None, false);
    assert!(change.contains("Selected artifacts:") && change.contains("Selected notes:"));
    assert_eq!(turn(true, &selected, None, false), "go");
    let clear = turn(true, &empty, None, false);
    assert!(
        clear.contains("Selected artifacts: cleared") && clear.contains("Selected notes: cleared")
    );
    assert!(turn(true, &empty, Some("Writer"), false).contains("Writer"));
    assert_eq!(turn(true, &empty, Some("Writer"), false), "go");
    assert_eq!(
        turn(true, &empty, Some("Editor"), false),
        "Role instructions:\nEditor\n\nUser request:\ngo"
    );
    app.settings
        .update(SettingsUpdate {
            custom_harness_prompt: Some("한".repeat(8001)),
            ..Default::default()
        })
        .unwrap();
    let updated = turn(true, &empty, Some("Editor"), false);
    assert_eq!(updated.matches('한').count(), 8000);
    assert!(!updated.contains("Editor"));
    app.settings
        .update(serde_json::from_value(json!({"harness": {
            "corePromptOverride": "  revised  ", "includeBridgeGuide": false, "isolateCli": false
        }})).unwrap())
        .unwrap();
    assert_eq!(
        turn(true, &empty, Some("Editor"), false),
        "revised\n\nUser request:\ngo"
    );
    assert_eq!(turn(true, &empty, Some("Editor"), false), "go");
    let blind = turn(true, &selected, None, true);
    assert!(blind.contains("BLIND MODE ACTIVE") && !blind.contains("\"label\""));
    assert!(turn(true, &selected, None, true).contains("BLIND MODE ACTIVE"));
    assert_eq!(
        preview(false)
            .isolation
            .iter()
            .map(|i| i.isolated)
            .collect::<Vec<_>>(),
        [true, true, false, false]
    );
    assert!(preview(false).rendered_fresh.contains("--help"));
}

#[test]
fn isolated_cli_uses_only_account_auth_and_preserves_source() {
    use std::fs;
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("source");
    fs::create_dir(&src).unwrap();
    for file in ["config.toml", "AGENTS.md", "auth.json"] {
        fs::write(src.join(file), file).unwrap();
    }
    let mut a = settings::Config::default()
        .default_account(AgentProvider::Codex)
        .clone();
    a.config_dir = Some(src.to_string_lossy().into());
    let mut cmd = tokio::process::Command::new("unused");
    a.apply_agent(&mut cmd, tmp.path(), true).unwrap();
    let home = tmp.path().join("runtime/codex-isolated").join(&a.id);
    assert_eq!(
        fs::read_to_string(home.join("auth.json")).unwrap(),
        "auth.json"
    );
    assert!(!home.join("AGENTS.md").exists());
    let cfg = fs::read_to_string(home.join("config.toml")).unwrap();
    assert!(
        cfg.contains("project_doc_max_bytes = 0")
            && cfg.contains("use_memories = false")
            && !cfg.contains("mcp_servers")
    );
    assert_eq!(
        fs::read_to_string(src.join("config.toml")).unwrap(),
        "config.toml"
    );
    fs::write(src.join("auth.json"), "updated").unwrap();
    a.apply_agent(&mut cmd, tmp.path(), true).unwrap();
    assert_eq!(
        fs::read_to_string(home.join("auth.json")).unwrap(),
        "updated"
    );
    fs::remove_file(src.join("auth.json")).unwrap();
    a.apply_agent(&mut cmd, tmp.path(), true).unwrap();
    assert!(!home.join("auth.json").exists());
    let mut args = vec![];
    claude::isolate_args(&mut args, true);
    assert!(args.windows(2).any(|w| w == ["--setting-sources", ""]));
    assert!(args
        .windows(2)
        .any(|w| w == ["--mcp-config", r#"{"mcpServers":{}}"#]));
    for flag in ["--strict-mcp-config", "--disable-slash-commands"] {
        assert!(args.iter().any(|a| a == flag));
    }
    assert!(!args.iter().any(|a| a == "--bare"));
    let settings: Value = serde_json::from_str(&args[1]).unwrap();
    assert_eq!(settings["disableAllHooks"], true);
    assert_eq!(settings["fastMode"], true);
    assert_eq!(settings["claudeMdExcludes"], json!(["**/*"]));
}

#[test]
fn storage_duplicates_and_job_age() {
    use std::{
        fs,
        time::{Duration, SystemTime},
    };
    let (_tmp, store, b, _) = fixture();
    let scratch = Path::new(&b.scratch_dir);
    let asset = Path::new(&b.assets_dir).join("a");
    fs::write(&asset, "match").unwrap();
    for (name, data) in [("copy", "match"), ("other", "other"), ("small", "a")] {
        fs::write(scratch.join(name), data).unwrap();
    }
    let jobs = scratch.join(".plugin-jobs");
    let old = SystemTime::now() - Duration::from_secs(700);
    for name in ["active", "stale"] {
        let job = jobs.join(name);
        fs::create_dir_all(&job).unwrap();
        let file = fs::File::create(job.join("work")).unwrap();
        file.set_len(5).unwrap();
        if name == "stale" {
            file.set_modified(old).unwrap();
        }
        #[cfg(windows)]
        let dir = {
            use std::os::windows::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .write(true)
                .custom_flags(0x02000000)
                .open(job)
                .unwrap()
        };
        #[cfg(unix)]
        let dir = fs::File::open(job).unwrap();
        dir.set_modified(old).unwrap();
    }
    let d = &b.space_dir;
    let s = store.storage_summary(d).unwrap();
    assert_eq!(s.duplicate_scratch_paths, ["copy"]);
    assert_eq!(
        (
            s.duplicate_scratch_bytes,
            s.plugin_jobs_count,
            s.plugin_jobs_bytes
        ),
        (5, 1, 5)
    );
    fs::write(&asset, "other").unwrap();
    let s = store
        .cleanup_space_caches(
            d,
            CacheCleanupOptions {
                remove_duplicate_scratch: true,
                clear_plugin_jobs: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        scratch.join("copy").exists()
            && !scratch.join("other").exists()
            && scratch.join("small").exists()
    );
    assert!(jobs.join("active/work").exists() && !jobs.join("stale").exists());
    assert_eq!(s.plugin_jobs_count, 0);
}

#[test]
fn storage_orphan_thumbnails() {
    use std::fs;
    let (_tmp, store, b, _) = fixture();
    let thumbs = Path::new(&b.space_dir).join("thumbs");
    fs::create_dir_all(&thumbs).unwrap();
    for file in ["live.jpg", "gone.webp"] {
        fs::write(thumbs.join(file), "123").unwrap();
    }
    store
        .update(&b.space_dir, |board| {
            board.artifacts.push(CanvasArtifact {
                id: "live".into(),
                filename: "live.png".into(),
                ..Default::default()
            });
            Ok(())
        })
        .unwrap();
    let s = store.storage_summary(&b.space_dir).unwrap();
    assert_eq!(
        (
            s.thumbs_count,
            s.thumbs_bytes,
            s.orphan_thumbs_count,
            s.orphan_thumbs_bytes
        ),
        (2, 6, 1, 3)
    );
    let s = store
        .cleanup_space_caches(
            &b.space_dir,
            CacheCleanupOptions {
                prune_orphan_thumbs: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(s.thumbs_count, 1);
    assert!(thumbs.join("live.jpg").exists() && !thumbs.join("gone.webp").exists());
}

#[test]
fn storage_atomic_compression() {
    use std::fs;
    let (_tmp, store, b, events) = fixture();
    let d = &b.space_dir;
    let src = Path::new(&b.assets_dir).join("original.png");
    use image::{
        codecs::png::{CompressionType, FilterType, PngEncoder},
        ImageEncoder,
    };
    PngEncoder::new_with_quality(
        fs::File::create(&src).unwrap(),
        CompressionType::Uncompressed,
        FilterType::NoFilter,
    )
    .write_image(
        &vec![128; 512 * 512 * 3],
        512,
        512,
        image::ExtendedColorType::Rgb8,
    )
    .unwrap();
    let art = CanvasArtifact {
        id: "original".into(),
        filename: "original.png".into(),
        x: 23.,
        y: -45.,
        w: 64.,
        h: 64.,
        recipe: Some(ArtifactRecipe {
            prompt: Some("keep".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    store
        .update(d, |board| {
            board.artifacts.push(art.clone());
            Ok(())
        })
        .unwrap();
    let request = || CompressAssetsRequest {
        artifact_ids: vec![art.id.clone()],
        image_mode: ImageMode::WebpLossless,
        ..Default::default()
    };
    let r = store
        .compress_with(d, request(), |src, out, _, _| {
            fs::copy(src, out)?;
            Ok(())
        })
        .unwrap();
    assert_eq!((r.skipped, r.saved_bytes), (1, 0));
    assert!(src.exists());
    store.fail_next_write(d);
    let r = store
        .compress_with(d, request(), |_, out, _, _| {
            fs::write(out, "tiny")?;
            Ok(())
        })
        .unwrap();
    assert_eq!(r.errors.len(), 1);
    assert_eq!(fs::read_dir(&b.assets_dir).unwrap().count(), 1);
    assert!(src.exists());
    let before = events.lock().unwrap().len();
    let r = if std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok()
    {
        store.compress_space_assets(d, request()).unwrap()
    } else {
        store
            .compress_with(d, request(), |_, out, _, _| {
                image::RgbImage::new(64, 64).save(out)?;
                Ok(())
            })
            .unwrap()
    };
    assert_eq!(r.compressed, 1, "{:?}", r.errors);
    assert!(r.saved_bytes > 0 && !src.exists());
    assert_eq!(events.lock().unwrap().len(), before + 1);
    let a = store.board(d).unwrap().artifacts.remove(0);
    assert_eq!((a.id, a.x, a.y, a.w, a.h), (art.id, 23., -45., 64., 64.));
    assert_eq!(a.recipe.unwrap().prompt.as_deref(), Some("keep"));
    assert_eq!(a.mime_type, "image/webp");
    assert!(image::open(a.file_path).is_ok());
}

#[test]
fn storage_candidate_filters_and_sorting() {
    let (_tmp, store, b, _) = fixture();
    store
        .update(&b.space_dir, |board| {
            for (name, kind, size) in [
                ("image.TIFF", MediaKind::Image, 524288),
                ("tiny.png", MediaKind::Image, 524287),
                ("mask.png", MediaKind::Mask, 524288),
                ("photo.jpg", MediaKind::Image, 524288),
                ("small.webm", MediaKind::Video, 3145727),
                ("large.mkv", MediaKind::Video, 3145728),
                ("compressed.webp", MediaKind::Image, 524288),
            ] {
                std::fs::File::create(Path::new(&b.assets_dir).join(name))?.set_len(size)?;
                board.artifacts.push(CanvasArtifact {
                    id: name.into(),
                    filename: name.into(),
                    media_kind: kind,
                    ..Default::default()
                });
            }
            Ok(())
        })
        .unwrap();
    let s = store.storage_summary(&b.space_dir).unwrap();
    assert_eq!(
        s.compressible_assets
            .into_iter()
            .map(|a| a.filename)
            .collect::<Vec<_>>(),
        ["large.mkv", "image.TIFF"]
    );
}

#[test]
fn storage_ffmpeg_video() {
    use std::process::Command;
    if Command::new("ffmpeg").arg("-version").output().is_err() {
        return;
    }
    let (_tmp, store, b, _) = fixture();
    let src = Path::new(&b.assets_dir).join("clip.mov");
    let made = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=size=640x480:rate=8:duration=1",
            "-c:v",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
        ])
        .arg(&src)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    store
        .update(&b.space_dir, |board| {
            board.artifacts.push(CanvasArtifact {
                id: "clip".into(),
                filename: "clip.mov".into(),
                media_kind: MediaKind::Video,
                ..Default::default()
            });
            Ok(())
        })
        .unwrap();
    let result = store
        .compress_space_assets(
            &b.space_dir,
            CompressAssetsRequest {
                artifact_ids: vec!["clip".into()],
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(result.compressed, 1, "{:?}", result.errors);
    let a = store.board(&b.space_dir).unwrap().artifacts.remove(0);
    assert_eq!(a.mime_type, "video/mp4");
    assert!(!src.exists() && result.saved_bytes > 0);
    assert!(Command::new("ffmpeg")
        .args(["-v", "error", "-xerror", "-i"])
        .arg(a.file_path)
        .args(["-f", "null", "-"])
        .output()
        .unwrap()
        .status
        .success());
}

#[test]
fn creator_guide_is_strictly_opt_in() {
    let (tmp, _, board, _) = fixture();
    let settings = Settings::new(tmp.path().into());
    let mut snapshot = codex::Announcement::default();
    let mut prompt = |resuming, creator| {
        codex::context(
            &board,
            &SelectionSnapshot::default(),
            &[],
            &[],
            false,
            creator,
            "hello",
            &settings,
            resuming,
            &Default::default(),
            None,
            None,
            None,
            AgentProvider::Codex,
            &mut snapshot,
        )
        .0
    };
    assert!(!prompt(false, false).contains("creator runtime"));
    assert_eq!(prompt(true, false), "hello");
    let guide = prompt(true, true);
    assert_eq!(prompt(true, true), "hello");
    for phrase in [
        "creator runtime",
        "creator install",
        "creator reload",
        "creator logs",
        "creator enable",
        "sietch.resizeWidget",
        "plugin.json",
        "topbar-left",
    ] {
        assert!(guide.contains(phrase));
    }
    assert_eq!(prompt(true, false), "hello");
}

#[tokio::test]
async fn creator_routes_and_widget_lifecycle() {
    use std::fs;
    let (tmp, store, b, _) = fixture();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = format!("{}/creator", app.url);
    for (id, creator_mode) in [("ordinary", false), ("author", true)] {
        app.begin_run(
            RunLogEntry {
                run_id: id.into(),
                space_dir: b.space_dir.clone(),
                creator_mode,
                status: "running".into(),
                ..Default::default()
            },
            tokio::sync::oneshot::channel().0,
        )
        .unwrap();
    }
    let runtime = || client.get(format!("{url}/runtime")).bearer_auth(&app.token);
    assert_eq!(
        client
            .get(format!("{url}/runtime?runId=author"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    for path in [
        "runtime",
        "plugins/demo/logs",
        "plugins/install",
        "plugins/demo/reload",
        "plugins/demo/enable",
    ] {
        for suffix in ["", "?runId=ordinary", "?runId=unknown"] {
            let target = format!("{url}/{path}{suffix}");
            let req = if path == "runtime" || path.ends_with("/logs") {
                client.get(target)
            } else {
                client.post(target)
            };
            let res = req.bearer_auth(&app.token).send().await.unwrap();
            assert_eq!(res.status(), 403);
            assert_eq!(
                res.json::<Value>().await.unwrap(),
                json!({"error":"Creator mode is not active for this run"})
            );
        }
    }
    let slot = app.bind_slot("slot".into(), "ordinary".into(), b.space_dir.clone());
    let slot_req = || {
        runtime()
            .header("x-sietch-slot", "slot")
            .header("x-sietch-run-id", "author")
    };
    assert_eq!(slot_req().send().await.unwrap().status(), 403);
    drop(slot);
    assert_eq!(slot_req().send().await.unwrap().status(), 403);
    let _slot = app.bind_slot("slot".into(), "author".into(), b.space_dir.clone());
    let info = runtime()
        .header("x-sietch-slot", "slot")
        .query(&[("runId", "ordinary")])
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(info["sdk"]["version"], 2);
    assert_eq!(
        info["protocol"]["describe"]["request"]["method"],
        "plugin.describe"
    );
    assert_eq!(
        info["protocol"]["action"]["request"]["method"],
        "plugin.action"
    );
    assert_eq!(info["manifestSchema"]["protocolVersion"], 2);
    assert_eq!(info["manifestExample"]["backend"]["type"], "stdio-jsonrpc");
    let dir = Path::new(info["customPluginsDir"].as_str().unwrap()).join("demo");
    fs::create_dir(&dir).unwrap();
    let manifest = dir.join("plugin.json");
    let widget = json!({"id":"bar","title":"Bar","entry":"ui/main.html","width":1,"popover":{"entry":"detail/pop.html","width":600,"height":3}});
    let write = |widgets: Value| {
        fs::write(&manifest,json!({"id":"demo","name":"Demo","protocolVersion":2,"version":"1","backend":{"type":"ui-only"},"widgets":widgets}).to_string()).unwrap()
    };
    write(json!([widget, widget]));
    assert!(app.plugins.install(&dir).await.is_err());
    for (key, value) in [
        ("id", json!("a:b")),
        ("title", json!(" ")),
        ("slot", json!("unknown")),
        ("entry", json!("../bad")),
        ("popover", json!({"entry":"../bad"})),
    ] {
        let mut invalid = widget.clone();
        invalid[key] = value;
        write(json!([invalid]));
        assert!(app.plugins.install(&dir).await.is_err());
    }
    write(
        json!([widget,{"id":"left","title":"Left","slot":"topbar-left","entry":"ui/main.html","width":370}]),
    );
    for (folder, file) in [("ui", "main.html"), ("detail", "pop.html")] {
        fs::create_dir(dir.join(folder)).unwrap();
        fs::write(dir.join(folder).join(file), file).unwrap();
    }
    let post = |path: &str, body: Value| {
        let request = client
            .post(format!("{url}/plugins/{path}?runId=author"))
            .bearer_auth(&app.token)
            .json(&body);
        async move {
            let data = request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            assert!(data.get("config").is_none() && !data.to_string().contains("private-value"));
            data
        }
    };
    let installed = post("install", json!({"path":dir})).await;
    assert_eq!(installed["reloadSeq"], 1);
    let bar = &installed["widgets"][0];
    assert_eq!(bar["id"], "widget:demo:bar");
    assert_eq!(bar["slot"], "topbar-right");
    assert_eq!(bar["width"], 28);
    assert_eq!(installed["widgets"][1]["width"], 360);
    assert_eq!(
        bar["popover"],
        json!({"entry":"detail/pop.html","width":520,"height":120})
    );
    for (popover, file) in [(false, "main.html"), (true, "pop.html")] {
        let asset = app.widget_url("demo", "bar", popover).unwrap();
        assert!(asset.ends_with("&rev=1") && !asset.contains(&app.token));
        let (base, _) = asset.split_once('?').unwrap();
        assert_eq!(
            client
                .get(format!("{base}?token=wrong"))
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
        assert_eq!(
            client
                .get(asset)
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            file
        );
    }
    assert!(app.widget_url("demo", "left", true).is_err());
    assert_eq!(post("demo/reload", json!({})).await["reloadSeq"], 2);
    app.plugins
        .update_config("demo", json!({"key":"private-value"}))
        .await
        .unwrap();
    let before = app.plugins.info("demo").unwrap().reload_seq;
    assert_eq!(
        post("install", json!({"path":dir})).await["reloadSeq"],
        before + 1
    );
    let data = runtime()
        .header("x-sietch-run-id", "author")
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(data["plugins"][0]["widgets"][0], *bar);
    assert!(
        data["plugins"][0].get("config").is_none() && !data.to_string().contains("private-value")
    );
    assert_eq!(
        post("demo/enable", json!({"enabled":false})).await["enabled"],
        false
    );
    assert!(app.widget_url("demo", "bar", false).is_err());
    post("demo/enable", json!({"enabled":true})).await;
    fs::write(manifest, "invalid").unwrap();
    assert!(post("demo/reload", json!({})).await["error"].is_string());
    let logs = client
        .get(format!("{url}/plugins/demo/logs?runId=author"))
        .bearer_auth(&app.token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(logs["pluginId"], "demo");
    assert!(logs["logs"][0].is_string());
    app.cancel("author");
    assert_eq!(slot_req().send().await.unwrap().status(), 403);
}

#[test]
fn section_growth_avoids_sibling_below() {
    let (_tmp, store, b, _) = fixture();
    let d = &b.space_dir;
    let image = Path::new(&b.scratch_dir).join("sample.png");
    let add = |opt| store.file(d, &image, opt).unwrap();
    let parent = add(Import::default());
    let height = parent.h + 128.;
    for (id, y) in [("a", 0.), ("b", height + 32.)] {
        store
            .section(
                d,
                Move {
                    id: id.into(),
                    x: 0.,
                    y,
                    w: Some(parent.w + 128.),
                    h: Some(height),
                },
                id.into(),
                None,
            )
            .unwrap();
    }
    let below = add(Import {
        section_id: Some("b".into()),
        ..Default::default()
    });
    let child = add(Import {
        parent_ids: Some(vec![parent.id]),
        ..Default::default()
    });
    let board = store.board(d).unwrap();
    assert_eq!(board.sections[0].h, height);
    assert!(child.y >= board.sections[1].y + board.sections[1].h + 32.);
    assert!(child.y > below.y + below.h);
    let explicit = add(Import {
        section_id: Some("a".into()),
        ..Default::default()
    });
    let board = store.board(d).unwrap();
    let a = &board.sections[0];
    assert!(explicit.x >= parent.x + parent.w + 32. && explicit.x + explicit.w + 32. <= a.x + a.w);
    assert!(explicit.y + explicit.h <= a.y + a.h && a.y + a.h + 16. <= board.sections[1].y);
}

#[test]
fn arrange_grid_avoids_other_items_and_reuses_position() {
    let (_tmp, store, b, _) = fixture();
    let d = &b.space_dir;
    let image = Path::new(&b.scratch_dir).join("sample.png");
    let cards: Vec<_> = (0..4)
        .map(|_| store.file(d, &image, Import::default()).unwrap())
        .collect();
    let obstacle = |x| Move {
        id: String::new(),
        x,
        y: 80.,
        w: Some(220.),
        h: Some(400.),
    };
    let other = store
        .section(d, obstacle(600.), "other".into(), None)
        .unwrap();
    let note = store.note(d, obstacle(900.), "note".into()).unwrap();
    let ids = [3, 1, 1, 2].map(|i| cards[i].id.clone());
    let arrange = |id| {
        store
            .arrange_section(
                d,
                id,
                "정리".into(),
                &ids,
                Some(2),
                Some(20.),
                24.,
                None,
                None,
                None,
            )
            .unwrap()
    };
    let (s, count, seq) = arrange(None);
    assert_eq!(count, 3);
    for (x, w) in [
        (other.x, other.w),
        (note.x, note.w),
        (cards[0].x, cards[0].w),
    ] {
        assert!(s.x >= x + w + 64. || s.x + s.w + 64. <= x || s.y >= 544.);
    }
    let board = store.board(d).unwrap();
    assert_eq!(board.seq, seq);
    let a = &board.artifacts;
    assert_eq!((a[3].x, a[3].y), (s.x + 24., s.y + 44.));
    assert_eq!((a[1].x, a[1].y), (a[3].x + a[3].w + 20., a[3].y));
    assert_eq!((a[2].x, a[2].y), (a[3].x, a[3].y + a[3].h + 20.));
    for i in 1..4 {
        assert_eq!((a[i].w, a[i].h), (cards[i].w, cards[i].h));
        assert!(a[i].x + a[i].w <= s.x + s.w && a[i].y + a[i].h <= s.y + s.h);
    }
    let (updated, _, _) = arrange(Some(s.id));
    assert_eq!((updated.x, updated.y), (s.x, s.y));
}

#[tokio::test]
async fn canvas_delete_and_arrange_routes() {
    let (tmp, store, b, changes) = fixture();
    let d = &b.space_dir;
    let image = Path::new(&b.scratch_dir).join("large.png");
    image::RgbImage::new(1200, 800).save(&image).unwrap();
    let card = store.file(d, &image, Import::default()).unwrap();
    let thumb = card.thumb_path.unwrap();
    let note = store
        .note(
            d,
            Move {
                id: "n".into(),
                x: 0.,
                y: 0.,
                w: None,
                h: None,
            },
            "n".into(),
        )
        .unwrap();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let c = reqwest::Client::builder().no_proxy().build().unwrap();
    let post = |p: &str, v: Value| {
        c.post(format!("{}{p}", app.url))
            .bearer_auth(&app.token)
            .json(&v)
            .send()
    };
    assert_eq!(
        post("/canvas/delete", json!({})).await.unwrap().status(),
        400
    );
    assert_eq!(
        post("/sections", json!({"title":"t","arrange":true}))
            .await
            .unwrap()
            .status(),
        400
    );
    let s: Value = post(
        "/sections",
        json!({"title":"t","arrange":true,"artifactIds":[card.id]}),
    )
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(s["title"], "t");
    let seq = app.store.board(d).unwrap().seq;
    let before = changes.lock().unwrap().len();
    assert!(Path::new(&thumb).exists() && Path::new(&card.file_path).exists());
    let result: Value = post(
        "/canvas/delete",
        json!({"artifactIds":[card.id,card.id],"noteIds":[note.id],"sectionIds":[s["id"]]}),
    )
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(
        result,
        json!({"ok":true,"deletedArtifacts":1,"deletedNotes":1,"deletedSections":1,"seq":seq+1})
    );
    assert_eq!(changes.lock().unwrap().len(), before + 1);
    assert!(!Path::new(&thumb).exists() && !Path::new(&card.file_path).exists());
    let b = app.store.board(d).unwrap();
    assert!(b.artifacts.is_empty() && b.notes.is_empty() && b.sections.is_empty());
}

#[cfg(windows)]
#[tokio::test]
async fn fallback_canvas_utf8() {
    use axum::{http::Uri, Json, Router};
    let tmp = tempfile::tempdir().unwrap();
    helper::materialize(&tmp.path().join("bin"), None).unwrap();
    let moves = tmp.path().join("파일·배치.json");
    std::fs::write(
        &moves,
        format!(
            "\u{feff}{}",
            json!({"sections":[{"id":"한글·영상","x":1,"y":2}]})
        ),
    )
    .unwrap();
    let router = Router::new().fallback(|uri: Uri, Json(body): Json<Value>| async move {
        (
            [("content-type", "application/json; charset=utf-8")],
            json!({"request":[uri.path(), body]}).to_string(),
        )
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    for (args, expected) in [
        (
            vec![
                "section",
                "--title",
                "한글·영상",
                "--artifact",
                "a",
                "--arrange",
                "--cols",
                "2",
                "--gap",
                "12.5",
            ],
            json!(["/sections",{"title":"한글·영상","artifactIds":["a"],"arrange":true,"cols":2,"gap":12.5}]),
        ),
        (
            vec![
                "delete",
                "--artifact",
                "a",
                "--note",
                "n",
                "--section",
                "s",
                "--section",
                "t",
            ],
            json!(["/canvas/delete",{"artifactIds":["a"],"noteIds":["n"],"sectionIds":["s","t"]}]),
        ),
        (
            vec!["layout", "--moves-file", moves.to_str().unwrap()],
            json!(["/canvas/move",{"sections":[{"id":"한글·영상","x":1,"y":2}]}]),
        ),
    ] {
        let mut ps = tokio::process::Command::new("powershell.exe");
        ps.creation_flags(0x08000000)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(tmp.path().join("lib/sietch-bridge.ps1"));
        let mut python = tokio::process::Command::new("python");
        python.args(["-c", helper::PYTHON]).env("PYTHONUTF8", "1");
        for mut command in [ps, python] {
            let out = command
                .args(&args)
                .env_remove("SIETCH_RUN_ID")
                .env("SIETCH_API_URL", &url)
                .env("SIETCH_API_TOKEN", "test-token")
                .output()
                .await
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(
                serde_json::from_slice::<Value>(&out.stdout).unwrap()["request"],
                expected
            );
        }
    }
    server.abort();
}

#[test]
fn streaming_mp4_dimensions_faststart_and_moov_at_end() {
    use std::io::{Seek, SeekFrom, Write};
    fn atom(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&((body.len() + 8) as u32).to_be_bytes()[..], name, body].concat()
    }
    // A 64-bit size includes the 16-byte header.
    fn wide_atom(name: &[u8; 4], body_len: u64) -> Vec<u8> {
        [
            &1u32.to_be_bytes()[..],
            name,
            &(body_len + 16).to_be_bytes(),
        ]
        .concat()
    }
    let mut tkhd = vec![0; 84];
    tkhd[3] = 1;
    tkhd[76..80].copy_from_slice(&(2160u32 << 16).to_be_bytes());
    tkhd[80..84].copy_from_slice(&(3840u32 << 16).to_be_bytes());
    let hdlr = atom(b"hdlr", b"\0\0\0\0\0\0\0\0vide");
    let trak = [atom(b"tkhd", &tkhd), atom(b"mdia", &hdlr)].concat();
    let moov = atom(b"moov", &atom(b"trak", &trak));
    let ftyp = atom(b"ftyp", b"isom\0\0\0\0");
    let mdat = atom(b"mdat", &[7; 64]);
    let to_eof = [&[0; 4][..], b"mdat", &[7; 64]].concat();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("clip.mp4");
    let expected = ("video/mp4", 2160, 3840);
    for parts in [
        [&ftyp, &moov, &mdat],
        [&ftyp, &mdat, &moov],
        [&ftyp, &moov, &to_eof],
    ] {
        std::fs::write(&path, parts.map(|p| p.as_slice()).concat()).unwrap();
        assert_eq!(store::media_from_file(&path).unwrap(), expected);
        assert_eq!(
            store::media(&std::fs::read(&path).unwrap()).unwrap(),
            expected
        );
    }

    // A large 64-bit `mdat` in front of `moov` is skipped, not read.
    const BODY: u64 = 100 * 1024 * 1024;
    let mut file = std::fs::File::create(&path).unwrap();
    file.write_all(&ftyp).unwrap();
    file.write_all(&wide_atom(b"mdat", BODY)).unwrap();
    file.seek(SeekFrom::Current(BODY as i64)).unwrap();
    file.write_all(&moov).unwrap();
    drop(file);
    assert_eq!(store::media_from_file(&path).unwrap(), expected);

    // Malformed sizes end the walk instead of looping or overflowing.
    for bad in [
        [&2u32.to_be_bytes()[..], b"free", &[0; 16]].concat(),
        [&1u32.to_be_bytes()[..], b"free", &3u64.to_be_bytes()].concat(),
        [&1u32.to_be_bytes()[..], b"free", &u64::MAX.to_be_bytes()].concat(),
        [&1u32.to_be_bytes()[..], b"free"].concat(),
        atom(b"mdat", &[0; 16]),
    ] {
        std::fs::write(&path, [&ftyp[..], &bad].concat()).unwrap();
        assert!(store::media_from_file(&path).is_err());
    }
}

#[test]
fn streaming_file_commit_and_video_thumbnail() {
    use std::fs;
    let (_tmp, store, b, _) = fixture();
    let d = &b.space_dir;
    let src = Path::new(&b.scratch_dir).join("clip.mp4");

    // Undecodable video: imported without a poster, and not retried on every open.
    let broken = b"\0\0\0\x08ftyp\0\0\0\x08mdat\0\0\0\x08moov";
    fs::write(&src, broken).unwrap();
    let a = store.file(d, &src, Import::default()).unwrap();
    assert_eq!(fs::read(&a.file_path).unwrap(), broken);
    assert!(a.thumb_path.is_none());
    store.open(Path::new(d), None).unwrap();
    assert_eq!(wait_for_backfill(&store, d), 0);
    let fresh = Store::new(Arc::new(|_| {}));
    for _ in 0..2 {
        fresh.open(Path::new(d), None).unwrap();
        assert_eq!(wait_for_backfill(&fresh, d), 1);
    }

    // Rejected sources leave nothing behind in assets/.
    let bad = Path::new(&b.scratch_dir).join("bad.mp4");
    fs::write(&bad, [0; 64]).unwrap();
    assert!(store.file(d, &bad, Import::default()).is_err());
    let opt = Import {
        media_kind: Some(MediaKind::Image),
        ..Default::default()
    };
    assert!(store.file(d, &src, opt).is_err());
    store.fail_next_write(d);
    assert!(store.file(d, &src, Import::default()).is_err());
    assert_eq!(fs::read_dir(&b.assets_dir).unwrap().count(), 1);
    store.edit(d, false, vec![], vec![a.id]).unwrap();

    let made = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi"])
        .args(["-i", "testsrc2=size=720x1280:rate=10:duration=0.5"])
        .args(["-c:v", "mpeg4"])
        .arg(&src)
        .status();
    if !made.is_ok_and(|s| s.success()) {
        eprintln!("ffmpeg unavailable, skipping video thumbnails");
        return;
    }
    let check = |thumb: &str| {
        assert!(thumb.ends_with(".jpg"));
        assert!(fs::read(thumb).unwrap().starts_with(&[0xff, 0xd8, 0xff]));
        assert_eq!(image::image_dimensions(thumb).unwrap(), (432, 768));
    };
    let a = store.file(d, &src, Import::default()).unwrap();
    assert_eq!((a.width, a.height), (720, 1280));
    assert_eq!(fs::read(&a.file_path).unwrap(), fs::read(&src).unwrap());
    let thumb = a.thumb_path.as_deref().expect("video poster expected");
    check(thumb);
    // In-memory commits get one too.
    let bytes = fs::read(&src).unwrap();
    let c = store
        .commit(d, "clip.mp4".into(), bytes, Import::default())
        .unwrap();
    check(c.thumb_path.as_deref().unwrap());

    // A board from before video posters gains them when opened.
    fs::remove_file(thumb).unwrap();
    store.open(Path::new(d), None).unwrap();
    wait_for_backfill(&store, d);
    let board = store.board(d).unwrap();
    check(board.artifacts[0].thumb_path.as_deref().unwrap());
    // Corrupt posters are repaired in place.
    fs::write(thumb, [0x41; 24]).unwrap();
    assert_eq!(
        store.repair_thumbnail(d, &a.id).unwrap().as_deref(),
        Some(thumb)
    );
    check(thumb);

    // A clip with a single frame has nothing at 0.1s.
    let single = Path::new(&b.scratch_dir).join("single.mp4");
    assert!(std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi"])
        .args(["-i", "testsrc2=size=64x48:rate=25"])
        .args(["-frames:v", "1", "-c:v", "mpeg4"])
        .arg(&single)
        .status()
        .unwrap()
        .success());
    let s = store.file(d, &single, Import::default()).unwrap();
    let dims = image::image_dimensions(s.thumb_path.unwrap()).unwrap();
    assert_eq!(dims, (64, 48));
}

#[test]
fn audio_artifact_commit_and_aliases() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let (temp, store, b, _) = fixture();
    let d = &b.space_dir;
    // Mono PCM, 8 kHz, 16 bits, 2000 samples.
    let mut wav = b"RIFF".to_vec();
    wav.extend(4036u32.to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend(8000u32.to_le_bytes());
    wav.extend(16000u32.to_le_bytes());
    wav.extend(b"\x02\0\x10\0data");
    wav.extend(4000u32.to_le_bytes());
    wav.resize(4044, 0);
    let audio = store
        .bytes(
            d,
            "tone.wav".into(),
            "audio/wav".into(),
            STANDARD.encode(&wav),
            Import {
                media_kind: Some(MediaKind::Audio),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(audio.duration_secs, Some(0.25));
    assert_eq!(json!(audio)["durationSecs"], 0.25);
    assert_eq!(json!(audio)["mediaKind"], "audio");
    assert!(store
        .commit(
            d,
            "tone.wav".into(),
            wav,
            Import {
                media_kind: Some(MediaKind::Image),
                ..Default::default()
            }
        )
        .is_err());

    fn atom(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&((body.len() + 8) as u32).to_be_bytes()[..], name, body].concat()
    }
    let track = |kind: &[u8]| {
        atom(
            b"trak",
            &atom(b"mdia", &atom(b"hdlr", &[&[0; 8][..], kind].concat())),
        )
    };
    let mp4 = |brand: &[u8], tracks: &[u8]| {
        [
            atom(b"ftyp", brand),
            atom(b"mdat", &[]),
            atom(b"moov", tracks),
        ]
        .concat()
    };
    let mut artifacts = vec![audio];
    for (ext, mime, data) in [
        ("mp3", "audio/mpeg", b"ID3\x04\0\0\0\0\0\0".to_vec()),
        ("ogg", "audio/ogg", b"OggS".to_vec()),
        ("flac", "audio/flac", b"fLaC".to_vec()),
        ("m4a", "audio/mp4", mp4(b"isom", &track(b"soun"))),
        ("m4a", "audio/mp4", mp4(b"M4A ", &[])),
    ] {
        assert_eq!(store::media(&data).unwrap(), (mime, 320, 112));
        let path = temp.path().join(format!("audio.{ext}"));
        std::fs::write(&path, &data).unwrap();
        assert_eq!(store::media_from_file(&path).unwrap(), (mime, 320, 112));
        let a = store.agent_file(d, &path, Import::default(), None).unwrap();
        assert_eq!(a.mime_type, mime);
        assert!(a.filename.ends_with(&format!(".{ext}")));
        artifacts.push(a);
    }
    let hinted = store
        .commit(d, "hint.m4a".into(), mp4(b"isom", &[]), Import::default())
        .unwrap();
    artifacts.push(hinted);
    let mixed = mp4(b"M4A ", &[track(b"soun"), track(b"vide")].concat());
    assert_eq!(store::media(&mixed).unwrap().0, "video/mp4");
    let path = temp.path().join("video.m4a");
    std::fs::write(&path, mixed).unwrap();
    let video = store.file(d, &path, Import::default()).unwrap();
    assert!(video.media_kind == MediaKind::Video);
    assert!(video.filename.ends_with(".mp4"));
    assert!(json!(video).get("durationSecs").is_none());
    let files = store.list_workspace_files(d).unwrap();
    for a in &artifacts {
        assert!(a.media_kind == MediaKind::Audio);
        assert_eq!((a.width, a.height, a.w, a.h), (320, 112, 320., 112.));
        assert!(a.thumb_path.is_none());
        assert!(files
            .iter()
            .any(|f| f.name == a.filename && f.is_media && f.mime_type == a.mime_type));
    }
    let selection = SelectionSnapshot {
        section_ids: vec![],
        artifact_ids: vec![artifacts[0].id.clone(), video.id, artifacts[1].id.clone()],
        ..Default::default()
    };
    let (prompt, images) = codex::context(
        &store.board(d).unwrap(),
        &selection,
        &[],
        &[],
        false,
        false,
        "go",
        &Settings::new(temp.path().into()),
        false,
        &Default::default(),
        None,
        None,
        None,
        AgentProvider::Codex,
        &mut Default::default(),
    );
    assert!(images.is_empty());
    for key in ["@audio1", "@video1", "@audio2", "durationSecs"] {
        assert!(prompt.contains(key), "{key}");
    }
}

#[tokio::test]
async fn local_only_filters_cached_cloud_generators_before_wake() {
    let (tmp, store, b, _) = fixture();
    let dir = tmp.path();
    mock_manifest(dir);
    std::fs::write(
        dir.join("reference-specs.json"),
        json!([
            {"generatorId":"remote","label":"Remote","cloud":true},
            {"generatorId":"draw","label":"Local"}
        ])
        .to_string(),
    )
    .unwrap();
    let app = Backend::start(store, Settings::new(dir.into()), Arc::new(|_| {}))
        .await
        .unwrap();
    app.plugins.install(dir).await.unwrap();
    app.plugins.stop_all().await;
    app.plugins.start_all().await;
    let d = &b.space_dir;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let get = |path: &str| {
        client
            .get(format!("{}/tools{path}", app.url))
            .bearer_auth(&app.token)
    };
    let remote = format!("{MOCK}:remote");
    assert!(app
        .plugins
        .prompt_summary_for_space(d)
        .unwrap()
        .contains(&remote));
    app.store.set_local_only(d, true).unwrap();
    let summary = app.plugins.prompt_summary_for_space(d).unwrap();
    assert!(
        !summary.contains(&remote)
            && summary.contains("mock_1-a:draw")
            && summary.contains("mock_1-a.echo")
    );
    let tools = get("")
        .send()
        .await
        .unwrap()
        .json::<Vec<Value>>()
        .await
        .unwrap();
    assert!(!tools.iter().any(|t| t["id"] == remote));
    assert!(tools.iter().any(|t| t["id"] == "mock_1-a:draw"));
    assert_eq!(
        get(&format!("/{remote}")).send().await.unwrap().status(),
        404
    );
    let error = app
        .generate(
            d,
            Generate {
                model_id: Some(remote),
                ..Default::default()
            },
            false,
        )
        .await
        .err()
        .unwrap();
    assert_eq!(
        error.to_string(),
        "Cloud models are unavailable in local-only Spaces."
    );
    assert_eq!(app.plugins.info(MOCK).unwrap().status, PluginStatus::Idle);
    app.plugins.stop_all().await;
}

#[tokio::test]
async fn cloud_image_routes_aliases_and_hands_off_keys_only_in_rpc() {
    let (tmp, store, b, _) = fixture();
    let dir = tmp.path();
    let mut manifest = mock_manifest(dir);
    manifest["id"] = json!("cloud-image");
    std::fs::write(dir.join("sietch-plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(
        dir.join("reference-specs.json"),
        json!([{"generatorId":generate::GEMINI,"label":"Plugin Gemini","cloud":true}]).to_string(),
    )
    .unwrap();
    std::fs::write(dir.join("action-specs.json"), "[]").unwrap();
    std::fs::write(dir.join("check-cloud-keys"), "").unwrap();
    std::fs::write(
        dir.join("secrets.json"),
        json!({"geminiApiKey":"mock-google-secret","openaiApiKey":"mock-openai-secret"})
            .to_string(),
    )
    .unwrap();
    let app = Backend::start(store, Settings::new(dir.into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let info = app.plugins.install(dir).await.unwrap();
    assert_eq!(info.status, PluginStatus::Running);
    assert_eq!(info.config, json!({}));
    app.plugins
        .update_config("cloud-image", json!({"googleApiKey":"  "}))
        .await
        .unwrap();
    let d = &b.space_dir;
    let id = format!("cloud-image:{}", generate::GEMINI);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let get = |path: &str| {
        client
            .get(format!("{}{path}", app.url))
            .bearer_auth(&app.token)
    };
    let tools = get("/tools")
        .send()
        .await
        .unwrap()
        .json::<Vec<Value>>()
        .await
        .unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["id"], id);
    assert_eq!(tools[0]["cloud"], true);
    assert_eq!(
        get(&format!("/tools/{}", generate::GEMINI))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["id"],
        id
    );
    let summary = app.tool_context(d, None).1.unwrap();
    assert_eq!(summary.matches(generate::GEMINI).count(), 1);
    assert!(summary.contains(&id));
    for model_id in [None, Some(generate::GEMINI.to_string())] {
        assert_eq!(app.generation_method(model_id.as_deref()), "Plugin Gemini");
        let art = app
            .generate(
                d,
                Generate {
                    model_id,
                    ..Default::default()
                },
                false,
            )
            .await
            .unwrap();
        assert_eq!(art.recipe.unwrap().model.as_deref(), Some(id.as_str()));
    }
    let cache = dir.join("plugin-cache/cloud-image.json");
    let cache_hash = || {
        serde_json::from_slice::<Value>(&std::fs::read(&cache).unwrap()).unwrap()["key"]
            ["config_hash"]
            .clone()
    };
    let original_hash = cache_hash();
    assert!(original_hash.is_array());
    std::fs::write(
        dir.join("secrets.json"),
        json!({"geminiApiKey":"rotated-secret","openaiApiKey":"mock-openai-secret"}).to_string(),
    )
    .unwrap();
    let info = app
        .plugins
        .update_config("cloud-image", json!({"googleApiKey":"mock-google-secret"}))
        .await
        .unwrap();
    assert_eq!(info.status, PluginStatus::Running);
    assert_eq!(info.config, json!({}));
    assert_eq!(cache_hash(), original_hash);
    assert!(!app
        .plugins
        .logs("cloud-image")
        .unwrap()
        .join(" ")
        .contains("mock-google-secret"));
    for file in ["plugins.json", "plugin-cache/cloud-image.json"] {
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        assert!(!text.contains("mock-google-secret") && !text.contains("mock-openai-secret"));
    }
    app.store.set_local_only(d, true).unwrap();
    assert!(app.tool_context(d, None).1.is_none());
    assert_eq!(
        get(&format!("/tools/{}", generate::GEMINI))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        get("/plugins")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!([])
    );
    // A fresh manager has no session overrides. Blank stored keys also mask any
    // developer environment variables, making this cache test deterministic.
    app.plugins.stop_all().await;
    std::fs::remove_file(dir.join("check-cloud-keys")).unwrap();
    let fresh = test_manager(dir);
    fresh.start_all().await;
    assert_eq!(
        fresh.info("cloud-image").unwrap().status,
        PluginStatus::Idle
    );
    fresh.stop_all().await;
    std::fs::write(
        dir.join("secrets.json"),
        json!({"geminiApiKey":"","openaiApiKey":"mock-openai-secret"}).to_string(),
    )
    .unwrap();
    fresh.start_all().await;
    assert_eq!(
        fresh.info("cloud-image").unwrap().status,
        PluginStatus::Running
    );
    assert_ne!(cache_hash(), original_hash);
    fresh.stop_all().await;
    app.plugins.set_enabled("cloud-image", false).await.unwrap();
    app.store.set_local_only(d, false).unwrap();
    assert!(app.cloud_models(d).contains(&generate::GEMINI));
    app.plugins.stop_all().await;
}

#[tokio::test]
async fn cloud_discovery_respects_keys_space_and_slot() {
    let (tmp, store, b, _) = fixture();
    let keys = tmp.path().join("secrets.json");
    let local = store
        .open(&tmp.path().join("local"), Some("Local".into()))
        .unwrap();
    store.set_local_only(&local.space_dir, true).unwrap();
    store.open(Path::new(&b.space_dir), None).unwrap();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let get = |suffix: &str| {
        client
            .get(format!("{}/tools{suffix}", app.url))
            .bearer_auth(&app.token)
    };
    let list = || async {
        get("")
            .send()
            .await
            .unwrap()
            .json::<Vec<Value>>()
            .await
            .unwrap()
    };
    // Environment variables may independently configure either provider.
    for id in generate::CLOUD_MODELS {
        let available = app.settings.key(id == generate::GEMINI).unwrap().is_some();
        assert_eq!(list().await.iter().any(|t| t["id"] == id), available);
        assert_eq!(
            get(&format!("/{id}"))
                .send()
                .await
                .unwrap()
                .status()
                .is_success(),
            available
        );
    }
    std::fs::write(
        &keys,
        json!({"geminiApiKey":"test-google","openaiApiKey":"test-openai"}).to_string(),
    )
    .unwrap();
    let tools = list().await;
    let summary = app.tool_context(&b.space_dir, None).1.unwrap();
    let (tx, _rx) = tokio::sync::oneshot::channel();
    app.begin_run(
        RunLogEntry {
            run_id: "run".into(),
            space_dir: local.space_dir.clone(),
            ..Default::default()
        },
        tx,
    )
    .unwrap();
    let _guard = app.bind_slot("local".into(), "run".into(), local.space_dir.clone());
    for id in generate::CLOUD_MODELS {
        let tool = tools.iter().find(|t| t["id"] == id).unwrap();
        assert_eq!(tool["builtin"], true);
        assert_eq!(
            tool["provider"],
            if id == generate::GEMINI {
                "google"
            } else {
                "openai"
            }
        );
        assert_eq!(tool["acceptedReferenceKinds"], json!(["image"]));
        assert!(summary.contains(id));
        let detail: Value = get(&format!("/{id}"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(detail["usage"].as_str().unwrap().contains("--ref-file"));
        assert_eq!(
            get(&format!("/{id}"))
                .header("X-Sietch-Slot", "local")
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
    }
    let hidden = get("")
        .query(&[("spaceDir", &local.space_dir)])
        .send()
        .await
        .unwrap()
        .json::<Vec<Value>>()
        .await
        .unwrap();
    assert!(!hidden.iter().any(|t| t["builtin"] == true));
    app.store.set_local_only(&b.space_dir, true).unwrap();
    assert!(!list().await.iter().any(|t| t["builtin"] == true));
    assert!(!app
        .tool_context(&b.space_dir, None)
        .1
        .unwrap_or_default()
        .contains("Cloud generators"));
    assert_eq!(
        get("/gemini-nano-banana-3").send().await.unwrap().status(),
        404
    );
}

#[tokio::test]
async fn scratch_references_are_checked_before_cloud_dispatch() {
    let (tmp, store, b, _) = fixture();
    std::fs::write(
        tmp.path().join("secrets.json"),
        json!({"geminiApiKey":"test"}).to_string(),
    )
    .unwrap();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let scratch = Path::new(&b.scratch_dir);
    std::fs::copy(scratch.join("sample.png"), tmp.path().join("outside.png")).unwrap();
    std::fs::write(scratch.join("bad.png"), b"invalid").unwrap();
    std::fs::File::create(scratch.join("large.png"))
        .unwrap()
        .set_len(16 * 1024 * 1024 + 1)
        .unwrap();
    for (path, msg) in [
        ("../outside.png", "inside the allowed directory"),
        ("scratch/bad.png", "format"),
        ("scratch/large.png", "16 MiB"),
    ] {
        let req = serde_json::from_value(json!({"prompt":"test","refFiles":[path]})).unwrap();
        let error = app
            .generate(&b.space_dir, req, false)
            .await
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains(msg), "{error}");
    }
    assert!(app.store.board(&b.space_dir).unwrap().artifacts.is_empty());
}

#[test]
fn bulk_cards_fill_bounded_rows() {
    for mode in ["independent", "chain", "siblings"] {
        let (_tmp, store, b, _) = fixture();
        let image = Path::new(&b.scratch_dir).join("sample.png");
        let mut cards: Vec<CanvasArtifact> = Vec::new();
        for _ in 0..25 {
            let parent = match mode {
                "chain" => cards.last(),
                "siblings" => cards.first(),
                _ => None,
            };
            let next = store
                .file(
                    &b.space_dir,
                    &image,
                    Import {
                        parent_ids: parent.map(|a| vec![a.id.clone()]),
                        ..Default::default()
                    },
                )
                .unwrap();
            assert!(next.x >= 80. && next.x + next.w <= 2680., "{mode}");
            assert!(next.y < 80. + 8. * (next.h + 64.), "{mode}");
            for a in &cards {
                assert!(
                    next.x >= a.x + a.w
                        || next.x + next.w <= a.x
                        || next.y >= a.y + a.h
                        || next.y + next.h <= a.y
                );
            }
            cards.push(next);
        }
        assert!(cards.iter().any(|a| a.y > 80. && a.x > 80.));
    }
}

#[test]
fn arranged_coordinates_avoid_sections_notes_and_unselected_cards() {
    let (_tmp, store, b, _) = fixture();
    let d = &b.space_dir;
    let image = Path::new(&b.scratch_dir).join("sample.png");
    let card = store.file(d, &image, Import::default()).unwrap();
    let obstacle = |x| Move {
        id: String::new(),
        x,
        y: 1460.,
        w: Some(600.),
        h: Some(500.),
    };
    let old = store
        .section(d, obstacle(1660.), "same".into(), None)
        .unwrap();
    store.note(d, obstacle(2324.), "note".into()).unwrap();
    let other = store
        .file(
            d,
            &image,
            Import {
                x: Some(2988.),
                y: Some(1460.),
                ..Default::default()
            },
        )
        .unwrap();
    let arrange = |id| {
        store
            .arrange_section(
                d,
                id,
                "same".into(),
                std::slice::from_ref(&card.id),
                None,
                None,
                24.,
                Some(1660.),
                Some(1460.),
                None,
            )
            .unwrap()
            .0
    };
    let new = arrange(None);
    assert_ne!(new.id, old.id);
    assert_eq!(new.y, 1460.);
    assert!(new.x >= other.x + other.w);
    let updated = arrange(Some(new.id));
    assert_eq!((updated.x, updated.y), (new.x, new.y));
    assert_eq!(store.board(d).unwrap().sections.len(), 2);
}

#[tokio::test]
async fn bridge_plan_containment_and_placement() {
    let (tmp, store, b, _) = fixture();
    let other = store
        .open(&tmp.path().join("other"), Some("Other".into()))
        .unwrap();
    let outside = Path::new(&other.scratch_dir).join("out.png");
    image::RgbImage::new(2, 2).save(&outside).unwrap();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let (tx, _rx) = tokio::sync::oneshot::channel();
    app.begin_run(
        RunLogEntry {
            run_id: "plan".into(),
            space_dir: b.space_dir.clone(),
            access_mode: Some(AgentAccessMode::Plan),
            ..Default::default()
        },
        tx,
    )
    .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let post = |route: &str, body: Value| {
        client
            .post(format!("{}/{route}", app.url))
            .bearer_auth(&app.token)
            .json(&body)
            .send()
    };
    for (route, mut body) in [
        ("commit", json!({"path":"scratch/sample.png"})),
        ("generate", json!({"prompt":"x"})),
        ("note", json!({"text":"x"})),
        ("sections", json!({"title":"x"})),
        ("canvas/delete", json!({})),
        ("canvas/move", json!({})),
        ("plugins/mock/write", json!({})),
        ("pending", json!({"label":"x"})),
        ("pending/x/progress", json!({})),
        ("swarm/spawn", json!({"prompt":"x"})),
        ("swarm/stop", json!({"workerId":"x"})),
    ] {
        body["runId"] = json!("plan");
        assert_eq!(post(route, body).await.unwrap().status(), 403, "{route}");
    }
    assert_eq!(
        post("commit", json!({"spaceDir":b.space_dir,"path":outside}))
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        post("commit", json!({"runId":"missing","path":outside}))
            .await
            .unwrap()
            .status(),
        403
    );
    let mut rects: Vec<(f64, f64, f64, f64)> = vec![];
    for route in ["note", "note", "sections", "sections", "note"] {
        let v = post(
            route,
            json!({"spaceDir":b.space_dir,"text":"x","title":"x"}),
        )
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
        let [x, y, w, h] = ["x", "y", "w", "h"].map(|k| v[k].as_f64().unwrap());
        assert!(rects
            .iter()
            .all(|&(a, b, c, d)| x + w <= a || a + c <= x || y + h <= b || b + d <= y));
        rects.push((x, y, w, h));
    }
}

#[tokio::test]
async fn plugin_action_permissions_follow_run_and_live_description() {
    let (tmp, store, board, _) = fixture();
    let dir = tmp.path();
    let app = Backend::start(store, Settings::new(dir.into()), Arc::new(|_| {}))
        .await
        .unwrap();
    mock_manifest(dir);
    let specs = dir.join("action-specs.json");
    std::fs::write(
        &specs,
        json!([
            {"id":"safe","label":"Safe","description":"","readOnly":true,"touchesMedia":false},
            {"id":"legacy","label":"Legacy","description":""},
            {"id":"view","label":"View","description":"","readOnly":true,"touchesMedia":true},
            {"id":"write","label":"Write","description":"","readOnly":false,"touchesMedia":false}
        ])
        .to_string(),
    )
    .unwrap();
    app.plugins.install(dir).await.unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let post = |run: &str, action: &str, query: bool| {
        let mut request = client
            .post(format!("{}/plugins/{MOCK}/{action}", app.url))
            .bearer_auth(&app.token);
        if query {
            request = request.query(&[("runId", run)]);
        }
        request
            .json(&json!({"runId":if query {"ignored"} else {run}}))
            .send()
    };
    for (run, plan, blind) in [
        ("plan", true, false),
        ("blind", false, true),
        ("both", true, true),
    ] {
        let (tx, _rx) = tokio::sync::oneshot::channel();
        app.begin_run(
            RunLogEntry {
                run_id: run.into(),
                space_dir: board.space_dir.clone(),
                access_mode: plan.then_some(AgentAccessMode::Plan),
                blind_mode: blind,
                ..Default::default()
            },
            tx,
        )
        .unwrap();
        for (action, allowed) in [
            ("safe", true),
            ("view", !blind),
            ("write", !plan),
            ("legacy", false),
            ("unknown", false),
        ] {
            for query in [false, true] {
                assert_eq!(
                    post(run, action, query).await.unwrap().status(),
                    if allowed { 200 } else { 403 },
                    "{run} {action} {query}"
                );
            }
        }
    }
    app.plugins.stop_all().await;
    std::fs::write(
        specs,
        json!([{"id":"safe","label":"Changed","description":""}]).to_string(),
    )
    .unwrap();
    app.plugins.start_all().await;
    assert_eq!(app.plugins.info(MOCK).unwrap().status, PluginStatus::Idle);
    assert_eq!(post("plan", "safe", true).await.unwrap().status(), 403);
    app.plugins.stop_all().await;
}

#[tokio::test]
async fn plugin_discovery_cache_startup_and_wake() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut manifest = mock_manifest(dir);
    let host = test_manager(dir);
    let live = host.install(dir).await.unwrap();
    let cache = dir.join(format!("plugin-cache/{MOCK}.json"));
    let raw = std::fs::read_to_string(&cache).unwrap();
    assert!(!raw.contains("doctor") && !raw.contains(&live.doctor[0].detail));
    host.stop_all().await;
    let host = test_manager(dir);
    host.start_all().await;
    let idle = host.info(MOCK).unwrap();
    assert_eq!(idle.status, PluginStatus::Idle);
    assert!(idle.healthy && idle.doctor.is_empty() && host.logs(MOCK).unwrap().is_empty());
    assert_eq!(idle.actions[0].id, "echo");
    assert_eq!(idle.generators[0].generator_id, "draw");
    assert_eq!(
        host.run_action(MOCK, "echo", json!({}), None)
            .await
            .unwrap()["action"],
        "echo"
    );
    assert_eq!(host.info(MOCK).unwrap().status, PluginStatus::Running);
    host.stop_all().await;
    host.start_all().await;
    host.wake_for_options(&format!("{MOCK}:draw"))
        .await
        .unwrap();
    assert_eq!(host.info(MOCK).unwrap().status, PluginStatus::Running);
    host.stop_all().await;
    host.start_all().await;
    assert!(!host.diagnose(MOCK).await.unwrap().doctor.is_empty());
    host.stop_all().await;

    let registry = dir.join("plugins.json");
    let mut items: Value = serde_json::from_slice(&std::fs::read(&registry).unwrap()).unwrap();
    items[0]["config"] = json!({"key":"private-test-value"});
    std::fs::write(registry, items.to_string()).unwrap();
    host.start_all().await;
    assert_eq!(host.info(MOCK).unwrap().status, PluginStatus::Running);
    assert!(!std::fs::read_to_string(&cache)
        .unwrap()
        .contains("private-test-value"));
    host.stop_all().await;
    let mut stale: Value = serde_json::from_slice(&std::fs::read(&cache).unwrap()).unwrap();
    stale["key"]["command_len"] = json!(0);
    std::fs::write(&cache, stale.to_string()).unwrap();
    host.start_all().await;
    assert_eq!(host.info(MOCK).unwrap().status, PluginStatus::Running);
    host.stop_all().await;
    for (key, value) in [
        ("version", json!("2")),
        ("activation", json!("eager")),
        ("idleTimeoutSecs", json!(0)),
    ] {
        manifest["activation"] = json!("on-demand");
        manifest[key] = value;
        std::fs::write(dir.join("sietch-plugin.json"), manifest.to_string()).unwrap();
        for pass in 0..2 {
            host.start_all().await;
            let expected = if pass == 1 && key == "version" {
                PluginStatus::Idle
            } else {
                PluginStatus::Running
            };
            assert_eq!(
                host.info(MOCK).unwrap().status,
                expected,
                "{key} pass {pass}"
            );
            host.stop_all().await;
        }
    }
}

#[tokio::test]
async fn plugin_card_actions_and_theme_manifest_validation() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let host = test_manager(dir);
    let manifest = json!({"id":"demo","name":"Demo","version":"1","protocolVersion":2,"backend":{"type":"ui-only"},
        "panels":[{"id":"fx","title":"FX","entry":"fx.html"}],
        "cardActions":[
            {"id":"run","label":"Run","backendAction":"echo","targets":[]},
            {"id":"open","label":"Open","mode":"panel","panelId":"fx","icon":"wand","targets":["image","video"],"multiSelect":true},
            {"id":"ask","label":"Ask","mode":"prompt","promptTemplate":"Explain"}],
        "themes":[{"id":"night","label":"Night","hint":"Dark","tokens":{"--color-deep":"#123","--mx-shadow":"0 2px 4px rgba(0,0,0,.5)"},
            "preview":{"bg":"#000","tile":"#aaa","rim":"rgb(0 0 0 / 30%)","ink":"#fff"}}]});
    let write = |m: &Value| std::fs::write(dir.join("plugin.json"), m.to_string()).unwrap();
    write(&manifest);
    let info = host.install(dir).await.unwrap();
    assert_eq!(info.status, PluginStatus::Running);
    assert_eq!(info.card_actions[0].id, "card-action:demo:run");
    assert_eq!(info.card_actions[0].targets, [PluginCardTarget::Any]);
    assert_eq!(info.card_actions[0].mode, PluginCardActionMode::Action);
    assert_eq!(info.themes[0].id, "plugin:demo:night");
    assert_eq!(info.themes[0].base, PluginThemeBase::Dark);
    for (pointer, bad) in [
        ("/cardActions/0/backendAction", json!(" ")),
        ("/cardActions/1/panelId", Value::Null),
        ("/cardActions/1/panelId", json!("missing")),
        ("/cardActions/1/id", json!("run")),
        ("/cardActions/1/icon", json!("unsafe icon")),
        ("/cardActions/2/promptTemplate", json!("x".repeat(2001))),
        ("/themes/0/tokens", json!({"--unknown":"red"})),
        ("/themes/0/preview/bg", json!("url(x)")),
        ("/themes/0/label", json!(" ")),
        ("/themes/0/hint", json!("x".repeat(101))),
        ("/themes", json!(vec![manifest["themes"][0].clone(); 9])),
        (
            "/cardActions",
            json!(vec![manifest["cardActions"][0].clone(); 17]),
        ),
    ] {
        let mut m = manifest.clone();
        *m.pointer_mut(pointer).unwrap() = bad;
        write(&m);
        assert!(host.install(dir).await.is_err(), "{pointer}");
    }
    for bad in [
        "red; background: url(x)",
        "UrL(x)",
        "EXPRESSION(x)",
        "/*x*/",
        "@import",
        "javascript:x",
        "{x}",
        "red\n",
        "a\0b",
        &"x".repeat(121),
    ] {
        let mut m = manifest.clone();
        m["themes"][0]["tokens"]["--color-deep"] = json!(bad);
        write(&m);
        assert!(host.install(dir).await.is_err(), "{bad:?}");
    }
}

#[tokio::test]
async fn stage_three_manifest_and_renderer() {
    let (tmp, store, _, _) = fixture();
    let dir = tmp.path();
    let app = Backend::start(store, Settings::new(dir.into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let m = json!({"protocolVersion":2,"id":"demo","name":"Demo","version":"1","backend":{"type":"ui-only"},
 "cardRenderers":[{"id":"draw","entry":"index.html","title":"Draw","match":{"mimeTypes":["image/"]},"priority":101}],
 "slashCommands":[{"id":"ask","name":"ask","label":"Ask","mode":"prompt","promptTemplate":"Explain"}],
 "composerControls":[{"id":"pick","kind":"select","label":"Pick","options":[{"value":"a","label":"A"}]},{"id":"more","kind":"toggle","label":"More","promptPrefix":"Detail"},{"id":"go","kind":"action","label":"Go","backendAction":"go"}]});
    std::fs::write(dir.join("index.html"), "renderer").unwrap();
    let write = |m: &Value| std::fs::write(dir.join("plugin.json"), m.to_string()).unwrap();
    for (path, v) in [
        ("/cardRenderers/0/match", json!({})),
        ("/cardRenderers/0/match", json!({"extensions":[".SVG"]})),
        ("/cardRenderers/0/entry", json!("../index.html")),
        ("/cardRenderers/0/entry", json!("missing.html")),
        (
            "/cardRenderers",
            json!(vec![m["cardRenderers"][0].clone(); 5]),
        ),
        ("/slashCommands/0/name", json!("compact")),
        ("/slashCommands/0/name", json!("Bad")),
        ("/slashCommands/0/name", json!("_bad")),
        ("/slashCommands/0/mode", json!("panel")),
        ("/slashCommands/0/mode", json!("action")),
        ("/slashCommands/0/promptTemplate", json!(" ")),
        ("/composerControls/0/options", json!([])),
        (
            "/composerControls/0/options",
            json!(vec![m["composerControls"][0]["options"][0].clone(); 2]),
        ),
        ("/composerControls/1/promptPrefix", json!(" ")),
        ("/composerControls/2/backendAction", Value::Null),
    ] {
        let mut bad = m.clone();
        *bad.pointer_mut(path).unwrap() = v;
        write(&bad);
        assert!(app.plugins.install(dir).await.is_err(), "{path}");
    }
    let mut bad = m.clone();
    bad["hooks"] = json!([{"id":"save","action":"save","event":"beforeCommit"}]);
    write(&bad);
    assert!(app
        .plugins
        .install(dir)
        .await
        .unwrap_err()
        .to_string()
        .contains("ui-only"));
    write(&m);
    let info = app.plugins.install(dir).await.unwrap();
    assert_eq!(info.card_renderers[0].priority, 100);
    assert_eq!(info.card_renderers[0].id, "card-renderer:demo:draw");
    assert!(info.slash_commands[0].auto_send);
    assert_eq!(info.composer_controls[0].id, "composer-control:demo:pick");
    let session = app.card_renderer_session("demo", "draw").unwrap();
    assert_eq!(
        session.media_base_url,
        format!("{}/plugin-media/{}", app.url, app.ui_nonce)
    );
    let url = session.renderer_url;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    assert_eq!(
        client.get(&url).send().await.unwrap().text().await.unwrap(),
        "renderer"
    );
    assert_eq!(
        client
            .get(url.replace(&app.ui_nonce, "wrong"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    app.plugins.set_enabled("demo", false).await.unwrap();
    assert!(app.card_renderer_session("demo", "draw").is_err());
    assert_eq!(client.get(url).send().await.unwrap().status(), 404);
    for (plugin, name) in [("shader-lab", "shader-lab"), ("shader-probe", "shader-fx")] {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../plugins")
            .join(plugin);
        let info = app.plugins.install(&root).await.unwrap();
        assert_eq!(info.slash_commands[0].name, name);
    }
    app.plugins.stop_all().await;
}

#[tokio::test]
async fn stage_three_live_hooks() {
    let (tmp, store, b, _) = fixture();
    let root = tmp.path();
    let mut m = mock_manifest(root);
    m["hooks"] = json!([
 {"id":"save","action":"echo","event":"beforeCommit","timeoutMs":1},
 {"id":"generated","action":"echo","event":"afterGenerate","timeoutMs":8000},
 {"id":"select","action":"echo","event":"onSelectionChange"},
 {"id":"video","action":"echo","event":"beforeCommit","mediaKinds":["video"]}]);
    std::fs::write(root.join("sietch-plugin.json"), m.to_string()).unwrap();
    let app = Backend::start(store, Settings::new(root.into()), Arc::new(|_| {}))
        .await
        .unwrap();
    let info = app.plugins.install(root).await.unwrap();
    assert_eq!(
        info.hooks
            .iter()
            .map(|h| h.timeout_ms.unwrap())
            .collect::<Vec<_>>(),
        [5000, 100, 3000, 1500]
    );
    let d = &b.space_dir;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .unwrap();
    let post = |route: &str, body: Value| {
        client
            .post(format!("{}/{route}", app.url))
            .bearer_auth(&app.token)
            .json(&body)
            .send()
    };
    let save = |label: &str| {
        post(
            "commit",
            json!({"spaceDir":d,"path":"scratch/sample.png","label":label,"metadata":{"keep":2}}),
        )
    };
    let a = save("original")
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(a["label"], "updated");
    assert_eq!(a["annotation"], "hook note");
    assert_eq!(a["recipe"]["metadata"], json!({"keep":2,"extra":1}));
    assert_eq!(a["recipe"]["stage"], "draft");
    assert!(a["recipe"]["runId"].is_null());
    let cancel = save("cancel").await.unwrap();
    assert_eq!(cancel.status(), 422);
    assert_eq!(cancel.text().await.unwrap(), "Rejected");
    assert_eq!(app.store.board(d).unwrap().artifacts.len(), 1);
    assert_eq!(
        save("slow").await.unwrap().json::<Value>().await.unwrap()["label"],
        "slow"
    );
    let generate = |run: Option<&str>| {
        post(
            "generate",
            json!({"spaceDir":d,"runId":run,"modelId":"mock_1-a:draw","prompt":"test","params":{"batchCount":3}}),
        )
    };
    let result = generate(None).await.unwrap();
    assert!(
        result.status().is_success(),
        "{}",
        result.text().await.unwrap()
    );
    let events = || {
        std::fs::read_to_string(root.join("events.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .collect::<Vec<_>>()
    };
    wait_for_probe(|| events().len() >= 6).await;
    let (tx, _rx) = tokio::sync::oneshot::channel();
    app.begin_run(
        RunLogEntry {
            run_id: "blind".into(),
            blind_mode: true,
            space_dir: d.clone(),
            status: "running".into(),
            ..Default::default()
        },
        tx,
    )
    .unwrap();
    assert!(post(
        "commit",
        json!({"path":"scratch/sample.png","label":"cancel","runId":"blind"})
    )
    .await
    .unwrap()
    .status()
    .is_success());
    assert!(generate(Some("blind")).await.unwrap().status().is_success());
    for i in 0..20 {
        app.set_selection(
            d,
            SelectionSnapshot {
                artifact_ids: vec![i.to_string()],
                section_ids: vec!["s".into()],
                note_ids: vec!["n".into()],
            },
        )
        .unwrap();
    }
    wait_for_probe(|| events().iter().any(|v| v["hook"] == "onSelectionChange")).await;
    app.plugins.stop_all().await;
    let log = events();
    assert_eq!(log.len(), 7, "{log:?}");
    assert_eq!(log[0]["mediaKind"], "image");
    assert_eq!(log[3]["hook"], "afterGenerate");
    assert_eq!(log[3]["prompt"], "test");
    assert_eq!(log[3]["modelId"], "mock_1-a:draw");
    assert!(Path::new(log[3]["artifact"]["filePath"].as_str().unwrap()).is_file());
    assert_eq!(
        log[6],
        json!({"hook":"onSelectionChange","spaceDir":d,"artifactIds":["19"],"sectionIds":["s"],"noteIds":["n"]})
    );
}

#[tokio::test]
async fn canvas_queries_bind_runs_and_protect_media() {
    let (tmp, store, board, _) = fixture();
    let a = store
        .commit(
            &board.space_dir,
            "private.png".into(),
            std::fs::read(Path::new(&board.scratch_dir).join("sample.png")).unwrap(),
            Import {
                label: Some("private".into()),
                recipe: Some(ArtifactRecipe {
                    prompt: Some("private prompt".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap();
    let seq = store.board(&board.space_dir).unwrap().seq;
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    for (id, blind) in [("visible", false), ("hidden", true)] {
        let (tx, _rx) = tokio::sync::oneshot::channel();
        app.begin_run(
            RunLogEntry {
                run_id: id.into(),
                space_dir: board.space_dir.clone(),
                blind_mode: blind,
                selected_artifact_ids: vec![a.id.clone()],
                selected_section_ids: vec!["pinned".into()],
                access_mode: Some(AgentAccessMode::Plan),
                status: "running".into(),
                ..Default::default()
            },
            tx,
        )
        .unwrap();
    }
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let get = |path: &str| {
        client
            .get(format!("{}/{}", app.url, path))
            .bearer_auth(&app.token)
    };
    let ctx = get("context?runId=visible")
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(ctx["selection"]["sectionIds"], json!(["pinned"]));
    let _slot = app.bind_slot("slot".into(), "hidden".into(), board.space_dir.clone());
    for path in [
        "graph?scope=selection&limit=1&depth=0&cursor=0&mediaKind=image".to_string(),
        format!("inspect?ids={},absent", a.id),
    ] {
        assert_eq!(
            get(&format!("{path}&runId=gone"))
                .send()
                .await
                .unwrap()
                .status(),
            403
        );
        let path = format!("{path}&runId=visible");
        let data = get(&path)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(data["seq"], seq);
        assert_eq!(data["items"][0]["label"], "private");
        let hidden = get(&path)
            .header("X-Sietch-Slot", "slot")
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(hidden["items"][0], json!({"id":a.id,"redacted":true}));
        assert!(!hidden.to_string().contains("private"));
        if path.starts_with("graph") {
            assert_eq!(hidden["blindMode"], true);
            assert_eq!(data["items"][0]["aspect"], "2:1");
        } else {
            assert_eq!(data["missing"], json!(["absent"]));
            assert_eq!(data["items"][0]["recipe"]["prompt"], "private prompt");
        }
    }
    for path in [
        "inspect?ids=1,2,3,4,5,6,7,8,9,10,11",
        "graph?scope=section",
        "graph?scope=lineage",
        "graph?scope=bad",
        "graph?cursor=bad",
    ] {
        assert_eq!(
            get(&format!("{path}&runId=visible"))
                .send()
                .await
                .unwrap()
                .status(),
            400,
            "{path}"
        );
    }
}

#[test]
fn claude_usage_requires_a_cached_cli_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let settings = Settings::new(tmp.path().into());
    let cfg = settings.config().unwrap();
    let account = cfg.default_account(AgentProvider::Claude);
    let usage = || settings.account_usage(&cfg, account);
    assert_eq!(usage().status, "unavailable");
    let snapshot = serde_json::from_value(json!({
        "provider":"claude","status":"available","windows":[
            {"id":"five_hour","label":"5h","usedPct":90,"remainingPct":10,
             "resetsAt":"2000-01-01T00:00:00Z"},
            {"id":"seven_day","label":"7d","usedPct":20,"remainingPct":80}
        ]
    }))
    .unwrap();
    settings.record_usage(account, &snapshot).unwrap();
    let cached = usage();
    assert_eq!(cached.status, "available");
    assert_eq!(cached.windows[0].used_pct, 0.);
    assert_eq!(cached.windows[0].remaining_pct, 100.);
    assert!(cached.windows[0].resets_at.is_none());
    assert_eq!(cached.windows[1].used_pct, 20.);
}

#[tokio::test]
async fn ptc_http_canvas_policy_limits_and_output() {
    let (tmp, store, b, _) = fixture();
    let d = &b.space_dir;
    let a = store
        .commit(
            d,
            "private.png".into(),
            std::fs::read(Path::new(&b.scratch_dir).join("sample.png")).unwrap(),
            Import {
                label: Some("private".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let app = Backend::start(store, Settings::new(tmp.path().into()), Arc::new(|_| {}))
        .await
        .unwrap();
    for (id, blind, mode) in [
        ("plan", false, AgentAccessMode::Plan),
        ("blind", true, AgentAccessMode::Default),
        ("write", false, AgentAccessMode::Default),
    ] {
        let (tx, _rx) = tokio::sync::oneshot::channel();
        app.begin_run(
            RunLogEntry {
                run_id: id.into(),
                space_dir: d.clone(),
                blind_mode: blind,
                access_mode: Some(mode),
                status: "running".into(),
                ..Default::default()
            },
            tx,
        )
        .unwrap();
    }
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let post = |run: &str, code: &str| {
        client
            .post(format!("{}/ptc/exec", app.url))
            .bearer_auth(&app.token)
            .json(&json!({"runId":run,"code":code,"maxGenerations":1}))
    };
    let exec = |run: &str, code: &str| {
        let req = post(run, code);
        async move {
            let res = req
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .bytes()
                .await
                .unwrap();
            assert!(res.len() <= 9600);
            serde_json::from_slice::<Value>(&res).unwrap()
        }
    };
    for code in [" ", &"a".repeat(65537)] {
        assert_eq!(post("write", code).send().await.unwrap().status(), 400);
    }
    assert_eq!(
        post("missing", "return 1").send().await.unwrap().status(),
        403
    );
    let v=exec("write",r#"
        const items=sietch.canvas.graph({scope:"all"}).items.filter(i=>i.kind==="image" && i.aspect==="2:1");
        sietch.canvas.arrange(items.map(i=>({id:i.id,x:123,y:456})));
        print("moved",items.length);console.log("done"); return {count:items.length};
    "#).await;
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["value"]["count"], 1, "{v}");
    assert_eq!(v["stdout"], "moved 1\ndone\n");
    assert_eq!(v["stats"]["calls"], 2);
    assert_eq!(
        v["stats"]["byTool"],
        json!({"canvas.graph":1,"canvas.arrange":1})
    );
    let before = app.store.board(d).unwrap();
    assert_eq!(before.artifacts[0].x, 123.);
    let v=exec("plan","sietch.canvas.graph(); sietch.tools.list(); return typeof fetch + typeof process + typeof require;").await;
    assert_eq!(v["value"], "undefinedundefinedundefined", "{v}");
    for code in [
        "sietch.canvas.note('x')",
        "sietch.canvas.arrange([])",
        "sietch.generate({prompt:'x'})",
        "sietch.canvas.delete(['x'])",
        "sietch.swarm.spawn({prompt:'x'})",
    ] {
        let v = exec("plan", code).await;
        assert_eq!(v["ok"], false, "{v}");
        assert!(v["error"].as_str().unwrap().contains("Plan"), "{v}");
    }
    assert_eq!(app.store.board(d).unwrap().seq, before.seq);
    let v=exec("blind","const item=sietch.canvas.graph({scope:'all'}).items[0];return [item,sietch.canvas.inspect([item.id]).items[0]]").await;
    for i in 0..2 {
        assert_eq!(v["value"][i], json!({"id":a.id,"redacted":true}), "{v}");
    }
    let v = exec(
        "write",
        "try{sietch.generate({prompt:'test',model:'ptc-missing-model'})}catch(e){} sietch.generate({prompt:'never dispatch'})",
    )
    .await;
    assert_eq!(v["stats"]["generations"], 1, "{v}");
    assert!(
        v["error"].as_str().unwrap().contains("maxGenerations"),
        "{v}"
    );
    let _slot = app.bind_slot("ptc-slot".into(), "plan".into(), d.clone());
    let denied = post("write", "sietch.canvas.note('denied',{runId:'write'})")
        .header("X-Sietch-Slot", "ptc-slot")
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(
        denied["error"].as_str().unwrap().contains("Plan"),
        "{denied}"
    );
    assert_eq!(app.store.board(d).unwrap().seq, before.seq);
    let v=exec("write",r#"
        const s=sietch.canvas.section("PTC");
        const n=sietch.canvas.note("body",{title:"title",sectionId:s.id});
        const a=sietch.canvas.commit("scratch/sample.png",{label:"copy",sectionId:s.id,stage:"draft"});
        const result=sietch.canvas.delete([n.id,s.id,a.id]);
        return [n.text,result.deletedArtifacts,result.deletedNotes,result.deletedSections];
    "#).await;
    assert_eq!(v["value"], json!(["title\nbody", 1, 1, 1]), "{v}");
    let v = exec(
        "write",
        "function recurse(){return recurse()} return recurse()",
    )
    .await;
    assert_eq!(v["ok"], false, "{v}");
    let v = client
        .post(format!("{}/ptc/exec?runId=write", app.url))
        .bearer_auth(&app.token)
        .json(
            &json!({"timeoutMs":1,"code":"for(let i=0;i<90000;i++){ JSON.stringify(Array(100).fill(i)); }"}),
        )
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(v["error"].as_str().unwrap().contains("deadline"), "{v}");
    let v = exec("write", "while(true){}").await;
    assert_eq!(v["ok"], false, "{v}");
    assert!(v["stats"]["durationMs"].as_u64().unwrap() < 1000, "{v}");
    assert_eq!(exec("write", "return (").await["ok"], false);
    let code = "print('abcdefgh'.repeat(3000)); return 'x'.repeat(12000)";
    let v = exec("write", code).await;
    assert_eq!(v["truncated"], true, "{v}");
    let path = v["outputPath"].as_str().unwrap();
    assert!(path.starts_with("scratch/ptc-outputs/ptc-"));
    let full: Value =
        serde_json::from_slice(&std::fs::read(Path::new(d).join(path)).unwrap()).unwrap();
    assert_eq!(full["stdout"].as_str().unwrap().len(), 24001);
    assert_eq!(full["value"], "x".repeat(12000));
    let v = exec("blind", code).await;
    assert_eq!(v["truncated"], true);
    assert!(v.get("outputPath").is_none());
    assert_eq!(
        std::fs::read_dir(Path::new(d).join("scratch/ptc-outputs"))
            .unwrap()
            .count(),
        1
    );
}
