use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn command(path: &Path) -> Command {
    let mut cmd = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.stdin(Stdio::null());
    cmd
}
fn stop(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        let _ = command(Path::new("taskkill.exe"))
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .output();
    }
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .output();
    }
    let _ = child.kill();
    let _ = child.wait();
}
fn detect(c: &V, name: &'static str) -> Option<(PathBuf, String)> {
    let exe = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let mut candidates: Vec<PathBuf> = field(c, &format!("{name}Path"))
        .map(PathBuf::from)
        .into_iter()
        .collect();
    candidates.extend(
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .filter(|d| d.is_absolute())
            .map(|d| d.join(&exe)),
    );
    if name == "blender" {
        #[cfg(windows)]
        {
            let root = PathBuf::from(
                std::env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into()),
            )
            .join("Blender Foundation");
            let mut dirs: Vec<_> = fs::read_dir(root)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("Blender "))
                .collect();
            dirs.sort_by_key(|d| {
                std::cmp::Reverse(
                    d.file_name()
                        .to_string_lossy()
                        .split([' ', '.'])
                        .filter_map(|p| p.parse::<u32>().ok())
                        .collect::<Vec<_>>(),
                )
            });
            candidates.extend(dirs.iter().map(|d| d.path().join(&exe)));
        }
        #[cfg(target_os = "macos")]
        candidates.push("/Applications/Blender.app/Contents/MacOS/Blender".into());
        #[cfg(target_os = "linux")]
        candidates.extend([
            "/usr/bin/blender".into(),
            "/snap/bin/blender".into(),
            "/opt/blender/blender".into(),
        ]);
    }
    for path in candidates.into_iter().filter(|p| p.is_file()) {
        let Ok(mut child) = command(&path)
            .arg(if name == "blender" {
                "--version"
            } else {
                "-version"
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        let pipe = child.stdout.take()?;
        let reader = thread::spawn(move || {
            io::BufReader::new(pipe)
                .lines()
                .map_while(Result::ok)
                .find(|s| s.to_lowercase().starts_with(name))
        });
        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait().ok()? {
                if let (true, Ok(Some(version))) = (status.success(), reader.join()) {
                    return Some((path, version));
                }
                break;
            }
            if start.elapsed() > Duration::from_secs(4) {
                stop(&mut child);
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
    None
}
pub(super) fn describe(b: Option<&str>, f: Option<&str>) -> V {
    let manifest: V = serde_json::from_str(include_str!("../sietch-plugin.json")).unwrap();
    let doc =
        json!({"key":"docPath","label":"장면 경로","kind":"text","defaultValue":"scene.json"});
    let specs = [
        ("render_still", "Blender 스틸", "image"),
        ("render_turntable", "Blender 턴테이블", "video"),
    ];
    let generators = specs.map(|(id, label, kind)| {
        let mut schema = vec![doc.clone()];
        for (index, key) in [(2, "engine"), (3, "samples")] {
            let mut spec = manifest["settingsSchema"][index].clone();
            spec["key"] = json!(key);
            spec.as_object_mut().unwrap().remove("defaultValue");
            schema.push(spec);
        }
        for (key, label, min, max, n) in [
            ("width", "너비", 4, 8192, 1024),
            ("height", "높이", 4, 8192, 1024),
            ("frames", "프레임", 12, 240, 120),
            ("fps", "FPS", 1, 120, 24),
        ] {
            if kind == "image" && matches!(key, "frames" | "fps") {
                continue;
            }
            schema.push(json!({
                "key":key, "label":label, "kind":"number", "min":min, "max":max, "defaultValue":n
            }));
        }
        if kind == "image" {
            for (key, label) in [
                ("cameraYaw", "수평 각도"),
                ("cameraPitch", "수직 각도"),
                ("cameraDistance", "카메라 거리"),
                ("filmTransparent", "투명 배경"),
            ] {
                let field_type = if key == "filmTransparent" {
                    "boolean"
                } else {
                    "number"
                };
                schema.push(json!({"key":key, "label":label, "kind":field_type}));
            }
        }
        json!({
            "modelId":format!("blender-stage:{id}"), "pluginId":"blender-stage",
            "generatorId":id, "label":label, "mediaKind":kind, "available":b.is_some(),
            "resourceGroup":"gpu-vram", "paramsSchema":schema
        })
    });
    json!({
        "healthy":true, "resourceGroup":"gpu-vram", "idleTimeoutSecs":600,
        "generators":generators,
        "doctor":[
            {"name":"Blender","ok":b.is_some(),
             "detail":b.unwrap_or("Not found. Install Blender or set blenderPath. Preview only until then.")},
            {"name":"FFmpeg","ok":f.is_some(),"detail":f.unwrap_or("Using Blender's built-in encoder")}
        ],
        "actions":[
            {"id":"sync_scene","label":"장면 동기화","resourceGroup":"gpu-vram",
             "description":"Build .blend and proxy.glb from JSON or execute trusted Blender Python",
             "paramsSchema":[doc]},
            {"id":"inspect_space","label":"파일 목록","description":"List stage files and check render tools"},
            {"id":"read_binary_doc","label":"GLB 읽기","description":"Read a Space GLB up to 32 MiB",
             "paramsSchema":[{"key":"path","kind":"text","label":"GLB","required":true}]}
        ]
    })
}
fn root(space: &Path) -> Result<PathBuf> {
    let space = space.canonicalize()?;
    let mut dir = space.clone();
    for name in ["docs", "blender-stage"] {
        dir.push(name);
        if !dir.try_exists()? {
            fs::create_dir(&dir)?
        }
        ensure!(
            dir.canonicalize()? == dir && dir.is_dir(),
            "Invalid documents directory"
        );
    }
    Ok(dir)
}
pub(super) fn local(root: &Path, name: &str) -> Result<PathBuf> {
    ensure!(!name.contains(".."), "Invalid document path");
    let mut path = root.to_owned();
    for part in name.split('/') {
        ensure!(
            !part.is_empty() && !part.contains(['\\', ':', '\0']) && !part.ends_with(['.', ' ']),
            "Invalid document path"
        );
        path.push(part);
        match path.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
            Ok(meta) => {
                ensure!(
                    !meta.is_symlink() && path.canonicalize()? == path,
                    "Document link rejected"
                );
            }
        }
    }
    Ok(path)
}
fn ext(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
fn list(root: &Path, dir: &Path, files: &mut Vec<String>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.symlink_metadata()?.is_symlink() || path.canonicalize()? != path {
            continue;
        }
        if path.is_dir() {
            list(root, &path, files)?
        } else if matches!(ext(&path).as_str(), "json" | "glb" | "blend" | "py") {
            files.push(
                path.strip_prefix(root)?
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
    Ok(())
}
pub(super) fn query(info: bool, p: &V) -> Result<V> {
    let c = &p["config"];
    let action = field(p, "action").unwrap_or("");
    if info || action == "inspect_space" {
        let b = detect(c, "blender").map(|v| v.1);
        let f = detect(c, "ffmpeg").map(|v| v.1);
        if info {
            return Ok(describe(b.as_deref(), f.as_deref()));
        }
        let dir = root(Path::new(field(p, "spaceDir").context("Missing spaceDir")?))?;
        let mut files = vec![];
        list(&dir, &dir, &mut files)?;
        files.sort();
        return Ok(
            json!({"files":files,"blenderAvailable":b.is_some(),"blenderVersion":b,"ffmpegAvailable":f.is_some(),"ffmpegVersion":f}),
        );
    }
    let dir = root(Path::new(field(p, "spaceDir").context("Missing spaceDir")?))?;
    let args = &p["params"];
    match action {
        "read_binary_doc" => {
            let name = field(args, "path").context("Missing GLB path")?;
            let path = local(&dir, name)?;
            ensure!(ext(&path) == "glb" && path.is_file(), "Expected GLB");
            let mut bytes = vec![];
            const MAX: u64 = 32 * 1024 * 1024;
            fs::File::open(path)?
                .take(MAX + 1)
                .read_to_end(&mut bytes)?;
            ensure!(bytes.len() as u64 <= MAX, "GLB exceeds 32 MiB");
            Ok(json!({"path":name,"base64":STANDARD.encode(&bytes),"sizeBytes":bytes.len()}))
        }
        "sync_scene" => execute(&dir, &dir, args, c, None, &AtomicBool::new(false)),
        _ => anyhow::bail!("Unknown action"),
    }
}
pub(super) fn generate(r: Request, cancel: &AtomicBool) -> Result<V> {
    ensure!(
        matches!(r.generator_id.as_str(), "render_still" | "render_turntable"),
        "Unknown generator"
    );
    let out = &r.output_dir;
    let space = if let Some(space) = &r.space_dir {
        space
    } else {
        let scratch = out
            .parent()
            .and_then(Path::parent)
            .context("Missing Space")?;
        ensure!(
            scratch.ends_with("scratch") && out.parent().unwrap().ends_with(".plugin-jobs"),
            "Invalid job directory"
        );
        scratch.parent().context("Missing Space")?
    };
    progress(&r.job_id, "prepare", Some(0.), "장면 준비", None);
    execute(&root(space)?, out, &r.params, &r.config, Some(&r), cancel)
}

pub(super) fn fraction(line: &str) -> Option<f64> {
    let sample = line.split_once("Sample ")?.1.split_whitespace().next()?;
    let (i, n) = sample.split_once('/')?;
    let n: f64 = n.parse().ok()?;
    (n > 0.).then_some((i.parse::<f64>().ok()? / n).clamp(0., 1.))
}
fn run(cmd: &mut Command, cancel: &AtomicBool, job: &str, frames: u64) -> Result<()> {
    ensure!(!cancel.load(Ordering::SeqCst), "Cancelled");
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let id = job.to_owned();
    let output = thread::spawn(move || {
        let mut frame = 1;
        let mut last = -1.;
        let mut tail = std::collections::VecDeque::new();
        for line in io::BufReader::new(stdout)
            .split(b'\n')
            .map_while(Result::ok)
        {
            let text = String::from_utf8_lossy(&line);
            if let Some(n) = text
                .split_once("Fra:")
                .and_then(|(_, s)| s.split_whitespace().next()?.parse::<u64>().ok())
            {
                frame = n.clamp(1, frames);
            }
            let pct = ((frame - 1) as f64 + fraction(&text).unwrap_or(0.)) * 98. / frames as f64;
            if !id.is_empty() && pct > last && (text.contains("Fra:") || text.contains("Sample ")) {
                progress(
                    &id,
                    "render",
                    Some(pct),
                    &format!("렌더링 {frame} / {frames}"),
                    None,
                );
                last = pct;
            }
            if tail.len() == 10 {
                tail.pop_front();
            }
            tail.push_back(text.chars().take(400).collect::<String>());
        }
        tail.into_iter().collect::<Vec<_>>().join("\n")
    });
    let errors = thread::spawn(move || {
        let mut tail = std::collections::VecDeque::new();
        for line in io::BufReader::new(stderr)
            .split(b'\n')
            .map_while(Result::ok)
        {
            if tail.len() == 8 {
                tail.pop_front();
            }
            tail.push_back(
                String::from_utf8_lossy(&line)
                    .chars()
                    .take(512)
                    .collect::<String>(),
            );
        }
        tail.into_iter().collect::<Vec<_>>().join("\n")
    });
    let status = loop {
        if cancel.load(Ordering::SeqCst) {
            stop(&mut child);
            anyhow::bail!("Cancelled")
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        thread::sleep(Duration::from_millis(60));
    };
    let tail = output.join().unwrap_or_default();
    let err = errors.join().unwrap_or_default();
    ensure!(status.success(), "Render failed: {tail}\n{err}");
    Ok(())
}
struct Work(PathBuf);
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn execute(
    dir: &Path,
    out: &Path,
    p: &V,
    c: &V,
    request: Option<&Request>,
    cancel: &AtomicBool,
) -> Result<V> {
    let sync = request.is_none();
    let video = request.is_some_and(|r| r.generator_id == "render_turntable");
    let job = request.map_or("", |r| &r.job_id);
    let name = field(p, "docPath").unwrap_or("scene.json");
    let source = local(dir, name)?;
    let kind = ext(&source);
    ensure!(
        kind == "json" || (sync && kind == "py") || (!sync && kind == "blend"),
        "Invalid source type"
    );
    ensure!(source.is_file(), "Missing {name}");
    let blend = local(
        dir,
        &Path::new(name)
            .with_extension("blend")
            .to_string_lossy()
            .replace('\\', "/"),
    )?;
    let proxy = local(dir, "proxy.glb")?;
    let engine = field(p, "engine")
        .or_else(|| field(c, "defaultEngine"))
        .unwrap_or("CYCLES");
    ensure!(
        matches!(engine, "CYCLES" | "BLENDER_EEVEE_NEXT"),
        "Invalid engine"
    );
    let number = |key: &str, default: u64, min, max| -> Result<u64> {
        let n = if p[key].is_null() {
            default
        } else {
            p[key].as_u64().context("Expected integer")?
        };
        ensure!((min..=max).contains(&n), "Invalid {key}");
        Ok(n)
    };
    let samples = number(
        "samples",
        c["defaultSamples"].as_u64().unwrap_or(32),
        4,
        512,
    )?;
    let width = number("width", 1024, 4, 8192)?;
    let height = number("height", 1024, 4, 8192)?;
    let frames = if video {
        number("frames", 120, 12, 240)?
    } else {
        1
    };
    let fps = number("fps", 24, 1, 120)?;
    ensure!(
        !video || (width % 2 == 0 && height % 2 == 0),
        "MP4 requires even dimensions"
    );
    let blender = detect(c, "blender")
        .context("Blender not found. Install it or set blenderPath.")?
        .0;
    let ffmpeg = if video { detect(c, "ffmpeg") } else { None };
    let result = out.join(if video { "turntable.mp4" } else { "still.png" });
    let work_path = out.join(format!(
        ".stage-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    fs::create_dir(&work_path)?;
    let work = Work(work_path);
    let script = work.0.join("render.py");
    let data = work.0.join("job.json");
    fs::write(&script, PYTHON)?;
    fs::write(
        &data,
        serde_json::to_vec(
            &json!({"params":p,"source":source,"kind":kind,"sync":sync,"blend":blend,"proxy":proxy,"engine":engine,"samples":samples,"width":width,"height":height,"frames":frames,"fps":fps,"gpu":c["useGpu"].as_bool().unwrap_or(true),"result":result,"external":ffmpeg.is_some()}),
        )?,
    )?;
    let mut cmd = command(&blender);
    cmd.args([
        "--background",
        "--factory-startup",
        "--disable-autoexec",
        "--python-exit-code",
        "1",
        "--python",
    ])
    .arg(script)
    .arg("--")
    .arg(data);
    run(&mut cmd, cancel, job, frames)?;
    if sync {
        ensure!(blend.is_file() && proxy.is_file(), "Missing Blender export");
        return Ok(json!({"blendPath":blend,"proxyGlbPath":proxy}));
    }
    if let Some((ff, _)) = ffmpeg {
        progress(job, "encode", Some(99.), "MP4 인코딩", None);
        run(
            command(&ff)
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-y",
                    "-framerate",
                    &fps.to_string(),
                    "-start_number",
                    "1",
                    "-i",
                ])
                .arg(work.0.join("%04d.png"))
                .args([
                    "-c:v",
                    "libx264",
                    "-pix_fmt",
                    "yuv420p",
                    "-movflags",
                    "+faststart",
                ])
                .arg(&result),
            cancel,
            "",
            1,
        )?;
    }
    ensure!(result.metadata()?.len() > 0, "Empty output");
    progress(job, "done", Some(100.), "완료", None);
    let mut metadata = json!({"panelId":"plugin:blender-stage:stage","docPath":name,"engine":engine,"samples":samples});
    if video {
        metadata["frames"] = json!(frames);
        metadata["fps"] = json!(fps);
    }
    Ok(
        json!({"path":result,"method":format!("blender-stage:{}",request.unwrap().generator_id),"mediaKind":if video{"video"}else{"image"},"mimeType":if video{"video/mp4"}else{"image/png"},"label":if video{"Blender turntable"}else{"Blender still"},"metadata":metadata}),
    )
}

const PYTHON: &str = r##"
import bpy, math, os, json, sys, runpy
from mathutils import Vector
job=sys.argv[-1]
with open(job,encoding='utf8') as fp:
    j=json.load(fp)
for key in ('source','blend','proxy','result'):
    j[key]=j[key].removeprefix('\\\\?\\')
p=j['params'] or {}
ops=bpy.ops
def color(c):
    if isinstance(c,str):
        return [float(int(c[i:i+2],16)/255)**2.2 for i in (1,3,5)]
    return c[:3]
def aim(obj,target):
    obj.rotation_euler=(Vector(target)-obj.location).to_track_quat('-Z','Y').to_euler()
doc={}
if j['kind']=='blend':
    ops.wm.open_mainfile(filepath=j['source'],use_scripts=False)
else:
    ops.wm.read_factory_settings(use_empty=True)
    if j['kind']=='py':
        runpy.run_path(j['source'],run_name='__main__')
    else:
        with open(j['source'],encoding='utf-8-sig') as fp:
            doc=json.load(fp)
        mesh=ops.mesh
        makers={'box':mesh.primitive_cube_add,'sphere':lambda:mesh.primitive_uv_sphere_add(segments=64,ring_count=32),
                'torus':lambda:mesh.primitive_torus_add(major_segments=80,minor_segments=32,major_radius=1,minor_radius=.28),
                'plane':mesh.primitive_plane_add,'cone':lambda:mesh.primitive_cone_add(vertices=64),
                'cylinder':lambda:mesh.primitive_cylinder_add(vertices=64)}
        for item in doc['objects']:
            kind=item.get('type',item.get('shape'))
            makers[kind]()
            obj=bpy.context.object
            obj.name=item.get('name',kind)
            obj.location=item.get('position',[0]*3)
            obj.rotation_euler=list(map(math.radians,item.get('rotation',[0]*3)))
            obj.scale=item.get('scale',[1]*3)
            for poly in obj.data.polygons:
                poly.use_smooth=kind in ('sphere','torus') or (kind in ('cone','cylinder') and len(poly.vertices)<=4)
            m=item.get('material',{})
            mat=bpy.data.materials.new(obj.name)
            mat.use_nodes=True
            shader=mat.node_tree.nodes.get('Principled BSDF').inputs
            shader['Base Color'].default_value=(*color(m.get('color','#cccccc')),1)
            shader['Metallic'].default_value=m.get('metallic',0)
            shader['Roughness'].default_value=m.get('roughness',.4)
            obj.data.materials.append(mat)
        for light in doc.get('lights',[{'position':xyz,'intensity':power} for xyz,power in [([-4,-4,6],700),([4,-2,3],250),([1,4,5],900)]]):
            ops.object.light_add(type=light.get('type','area').upper(),location=light['position'])
            obj=bpy.context.object
            obj.data.energy=light.get('intensity',500)
            obj.data.color=color(light.get('color','#ffffff'))
            if obj.type=='LIGHT' and obj.data.type=='AREA':
                obj.data.size=light.get('size',4)
            aim(obj,[0,0,1])
s=bpy.context.scene
r=s.render
if j['kind']=='json':
    s.world=bpy.data.worlds.new('Studio')
    s.world.color=color(doc.get('background','#18181b'))
cam=doc.get('camera',{})
target=Vector(p.get('cameraTarget',cam.get('target',[0,0,1])))
new=s.camera is None
if new:
    ops.object.camera_add()
    s.camera=bpy.context.object
    s.camera.data.angle=math.radians(cam.get('fov',40))
camera=s.camera
delta=camera.location-target
yaw=p.get('cameraYaw',cam.get('yaw',32 if new else math.degrees(math.atan2(delta.x,-delta.y))))
pitch=math.radians(p.get('cameraPitch',cam.get('pitch',20 if new else math.degrees(math.atan2(delta.z,math.hypot(delta.x,delta.y))))))
distance=p.get('cameraDistance',cam.get('distance',8 if new else delta.length or 8))
def orbit(deg):
    a=math.radians(deg)
    camera.location=target+distance*Vector((math.sin(a)*math.cos(pitch),-math.cos(a)*math.cos(pitch),math.sin(pitch)))
    aim(camera,target)
if new or any(k.startswith('camera') for k in p):
    camera.rotation_mode='XYZ'
    orbit(yaw)
r.engine='BLENDER_EEVEE' if j['engine']=='BLENDER_EEVEE_NEXT' and bpy.app.version>=(5,0,0) else j['engine']
s.cycles.samples=j['samples']
if hasattr(s,'eevee') and hasattr(s.eevee,'taa_render_samples'):
    s.eevee.taa_render_samples=j['samples']
s.cycles.device='CPU'
if j['gpu'] and r.engine=='CYCLES':
    prefs=bpy.context.preferences.addons['cycles'].preferences
    for backend in ['OPTIX','CUDA','METAL','HIP','ONEAPI']:
        try:
            prefs.compute_device_type=backend
            prefs.refresh_devices()
            if any(d.type==backend for d in prefs.devices):
                for d in prefs.devices:
                    d.use=d.type==backend
                s.cycles.device='GPU'
                break
        except (TypeError,RuntimeError):
            pass
r.resolution_x,r.resolution_y,r.resolution_percentage=j['width'],j['height'],100
r.film_transparent=p.get('filmTransparent',r.film_transparent)
bpy.context.preferences.filepaths.save_version=0
if j['sync']:
    ops.wm.save_as_mainfile(filepath=j['blend'])
    ops.export_scene.gltf(filepath=j['proxy'],export_format='GLB',export_yup=True)
else:
    count=j['frames']
    r.use_file_extension=False
    if count>1:
        camera=camera.copy()
        s.collection.objects.link(camera)
        camera.rotation_mode='XYZ'
        camera.parent=None
        camera.constraints.clear()
        camera.animation_data_clear()
        s.camera=camera
        s.frame_start,s.frame_end,r.fps,r.fps_base=1,count,j['fps'],1
        for frame in range(1,count+1):
            orbit(yaw+360*(frame-1)/count)
            camera.keyframe_insert(data_path='location',frame=frame)
            camera.keyframe_insert(data_path='rotation_euler',frame=frame)
        s.frame_set(1)
    if j['kind']=='json':
        ops.wm.save_as_mainfile(filepath=j['blend'])
    if count>1 and not j['external']:
        if hasattr(r.image_settings,'media_type'):
            r.image_settings.media_type='VIDEO'
        r.image_settings.file_format='FFMPEG'
        r.ffmpeg.format='MPEG4'
        r.ffmpeg.codec='H264'
        r.filepath=j['result']
        bpy.app.handlers.render_pre.append(lambda scene,*args: print('Fra:',scene.frame_current,flush=True))
        ops.render.render(animation=True)
    else:
        if hasattr(r.image_settings,'media_type'):
            r.image_settings.media_type='IMAGE'
        r.image_settings.file_format='PNG'
        r.image_settings.color_mode='RGBA'
        for frame in range(1,count+1):
            print('Fra:',frame,flush=True)
            if count>1:
                s.frame_set(frame)
            r.filepath=j['result'] if count==1 else os.path.join(os.path.dirname(job),f'{frame:04}.png')
            ops.render.render(write_still=True)
"##;
