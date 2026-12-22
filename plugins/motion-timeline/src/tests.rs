use super::*;
use std::process::Command;
fn call(root: &Path, map: &mut HashMap<String, Session>, name: &str, p: V) -> Result<V> {
    action(&json!({"spaceDir":root,"action":name,"params":p}), map)
}
fn begin(root: &Path, map: &mut HashMap<String, Session>) -> V {
    call(root,map,"export_begin",json!({"width":64,"height":48,"fps":12,"totalFrames":12,"audioRelPath":"assets/tone.wav","docRevision":"v1"})).unwrap()["exportId"].clone()
}
#[test]
fn containment_and_cleanup() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("assets")).unwrap();
    fs::write(root.join("assets/tone.wav"), []).unwrap();
    for name in [
        "../assets/tone.wav",
        "assets/../assets/tone.wav",
        "assets/C:/tone.wav",
        "assets/..\\tone.wav",
        "/assets/tone.wav",
        "assets/tone.exe",
    ] {
        assert!(audio(&root.canonicalize().unwrap(), name).is_err())
    }
    let mut map = HashMap::new();
    let id = begin(root, &mut map);
    let dir = map[id.as_str().unwrap()].dir.clone();
    for frame in [
        json!({"index":1,"dataBase64":"QQ=="}),
        json!({"index":0,"ext":"../jpg","dataBase64":"QQ=="}),
    ] {
        assert!(call(
            root,
            &mut map,
            "export_push_frames",
            json!({"exportId":id,"frames":[frame]})
        )
        .is_err());
    }
    call(root, &mut map, "export_cancel", json!({"exportId":id})).unwrap();
    assert!(!dir.exists());
}
#[test]
fn mux_frames_and_headless() -> Result<()> {
    if ffmpeg::detect(&V::Null).is_none() {
        eprintln!("FFmpeg absent, skipping");
        return Ok(());
    }
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let out = root.join("scratch/.plugin-jobs/test");
    for dir in [
        &out,
        &root.join("assets"),
        &root.join("docs/motion-timeline"),
    ] {
        fs::create_dir_all(dir)?;
    }
    assert!(Command::new("ffmpeg")
        .current_dir(root)
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=0.3",
            "assets/tone.wav",
            "-f",
            "lavfi",
            "-i",
            "color=white:s=64x48",
            "-frames:v",
            "1",
            "frame.png"
        ])
        .status()?
        .success());
    let data = B64.encode(fs::read(root.join("frame.png"))?);
    let mut map = HashMap::new();
    let id = begin(root, &mut map);
    let frames: Vec<_> = (0..12)
        .map(|i| json!({"index":i,"dataBase64":data}))
        .collect();
    assert_eq!(
        call(
            root,
            &mut map,
            "export_push_frames",
            json!({"exportId":id,"frames":frames})
        )?["received"],
        12
    );
    fs::write(root.join("docs/motion-timeline/motion.json"),json!({"version":1,"width":64,"height":48,"fps":12,"duration":1,"background":"#202020","tracks":[{"type":"audio","id":"a","start":0.2,"end":0.7,"filePath":"assets/tone.wav","volume":0.5}]}).to_string())?;
    for params in [json!({"exportId":id}), json!({})] {
        let req = serde_json::from_value(
            json!({"generatorId":"export_mp4","jobId":"job","outputDir":out,"params":params}),
        )?;
        let result = ffmpeg::generate(
            req,
            map.remove(id.as_str().unwrap()),
            &AtomicBool::new(false),
        )?;
        let probe = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_streams",
                "-of",
                "json",
                result["path"].as_str().unwrap(),
            ])
            .output()?;
        let info: V = serde_json::from_slice(&probe.stdout)?;
        assert_eq!(info["streams"][0]["codec_name"], "h264");
        assert_eq!(info["streams"][0]["nb_frames"], "12");
        assert_eq!(info["streams"][1]["codec_name"], "aac");
    }
    assert_eq!(fs::read_dir(root.join("scratch"))?.count(), 1);
    Ok(())
}
