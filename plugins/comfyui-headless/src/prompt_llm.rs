use super::*;
use std::time::{Duration, Instant};

const DEFAULT_URL: &str = "http://127.0.0.1:11434";
const NO_MODEL: &str = "No Ollama model available. Install one with `ollama pull <model>` or set promptLlmModel in plugin settings";
const CHAT_TIMEOUT_MS: u64 = 180_000;
const PROBE_TIMEOUT_MS: u64 = 1500;
const MAX_IMAGES: usize = 4;

const TAGS: &str = "You rewrite drafts into image-generation prompts. Rewrite or translate the user's draft (Korean or any other language) into concise, comma-separated English image-generation tags. Preserve all subjects, traits, composition, lighting and mood. Output ONLY the comma-separated tags with no preamble, explanation or markdown formatting.";
const NATURAL: &str = "You rewrite drafts into image-generation prompts. Rewrite or translate the user's draft (Korean or any other language) into ONE clear, rich, natural English image-generation prompt. Preserve the exact user intent, subjects, actions, spatial relationships, lighting, atmosphere and camera or medium details, and keep any quoted visible text verbatim. Output ONLY the final prompt text with no preamble, explanation, surrounding quotes or markdown fences.";
const VISION: &str = "Reference image(s) are attached for visual context (subject appearance, composition, lighting, style). Use them to inform the rewritten prompt naturally without adding meta-phrases like \"in the attached image\" unless the user asks for an edit.";

/// The first value that is set: the request, then the plugin settings.
fn setting<'a>(p: &'a V, key: &str, c: &'a V, config_key: &str) -> Option<&'a str> {
    [field(p, key), field(c, config_key)]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|s| !s.is_empty())
}
fn chosen_model<'a>(c: &'a V, p: &'a V) -> Option<&'a str> {
    setting(p, "model", c, "promptLlmModel")
}
/// Stands in when no model is chosen. Embedding models cannot chat.
fn discovered_model(models: &[V]) -> Option<&str> {
    models
        .iter()
        .filter(|m| match m["capabilities"].as_array() {
            Some(list) => list.iter().any(|v| v == "completion"),
            None => true,
        })
        .filter_map(|m| field(m, "name"))
        .find(|name| !name.to_lowercase().contains("embed"))
}
fn mode<'a>(c: &'a V, p: &'a V) -> &'a str {
    setting(p, "mode", c, "promptLlmMode").unwrap_or("gpu-unload")
}
fn base(c: &V) -> &str {
    field(c, "ollamaUrl")
        .unwrap_or(DEFAULT_URL)
        .trim()
        .trim_end_matches('/')
}
fn check_url(url: &str) -> Result<()> {
    ensure!(
        url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https")),
        "Invalid Ollama server URL ({url})"
    );
    Ok(())
}

/// Bare base64 data, from an array or its JSON text.
fn images(p: &V) -> Result<Vec<String>> {
    let list = match &p["images"] {
        V::String(s) if s.trim().is_empty() => V::Null,
        raw => json_param(raw).context("Invalid images")?,
    };
    if list.is_null() {
        return Ok(vec![]);
    }
    let mut out = vec![];
    for item in list.as_array().context("images must be an array")? {
        let text = item.as_str().context("images must contain strings")?.trim();
        let data = match text.split_once(";base64,") {
            Some((head, data)) if head.starts_with("data:") => data.trim(),
            _ => text,
        };
        if !data.is_empty() && out.len() < MAX_IMAGES {
            out.push(data.to_owned());
        }
    }
    Ok(out)
}

/// Guides are plain text, a recipe guide object or whatever JSON a profile stores.
fn guide_text(v: &V) -> Option<String> {
    let text = match v {
        V::Null => return None,
        V::String(s) => s.clone(),
        v => field(v, "content").map_or_else(|| v.to_string(), str::to_owned),
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn system_prompt(c: &V, p: &V, has_images: bool) -> Result<String> {
    let mut style = field(p, "promptStyle").map(str::to_owned);
    let mut guide = guide_text(&p["promptGuide"]);
    if let Some(name) = field(p, "recipe") {
        let store = recipes::load(&recipes::store_path(c))?;
        if let Some(recipe) = store.recipes.get(name) {
            style.get_or_insert_with(|| recipes::effective_prompt_style(recipe).into());
            guide = guide.or_else(|| {
                let guide = recipe.prompt_guide.as_ref()?;
                guide_text(&json!(guide.content))
            });
        }
    }
    let mut out = match style.as_deref() {
        Some("tags") => TAGS,
        None | Some("natural") => NATURAL,
        Some(_) => bail!("Invalid promptStyle"),
    }
    .to_owned();
    if let Some(guide) = guide {
        out += "\n\nFollow this recipe-specific prompt guide:\n";
        out += &guide;
    }
    if has_images {
        out += "\n\n";
        out += VISION;
    }
    Ok(out)
}

/// Drops reasoning and code fences that some models emit regardless of the instructions.
fn clean(raw: &str) -> String {
    let mut text = raw.to_owned();
    while let Some(start) = text.find("<think>") {
        match text[start..].find("</think>") {
            Some(len) => text.replace_range(start..start + len + "</think>".len(), ""),
            // Cut off while still reasoning.
            None => text.truncate(start),
        }
    }
    // Chat templates may already contain the opening tag.
    if let Some((_, answer)) = text.rsplit_once("</think>") {
        text = answer.to_owned();
    }
    let text = text.trim();
    let Some(body) = text
        .strip_prefix("```")
        .and_then(|rest| rest.strip_suffix("```"))
    else {
        return text.to_owned();
    };
    let body = match body.split_once('\n') {
        Some((language, rest)) if !language.trim().contains([' ', ',']) => rest,
        _ => body,
    };
    body.trim().to_owned()
}

fn transport_error(url: &str, error: &ureq::Transport, timed_out: bool) -> anyhow::Error {
    if error.kind() == ureq::ErrorKind::UnknownScheme {
        anyhow::anyhow!("HTTPS Ollama servers are not supported ({url})")
    } else if timed_out {
        anyhow::anyhow!("Ollama timed out ({url})")
    } else {
        anyhow::anyhow!("Cannot connect to Ollama ({url})")
    }
}
fn chat_error(
    url: &str,
    model: &str,
    vision: bool,
    late: bool,
    error: ureq::Error,
) -> anyhow::Error {
    let (code, response) = match error {
        ureq::Error::Transport(e) => return transport_error(url, &e, late),
        ureq::Error::Status(code, response) => (code, response),
    };
    if code == 404 {
        return anyhow::anyhow!(
            "Ollama model '{model}' is not installed. Run `ollama pull {model}` or change promptLlmModel in plugin settings"
        );
    }
    let detail = response
        .into_json::<V>()
        .ok()
        .and_then(|v| field(&v, "error").map(|s| s.chars().take(300).collect::<String>()))
        .unwrap_or_else(|| format!("HTTP {code}"));
    // Wording and status differ between Ollama versions, so keep its own reason.
    if vision {
        anyhow::anyhow!("Model '{model}' could not process the reference images. Use a vision model or omit images ({detail})")
    } else {
        anyhow::anyhow!("Ollama request failed ({detail})")
    }
}

pub fn rewrite(c: &V, p: &V) -> Result<V> {
    let original = field(p, "prompt").context("Missing prompt to rewrite")?;
    let (url, mode) = (base(c), mode(c, p));
    check_url(url)?;
    ensure!(
        matches!(mode, "gpu-unload" | "cpu-only"),
        "Invalid prompt rewrite mode"
    );
    let images = images(p)?;
    let vision = !images.is_empty();
    let system = system_prompt(c, p, vision)?;
    // Settled before anything is unloaded.
    let model = match chosen_model(c, p) {
        Some(model) => model.to_owned(),
        None => discovered_model(&installed_models(url)?)
            .context(NO_MODEL)?
            .to_owned(),
    };
    let model = model.as_str();
    let mut user = json!({"role":"user","content":original});
    if vision {
        user["images"] = json!(images);
    }
    let mut options = json!({"temperature":0.4});
    if mode == "cpu-only" {
        options["num_gpu"] = json!(0);
    } else {
        // Both models rarely fit in VRAM. An offline ComfyUI holds none.
        server::remember(c);
        let _ = server::unload(0);
    }
    let start = Instant::now();
    let reply: V = server::request("POST", url, "api/chat", CHAT_TIMEOUT_MS)
        .send_json(json!({
            "model":model,
            "stream":false,
            "think":false,
            "keep_alive":0,
            "messages":[{"role":"system","content":system},user],
            "options":options
        }))
        .map_err(|e| {
            let late = start.elapsed() >= Duration::from_millis(CHAT_TIMEOUT_MS);
            chat_error(url, model, vision, late, e)
        })?
        .into_json()
        .map_err(|_| anyhow::anyhow!("Cannot read the Ollama response ({url})"))?;
    let prompt = clean(reply["message"]["content"].as_str().unwrap_or(""));
    ensure!(
        !prompt.is_empty(),
        "Ollama returned an empty prompt ({model})"
    );
    Ok(
        json!({"prompt":prompt,"originalPrompt":original,"model":model,"mode":mode,"usedVision":vision}),
    )
}

fn lists_vision(v: &V) -> bool {
    v["capabilities"].as_array().is_some_and(|list| {
        list.iter()
            .filter_map(V::as_str)
            .any(|s| s.eq_ignore_ascii_case("vision"))
    })
}
fn installed_models(url: &str) -> Result<Vec<V>> {
    check_url(url)?;
    let start = Instant::now();
    let tags: V = server::request("GET", url, "api/tags", PROBE_TIMEOUT_MS)
        .call()
        .map_err(|e| match e {
            ureq::Error::Transport(e) => {
                let late = start.elapsed() >= Duration::from_millis(PROBE_TIMEOUT_MS);
                transport_error(url, &e, late)
            }
            ureq::Error::Status(code, _) => {
                anyhow::anyhow!("Ollama request failed (HTTP {code})")
            }
        })?
        .into_json()
        .map_err(|_| anyhow::anyhow!("Cannot read the Ollama response ({url})"))?;
    Ok(tags["models"].as_array().cloned().unwrap_or_default())
}
/// Never fails, so the Studio can show why rewriting is unavailable.
pub fn status(c: &V, p: &V) -> V {
    let (url, chosen) = (base(c), chosen_model(c, p));
    let mut out = json!({"available":false,"ollamaUrl":url,"model":chosen.unwrap_or(""),"modelInstalled":false,"supportsVision":false,"mode":mode(c, p),"installedModels":[]});
    let models = match installed_models(url) {
        Ok(models) => models,
        Err(e) => {
            out["error"] = json!(e.to_string());
            return out;
        }
    };
    out["available"] = json!(true);
    out["installedModels"] = models.iter().filter_map(|m| field(m, "name")).collect();
    let Some(model) = chosen.or_else(|| discovered_model(&models)) else {
        out["error"] = json!(NO_MODEL);
        return out;
    };
    out["model"] = json!(model);
    let latest = format!("{model}:latest");
    let Some(entry) = models
        .iter()
        .find(|m| field(m, "name").is_some_and(|name| name == model || name == latest))
    else {
        return out;
    };
    out["modelInstalled"] = json!(true);
    let details = server::request("POST", url, "api/show", PROBE_TIMEOUT_MS)
        .send_json(json!({"model":model}))
        .ok()
        .and_then(|r| r.into_json::<V>().ok());
    let vision = match &details {
        Some(v) => {
            lists_vision(v)
                || v["model_info"].as_object().is_some_and(|info| {
                    info.keys()
                        .any(|k| k.contains("vision") || k.contains("projector"))
                })
        }
        // Recent versions repeat the capabilities in the model list.
        None => lists_vision(entry),
    };
    if details.is_none() && !vision {
        out["error"] = json!("Cannot read model details from Ollama");
    }
    out["supportsVision"] = json!(vision);
    out
}

#[test]
fn clean_strips_reasoning_and_fences() {
    for (raw, expected) in [
        ("  a red fox  ", "a red fox"),
        ("<think>hm\n</think>\n\na fox", "a fox"),
        ("<think>a</think>x<think>b</think> y", "x y"),
        ("reasoning</think>\na fox", "a fox"),
        ("<think>never closed", ""),
        ("```\na fox\n```", "a fox"),
        ("```text\na fox,\nred\n```", "a fox,\nred"),
        ("```a fox```", "a fox"),
        ("```1girl, solo\nsmile```", "1girl, solo\nsmile"),
        ("<think>x</think>```\r\na fox\r\n```", "a fox"),
        ("a sign reading \"열림\"", "a sign reading \"열림\""),
    ] {
        assert_eq!(clean(raw), expected, "{raw:?}");
    }
}
