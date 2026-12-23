use super::*;
use std::{
    process::{Command, Stdio},
    time::Duration,
};
fn command(path: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd
}
pub fn detect(config: &V) -> Option<(String, String)> {
    field(config, "ffmpegPath")
        .into_iter()
        .chain(["ffmpeg"])
        .find_map(|path| {
            let out = command(path).arg("-version").output().ok()?;
            let version = String::from_utf8_lossy(&out.stdout)
                .lines()
                .next()?
                .to_string();
            (out.status.success() && version.starts_with("ffmpeg version"))
                .then(|| (path.to_owned(), version))
        })
}
fn space(r: &Request) -> Result<PathBuf> {
    if let Some(dir) = &r.space_dir {
        return Ok(dir.canonicalize()?);
    }
    let jobs = r.output_dir.parent().context("Missing output parent")?;
    let scratch = jobs.parent().context("Missing scratch")?;
    ensure!(
        jobs.ends_with(".plugin-jobs") && scratch.ends_with("scratch"),
        "Invalid host job path"
    );
    let root = scratch.parent().context("Missing Space")?.canonicalize()?;
    ensure!(
        jobs.canonicalize()? == root.join("scratch/.plugin-jobs"),
        "Redirected jobs directory"
    );
    Ok(root)
}
fn document(root: &Path, path: &str) -> Result<V> {
    let file = existing(root, &format!("docs/motion-timeline/{path}"))?;
    let d: V = serde_json::from_slice(&fs::read(file)?)?;
    ensure!(d["version"] == 1, "Unsupported motion version");
    let duration = d["duration"].as_f64().context("Missing duration")?;
    ensure!(duration > 0.0 && duration <= 3600.0, "Invalid duration");
    let size = (
        d["width"].as_u64().unwrap_or(1920),
        d["height"].as_u64().unwrap_or(1080),
    );
    let mut ids = std::collections::HashSet::new();
    let mut audio_seen = false;
    for track in d["tracks"].as_array().context("Missing tracks")? {
        let id = field(track, "id").context("Missing track id")?;
        ensure!(ids.insert(id), "Duplicate id {id}");
        let kind = field(track, "type").unwrap_or_default();
        ensure!(
            kind != "audio" || !audio_seen,
            "Only one audio track supported"
        );
        audio_seen |= kind == "audio";
        check(track, kind, duration, size).with_context(|| format!("Track {id}"))?;
    }
    Ok(d)
}
fn check(track: &V, kind: &str, duration: f64, size: (u64, u64)) -> Result<()> {
    match kind {
        "audio" => {}
        "image" => ensure!(field(track, "artifactId").is_some(), "Missing artifactId"),
        "text" => ensure!(track["text"].is_string(), "Missing text"),
        "shape" => ensure!(
            matches!(
                field(track, "shape"),
                Some("rect" | "circle" | "pill" | "ring")
            ),
            "Invalid shape"
        ),
        "video" => {
            video::parse(track, size)?;
        }
        _ => bail!("Invalid type"),
    }
    if let Some(keys) = track.get("keyframes").filter(|v| !v.is_null()) {
        let mut previous = f64::NEG_INFINITY;
        for key in keys.as_array().context("keyframes must be an array")? {
            let time = key["t"].as_f64().context("Missing keyframe time")?;
            ensure!(time > previous, "Unsorted keyframes");
            previous = time;
            ensure!(
                matches!(
                    field(key, "ease"),
                    None | Some("linear" | "easeIn" | "easeOut" | "easeInOut" | "spring")
                ),
                "Invalid easing"
            );
            for prop in ["x", "y", "scale", "scaleX", "scaleY", "rotation", "opacity"] {
                if let Some(value) = key.get(prop) {
                    let n = value.as_f64().context("Invalid keyframe value")?;
                    ensure!(
                        prop != "opacity" || (0.0..=1.0).contains(&n),
                        "Invalid opacity"
                    )
                }
            }
        }
    }
    let start = track["start"].as_f64().context("Missing start")?;
    let end = video::end(track)?;
    ensure!(
        start >= 0.0 && end > start && end <= duration + 1e-6,
        "Invalid clip timing"
    );
    Ok(())
}
/// The video tracks FFmpeg places itself. Animated ones need the panel evaluator.
fn headless_clips(root: &Path, d: &V, size: (u64, u64)) -> Result<Vec<video::Clip>> {
    let tracks: Vec<_> = d["tracks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["type"] == "video")
        .collect();
    ensure!(
        tracks.len() <= video::MAX_TRACKS,
        "At most {} video tracks",
        video::MAX_TRACKS
    );
    tracks
        .into_iter()
        .map(|t| {
            ensure!(
                t["keyframes"].as_array().is_none_or(Vec::is_empty)
                    && t["borderRadius"].as_f64().unwrap_or(0.) == 0.,
                "Track {}: headless export places video statically. Use the panel's export_mp4 control for keyframes or borderRadius",
                field(t, "id").unwrap_or("video")
            );
            video::resolve(root, t, size)
        })
        .collect()
}
/// Decodes a moment of audio, because ffprobe may not be installed next to FFmpeg.
fn has_audio(bin: &str, file: &Path) -> bool {
    command(bin)
        .args([
            "-nostdin",
            "-v",
            "quiet",
            "-protocol_whitelist",
            "file",
            "-format_whitelist",
            video::FORMATS,
            "-i",
        ])
        .arg(file)
        .args(["-map", "0:a:0", "-frames:a", "1", "-f", "null", "-"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
pub fn generate(r: Request, session: Option<Session>, cancel: &AtomicBool) -> Result<V> {
    ensure!(r.generator_id == "export_mp4", "Unknown generator");
    let p = &r.params;
    ensure!(!cancel.load(Ordering::SeqCst), "Cancelled");
    let (bin, _) = detect(&r.config).context("FFmpeg unavailable")?;
    let mut cmd = command(&bin);
    cmd.args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-progress",
        "pipe:1",
    ]);
    let (source, total, fps, sound, timing);
    let mut clips;
    let mut path = doc_path(p)?;
    if p.get("exportId").is_some_and(|v| !v.is_null()) {
        let s = session.as_ref().context("Unknown exportId")?;
        if r.space_dir.is_some()
            || r.output_dir
                .parent()
                .is_some_and(|p| p.ends_with(".plugin-jobs"))
        {
            ensure!(s.root == space(&r)?, "Space mismatch");
        }
        s.check()?;
        ensure!(s.received == s.total, "Missing frames");
        source = s.params.clone();
        path = doc_path(&source)?;
        total = s.total;
        fps = dimensions(&source)?.2;
        cmd.current_dir(&s.dir).args([
            "-framerate",
            &fps.to_string(),
            "-start_number",
            "0",
            "-i",
            &format!("frame_%06d.{}", s.ext),
        ]);
        sound = s.sound.clone();
        clips = s.clips.clone();
        timing = source.clone();
    } else {
        let root = space(&r)?;
        let mut d = document(&root, path)?;
        for key in ["width", "height", "fps"] {
            if !p[key].is_null() {
                d[key] = p[key].clone();
            }
        }
        if d["fps"].is_null() {
            d["fps"] = json!(r.config["defaultFps"].as_u64().unwrap_or(30))
        }
        let (w, h, f) = dimensions(&d)?;
        fps = f;
        clips = headless_clips(&root, &d, (w, h))?;
        total = (d["duration"].as_f64().unwrap() * fps as f64).ceil() as u64;
        let bg = field(&d, "background").unwrap_or("#111113");
        ensure!(
            bg.len() == 7 && bg.starts_with('#') && bg[1..].bytes().all(|c| c.is_ascii_hexdigit()),
            "Invalid background"
        );
        cmd.args([
            "-f",
            "lavfi",
            "-i",
            &format!(
                "color=c=0x{}:s={w}x{h}:r={fps}:d={}",
                &bg[1..],
                d["duration"]
            ),
        ]);
        timing = d["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["type"] == "audio")
            .cloned()
            .unwrap_or(V::Null);
        sound = if timing.is_null() {
            None
        } else {
            Some(audio(
                &root,
                field(&timing, "filePath").context("Missing filePath")?,
            )?)
        };
        source = d;
    }
    let duration = total as f64 / fps as f64;
    let level = if sound.is_some() {
        let start = timing["start"].as_f64().unwrap_or(0.);
        let end = if timing["end"].is_null() && timing["duration"].is_null() {
            duration
        } else {
            video::end(&timing)?
        };
        let volume = timing["volume"].as_f64().unwrap_or(1.);
        ensure!(
            start >= 0. && end > start && end <= duration + 0.001 && (0.0..=1.0).contains(&volume),
            "Invalid audio timing or volume"
        );
        Some((start, end, volume))
    } else {
        None
    };
    if let Some(file) = &sound {
        ensure!(file.canonicalize()? == *file, "Redirected audio");
        cmd.args([
            "-protocol_whitelist",
            "file",
            "-format_whitelist",
            "wav,mp3,aac,mov,ogg,flac,matroska",
            "-i",
        ])
        .arg(file);
    }
    for clip in &mut clips {
        ensure!(clip.file.canonicalize()? == clip.file, "Redirected video");
        clip.audible = clip.audible && has_audio(&bin, &clip.file);
        cmd.args([
            "-protocol_whitelist",
            "file",
            "-format_whitelist",
            video::FORMATS,
            "-i",
        ])
        .arg(&clip.file);
    }
    if !clips.is_empty() {
        let draw = session.is_none();
        let (graph, picture, mix) = video::Plan {
            clips: &clips,
            sound: level,
            fps,
            draw,
        }
        .graph();
        if !graph.is_empty() {
            cmd.args(["-filter_complex", &graph]);
        }
        cmd.args(["-map", &picture]);
        if let Some(mix) = mix {
            cmd.args(["-map", &mix, "-c:a", "aac"]);
        }
    } else if let Some((start, end, volume)) = level {
        cmd.args([
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-af",
            &format!(
                "atrim=duration={},asetpts=PTS-STARTPTS,volume={volume},adelay={}:all=1,apad",
                end - start,
                (start * 1000.).round()
            ),
            "-c:a",
            "aac",
            "-shortest",
        ]);
    }
    let crf = p["crf"]
        .as_u64()
        .or_else(|| r.config["defaultCrf"].as_u64())
        .unwrap_or(18)
        .clamp(10, 35);
    let out = std::path::absolute(&r.output_dir)?.join(format!("motion-{}.mp4", uuid()));
    cmd.args([
        "-t",
        &duration.to_string(),
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-crf",
        &crf.to_string(),
        "-movflags",
        "+faststart",
    ])
    .arg(&out);
    progress(&r.job_id, "encoding", Some(0.), "FFmpeg", None);
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;
    let reader = child.stdout.take().unwrap();
    let job = r.job_id.clone();
    let monitor = thread::spawn(move || {
        for line in io::BufReader::new(reader).lines().map_while(Result::ok) {
            if let Some(frame) = line
                .strip_prefix("frame=")
                .and_then(|v| v.trim().parse::<f64>().ok())
            {
                progress(
                    &job,
                    "encoding",
                    Some((100. * frame / total as f64).min(100.)),
                    "FFmpeg",
                    None,
                )
            }
        }
    });
    let status = loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            break child.wait()?;
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        thread::sleep(Duration::from_millis(40));
    };
    let _ = monitor.join();
    if !status.success() || cancel.load(Ordering::SeqCst) {
        let _ = fs::remove_file(out);
        bail!("FFmpeg stopped ({status})")
    }
    let revision = field(p, "docRevision").or_else(|| field(&source, "docRevision"));
    Ok(
        json!({"path":out,"mediaKind":"video","mimeType":"video/mp4","label":field(p,"label").or_else(||field(&source,"title")).unwrap_or("Motion Timeline"),"method":"motion-timeline:export_mp4","metadata":{"panelId":"plugin:motion-timeline:timeline","docPath":path,"docRevision":revision}}),
    )
}
