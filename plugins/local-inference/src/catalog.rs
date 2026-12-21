use super::*;
use std::env;

pub struct Paths {
    pub h3: Option<PathBuf>,
    pub sd: Option<PathBuf>,
    pub root: Option<PathBuf>,
}
fn binary(
    config: &V,
    key: &str,
    var: &str,
    names: &[&str],
    fallback: Vec<PathBuf>,
) -> Option<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    field(config, key)
        .map(PathBuf::from)
        .into_iter()
        .chain(env::var_os(var).map(PathBuf::from))
        .chain(env::split_paths(&path).flat_map(|dir| {
            names
                .iter()
                .map(move |name| dir.join(format!("{name}{}", env::consts::EXE_SUFFIX)))
        }))
        .chain(fallback)
        .find(|p| p.is_file())
}
impl Paths {
    pub fn new(config: &V) -> Self {
        let h3 = if cfg!(windows) {
            PathBuf::from(r"D:\Projects\AI\h3-studio\target\release\h3-studio.exe")
        } else {
            PathBuf::from(env::var_os("HOME").unwrap_or_default())
                .join("Projects/AI/h3-studio/target/release/h3-studio")
        };
        let root = field(config, "modelsRoot")
            .map(PathBuf::from)
            .into_iter()
            .chain(
                ["SIETCH_MODELS_DIR", "COMFYUI_MODELS"]
                    .into_iter()
                    .filter_map(env::var_os)
                    .map(PathBuf::from),
            )
            .chain(
                [
                    r"D:\Projects\AI\ComfyUI-Easy-Install\ComfyUI-Easy-Install\ComfyUI\models",
                    r"D:\Projects\AI\ComfyUI\models",
                ]
                .map(PathBuf::from),
            )
            .find(|p| p.is_dir());
        Self {
            root,
            h3: binary(
                config,
                "h3StudioPath",
                "H3_STUDIO_PATH",
                &["h3-studio"],
                vec![h3],
            ),
            sd: binary(
                config,
                "sdCliPath",
                "SD_CLI_PATH",
                &["sd-cli", "sd"],
                vec![
                    r"D:\Projects\AI\tools\sd-cpp\sd-cli.exe".into(),
                    r"D:\Projects\AI\bin\sd-cli.exe".into(),
                ],
            ),
        }
    }
}
fn walk(root: &Path, dir: &Path, out: &mut Vec<V>) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(ty) = e.file_type() else { continue };
        let path = e.path();
        if ty.is_dir() {
            walk(root, &path, out)
        } else if ty.is_file()
            && path.extension().is_some_and(|ext| {
                ["gguf", "safetensors", "ckpt"]
                    .iter()
                    .any(|s| ext.eq_ignore_ascii_case(s))
            })
        {
            let label = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.push(json!({"label":label,"value":path,"hint":label.rsplit_once('/').unwrap().0}))
        }
    }
}
pub fn scan(root: Option<&Path>, dirs: &[&str]) -> Vec<V> {
    let mut out = vec![];
    if let Some(root) = root {
        for dir in dirs {
            walk(root, &root.join(dir), &mut out)
        }
    }
    out.sort_by(|a, b| a["label"].as_str().cmp(&b["label"].as_str()));
    out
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
fn options(models: &V, key: &str) -> Vec<V> {
    models[key].as_array().into_iter().flatten().filter_map(|m|{
 let path=Path::new(m["path"].as_str()?);
 Some(json!({"label":m["file_name"],"value":path,"hint":path.parent()?.file_name()?.to_string_lossy()}))
 }).collect()
}
fn choices(names: &[&str]) -> Vec<V> {
    names.iter().map(|s| json!({"value":s,"label":s})).collect()
}
fn check(name: &str, ok: bool, detail: impl ToString) -> V {
    json!({"name":name,"ok":ok,"detail":detail.to_string()})
}
pub fn query(config: &V, action: &str) -> Result<V> {
    ensure!(
        matches!(action, "describe" | "doctor" | "list_models" | "list_loras"),
        "Unknown action"
    );
    let paths = Paths::new(config);
    let root = paths.root.as_deref();
    let (doctor, models) = thread::scope(|scope| {
        let diagnostic = scope.spawn(|| {
            if matches!(action, "describe" | "doctor") {
                h3_json(&paths, config, "doctor").unwrap_or_else(|e| json!({"error":e.to_string()}))
            } else {
                V::Null
            }
        });
        let models = if action != "doctor" {
            h3_json(&paths, config, "models").unwrap_or_else(|e| {
                eprintln!("H3 models: {e}");
                V::Null
            })
        } else {
            V::Null
        };
        (diagnostic.join().unwrap(), models)
    });
    let checkpoints = scan(root, &["checkpoints", "diffusion_models", "unet"]);
    let sd_ok = paths.sd.is_some() && !checkpoints.is_empty();
    let h3_ok = doctor["ok"] == true;
    let healthy = h3_ok || sd_ok;
    let h3_dll = field(&doctor["dll"], "path")
        .map(PathBuf::from)
        .or_else(|| field(config, "h3DllPath").map(PathBuf::from));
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
        check("H3 Studio", h3_ok, h3_detail),
        check(
            "SD.cpp",
            sd_ok,
            paths
                .sd
                .as_ref()
                .map(|p| format!("{} · 체크포인트 {}개", p.display(), checkpoints.len()))
                .unwrap_or_else(|| "sd-cli 미설치 (경로 지정 또는 설치 필요)".into())
        ),
        check(
            "Models",
            root.is_some(),
            root.map(|p| p.display().to_string())
                .unwrap_or_else(|| "로컬 모델 폴더를 지정해 주세요".into())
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
    let encoders = scan(root, &["clip", "text_encoders"]);
    if action == "list_models" {
        return Ok(
            json!({"h3":{"checkpoints":dits,"textEncoders":options(&models,"text_encoders"),"videoVaes":options(&models,"video_vaes"),"audioVaes":options(&models,"audio_vaes"),"imageVaes":options(&models,"image_vaes")},"sdCpp":{"checkpoints":checkpoints,"vaes":vaes,"textEncoders":encoders}}),
        );
    }
    let loras = scan(root, &["loras"]);
    let h3_loras = options(&models, "loras");
    if action == "list_loras" {
        return Ok(json!({"h3":h3_loras,"sdCpp":loras}));
    }
    let manifest: V = serde_json::from_str(include_str!("../sietch-plugin.json"))?;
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
    let h3 = json!([
    {"key":"preset","label":"프리셋","kind":"select","defaultValue":"pika","options":choices(&["pika","turbo4","quality"])},
    {"key":"checkpoint","label":"H3 DiT","kind":"select","options":dits},
    {"key":"loras","label":"LoRAs","kind":"loras","options":h3_loras},
    {"key":"frames","label":"프레임","kind":"number","defaultValue":73,"min":22,"max":175},
    {"key":"size","label":"크기","kind":"select","defaultValue":"736x1312","options":choices(&["736x1312","1312x736","960x960","0x0"])},
    {"key":"seed","label":"시드","kind":"number","defaultValue":0,"min":0},
    {"key":"audio","label":"오디오","kind":"select","defaultValue":"auto","options":choices(&["auto","on","off"])},
    {"key":"dryRun","label":"설정 검증만","kind":"boolean","defaultValue":false}
    ]);
    let sd = json!([
    {"key":"checkpoint","label":"체크포인트","kind":"select","required":true,"options":checkpoints},
    {"key":"vae","label":"VAE","kind":"select","options":vaes},
    {"key":"textEncoder","label":"텍스트 인코더","kind":"select","options":encoders},
    {"key":"loras","label":"LoRAs","kind":"loras","options":loras},
    {"key":"steps","label":"스텝","kind":"number","min":1,"max":100,"defaultValue":20},
    {"key":"cfg","label":"CFG","kind":"number","min":1.0,"max":20.0,"step":0.5,"defaultValue":4.5},
    {"key":"width","label":"너비","kind":"number","defaultValue":1024},
    {"key":"height","label":"높이","kind":"number","defaultValue":1024},
    {"key":"seed","label":"시드","kind":"number","defaultValue":-1},
    {"key":"negativePrompt","label":"네거티브 프롬프트","kind":"text"}
    ]);
    Ok(
        json!({"healthy":healthy,"doctor":checks,"settingsSchema":settings_schema,"actions":[
        {"id":"doctor","label":"환경 진단","description":"GPU, H3 Studio, Tela, FFmpeg 및 SD.cpp 진단"},
        {"id":"list_models","label":"모델 목록","description":"체크포인트, VAE 및 텍스트 인코더 조회"},
        {"id":"list_loras","label":"LoRA 목록","description":"하위 폴더별 LoRA 조회"}
        ],"generators":[
        {"modelId":"local-inference:h3-ref2va","generatorId":"h3-ref2va","pluginId":"local-inference","label":"H3 Ref2VA (로컬 영상)","mediaKind":"video","supportsReferences":true,"supportsMask":false,"paramsSchema":h3},
        {"modelId":"local-inference:sd-cpp","generatorId":"sd-cpp","pluginId":"local-inference","label":"SD.cpp (로컬 이미지)","mediaKind":"image","supportsReferences":true,"supportsMask":true,"paramsSchema":sd}
        ]}),
    )
}
