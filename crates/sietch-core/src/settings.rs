use crate::{store::atomic, *};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use tokio::process::Command;
#[path = "accounts.rs"]
mod accounts;
// Profile upserts and settings updates share the atomic config serialization path.
fn serialize_profiles<S: serde::Serializer>(
    profiles: &[AgentProfile],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if profiles
        .iter()
        .filter_map(|p| p.context_window)
        .any(|n| !(10_000..=10_000_000).contains(&n))
    {
        return Err(serde::ser::Error::custom("Invalid profile context window"));
    }
    profiles.serialize(serializer)
}
fn root() -> String {
    let home = env::home_dir().unwrap_or_default();
    let documents = home.join("Documents");
    if cfg!(any(windows, target_os = "macos")) && documents.is_dir() {
        documents.join("Sietch")
    } else {
        home.join("Sietch").join("Spaces")
    }
    .to_string_lossy()
    .into()
}
fn default_true() -> bool {
    true
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DelegationMode {
    #[default]
    Off,
    Available,
    Orchestrator,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase")]
pub struct HarnessConfig {
    #[serde(default = "default_true")]
    pub isolate_cli: bool,
    #[serde(default = "default_true")]
    pub include_bridge_guide: bool,
    #[serde(default = "default_true")]
    pub include_plugins: bool,
    #[serde(default = "default_true")]
    pub include_skills: bool,
    #[serde(default)]
    pub include_swarm: bool,
    #[serde(default)]
    pub delegation: DelegationMode,
    #[serde(default)]
    pub core_prompt_override: String,
    #[serde(default)]
    pub auto_ai_title: bool,
}
// Hidden legacy flags are accepted as unknown fields and never applied.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessUpdate {
    pub delegation: Option<DelegationMode>,
    pub include_swarm: Option<bool>,
    pub core_prompt_override: Option<String>,
    pub auto_ai_title: Option<bool>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextGuardUpdate {
    pub enabled: Option<bool>,
}

impl<'de> Deserialize<'de> for HarnessConfig {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        let legacy = value.get("delegation").is_none();
        let mut h = Self::deserialize(value).map_err(serde::de::Error::custom)?;
        if legacy && h.include_swarm {
            h.delegation = DelegationMode::Available;
        }
        h.include_swarm = h.delegation != DelegationMode::Off;
        Ok(h)
    }
}
impl Serialize for HarnessConfig {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut h = self.clone();
        h.include_swarm = h.delegation != DelegationMode::Off;
        Self::serialize(&h, serializer)
    }
}
impl Default for HarnessConfig {
    fn default() -> Self {
        Self {
            isolate_cli: true,
            include_bridge_guide: true,
            include_plugins: true,
            include_skills: true,
            include_swarm: false,
            delegation: DelegationMode::Off,
            core_prompt_override: String::new(),
            auto_ai_title: false,
        }
    }
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ContextGuardConfig {
    pub enabled: bool,
    pub idle_minutes: u32,
    pub claude_idle_minutes: u32,
    pub max_idle_minutes: u32,
    pub min_idle_tokens: u64,
    pub hard_cap_tokens: u64,
    pub cooldown_minutes: u32,
}
impl Default for ContextGuardConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            idle_minutes: 30,
            claude_idle_minutes: 45,
            max_idle_minutes: 60,
            min_idle_tokens: 150_000,
            hard_cap_tokens: 400_000,
            cooldown_minutes: 10,
        }
    }
}
#[test]
fn context_guard_defaults() {
    let c: Config = serde_json::from_str("{}").unwrap();
    let value = serde_json::to_value(c).unwrap();
    assert_eq!(
        value["contextGuard"],
        serde_json::json!({"enabled":true,"idleMinutes":30,"claudeIdleMinutes":45,"maxIdleMinutes":60,"minIdleTokens":150000,"hardCapTokens":400000,"cooldownMinutes":10})
    );
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(remote = "Self", rename_all = "camelCase", default)]
pub struct Config {
    pub custom_acp_providers: Vec<AcpProviderSpec>,
    pub acp_provider_id: String,
    pub acp_model: String,
    pub acp_access_mode: AgentAccessMode,
    pub acp_reasoning_effort: String,
    pub context_guard: ContextGuardConfig,
    pub harness: HarnessConfig,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub context_window_overrides: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub custom_harness_prompt: String,
    pub accounts: Vec<ProviderAccount>,
    #[serde(serialize_with = "serialize_profiles")]
    pub agent_profiles: Vec<AgentProfile>,
    pub auto_failover: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_profile_id: Option<String>,
    pub spaces_root: String,
    pub codex_path: String,
    pub codex_model: String,
    pub codex_reasoning_effort: String,
    #[serde(default)]
    pub codex_fast_mode: bool,
    pub codex_access_mode: AgentAccessMode,
    pub claude_path: String,
    pub claude_model: String,
    pub claude_reasoning_effort: String,
    #[serde(default)]
    pub claude_fast_mode: bool,
    pub claude_access_mode: AgentAccessMode,
    pub agy_path: String,
    pub agy_model: String,
    pub agy_reasoning_effort: String,
    pub agy_access_mode: AgentAccessMode,
    pub recent: Vec<PathBuf>,
}
impl Serialize for Config {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Self::serialize(self, serializer)
    }
}
impl<'de> Deserialize<'de> for Config {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        let legacy = value["harness"].get("delegation").is_none();
        let enabled = value["harness"]["includeSwarm"] != false;
        let mut cfg = Self::deserialize(value).map_err(serde::de::Error::custom)?;
        if legacy {
            cfg.harness.include_swarm = enabled && !cfg.agent_profiles.is_empty();
            cfg.harness.delegation = if cfg.harness.include_swarm {
                DelegationMode::Available
            } else {
                DelegationMode::Off
            };
        }
        Ok(cfg)
    }
}
impl Default for Config {
    fn default() -> Self {
        Self {
            custom_acp_providers: vec![],
            acp_provider_id: default_acp_id(),
            acp_model: String::new(),
            acp_access_mode: AgentAccessMode::Auto,
            acp_reasoning_effort: default_effort(),
            accounts: accounts::seed(),
            agent_profiles: vec![],
            context_window_overrides: Default::default(),
            context_guard: Default::default(),
            harness: Default::default(),
            custom_harness_prompt: String::new(),
            default_profile_id: None,
            auto_failover: true,
            spaces_root: root(),
            codex_path: String::new(),
            codex_model: String::new(),
            codex_reasoning_effort: default_effort(),
            codex_fast_mode: false,
            codex_access_mode: AgentAccessMode::default(),
            claude_path: String::new(),
            claude_model: String::new(),
            claude_reasoning_effort: default_effort(),
            claude_fast_mode: false,
            claude_access_mode: AgentAccessMode::Auto,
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
    acp_cache: crate::acp_registry::StatusCache,
    codex_cache: tokio::sync::Mutex<Option<CliCache>>,
    agy_cache: tokio::sync::Mutex<Option<CliCache>>,
    claude_cache: tokio::sync::Mutex<Option<CliCache>>,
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
            acp_cache: Default::default(),
            codex_cache: Default::default(),
            agy_cache: Default::default(),
            claude_cache: Default::default(),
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
        let mut c: Config = self.load(self.config_name()?)?;
        c.normalize()?;
        Ok(c)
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
        if let Some(g) = u.context_guard {
            if let Some(enabled) = g.enabled {
                c.context_guard.enabled = enabled;
            }
        }
        if let Some(map) = u.context_window_overrides {
            let mut overrides = BTreeMap::new();
            for (key, value) in map {
                let key = key.trim();
                anyhow::ensure!(
                    !key.is_empty() && (10_000..=10_000_000).contains(&value),
                    "Invalid model context window"
                );
                anyhow::ensure!(
                    overrides.insert(key.to_owned(), value).is_none(),
                    "Duplicate model context window"
                );
            }
            c.context_window_overrides = overrides;
        }
        if let Some(h) = u.harness {
            use DelegationMode::{Available, Off};
            if let Some(mode) = h.delegation.or_else(|| {
                h.include_swarm
                    .map(|enabled| if enabled { Available } else { Off })
            }) {
                c.harness.delegation = mode;
                c.harness.include_swarm = mode != Off;
            }
            if let Some(prompt) = h.core_prompt_override {
                c.harness.core_prompt_override = prompt.trim().chars().take(8000).collect();
            }
            if let Some(auto) = h.auto_ai_title {
                c.harness.auto_ai_title = auto;
            }
        }
        if let Some(prompt) = u.custom_harness_prompt {
            c.custom_harness_prompt = prompt.trim().chars().take(8000).collect();
        }
        if let Some(id) = u.default_profile_id {
            c.default_profile_id = clean(id);
        }
        if let Some(v) = u.auto_failover {
            c.auto_failover = v;
        }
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
        if let Some(fast) = u.codex_fast_mode {
            c.codex_fast_mode = fast;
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
        if let Some(path) = u.claude_path {
            c.claude_path = path.trim().into();
        }
        if let Some(model) = u.claude_model {
            c.claude_model = model.trim().into();
        }
        if let Some(fast) = u.claude_fast_mode {
            c.claude_fast_mode = fast;
        }
        if let Some(effort) = u.claude_reasoning_effort {
            let effort = effort.trim();
            anyhow::ensure!(
                effort.is_empty() || valid_effort(effort),
                "Invalid Claude reasoning effort"
            );
            c.claude_reasoning_effort = effort.into();
        }
        if let Some(mode) = u.claude_access_mode {
            c.claude_access_mode = mode;
        }
        if let Some(custom) = u.custom_acp_providers {
            c.custom_acp_providers = custom;
        }
        if let Some(id) = u.acp_provider_id {
            c.acp_provider_id = id;
        }
        crate::acp_registry::selected(&c, &c.acp_provider_id)?;
        if let Some(model) = u.acp_model {
            c.acp_model = model.trim().into();
        }
        if let Some(mode) = u.acp_access_mode {
            c.acp_access_mode = mode;
        }
        if let Some(effort) = u.acp_reasoning_effort {
            let effort = effort.trim();
            anyhow::ensure!(
                effort.is_empty() || valid_effort(effort),
                "Invalid ACP reasoning effort"
            );
            c.acp_reasoning_effort = effort.into();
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
    pub async fn list_acp_providers(&self) -> Result<Vec<AcpProviderStatus>> {
        self.acp_cache.list(&self.config()?, true).await
    }
    pub async fn get(&self) -> Result<AppSettings> {
        let c = self.config()?;
        let g = self.key(true)?;
        let o = self.key(false)?;
        let codex = c.default_account(AgentProvider::Codex);
        let home = codex.codex_home();
        let mut cmd = command(&c.codex_path);
        codex.apply(&mut cmd)?;
        let (statuses, version, (agy_version, agy_models), (claude_version, claude_models)) = tokio::join!(
            self.acp_cache.list(&c, false),
            async {
                let path = resolve(&c.codex_path);
                let mut cache = self.codex_cache.lock().await;
                if let Some(c) = cache
                    .as_ref()
                    .filter(|c| c.account_id == codex.id && c.valid_for(&path))
                {
                    return c.version.clone();
                }
                let version = probe(cmd).await;
                *cache = Some(CliCache {
                    account_id: codex.id.clone(),
                    path,
                    version: version.clone(),
                    models: Vec::new(),
                    at: std::time::Instant::now(),
                });
                version
            },
            self.discover_agy(&c.agy_path, c.default_account(AgentProvider::Antigravity)),
            self.discover_claude(&c.claude_path, c.default_account(AgentProvider::Claude))
        );
        let statuses = statuses?;
        Ok(AppSettings {
            acp_available: statuses.iter().any(|s| s.available),
            acp_providers: statuses,
            custom_acp_providers: c.custom_acp_providers,
            acp_provider_id: c.acp_provider_id,
            acp_model: c.acp_model,
            acp_access_mode: c.acp_access_mode,
            acp_reasoning_effort: c.acp_reasoning_effort,
            context_guard: c.context_guard,
            accounts: c.accounts,
            agent_profiles: c.agent_profiles,
            context_window_overrides: c.context_window_overrides,
            harness: c.harness,
            custom_harness_prompt: c.custom_harness_prompt,
            default_profile_id: c.default_profile_id,
            auto_failover: c.auto_failover,
            claude_path: c.claude_path,
            claude_model: c.claude_model,
            claude_reasoning_effort: c.claude_reasoning_effort,
            claude_fast_mode: c.claude_fast_mode,
            claude_access_mode: c.claude_access_mode,
            claude_available: claude_version.is_some(),
            claude_version,
            claude_models,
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
            codex_fast_mode: c.codex_fast_mode,
            codex_access_mode: c.codex_access_mode,
            codex_models: model_options(home.as_deref()),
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
pub(crate) fn resolve(path: &str) -> PathBuf {
    resolve_binary(path, "codex")
}
pub(crate) fn resolve_claude(custom: &str) -> PathBuf {
    resolve_binary(custom.trim(), "claude")
}
fn resolve_binary(path: &str, name: &str) -> PathBuf {
    if !path.is_empty() {
        return path.into();
    }
    let mut dirs = search_dirs();
    #[cfg(windows)]
    {
        if name == "claude" {
            if let Some(home) = env::home_dir() {
                dirs.push(home.join(".local/bin"));
            }
        }
        if let Some(p) = env::var_os("APPDATA") {
            dirs.push(PathBuf::from(p).join("npm"))
        }
    }
    dirs.extend(unix_fallback_dirs());
    let names: &[&str] = match (name, cfg!(windows)) {
        ("claude", true) => &["claude.exe", "claude.cmd"],
        ("claude", false) => &["claude"],
        (_, true) => &["codex.exe", "codex.cmd", "codex.ps1"],
        (_, false) => &["codex"],
    };
    find_in_dirs(&dirs, names).unwrap_or_else(|| name.into())
}
/// Absolute entries of the current `PATH`, in order.
fn search_dirs() -> Vec<PathBuf> {
    env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .collect()
}
/// Common CLI install locations missing from the `PATH` of GUI apps. Empty on Windows.
fn unix_fallback_dirs() -> Vec<PathBuf> {
    if cfg!(windows) {
        return vec![];
    }
    fallback_dirs_for(env::home_dir().as_deref())
}
fn fallback_dirs_for(home: Option<&Path>) -> Vec<PathBuf> {
    home.map(|h| h.join(".local/bin"))
        .into_iter()
        .chain(["/opt/homebrew/bin".into(), "/usr/local/bin".into()])
        .collect()
}
fn find_in_dirs(dirs: &[PathBuf], names: &[&str]) -> Option<PathBuf> {
    dirs.iter()
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|p| p.is_file())
}
/// Joins absolute directories in priority order, keeping the first of each duplicate.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn merge_path_entries(entries: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut merged: Vec<PathBuf> = vec![];
    for dir in entries {
        if dir.is_absolute() && !merged.contains(&dir) {
            merged.push(dir);
        }
    }
    merged
}
/// `PATH` with the executable's directory first, or `None` when it is already listed.
/// Lets `#!/usr/bin/env node` scripts find the `node` installed beside them.
#[cfg_attr(windows, allow(dead_code))]
fn path_with_parent(exe: &Path, path: &std::ffi::OsStr) -> Option<std::ffi::OsString> {
    let parent = exe.parent().filter(|p| p.is_absolute())?;
    if env::split_paths(path).any(|p| p == parent) {
        return None;
    }
    env::join_paths(std::iter::once(parent.to_path_buf()).chain(env::split_paths(path))).ok()
}

const PATH_START: &str = "__SIETCH_PATH_START__";
const PATH_END: &str = "__SIETCH_PATH_END__";
/// The `PATH` printed between the markers, ignoring any other profile output.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn extract_shell_path(output: &str) -> Option<&str> {
    let (_, rest) = output.rsplit_once(PATH_START)?;
    let (path, _) = rest.split_once(PATH_END)?;
    (!path.is_empty()).then_some(path)
}
/// Runs a command and returns its stdout, killing it at the deadline. Stdout goes to a file
/// because a background process left by a shell profile could hold a pipe open forever.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn bounded_stdout(mut cmd: std::process::Command, timeout: Duration) -> Option<Vec<u8>> {
    use std::{
        io::{Read, Seek},
        process::Stdio,
    };
    let deadline = std::time::Instant::now() + timeout;
    let mut out = tempfile::tempfile().ok()?;
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(out.try_clone().ok()?)
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                #[cfg(unix)]
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut bytes = vec![];
    out.rewind().ok()?;
    out.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}
/// Replaces the minimal `PATH` LaunchServices gives GUI apps with the login shell's one.
///
/// Changes the process environment, so call it first in `main`, before any thread starts.
#[cfg(not(target_os = "macos"))]
pub fn hydrate_login_shell_path() {}
/// Replaces the minimal `PATH` LaunchServices gives GUI apps with the login shell's one.
///
/// Changes the process environment, so call it first in `main`, before any thread starts.
#[cfg(target_os = "macos")]
pub fn hydrate_login_shell_path() {
    let shell = env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .unwrap_or_else(|| "/bin/zsh".into());
    let mut cmd = std::process::Command::new(shell);
    cmd.arg("-lc")
        .arg(format!("printf \"{PATH_START}%s{PATH_END}\" \"$PATH\""));
    let output = bounded_stdout(cmd, Duration::from_millis(2500)).unwrap_or_default();
    let output = String::from_utf8_lossy(&output);
    let discovered = extract_shell_path(&output).unwrap_or_default();
    let merged = merge_path_entries(
        env::split_paths(discovered)
            .chain(search_dirs())
            .chain(unix_fallback_dirs()),
    );
    if let Ok(path) = env::join_paths(merged) {
        env::set_var("PATH", path);
    }
}
pub fn command(path: &str) -> Command {
    cli_command(resolve(path))
}
pub(crate) fn cli_command(p: PathBuf) -> Command {
    #[cfg(windows)]
    {
        let mut c = if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ps1")) {
            let mut c = Command::new("powershell.exe");
            c.args(["-NoProfile", "-NonInteractive", "-File"]).arg(p);
            c
        } else {
            Command::new(p)
        };
        scrub(&mut c);
        c.creation_flags(0x08000000);
        c
    }
    #[cfg(unix)]
    {
        let path = path_with_parent(&p, &env::var_os("PATH").unwrap_or_default());
        let mut c = Command::new(p);
        scrub(&mut c);
        if let Some(path) = path {
            c.env("PATH", path);
        }
        c.process_group(0);
        c
    }
}
pub(crate) async fn probe(mut cmd: Command) -> Option<String> {
    let out = tokio::time::timeout(
        Duration::from_secs(2),
        cmd.kill_on_drop(true).arg("--version").output(),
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

struct CliCache {
    account_id: String,
    path: PathBuf,
    version: Option<String>,
    models: Vec<CodexModelOption>,
    at: std::time::Instant,
}

impl CliCache {
    fn valid_for(&self, path: &Path) -> bool {
        self.path == path
            && if self.version.is_some() {
                self.at.elapsed() < Duration::from_secs(300) && path.is_file()
            } else {
                self.at.elapsed() < Duration::from_secs(30)
            }
    }
}

pub(crate) fn resolve_agy(custom: &str) -> PathBuf {
    if !custom.trim().is_empty() {
        return custom.trim().into();
    }
    let name = if cfg!(windows) { "agy.exe" } else { "agy" };
    let mut dirs = search_dirs();
    #[cfg(windows)]
    if let Some(dir) = env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(dir).join("agy/bin"));
    }
    dirs.extend(unix_fallback_dirs());
    find_in_dirs(&dirs, &[name]).unwrap_or_else(|| name.into())
}

async fn agy_output(
    account: &ProviderAccount,
    path: &Path,
    arg: &str,
    seconds: u64,
) -> Option<String> {
    let mut cmd = Command::new(path);
    account.apply(&mut cmd).ok()?;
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
    async fn discover_agy(
        &self,
        custom: &str,
        account: &ProviderAccount,
    ) -> (Option<String>, Vec<CodexModelOption>) {
        let path = resolve_agy(custom);
        let mut cache = self.agy_cache.lock().await;
        if let Some(c) = cache
            .as_ref()
            .filter(|c| c.account_id == account.id && c.valid_for(&path))
        {
            return (c.version.clone(), c.models.clone());
        }
        *cache = None;
        let Some(version) = agy_output(account, &path, "--version", 2).await else {
            *cache = Some(CliCache {
                account_id: account.id.clone(),
                path,
                version: None,
                models: vec![],
                at: std::time::Instant::now(),
            });
            return (None, vec![]);
        };
        let mut models = parse_agy_models(
            &agy_output(account, &path, "models", 6)
                .await
                .unwrap_or_default(),
        );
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
        *cache = Some(CliCache {
            account_id: account.id.clone(),
            path,
            version: Some(version.clone()),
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
async fn codex_rpc(path: &str, account: &ProviderAccount, id: u64) -> Option<Value> {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    let mut cmd = command(path);
    account.apply(&mut cmd).ok()?;
    let mut child = cmd
        .arg("app-server")
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // Keep stdin open until stop can terminate the entire CLI wrapper tree.
    let response = tokio::time::timeout(Duration::from_secs(6), async {
        let stdin = child.stdin.as_mut()?;
        let requests = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"sietch","version":"0.1.0"}}}"#, "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"account/read","params":{}}"#, "\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"account/rateLimits/read","params":{}}"#, "\n",
        );
        stdin.write_all(requests.as_bytes()).await.ok()?;
        stdin.flush().await.ok()?;
        let mut lines = BufReader::new(child.stdout.as_mut()?.take(1024 * 1024)).lines();
        while let Some(line) = lines.next_line().await.ok()? {
            let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
            if message["id"] == id {
                return Some(message);
            }
        }
        None
    }).await;
    codex::stop(&mut child).await;
    response.ok().flatten()
}

pub(crate) fn codex_live_usage(response: &Value) -> Option<ProviderUsage> {
    let result = &response["result"];
    let now = chrono::Utc::now().to_rfc3339();
    [
        &result["rateLimits"],
        &result["rateLimitsByLimitId"]["codex"],
    ]
    .into_iter()
    .find_map(|limits| codex_limits(limits, Some(&now)))
}

fn rate_event(line: &[u8]) -> Option<ProviderUsage> {
    if !line.windows(11).any(|w| w == b"rate_limits") {
        return None;
    }
    let v: Value = serde_json::from_slice(line).ok()?;
    if v["type"] != "event_msg" || v["payload"]["type"] != "token_count" {
        return None;
    }
    codex_limits(&v["payload"]["rate_limits"], v["timestamp"].as_str())
}
fn codex_limits(limits: &Value, timestamp: Option<&str>) -> Option<ProviderUsage> {
    let windows: Vec<_> = ["primary", "secondary"]
        .into_iter()
        .filter_map(|id| {
            let w = &limits[id];
            let used_pct = w
                .get("usedPercent")
                .unwrap_or(&w["used_percent"])
                .as_f64()?;
            let window_minutes = w
                .get("windowDurationMins")
                .unwrap_or(&w["window_minutes"])
                .as_u64();
            let label = match window_minutes {
                Some(10080) => "주간 한도".into(),
                Some(m) if m % 60 == 0 => format!("{}시간 한도", m / 60),
                Some(m) => format!("{m}분 한도"),
                None if id == "primary" => "기본 한도".into(),
                None => "추가 한도".into(),
            };
            Some(UsageWindow {
                id: id.into(),
                window_minutes,
                label,
                used_pct,
                remaining_pct: (100. - used_pct).clamp(0., 100.),
                resets_at: w
                    .get("resetsAt")
                    .unwrap_or(&w["resets_at"])
                    .as_i64()
                    .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                    .map(|d| d.to_rfc3339()),
            })
        })
        .collect();
    (!windows.is_empty()).then(|| ProviderUsage {
        provider: AgentProvider::Codex,
        status: "available".into(),
        plan: limits
            .get("planType")
            .unwrap_or(&limits["plan_type"])
            .as_str()
            .map(String::from),
        updated_at: timestamp.map(String::from),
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

impl Settings {
    async fn discover_claude(
        &self,
        custom: &str,
        account: &ProviderAccount,
    ) -> (Option<String>, Vec<CodexModelOption>) {
        let path = resolve_claude(custom);
        let mut cache = self.claude_cache.lock().await;
        if let Some(c) = cache
            .as_ref()
            .filter(|c| c.account_id == account.id && c.valid_for(&path))
        {
            return (c.version.clone(), c.models.clone());
        }
        *cache = None;
        let mut cmd = claude_command(custom);
        if account.apply(&mut cmd).is_err() {
            return (None, claude_models());
        }
        let Some(version) = probe(cmd).await else {
            *cache = Some(CliCache {
                account_id: account.id.clone(),
                path,
                version: None,
                models: claude_models(),
                at: std::time::Instant::now(),
            });
            return (None, claude_models());
        };
        let mut models = probe_claude_models(custom, account)
            .await
            .unwrap_or_default();
        if models.is_empty() {
            models = claude_models();
        }
        *cache = Some(CliCache {
            account_id: account.id.clone(),
            path,
            version: Some(version.clone()),
            models: models.clone(),
            at: std::time::Instant::now(),
        });
        (Some(version), models)
    }
}

async fn probe_claude_models(
    custom: &str,
    account: &ProviderAccount,
) -> Option<Vec<CodexModelOption>> {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let mut cmd = claude_command(custom);
    account.apply(&mut cmd).ok()?;
    let mut child = cmd
        .args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--no-session-persistence",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let result = tokio::time::timeout(Duration::from_secs(6), async {
        let mut stdin = child.stdin.take()?;
        stdin.write_all(b"{\"type\":\"control_request\",\"request_id\":\"1\",\"request\":{\"subtype\":\"initialize\"}}\n").await.ok()?;
        stdin.flush().await.ok()?;
        drop(stdin);

        let mut lines = BufReader::new(child.stdout.take()?).lines();
        while let Some(line) = lines.next_line().await.ok()? {
            if claude_control_response(&line).is_some() {
                return Some(parse_claude_models(&line));
            }
        }
        None
    }).await;
    if !matches!(child.try_wait(), Ok(Some(_))) {
        codex::stop(&mut child).await;
    }
    result.ok().flatten()
}

fn claude_control_response(line: &str) -> Option<Value> {
    let message: Value = serde_json::from_str(line).ok()?;
    (message["type"] == "control_response").then_some(message)
}

pub(crate) fn parse_claude_models(text: &str) -> Vec<CodexModelOption> {
    let Some(message) = text
        .lines()
        .filter_map(claude_control_response)
        .find(|m| m["response"]["subtype"] == "success")
    else {
        return vec![];
    };
    let Some(entries) = message["response"]["response"]["models"].as_array() else {
        return vec![];
    };
    let mut seen = std::collections::HashSet::new();
    let mut models = Vec::new();
    for entry in entries {
        let field = |key: &str| entry[key].as_str().map(str::trim).filter(|s| !s.is_empty());
        let Some(slug) = field("value") else { continue };
        if slug == "default" || entry["overflow"] == true || !seen.insert(slug) {
            continue;
        }
        let name = field("displayName")
            .or_else(|| field("resolvedModel"))
            .unwrap_or(slug);
        let display_name = if name.to_ascii_lowercase().starts_with("claude ") {
            name.to_owned()
        } else {
            format!("Claude {name}")
        };
        let mut efforts = Vec::new();
        if let Some(levels) = entry["supportedEffortLevels"].as_array() {
            for level in levels
                .iter()
                .filter_map(Value::as_str)
                .filter(|e| valid_effort(e))
            {
                if !efforts.contains(&level) {
                    efforts.push(level);
                }
            }
        }
        if efforts.is_empty() && entry["supportsEffort"] != false {
            efforts.extend(["low", "medium", "high"]);
        }
        let default = ["medium", "high"]
            .into_iter()
            .find(|e| efforts.contains(e))
            .or_else(|| efforts.first().copied())
            .unwrap_or_default();
        models.push(CodexModelOption {
            slug: slug.to_owned(),
            display_name,
            default_reasoning_effort: default.to_owned(),
            reasoning_efforts: efforts.into_iter().map(String::from).collect(),
        });
    }
    models
}

fn claude_models() -> Vec<CodexModelOption> {
    ["Opus", "Sonnet", "Haiku"]
        .into_iter()
        .map(|name| CodexModelOption {
            slug: name.to_ascii_lowercase(),
            display_name: format!("Claude {name}"),
            default_reasoning_effort: default_effort(),
            reasoning_efforts: ["low", "medium", "high", "xhigh", "max"]
                .into_iter()
                .take(if name == "Haiku" { 3 } else { 5 })
                .map(String::from)
                .collect(),
        })
        .collect()
}

pub(crate) fn claude_command(custom: &str) -> Command {
    cli_command(resolve_claude(custom))
}
fn scrub(cmd: &mut Command) {
    for key in [
        "OPENAI_API_KEY",
        "GOOGLE_API_KEY",
        "GEMINI_API_KEY",
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "CLAUDE_CODE_OAUTH_TOKEN",
    ] {
        cmd.env_remove(key);
    }
}

pub(crate) fn diagnostic(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .find_map(|line| {
            let lower = line.to_ascii_lowercase();
            if [
                "http:",
                "https:",
                "token",
                "secret",
                "password",
                "bearer",
                "code=",
                "sk-",
                "api key",
                "api_key",
                "authorization:",
            ]
            .iter()
            .any(|key| lower.contains(key))
            {
                return None;
            }
            Some(
                line.split_whitespace()
                    .map(|word| if word.len() > 64 { "[redacted]" } else { word })
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(300)
                    .collect(),
            )
        })
}

pub(crate) fn codex_live_auth(response: &Value) -> Option<ProviderAuthStatus> {
    let result = &response["result"];
    let account = result.get("account")?;
    let mut status = ProviderAuthStatus {
        provider: AgentProvider::Codex,
        ..Default::default()
    };
    if account.is_object() {
        status.logged_in = true;
        status.account = account["email"].as_str().map(String::from).and_then(clean);
        status.plan = account["planType"]
            .as_str()
            .map(String::from)
            .and_then(clean);
        status.method = match account["type"].as_str() {
            Some("apiKey") => Some("api-key".into()),
            Some("chatgpt" | "chatgptAuthTokens") => Some("chatgpt".into()),
            _ => None,
        };
    } else if account.is_null() && result["requiresOpenaiAuth"] == true {
        status.detail = Some("OAuth 로그인이 필요합니다".into());
    } else {
        return None;
    }
    Some(status)
}

pub(crate) fn parse_auth(
    provider: AgentProvider,
    success: bool,
    stdout: &str,
    stderr: &str,
) -> ProviderAuthStatus {
    let mut status = ProviderAuthStatus {
        provider,
        logged_in: success,
        ..Default::default()
    };
    match provider {
        AgentProvider::Claude => {
            let data = serde_json::from_str::<Value>(stdout).unwrap_or_default();
            let field = |k: &str| data[k].as_str().map(String::from).and_then(clean);
            status.logged_in = data["loggedIn"].as_bool().unwrap_or(false);
            status.method = field("authMethod");
            status.account = field("email");
            status.plan = field("planTier").or_else(|| field("subscriptionType"));
            status.expires_at = field("loginExpiresAt");
            if !status.logged_in {
                status.detail = Some("OAuth 로그인이 필요합니다".into());
            }
        }
        AgentProvider::Acp => status.logged_in = false,
        AgentProvider::Codex | AgentProvider::Antigravity => {
            let lines = stdout.lines().chain(stderr.lines());
            let line = lines
                .clone()
                .find(|l| l.contains("Logged in") || l.contains("Signed in"))
                .or_else(|| lines.into_iter().find(|l| !l.trim().is_empty()))
                .unwrap_or("")
                .trim();
            status.detail = diagnostic(line);
            if success {
                let lower = line.to_ascii_lowercase();
                if provider == AgentProvider::Codex {
                    if lower.contains("chatgpt") {
                        status.method = Some("chatgpt".into())
                    } else if lower.contains("api key") {
                        status.method = Some("api-key".into())
                    }
                } else if let Some(rest) = line.strip_prefix("Signed in as ") {
                    status.account = rest
                        .split_whitespace()
                        .next()
                        .map(|s| s.trim_end_matches('.').to_owned());
                    if lower.contains("google") {
                        status.method = Some("google".into());
                    }
                }
            } else if status.detail.is_none() {
                status.detail = Some("OAuth 로그인이 필요합니다".into())
            }
        }
    }
    status
}

#[derive(Clone, Copy)]
enum AuthAction {
    Status,
    Login,
    Logout,
}

pub(crate) async fn capture(
    mut pipe: impl tokio::io::AsyncRead + Unpin,
) -> std::io::Result<String> {
    use tokio::io::AsyncReadExt;
    let mut buf = Vec::new();
    (&mut pipe).take(65536).read_to_end(&mut buf).await?;
    tokio::io::copy(&mut pipe, &mut tokio::io::sink()).await?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

impl Config {
    async fn auth_command(
        &self,
        account: &ProviderAccount,
        action: AuthAction,
    ) -> Result<(bool, String, String)> {
        use std::process::Stdio;
        use AgentProvider::*;
        use AuthAction::*;
        let provider = account.provider;
        let isolated_agy = provider == Antigravity && account.config_dir.is_some();
        if isolated_agy {
            match action {
                Status => anyhow::bail!("보조 계정은 CLI 상태 조회를 지원하지 않습니다. 로그인 후 실행 시 격리 디렉토리를 사용합니다."),
                Logout => anyhow::bail!("Antigravity 보조 계정은 CLI 로그아웃을 지원하지 않습니다. 계정을 삭제해 격리 폴더를 제거하세요."),
                Login => {}
            }
        }
        let (mut cmd, name) = match provider {
            Acp => anyhow::bail!("ACP authentication is managed by the CLI"),
            Claude => (claude_command(&self.claude_path), "Claude"),
            Codex => (command(&self.codex_path), "Codex"),
            Antigravity => (cli_command(resolve_agy(&self.agy_path)), "Antigravity"),
        };
        account.apply(&mut cmd)?;
        let args: &[&str] = match (provider, action) {
            (Acp, _) => unreachable!(),
            (Claude, Status) => &["auth", "status", "--json"],
            (Codex, Status) => &["login", "status"],
            (Antigravity, Status) => &["login", "--status"],
            (Claude, Login) => &["auth", "login", "--claudeai"],
            (Antigravity, Login) if isolated_agy => &["acp", "--login"],
            (_, Login) => &["login"],
            (Claude, Logout) => &["auth", "logout"],
            (_, Logout) => &["logout"],
        };
        cmd.args(args);
        if isolated_agy {
            account.apply_agy_acp(&mut cmd)?;
        }
        let mut child = cmd
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    anyhow::anyhow!("{name} CLI를 찾지 못했습니다")
                } else {
                    anyhow::anyhow!("{name} CLI 실행 실패: {e}")
                }
            })?;
        let out = capture(child.stdout.take().unwrap());
        let err = capture(child.stderr.take().unwrap());
        let (seconds, message) = match action {
            Login => (
                180,
                "로그인 시간이 초과되었습니다. 브라우저에서 인증을 완료한 뒤 다시 시도하세요.",
            ),
            Logout => (10, "로그아웃 시간이 초과되었습니다."),
            Status => (4, "인증 상태 확인 시간이 초과되었습니다."),
        };
        match tokio::time::timeout(Duration::from_secs(seconds), async {
            tokio::try_join!(child.wait(), out, err)
        })
        .await
        {
            Ok(Ok((exit, out, err))) => Ok((exit.success(), out, err)),
            result => {
                codex::stop(&mut child).await;
                match result {
                    Ok(Err(e)) => Err(e.into()),
                    _ => anyhow::bail!(message),
                }
            }
        }
    }
    async fn auth_status(&self, account: &ProviderAccount) -> ProviderAuthStatus {
        let provider = account.provider;
        if provider == AgentProvider::Codex {
            let path = self.codex_path.clone();
            let target = account.clone();
            // Let cleanup finish even if the caller cancels the status request.
            let probe = tokio::spawn(async move { codex_rpc(&path, &target, 2).await });
            if let Ok(Some(response)) = probe.await {
                if let Some(status) = codex_live_auth(&response) {
                    return status;
                }
            }
        }
        match self.auth_command(account, AuthAction::Status).await {
            Ok((success, out, err)) => parse_auth(provider, success, &out, &err),
            Err(e) => ProviderAuthStatus {
                provider,
                detail: Some(e.to_string()),
                ..Default::default()
            },
        }
    }
}
const CLAUDE_USAGE: &str = "claude_usage.json";

#[cfg(test)]
mod path_tests {
    use super::*;

    #[test]
    fn extracts_path_from_noisy_shell_output() {
        let wrap = |p: &str| format!("{PATH_START}{p}{PATH_END}");
        assert_eq!(extract_shell_path(&wrap("/a:/b")), Some("/a:/b"));
        let noisy = format!("Welcome!\nPATH=/bad\n{}\nbye /worse", wrap("/a b:/c"));
        assert_eq!(extract_shell_path(&noisy), Some("/a b:/c"));
        for bad in [
            String::new(),
            "/usr/bin:/bin".into(),
            format!("{PATH_START}/a"),
            format!("/a{PATH_END}"),
            format!("{PATH_END}/a{PATH_START}"),
            wrap(""),
        ] {
            assert_eq!(extract_shell_path(&bad), None, "{bad}");
        }
    }

    #[test]
    fn merges_path_entries_in_priority_order() {
        // Unix literals are not absolute on Windows, so build paths from a real directory.
        let root = env::temp_dir();
        let [a, b, c] = ["a", "b", "c"].map(|n| root.join(n));
        let entries = [
            b.clone(),
            PathBuf::new(),
            a.clone(),
            "relative/bin".into(),
            b.clone(),
            c.clone(),
            a.clone(),
        ];
        assert_eq!(merge_path_entries(entries), [b, a, c]);
    }

    #[test]
    fn finds_binaries_in_path_before_fallbacks() {
        let root = tempfile::tempdir().unwrap();
        let path_dir = root.path().join("path");
        let fallbacks = fallback_dirs_for(Some(root.path()));
        assert_eq!(
            fallbacks,
            [
                root.path().join(".local/bin"),
                "/opt/homebrew/bin".into(),
                "/usr/local/bin".into()
            ]
        );
        let mut dirs = vec![path_dir.clone()];
        dirs.extend(fallbacks);
        let name = "sietch-test-cli";
        assert_eq!(find_in_dirs(&dirs, &[name]), None);
        for dir in [&dirs[1], &path_dir] {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join(name), "").unwrap();
            assert_eq!(
                find_in_dirs(&dirs, &["missing", name]),
                Some(dir.join(name))
            );
        }
    }

    #[test]
    fn resolvers_keep_custom_paths() {
        assert_eq!(resolve_agy(" /custom/agy "), PathBuf::from("/custom/agy"));
        assert_eq!(resolve("/custom/codex"), PathBuf::from("/custom/codex"));
        assert_eq!(resolve_claude(" /c/claude "), PathBuf::from("/c/claude"));
    }

    #[test]
    fn child_path_gains_the_executable_directory_once() {
        let root = env::temp_dir();
        let [bin, other] = ["node-bin", "other"].map(|n| root.join(n));
        let path = env::join_paths([&other]).unwrap();
        let child = path_with_parent(&bin.join("codex"), &path).unwrap();
        assert!(env::split_paths(&child).eq([bin.clone(), other]));
        assert_eq!(path_with_parent(&bin.join("codex"), &child), None);
        assert_eq!(path_with_parent(Path::new("codex"), &path), None);
    }

    #[test]
    fn shell_probe_is_bounded() {
        let shell = |script: &str| {
            let (exe, flag) = if cfg!(windows) {
                ("cmd.exe", "/C")
            } else {
                ("/bin/sh", "-c")
            };
            let mut cmd = std::process::Command::new(exe);
            cmd.args([flag, script]);
            cmd
        };
        let out = bounded_stdout(shell("echo ok"), Duration::from_secs(20)).unwrap();
        assert_eq!(String::from_utf8_lossy(&out).trim(), "ok");
        // Spawned directly on Windows, where killing cmd.exe would orphan its child.
        let slow = if cfg!(windows) {
            let mut cmd = std::process::Command::new("ping");
            cmd.args(["-n", "30", "127.0.0.1"]);
            cmd
        } else {
            shell("sleep 30")
        };
        let start = std::time::Instant::now();
        assert!(bounded_stdout(slow, Duration::from_millis(200)).is_none());
        assert!(start.elapsed() < Duration::from_secs(15));
    }
}

#[test]
fn delegation_migration_and_legacy_patches() {
    use DelegationMode::*;
    let profiles = serde_json::json!([{"id":"x","name":"X","provider":"codex","model":"m","accessMode":"plan","reasoningEffort":"high"}]);
    for (value, expected) in [
        (serde_json::json!({}), Off),
        (serde_json::json!({"harness":{"includeSwarm":true}}), Off),
        (serde_json::json!({"agentProfiles":profiles}), Available),
        (
            serde_json::json!({"agentProfiles":profiles,"harness":{"includeSwarm":false}}),
            Off,
        ),
        (
            serde_json::json!({"agentProfiles":profiles,"harness":{"includeSwarm":true}}),
            Available,
        ),
        (
            serde_json::json!({"harness":{"delegation":"orchestrator","includeSwarm":false}}),
            Orchestrator,
        ),
        (
            serde_json::json!({"agentProfiles":profiles,"harness":{"delegation":"off","includeSwarm":true}}),
            Off,
        ),
    ] {
        let mut cfg: Config = serde_json::from_value(value).unwrap();
        assert_eq!(cfg.harness.delegation, expected);
        assert_eq!(cfg.harness.include_swarm, expected != Off);
        cfg.harness.include_swarm = expected == Off;
        assert_eq!(
            serde_json::to_value(cfg).unwrap()["harness"]["includeSwarm"],
            expected != Off
        );
    }
    let tmp = tempfile::tempdir().unwrap();
    fs::write(
        tmp.path().join("settings.json"),
        r#"{"spacesRoot":"saved"}"#,
    )
    .unwrap();
    let settings = Settings::new(tmp.path().into());
    for enabled in [true, false] {
        settings
            .update(
                serde_json::from_value(serde_json::json!({"harness":{"includeSwarm":enabled}}))
                    .unwrap(),
            )
            .unwrap();
        let cfg = settings.config().unwrap();
        assert_eq!(cfg.spaces_root, "saved");
        assert_eq!(
            cfg.harness.delegation,
            if enabled { Available } else { Off }
        );
    }
}

#[test]
fn legacy_hidden_settings_reset_and_visible_patches_merge() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let settings = Settings::new(dir.path().into());
    let path = dir.path().join("settings.json");
    let legacy = json!({
        "harness": {
            "isolateCli": false, "includeBridgeGuide": false, "includePlugins": false,
            "includeSkills": false, "corePromptOverride": "original", "autoAiTitle": true,
            "delegation": "available"
        },
        "customHarnessPrompt": "workspace",
        "contextGuard": {
            "enabled": false, "idleMinutes": 1, "claudeIdleMinutes": 2, "maxIdleMinutes": 3,
            "minIdleTokens": 4, "hardCapTokens": 5, "cooldownMinutes": 6
        }
    });
    fs::write(&path, legacy.to_string()).unwrap();
    let check = |c: &Config, enabled| {
        let h = &c.harness;
        assert!(h.isolate_cli && h.include_bridge_guide && h.include_plugins && h.include_skills);
        assert!(h.auto_ai_title && h.include_swarm);
        assert_eq!(c.custom_harness_prompt, "workspace");
        assert_eq!(
            json!(c.context_guard),
            json!(ContextGuardConfig {
                enabled,
                ..Default::default()
            })
        );
    };
    let c = settings.config().unwrap();
    check(&c, false);
    assert_eq!(c.harness.core_prompt_override, "original");
    assert_eq!(c.harness.delegation, DelegationMode::Available);
    let patch = |v| settings.update(serde_json::from_value(v).unwrap()).unwrap();
    let mut guard = legacy["contextGuard"].clone();
    guard["enabled"] = json!(true);
    patch(
        json!({"harness":{"delegation":"orchestrator","isolateCli":false,
        "includeBridgeGuide":false,"includePlugins":false,"includeSkills":false},
        "contextGuard":guard}),
    );
    let saved: Config = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    check(&saved, true);
    assert_eq!(saved.harness.core_prompt_override, "original");
    patch(json!({"harness":{"corePromptOverride":""}}));
    let c = settings.config().unwrap();
    check(&c, true);
    assert_eq!(c.harness.delegation, DelegationMode::Orchestrator);
    assert!(c.harness.core_prompt_override.is_empty());
}
