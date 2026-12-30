//! User-configured ACP executables. Only validated specs reach a process builder.
use crate::{
    settings::{self, Config},
    AcpProviderSpec, AcpProviderStatus,
};
use anyhow::{ensure, Context, Result};
use std::{
    collections::HashSet,
    env,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tokio::{sync::Mutex, task::JoinSet};

pub fn builtins() -> Vec<AcpProviderSpec> {
    [
        (
            "opencode",
            "OpenCode",
            "opencode",
            Some("acp"),
            "https://opencode.ai",
        ),
        (
            "pi",
            "Pi",
            "pi-acp",
            None,
            "https://github.com/badlogic/pi-mono",
        ),
        (
            "gemini-cli",
            "Gemini CLI",
            "gemini",
            Some("--experimental-acp"),
            "https://github.com/google-gemini/gemini-cli",
        ),
    ]
    .into_iter()
    .map(|(id, name, command, arg, homepage)| AcpProviderSpec {
        id: id.into(),
        name: name.into(),
        command: command.into(),
        args: arg.into_iter().map(String::from).collect(),
        homepage: Some(homepage.into()),
        env: Default::default(),
        default_model: None,
        builtin: true,
    })
    .collect()
}

pub fn merged(custom: &[AcpProviderSpec]) -> Result<Vec<AcpProviderSpec>> {
    ensure!(custom.len() <= 32, "At most 32 custom ACP providers");
    let mut seen = HashSet::new();
    let mut specs = builtins();
    for entry in custom {
        let id = &entry.id;
        ensure!(
            (1..=48).contains(&id.len())
                && id.bytes().enumerate().all(|(i, b)| b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || (i > 0 && matches!(b, b'_' | b'-'))),
            "Invalid ACP provider ID"
        );
        ensure!(seen.insert(id), "Duplicate ACP provider ID: {id}");
        ensure!(
            !entry.name.trim().is_empty() && entry.name.chars().count() <= 60,
            "Invalid ACP provider name"
        );
        ensure!(
            !entry.command.trim().is_empty()
                && !entry.command.contains(['\0', '\r', '\n'])
                && entry.args.iter().all(|a| !a.contains('\0')),
            "Invalid ACP command"
        );
        for (key, value) in &entry.env {
            let k = key.to_ascii_uppercase();
            ensure!(
                !k.is_empty()
                    && !k.contains(['=', '\0'])
                    && !k.starts_with("SIETCH_")
                    && k != "PATH"
                    && !value.contains('\0'),
                "Invalid or reserved ACP environment variable"
            );
        }
        let mut spec = entry.clone();
        spec.command = spec.command.trim().into();
        if let Some(base) = specs.iter_mut().find(|s| s.id == *id) {
            spec.builtin = true;
            spec.homepage = spec.homepage.or_else(|| base.homepage.clone());
            *base = spec;
        } else {
            spec.builtin = false;
            specs.push(spec);
        }
    }
    Ok(specs)
}

pub(crate) fn selected(cfg: &Config, id: &str) -> Result<AcpProviderSpec> {
    merged(&cfg.custom_acp_providers)?
        .into_iter()
        .find(|s| s.id == id)
        .with_context(|| format!("Unknown ACP provider: {id}"))
}

fn executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        return path
            .metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0);
    }
    #[cfg(windows)]
    {
        path.extension().is_some_and(|ext| {
            ["exe", "cmd", "bat", "com", "ps1"]
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e))
        })
    }
}
pub(crate) fn resolve(command: &str) -> Option<PathBuf> {
    let path = Path::new(command);
    let mut candidates = Vec::new();
    if path.is_absolute() || path.components().count() > 1 {
        candidates.push(std::path::absolute(path).ok()?);
    } else {
        let mut dirs: Vec<_> = env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .filter(|d| d.is_absolute())
            .collect();
        #[cfg(windows)]
        if let Some(dir) = env::var_os("APPDATA") {
            dirs.push(PathBuf::from(dir).join("npm"));
        }
        #[cfg(unix)]
        dirs.extend([
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ]);
        if let Some(home) = env::home_dir() {
            dirs.extend([home.join(".local/bin"), home.join(".opencode/bin")]);
        }
        candidates.extend(dirs.into_iter().map(|d| d.join(path)));
    }
    for p in candidates {
        if executable(&p) {
            return Some(p);
        }
        #[cfg(windows)]
        for ext in ["exe", "cmd", "bat", "com", "ps1"] {
            let mut candidate = p.as_os_str().to_owned();
            candidate.push(format!(".{ext}"));
            let candidate = PathBuf::from(candidate);
            if executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

#[derive(Default)]
pub(crate) struct StatusCache(Mutex<Option<(Instant, Vec<AcpProviderStatus>)>>);
impl StatusCache {
    pub async fn list(&self, cfg: &Config, fresh: bool) -> Result<Vec<AcpProviderStatus>> {
        let specs = merged(&cfg.custom_acp_providers)?;
        let mut cache = self.0.lock().await;
        if let Some((at, rows)) = &*cache {
            if !fresh
                && at.elapsed() < Duration::from_secs(300)
                && rows.iter().map(|r| &r.spec).eq(&specs)
            {
                return Ok(rows.clone());
            }
        }
        let mut rows = Vec::new();
        let mut jobs = JoinSet::new();
        for spec in specs {
            let path = resolve(&spec.command);
            if let Some(p) = &path {
                let mut cmd = settings::cli_command(p.clone());
                cmd.envs(&spec.env);
                let index = rows.len();
                jobs.spawn(async move { (index, settings::probe(cmd).await) });
            }
            rows.push(AcpProviderStatus {
                spec,
                available: path.is_some(),
                resolved_path: path.map(|p| p.to_string_lossy().into_owned()),
                version: None,
            });
        }
        while let Some(job) = jobs.join_next().await {
            let (i, v) = job?;
            rows[i].version = v;
        }
        *cache = Some((Instant::now(), rows.clone()));
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn settings_defaults_validation_and_live_refresh() {
        use crate::{settings::Settings, AgentAccessMode, SettingsUpdate};
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings::new(dir.path().into());
        let cfg = settings.config().unwrap();
        assert_eq!(cfg.acp_provider_id, "opencode");
        assert_eq!(cfg.acp_access_mode, AgentAccessMode::Auto);
        assert_eq!(cfg.acp_reasoning_effort, "medium");
        assert!(cfg.acp_model.is_empty() && cfg.custom_acp_providers.is_empty());
        let path = dir
            .path()
            .join(if cfg!(windows) { "probe.cmd" } else { "probe" });
        let script = if cfg!(windows) {
            "@echo %MOCK_VERSION% %1\r\n"
        } else {
            "#!/bin/sh\necho \"$MOCK_VERSION $1\"\n"
        };
        std::fs::write(&path, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let mut custom = builtins();
        for spec in &mut custom {
            spec.command = dir.path().join("missing").to_string_lossy().into_owned();
        }
        custom[1].command = path.to_string_lossy().into_owned();
        custom[1].env.insert("MOCK_VERSION".into(), "v1".into());
        settings
            .update(SettingsUpdate {
                custom_acp_providers: Some(custom.clone()),
                acp_provider_id: Some("pi".into()),
                ..Default::default()
            })
            .unwrap();
        custom[0].env.insert("Path".into(), "bad".into());
        assert!(settings
            .update(SettingsUpdate {
                custom_acp_providers: Some(custom),
                ..Default::default()
            })
            .is_err());
        let cfg = settings.config().unwrap();
        assert_eq!(cfg.acp_provider_id, "pi");
        let cache = StatusCache::default();
        let rows = cache.list(&cfg, false).await.unwrap();
        assert!(!rows[0].available && rows[1].available && !rows[2].available);
        assert_eq!(rows[1].version.as_deref(), Some("v1 --version"));
        std::fs::remove_file(path).unwrap();
        assert!(cache.list(&cfg, false).await.unwrap()[1].available);
        assert!(!cache.list(&cfg, true).await.unwrap()[1].available);
        assert!(!settings.list_acp_providers().await.unwrap()[1].available);
    }
    #[test]
    fn validates_custom_specs_and_preserves_builtin_identity() {
        let mut s = builtins().remove(0);
        for invalid in ["", "_a", "A", "../bin", "a b", &"x".repeat(49)] {
            s.id = invalid.into();
            assert!(merged(&[s.clone()]).is_err());
        }
        s.id = "mock-acp".into();
        for key in ["SIETCH_API_URL", "sietch_test", "PATH", "Path", "A=B", ""] {
            s.env.insert(key.into(), "x".into());
            assert!(merged(&[s.clone()]).is_err());
            s.env.clear();
        }
        s.command = " ".into();
        assert!(merged(&[s.clone()]).is_err());
        s.command = "other".into();
        assert!(!merged(&[s.clone()]).unwrap()[3].builtin);
        assert!(merged(&[s.clone(), s.clone()]).is_err());
        assert!(merged(&vec![s.clone(); 33]).is_err());
        s.id = "opencode".into();
        s.builtin = false;
        s.homepage = None;
        s.default_model = Some("small".into());
        s.args.clear();
        let result = merged(&[s]).unwrap();
        assert_eq!(result.len(), 3);
        assert!(result[0].builtin && result[0].args.is_empty());
        assert_eq!(result[0].command, "other");
        assert_eq!(result[0].homepage.as_deref(), Some("https://opencode.ai"));
        assert_eq!(result[0].default_model.as_deref(), Some("small"));
    }
}
