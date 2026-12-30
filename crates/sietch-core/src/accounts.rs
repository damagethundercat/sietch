use super::*;
use anyhow::ensure;
use uuid::Uuid;
use AgentProvider::*;

#[test]
fn global_skill_exclusions_are_per_file() {
    let dir = tempfile::tempdir().unwrap();
    let skill = dir
        .path()
        .join(".agents")
        .join("skills")
        .join("collection")
        .join("sample")
        .join("SKILL.md");
    fs::create_dir_all(skill.parent().unwrap()).unwrap();
    fs::write(&skill, "do not import this text").unwrap();
    let config = isolated_codex_config(dir.path()).unwrap();
    assert!(config.contains(&serde_json::to_string(&skill).unwrap()));
    assert!(config.contains("enabled = false") && !config.contains("do not import"));
    assert!(config.contains("[sandbox_workspace_write]\nnetwork_access = true"));
    #[cfg(windows)]
    assert!(config.contains("[windows]\nsandbox = \"unelevated\""));
}
fn prefix(provider: AgentProvider) -> &'static str {
    match provider {
        Codex => "codex",
        Claude => "claude",
        Antigravity => "antigravity",
        Acp => "acp",
    }
}
pub(super) fn seed() -> Vec<ProviderAccount> {
    [Codex, Claude, Antigravity, Acp]
        .into_iter()
        .map(|provider| ProviderAccount {
            id: format!("{}-default", prefix(provider)),
            provider,
            label: "기본 계정".into(),
            config_dir: None,
            is_default: Some(true),
            enabled: true,
        })
        .collect()
}
impl Config {
    pub(super) fn normalize(&mut self) -> Result<()> {
        let mut ids = std::collections::HashSet::new();
        for a in &mut self.accounts {
            ensure!(
                !a.id.is_empty()
                    && a.id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                    && ids.insert(a.id.to_ascii_lowercase()),
                "Invalid account ID"
            );
            if a.config_dir.as_deref().is_some_and(|d| d.trim().is_empty()) {
                a.config_dir = None;
            }
        }
        for seed in seed() {
            let p = seed.provider;
            let mut group = self
                .accounts
                .iter_mut()
                .filter(|a| a.provider == p)
                .collect::<Vec<_>>();
            if group.is_empty() {
                ensure!(!ids.contains(&seed.id), "Duplicate account ID");
                self.accounts.push(seed);
                continue;
            }
            let idx = group
                .iter()
                .position(|a| a.is_default == Some(true))
                .unwrap_or(0);
            for (i, a) in group.iter_mut().enumerate() {
                a.is_default = Some(i == idx);
            }
        }
        Ok(())
    }
    pub(crate) fn default_account(&self, p: AgentProvider) -> &ProviderAccount {
        self.accounts
            .iter()
            .find(|a| a.provider == p && a.is_default == Some(true))
            .expect("normalized provider")
    }
    fn account(&self, id: &str) -> Result<&ProviderAccount> {
        self.accounts
            .iter()
            .find(|a| a.id == id)
            .context("Unknown account")
    }
}
// On Windows Codex also discovers the OS profile's .agents tree independently
// of CODEX_HOME, HOME and USERPROFILE. Directory exclusions do not match skills.
fn isolated_codex_config(profile: &Path) -> Result<String> {
    // Enable workspace-write localhost bridge access and Windows unelevated sandbox
    // so Codex does not downgrade Auto/AcceptEdits threads to readOnly when isolated.
    let mut config = String::from(
        "project_doc_max_bytes = 0\n[memories]\nuse_memories = false\n[features]\napps = false\nplugins = false\n[sandbox_workspace_write]\nnetwork_access = true\n",
    );
    #[cfg(windows)]
    config.push_str("[windows]\nsandbox = \"unelevated\"\n");
    let root = profile.join(".agents").join("skills");
    if !root.try_exists()? {
        return Ok(config);
    }
    let mut dirs = vec![root];
    let mut seen = std::collections::HashSet::new();
    while let Some(dir) = dirs.pop() {
        if !seen.insert(fs::canonicalize(&dir)?) {
            continue;
        }
        ensure!(seen.len() <= 4096, "Too many external skill directories");
        let skill = dir.join("SKILL.md");
        if skill.is_file() {
            let path = serde_json::to_string(&skill)?;
            config.push_str(&format!(
                "[[skills.config]]\npath = {path}\nenabled = false\n"
            ));
            continue;
        }
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                dirs.push(path);
            }
        }
    }
    Ok(config)
}

impl ProviderAccount {
    pub(crate) fn codex_home(&self) -> Option<PathBuf> {
        self.config_dir
            .as_ref()
            .map(PathBuf::from)
            .or_else(codex_home)
    }
    pub(crate) fn apply_agent(&self, cmd: &mut Command, root: &Path, isolate: bool) -> Result<()> {
        if !isolate || self.provider != Codex {
            return self.apply(cmd);
        }
        scrub(cmd);
        let src = self.codex_home().context("Missing Codex home")?;
        ensure!(
            !self.id.is_empty()
                && self
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c)),
            "Invalid account key"
        );
        let mut home = root.to_owned();
        for part in ["runtime", "codex-isolated", &self.id] {
            home.push(part);
            fs::create_dir_all(&home)?;
            let meta = fs::symlink_metadata(&home)?;
            ensure!(meta.is_dir() && !meta.is_symlink(), "Unsafe isolated home");
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                ensure!(meta.file_attributes() & 0x400 == 0, "Unsafe isolated home");
            }
        }
        ensure!(
            src.canonicalize().ok() != Some(home.canonicalize()?),
            "Account points to isolated home"
        );
        let auth = home.join("auth.json");
        match fs::read(src.join("auth.json")) {
            Ok(data) => atomic(&auth, &data)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => remove_file(auth)?,
            Err(e) => return Err(e.into()),
        }
        let config = isolated_codex_config(&env::home_dir().context("Missing user home")?)?;
        atomic(&home.join("config.toml"), config.as_bytes())?;
        cmd.env("CODEX_HOME", &home)
            .env("HOME", &home)
            .env("USERPROFILE", &home);
        Ok(())
    }
    pub(crate) fn apply(&self, cmd: &mut Command) -> Result<()> {
        scrub(cmd);
        if let Some(d) = &self.config_dir {
            let key = match self.provider {
                Codex => "CODEX_HOME",
                Claude => "CLAUDE_CONFIG_DIR",
                Antigravity | Acp => return Ok(()),
            };
            fs::create_dir_all(d)?;
            cmd.env(key, d);
        }
        Ok(())
    }
    pub(crate) fn apply_agy_acp(&self, cmd: &mut Command) -> Result<()> {
        if let (Antigravity, Some(d)) = (self.provider, &self.config_dir) {
            for (flag, name) in [("--gemini-dir", "gemini"), ("--app-data-dir", "app")] {
                let dir = Path::new(d).join(name);
                fs::create_dir_all(&dir)?;
                cmd.arg(flag).arg(dir);
            }
        }
        Ok(())
    }
    fn cache(&self) -> String {
        format!("claude_usage_{}.json", self.id)
    }
}
fn parse_claude_usage(body: &Value) -> Option<ProviderUsage> {
    let mut windows = Vec::new();
    for (id, label, minutes) in [
        ("five_hour", "5시간 한도", 300),
        ("seven_day", "주간 한도", 10080),
    ] {
        let w = &body[id];
        // OAuth reports percentage points, unlike the CLI's fractional rate_limit_event.
        let Some(pct) = w["utilization"].as_f64() else {
            continue;
        };
        let used_pct = pct.clamp(0., 100.);
        windows.push(UsageWindow {
            id: id.into(),
            label: label.into(),
            window_minutes: Some(minutes),
            used_pct,
            remaining_pct: (100. - used_pct).clamp(0., 100.),
            resets_at: w["resets_at"]
                .as_str()
                .filter(|s| chrono::DateTime::parse_from_rfc3339(s).is_ok())
                .map(str::to_owned),
        });
    }
    (!windows.is_empty()).then(|| ProviderUsage {
        provider: Claude,
        status: "available".into(),
        windows,
        updated_at: Some(chrono::Utc::now().to_rfc3339()),
        ..Default::default()
    })
}

fn live_claude_usage(a: &ProviderAccount, base: &str) -> Option<ProviderUsage> {
    let dir = a
        .config_dir
        .as_ref()
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|home| home.join(".claude")))?;
    let raw = match fs::read(dir.join(".credentials.json")) {
        Ok(bytes) => bytes,
        #[cfg(target_os = "macos")]
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound
                && a.config_dir.is_none()
                && a.is_default == Some(true) =>
        {
            crate::codex::probe_command(
                std::process::Command::new("/usr/bin/security"),
                &[
                    "find-generic-password",
                    "-s",
                    "Claude Code-credentials",
                    "-w",
                ],
                Duration::from_secs(2),
            )?
            .into_bytes()
        }
        Err(_) => return None,
    };
    let credentials: Value = serde_json::from_slice(&raw).ok()?;
    let oauth = &credentials["claudeAiOauth"];
    if oauth["expiresAt"]
        .as_i64()
        .is_some_and(|ms| ms <= chrono::Utc::now().timestamp_millis())
    {
        return None;
    }
    let token = oauth["accessToken"].as_str()?.trim();
    if token.is_empty() {
        return None;
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?
        .block_on(async {
            let client = reqwest::Client::builder()
                .timeout(Duration::from_secs(6))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .ok()?;
            let response = client
                .get(format!("{base}/api/oauth/usage"))
                .bearer_auth(token)
                .header("anthropic-beta", "oauth-2025-04-20")
                .header("User-Agent", "claude-code/2.1.0")
                .header("Accept", "application/json")
                .send()
                .await
                .ok()?;
            if !response.status().is_success() {
                return None;
            }
            parse_claude_usage(&response.json().await.ok()?)
        })
}

fn remove_file(path: PathBuf) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}
impl Settings {
    fn edit(&self, f: impl FnOnce(&mut Config) -> Result<()>) -> Result<()> {
        let _guard = self.lock.lock().unwrap();
        let mut c = self.config()?;
        let old = c.default_account(Claude).clone();
        f(&mut c)?;
        c.normalize()?;
        if old.id != c.default_account(Claude).id {
            let legacy = self.dir.join(CLAUDE_USAGE);
            if legacy.try_exists()? && !self.dir.join(old.cache()).try_exists()? {
                fs::rename(legacy, self.dir.join(old.cache()))?;
            } else {
                remove_file(legacy)?;
            }
        }
        self.save(self.config_name()?, &c)
    }
    pub fn add_account(&self, provider: AgentProvider, label: String) -> Result<()> {
        let label = clean(label).context("Missing account label")?;
        self.edit(|c| {
            let id = format!(
                "{}-{}",
                prefix(provider),
                &Uuid::new_v4().simple().to_string()[..8]
            );
            let root = self.dir.join("accounts");
            fs::create_dir_all(&root)?;
            ensure!(
                root.canonicalize()? == self.dir.canonicalize()?.join("accounts"),
                "Unsafe account directory"
            );
            let dir = root.join(&id);
            fs::create_dir(&dir)?;
            c.accounts.push(ProviderAccount {
                id,
                provider,
                label,
                config_dir: Some(dir.to_string_lossy().into_owned()),
                enabled: true,
                is_default: Some(false),
            });
            Ok(())
        })
    }
    pub fn update_account(
        &self,
        id: &str,
        label: Option<String>,
        enabled: Option<bool>,
        is_default: Option<bool>,
    ) -> Result<()> {
        self.edit(|c| {
            let p = c.account(id)?.provider;
            let promote = match is_default {
                Some(true) => Some(id.to_owned()),
                Some(false) if c.default_account(p).id == id => c
                    .accounts
                    .iter()
                    .find(|a| a.provider == p && a.id != id)
                    .map(|a| a.id.clone()),
                _ => None,
            };
            for a in c.accounts.iter_mut().filter(|a| a.provider == p) {
                if a.id == id {
                    if let Some(l) = label.clone() {
                        a.label = clean(l).context("Missing account label")?;
                    }
                    if let Some(v) = enabled {
                        a.enabled = v;
                    }
                }
                if let Some(target) = &promote {
                    a.is_default = Some(&a.id == target);
                    if &a.id == target {
                        a.enabled = true;
                    }
                }
            }
            Ok(())
        })
    }
    pub fn remove_account(&self, id: &str) -> Result<()> {
        let mut removed = None;
        self.edit(|c| {
            let a = c.account(id)?.clone();
            c.accounts.retain(|x| x.id != id);
            let first = c
                .accounts
                .iter_mut()
                .find(|x| x.provider == a.provider)
                .context("Cannot remove last provider account")?;
            if a.is_default == Some(true) {
                first.is_default = Some(true);
                first.enabled = true;
            }
            for p in &mut c.agent_profiles {
                if p.account_id.as_deref() == Some(id) {
                    p.account_id = None;
                }
            }
            removed = Some(a);
            Ok(())
        })?;
        let a = removed.unwrap();
        remove_file(self.dir.join(a.cache()))?;
        let dir = self.dir.join("accounts").join(id);
        if a.config_dir.as_deref().map(Path::new) == Some(dir.as_path())
            && dir.try_exists()?
            && dir.canonicalize()? == self.dir.canonicalize()?.join("accounts").join(id)
            && !dir.is_symlink()
        {
            fs::remove_dir_all(dir)?;
        }
        Ok(())
    }
    pub fn upsert_profile(&self, mut profile: AgentProfile) -> Result<()> {
        profile.name = clean(profile.name).context("Missing profile name")?;
        profile.reasoning_effort = profile.reasoning_effort.trim().into();
        ensure!(
            valid_effort(&profile.reasoning_effort),
            "Invalid reasoning effort"
        );
        if profile.id.trim().is_empty() {
            profile.id = Uuid::new_v4().to_string();
        }
        profile.system_prompt = profile
            .system_prompt
            .and_then(clean)
            .map(|s| s.chars().take(4000).collect());
        profile.account_id = profile.account_id.and_then(clean);
        self.edit(|c| {
            if profile.provider == Acp {
                crate::acp_registry::selected(
                    c,
                    profile
                        .acp_provider_id
                        .as_deref()
                        .unwrap_or(&c.acp_provider_id),
                )?;
            } else {
                profile.acp_provider_id = None;
            }
            if let Some(id) = &profile.account_id {
                ensure!(
                    c.account(id)?.provider == profile.provider,
                    "Account provider mismatch"
                );
            }
            if let Some(p) = c.agent_profiles.iter_mut().find(|p| p.id == profile.id) {
                *p = profile;
            } else {
                c.agent_profiles.push(profile);
            }
            Ok(())
        })
    }
    pub fn delete_profile(&self, id: &str) -> Result<()> {
        self.edit(|c| {
            c.agent_profiles.retain(|p| p.id != id);
            if c.default_profile_id.as_deref() == Some(id) {
                c.default_profile_id = None;
            }
            Ok(())
        })
    }
}

impl Settings {
    pub(crate) fn record_usage(&self, a: &ProviderAccount, u: &ProviderUsage) -> Result<()> {
        let _guard = self.lock.lock().unwrap();
        let cfg = self.config()?;
        let current = cfg.account(&a.id)?;
        self.save(&current.cache(), u)?;
        if current.is_default == Some(true) {
            self.save(CLAUDE_USAGE, u)?;
        }
        Ok(())
    }
    fn claude_usage(&self, a: &ProviderAccount, base: Option<&str>) -> Option<ProviderUsage> {
        if let Some(usage) = base.and_then(|url| live_claude_usage(a, url)) {
            let _ = self.record_usage(a, &usage);
            return Some(usage);
        }
        let mut file = a.cache();
        if a.is_default == Some(true) && !self.dir.join(&file).exists() {
            file = CLAUDE_USAGE.into();
        }
        let mut usage = self
            .load::<ProviderUsage>(&file)
            .ok()
            .filter(|u| u.provider == Claude && !u.windows.is_empty())?;
        let now = chrono::Utc::now();
        for w in &mut usage.windows {
            if w.resets_at
                .as_deref()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .is_some_and(|t| t <= now)
            {
                w.used_pct = 0.;
                w.remaining_pct = 100.;
                w.resets_at = None;
            }
        }
        Some(usage)
    }
    pub(crate) fn account_usage(&self, c: &Config, a: &ProviderAccount) -> ProviderUsage {
        let note = match a.provider {
            Acp => "ACP 사용량 조회는 CLI에서 관리합니다.",
            Codex => "최근 Codex 세션에서 한도 정보를 찾지 못했습니다. Codex로 작업한 뒤 다시 확인하세요.",
            Claude => "최근 Claude 실행에서 한도 정보를 찾지 못했습니다. Claude로 한 번 작업한 뒤 다시 확인하세요.",
            Antigravity => "AGY 사용량을 확인할 수 없습니다. CLI 설치, 로그인 및 네트워크 상태를 확인하세요.",
        };
        let value = match a.provider {
            Acp => None,
            Codex => tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .ok()
                .and_then(|runtime| runtime.block_on(codex_rpc(&c.codex_path, a, 3)))
                .as_ref()
                .and_then(codex_live_usage)
                .or_else(|| {
                    a.codex_home()
                        .and_then(|d| codex_usage(&d.join("sessions")))
                }),
            // Unit tests opt into live requests only with isolated credentials and a mock URL.
            Claude => self.claude_usage(a, (!cfg!(test)).then_some("https://api.anthropic.com")),
            Antigravity => {
                if a.config_dir.is_some() {
                    return unavailable(
                        Antigravity,
                        "Antigravity 보조 계정은 CLI 개별 사용량 조회를 지원하지 않습니다.",
                    );
                }
                let mut cmd = cli_command(resolve_agy(&c.agy_path));
                let out = a.apply(&mut cmd).ok().and_then(|_| {
                    crate::codex::probe_command(
                        cmd.into_std(),
                        &["usage", "--json"],
                        Duration::from_secs(12),
                    )
                });
                out.as_deref().and_then(parse_agy_usage)
            }
        };
        value.unwrap_or_else(|| unavailable(a.provider, note))
    }
    pub fn usage(&self) -> UsageSnapshot {
        let c = self.config().unwrap_or_default();
        let get = |p| self.account_usage(&c, c.default_account(p));
        std::thread::scope(|scope| {
            let scan = scope.spawn(|| get(Codex));
            UsageSnapshot {
                antigravity: get(Antigravity),
                claude: get(Claude),
                codex: scan.join().unwrap(),
            }
        })
    }
    pub fn get_accounts_usage(&self) -> Vec<ProviderAccountUsage> {
        let c = self.config().unwrap_or_default();
        std::thread::scope(|scope| {
            let probes: Vec<_> = c
                .accounts
                .iter()
                .map(|a| {
                    scope.spawn(|| ProviderAccountUsage {
                        account_id: a.id.clone(),
                        label: a.label.clone(),
                        usage: self.account_usage(&c, a),
                    })
                })
                .collect();
            probes
                .into_iter()
                .map(|probe| probe.join().unwrap())
                .collect()
        })
    }
    pub async fn get_accounts_auth(&self) -> Vec<ProviderAccountAuthStatus> {
        let c = std::sync::Arc::new(self.config().unwrap_or_default());
        let handles: Vec<_> = c
            .accounts
            .iter()
            .cloned()
            .map(|a| {
                let cfg = c.clone();
                tokio::spawn(async move {
                    ProviderAccountAuthStatus {
                        auth: cfg.auth_status(&a).await,
                        account_id: a.id,
                        label: a.label,
                    }
                })
            })
            .collect();
        let mut result = vec![];
        for h in handles {
            if let Ok(v) = h.await {
                result.push(v);
            }
        }
        result
    }
    pub async fn provider_auth(&self) -> ProviderAuthSnapshot {
        let cfg = self.config().unwrap_or_default();
        let (codex, antigravity, claude) = tokio::join!(
            cfg.auth_status(cfg.default_account(AgentProvider::Codex)),
            cfg.auth_status(cfg.default_account(AgentProvider::Antigravity)),
            cfg.auth_status(cfg.default_account(AgentProvider::Claude))
        );
        ProviderAuthSnapshot {
            codex,
            antigravity,
            claude,
        }
    }
    pub async fn login_provider_oauth(&self, p: AgentProvider) -> Result<ProviderAuthStatus> {
        let id = self.config()?.default_account(p).id.clone();
        Ok(self.login_account_oauth(&id).await?.auth)
    }
    pub async fn login_account_oauth(&self, id: &str) -> Result<ProviderAccountAuthStatus> {
        self.change_auth(id, AuthAction::Login).await
    }
    pub async fn logout_provider_oauth(&self, p: AgentProvider) -> Result<ProviderAuthStatus> {
        let id = self.config()?.default_account(p).id.clone();
        Ok(self.logout_account_oauth(&id).await?.auth)
    }
    pub async fn logout_account_oauth(&self, id: &str) -> Result<ProviderAccountAuthStatus> {
        self.change_auth(id, AuthAction::Logout).await
    }
    async fn change_auth(&self, id: &str, action: AuthAction) -> Result<ProviderAccountAuthStatus> {
        let cfg = self.config()?;
        let a = cfg.account(id)?;
        let (success, out, err) = cfg.auth_command(a, action).await?;
        if !success {
            let label = if matches!(action, AuthAction::Login) {
                "로그인"
            } else {
                "로그아웃"
            };
            let detail = diagnostic(&err)
                .or_else(|| diagnostic(&out))
                .unwrap_or_else(|| "CLI 인증 설정을 확인하세요.".into());
            anyhow::bail!("{label} 실패: {detail}")
        }

        if a.provider == Claude && matches!(action, AuthAction::Logout) {
            let _guard = self.lock.lock().unwrap();
            remove_file(self.dir.join(a.cache()))?;
            if self.config()?.default_account(Claude).id == id {
                remove_file(self.dir.join(CLAUDE_USAGE))?;
            }
        }
        Ok(ProviderAccountAuthStatus {
            auth: cfg.auth_status(a).await,
            account_id: id.into(),
            label: a.label.clone(),
        })
    }
}

#[cfg(test)]
mod claude_usage_tests {
    use super::*;
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    #[test]
    fn oauth_percentages_are_not_fractions() {
        let u = parse_claude_usage(&json!({
            "five_hour": {"utilization": 0.35, "resets_at": null},
            "seven_day": {"utilization": 107},
            "seven_day_sonnet": null
        }))
        .unwrap();
        assert_eq!(u.windows.len(), 2);
        let [short, week] = &u.windows[..] else {
            unreachable!()
        };
        assert_eq!((short.used_pct, short.remaining_pct), (0.35, 99.65));
        assert_eq!(short.window_minutes, Some(300));
        assert_eq!(short.resets_at, None);
        assert_eq!((week.used_pct, week.remaining_pct), (100., 0.));
        assert_eq!(week.window_minutes, Some(10080));
        let u =
            parse_claude_usage(&json!({"five_hour":null,"seven_day":{"utilization":-2}})).unwrap();
        assert_eq!(u.windows.len(), 1);
        assert_eq!(u.windows[0].used_pct, 0.);
        assert!(
            parse_claude_usage(&json!({"five_hour":{"utilization":null},"seven_day":null}))
                .is_none()
        );
    }

    #[test]
    fn live_usage_refreshes_cache_and_failure_clears_only_expired_windows() {
        let temp = tempfile::tempdir().unwrap();
        let settings = Settings::new(temp.path().into());
        let mut account = settings.config().unwrap().default_account(Claude).clone();
        account.config_dir = Some(temp.path().to_string_lossy().into_owned());
        let file = temp.path().join(".credentials.json");
        let credentials = |expires| {
            json!({"claudeAiOauth":{"accessToken":"mock-only","expiresAt":expires}}).to_string()
        };
        fs::write(&file, credentials(i64::MAX)).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for status in ["200 OK", "503 Service Unavailable"] {
                let (mut socket, _) = listener.accept().unwrap();
                let request = BufReader::new(&socket)
                    .lines()
                    .map(Result::unwrap)
                    .take_while(|line| !line.is_empty())
                    .collect::<Vec<_>>();
                assert_eq!(request[0], "GET /api/oauth/usage HTTP/1.1");
                for header in [
                    "authorization: Bearer mock-only",
                    "anthropic-beta: oauth-2025-04-20",
                    "user-agent: claude-code/2.1.0",
                    "accept: application/json",
                ] {
                    assert!(request.iter().any(|h| h.eq_ignore_ascii_case(header)));
                }
                let body = r#"{"five_hour":{"utilization":53,"resets_at":"2000-01-01T00:00:00Z"},"seven_day":{"utilization":17.5,"resets_at":"2999-01-01T00:00:00+09:00"}}"#;
                write!(
                    socket,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let get = || settings.claude_usage(&account, Some(&base)).unwrap();
        let live = get();
        assert_eq!(live.windows[0].used_pct, 53.);
        let cache = fs::read_to_string(temp.path().join(account.cache())).unwrap();
        assert!(!cache.contains("mock-only"));
        assert_eq!(serde_json::from_str::<Value>(&cache).unwrap(), json!(live));
        let cached = get();
        server.join().unwrap();
        let w = &cached.windows[0];
        assert_eq!(
            (w.used_pct, w.remaining_pct, &w.resets_at),
            (0., 100., &None)
        );
        assert_eq!(json!(cached.windows[1]), json!(live.windows[1]));
        fs::write(&file, credentials(1)).unwrap();
        assert!(live_claude_usage(&account, &base).is_none());
    }
}
