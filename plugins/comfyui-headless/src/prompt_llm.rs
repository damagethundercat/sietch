use super::*;
use std::time::{Duration, Instant};

const DEFAULT_URL: &str = "http://127.0.0.1:11434";
const DEFAULT_MODEL: &str = "huihui_ai/qwen3.5-abliterated:9b";
const CHAT_TIMEOUT_MS: u64 = 180_000;
const PROBE_TIMEOUT_MS: u64 = 1500;
const MAX_IMAGES: usize = 4;

const TAGS: &str = "You rewrite drafts into image-generation prompts. Rewrite or translate the user's draft (Korean or any other language) into concise, comma-separated English image-generation tags. Preserve all subjects, traits, composition, lighting and mood. Output ONLY the comma-separated tags with no preamble, explanation or markdown formatting.";
const NATURAL: &str = "You rewrite drafts into image-generation prompts. Rewrite or translate the user's draft (Korean or any other language) into ONE clear, rich, natural English image-generation prompt. Preserve the exact user intent, subjects, actions, spatial relationships, lighting, atmosphere and camera or medium details, and keep any quoted visible text verbatim. Output ONLY the final prompt text with no preamble, explanation, surrounding quotes or markdown fences.";
const VISION: &str = "Reference image(s) are attached for visual context (subject appearance, composition, lighting, style). Use them to inform the rewritten prompt naturally without adding meta-phrases like \"in the attached image\" unless the user asks for an edit.";

/// The first value that is set: the request, then the plugin settings, then the default.
fn setting<'a>(p: &'a V, key: &str, c: &'a V, config_key: &str, default: &'a str) -> &'a str {
    field(p, key)
        .or_else(|| field(c, config_key))
        .unwrap_or(default)
        .trim()
}
fn model<'a>(c: &'a V, p: &'a V) -> &'a str {
    setting(p, "model", c, "promptLlmModel", DEFAULT_MODEL)
}
fn mode<'a>(c: &'a V, p: &'a V) -> &'a str {
    setting(p, "mode", c, "promptLlmMode", "gpu-unload")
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
        "Ollama 서버 URL이 올바르지 않습니다 ({url})"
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
        anyhow::anyhow!("HTTPS Ollama 서버는 지원하지 않습니다 ({url})")
    } else if timed_out {
        anyhow::anyhow!("Ollama 응답 시간이 초과되었습니다 ({url})")
    } else {
        anyhow::anyhow!("Ollama 서버에 연결할 수 없습니다 ({url})")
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
            "Ollama에 ‘{model}’ 모델이 없습니다. 모델을 설치하거나 플러그인 설정에서 변경하세요"
        );
    }
    let detail = response
        .into_json::<V>()
        .ok()
        .and_then(|v| field(&v, "error").map(|s| s.chars().take(300).collect::<String>()))
        .unwrap_or_else(|| format!("HTTP {code}"));
    // Wording and status differ between Ollama versions, so keep its own reason.
    if vision {
        anyhow::anyhow!("‘{model}’ 모델이 참조 이미지를 처리하지 못했습니다. 비전 지원 모델인지 확인하세요 ({detail})")
    } else {
        anyhow::anyhow!("Ollama 요청에 실패했습니다 ({detail})")
    }
}

pub fn rewrite(c: &V, p: &V) -> Result<V> {
    let original = field(p, "prompt").context("변환할 프롬프트를 입력하세요")?;
    let (url, model, mode) = (base(c), model(c, p), mode(c, p));
    check_url(url)?;
    ensure!(
        matches!(mode, "gpu-unload" | "cpu-only"),
        "Invalid prompt rewrite mode"
    );
    let images = images(p)?;
    let vision = !images.is_empty();
    let system = system_prompt(c, p, vision)?;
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
        .map_err(|_| anyhow::anyhow!("Ollama 응답을 읽지 못했습니다 ({url})"))?;
    let prompt = clean(reply["message"]["content"].as_str().unwrap_or(""));
    ensure!(
        !prompt.is_empty(),
        "Ollama가 빈 프롬프트를 반환했습니다 ({model})"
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
                anyhow::anyhow!("Ollama 요청에 실패했습니다 (HTTP {code})")
            }
        })?
        .into_json()
        .map_err(|_| anyhow::anyhow!("Ollama 응답을 읽지 못했습니다 ({url})"))?;
    Ok(tags["models"].as_array().cloned().unwrap_or_default())
}
/// Never fails, so the Studio can show why rewriting is unavailable.
pub fn status(c: &V, p: &V) -> V {
    let (url, model) = (base(c), model(c, p));
    let mut out = json!({"available":false,"ollamaUrl":url,"model":model,"modelInstalled":false,"supportsVision":false,"mode":mode(c, p),"installedModels":[]});
    let models = match installed_models(url) {
        Ok(models) => models,
        Err(e) => {
            out["error"] = json!(e.to_string());
            return out;
        }
    };
    out["available"] = json!(true);
    out["installedModels"] = models.iter().filter_map(|m| field(m, "name")).collect();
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
        out["error"] = json!("모델 정보를 확인하지 못했습니다");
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
