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
fn clip(extra: V) -> video::Clip {
    let mut track = json!({"id":"v","type":"video","artifactId":"a","start":1,"end":3});
    for (k, v) in extra.as_object().unwrap() {
        track[k] = v.clone();
    }
    video::parse(&track, (1280, 720)).unwrap()
}
#[test]
fn video_track_parsing() {
    let c = clip(json!({}));
    assert_eq!(
        (c.x, c.y, c.width, c.height, c.rate),
        (640., 360., 1280., 720., 1.)
    );
    assert_eq!(c.fit, video::Fit::Contain);
    assert!(c.audible && !clip(json!({"muted":true})).audible);
    assert!(!clip(json!({"volume":0})).audible);
    assert_eq!(clip(json!({"end":null,"duration":1.5})).end, 2.5);
    let trimmed = json!({"end":null,"trimStart":1,"trimEnd":5,"playbackRate":2});
    assert_eq!(clip(trimmed).end, 3.);
    for bad in [
        json!({"artifactId":null}),
        json!({"trimStart":2,"trimEnd":1}),
        json!({"playbackRate":0}),
        json!({"volume":2}),
        json!({"fit":"stretch"}),
        json!({"muted":"yes"}),
        json!({"x":{"param":"x"}}),
        json!({"end":0.5}),
        json!({"end":null}),
    ] {
        let mut track = json!({"type":"video","artifactId":"a","start":1,"end":3});
        for (k, v) in bad.as_object().unwrap() {
            track[k] = v.clone();
        }
        assert!(video::parse(&track, (1280, 720)).is_err(), "{bad}");
    }
}
#[test]
fn video_filtergraph() {
    let a = clip(
        json!({"trimStart":0.5,"trimEnd":2.5,"playbackRate":4,"volume":0.5,
        "x":100,"y":50,"width":320,"height":180,"fit":"cover"}),
    );
    let b = clip(json!({"rotation":90,"opacity":0.25,"scale":0.5,"scaleX":-1,"muted":true}));
    let clips = [a, b];
    let mut plan = video::Plan {
        clips: &clips,
        sound: Some((0., 2., 1.)),
        fps: 30,
        draw: true,
    };
    let (graph, picture, audio) = plan.graph();
    for part in [
        "[2:v:0]setpts=(PTS-0.5/TB)/4,fps=30:start_time=0,trim=end=0.5,settb=AVTB,setpts=PTS+1/TB",
        "scale=320:180:force_original_aspect_ratio=increase,crop=320:180",
        "[0:v:0][c0]overlay=x=100-overlay_w/2:y=50-overlay_h/2",
        "enable='gte(t,0.999999)*lt(t,2.999999)'[v0]",
        "[v0][c1]overlay=x=640-overlay_w/2",
        "scale=640:360:force_original_aspect_ratio=decrease",
        "hflip",
        "rotate=1.5707963267948966",
        "colorchannelmixer=aa=0.25",
        "[2:a:0]atrim=start=0.5:end=2.5,asetpts=PTS-0.5/TB",
        "atempo=2,atempo=2,atrim=duration=2",
        "volume=0.5,adelay=1000:all=1,asetpts=N/SR/TB[a0]",
        "[a][a0]amix=inputs=2:duration=longest:normalize=0,apad[aout]",
    ] {
        assert!(graph.contains(part), "{part}\n{graph}");
    }
    assert!(!graph.contains("[3:a:0]"));
    assert_eq!(
        (picture.as_str(), audio.as_deref()),
        ("[v1]", Some("[aout]"))
    );
    plan.draw = false; // panel frames already show the video
    let (graph, picture, _) = plan.graph();
    assert!(!graph.contains("overlay") && picture == "0:v:0");
    let silent = [clip(json!({"muted":true}))];
    plan = video::Plan {
        clips: &silent,
        sound: None,
        fps: 30,
        draw: false,
    };
    assert_eq!(plan.graph(), (String::new(), "0:v:0".into(), None));
}
fn ffmpeg_run(dir: &Path, args: &[&str]) -> Vec<u8> {
    let out = Command::new("ffmpeg")
        .current_dir(dir)
        .args(["-v", "error"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}
/// Red for one second, then blue. "sound.mp4" also carries a tone.
#[test]
fn video_export() -> Result<()> {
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
    let colors = "color=red:s=64x32:r=10:d=1[r];color=blue:s=64x32:r=10:d=1[b];[r][b]concat";
    let encode = ["-pix_fmt", "yuv420p", "assets/clip-silent.mp4"];
    let mut args = vec!["-f", "lavfi", "-i", colors];
    ffmpeg_run(root, &[&args[..], &encode].concat());
    args.extend([
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:duration=2",
        "-pix_fmt",
        "yuv420p",
        "assets/sound.mp4",
    ]);
    ffmpeg_run(root, &args);
    fs::write(
        root.join("board.json"),
        json!({"artifacts":[{"id":"tone","filename":"sound.mp4","filePath":"Z:/elsewhere.mp4"}]})
            .to_string(),
    )?;
    // One second in, the second half of the clip fills the left of the canvas.
    let doc = |video: V| {
        let mut track = json!({"id":"v","type":"video","start":1,"duration":1,"trimStart":0.5,
            "x":32,"y":32,"width":64,"height":64});
        for (k, v) in video.as_object().unwrap() {
            track[k] = v.clone();
        }
        json!({"version":1,"width":128,"height":64,"fps":20,"duration":3,"background":"#00ff00","tracks":[track]})
    };
    let export = |d: V| -> Result<PathBuf> {
        fs::write(root.join("docs/motion-timeline/motion.json"), d.to_string())?;
        let req = json!({"generatorId":"export_mp4","jobId":"job","outputDir":out,"params":{}});
        let made = ffmpeg::generate(serde_json::from_value(req)?, None, &AtomicBool::new(false))?;
        Ok(made["path"].as_str().unwrap().into())
    };
    let pixels = |file: &Path| {
        let raw = ["-f", "rawvideo", "-pix_fmt", "rgb24", "-"];
        ffmpeg_run(root, &[&["-i", file.to_str().unwrap()][..], &raw].concat())
    };
    let name = |raw: &[u8], frame: usize, x: usize, y: usize| {
        let i = (frame * 128 * 64 + y * 128 + x) * 3;
        match raw[i..i + 3] {
            [r, g, b] if r > 200 && g < 60 && b < 60 => "red",
            [r, g, b] if r < 60 && g > 200 && b < 60 => "green",
            [r, g, b] if r < 60 && g < 60 && b > 200 => "blue",
            _ => "other",
        }
    };
    let pcm = ["-vn", "-ac", "1", "-ar", "1000", "-f", "s16le", "-"];
    let raw = pixels(&export(doc(json!({"artifactId":"tone"})))?);
    assert_eq!(raw.len(), 60 * 128 * 64 * 3);
    let seen: Vec<_> = (0..60).map(|i| name(&raw, i, 32, 32)).collect();
    let expected = [
        ["green"; 20].as_slice(),
        &["red"; 10],
        &["blue"; 10],
        &["green"; 20],
    ]
    .concat();
    assert_eq!(seen, expected);
    // Contain letterboxes a 2:1 source in a square box, cover fills it.
    assert_eq!(name(&raw, 24, 32, 8), "green");
    assert_eq!(name(&raw, 24, 100, 32), "green");
    let cover = doc(json!({"src":"assets/clip-silent.mp4","fit":"cover"}));
    let raw = pixels(&export(cover)?);
    assert_eq!(name(&raw, 24, 32, 4), "red");
    // Double speed ends the source early and uncovers the background.
    let fast = doc(json!({"artifactId":"silent","playbackRate":3}));
    let raw = pixels(&export(fast)?);
    assert_eq!(
        (
            name(&raw, 21, 32, 32),
            name(&raw, 26, 32, 32),
            name(&raw, 34, 32, 32)
        ),
        ("red", "blue", "green")
    );
    let streams = |file: &Path| {
        String::from_utf8(
            Command::new("ffprobe")
                .args([
                    "-v",
                    "error",
                    "-show_entries",
                    "stream=codec_name",
                    "-of",
                    "csv=p=0",
                ])
                .arg(file)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(",")
    };
    assert_eq!(
        streams(&export(doc(json!({"artifactId":"tone"})))?),
        "h264,aac"
    );
    assert_eq!(
        streams(&export(doc(json!({"artifactId":"silent"})))?),
        "h264"
    );
    let muted =
        doc(json!({"artifactId":"tone","muted":true,"rotation":45,"opacity":0.5,"scaleX":-1}));
    assert_eq!(streams(&export(muted)?), "h264");
    for bad in [
        json!({"src":"../clip.mp4"}),
        json!({"src":"board.json"}),
        json!({"artifactId":"missing"}),
        json!({"artifactId":"tone","keyframes":{"t":0}}),
        json!({"artifactId":"tone","keyframes":[{"t":1,"x":0}]}),
    ] {
        let message = format!("{:#}", export(doc(bad.clone())).unwrap_err());
        assert!(message.contains("Track v"), "{bad}: {message}");
    }
    // Panel frames keep their picture and gain the clip's audio.
    let mut map = HashMap::new();
    let id = call(root, &mut map, "export_begin", json!({"width":64,"height":32,"fps":12,"totalFrames":12,
        "videos":[{"id":"v","artifactId":"tone","start":0.25,"end":1,"trimStart":0.5},{"id":"w","artifactId":"tone","start":0.5,"end":1,"volume":0.2},{"id":"s","artifactId":"silent","start":0,"end":1}]}))?
        ["exportId"].clone();
    let png = [
        "-i",
        "assets/sound.mp4",
        "-frames:v",
        "1",
        "-f",
        "image2pipe",
        "-c:v",
        "png",
        "-",
    ];
    let data = B64.encode(ffmpeg_run(root, &png));
    let frames: Vec<_> = (0..12)
        .map(|i| json!({"index":i,"dataBase64":data}))
        .collect();
    call(
        root,
        &mut map,
        "export_push_frames",
        json!({"exportId":id,"frames":frames}),
    )?;
    let req =
        json!({"generatorId":"export_mp4","jobId":"job","outputDir":out,"params":{"exportId":id}});
    let made = ffmpeg::generate(
        serde_json::from_value(req)?,
        map.remove(id.as_str().unwrap()),
        &AtomicBool::new(false),
    )?;
    let file = Path::new(made["path"].as_str().unwrap());
    assert_eq!(streams(file), "h264,aac");
    let sound = ffmpeg_run(root, &[&["-i", file.to_str().unwrap()][..], &pcm].concat());
    assert!(sound.len().abs_diff(2000) < 100, "{} bytes", sound.len());
    let peak = |a: usize, b: usize| {
        sound[a * 2..b * 2]
            .chunks(2)
            .map(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs())
            .max()
            .unwrap()
    };
    assert!(
        peak(0, 200) < 200 && peak(400, 900) > 1500,
        "{} {}",
        peak(0, 200),
        peak(400, 900)
    );
    Ok(())
}
