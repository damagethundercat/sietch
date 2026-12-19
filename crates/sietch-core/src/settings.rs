use crate::{store::atomic, *};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use tokio::process::Command;
fn root() -> String {
    #[cfg(windows)]
    if Path::new(r"D:\Projects").is_dir() {
        return r"D:\Projects\Spaces".into();
    }
    env::home_dir()
        .unwrap_or_default()
        .join("Projects")
        .join("Spaces")
        .to_string_lossy()
        .into()
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub spaces_root: String,
    pub codex_path: String,
    pub codex_model: String,
    pub codex_reasoning_effort: String,
    pub codex_access_mode: AgentAccessMode,
    pub recent: Vec<PathBuf>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            spaces_root: root(),
            codex_path: String::new(),
            codex_model: String::new(),
            codex_reasoning_effort: default_effort(),
            codex_access_mode: AgentAccessMode::default(),
            recent: vec![],
        }
    }
}
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Secrets {
    gemini_api_key: Option<String>,
    openai_api_key: Option<String>,
}
pub struct Settings {
    dir: PathBuf,
    lock: Mutex<()>,
}
impl Settings {
    pub fn home() -> Result<Self> {
        Ok(Self::new(
            env::home_dir().context("Missing home")?.join(".sietch"),
        ))
    }
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            lock: Mutex::new(()),
        }
    }
    fn load<T: serde::de::DeserializeOwned + Default>(&self, name: &str) -> Result<T> {
        let path = self.dir.join(name);
        if !path.try_exists()? {
            return Ok(T::default());
        }
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }
    fn config_name(&self) -> Result<&'static str> {
        if self.dir.join("settings.json").try_exists()? {
            Ok("settings.json")
        } else if self.dir.join("config.json").try_exists()? {
            Ok("config.json")
        } else {
            Ok("settings.json")
        }
    }
    pub fn config(&self) -> Result<Config> {
        self.load(self.config_name()?)
    }
    pub fn remember(&self, d: &str) -> Result<()> {
        let _guard = self.lock.lock().unwrap();
        let mut c = self.config()?;
        c.recent.retain(|p| p != Path::new(d));
        c.recent.insert(0, d.into());
        c.recent.truncate(50);
        self.save(self.config_name()?, &c)
    }
    fn save(&self, name: &str, v: &impl Serialize) -> Result<()> {
        fs::create_dir_all(&self.dir)?;
        atomic(&self.dir.join(name), &serde_json::to_vec_pretty(v)?)
    }
    pub fn update(&self, u: SettingsUpdate) -> Result<()> {
        let _guard = self.lock.lock().unwrap();
        let mut c = self.config()?;
        if let Some(p) = u.spaces_root {
            c.spaces_root = if p.trim().is_empty() {
                root()
            } else {
                std::path::absolute(p)?.to_string_lossy().into()
            }
        }
        if let Some(p) = u.codex_path {
            c.codex_path = p.trim().into()
        }
        if let Some(p) = u.codex_model {
            c.codex_model = p.trim().into()
        }
        if let Some(effort) = u.codex_reasoning_effort {
            let effort = effort.trim();
            anyhow::ensure!(
                effort.is_empty() || valid_effort(effort),
                "Invalid reasoning effort"
            );
            c.codex_reasoning_effort = effort.into();
        }
        if let Some(mode) = u.codex_access_mode {
            c.codex_access_mode = mode;
        }
        if u.gemini_api_key.is_some() || u.openai_api_key.is_some() {
            let mut s: Secrets = self.load("secrets.json")?;
            if let Some(k) = u.gemini_api_key {
                s.gemini_api_key = clean(k)
            }
            if let Some(k) = u.openai_api_key {
                s.openai_api_key = clean(k)
            }
            self.save("secrets.json", &s)?
        }
        self.save(self.config_name()?, &c)
    }
    pub fn key(&self, google: bool) -> Result<Option<String>> {
        let s: Secrets = self.load("secrets.json")?;
        let var = |k: &str| env::var(k).ok().and_then(clean);
        Ok(if google {
            s.gemini_api_key
                .or_else(|| var("GEMINI_API_KEY"))
                .or_else(|| var("GOOGLE_API_KEY"))
        } else {
            s.openai_api_key.or_else(|| var("OPENAI_API_KEY"))
        })
    }
    pub async fn get(&self) -> Result<AppSettings> {
        let c = self.config()?;
        let g = self.key(true)?;
        let o = self.key(false)?;
        let version = probe(&c.codex_path).await;
        Ok(AppSettings {
            spaces_root: c.spaces_root,
            codex_path: c.codex_path,
            codex_model: c.codex_model,
            codex_reasoning_effort: c.codex_reasoning_effort,
            codex_access_mode: c.codex_access_mode,
            codex_models: model_options(
                env::var_os("CODEX_HOME")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
                    .or_else(|| env::home_dir().map(|p| p.join(".codex")))
                    .as_deref(),
            ),
            gemini_api_key_configured: g.is_some(),
            gemini_api_key_hint: g.map(hint),
            openai_api_key_configured: o.is_some(),
            openai_api_key_hint: o.map(hint),
            codex_available: version.is_some(),
            codex_version: version,
        })
    }
}
fn clean(s: String) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.into())
}
fn hint(s: String) -> String {
    format!(
        "****{}",
        s.chars()
            .skip(s.chars().count().saturating_sub(4).max(4))
            .collect::<String>()
    )
}
fn resolve(path: &str) -> PathBuf {
    if !path.is_empty() {
        return path.into();
    }
    let mut dirs: Vec<_> = env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .collect();
    #[cfg(windows)]
    if let Some(p) = env::var_os("APPDATA") {
        dirs.push(PathBuf::from(p).join("npm"))
    }
    #[cfg(unix)]
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    for dir in dirs {
        let names: &[&str] = if cfg!(windows) {
            &["codex.exe", "codex.cmd", "codex.ps1"]
        } else {
            &["codex"]
        };
        for name in names {
            let p = dir.join(name);
            if p.is_file() {
                return p;
            }
        }
    }
    "codex".into()
}
pub fn command(path: &str) -> Command {
    let p = resolve(path);
    #[cfg(windows)]
    {
        let mut c = if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ps1")) {
            let mut c = Command::new("powershell.exe");
            c.args(["-NoProfile", "-NonInteractive", "-File"]).arg(p);
            c
        } else {
            Command::new(p)
        };
        c.creation_flags(0x08000000);
        c
    }
    #[cfg(unix)]
    {
        let mut c = Command::new(p);
        c.process_group(0);
        c
    }
}
async fn probe(path: &str) -> Option<String> {
    let out = tokio::time::timeout(
        Duration::from_secs(3),
        command(path).kill_on_drop(true).arg("--version").output(),
    )
    .await
    .ok()?
    .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .and_then(clean)
}

pub(crate) fn valid_effort(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub(crate) fn model_options(home: Option<&Path>) -> Vec<CodexModelOption> {
    use serde_json::Value;
    let cache = home
        .and_then(|p| fs::read(p.join("models_cache.json")).ok())
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let mut models = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for item in cache
        .as_ref()
        .and_then(|v| v["models"].as_array())
        .into_iter()
        .flatten()
    {
        if item["visibility"] != "list" {
            continue;
        }
        let slug = item["slug"].as_str().unwrap_or_default().trim();
        if slug.is_empty() || !seen.insert(slug) {
            continue;
        }
        let default = item["default_reasoning_level"]
            .as_str()
            .filter(|e| valid_effort(e))
            .unwrap_or("medium");
        let mut efforts = Vec::new();
        for level in item["supported_reasoning_levels"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(e) = level
                .as_str()
                .or_else(|| level["effort"].as_str())
                .filter(|e| valid_effort(e))
            {
                if !efforts.contains(&e) {
                    efforts.push(e);
                }
                if efforts.len() == 16 {
                    break;
                }
            }
        }
        if efforts.is_empty() {
            efforts.push(default);
        }
        models.push(CodexModelOption {
            slug: slug.into(),
            display_name: item["display_name"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(slug)
                .into(),
            default_reasoning_effort: default.into(),
            reasoning_efforts: efforts.into_iter().map(String::from).collect(),
        });
        if models.len() == 128 {
            break;
        }
    }
    if models.is_empty() {
        for slug in ["gpt-5.4", "gpt-5.3-codex"] {
            models.push(CodexModelOption {
                slug: slug.into(),
                display_name: slug.into(),
                default_reasoning_effort: default_effort(),
                reasoning_efforts: ["low", "medium", "high", "xhigh"].map(String::from).into(),
            });
        }
    }
    models
}
