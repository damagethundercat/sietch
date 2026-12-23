#[cfg(test)]
mod tests;

use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value as V};
use std::{
    collections::HashMap,
    fs,
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    job_id: String,
    generator_id: String,
    output_dir: PathBuf,
    space_dir: Option<PathBuf>,
    #[serde(default)]
    params: V,
    #[serde(default)]
    config: V,
}
fn field<'a>(v: &'a V, key: &str) -> Option<&'a str> {
    v[key].as_str().filter(|s| !s.trim().is_empty())
}
fn send(v: V) {
    let mut out = io::stdout().lock();
    if writeln!(out, "{v}").and_then(|_| out.flush()).is_err() {
        eprintln!("stdout unavailable")
    }
}
fn notification(
    job: &str,
    stage: &str,
    percent: Option<f64>,
    message: &str,
    preview: Option<&Path>,
) -> V {
    let mut params = json!({"jobId":job,"stage":stage,"message":message});
    if let Some(n) = percent {
        params["percent"] = json!(n)
    }
    if let Some(path) = preview {
        params["previewPath"] = json!(path)
    }
    json!({"jsonrpc":"2.0","method":"plugin.progress","params":params})
}
fn progress(job: &str, stage: &str, percent: Option<f64>, message: &str, preview: Option<&Path>) {
    send(notification(job, stage, percent, message, preview))
}
fn response(id: V, result: Result<V>, code: i32) -> V {
    match result {
        Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
        Err(e) => json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":format!("{e:#}")}}),
    }
}
fn parse(line: &str) -> std::result::Result<V, V> {
    let v: V = serde_json::from_str(line)
        .map_err(|_| response(V::Null, Err(anyhow::anyhow!("Parse error")), -32700))?;
    if v["jsonrpc"] != "2.0"
        || !v["method"].is_string()
        || !(v["id"].is_null() || v["id"].is_string() || v["id"].is_number())
    {
        return Err(response(
            V::Null,
            Err(anyhow::anyhow!("Invalid Request")),
            -32600,
        ));
    }
    Ok(v)
}

fn main() {
    let mut sessions = HashMap::<String, Session>::new();
    let jobs = Arc::new(Mutex::new(HashMap::<String, Arc<AtomicBool>>::new()));
    let mut handles: Vec<thread::JoinHandle<()>> = vec![];
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        handles.retain(|h| !h.is_finished());
        let v = match parse(&line) {
            Ok(v) => v,
            Err(e) => {
                send(e);
                continue;
            }
        };
        let p = &v["params"];
        let request_id = v.get("id").cloned();
        let reply = move |res, code| {
            if let Some(id) = request_id {
                send(response(id, res, code))
            }
        };
        match v["method"].as_str().unwrap() {
            "plugin.unload" => {
                sessions.clear();
                reply(Ok(json!({"unloaded":true})), -32000)
            }
            "plugin.cancel" => {
                let cancelled = field(p, "jobId").is_some_and(|id| {
                    jobs.lock()
                        .unwrap()
                        .get(id)
                        .is_some_and(|c| !c.swap(true, Ordering::SeqCst))
                });
                reply(Ok(json!({"cancelled":cancelled})), 0)
            }
            "plugin.generate" => {
                let r: Request = match serde_json::from_value::<Request>(p.clone()) {
                    Ok(r) if !r.job_id.trim().is_empty() => r,
                    _ => {
                        reply(
                            Err(anyhow::anyhow!(
                                "Invalid generation parameters or missing jobId"
                            )),
                            -32602,
                        );
                        continue;
                    }
                };
                let cancel = Arc::new(AtomicBool::new(false));
                let id = r.job_id.clone();
                let jobs = jobs.clone();
                {
                    let mut map = jobs.lock().unwrap();
                    if map.contains_key(&id) {
                        reply(Err(anyhow::anyhow!("Duplicate jobId")), -32602);
                        continue;
                    }
                    map.insert(id.clone(), cancel.clone());
                }
                let session = field(&r.params, "exportId").and_then(|id| sessions.remove(id));
                handles.push(thread::spawn(move || {
                    let result = ffmpeg::generate(r, session, &cancel);
                    jobs.lock().unwrap().remove(&id);
                    if cancel.load(Ordering::SeqCst) {
                        reply(Err(anyhow::anyhow!("Cancelled")), -32800)
                    } else {
                        reply(result, -32000)
                    }
                }));
            }
            "plugin.describe" => reply(describe(&p["config"]), -32000),
            "plugin.action" => reply(action(p, &mut sessions), -32602),
            _ => reply(Err(anyhow::anyhow!("Method not found")), -32601),
        }
    }
    for h in handles {
        let _ = h.join();
    }
}
mod ffmpeg;
mod video;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
fn describe(c: &V) -> Result<V> {
    let version = ffmpeg::detect(c).map(|(_, v)| v);
    let actions = [
        "export_begin",
        "export_push_frames",
        "export_cancel",
        "inspect_space",
        "import_audio",
        "read_audio",
        "read_video",
    ]
    .map(|id| json!({"id":id,"label":id,"description":id.replace('_'," ")}));
    Ok(
        json!({"healthy":true,"doctor":[{"name":"FFmpeg","ok":version.is_some(),"detail":version.as_deref().unwrap_or("FFmpeg unavailable")}],"actions":actions,
"generators":[{"modelId":"motion-timeline:export_mp4","pluginId":"motion-timeline","generatorId":"export_mp4","label":"Motion MP4","mediaKind":"video","available":version.is_some(),"description":"Panel frames, or headless background, video tracks and audio","paramsSchema":[{"key":"docPath","kind":"text","label":"문서","defaultValue":"motion.json"},{"key":"crf","kind":"number","label":"CRF","min":10,"max":35}]}]}),
    )
}
fn uuid() -> String {
    use std::hash::{BuildHasher, RandomState};
    let n = || RandomState::new().hash_one(0u64);
    let (a, b) = (n(), n());
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        a >> 32,
        (a >> 16) & 65535,
        a & 4095,
        0x8000 | (b >> 48) & 16383,
        b & 0xffffffffffff
    )
}
fn relative(s: &str) -> Result<&str> {
    ensure!(
        s.split('/')
            .all(|p| !p.is_empty() && !p.ends_with(['.', ' ']) && !p.contains(['\\', ':', '\0'])),
        "Invalid relative path"
    );
    Ok(s)
}
fn existing(root: &Path, s: &str) -> Result<PathBuf> {
    let path = root.join(relative(s)?);
    ensure!(path.canonicalize()? == path, "Redirected path");
    Ok(path)
}
fn scratch(root: &Path) -> Result<PathBuf> {
    let path = root.join("scratch");
    if !path.exists() {
        fs::create_dir(&path)?;
    }
    existing(root, "scratch")
}
fn audio_ext(s: &str) -> Result<String> {
    let e = s.to_ascii_lowercase();
    ensure!(
        matches!(
            e.as_str(),
            "wav" | "mp3" | "aac" | "m4a" | "ogg" | "flac" | "opus" | "webm"
        ),
        "Unsupported audio"
    );
    Ok(e)
}
fn audio(root: &Path, s: &str) -> Result<PathBuf> {
    ensure!(
        ["assets/", "scratch/", "docs/motion-timeline/"]
            .iter()
            .any(|d| s.starts_with(d)),
        "Invalid audio location"
    );
    audio_ext(s.rsplit_once('.').context("Missing extension")?.1)?;
    let p = existing(root, s)?;
    ensure!(p.is_file(), "Expected audio file");
    Ok(p)
}
fn write_new(p: &Path, b: &[u8]) -> Result<()> {
    let mut f = fs::File::create_new(p)?;
    f.write_all(b)?;
    Ok(())
}
struct Session {
    root: PathBuf,
    dir: PathBuf,
    params: V,
    total: u64,
    received: u64,
    ext: String,
    sound: Option<PathBuf>,
    /// Video tracks whose audio joins the mix. Their picture is in the frames.
    clips: Vec<video::Clip>,
}
impl Session {
    fn check(&self) -> Result<()> {
        ensure!(
            self.dir.canonicalize()? == self.dir,
            "Invalid session directory"
        );
        Ok(())
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        if self.check().is_ok() {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}
fn dimensions(p: &V) -> Result<(u64, u64, u64)> {
    let get = |k: &str| p[k].as_u64().unwrap_or(0);
    let (w, h, f) = (get("width"), get("height"), get("fps"));
    ensure!(
        [w, h].iter().all(|n| (2..=8192).contains(n) && n % 2 == 0) && (12..=60).contains(&f),
        "Expected even dimensions 2–8192 and fps 12–60"
    );
    Ok((w, h, f))
}
fn doc_path(p: &V) -> Result<&str> {
    let path = relative(field(p, "docPath").unwrap_or("motion.json"))?;
    ensure!(path.ends_with(".json"), "Expected JSON");
    Ok(path)
}
fn action(request: &V, map: &mut HashMap<String, Session>) -> Result<V> {
    let p = &request["params"];
    let space = field(request, "spaceDir").or_else(|| field(p, "spaceDir"));
    let root = || -> Result<PathBuf> {
        let r = Path::new(space.context("Missing spaceDir")?);
        ensure!(r.is_absolute() && r.is_dir(), "Invalid Space");
        Ok(r.canonicalize()?)
    };
    match field(request, "action").unwrap_or("") {
        "export_begin" => {
            let root = root()?;
            let (w, h, _) = dimensions(p)?;
            doc_path(p)?;
            let total = p["totalFrames"].as_u64().unwrap_or(0);
            ensure!((1..=216000).contains(&total), "Invalid frame count");
            let tracks = match &p["videos"] {
                V::Null => &[][..],
                v => v.as_array().context("videos must be an array")?,
            };
            ensure!(
                tracks.len() <= video::MAX_TRACKS,
                "At most {} video tracks",
                video::MAX_TRACKS
            );
            let clips = tracks
                .iter()
                .map(|t| video::resolve(&root, t, (w, h)))
                .collect::<Result<_>>()?;
            let id = uuid();
            let dir = scratch(&root)?.join(format!(".motion-export-{id}"));
            fs::create_dir(&dir)?;
            let mut session = Session {
                root,
                dir,
                total,
                params: p.clone(),
                received: 0,
                ext: String::new(),
                sound: None,
                clips,
            };
            session.check()?;
            session.sound = if let Some(data) = field(p, "audioBase64") {
                let ext = audio_ext(field(p, "audioExt").unwrap_or("wav"))?;
                let file = session.dir.join(format!("audio.{ext}"));
                write_new(&file, &B64.decode(data)?)?;
                session.params["audioBase64"] = V::Null;
                Some(file)
            } else {
                field(p, "audioRelPath")
                    .map(|s| audio(&session.root, s))
                    .transpose()?
            };
            map.insert(id.clone(), session);
            Ok(json!({"exportId":id}))
        }
        "export_push_frames" | "export_cancel" => {
            let id = field(p, "exportId").context("Missing exportId")?;
            let s = map.get_mut(id).context("Unknown exportId")?;
            if space.is_some() {
                ensure!(root()? == s.root, "Space mismatch");
            }
            if request["action"] == "export_cancel" {
                map.remove(id);
                return Ok(json!({"cancelled":true}));
            }
            s.check()?;
            for frame in p["frames"].as_array().context("Missing frames")? {
                let ext = field(frame, "ext").unwrap_or("png");
                ensure!(
                    matches!(ext, "png" | "jpg") && (s.ext.is_empty() || s.ext == ext),
                    "Invalid frame format"
                );
                ensure!(
                    s.received < s.total && frame["index"].as_u64() == Some(s.received),
                    "Expected frame {}",
                    s.received
                );
                let bytes = B64.decode(field(frame, "dataBase64").context("Missing data")?)?;
                if ext == "png" {
                    let (w, h, _) = dimensions(&s.params)?;
                    ensure!(
                        bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                            && bytes.get(16..20) == Some(&(w as u32).to_be_bytes()[..])
                            && bytes.get(20..24) == Some(&(h as u32).to_be_bytes()[..]),
                        "Invalid PNG or dimensions"
                    );
                } else {
                    ensure!(bytes.starts_with(&[0xff, 0xd8]), "Invalid JPEG")
                }
                write_new(
                    &s.dir.join(format!("frame_{:06}.{ext}", s.received)),
                    &bytes,
                )?;
                s.ext = ext.into();
                s.received += 1;
            }
            Ok(json!({"received":s.received}))
        }
        "inspect_space" => {
            let root = root()?;
            let mut docs = vec![];
            let mut files = vec![];
            for dir in ["docs/motion-timeline", "assets", "scratch"] {
                if let Ok(path) = existing(&root, dir) {
                    for entry in fs::read_dir(path)?.flatten() {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        let rel = format!("{dir}/{name}");
                        if dir.starts_with("docs")
                            && name.ends_with(".json")
                            && existing(&root, &rel).is_ok_and(|p| p.is_file())
                        {
                            docs.push(name)
                        } else if audio(&root, &rel).is_ok() {
                            files.push(rel)
                        }
                    }
                }
            }
            docs.sort();
            files.sort();
            let version = ffmpeg::detect(&request["config"]).map(|(_, v)| v);
            Ok(
                json!({"docs":docs,"audioFiles":files,"ffmpegAvailable":version.is_some(),"ffmpegVersion":version,"defaultFps":request["config"]["defaultFps"]}),
            )
        }
        "import_audio" => {
            let ext = audio_ext(field(p, "audioExt").context("Missing audioExt")?)?;
            let name = format!("motion-{}.{ext}", uuid());
            let bytes = B64.decode(field(p, "audioBase64").context("Missing audio")?)?;
            ensure!(bytes.len() <= 32 * 1024 * 1024, "Audio exceeds 32 MiB");
            write_new(&scratch(&root()?)?.join(&name), &bytes)?;
            Ok(json!({"filePath":format!("scratch/{name}")}))
        }
        "read_audio" => {
            let file = audio(&root()?, field(p, "filePath").context("Missing filePath")?)?;
            ensure!(
                file.metadata()?.len() <= 32 * 1024 * 1024,
                "Audio exceeds 32 MiB"
            );
            Ok(json!({"dataBase64":B64.encode(fs::read(file)?)}))
        }
        "read_video" => {
            let file = video::source(&root()?, field(p, "src").context("Missing src")?)?;
            ensure!(
                file.metadata()?.len() <= 64 * 1024 * 1024,
                "Video exceeds 64 MiB. Import it to the Canvas and use artifactId"
            );
            let mime = match file.extension().and_then(|e| e.to_str()) {
                Some(e) if e.eq_ignore_ascii_case("webm") => "video/webm",
                _ => "video/mp4",
            };
            Ok(json!({"mimeType":mime,"dataBase64":B64.encode(fs::read(file)?)}))
        }
        _ => bail!("Unknown action"),
    }
}
