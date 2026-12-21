use super::*;
use std::{
    collections::{HashSet, VecDeque},
    env,
};

fn configured(c: &V, key: &str, var: &str) -> Option<PathBuf> {
    field(c, key).map(PathBuf::from).or_else(|| {
        env::var_os(var)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    })
}
fn valid(p: &Path) -> bool {
    p.join("main.py").is_file() && p.join("comfy").is_dir() && p.join("custom_nodes").is_dir()
}

fn scan(roots: Vec<PathBuf>) -> Option<PathBuf> {
    let mut seen = HashSet::new();
    let mut queue: VecDeque<_> = roots.into_iter().map(|p| (p, 0)).collect();
    for _ in 0..6000 {
        let (p, d) = queue.pop_front()?;
        if !seen.insert(p.clone()) {
            continue;
        }
        if valid(&p) {
            return Some(p);
        }
        if d < 4 && p.join("python_embeded/python.exe").is_file() {
            for entry in fs::read_dir(&p).into_iter().flatten().flatten().take(128) {
                if valid(&entry.path()) {
                    return Some(entry.path());
                }
            }
        }
        if d == 4 {
            continue;
        }
        if let Ok(entries) = fs::read_dir(&p) {
            for e in entries.flatten().take(1024) {
                if queue.len() >= 12000 {
                    break;
                }
                let name = e.file_name();
                let s = name.to_string_lossy();
                if !s.starts_with('.')
                    && !matches!(
                        s.as_ref(),
                        "target" | "node_modules" | "venv" | "__pycache__"
                    )
                    && e.file_type().is_ok_and(|t| t.is_dir())
                {
                    queue.push_back((e.path(), d + 1))
                }
            }
        }
    }
    None
}
pub fn dir(c: &V) -> Option<PathBuf> {
    if let Some(p) = configured(c, "comfyDir", "COMFYUI_DIR") {
        return valid(&p).then_some(p);
    }
    let mut roots = vec![];
    for p in [
        env::current_dir().ok(),
        env::current_exe().ok(),
        env::home_dir(),
    ]
    .into_iter()
    .flatten()
    {
        roots.extend(
            p.ancestors()
                .take(7)
                .filter(|a| a.parent().is_some())
                .map(Path::to_owned),
        )
    }
    scan(roots)
}
pub fn python(c: &V, dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = configured(c, "pythonPath", "COMFYUI_PYTHON") {
        return p.is_file().then_some(p);
    }
    if let Some(dir) = dir {
        for a in dir.ancestors().take(4) {
            for rel in [
                "python_embeded/python.exe",
                ".venv/Scripts/python.exe",
                "venv/Scripts/python.exe",
                ".venv/bin/python",
                "venv/bin/python",
            ] {
                let p = a.join(rel);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    for p in env::split_paths(&env::var_os("PATH")?) {
        for exe in ["python", "python3"] {
            let candidate = p.join(format!("{exe}{}", env::consts::EXE_SUFFIX));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}
pub fn count(dir: &Path) -> Result<usize> {
    Ok(fs::read_dir(dir.join("custom_nodes"))?
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            !n.starts_with('.')
                && !n.ends_with(".disabled")
                && n != "__pycache__"
                && e.path().is_dir()
        })
        .count())
}
