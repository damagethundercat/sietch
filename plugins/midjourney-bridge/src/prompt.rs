use super::*;

pub fn list(input: &V) -> Result<Vec<String>> {
    match input {
        V::Null => Ok(vec![]),
        V::String(s) if s.trim_start().starts_with('[') => Ok(serde_json::from_str(s)?),
        V::String(s) => Ok(s
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()),
        _ => Ok(serde_json::from_value(input.clone())?),
    }
}

pub fn strip_mj_flags(text: &str) -> String {
    let mut words = text.split_whitespace().peekable();
    let mut kept = Vec::new();
    while let Some(word) = words.next() {
        let Some(flag) = word.strip_prefix("--") else {
            kept.push(word);
            continue;
        };
        let (name, inline) = flag
            .split_once('=')
            .map_or((flag, false), |(name, _)| (name, true));
        let name = name.to_ascii_lowercase();
        match name.as_str() {
            "raw" | "fast" | "relax" | "turbo" | "draft" | "stealth" | "tile" => continue,
            "ar" | "aspect" | "v" | "version" | "niji" | "s" | "stylize" | "c" | "chaos" | "w"
            | "weird" | "style" | "no" | "sref" | "sw" | "oref" | "ow" | "cref" | "cw" | "p"
            | "profile" | "personalize" | "seed" | "q" | "quality" | "iw" | "r" | "repeat"
            | "stop" => {}
            _ => {
                kept.push(word);
                continue;
            }
        }
        if !inline {
            words.next_if(|v| !v.starts_with("--"));
        }
        if name == "no" {
            while words.next_if(|v| !v.starts_with("--")).is_some() {}
        } else if matches!(name.as_str(), "sref" | "oref" | "cref") {
            while words
                .next_if(|v| {
                    v.starts_with("https://")
                        || v.starts_with("http://")
                        || v.parse::<u64>().is_ok()
                })
                .is_some()
            {}
        }
    }
    kept.join(" ")
}

fn schema(key: &str, label: &str) -> V {
    json!({"key":key,"kind":"text","label":label})
}

pub fn describe(bridge: &Bridge, port: u16, token: Option<&str>, error: Option<String>) -> V {
    let ready = error.is_none();
    let extension_status = if !ready {
        "브리지 미실행"
    } else if bridge.connected() {
        "연결됨"
    } else {
        "대기 중 (Chrome 확장 연결 시 자동 연동)"
    };
    json!({
        "healthy":ready,"idleTimeoutSecs":0,"generators":[],
        "actions":[
            {"id":"send_prompt","label":"프롬프트 전송","description":"Queue visual prompts for Midjourney v9 in the Chrome extension's mini bar. The user sets parameters on the Midjourney site. Returns immediately without waiting for images.",
             "paramsSchema":[schema("prompt","프롬프트"),schema("prompts","여러 프롬프트 (JSON 문자열 배열 또는 줄바꿈 구분)"),schema("label","라벨"),schema("referencePaths","로컬 이미지 경로 (단일 경로 또는 JSON 배열)")]},
            {"id":"clear_queue","label":"대기열 비우기","description":"Clear the whole queue, or remove one prompt by id.","paramsSchema":[schema("id","프롬프트 ID")]}
        ],
        "doctor":[
            {"name":"Bridge","ok":ready,"detail":format!("http://127.0.0.1:{port} — {}",error.as_deref().unwrap_or("수신 중"))},
            {"name":"Pairing token","ok":token.is_some(),"detail":token.map(|t|format!("토큰: {t} (Chrome 확장 팝업에 붙여넣기)")).unwrap_or_else(||"토큰 생성 실패".into())},
            {"name":"Chrome extension","ok":ready,"detail":extension_status}
        ]
    })
}
