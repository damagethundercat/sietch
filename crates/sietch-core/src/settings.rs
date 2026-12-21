use crate::{store::atomic, *};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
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
    pub agy_path: String,
    pub agy_model: String,
    pub agy_reasoning_effort: String,
    pub agy_access_mode: AgentAccessMode,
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
            agy_path: String::new(),
            agy_model: String::new(),
            agy_reasoning_effort: default_effort(),
            agy_access_mode: AgentAccessMode::Auto,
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
    agy_cache: tokio::sync::Mutex<Option<AgyCache>>,
}
impl Settings {
    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }
    pub fn home() -> Result<Self> {
        Ok(Self::new(
            env::home_dir().context("Missing home")?.join(".sietch"),
        ))
    }
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            lock: Mutex::new(()),
            agy_cache: Default::default(),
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
        if let Some(path) = u.agy_path {
            c.agy_path = path.trim().into();
        }
        if let Some(model) = u.agy_model {
            c.agy_model = model.trim().into();
        }
        if let Some(effort) = u.agy_reasoning_effort {
            let effort = effort.trim();
            anyhow::ensure!(
                effort.is_empty() || EFFORTS.contains(&effort),
                "Invalid AGY reasoning effort"
            );
            c.agy_reasoning_effort = effort.into();
        }
        if let Some(mode) = u.agy_access_mode {
            c.agy_access_mode = mode;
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
        let (version, (agy_version, agy_models)) =
            tokio::join!(probe(&c.codex_path), self.discover_agy(&c.agy_path));
        Ok(AppSettings {
            agy_path: c.agy_path,
            agy_model: c.agy_model,
            agy_reasoning_effort: c.agy_reasoning_effort,
            agy_access_mode: c.agy_access_mode,
            agy_available: agy_version.is_some(),
            agy_version,
            agy_models,
            spaces_root: c.spaces_root,
            codex_path: c.codex_path,
            codex_model: c.codex_model,
            codex_reasoning_effort: c.codex_reasoning_effort,
            codex_access_mode: c.codex_access_mode,
            codex_models: model_options(codex_home().as_deref()),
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

struct AgyCache {
    path: PathBuf,
    version: String,
    models: Vec<CodexModelOption>,
    at: std::time::Instant,
}

pub(crate) fn resolve_agy(custom: &str) -> PathBuf {
    if !custom.trim().is_empty() {
        return custom.trim().into();
    }
    let name = if cfg!(windows) { "agy.exe" } else { "agy" };
    for dir in
        env::split_paths(&env::var_os("PATH").unwrap_or_default()).filter(|p| p.is_absolute())
    {
        let path = dir.join(name);
        if path.is_file() {
            return path;
        }
    }
    #[cfg(windows)]
    if let Some(dir) = env::var_os("LOCALAPPDATA") {
        let path = PathBuf::from(dir).join("agy/bin/agy.exe");
        if path.is_file() {
            return path;
        }
    }
    name.into()
}

async fn agy_output(path: &Path, arg: &str, seconds: u64) -> Option<String> {
    let mut cmd = Command::new(path);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let out = tokio::time::timeout(
        Duration::from_secs(seconds),
        cmd.arg(arg)
            .kill_on_drop(true)
            .stderr(std::process::Stdio::null())
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .and_then(clean)
}

impl Settings {
    async fn discover_agy(&self, custom: &str) -> (Option<String>, Vec<CodexModelOption>) {
        let path = resolve_agy(custom);
        let mut cache = self.agy_cache.lock().await;
        if let Some(c) = cache.as_ref().filter(|c| {
            c.path == path && c.at.elapsed() < Duration::from_secs(300) && path.is_file()
        }) {
            return (Some(c.version.clone()), c.models.clone());
        }
        *cache = None;
        let Some(version) = agy_output(&path, "--version", 4).await else {
            return (None, vec![]);
        };
        let mut models =
            parse_agy_models(&agy_output(&path, "models", 6).await.unwrap_or_default());
        if models.is_empty() {
            for (slug, name) in [
                ("gemini-4-neon", "Gemini Neon"),
                ("gemini-4-carbon", "Gemini Carbon"),
                ("claude-opus-5-5", "Claude Opus 5.5"),
                ("claude-sonnet-5-5", "Claude Sonnet 5.5"),
            ] {
                models.push(CodexModelOption {
                    slug: slug.into(),
                    display_name: name.into(),
                    default_reasoning_effort: default_effort(),
                    reasoning_efforts: EFFORTS[..if slug == "gemini-4-neon" { 4 } else { 3 }]
                        .iter()
                        .map(|s| s.to_string())
                        .collect(),
                });
            }
        }
        *cache = Some(AgyCache {
            path,
            version: version.clone(),
            models: models.clone(),
            at: std::time::Instant::now(),
        });
        (Some(version), models)
    }
}

const EFFORTS: [&str; 4] = ["low", "medium", "high", "xhigh"];
pub(crate) fn parse_agy_models(text: &str) -> Vec<CodexModelOption> {
    let mut models: Vec<CodexModelOption> = vec![];
    for line in text.lines() {
        let Some((id, label)) = line.split_once('\t') else {
            continue;
        };
        let (id, label) = (id.trim(), label.trim());
        if id.is_empty() || label.is_empty() {
            continue;
        }
        let (slug, effort) = id
            .rsplit_once('-')
            .filter(|(_, e)| EFFORTS.contains(e))
            .unwrap_or((id, ""));
        let name = label
            .rsplit_once(" (")
            .filter(|(_, suffix)| {
                !effort.is_empty()
                    && suffix
                        .strip_suffix(')')
                        .is_some_and(|s| s.eq_ignore_ascii_case(effort))
            })
            .map_or(label, |(name, _)| name);
        let model = match models.iter_mut().find(|m| m.slug == slug) {
            Some(m) => m,
            None => {
                models.push(CodexModelOption {
                    slug: slug.into(),
                    display_name: name.into(),
                    reasoning_efforts: vec![],
                    default_reasoning_effort: String::new(),
                });
                models.last_mut().unwrap()
            }
        };
        if !effort.is_empty() {
            model.reasoning_efforts.push(effort.into());
        }
    }
    for m in &mut models {
        let levels = &mut m.reasoning_efforts;
        levels.sort_by_key(|s| EFFORTS.iter().position(|&e| e == s));
        levels.dedup();
        m.default_reasoning_effort = ["medium", "high", "low", "xhigh"]
            .into_iter()
            .find(|e| levels.iter().any(|s| s == e))
            .unwrap_or_default()
            .into();
    }
    models
}

fn codex_home() -> Option<PathBuf> {
    env::var_os("CODEX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|p| p.join(".codex")))
}
fn unavailable(provider: AgentProvider, note: &str) -> ProviderUsage {
    ProviderUsage {
        provider,
        status: "unavailable".into(),
        note: Some(note.into()),
        ..Default::default()
    }
}
impl Settings {
    pub fn usage(&self) -> UsageSnapshot {
        std::thread::scope(|scope| {
            let scan =
                scope.spawn(|| codex_home().and_then(|home| codex_usage(&home.join("sessions"))));
            let agy = self.config().ok().and_then(|cfg| {
                let path = resolve_agy(&cfg.agy_path);
                crate::codex::run_probe_with_timeout(
                    path.to_str()?,
                    &["usage", "--json"],
                    Duration::from_secs(4),
                )
            });
            let agy_note =
                "AGY 사용량을 확인할 수 없습니다. CLI 설치, 로그인 및 네트워크 상태를 확인하세요.";
            let codex_note = "최근 Codex 세션에서 한도 정보를 찾지 못했습니다. Codex로 작업한 뒤 다시 확인하세요.";
            let antigravity = agy
                .as_deref()
                .and_then(parse_agy_usage)
                .unwrap_or_else(|| unavailable(AgentProvider::Antigravity, agy_note));
            let codex = scan
                .join()
                .ok()
                .flatten()
                .unwrap_or_else(|| unavailable(AgentProvider::Codex, codex_note));
            UsageSnapshot { codex, antigravity }
        })
    }
}
pub(crate) fn parse_agy_usage(text: &str) -> Option<ProviderUsage> {
    let v: Value = serde_json::from_str(text).ok()?;
    let mut windows = Vec::new();
    for group in v.pointer("/command/data/groups")?.as_array()? {
        for bucket in group["buckets"].as_array().into_iter().flatten() {
            let Some(f) = bucket["remaining_fraction"].as_f64() else {
                continue;
            };
            let remaining_pct = (100. * f).clamp(0., 100.);
            let name = group["name"]
                .as_str()
                .or(bucket["name"].as_str())
                .unwrap_or("AGY");
            let window = match bucket["window"].as_str() {
                Some("weekly") => "주간",
                Some(w) => w,
                None => continue,
            };
            windows.push(UsageWindow {
                id: bucket["id"]
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| format!("{name}-{window}")),
                label: format!("{name} · {window}"),
                window_minutes: match bucket["window"].as_str() {
                    Some("5h") => Some(300),
                    Some("weekly") => Some(10080),
                    _ => None,
                },
                remaining_pct,
                used_pct: 100. - remaining_pct,
                resets_at: bucket["reset_time"].as_str().map(String::from),
            });
        }
    }
    (!windows.is_empty()).then(|| ProviderUsage {
        provider: AgentProvider::Antigravity,
        status: "available".into(),
        updated_at: Some(chrono::Utc::now().to_rfc3339()),
        windows,
        ..Default::default()
    })
}
fn rate_event(line: &[u8]) -> Option<ProviderUsage> {
    if !line.windows(11).any(|w| w == b"rate_limits") {
        return None;
    }
    let v: Value = serde_json::from_slice(line).ok()?;
    if v["type"] != "event_msg" || v["payload"]["type"] != "token_count" {
        return None;
    }
    let limits = &v["payload"]["rate_limits"];
    let windows: Vec<_> = ["primary", "secondary"]
        .into_iter()
        .filter_map(|id| {
            let w = &limits[id];
            let used_pct = w["used_percent"].as_f64()?;
            let label = match w["window_minutes"].as_u64() {
                Some(10080) => "주간 한도".into(),
                Some(m) if m % 60 == 0 => format!("{}시간 한도", m / 60),
                Some(m) => format!("{m}분 한도"),
                None if id == "primary" => "기본 한도".into(),
                None => "추가 한도".into(),
            };
            Some(UsageWindow {
                id: id.into(),
                window_minutes: w["window_minutes"].as_u64(),
                label,
                used_pct,
                remaining_pct: (100. - used_pct).clamp(0., 100.),
                resets_at: w["resets_at"]
                    .as_i64()
                    .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                    .map(|d| d.to_rfc3339()),
            })
        })
        .collect();
    (!windows.is_empty()).then(|| ProviderUsage {
        provider: AgentProvider::Codex,
        status: "available".into(),
        plan: limits["plan_type"].as_str().map(String::from),
        updated_at: v["timestamp"].as_str().map(String::from),
        windows,
        note: None,
    })
}
fn latest_rate(
    path: &Path,
    modified: std::time::SystemTime,
    budget: &mut u64,
) -> Option<(chrono::DateTime<chrono::Utc>, ProviderUsage)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let n = len.min(256 * 1024).min(*budget);
    *budget -= n;
    file.seek(SeekFrom::Start(len - n)).ok()?;
    let mut buf = Vec::with_capacity(n as usize);
    file.take(n).read_to_end(&mut buf).ok()?;
    buf.split(|b| *b == b'\n')
        .filter_map(rate_event)
        .map(|mut usage| {
            let parsed = usage
                .updated_at
                .as_deref()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|t| t.to_utc());
            let timestamp = parsed.unwrap_or_else(|| modified.into());
            if parsed.is_none() {
                usage.updated_at = Some(timestamp.to_rfc3339());
            }
            (timestamp, usage)
        })
        .max_by_key(|(time, _)| *time)
}
pub(crate) fn codex_usage(root: &Path) -> Option<ProviderUsage> {
    let mut dirs = vec![root.to_owned()];
    let mut files = std::collections::BinaryHeap::new();
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                dirs.push(path)
            } else if kind.is_file() && path.extension().is_some_and(|e| e == "jsonl") {
                if let Ok(time) = entry.metadata().and_then(|m| m.modified()) {
                    files.push(std::cmp::Reverse((time, path)));
                    if files.len() > 20 {
                        files.pop();
                    }
                }
            }
        }
    }
    let mut budget = 4 * 1024 * 1024;
    files
        .into_sorted_vec()
        .into_iter()
        .filter_map(|std::cmp::Reverse((time, path))| {
            if budget == 0 {
                None
            } else {
                latest_rate(&path, time, &mut budget)
            }
        })
        .max_by_key(|(time, _)| *time)
        .map(|(_, usage)| usage)
}
