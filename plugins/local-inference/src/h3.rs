use super::*;

pub fn translate(prompt: &str, tags: &[String]) -> String {
    if prompt.contains("<Picture") || prompt.contains("<Video") {
        return prompt.to_owned();
    }
    let mut chunks = prompt.split('@');
    let mut result = chunks.next().unwrap().to_string();
    for chunk in chunks {
        let end = chunk.bytes().take_while(u8::is_ascii_digit).count();
        if let Some(tag) = chunk[..end]
            .parse::<usize>()
            .ok()
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| tags.get(i))
        {
            result.push_str(tag);
            result.push_str(&chunk[end..]);
        } else {
            result.push('@');
            result.push_str(chunk)
        }
    }
    result
}
pub fn build(r: &Request, paths: &catalog::Paths, loras: &[Lora]) -> Result<Plan> {
    let exe = paths
        .h3
        .clone()
        .context("H3 Studio 실행 파일을 찾을 수 없습니다. Set h3StudioPath or H3_STUDIO_PATH.")?;
    let p = &r.params;
    let preset = field(p, "preset").unwrap_or("pika");
    let (steps, cfg) = match preset {
        "pika" => (6, 1.),
        "turbo4" => (4, 1.),
        "quality" => (32, 4.5),
        _ => bail!("Invalid H3 preset"),
    };
    let frames = integer(p, "frames", 73, 22, 175)?;
    let seed = integer(p, "seed", 0, 0, i64::MAX)?;
    let size = field(p, "size").unwrap_or("736x1312");
    let output = r.output_dir.join("h3_output.mp4");
    let preview = r.output_dir.join("previews");
    let mut args = vec!["ref2va".into()];
    let mut tags = vec![];
    let (mut pics, mut videos) = (0, 0);
    for item in &r.references {
        match item.media_kind.as_str() {
            "image" => {
                pics += 1;
                tags.push(format!("<Picture {pics}>"));
                arg(&mut args, "--ref-image", &item.path)
            }
            "video" => {
                videos += 1;
                tags.push(format!("<Video {videos}>"));
                arg(&mut args, "--ref-video", &item.path)
            }
            _ => bail!("H3 expects image or video references"),
        }
    }
    let prompt = translate(&r.prompt, &tags);
    // H3 treats @file as a prompt file. Keep unresolved mentions literal.
    arg(
        &mut args,
        "--prompt",
        if prompt.starts_with(['@', '-']) {
            format!(" {prompt}")
        } else {
            prompt
        },
    );
    arg(&mut args, "--preset", preset);
    arg(&mut args, "--frames", frames);
    arg(&mut args, "--size", size);
    arg(&mut args, "--seed", seed);
    let checkpoint = field(p, "checkpoint")
        .map(str::to_owned)
        .or_else(|| field(&r.config, "h3DefaultCheckpoint").map(str::to_owned))
        .or_else(|| catalog::default_h3_checkpoint(paths, &r.config));
    if let Some(value) = &checkpoint {
        arg(&mut args, "--checkpoint", value)
    }
    let baked_pika = checkpoint
        .as_deref()
        .is_some_and(catalog::is_pika_flex_baked);
    let skip_preset_lora = p["skipPresetLora"] == true || (preset == "pika" && baked_pika);
    if skip_preset_lora {
        arg(&mut args, "--lora", "none");
    }
    for l in loras {
        let mode = match l.mode.as_deref() {
            None | Some("auto" | "") => "",
            Some("fold") => ":fold",
            Some("branch") => ":branch",
            _ => bail!("Invalid LoRA mode"),
        };
        arg(
            &mut args,
            "--lora",
            format!("{}:{}{mode}", l.name, l.strength),
        );
    }
    if p["teacache"] == true {
        arg(&mut args, "--teacache", "on");
    }
    match field(p, "audio").unwrap_or("auto") {
        "auto" => {}
        "on" => arg(&mut args, "--audio", "generate"),
        "off" => arg(&mut args, "--audio", "none"),
        _ => bail!("Invalid audio selection"),
    }
    if let Some(root) = &paths.root {
        arg(&mut args, "--models-dir", root.display())
    }
    if let Some(dll) = field(&r.config, "h3DllPath") {
        arg(&mut args, "--dll", dll)
    }
    arg(&mut args, "--save-preview", preview.display());
    arg(&mut args, "-o", output.display());
    let dry = p["dryRun"] == true;
    if dry {
        args.extend(["--dry-run".into(), "--json".into()])
    }
    let cp_label = checkpoint
        .as_deref()
        .and_then(|c| Path::new(c).file_name())
        .map(|n| n.to_string_lossy().into_owned());
    let summary = match &cp_label {
        Some(name) if baked_pika => {
            format!("H3 {preset} · {name} (내장 LoRA) · {frames}f · {size}")
        }
        Some(name) => format!("H3 {preset} · {name} · {frames}f · {size}"),
        None => format!("H3 {preset} · {frames} frames · {size}"),
    };
    Ok(Plan {
        exe,
        args,
        output,
        preview: Some(preview),
        dry,
        recipe: json!({
 "mediaKind":"video","mimeType":"video/mp4","label":"H3 Ref2VA (로컬 영상)",
 "summary":summary,"method":"Local · H3 Ref2VA",
 "checkpoint":checkpoint,"seed":seed,"steps":steps,"cfg":cfg}),
    })
}
