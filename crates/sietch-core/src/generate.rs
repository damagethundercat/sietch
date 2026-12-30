use crate::{bridge::Backend, *};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::multipart::{Form, Part};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Component, Path, PathBuf},
    time::Duration,
};

fn unlinked(path: &Path) -> Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(!meta.is_symlink(), "Linked job path");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "Reparse point in job path"
        );
    }
    Ok(meta)
}

fn check_job_dir(dir: &Path) -> Result<()> {
    ensure!(dir.is_absolute(), "Expected absolute job path");
    let mut path = PathBuf::new();
    for component in dir.components() {
        path.push(component);
        if matches!(component, Component::Prefix(_)) {
            continue;
        }
        ensure!(
            component != Component::ParentDir && unlinked(&path)?.is_dir(),
            "Unsafe job directory"
        );
    }
    Ok(())
}

pub(crate) fn allocate_plugin_job(scratch: &Path) -> Result<(PathBuf, PathBuf)> {
    check_job_dir(scratch)?;
    let jobs = scratch.join(".plugin-jobs");
    match fs::create_dir(&jobs) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        result => result?,
    }
    check_job_dir(&jobs)?;
    // A caller's correlation ID may be reused. Never open an existing execution.
    let dir = jobs.join(store::id());
    fs::create_dir(&dir)?;
    check_job_dir(&dir)?;
    Ok((jobs, dir))
}

// Import already succeeded. Cleanup is best effort and must stay in this job.
pub(crate) fn cleanup_plugin_job(jobs: &Path, dir: &Path, outputs: &[PathBuf]) {
    if dir.parent() != Some(jobs) || check_job_dir(dir).is_err() {
        return;
    }
    let Ok(root) = dir.canonicalize() else { return };
    for saved in outputs {
        if saved.starts_with(dir)
            && saved != dir
            && saved.parent().is_some_and(|p| check_job_dir(p).is_ok())
            && unlinked(saved).is_ok_and(|m| m.is_file())
            && saved.canonicalize().is_ok_and(|p| {
                p.starts_with(&root)
                    && p.file_name()
                        .is_some_and(|n| !n.eq_ignore_ascii_case("run.log"))
            })
        {
            let _ = fs::remove_file(saved);
        }
    }
    let previews = root.join("previews");
    if check_job_dir(&previews).is_ok()
        && previews.canonicalize().is_ok_and(|path| path == previews)
    {
        let _ = fs::remove_dir_all(previews);
    }
    let _ = fs::remove_dir(root);
}

pub const GEMINI: &str = "gemini-nano-banana-3";
pub(crate) const CLOUD_MODELS: [&str; 3] =
    [GEMINI, "gpt-image-2.6-flare", "gpt-image-2.6-sunburst"];

impl Backend {
    pub(crate) fn cloud_models(&self, space: &str) -> Vec<&'static str> {
        self.cloud_models_for_policy(store::local_only(space))
    }
    pub(crate) fn cloud_models_for_policy(&self, local_only: Option<bool>) -> Vec<&'static str> {
        if self.plugins.cloud_image_enabled() || local_only != Some(false) {
            return Vec::new();
        }
        let google = self.settings.key(true).ok().flatten().is_some();
        let openai = self.settings.key(false).ok().flatten().is_some();
        CLOUD_MODELS
            .into_iter()
            .filter(|&id| if id == GEMINI { google } else { openai })
            .collect()
    }
}

fn local_reference(space: &str, rel: &str) -> Result<(String, &'static str, Vec<u8>)> {
    use image::ImageFormat;
    use std::io::Read;
    const LIMIT: u64 = 16 * 1024 * 1024;
    let root = Path::new(space);
    let path = store::contained_file(root, &root.join(rel))?;
    let mut data = Vec::new();
    fs::File::open(&path)?
        .take(LIMIT + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= LIMIT, "Reference exceeds 16 MiB");
    let format = image::guess_format(&data)?;
    ensure!(
        matches!(
            format,
            ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Gif
        ),
        "Unsupported reference image"
    );
    image::ImageReader::with_format(std::io::Cursor::new(&data), format).into_dimensions()?;
    Ok((path, format.to_mime_type(), data))
}

fn size(r: &str, s: &str) -> Result<String> {
    if r == "auto" {
        return Ok("auto".into());
    }
    let (a, b) = r.split_once(':').context("Invalid aspect ratio")?;
    let (a, b) = (a.parse::<u32>()? as f64, b.parse::<u32>()? as f64);
    ensure!(a > 0. && b > 0., "Invalid ratio");
    let scale = match s {
        "4K" => 4096.,
        "2K" => 2048.,
        _ => 1024.,
    } / a.max(b);
    let px = |n: f64| ((n * scale / 16.).round().max(1.) as u32) * 16;
    Ok(format!("{}x{}", px(a), px(b)))
}
pub(crate) fn method(model: Option<&str>) -> String {
    let name = match model.unwrap_or(GEMINI) {
        GEMINI => "Nano Banana 3",
        "gpt-image-2.6-flare" => "GPT Image 2.6 Flare",
        "gpt-image-2.6-sunburst" => "GPT Image 2.6 Sunburst",
        other => other,
    };
    format!("API · {name}")
}
/// The generator's label, or its plugin id when the manifest leaves that blank.
fn plugin_method(label: String, plugin: &str) -> String {
    if label.trim().is_empty() {
        plugin.into()
    } else {
        label
    }
}
impl Backend {
    pub(crate) fn cloud_alias(&self, model: Option<&str>) -> Option<String> {
        let id = model.unwrap_or(GEMINI);
        (CLOUD_MODELS.contains(&id) && self.plugins.cloud_image_enabled())
            .then(|| format!("cloud-image:{id}"))
    }

    pub(crate) fn generation_method(&self, model: Option<&str>) -> String {
        self.cloud_alias(model)
            .as_deref()
            .or(model)
            .and_then(|m| self.plugins.find_generator(m))
            .map(|(plugin, _, spec)| plugin_method(spec.label, &plugin))
            .unwrap_or_else(|| method(model))
    }
    async fn generate_plugin(
        &self,
        d: &str,
        g: Generate,
        agent: bool,
        run_id: Option<String>,
        pending_id: Option<String>,
        blind: bool,
    ) -> Result<CanvasArtifact> {
        let model = g.model_id.context("Missing model")?;
        let (plugin, generator, spec) = self
            .plugins
            .find_generator(&model)
            .context("Unknown or inactive plugin generator")?;
        let board = self.store.board(d)?;
        ensure!(
            !(spec.cloud && board.local_only),
            "Cloud models are unavailable in local-only Spaces."
        );
        let parents = g.parent_ids.unwrap_or_default();
        let files = g.ref_files.unwrap_or_default();
        let count = parents.len() + files.len();
        ensure!(
            spec.supports_references || count == 0,
            "Generator does not accept reference inputs"
        );
        if let Some(max) = spec.max_references {
            ensure!(count <= max as usize, "Too many references for generator");
        }
        let mut references = Vec::new();
        for id in &parents {
            let a = board
                .artifacts
                .iter()
                .find(|a| a.id == *id)
                .context("Unknown reference")?;
            let kind = match a.media_kind {
                MediaKind::Image => "image",
                MediaKind::Video => "video",
                MediaKind::Audio => "audio",
                MediaKind::Mask => "mask",
            };
            let accepted = if spec.accepted_reference_kinds.is_empty() {
                a.media_kind != MediaKind::Mask || spec.supports_mask
            } else {
                spec.accepted_reference_kinds.iter().any(|k| k == kind)
            };
            ensure!(accepted, "Generator does not accept reference kind: {kind}");
            references.push(json!({"id":a.id,"path":a.file_path,"mimeType":a.mime_type,"mediaKind":a.media_kind,"maskForId":a.mask_for_id}));
        }
        for file in files {
            ensure!(
                spec.accepted_reference_kinds.is_empty()
                    || spec.accepted_reference_kinds.iter().any(|k| k == "image"),
                "Generator does not accept reference kind: image"
            );
            let (path, mime, _) = local_reference(&board.space_dir, &file)?;
            references
                .push(json!({"id":store::id(),"path":path,"mimeType":mime,"mediaKind":"image"}));
        }
        let job_id = g.job_id.unwrap_or_else(store::id);
        ensure!(
            !job_id.is_empty()
                && job_id.len() <= 128
                && job_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
            "Invalid job id"
        );
        let fallback_method = plugin_method(spec.label, &plugin);
        let (jobs_root, output_dir) = allocate_plugin_job(Path::new(&board.scratch_dir))?;
        let req = plugins::PluginGenerateRequest {
            job_id: job_id.clone(),
            prompt: g.prompt.clone(),
            references,
            aspect_ratio: g.aspect_ratio.clone(),
            image_size: g.image_size.clone(),
            params: g.params.clone().unwrap_or_else(|| json!({})),
            output_dir: output_dir.clone(),
        };
        let ctx = plugins::ProgressContext {
            space_dir: board.space_dir,
            run_id: run_id.clone(),
            pending_id,
        };
        let out = self.plugins.generate(&plugin, &generator, req, ctx).await?;
        let summary = out.summary.or(g.summary);
        let paths = std::iter::once(out.path)
            .chain(out.extra_paths.into_iter().map(PathBuf::from))
            .map(|path| output_dir.join(path))
            .collect::<Vec<_>>();
        let mut import = Import {
            x: g.target_x,
            y: g.target_y,
            parent_ids: Some(parents),
            media_kind: out.media_kind,
            label: out
                .label
                .or_else(|| bridge::label_from_summary(summary.as_deref())),
            recipe: Some(ArtifactRecipe {
                provider: Some(format!("plugin:{plugin}")),
                plugin_id: Some(plugin),
                job_id: Some(job_id),
                model: out.model.or(Some(model.clone())),
                checkpoint: out.checkpoint,
                loras: out.loras,
                seed: out.seed,
                steps: out.steps,
                cfg: out.cfg,
                params: out.params.or(g.params),
                metadata: out.metadata,
                method: out
                    .method
                    .filter(|m| !m.trim().is_empty())
                    .or(Some(fallback_method)),
                summary,
                prompt: Some(g.prompt),
                aspect_ratio: g.aspect_ratio,
                image_size: g.image_size,
                command: out.command,
                run_id: run_id.clone(),
                stage: g.stage,
                created_by: if agent { "agent" } else { "user" }.into(),
            }),
            ..Default::default()
        };
        let mut primary = None;
        for (index, path) in paths.iter().enumerate() {
            if paths.len() > 1 {
                let metadata = import
                    .recipe
                    .as_mut()
                    .unwrap()
                    .metadata
                    .get_or_insert_with(|| json!({}));
                if let Some(fields) = metadata.as_object_mut() {
                    fields.insert("batchIndex".into(), json!(index));
                    fields.insert("batchCount".into(), json!(paths.len()));
                }
            }
            let art = self.store.file(d, path, import.clone())?;
            if !blind {
                self.plugins.after_generate(d, &art, &model)
            }
            import.x = Some(art.x + art.w + 24.);
            import.y = Some(art.y);
            if index == 0 {
                primary = Some(art);
            } else if let Some(id) = &run_id {
                self.emit_event(AgentEvent::ArtifactCommitted {
                    run_id: id.clone(),
                    pending_id: None,
                    artifact: art,
                });
            }
        }
        self.plugins.record_usage(d, &model);
        cleanup_plugin_job(&jobs_root, &output_dir, &paths);
        primary.context("Missing primary output")
    }

    pub async fn generate(&self, d: &str, g: Generate, agent: bool) -> Result<CanvasArtifact> {
        self.generate_with_run(d, g, agent, None, None, false).await
    }
    pub(crate) async fn generate_with_run(
        &self,
        d: &str,
        g: Generate,
        agent: bool,
        run_id: Option<String>,
        pending_id: Option<String>,
        blind: bool,
    ) -> Result<CanvasArtifact> {
        let mut g = g;
        if let Some(alias) = self.cloud_alias(g.model_id.as_deref()) {
            g.model_id = Some(alias);
        }
        if g.model_id.as_deref().is_some_and(|s| s.contains(':')) {
            return self
                .generate_plugin(d, g, agent, run_id, pending_id, blind)
                .await;
        }
        let board = self.store.board(d)?;
        ensure!(
            !board.local_only,
            "Cloud models are unavailable in local-only Spaces."
        );
        let method = method(g.model_id.as_deref());
        let model = g.model_id.unwrap_or_else(|| GEMINI.into());
        let google = model == GEMINI;
        ensure!(CLOUD_MODELS.contains(&model.as_str()), "Unknown model");
        let key = self
            .settings
            .key(google)?
            .context("Configure provider API key")?;
        let ratio = g.aspect_ratio.unwrap_or_else(|| "auto".into());
        let res = g.image_size.unwrap_or_else(|| "1K".into());
        ensure!(
            matches!(res.as_str(), "1K" | "2K" | "4K"),
            "Invalid imageSize"
        );
        let dims = size(&ratio, &res)?;
        let parents = g.parent_ids.unwrap_or_default();
        let mut refs = vec![];
        for id in &parents {
            let a = board
                .artifacts
                .iter()
                .find(|a| a.id == *id)
                .context("Unknown reference")?;
            ensure!(
                !matches!(a.media_kind, MediaKind::Video | MediaKind::Audio),
                "Image references required"
            );
            refs.push((
                a.filename.clone(),
                a.mime_type.clone(),
                fs::read(&a.file_path)?,
            ))
        }
        for file in g.ref_files.unwrap_or_default() {
            let (path, mime, data) = local_reference(&board.space_dir, &file)?;
            let name = Path::new(&path)
                .file_name()
                .context("Missing filename")?
                .to_string_lossy()
                .into_owned();
            refs.push((name, mime.into(), data));
        }
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(300))
            .build()?;
        let request = if google {
            let mut parts = vec![];
            for (i, (_, mime, data)) in refs.iter().enumerate() {
                parts.push(json!({"text":format!("[Reference Image {} (@{})]",i+1,i+1)}));
                parts.push(json!({"inlineData":{"mimeType":mime,"data":STANDARD.encode(data)}}))
            }
            parts.push(json!({"text":g.prompt}));
            let mut config = json!({"imageSize":res});
            if ratio != "auto" {
                config["aspectRatio"] = json!(ratio)
            }
            client.post(format!("https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent")).header("x-goog-api-key",&key).json(&json!({"contents":[{"role":"user","parts":parts}],"generationConfig":{"responseModalities":["TEXT","IMAGE"],"imageConfig":config}}))
        } else if refs.is_empty() {
            client
                .post("https://api.openai.com/v1/images/generations")
                .bearer_auth(&key)
                .json(&json!({"model":model,"prompt":g.prompt,"size":dims}))
        } else {
            let mut form = Form::new().text("model", model.clone()).text("size", dims);
            let mut prompt = String::new();
            for (i, (name, mime, data)) in refs.into_iter().enumerate() {
                prompt.push_str(&format!("@{} = input image {}\n", i + 1, i + 1));
                form = form.part(
                    "image[]",
                    Part::bytes(data).file_name(name).mime_str(&mime)?,
                )
            }
            prompt.push_str(&g.prompt);
            client
                .post("https://api.openai.com/v1/images/edits")
                .bearer_auth(&key)
                .multipart(form.text("prompt", prompt))
        };
        let response = request.send().await?;
        if !response.status().is_success() {
            bail!("{} returned {}", model, response.status())
        }
        let body: Value = response.json().await?;
        let encoded = if google {
            body.pointer("/candidates/0/content/parts")
                .and_then(Value::as_array)
                .and_then(|p| {
                    p.iter().find_map(|v| {
                        v.pointer("/inlineData/data")
                            .or_else(|| v.pointer("/inline_data/data"))
                    })
                })
        } else {
            body.pointer("/data/0/b64_json")
        }
        .and_then(Value::as_str)
        .context("Provider returned no image")?;
        let art = self.store.commit(
            d,
            "generated".into(),
            STANDARD.decode(encoded)?,
            Import {
                x: g.target_x,
                y: g.target_y,
                parent_ids: Some(parents),
                media_kind: Some(MediaKind::Image),
                label: crate::bridge::label_from_summary(g.summary.as_deref()),
                recipe: Some(ArtifactRecipe {
                    model: Some(model.clone()),
                    provider: Some(if google { "google" } else { "openai" }.into()),
                    prompt: Some(g.prompt),
                    aspect_ratio: Some(ratio),
                    image_size: Some(res),
                    created_by: if agent { "agent" } else { "user" }.into(),
                    command: None,
                    method: Some(method),
                    summary: g.summary,
                    stage: g.stage,
                    run_id,
                    ..Default::default()
                }),
                ..Default::default()
            },
        )?;
        if !blind {
            self.plugins.after_generate(d, &art, &model)
        }
        Ok(art)
    }
}
