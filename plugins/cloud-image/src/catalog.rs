use crate::field;
use anyhow::{ensure, Result};
use reqwest::Url;
use serde_json::{json, Value as V};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Provider {
    Google,
    Openai,
}
use Provider::{Google, Openai};

impl Provider {
    fn name(self) -> &'static str {
        match self {
            Google => "google",
            Openai => "openai",
        }
    }
    pub fn key(self, config: &V) -> Option<&str> {
        field(
            config,
            match self {
                Google => "googleApiKey",
                Openai => "openaiApiKey",
            },
        )
    }
    /// Base URL without a trailing slash or API version. Errors never echo the
    /// value because it may embed credentials.
    pub fn base_url(self, config: &V) -> Result<String> {
        let (key, default, version) = match self {
            Google => (
                "googleBaseUrl",
                "https://generativelanguage.googleapis.com",
                "/v1beta",
            ),
            Openai => ("openaiBaseUrl", "https://api.openai.com", "/v1"),
        };
        let base = field(config, key).unwrap_or(default).trim_end_matches('/');
        ensure!(
            Url::parse(base).is_ok_and(|u| matches!(u.scheme(), "http" | "https")
                && u.query().is_none()
                && u.fragment().is_none()),
            "Invalid {key}: expected an http(s) URL"
        );
        Ok(base
            .strip_suffix(version)
            .unwrap_or(base)
            .trim_end_matches('/')
            .to_owned())
    }
}

pub struct Model {
    /// ID sent to the provider.
    pub id: String,
    pub method: String,
    pub provider: Provider,
    description: String,
}
impl Model {
    /// The host rejects `/` in generator IDs. `~` is outside the accepted
    /// model character set, so the substitution cannot collide.
    pub fn generator_id(&self) -> String {
        self.id.replace('/', "~")
    }
}

fn valid_id(id: &str) -> bool {
    id.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-'))
        && id.split('/').all(|s| !matches!(s, "" | "." | ".."))
}

pub fn models(config: &V) -> Vec<Model> {
    let mut out: Vec<Model> = [
        (
            "gemini-nano-banana-3",
            "Nano Banana 3",
            Google,
            "Google Gemini image generation and multi-image editing.",
        ),
        (
            "gpt-image-2.6-flare",
            "GPT Image 2.6 Flare",
            Openai,
            "OpenAI GPT Image 2.6 Flare generation and reference-based editing.",
        ),
        (
            "gpt-image-2.6-sunburst",
            "GPT Image 2.6 Sunburst",
            Openai,
            "OpenAI GPT Image 2.6 Sunburst generation and reference-based editing.",
        ),
    ]
    .map(|(id, name, provider, description)| Model {
        id: id.into(),
        method: format!("API · {name}"),
        provider,
        description: description.into(),
    })
    .into();
    for (key, provider, description) in [
        (
            "extraGoogleModels",
            Google,
            "Custom Google Gemini image model.",
        ),
        (
            "extraOpenaiModels",
            Openai,
            "Custom OpenAI-compatible image model.",
        ),
    ] {
        for id in field(config, key).unwrap_or_default().split([',', '\n']) {
            let id = id.trim();
            // A key pasted into the wrong field must not become part of a public model ID.
            let secret = [Google, Openai]
                .iter()
                .any(|p| p.key(config).is_some_and(|key| id.contains(key)));
            if valid_id(id) && !secret && !out.iter().any(|m| m.id == id) {
                out.push(Model {
                    id: id.into(),
                    method: format!("API · {id}"),
                    provider,
                    description: description.into(),
                });
            }
        }
    }
    out
}

pub fn describe(config: &V) -> V {
    let generators: Vec<V> = models(config)
        .iter()
        .map(|m| {
            json!({
                "generatorId":m.generator_id(),"label":m.method,"description":m.description,
                "provider":m.provider.name(),"cloud":true,"available":m.provider.key(config).is_some(),
                "mediaKind":"image","supportsReferences":true,"supportsMask":true,
                "acceptedReferenceKinds":["image","mask"],"maxReferences":crate::provider::MAX_REFERENCES
            })
        })
        .collect();
    let doctor: Vec<V> = [
        ("Google Gemini API key", Google),
        ("OpenAI API key", Openai),
    ]
    .into_iter()
    .map(|(name, provider)| {
        let ok = provider.key(config).is_some();
        json!({"name":name,"ok":ok,"detail":if ok {"Configured"} else {"Not configured"}})
    })
    .collect();
    // Missing keys only make generators unavailable. The backend itself is healthy,
    // which also lets the host cache this description.
    json!({"healthy":true,"generators":generators,"actions":[],"doctor":doctor})
}
