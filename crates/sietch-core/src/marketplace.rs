use crate::{plugins::PluginManager, PluginInfo};
use anyhow::{bail, ensure, Context, Result};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::Mutex,
    time::{Duration, Instant},
};

const REGISTRY: &str =
    "https://raw.githubusercontent.com/damagethundercat/sietch/master/plugins/marketplace.json";
const BUNDLED: &str = include_str!("../../../plugins/marketplace.json");
const LIMIT: usize = 150 * 1024 * 1024;
const MANIFEST: &str = "sietch-plugin.json";
const OS: &str = env::consts::OS;
static CACHE: Mutex<Option<(Instant, MarketplaceCatalog)>> = Mutex::new(None);
static CHANGES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MarketplaceCategory {
    Viewer,
    Engine,
    Tool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MarketplaceRuntime {
    UiOnly,
    StdioJsonrpc,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct MarketplaceArchive {
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceSource {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subdir: Option<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub archives: HashMap<String, MarketplaceArchive>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceItem {
    pub id: String,
    pub name: String,
    pub version: String,
    pub category: MarketplaceCategory,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub platforms: Vec<String>,
    pub runtime: MarketplaceRuntime,
    #[serde(default)]
    pub requirements: Vec<String>,
    pub source: MarketplaceSource,
    #[serde(skip_deserializing)]
    pub installed: bool,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub installed_version: Option<String>,
    #[serde(skip_deserializing)]
    pub update_available: bool,
    #[serde(skip_deserializing)]
    pub managed: bool,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceCatalog {
    #[serde(skip_deserializing)]
    pub registry_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(skip_deserializing)]
    pub offline_fallback: bool,
    pub items: Vec<MarketplaceItem>,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MarketplaceStage {
    Downloading,
    Extracting,
    Building,
    Registering,
    Done,
    Error,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketplaceProgressEvent {
    pub item_id: String,
    pub stage: MarketplaceStage,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
}

fn allowed(url: &Url) -> bool {
    url.username().is_empty()
        && url.password().is_none()
        && url.host().is_some()
        && (url.scheme() == "https"
            || (url.scheme() == "http"
                && matches!(url.host_str(), Some("127.0.0.1" | "localhost"))))
}
fn checked_url(raw: &str) -> Result<Url> {
    let url = Url::parse(raw)?;
    ensure!(
        allowed(&url) && (raw.starts_with("https://") || raw.starts_with("http://")),
        "HTTPS 또는 로컬 테스트 URL만 허용됩니다."
    );
    Ok(url)
}
pub(crate) async fn download(url: Url, seconds: u64, limit: usize) -> Result<Vec<u8>> {
    let client = Client::builder()
        .timeout(Duration::from_secs(seconds))
        .redirect(reqwest::redirect::Policy::custom(|a| {
            if a.previous().len() >= 6
                || !allowed(a.url())
                || (a.url().scheme() == "http"
                    && a.previous().iter().any(|u| u.scheme() == "https"))
            {
                a.error("허용되지 않는 리디렉션")
            } else {
                a.follow()
            }
        }))
        .build()?;
    let mut response = client.get(url).send().await?.error_for_status()?;
    ensure!(
        response.content_length().unwrap_or(0) <= limit as u64,
        "다운로드 용량 초과"
    );
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(data.len() + chunk.len() <= limit, "다운로드 용량 초과");
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
}
fn version(v: &str) -> Option<(u64, u64, u64)> {
    let mut parts = v.split('.');
    Some((
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ))
}
fn plain_dir(path: &Path) -> bool {
    let Ok(m) = path.symlink_metadata() else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    m.is_dir()
}
fn managed(settings: &Path, p: &PluginInfo) -> bool {
    let root = settings.join("plugins");
    let dir = root.join(&p.id);
    if !valid_id(&p.id) || !plain_dir(&root) || !plain_dir(&dir) {
        return false;
    }
    match (
        root.canonicalize(),
        dir.canonicalize(),
        fs::canonicalize(&p.path),
    ) {
        (Ok(r), Ok(d), Ok(path)) => d == r.join(&p.id) && path.starts_with(d),
        _ => false,
    }
}
async fn fetch_catalog(url: Url, refresh: bool) -> Result<MarketplaceCatalog> {
    if !refresh {
        if let Some((t, c)) = &*CACHE.lock().unwrap() {
            if c.registry_url == url.as_str() && t.elapsed() < Duration::from_secs(300) {
                return Ok(c.clone());
            }
        }
    }
    let result = download(url.clone(), 6, 4 * 1024 * 1024)
        .await
        .and_then(|bytes| Ok(serde_json::from_slice::<MarketplaceCatalog>(&bytes)?));
    let mut catalog = match result {
        Ok(c) => c,
        Err(_) => {
            let mut c: MarketplaceCatalog = serde_json::from_str(BUNDLED)?;
            c.offline_fallback = true;
            c
        }
    };
    catalog.registry_url = url.to_string();
    *CACHE.lock().unwrap() = Some((Instant::now(), catalog.clone()));
    Ok(catalog)
}
pub async fn list_catalog(
    settings: &Path,
    manager: &PluginManager,
    registry_url: Option<&str>,
    refresh: bool,
) -> Result<MarketplaceCatalog> {
    let mut catalog =
        fetch_catalog(checked_url(registry_url.unwrap_or(REGISTRY))?, refresh).await?;
    let plugins = manager.list();
    for item in &mut catalog.items {
        if let Some(p) = plugins.iter().find(|p| p.id == item.id) {
            item.installed = true;
            item.installed_version = Some(p.version.clone());
            item.update_available =
                matches!((version(&item.version),version(&p.version)),(Some(a),Some(b)) if a>b);
            item.managed = managed(settings, p);
        }
    }
    Ok(catalog)
}

fn command(name: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(name);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd
}
fn run(cmd: &mut Command) -> Result<Output> {
    let output = cmd
        .output()
        .with_context(|| format!("실행 실패: {:?}", cmd.get_program()))?;
    if !output.status.success() {
        let tail = &output.stderr[output.stderr.len().saturating_sub(1600)..];
        bail!(
            "{:?} 실패: {}",
            cmd.get_program(),
            String::from_utf8_lossy(tail)
        );
    }
    Ok(output)
}
pub(crate) fn verify(path: &Path, expected: &str) -> Result<()> {
    ensure!(
        expected.len() == 64 && expected.bytes().all(|b| b.is_ascii_hexdigit()),
        "잘못된 SHA-256"
    );
    #[cfg(windows)]
    let output = run(command("certutil.exe")
        .arg("-hashfile")
        .arg(path)
        .arg("SHA256"))?;
    #[cfg(target_os = "macos")]
    let output = run(command("shasum").args(["-a", "256"]).arg(path))?;
    #[cfg(not(any(windows, target_os = "macos")))]
    let output = run(command("sha256sum").arg(path))?;
    ensure!(
        String::from_utf8_lossy(&output.stdout)
            .split_whitespace()
            .any(|s| s.eq_ignore_ascii_case(expected)),
        "SHA-256 검증 실패"
    );
    Ok(())
}

pub(crate) fn relative(name: &str) -> Result<&Path> {
    ensure!(
        !name.is_empty()
            && !name.contains(['\\', ':'])
            && !name.starts_with('/')
            && !name.chars().any(char::is_control)
            && name
                .split('/')
                .all(|part| part != ".." && (part == "." || !part.ends_with([' ', '.']))),
        "안전하지 않은 경로: {name}"
    );
    Ok(Path::new(name))
}

// Reject links and special files before tar writes anything. Keep tar's own
// traversal protections enabled and only extract into a fresh directory.
pub(crate) fn extract(archive: &Path, out: &Path, subdir: Option<&str>) -> Result<PathBuf> {
    extract_inner(archive, out, subdir, None)
}

pub(crate) fn extract_skills(archive: &Path, out: &Path) -> Result<PathBuf> {
    extract_inner(archive, out, None, Some(128 * 1024 * 1024))
}

fn extract_inner(
    archive: &Path,
    out: &Path,
    subdir: Option<&str>,
    limit: Option<u64>,
) -> Result<PathBuf> {
    let tar = if cfg!(target_os = "linux") && command("bsdtar").arg("--version").output().is_ok() {
        "bsdtar"
    } else {
        "tar"
    };
    let names = String::from_utf8(run(command(tar).arg("-tf").arg(archive))?.stdout)?;
    let details =
        String::from_utf8_lossy(&run(command(tar).arg("-tvf").arg(archive))?.stdout).into_owned();
    ensure!(
        names.lines().count() == details.lines().count()
            && details.lines().all(|line| line.starts_with(['d', '-'])),
        "링크 또는 특수 파일이 포함된 압축 파일입니다."
    );
    // On Windows and macOS bsdtar lists mode, links, owner, group, size.
    // Bound the whole repository before extracting even unselected folders.
    if let Some(mut remaining) = limit {
        ensure!(names.lines().count() <= 16384, "Too many archive entries");
        for line in details.lines() {
            let size = line
                .split_whitespace()
                .nth(4)
                .context("Missing archive size")?
                .parse::<u64>()?;
            remaining = remaining
                .checked_sub(size)
                .context("Expanded archive exceeds 128 MiB")?;
        }
    }
    for name in names.lines() {
        relative(name)?;
    }
    let mut cmd = command(tar);
    cmd.arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(out)
        .args(["--no-same-owner", "--no-same-permissions"]);
    let mut plugin = out.to_owned();
    if let Some(sub) = subdir {
        relative(sub)?;
        let root = names
            .lines()
            .next()
            .and_then(|s| s.split('/').next())
            .context("빈 압축 파일")?;
        let prefix = format!("{root}/{sub}/");
        ensure!(
            !prefix.contains(['*', '?', '['])
                && names.lines().any(|n| n == format!("{prefix}{MANIFEST}")),
            "저장소에 플러그인이 없습니다."
        );
        cmd.arg("--").arg(&prefix);
        plugin = out.join(root).join(sub);
    }
    run(&mut cmd)?;
    if subdir.is_none() && !plugin.join(MANIFEST).is_file() {
        let children = fs::read_dir(out)?.collect::<std::io::Result<Vec<_>>>()?;
        if children.len() == 1 {
            plugin = children[0].path();
        }
    }
    ensure!(
        plain_dir(&plugin) && plugin.canonicalize()?.starts_with(out.canonicalize()?),
        "잘못된 압축 경로"
    );
    Ok(plugin)
}

fn manifest(dir: &Path) -> Result<serde_json::Value> {
    Ok(serde_json::from_slice(
        &fs::read(dir.join(MANIFEST)).context("sietch-plugin.json 파일이 없습니다.")?,
    )?)
}
fn local(item: &MarketplaceItem, sub: &Path) -> Option<PathBuf> {
    let repo = item
        .source
        .repo
        .as_deref()
        .and_then(|s| s.split('/').nth(1));
    for start in [
        env::current_exe().ok(),
        Some(PathBuf::from(env!("CARGO_MANIFEST_DIR"))),
        env::current_dir().ok(),
    ]
    .into_iter()
    .flatten()
    {
        for root in start.ancestors().take(5) {
            for base in [
                Some(root.to_owned()),
                repo.filter(|s| valid_id(s)).map(|s| root.join(s)),
            ]
            .into_iter()
            .flatten()
            {
                let dir = base.join(sub);
                if dir.join(MANIFEST).is_file()
                    && manifest(&dir)
                        .is_ok_and(|m| m["id"] == item.id && m["version"] == item.version)
                {
                    return Some(dir);
                }
            }
        }
    }
    None
}
fn copy_tree(src: &Path, dest: &Path) -> Result<()> {
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if matches!(name.to_str(), Some(".git" | "node_modules" | "target")) {
            continue;
        }
        let to = dest.join(name);
        if plain_dir(&entry.path()) {
            fs::create_dir(&to)?;
            copy_tree(&entry.path(), &to)?;
        } else if entry.file_type()?.is_file() {
            fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}
async fn prepare(
    item: &MarketplaceItem,
    dir: &Path,
    progress: &impl Fn(MarketplaceStage, &str),
) -> Result<()> {
    let m = manifest(dir)?;
    ensure!(
        m["id"] == item.id
            && m["protocolVersion"] == 1
            && m["name"].as_str().is_some_and(|s| !s.trim().is_empty())
            && m["version"] == item.version,
        "플러그인 정보가 카탈로그와 일치하지 않습니다."
    );
    let backend = &m["backend"];
    if matches!(item.runtime, MarketplaceRuntime::UiOnly) {
        ensure!(backend["type"] == "ui-only", "플러그인 실행 방식 불일치");
        return Ok(());
    }
    ensure!(
        backend["type"] == "stdio-jsonrpc",
        "플러그인 실행 방식 불일치"
    );
    let cmd = &backend["command"];
    let path = relative(
        cmd.as_str()
            .or_else(|| cmd[OS].as_str())
            .or_else(|| cmd["default"].as_str())
            .context("실행 명령이 없습니다.")?,
    )?;
    let binary = dir.join(path);
    if !binary.is_file() {
        progress(MarketplaceStage::Building, "엔진 실행 파일 준비 중");
        let sub = format!("plugins/{}", item.id);
        if let Some(prebuilt) = local(item, Path::new(&sub))
            .map(|base| base.join(path))
            .filter(|p| p.is_file())
        {
            fs::create_dir_all(binary.parent().unwrap())?;
            fs::copy(prebuilt, &binary)?;
        } else {
            let mut cargo = tokio::process::Command::from(command("cargo"));
            ensure!(
                dir.join("Cargo.toml").is_file() && cargo.arg("--version").output().await.is_ok_and(|o| o.status.success()),
                "이 네이티브 엔진에는 사전 빌드된 릴리스 실행 파일 또는 Rust 도구 모음(cargo)이 필요합니다."
            );
            let output = tokio::process::Command::from(command("cargo"))
                .current_dir(dir)
                .args(["build", "--release"])
                .env("CARGO_TARGET_DIR", dir.join("target"))
                .kill_on_drop(true)
                .output()
                .await?;
            if !output.status.success() {
                let tail = &output.stderr[output.stderr.len().saturating_sub(1600)..];
                bail!("엔진 빌드 실패: {}", String::from_utf8_lossy(tail));
            }
        }
    }
    ensure!(
        binary.is_file() && binary.canonicalize()?.starts_with(dir.canonicalize()?),
        "엔진 실행 파일을 찾을 수 없습니다."
    );
    Ok(())
}

async fn stage(
    item: &MarketplaceItem,
    temp: &Path,
    progress: &impl Fn(MarketplaceStage, &str),
) -> Result<PathBuf> {
    let source = &item.source;
    let arch = match env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    };
    let out = temp.join("plugin");
    fs::create_dir(&out)?;
    let archive = temp.join("download");
    let subdir = if let Some(a) = source
        .archives
        .get(&format!("{OS}-{arch}"))
        .or_else(|| source.archives.get(OS))
    {
        fs::write(&archive, download(checked_url(&a.url)?, 60, LIMIT).await?)?;
        if let Some(hash) = &a.sha256 {
            verify(&archive, hash)?;
        }
        None
    } else {
        let repo = source.repo.as_deref().context("저장소가 없습니다.")?;
        let sub = source
            .subdir
            .as_deref()
            .context("플러그인 경로가 없습니다.")?
            .trim_end_matches('/');
        let path = relative(sub)?;
        let branch = source.git_ref.as_deref().unwrap_or("main");
        ensure!(
            repo.split('/').count() == 2
                && [repo, branch].iter().all(|s| s.split('/').all(|p| {
                    !matches!(p, "" | "." | "..")
                        && p.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
                })),
            "잘못된 저장소 주소"
        );
        let url = checked_url(&format!(
            "https://codeload.github.com/{repo}/tar.gz/refs/heads/{branch}"
        ))?;
        match download(url, 30, LIMIT).await {
            Ok(data) => fs::write(&archive, data)?,
            Err(error) => {
                let Some(src) = local(item, path) else {
                    return Err(error);
                };
                progress(MarketplaceStage::Extracting, "로컬 플러그인 복사 중");
                ensure!(
                    !out.canonicalize()?.starts_with(src.canonicalize()?),
                    "잘못된 로컬 플러그인 경로"
                );
                copy_tree(&src, &out)?;
                return Ok(out);
            }
        }
        Some(sub)
    };
    progress(MarketplaceStage::Extracting, "압축 해제 중");
    extract(&archive, &out, subdir)
}

async fn register(
    settings: &Path,
    manager: &PluginManager,
    id: &str,
    dir: &Path,
) -> Result<PluginInfo> {
    let root = settings.join("plugins");
    let dest = root.join(id);
    let backup = root.join(format!(".backup-{id}-{}", uuid::Uuid::new_v4()));
    let old = manager.info(id);
    let updating = old.as_ref().is_some_and(|p| managed(settings, p));
    ensure!(
        updating || !dest.try_exists()?,
        "설치 폴더에 관리되지 않는 파일이 있습니다."
    );
    let active = updating && old.as_ref().unwrap().enabled;
    if active {
        manager.set_enabled(id, false).await?;
    }
    let mut saved = false;
    let mut moved = false;
    let result = async {
        if updating {
            fs::rename(&dest, &backup)?;
            saved = true;
        }
        fs::rename(dir, &dest)?;
        moved = true;
        manager.install(&dest).await
    }
    .await;
    if result.is_err() {
        if moved {
            fs::rename(&dest, dir)?;
        }
        if saved {
            fs::rename(&backup, &dest)?;
        }
        if active {
            manager.set_enabled(id, true).await?;
        }
    } else if saved {
        fs::remove_dir_all(backup)?;
    }
    result
}

pub async fn install_from_marketplace(
    settings: &Path,
    manager: &PluginManager,
    id: &str,
    registry_url: Option<&str>,
    on_progress: impl Fn(MarketplaceProgressEvent),
) -> Result<PluginInfo> {
    use MarketplaceStage::*;
    let progress = |stage, message: &str| {
        on_progress(MarketplaceProgressEvent {
            item_id: id.into(),
            stage,
            message: message.into(),
            percent: (stage == Done).then_some(100),
        })
    };
    let result: Result<PluginInfo> = async {
        ensure!(valid_id(id), "잘못된 플러그인 ID");
        progress(Downloading, "플러그인 다운로드 중");
        let catalog = list_catalog(settings, manager, registry_url, false).await?;
        let item = catalog
            .items
            .iter()
            .find(|item| item.id == id)
            .context("카탈로그에 없는 플러그인입니다.")?;
        ensure!(
            item.platforms.is_empty() || item.platforms.iter().any(|p| p == OS),
            "지원하지 않는 플랫폼입니다."
        );
        let root = settings.join("plugins");
        fs::create_dir_all(&root)?;
        ensure!(plain_dir(&root), "잘못된 설치 폴더");
        let temp = tempfile::Builder::new()
            .prefix(&format!(".staging-{id}-{}-", uuid::Uuid::new_v4()))
            .tempdir_in(root)?;
        let dir = stage(item, temp.path(), &progress).await?;
        prepare(item, &dir, &progress).await?;
        progress(Registering, "플러그인 등록 중");
        let _guard = CHANGES.lock().await;
        register(settings, manager, id, &dir).await
    }
    .await;
    match &result {
        Ok(_) => progress(Done, "설치 완료"),
        Err(e) => progress(Error, &e.to_string()),
    }
    result
}

pub async fn uninstall_managed(settings: &Path, manager: &PluginManager, id: &str) -> Result<()> {
    ensure!(valid_id(id), "잘못된 플러그인 ID");
    let _guard = CHANGES.lock().await;
    let info = manager.info(id).context("등록되지 않은 플러그인입니다.")?;
    let delete = managed(settings, &info);
    manager.remove(id).await?;
    if delete && managed(settings, &info) {
        fs::remove_dir_all(settings.join("plugins").join(id))?;
    }
    Ok(())
}
