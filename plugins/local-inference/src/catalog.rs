use super::*;
use std::collections::{BinaryHeap, HashSet};
use std::env;

pub struct Paths {
    pub h3: Option<PathBuf>,
    pub server: Option<PathBuf>,
    pub sd: Option<PathBuf>,
    pub root: Option<PathBuf>,
}

const MODEL_SUBDIRS: &[&str] = &[
    "checkpoints",
    "diffusion_models",
    "unet",
    "loras",
    "vae",
    "text_encoders",
    "clip",
];

const ROOTS_VAR: &str = "SIETCH_LOCAL_INFERENCE_ROOTS";

fn has_weight_extension(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        ["gguf", "safetensors", "ckpt"]
            .iter()
            .any(|s| ext.eq_ignore_ascii_case(s))
    })
}

fn dir_has_weight(dir: &Path, depth: usize) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for e in entries.flatten().take(48) {
        let Ok(ty) = e.file_type() else { continue };
        let path = e.path();
        if ty.is_file() && has_weight_extension(&path) {
            return true;
        }
        if ty.is_dir() && depth > 0 && dir_has_weight(&path, depth - 1) {
            return true;
        }
    }
    false
}

pub(crate) fn score_models_dir(dir: &Path) -> usize {
    if !dir.is_dir() {
        return 0;
    }
    let mut subdirs = 0usize;
    let mut populated = 0usize;
    for sub in MODEL_SUBDIRS {
        let p = dir.join(sub);
        if p.is_dir() {
            subdirs += 1;
            if dir_has_weight(&p, 2) {
                populated += 1;
            }
        }
    }
    if subdirs == 0 {
        return 0;
    }
    // Strongly prefer directories that actually hold model weights over empty installs.
    populated * 100 + subdirs
}

fn join_rel(base: &Path, rel: &str) -> PathBuf {
    let mut out = base.to_path_buf();
    for seg in rel.split('/').filter(|s| !s.is_empty()) {
        out.push(seg);
    }
    out
}

fn push_unique(list: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>, path: PathBuf) {
    if path.is_dir() && seen.insert(path.clone()) {
        list.push(path);
    }
}

/// Folders the user lists in SIETCH_LOCAL_INFERENCE_ROOTS, separated like PATH.
pub(crate) fn configured_roots(value: Option<std::ffi::OsString>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut seen = HashSet::new();
    for path in env::split_paths(&value.unwrap_or_default()).filter(|p| p.is_absolute()) {
        push_unique(&mut roots, &mut seen, path);
    }
    roots
}

/// Conventional per-user and system locations. Other drives and project folders need configuration.
fn standard_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut seen = HashSet::new();
    if let Some(home) = env::var_os("USERPROFILE").or_else(|| env::var_os("HOME")) {
        let home = PathBuf::from(home);
        for rel in ["", "Documents", "Downloads", "tools", "bin", ".local/bin"] {
            let p = if rel.is_empty() {
                home.clone()
            } else {
                join_rel(&home, rel)
            };
            push_unique(&mut roots, &mut seen, p);
        }
    }
    if let Some(local_app) = env::var_os("LOCALAPPDATA") {
        let base = PathBuf::from(local_app);
        push_unique(&mut roots, &mut seen, base.join("Programs"));
        push_unique(&mut roots, &mut seen, base);
    }
    #[cfg(not(windows))]
    {
        for abs in ["/opt", "/usr/local/bin"] {
            push_unique(&mut roots, &mut seen, PathBuf::from(abs));
        }
    }
    roots
}

fn skip_scan_dir(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.starts_with('.')
        || matches!(
            low.as_str(),
            "node_modules"
                | "target"
                | "venv"
                | "__pycache__"
                | "site-packages"
                | "python_embeded"
                | "python_embedded"
                | "custom_nodes"
                | "src"
                | "docs"
                | "tests"
                | "scripts"
                | "assets"
                | "output"
                | "outputs"
                | "input"
                | "inputs"
                | "temp"
                | "cache"
                | "logs"
                | "lib"
                | "include"
                | "windows"
                | "program files"
                | "program files (x86)"
                | "$recycle.bin"
                | "system volume information"
        )
        || MODEL_SUBDIRS.contains(&low.as_str())
}

fn scan_models_bfs(
    root: &Path,
    max_depth: usize,
    max_visits: usize,
    seen: &mut HashSet<PathBuf>,
    best: &mut Option<(usize, PathBuf)>,
) {
    let mut queue = std::collections::VecDeque::new();
    queue.push_back((root.to_path_buf(), 0usize));
    let mut visits = 0usize;
    while let Some((dir, depth)) = queue.pop_front() {
        if visits >= max_visits || !seen.insert(dir.clone()) {
            continue;
        }
        visits += 1;
        let score = score_models_dir(&dir);
        if score > 0 && best.as_ref().is_none_or(|(s, _)| score > *s) {
            *best = Some((score, dir.clone()));
        }
        if depth >= max_depth {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let Ok(ty) = e.file_type() else { continue };
            if !ty.is_dir() {
                continue;
            }
            let name = e.file_name();
            let name_str = name.to_string_lossy();
            if skip_scan_dir(&name_str) {
                continue;
            }
            if name_str.to_ascii_lowercase().contains("model") {
                queue.push_front((e.path(), depth + 1));
            } else {
                queue.push_back((e.path(), depth + 1));
            }
        }
    }
}

pub(crate) fn pick_best_models_dir(bases: &[PathBuf]) -> Option<PathBuf> {
    let mut best: Option<(usize, PathBuf)> = None;
    let mut seen = HashSet::new();
    for base in bases {
        scan_models_bfs(base, 4, 1500, &mut seen, &mut best);
    }
    best.map(|(_, p)| p)
}

fn on_path<'a>(names: &'a [&'a str]) -> impl Iterator<Item = PathBuf> + 'a {
    let dirs = env::split_paths(&env::var_os("PATH").unwrap_or_default()).collect::<Vec<_>>();
    dirs.into_iter().flat_map(|dir| {
        names
            .iter()
            .map(move |name| dir.join(format!("{name}{}", env::consts::EXE_SUFFIX)))
    })
}

fn binary(
    config: &V,
    key: &str,
    var: &str,
    names: &[&str],
    fallback: Vec<PathBuf>,
) -> Option<PathBuf> {
    field(config, key)
        .map(PathBuf::from)
        .into_iter()
        .chain(env::var_os(var).map(PathBuf::from))
        .chain(on_path(names))
        .chain(fallback)
        .find(|p| p.is_file())
}

fn discover_h3_fallbacks(bases: &[PathBuf]) -> Vec<PathBuf> {
    let bin = format!("h3-studio{}", env::consts::EXE_SUFFIX);
    let mut out = Vec::new();
    for base in bases {
        out.push(base.join(&bin));
        out.push(base.join("h3-studio").join(&bin));
        out.push(join_rel(base, "h3-studio/target/release").join(&bin));
    }
    out
}

fn discover_sd_fallbacks(bases: &[PathBuf]) -> Vec<PathBuf> {
    let bins = [
        format!("sd-cli{}", env::consts::EXE_SUFFIX),
        format!("sd{}", env::consts::EXE_SUFFIX),
    ];
    let subdirs = [
        "",
        "sd-cpp",
        "sd.cpp",
        "stable-diffusion.cpp",
        "stable-diffusion.cpp/build/bin",
        "stable-diffusion.cpp/build/bin/Release",
        "tools/sd-cpp",
        "bin",
    ];
    let mut out = Vec::new();
    for base in bases {
        for sub in subdirs {
            let dir = if sub.is_empty() {
                base.clone()
            } else {
                join_rel(base, sub)
            };
            for bin in &bins {
                out.push(dir.join(bin));
            }
        }
    }
    out
}

fn discover_h3_dll(bases: &[PathBuf]) -> Option<PathBuf> {
    if let Some(p) = env::var_os("H3_DLL_PATH").map(PathBuf::from) {
        if p.is_file() {
            return Some(p);
        }
    }
    let dll = if cfg!(windows) { "h3.dll" } else { "libh3.so" };
    for base in bases {
        let tela = base.join("tela");
        if !tela.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&tela).into_iter().flatten().flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let name = entry.file_name();
            if !name.to_string_lossy().starts_with("build") {
                continue;
            }
            for cand in [p.join("Release").join(dll), p.join(dll)] {
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    None
}

impl Paths {
    pub fn new(config: &V) -> Self {
        let configured = configured_roots(env::var_os(ROOTS_VAR));
        let standard = standard_roots();
        let bases = [configured.as_slice(), &standard].concat();
        let root = field(config, "modelsRoot")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                ["SIETCH_MODELS_DIR", "COMFYUI_MODELS", "SD_MODELS_DIR"]
                    .into_iter()
                    .filter_map(env::var_os)
                    .map(PathBuf::from)
                    .find(|p| p.is_dir())
            })
            .or_else(|| pick_best_models_dir(&configured))
            .or_else(|| pick_best_models_dir(&standard));
        let sd = binary(
            config,
            "sdCliPath",
            "SD_CLI_PATH",
            &["sd-cli", "sd"],
            discover_sd_fallbacks(&bases),
        );
        let server = field(config, "sdServerPath")
            .map(PathBuf::from)
            .into_iter()
            .chain(env::var_os("SD_SERVER_PATH").map(PathBuf::from))
            .chain(
                sd.as_ref()
                    .map(|p| p.with_file_name(format!("sd-server{}", env::consts::EXE_SUFFIX))),
            )
            .chain(on_path(&["sd-server"]))
            .find(|p| p.is_file());
        Self {
            root,
            h3: binary(
                config,
                "h3StudioPath",
                "H3_STUDIO_PATH",
                &["h3-studio"],
                discover_h3_fallbacks(&bases),
            ),
            sd,
            server,
        }
    }
}

fn walk(dir: &Path, visit: &mut impl FnMut(PathBuf)) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(ty) = e.file_type() else { continue };
        let path = e.path();
        if ty.is_dir() {
            walk(&path, visit);
        } else if ty.is_file() && has_weight_extension(&path) {
            visit(path);
        }
    }
}

fn scan_filtered(
    root: Option<&Path>,
    dirs: &[&str],
    needle: &str,
    limit: usize,
) -> (Vec<V>, usize) {
    let Some(root) = root else { return (vec![], 0) };
    let mut total = 0;
    let mut page = BinaryHeap::new();
    for dir in dirs {
        walk(&root.join(dir), &mut |path| {
            let label = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            // The label includes the hint. Protocol v1 also searches the native path value.
            if !needle.is_empty()
                && !label.to_lowercase().contains(needle)
                && !path.to_string_lossy().to_lowercase().contains(needle)
            {
                return;
            }
            total += 1;
            // Directory order is unspecified. Keep only the smallest labels seen so far.
            let candidate = (label, path);
            if page.len() < limit {
                page.push(candidate);
            } else if let Some(mut last) = page.peek_mut() {
                if candidate < *last {
                    *last = candidate;
                }
            }
        });
    }
    let items = page
        .into_sorted_vec()
        .into_iter()
        .map(|(label, path)| {
            let hint = label.rsplit_once('/').unwrap().0;
            json!({"label":label,"value":path,"hint":hint})
        })
        .collect();
    (items, total)
}

pub fn scan(root: Option<&Path>, dirs: &[&str]) -> Vec<V> {
    scan_filtered(root, dirs, "", usize::MAX).0
}

fn h3_json(paths: &Paths, config: &V, action: &str) -> Result<V> {
    let exe = paths
        .h3
        .as_ref()
        .context("Set h3StudioPath or H3_STUDIO_PATH")?;
    let mut cmd = runner::command(exe);
    cmd.args([action, "--json"]);
    if let Some(root) = &paths.root {
        cmd.arg("--models-dir").arg(root);
    }
    if action == "doctor" {
        if let Some(dll) = field(config, "h3DllPath") {
            cmd.args(["--dll", dll]);
        }
    }
    Ok(serde_json::from_str(&runner::probe(cmd)?)?)
}
/// Structured `baked_lora` lookup from `h3-studio models --json` (no filename guessing).
pub fn baked_lora_for(paths: &Paths, config: &V, checkpoint: &str) -> Option<String> {
    let models = h3_json(paths, config, "models").ok()?;
    let target = Path::new(checkpoint);
    let target_name = target.file_name();
    models["dits"].as_array()?.iter().find_map(|d| {
        let p = d["path"].as_str()?;
        let matches = Path::new(p) == target
            || target_name.is_some_and(|n| Path::new(p).file_name() == Some(n));
        if matches {
            d["baked_lora"].as_str().map(str::to_owned)
        } else {
            None
        }
    })
}

fn options(models: &V, key: &str) -> Vec<V> {
    models[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let path = Path::new(m["path"].as_str()?);
            let folder = path.parent()?.file_name()?.to_string_lossy();
            let hint = match (key, m["baked_lora"].as_str()) {
                ("dits", Some(baked)) => format!("{folder} · baked:{baked}"),
                _ => folder.into_owned(),
            };
            Some(json!({"label":m["file_name"],"value":path,"hint":hint}))
        })
        .collect()
}
fn choices(names: &[&str]) -> Vec<V> {
    names.iter().map(|s| json!({"value":s,"label":s})).collect()
}
fn check(name: &str, ok: bool, detail: impl ToString) -> V {
    json!({"name":name,"ok":ok,"detail":detail.to_string()})
}
const CHECKPOINT_DIRS: &[&str] = &["checkpoints", "diffusion_models", "unet"];
const ENCODER_DIRS: &[&str] = &["clip", "text_encoders"];

pub(super) fn list_catalog(
    action: &str,
    params: &V,
    root: Option<&Path>,
    load_h3: impl FnOnce() -> V,
) -> Result<V> {
    let kind = params["kind"]
        .as_str()
        .unwrap_or("all")
        .to_ascii_lowercase();
    ensure!(
        matches!(kind.as_str(), "all" | "h3" | "sdcpp"),
        "Expected kind h3, sdCpp or all"
    );
    let limit = match &params["limit"] {
        V::Null => 30,
        V::Number(n) if n.is_i64() || n.is_u64() => n.as_u64().unwrap_or(0).clamp(1, 500) as usize,
        _ => anyhow::bail!("Expected integer limit"),
    };
    let mut result = json!({"limit":limit});
    let query = params["query"].as_str();
    if let Some(q) = query {
        result["query"] = json!(q);
    }
    let needle = query.unwrap_or_default().to_lowercase();
    let page = |items: Vec<V>, total: usize| {
        let returned = items.len();
        json!({"items":V::Array(items),"total":total,"returned":returned,"truncated":total > returned})
    };
    if kind != "sdcpp" {
        let models = load_h3();
        let category = |key| {
            let mut items = options(&models, key);
            if !needle.is_empty() {
                items.retain(|item| {
                    ["label", "value", "hint"].iter().any(|key| {
                        item[*key]
                            .as_str()
                            .is_some_and(|s| s.to_lowercase().contains(&needle))
                    })
                });
            }
            let total = items.len();
            items.truncate(limit);
            page(items, total)
        };
        result["h3"] = if action == "list_loras" {
            category("loras")
        } else {
            json!({
                "checkpoints":category("dits"), "textEncoders":category("text_encoders"),
                "videoVaes":category("video_vaes"), "audioVaes":category("audio_vaes"),
                "imageVaes":category("image_vaes")
            })
        };
    }
    if kind != "h3" {
        let category = |dirs: &[&str]| {
            let (items, total) = scan_filtered(root, dirs, &needle, limit);
            page(items, total)
        };
        result["sdCpp"] = if action == "list_loras" {
            category(&["loras"])
        } else {
            json!({"checkpoints":category(CHECKPOINT_DIRS),"vaes":category(&["vae"]),
                   "textEncoders":category(ENCODER_DIRS)})
        };
    }
    Ok(result)
}

pub fn query(config: &V, action: &str, params: &V) -> Result<V> {
    ensure!(
        matches!(action, "describe" | "doctor" | "list_models" | "list_loras"),
        "Unknown action"
    );
    let paths = Paths::new(config);
    let root = paths.root.as_deref();
    let load_h3 = || {
        h3_json(&paths, config, "models").unwrap_or_else(|e| {
            eprintln!("H3 models: {e}");
            V::Null
        })
    };
    if matches!(action, "list_models" | "list_loras") {
        return list_catalog(action, params, root, load_h3);
    }
    let (doctor, models) = thread::scope(|scope| {
        let diagnostic = scope.spawn(|| {
            h3_json(&paths, config, "doctor").unwrap_or_else(|e| json!({"error":e.to_string()}))
        });
        let models = if action == "doctor" {
            V::Null
        } else {
            load_h3()
        };
        (diagnostic.join().unwrap(), models)
    });
    let checkpoints = scan(root, CHECKPOINT_DIRS);
    let sd_ok = (paths.server.is_some() || paths.sd.is_some()) && !checkpoints.is_empty();
    let h3_ok = doctor["ok"] == true;
    let healthy = h3_ok || sd_ok;
    let h3_dll = field(&doctor["dll"], "path")
        .map(PathBuf::from)
        .or_else(|| field(config, "h3DllPath").map(PathBuf::from))
        .or_else(|| {
            discover_h3_dll(&[configured_roots(env::var_os(ROOTS_VAR)), standard_roots()].concat())
        });
    let h3_detail = {
        let mut parts = vec![paths
            .h3
            .as_deref()
            .unwrap_or(Path::new("H3 Studio"))
            .display()
            .to_string()];
        if doctor["dll"]["loaded"] == true {
            parts.push("DLL".into());
        }
        if doctor["ffmpeg"]["ok"] == true {
            parts.push("FFmpeg".into());
        }
        if let Some(n) = doctor["catalog"]["dits"].as_u64() {
            parts.push(format!("DiT {n}"));
        }
        if let Some(n) = doctor["catalog"]["loras"].as_u64() {
            parts.push(format!("LoRA {n}"));
        }
        if let Some(err) = field(&doctor, "error").or_else(|| field(&doctor["dll"], "error")) {
            parts.push(err.to_owned());
        }
        parts.join(" · ")
    };
    let checks = json!([
        check(
            "sd-server",
            paths.server.is_some(),
            paths
                .server
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "Not installed, using sd-cli".into())
        ),
        check("H3 Studio", h3_ok, h3_detail),
        check(
            "SD.cpp",
            sd_ok,
            paths
                .server
                .as_ref()
                .or(paths.sd.as_ref())
                .map(|p| format!("{} · {} checkpoints", p.display(), checkpoints.len()))
                .unwrap_or_else(|| "sd-cli not found. Install it or set sdCliPath".into())
        ),
        check(
            "Models",
            root.is_some(),
            root.map(|p| p.display().to_string())
                .unwrap_or_else(|| "Not found. Set modelsRoot".into())
        )
    ]);
    if action == "doctor" {
        let mut cmd = runner::command(Path::new("nvidia-smi"));
        cmd.args([
            "--query-gpu=name,memory.total,memory.free,driver_version",
            "--format=csv",
        ]);
        let gpu = runner::probe(cmd).unwrap_or_else(|e| format!("nvidia-smi unavailable: {e}"));
        return Ok(json!({"healthy":healthy,"doctor":checks,"h3":doctor,"gpu":gpu}));
    }
    let dits = options(&models, "dits");
    let vaes = scan(root, &["vae"]);
    let encoders = scan(root, ENCODER_DIRS);
    let loras = scan(root, &["loras"]);
    let h3_loras = options(&models, "loras");
    let h3_video_vaes = options(&models, "video_vaes");
    let manifest: V = serde_json::from_str(include_str!("../sietch-plugin.json"))?;
    let profile_store = profiles::load(&profiles::store_path(config)).unwrap_or_default();
    let (h3_profiles, h3_default_profile) = profiles::options_for(&profile_store, "h3-ref2va");
    let (sd_profiles, sd_default_profile) = profiles::options_for(&profile_store, "sd-cpp");
    let settings_schema = {
        let mut items = manifest["settingsSchema"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let detected = |key: &str| -> Option<String> {
            match key {
                "modelsRoot" => paths.root.as_ref().map(|p| p.display().to_string()),
                "h3StudioPath" => paths.h3.as_ref().map(|p| p.display().to_string()),
                "h3DllPath" => h3_dll.as_ref().map(|p| p.display().to_string()),
                "sdServerPath" => paths.server.as_ref().map(|p| p.display().to_string()),
                "sdCliPath" => paths.sd.as_ref().map(|p| p.display().to_string()),
                _ => None,
            }
        };
        for item in &mut items {
            let Some(key) = item["key"].as_str().map(str::to_owned) else {
                continue;
            };
            if let Some(found) = detected(&key) {
                item["defaultValue"] = json!(found);
                item["placeholder"] = json!("자동 감지됨");
            } else if key == "sdCliPath" {
                item["placeholder"] = json!("미설치 · sd-cli 실행 파일 경로를 선택하세요");
            } else {
                item["placeholder"] = json!("경로를 선택하세요");
            }
        }
        V::Array(items)
    };
    let mut h3_profile_field =
        json!({"key":"profile","label":"프로파일","kind":"select","options":h3_profiles});
    if let Some(def) = &h3_default_profile {
        h3_profile_field["defaultValue"] = json!(def);
    }
    let h3 = json!([
    h3_profile_field,
    {"key":"preset","label":"프리셋","kind":"select","defaultValue":"pika","options":choices(&["pika","turbo4","quality"])},
    {"key":"checkpoint","label":"H3 DiT","kind":"select","options":dits,"description":"Auto if omitted"},
    {"key":"videoVae","label":"Video VAE","kind":"select","options":h3_video_vaes,"description":"Auto if omitted"},
    {"key":"loras","label":"LoRAs","kind":"loras","options":h3_loras},
    {"key":"frames","label":"프레임","kind":"number","defaultValue":73,"min":22,"max":175,"description":"24fps, 17k+5 grid"},
    {"key":"size","label":"크기","kind":"select","defaultValue":"736x1312","options":choices(&["736x1312","1312x736","960x960","0x0"])},
    {"key":"seed","label":"시드","kind":"number","defaultValue":0,"min":0},
    {"key":"audio","label":"오디오","kind":"select","defaultValue":"auto","options":choices(&["auto","on","off"])},
    {"key":"teacache","label":"TeaCache 가속","kind":"boolean","defaultValue":false},
    {"key":"skipPresetLora","label":"프리셋 LoRA 끄기","kind":"boolean","defaultValue":false},
    {"key":"dryRun","label":"설정 검증만","kind":"boolean","defaultValue":false}
    ]);
    let mut sd_profile_field =
        json!({"key":"profile","label":"프로파일","kind":"select","options":sd_profiles});
    if let Some(def) = &sd_default_profile {
        sd_profile_field["defaultValue"] = json!(def);
    }
    let sd = json!([
    sd_profile_field,
    {"key":"checkpoint","label":"체크포인트","kind":"select","required":sd_default_profile.is_none(),"options":checkpoints},
    {"key":"vae","label":"VAE","kind":"select","options":vaes},
    {"key":"textEncoder","label":"텍스트 인코더","kind":"select","options":encoders},
    {"key":"textEncoderFlag","label":"인코더 슬롯","kind":"select","defaultValue":"--llm","options":choices(&["--llm","--clip_l","--t5xxl"])},
    {"key":"clipL","label":"CLIP-L","kind":"select","options":encoders},
    {"key":"t5xxl","label":"T5 XXL","kind":"select","options":encoders},
    {"key":"uncondModel","label":"Uncond","kind":"select","options":checkpoints},
    {"key":"referenceMode","label":"참조 방식","kind":"select","options":choices(&["init","ref"]),"defaultValue":"init"},
    {"key":"batchCount","label":"생성 수","kind":"number","min":1,"max":8,"step":1,"defaultValue":1},
    {"key":"sampler","label":"샘플러","kind":"select","options":choices(&["euler","euler_a","er_sde","dpm++2m","dpm++2m_sde","lcm","res_multistep","res_2s","heun","tcd","ddim_trailing"])},
    {"key":"scheduler","label":"스케줄러","kind":"select","options":choices(&["discrete","karras","sgm_uniform","simple","smoothstep","beta","flux","flux2","lcm","bong_tangent","ays"])},
    {"key":"sigmas","label":"Sigmas","kind":"text"},
    {"key":"guidance","label":"Guidance","kind":"number","min":0,"max":20,"step":0.5},
    {"key":"flowShift","label":"Flow shift","kind":"number","min":0,"max":20,"step":0.5},
    {"key":"cacheMode","label":"캐시","kind":"select","options":choices(&["none","spectrum","easycache","dbcache","taylorseer","ucache"])},
    {"key":"cacheOption","label":"캐시 옵션","kind":"text"},
    {"key":"attnType","label":"Attention","kind":"select","options":choices(&["auto","flash","sage","sage2","sage2++","int8","off"])},
    {"key":"offloadToCpu","label":"CPU 오프로드","kind":"boolean"},
    {"key":"vaeTiling","label":"VAE 타일링","kind":"boolean"},
    {"key":"loras","label":"LoRAs","kind":"loras","options":loras},
    {"key":"steps","label":"스텝","kind":"number","min":1,"max":100,"defaultValue":20},
    {"key":"cfg","label":"CFG","kind":"number","min":0.0,"max":20.0,"step":0.5,"defaultValue":4.5},
    {"key":"width","label":"너비","kind":"number","defaultValue":1024},
    {"key":"height","label":"높이","kind":"number","defaultValue":1024},
    {"key":"seed","label":"시드","kind":"number","defaultValue":-1},
    {"key":"negativePrompt","label":"네거티브 프롬프트","kind":"text"}
    ]);
    Ok(
        json!({"healthy":healthy,"doctor":checks,"settingsSchema":settings_schema,"actions":[
        {"id":"doctor","label":"환경 진단","description":"Check the GPU, H3 Studio, Tela, FFmpeg and SD.cpp"},
        {"id":"list_models","label":"모델 목록","description":"List checkpoints, VAEs and text encoders. Optional query, kind (h3|sdCpp|all) and limit (30)"},
        {"id":"list_loras","label":"LoRA 목록","description":"List LoRAs with their subfolders. Optional query, kind (h3|sdCpp|all) and limit (30)"},
        {"id":"warm_server","label":"SD 서버 준비","description":"Load the SD server with the given profile or the default model"},
        {"id":"list_samplers","label":"샘플러 목록","description":"List SD.cpp samplers and schedulers"},
        {"id":"list_profiles","label":"프로파일 목록","description":"List saved generation profiles and the default per generator"},
        {"id":"save_profile","label":"프로파일 저장","description":"Save a reusable profile from name, generatorId (h3-ref2va|sd-cpp), params, promptStyle, promptGuide and setDefault"},
        {"id":"delete_profile","label":"프로파일 삭제","description":"Delete a saved profile by name"}
        ],"generators":[
        {"modelId":"local-inference:h3-ref2va","generatorId":"h3-ref2va","pluginId":"local-inference","resourceGroup":manifest["resourceGroup"],"label":"H3 Ref2VA (로컬 영상)","mediaKind":"video","supportsReferences":true,"supportsMask":false,"available":h3_ok,"acceptedReferenceKinds":["image","video"],"paramsSchema":h3,"promptGuide":{"id":"h3-ref2va","revision":"h3-v1","summary":"Plan a continuous shot with timed action, camera movement and synchronized sound.","content":include_str!("h3-guide.txt")}},
        {"modelId":"local-inference:sd-cpp","generatorId":"sd-cpp","pluginId":"local-inference","resourceGroup":manifest["resourceGroup"],"label":"SD.cpp (로컬 이미지)","mediaKind":"image","supportsReferences":true,"supportsMask":true,"available":sd_ok,"acceptedReferenceKinds":["image","mask"],"maxReferences":8,"paramsSchema":sd}
        ]}),
    )
}
