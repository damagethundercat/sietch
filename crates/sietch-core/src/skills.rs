use crate::{marketplace, model::*, store};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    sync::Mutex,
};
use SkillScope::*;

const LIMIT: u64 = 10 * 1024 * 1024;
const MD: &str = "SKILL.md";
static WRITES: Mutex<()> = Mutex::new(());

fn valid(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 64
        && !slug.starts_with('.')
        && !slug.contains("..")
        && slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && (!cfg!(windows) || !slug.ends_with('.'))
}
fn exists(p: &Path) -> Result<bool> {
    match fs::symlink_metadata(p) {
        Ok(m) => {
            ensure!(!store::linked(&m), "Unsafe skill path");
            Ok(true)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}
fn directory(p: &Path, create: bool) -> Result<()> {
    if exists(p)? {
        ensure!(p.is_dir(), "Expected directory");
    } else if create {
        fs::create_dir_all(p)?;
        ensure!(!store::is_linked_dir(p)?, "Unsafe directory");
    }
    Ok(())
}
fn agents(space: Option<&str>, create: bool) -> Result<PathBuf> {
    let dir = Path::new(space.context("Space required")?);
    ensure!(!store::is_linked_dir(dir)?, "Invalid Space");
    let p = dir.join(".agents");
    directory(&p, create)?;
    Ok(p)
}
fn root(
    global_root: &Path,
    space_dir: Option<&str>,
    scope: SkillScope,
    create: bool,
) -> Result<PathBuf> {
    let p = match scope {
        Global => global_root.to_owned(),
        Space => agents(space_dir, create)?.join("skills"),
    };
    directory(&p, create)?;
    Ok(p)
}
fn folder(
    global_root: &Path,
    space_dir: Option<&str>,
    scope: SkillScope,
    slug: &str,
    create: bool,
) -> Result<PathBuf> {
    ensure!(valid(slug), "Invalid skill slug");
    let p = root(global_root, space_dir, scope, create)?.join(slug);
    directory(&p, create)?;
    Ok(p)
}
pub fn ensure_dir(
    global_root: &Path,
    scope: SkillScope,
    space_dir: Option<&str>,
    slug: Option<&str>,
) -> Result<String> {
    let p = match slug {
        Some(id) => folder(global_root, space_dir, scope, id, true)?,
        None => root(global_root, space_dir, scope, true)?,
    };
    store::absolute(&p)
}
#[derive(Default, Serialize, Deserialize)]
struct State {
    disabled: BTreeSet<String>,
}
fn state(space_dir: Option<&str>) -> Result<State> {
    if space_dir.is_some() {
        let p = agents(space_dir, false)?.join("skills-state.json");
        if exists(&p)? {
            ensure!(p.is_file(), "Invalid skills state");
            return Ok(serde_json::from_slice(&fs::read(p)?)?);
        }
    }
    Ok(State::default())
}
pub fn set_enabled(space: &str, slug: &str, enabled: bool) -> Result<()> {
    ensure!(valid(slug), "Invalid skill slug");
    let _lock = WRITES.lock().unwrap();
    let mut st = state(Some(space))?;
    if enabled {
        st.disabled.remove(slug);
    } else {
        st.disabled.insert(slug.into());
    }
    store::atomic(
        &agents(Some(space), true)?.join("skills-state.json"),
        &serde_json::to_vec(&st)?,
    )
}

fn line(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(240)
        .collect()
}
fn metadata(slug: &str, text: &str) -> (String, Option<String>, Vec<String>) {
    let mut body = text.trim_start_matches('\u{feff}');
    let mut data = serde_yaml_ng::Value::Null;
    let mut lines = body.split_inclusive('\n');
    if lines.next().is_some_and(|l| l.trim_end() == "---") {
        let mut yaml = String::new();
        for l in lines {
            if l.trim_end() == "---" {
                body = &body[body.find('\n').unwrap() + 1 + yaml.len() + l.len()..];
                data = serde_yaml_ng::from_str(&yaml).unwrap_or_default();
                break;
            }
            if yaml.len() + l.len() > 64 * 1024 {
                break;
            }
            yaml.push_str(l);
        }
    }
    let field = |key: &str| data[key].as_str().map(line).filter(|x| !x.is_empty());
    let name = field("name").unwrap_or_else(|| slug.into());
    let desc = field("description").or_else(|| {
        body.lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#'))
            .map(line)
    });
    let tags = match &data["tags"] {
        serde_yaml_ng::Value::Sequence(seq) => {
            seq.iter().filter_map(|v| v.as_str()).map(line).collect()
        }
        serde_yaml_ng::Value::String(t) => {
            t.split(',').map(line).filter(|t| !t.is_empty()).collect()
        }
        _ => vec![],
    };
    (name, desc, tags)
}

// Count directories as well as files to bound empty or deeply nested trees.
fn walk(src: &Path, dst: Option<&Path>) -> Result<Vec<String>> {
    let mut pending = vec![PathBuf::new()];
    let mut files = vec![];
    let mut remaining = LIMIT;
    let mut count = 0;
    while let Some(rel) = pending.pop() {
        for item in fs::read_dir(src.join(&rel))? {
            let item = item?;
            count += 1;
            ensure!(count <= 2048, "Too many skill files");
            if dst.is_none() && item.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let p = item.path();
            let m = fs::symlink_metadata(&p)?;
            if store::linked(&m) {
                continue;
            }
            let child = rel.join(item.file_name());
            if m.is_dir() {
                ensure!(child.components().count() <= 32, "Skill tree too deep");
                if let Some(d) = dst {
                    fs::create_dir(d.join(&child))?;
                }
                pending.push(child);
            } else if m.is_file() {
                if let Some(d) = dst {
                    ensure!(m.len() <= remaining, "Skill exceeds 10 MiB");
                    let n = std::io::copy(
                        &mut fs::File::open(&p)?.take(remaining + 1),
                        &mut fs::File::create(d.join(&child))?,
                    )?;
                    remaining = remaining.checked_sub(n).context("Skill exceeds 10 MiB")?;
                }
                if child != Path::new(MD) {
                    files.push(child.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    files.sort();
    Ok(files)
}
fn detail(
    p: &Path,
    slug: &str,
    scope: SkillScope,
    enabled: bool,
    overrides_global: bool,
    preview: bool,
) -> Result<SkillDetail> {
    let file = p.join(MD);
    let has_skill_md = exists(&file)?;
    let content = if has_skill_md {
        ensure!(
            file.is_file() && file.metadata()?.len() <= LIMIT,
            "Invalid SKILL.md"
        );
        if preview {
            let mut bytes = Vec::new();
            fs::File::open(file)?
                .take(64 * 1024)
                .read_to_end(&mut bytes)?;
            String::from_utf8_lossy(&bytes).into_owned()
        } else {
            fs::read_to_string(file)?
        }
    } else {
        String::new()
    };
    let (name, description, tags) = metadata(slug, &content);
    let files = walk(p, None)?;
    Ok(SkillDetail {
        entry: SkillEntry {
            slug: slug.into(),
            name,
            description,
            tags,
            scope,
            path: store::absolute(p)?,
            has_skill_md,
            enabled,
            overrides_global,
            file_count: files.len(),
        },
        content,
        files,
    })
}
pub fn list(global_root: &Path, space_dir: Option<&str>) -> Result<Vec<SkillEntry>> {
    let st = state(space_dir)?;
    let mut entries = HashMap::new();
    for scope in [Global, Space] {
        if scope == Space && space_dir.is_none() {
            continue;
        }
        let dir = root(global_root, space_dir, scope, false)?;
        if !dir.is_dir() {
            continue;
        }
        for item in fs::read_dir(dir)? {
            let item = item?;
            let Ok(id) = item.file_name().into_string() else {
                continue;
            };
            if !valid(&id) || store::is_linked_dir(&item.path())? {
                continue;
            }
            let over = entries.contains_key(&id);
            if let Ok(d) = detail(
                &item.path(),
                &id,
                scope,
                !st.disabled.contains(&id),
                over,
                true,
            ) {
                entries.insert(id, d.entry);
            }
        }
    }
    let mut out: Vec<_> = entries.into_values().collect();
    out.sort_by_cached_key(|e| (e.slug.to_ascii_lowercase(), e.slug.clone()));
    Ok(out)
}
pub fn read(
    global_root: &Path,
    space_dir: Option<&str>,
    scope: Option<SkillScope>,
    id: &str,
) -> Result<SkillDetail> {
    let tier = match scope {
        Some(t) => t,
        None if space_dir.is_some()
            && folder(global_root, space_dir, Space, id, false)?.is_dir() =>
        {
            Space
        }
        None => Global,
    };
    let p = folder(global_root, space_dir, tier, id, false)?;
    if !p.is_dir() {
        return Err(std::io::Error::new(ErrorKind::NotFound, "Skill not found").into());
    }
    detail(
        &p,
        id,
        tier,
        !state(space_dir)?.disabled.contains(id),
        tier == Space && folder(global_root, space_dir, Global, id, false)?.is_dir(),
        false,
    )
}
pub fn save(
    global_root: &Path,
    space_dir: Option<&str>,
    scope: SkillScope,
    id: &str,
    content: &str,
) -> Result<SkillDetail> {
    let _lock = WRITES.lock().unwrap();
    ensure!(content.len() <= LIMIT as usize, "Skill exceeds 10 MiB");
    let p = folder(global_root, space_dir, scope, id, true)?.join(MD);
    exists(&p)?;
    store::atomic(&p, content.as_bytes())?;
    read(global_root, space_dir, Some(scope), id)
}
pub fn delete(
    global_root: &Path,
    space_dir: Option<&str>,
    scope: SkillScope,
    id: &str,
) -> Result<()> {
    let _lock = WRITES.lock().unwrap();
    fs::remove_dir_all(folder(global_root, space_dir, scope, id, false)?)?;
    Ok(())
}
fn install(
    global_root: &Path,
    space_dir: Option<&str>,
    scope: SkillScope,
    id: &str,
    src: &Path,
    overwrite: bool,
) -> Result<SkillEntry> {
    let dest = folder(global_root, space_dir, scope, id, false)?;
    ensure!(overwrite || !dest.exists(), "Skill already exists: {id}");
    let parent = root(global_root, space_dir, scope, true)?;
    let canonical = src.canonicalize()?;
    ensure!(
        !parent.canonicalize()?.starts_with(&canonical)
            && (!dest.exists() || !canonical.starts_with(dest.canonicalize()?)),
        "Overlapping skill folders"
    );
    let tmp = tempfile::tempdir_in(parent)?;
    let stage = tmp.path().join("new");
    fs::create_dir(&stage)?;
    walk(src, Some(&stage))?;
    detail(&stage, id, scope, true, false, false)?;
    let old = tmp.path().join("old");
    if dest.exists() {
        fs::rename(&dest, &old)?;
    }
    if let Err(e) = fs::rename(stage, &dest) {
        if old.exists() && fs::rename(&old, &dest).is_err() {
            anyhow::bail!("Backup retained at {:?}", tmp.keep());
        }
        return Err(e.into());
    }
    Ok(read(global_root, space_dir, Some(scope), id)?.entry)
}
pub fn copy_skill(
    global_root: &Path,
    space: &str,
    from: SkillScope,
    to: SkillScope,
    id: &str,
    overwrite: bool,
) -> Result<SkillEntry> {
    ensure!(from != to, "Choose a different scope");
    let _lock = WRITES.lock().unwrap();
    let src = folder(global_root, Some(space), from, id, false)?;
    install(global_root, Some(space), to, id, &src, overwrite)
}
fn has_md(p: &Path) -> bool {
    !store::is_linked_dir(p).unwrap_or(true)
        && exists(&p.join(MD)).unwrap_or(false)
        && p.join(MD).is_file()
}
fn sanitized(name: &str) -> String {
    let mut id = String::new();
    for ch in name.chars().take(64) {
        id.push(
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' && !id.ends_with('.') {
                ch
            } else {
                '-'
            },
        );
    }
    id.trim_matches('.').to_string()
}
pub fn import_local(
    global_root: &Path,
    space_dir: Option<&str>,
    scope: SkillScope,
    src: &Path,
    overwrite: bool,
) -> Result<Vec<SkillEntry>> {
    let _lock = WRITES.lock().unwrap();
    ensure!(!store::is_linked_dir(src)?, "Unsafe source");
    let mut sources = if has_md(src) {
        vec![src.to_owned()]
    } else {
        fs::read_dir(src)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| has_md(p))
            .collect()
    };
    ensure!(!sources.is_empty(), "No skills found");
    sources.sort();
    let mut ids = BTreeSet::new();
    let mut plan = vec![];
    for p in sources {
        let id = sanitized(
            &p.file_name()
                .context("Missing skill name")?
                .to_string_lossy(),
        );
        ensure!(ids.insert(id.clone()), "Duplicate slug: {id}");
        ensure!(
            overwrite || !folder(global_root, space_dir, scope, &id, false)?.exists(),
            "Skill already exists: {id}"
        );
        plan.push((id, p));
    }
    plan.into_iter()
        .map(|(id, p)| install(global_root, space_dir, scope, &id, &p, overwrite))
        .collect()
}
pub fn list_external_sources() -> Vec<ExternalSkillSource> {
    let Some(home) = std::env::home_dir() else {
        return vec![];
    };
    [
        ("claude", "Claude", ".claude/skills"),
        ("agents", "Agents", ".agents/skills"),
        ("gemini", "Gemini", ".gemini/config/skills"),
        ("codex", "Codex", ".codex/skills"),
    ]
    .into_iter()
    .filter_map(|(id, title, rel)| {
        let p = home.join(rel);
        if store::is_linked_dir(&p).ok()? {
            return None;
        }
        let skill_count = fs::read_dir(&p)
            .ok()?
            .flatten()
            .filter(|e| has_md(&e.path()))
            .count();
        (skill_count > 0).then(|| ExternalSkillSource {
            id: id.into(),
            label: format!("{title} (~/{rel})"),
            path: p.to_string_lossy().into_owned(),
            skill_count,
        })
    })
    .collect()
}

pub async fn import_github(
    global_root: &Path,
    space_dir: Option<&str>,
    scope: SkillScope,
    url: &str,
    overwrite: bool,
) -> Result<Vec<SkillEntry>> {
    github(
        global_root,
        space_dir,
        scope,
        url,
        overwrite,
        "https://codeload.github.com",
    )
    .await
}
async fn github(
    global_root: &Path,
    space_dir: Option<&str>,
    scope: SkillScope,
    url: &str,
    overwrite: bool,
    base: &str,
) -> Result<Vec<SkillEntry>> {
    let path = url
        .trim_end_matches('/')
        .strip_prefix("https://github.com/")
        .context("Expected GitHub URL")?;
    let parts: Vec<_> = path.split('/').collect();
    ensure!(
        parts.iter().all(|p| !matches!(*p, "" | "." | "..")
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))),
        "Invalid GitHub path"
    );
    let (owner, repo, branch, sub) = match parts.as_slice() {
        [owner, repo] => (*owner, *repo, "HEAD", &[][..]),
        [owner, repo, "tree", branch, sub @ ..] => (*owner, *repo, *branch, sub),
        _ => anyhow::bail!("Invalid GitHub URL"),
    };
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    ensure!(!matches!(repo, "" | "." | ".."), "Invalid repo");
    let url = format!("{base}/{owner}/{repo}/zip/{branch}").parse()?;
    let bytes = marketplace::download(url, 60, 32 * 1024 * 1024).await?;
    let tmp = tempfile::tempdir()?;
    let archive = tmp.path().join("repo.zip");
    fs::write(&archive, bytes)?;
    let out = tmp.path().join("extract");
    fs::create_dir(&out)?;
    let mut src = marketplace::extract_skills(&archive, &out)?;
    for part in sub {
        src.push(part);
        ensure!(!store::is_linked_dir(&src)?, "Invalid subdirectory");
    }
    if sub.is_empty() && has_md(&src) {
        let named = tmp.path().join("source").join(repo);
        fs::create_dir(named.parent().unwrap())?;
        fs::rename(src, &named)?;
        src = named;
    }
    import_local(global_root, space_dir, scope, &src, overwrite)
}

pub(crate) fn disclosure(global_root: &Path, space: &str, prompt: &str, resuming: bool) -> String {
    let tokens = || {
        prompt
            .split_whitespace()
            .filter_map(|w| w.strip_prefix('/'))
    };
    if resuming && tokens().next().is_none() {
        return String::new();
    }
    let scope = (!space.is_empty()).then_some(space);
    let available: Vec<_> = list(global_root, scope)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.enabled && e.has_skill_md)
        .collect();
    let mut out = String::new();
    if !resuming && !available.is_empty() {
        out.push_str("\nAvailable skills (deferred — read full instructions only when relevant via `sietch-bridge skill read <slug>`):\n");
        for (i, e) in available.iter().enumerate() {
            let line = format!(
                "- {}: {}\n",
                e.slug,
                e.description.as_ref().unwrap_or(&e.name)
            );
            if i >= 30 || out.len() + line.len() > 4000 {
                out.push_str(&format!(
                    "+{} more via sietch-bridge skill list\n",
                    available.len() - i
                ));
                break;
            }
            out.push_str(&line);
        }
    }
    let budget = out.len() + 24 * 1024;
    let mut seen = BTreeSet::new();
    for token in tokens() {
        let id = token
            .split(|ch: char| !ch.is_ascii_alphanumeric() && !"._-".contains(ch))
            .next()
            .unwrap_or("");
        let rest = &token[id.len()..];
        if rest.starts_with(['/', '\\', ':']) {
            continue;
        }
        let id = id.trim_end_matches('.');
        let Some(e) = available
            .iter()
            .find(|e| e.slug == id)
            .or_else(|| available.iter().find(|e| e.slug.eq_ignore_ascii_case(id)))
        else {
            continue;
        };
        if seen.contains(&e.slug) {
            continue;
        }
        if let Ok(mut d) = read(global_root, scope, Some(e.scope), &e.slug) {
            if seen.is_empty() {
                out.push_str("\nInvoked skills:\n");
            }
            seen.insert(&e.slug);
            truncate_utf8(&mut d.content, 16384);
            out.push_str(&format!(
                "\nSkill: {} (directory: {})\n{}\n",
                e.slug, e.path, d.content
            ));
            if out.len() >= budget {
                truncate_utf8(&mut out, budget);
                break;
            }
            if seen.len() == 5 {
                break;
            }
        }
    }
    out
}

// str::floor_char_boundary requires Rust 1.91.
fn truncate_utf8(text: &mut String, limit: usize) {
    let mut end = limit.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1
    }
    text.truncate(end);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frontmatter() {
        for tags in ["[one, two]", "one, two", "\n  - one\n  - two"] {
            let text=format!("---\r\nname: 'Example'\ndescription: >\n  first\n  second\ntags: {tags}\n---\n# Heading\nBody");
            let (n, d, t) = metadata("slug", &text);
            assert_eq!(n, "Example");
            assert_eq!(d.unwrap(), "first second");
            assert_eq!(t, ["one", "two"]);
        }
        let (n, d, _) = metadata("slug", "# Heading\n\n  Intro\nNext");
        assert_eq!(n, "slug");
        assert_eq!(d.unwrap(), "Intro");
    }
    #[test]
    fn tiers_state_and_copy() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let g = tmp.path().join("skills");
        let space = tmp.path().to_str().unwrap();
        let s = Some(space);
        save(&g, None, Global, "demo", "global")?;
        save(&g, None, Global, "Alpha", "other")?;
        let p = g.join("demo/scripts");
        fs::create_dir(&p)?;
        fs::write(p.join("a.py"), "pass")?;
        let copied = copy_skill(&g, space, Global, Space, "demo", false)?;
        assert!(copied.overrides_global);
        assert_eq!(copied.file_count, 1);
        assert!(copy_skill(&g, space, Global, Space, "demo", false).is_err());
        save(&g, s, Space, "demo", "local")?;
        set_enabled(space, "demo", false)?;
        let entries = list(&g, s)?;
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].slug, "Alpha");
        assert!(!entries[1].enabled && entries[1].overrides_global);
        assert!(list(&g, None)?[1].enabled);
        assert_eq!(read(&g, s, None, "demo")?.content, "local");
        assert_eq!(read(&g, s, Some(Global), "demo")?.content, "global");
        assert_eq!(read(&g, s, None, "demo")?.files, ["scripts/a.py"]);
        assert!(disclosure(&g, space, "/demo", true).is_empty());
        set_enabled(space, "demo", true)?;
        assert!(list(&g, s)?[1].enabled);
        copy_skill(&g, space, Space, Global, "demo", true)?;
        delete(&g, s, Space, "demo")?;
        assert_eq!(read(&g, s, None, "demo")?.entry.scope, Global);
        assert_eq!(read(&g, s, None, "demo")?.content, "local");
        Ok(())
    }
    #[test]
    fn invalid_paths_and_imports() -> Result<()> {
        let t = tempfile::tempdir()?;
        let g = t.path().join("target");
        let src = t.path().join("src");
        for id in [
            "",
            ".hidden",
            "a..b",
            "../demo",
            "a/b",
            "a\\b",
            "D:bad",
            &"a".repeat(65),
        ] {
            assert!(save(&g, None, Global, id, "bad").is_err());
        }
        fs::create_dir(&src)?;
        assert!(import_local(&g, None, Global, &src, false).is_err());
        for id in ["my skill", "other"] {
            let d = src.join(id);
            fs::create_dir(&d)?;
            fs::write(d.join(MD), id)?;
            fs::write(d.join(".hidden"), "x")?;
        }
        assert_eq!(
            import_local(&g, None, Global, &src.join("my skill"), false)?[0].slug,
            "my-skill"
        );
        assert!(g.join("my-skill/.hidden").exists());
        assert_eq!(import_local(&g, None, Global, &src, true)?.len(), 2);
        fs::File::create(src.join("other/huge"))?.set_len(LIMIT + 1)?;
        assert!(import_local(&g, None, Global, &src.join("other"), true).is_err());
        assert_eq!(read(&g, None, None, "other")?.content, "other");
        Ok(())
    }
    #[test]
    fn invocation_limits() -> Result<()> {
        let t = tempfile::tempdir()?;
        let g = t.path().join("skills");
        for n in 0..6 {
            save(
                &g,
                None,
                Global,
                &format!("s{n}"),
                &format!("---\ndescription: brief\n---\n{}", "\u{AC00}".repeat(6000)),
            )?;
        }
        let out = disclosure(
            &g,
            t.path().to_str().unwrap(),
            "/s0 /s1 /s2 /s3 /s4 /s5",
            true,
        );
        assert_eq!(out.matches("Skill: ").count(), 2);
        assert!(out.len() <= 24 * 1024);
        assert!(!out.contains("Skill: s5"));
        assert!(out.matches('\u{AC00}').count() < 5 * 16384 / 3);
        Ok(())
    }

    #[test]
    fn linked_roots_are_rejected() -> Result<()> {
        let t = tempfile::tempdir()?;
        let g = t.path().join("skills");
        let other = t.path().join("other");
        fs::create_dir(&other)?;
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&g)
            .arg(&other)
            .output()?
            .status
            .success());
        #[cfg(unix)]
        std::os::unix::fs::symlink(&other, &g)?;
        assert!(save(&g, None, Global, "bad", "bad").is_err());
        assert!(!other.join("bad").exists());
        Ok(())
    }
    #[tokio::test]
    async fn mock_github_zip() -> Result<()> {
        use base64::Engine;
        let zip=base64::engine::general_purpose::STANDARD.decode("UEsDBBQAAAAAAMQRml3ZAWNXCQAAAAkAAAAdAAAAcmVwby1tYWluL3Rvb2xzL2RlbW8vU0tJTEwubWRkZW1vIGJvZHlQSwECFAAUAAAAAADEEZpd2QFjVwkAAAAJAAAAHQAAAAAAAAAAAAAAgAEAAAAAcmVwby1tYWluL3Rvb2xzL2RlbW8vU0tJTEwubWRQSwUGAAAAAAEAAQBLAAAARAAAAAAA")?;
        let router = axum::Router::new().route(
            "/owner/repo/zip/main",
            axum::routing::get(move || async move { zip }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", listener.local_addr()?);
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let tmp = tempfile::tempdir()?;
        let entries = github(
            tmp.path(),
            None,
            Global,
            "https://github.com/owner/repo/tree/main/tools",
            false,
            &base,
        )
        .await?;
        assert_eq!(entries[0].slug, "demo");
        assert_eq!(read(tmp.path(), None, None, "demo")?.content, "demo body");
        server.abort();
        Ok(())
    }
}
