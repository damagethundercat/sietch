use super::*;

fn dimensions(r: &Request) -> Result<(i64, i64)> {
    let p = &r.params;
    let edge: f64 = match r.image_size.as_deref() {
        Some("2K") => 2048.,
        Some("4K") => 4096.,
        _ => 1024.,
    };
    let (a, b) = r
        .aspect_ratio
        .as_deref()
        .and_then(|s| s.split_once(':'))
        .and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)))
        .filter(|(a, b)| *a > 0 && *b > 0)
        .unwrap_or((1, 1));
    let scale = |n: u32| ((edge * n as f64 / a.max(b) as f64 / 64.).round() as i64).max(1) * 64;
    let w = integer(p, "width", 1024, 1, 16384)?;
    let h = integer(p, "height", 1024, 1, 16384)?;
    Ok(if (w, h) == (1024, 1024) {
        (scale(a), scale(b))
    } else {
        (w, h)
    })
}
fn resolve(root: Option<&Path>, value: &str) -> PathBuf {
    let path = PathBuf::from(value);
    if path.is_absolute() {
        return path;
    }
    root.map_or_else(|| path.clone(), |root| root.join(&path))
}
fn auto_pair(root: Option<&Path>, dirs: &[&str], needles: &[&str]) -> Option<PathBuf> {
    let items = catalog::scan(root, dirs);
    for needle in needles {
        let n = needle.to_ascii_lowercase();
        if let Some(hit) = items.iter().find(|v| {
            v["label"]
                .as_str()
                .is_some_and(|l| l.to_ascii_lowercase().contains(&n))
        }) {
            if let Some(path) = hit["value"].as_str() {
                return Some(PathBuf::from(path));
            }
        }
    }
    None
}

pub fn build(r: &Request, paths: &catalog::Paths, loras: &[Lora]) -> Result<Plan> {
    let exe=paths.sd.clone().context("sd-cli 실행 파일이 없습니다. Install stable-diffusion.cpp and set sdCliPath or SD_CLI_PATH.")?;
    let root = paths.root.as_deref();
    let p = &r.params;
    let checkpoint =
        field(p, "checkpoint").context("체크포인트를 선택하세요. Select a checkpoint.")?;
    let model = resolve(root, checkpoint);
    let model_low = model.to_string_lossy().to_ascii_lowercase();
    let diffusion = model
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("gguf"))
        || model.components().any(|c| {
            matches!(
                c.as_os_str()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .as_str(),
                "diffusion_models" | "unet"
            )
        });
    let mut args = vec![];
    arg(
        &mut args,
        if diffusion { "--diffusion-model" } else { "-m" },
        model.display(),
    );
    let auto_vae = if field(p, "vae").is_none() && diffusion {
        if model_low.contains("qwen_image_2.1") || model_low.contains("qwen-image-2.1") {
            auto_pair(root, &["vae"], &["qwen_image_2.1_vae", "qwen_image_vae"])
        } else if model_low.contains("qwen") {
            auto_pair(root, &["vae"], &["qwen_image_vae", "qwen_image_2.1_vae"])
        } else if model_low.contains("flux2") {
            auto_pair(root, &["vae"], &["flux2-vae", "flux_vae"])
        } else if model_low.contains("flux") {
            auto_pair(root, &["vae"], &["flux_vae", "flux2-vae"])
        } else if model_low.contains("anima") {
            auto_pair(root, &["vae"], &["qwen_image_vae", "sdxlvae"])
        } else {
            None
        }
    } else {
        None
    };
    if let Some(vae) = field(p, "vae").map(|v| resolve(root, v)).or(auto_vae) {
        arg(&mut args, "--vae", vae.display())
    }
    let auto_te = if field(p, "textEncoder").is_none() && diffusion {
        if model_low.contains("qwen_image") || model_low.contains("qwen-image") {
            auto_pair(
                root,
                &["clip", "text_encoders"],
                &["qwen_2.5_vl_7b", "qwen2.5-vl-7b"],
            )
        } else if model_low.contains("anima") {
            auto_pair(root, &["text_encoders", "clip"], &["qwen_3_06b", "qwen3"])
        } else if model_low.contains("flux") {
            auto_pair(root, &["clip", "text_encoders"], &["clip_l"])
        } else {
            None
        }
    } else {
        None
    };
    if let Some(te_path) = field(p, "textEncoder")
        .map(|v| resolve(root, v))
        .or(auto_te)
    {
        let name = te_path.to_string_lossy().to_lowercase();
        let flag = if name.contains("t5") {
            "--t5xxl"
        } else if ["llm", "qwen", "gemma", "mistral", "llama"]
            .iter()
            .any(|k| name.contains(k))
        {
            "--llm"
        } else {
            "--clip_l"
        };
        arg(&mut args, flag, te_path.display())
    }
    let mut prompt = r.prompt.clone();
    if !loras.is_empty() {
        let dir = root.context("Set modelsRoot for LoRAs")?.join("loras");
        arg(&mut args, "--lora-model-dir", dir.display());
        for l in loras {
            let path = Path::new(&l.name);
            let relative = path
                .strip_prefix(&dir)
                .or_else(|_| path.strip_prefix("loras"))
                .unwrap_or(path);
            ensure!(
                !relative.is_absolute()
                    && !relative
                        .components()
                        .any(|c| c == std::path::Component::ParentDir),
                "LoRA must be under loras/"
            );
            let mut stem = relative.to_path_buf();
            if stem.extension().is_some_and(|ext| {
                ["safetensors", "gguf", "ckpt", "pt"]
                    .iter()
                    .any(|s| ext.eq_ignore_ascii_case(s))
            }) {
                stem.set_extension("");
            }
            prompt.push_str(&format!(
                " <lora:{}:{}>",
                stem.to_string_lossy().replace('\\', "/"),
                l.strength
            ))
        }
    }
    let image = r.references.iter().find(|x| x.media_kind == "image");
    let mask = r.references.iter().find(|x| x.media_kind == "mask");
    ensure!(
        r.references.len() == usize::from(image.is_some()) + usize::from(mask.is_some()),
        "SD.cpp accepts one image and one mask"
    );
    if let Some(i) = image {
        arg(&mut args, "-i", &i.path)
    }
    if let Some(m) = mask {
        let i = image.context("A mask needs an input image")?;
        ensure!(
            m.mask_for_id.is_none() || m.mask_for_id == i.id,
            "Mask does not match input image"
        );
        arg(&mut args, "--mask", &m.path)
    }
    let (w, h) = dimensions(r)?;
    let steps = integer(p, "steps", 20, 1, 100)?;
    let cfg = p["cfg"].as_f64().unwrap_or(4.5);
    ensure!((1.0..=20.0).contains(&cfg), "Invalid cfg");
    let mut seed = integer(p, "seed", -1, -1, i64::MAX)?;
    if seed == -1 {
        use std::hash::{BuildHasher, RandomState};
        seed = (RandomState::new().hash_one(&r.job_id) & 0x7fffffff) as i64;
    }
    let output = r.output_dir.join("sd_output.png");
    arg(&mut args, "-p", prompt);
    if let Some(neg) = field(p, "negativePrompt") {
        arg(&mut args, "-n", neg)
    }
    arg(&mut args, "-W", w);
    arg(&mut args, "-H", h);
    arg(&mut args, "--steps", steps);
    arg(&mut args, "--cfg-scale", cfg);
    arg(&mut args, "-s", seed);
    arg(&mut args, "-o", output.display());
    Ok(Plan {
        exe,
        args,
        output,
        preview: None,
        dry: false,
        recipe: json!({
 "mediaKind":"image","mimeType":"image/png","label":"SD.cpp (로컬 이미지)",
 "summary":format!("SD.cpp · {w}×{h} · {steps} steps"),"method":"Local · SD.cpp",
 "checkpoint":checkpoint,"seed":seed,"steps":steps,"cfg":cfg}),
    })
}
