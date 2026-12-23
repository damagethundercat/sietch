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
pub fn model_args(root: Option<&Path>, p: &V) -> Result<Vec<String>> {
    let checkpoint = field(p, "checkpoint").context("Select a checkpoint")?;
    let model = resolve(root, checkpoint);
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
    if let Some(vae) = field(p, "vae") {
        arg(&mut args, "--vae", resolve(root, vae).display())
    }
    if let Some(te) = field(p, "textEncoder") {
        let te_path = resolve(root, te);
        let flag = match field(p, "textEncoderFlag") {
            Some(f @ ("--clip_l" | "--t5xxl" | "--llm")) => f,
            Some(_) => bail!("Invalid textEncoderFlag"),
            None => "--llm",
        };
        arg(&mut args, flag, te_path.display())
    }
    for (key, flag) in [
        ("clipL", "--clip_l"),
        ("t5xxl", "--t5xxl"),
        ("uncondModel", "--uncond-diffusion-model"),
    ] {
        if let Some(value) = field(p, key) {
            ensure!(
                !args.iter().any(|s| s == flag),
                "Duplicate encoder slot {flag}"
            );
            arg(&mut args, flag, resolve(root, value).display());
        }
    }
    for (key, flag) in [
        ("offloadToCpu", "--offload-to-cpu"),
        ("vaeTiling", "--vae-tiling"),
    ] {
        if p[key] == true {
            args.push(flag.into());
        }
    }
    if let Some(attn) = field(p, "attnType").filter(|s| *s != "auto") {
        arg(&mut args, "--attn-type", attn);
    }
    Ok(args)
}
pub fn lora_path(dir: &Path, l: &Lora) -> Result<PathBuf> {
    let path = Path::new(&l.name);
    let relative = path
        .strip_prefix(dir)
        .or_else(|_| path.strip_prefix("loras"))
        .unwrap_or(path);
    ensure!(
        !relative.as_os_str().is_empty()
            && !relative.components().any(|c| !matches!(
                c,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )),
        "LoRA must be under loras/"
    );
    Ok(relative.to_owned())
}
pub fn build(r: &Request, paths: &catalog::Paths, loras: &[Lora]) -> Result<Plan> {
    let exe = paths
        .server
        .as_ref()
        .or(paths.sd.as_ref())
        .cloned()
        .context("SD.cpp 실행 파일이 없습니다. Set sdServerPath or sdCliPath.")?;
    let root = paths.root.as_deref();
    let p = &r.params;
    let checkpoint =
        field(p, "checkpoint").context("체크포인트를 선택하세요. Select a checkpoint.")?;
    let mut args = model_args(root, p)?;
    for (key, flag, omit) in [
        ("sampler", "--sampling-method", ""),
        ("scheduler", "--scheduler", ""),
        ("sigmas", "--sigmas", ""),
        ("cacheMode", "--cache-mode", "none"),
        ("cacheOption", "--cache-option", ""),
    ] {
        if let Some(value) = field(p, key).filter(|v| *v != omit) {
            arg(&mut args, flag, value);
        }
    }
    for (key, flag) in [("guidance", "--guidance"), ("flowShift", "--flow-shift")] {
        if !p[key].is_null() {
            let value = p[key]
                .as_f64()
                .filter(|v| (0.0..=20.0).contains(v))
                .with_context(|| format!("Invalid {key}"))?;
            arg(&mut args, flag, value);
        }
    }
    let mut prompt = r.prompt.clone();
    if paths.server.is_none() && !loras.is_empty() {
        let dir = root.context("Set modelsRoot for LoRAs")?.join("loras");
        arg(&mut args, "--lora-model-dir", dir.display());
        for l in loras {
            let relative = lora_path(&dir, l)?;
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
    match field(p, "referenceMode").unwrap_or("init") {
        "ref" => {
            ensure!(r.references.len() <= 8, "At most eight references");
            for image in &r.references {
                ensure!(
                    image.media_kind == "image",
                    "Reference mode accepts only images"
                );
                arg(&mut args, "-r", &image.path);
            }
        }
        "init" => {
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
        }
        _ => bail!("Invalid referenceMode"),
    }
    let (w, h) = dimensions(r)?;
    let steps = integer(p, "steps", 20, 1, 100)?;
    let cfg = p["cfg"].as_f64().unwrap_or(4.5);
    ensure!((0.0..=20.0).contains(&cfg), "Invalid cfg");
    let mut seed = integer(p, "seed", -1, -1, i64::MAX)?;
    if seed == -1 {
        use std::hash::{BuildHasher, RandomState};
        seed = (RandomState::new().hash_one(&r.job_id) & 0x7fffffff) as i64;
    }
    let count = integer(p, "batchCount", 1, 1, 8)?;
    let output = r.output_dir.join(if count == 1 {
        "sd_output.png"
    } else {
        "sd_output_%03d.png"
    });
    arg(&mut args, "-b", count);
    let preview = r.output_dir.join("previews");
    arg(&mut args, "--preview", "proj");
    arg(
        &mut args,
        "--preview-path",
        preview.join("preview_step%03d.png").display(),
    );
    arg(&mut args, "--preview-interval", 2);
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
        preview: Some(preview),
        dry: false,
        recipe: json!({
            "mediaKind":"image","mimeType":"image/png","label":"SD.cpp (로컬 이미지)",
            "summary":format!("SD.cpp · {w}×{h} · {steps} steps"),"method":"Local · SD.cpp",
            "metadata":{
                "panelId":"studio","pluginId":"local-inference","profile":p["profile"],
                "negativePrompt":p["negativePrompt"],"genWidth":w,"genHeight":h,
                "sampler":p["sampler"],"scheduler":p["scheduler"],
                "backend":if paths.server.is_some(){"sd-server"}else{"sd-cli"}
            },
            "checkpoint":checkpoint,"seed":seed,"steps":steps,"cfg":cfg
        }),
    })
}

pub fn batch_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("sd_output_") && name.ends_with(".png") && entry.file_type()?.is_file()
        {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(files)
}
