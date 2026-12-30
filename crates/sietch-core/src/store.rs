#[path = "storage.rs"]
mod storage;

use crate::*;
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::Utc;
use std::{
    collections::HashMap,
    fs,
    io::{Cursor, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

const MAX_PASTE: usize = 16 * 1024 * 1024;
// Generation constructs Import internally. Scope automatic placement to this request,
// including subsequent outputs for which the generator supplies synthetic coordinates.
tokio::task_local! { pub(crate) static GENERATION_SECTION: String; }

pub fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub fn atomic(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    for _ in 0..4 {
        match file.persist(path) {
            Ok(_) => return Ok(()),
            Err(e) => {
                file = e.file;
                std::thread::sleep(std::time::Duration::from_millis(25))
            }
        }
    }
    file.persist(path)?;
    Ok(())
}
/// The rename step of `atomic`, for a file that is already staged.
fn persist(mut file: tempfile::TempPath, path: &Path) -> Result<()> {
    for _ in 0..4 {
        match file.persist(path) {
            Ok(_) => return Ok(()),
            Err(e) => {
                file = e.path;
                std::thread::sleep(std::time::Duration::from_millis(25))
            }
        }
    }
    file.persist(path)?;
    Ok(())
}
pub(crate) fn absolute(p: &Path) -> Result<String> {
    Ok(display_path(&fs::canonicalize(p)?))
}
pub fn validated_external_url(raw: &str) -> Result<reqwest::Url> {
    ensure!(
        !raw.chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '\\')),
        "Invalid URL characters"
    );
    ensure!(
        raw.split_once("://").is_some_and(|(scheme, rest)| {
            (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
                && !rest.is_empty()
                && !rest.starts_with(['/', '?', '#'])
        }),
        "Expected an absolute URL"
    );
    let url = reqwest::Url::parse(raw)?;
    ensure!(
        url.host_str().is_some_and(|h| !h.is_empty()),
        "Expected an HTTP(S) URL"
    );
    Ok(url)
}

pub(crate) fn contained_file(root: &Path, path: &Path) -> Result<String> {
    let root = root.canonicalize()?;
    let file = path.canonicalize()?;
    ensure!(
        file.starts_with(&root) && file != root && file.is_file(),
        "Expected a file inside the allowed directory"
    );
    Ok(display_path(&file))
}

fn display_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    #[cfg(windows)]
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{}", rest);
    }
    s.trim_start_matches(r"\\?\").into()
}
// Discovery needs only the privacy flag, without resolving every artifact thumbnail.
pub(crate) fn local_only(dir: &str) -> Option<bool> {
    #[derive(serde::Deserialize)]
    struct Policy {
        #[serde(default, rename = "localOnly")]
        local_only: bool,
    }
    if dir.is_empty() {
        return None;
    }
    let bytes = fs::read(Path::new(dir).join("board.json")).ok()?;
    Some(serde_json::from_slice::<Policy>(&bytes).ok()?.local_only)
}

fn read(dir: &str) -> Result<SpaceBoard> {
    let mut b: SpaceBoard = serde_json::from_slice(&fs::read(Path::new(dir).join("board.json"))?)?;
    b.space_dir = dir.into();
    b.assets_dir = Path::new(dir).join("assets").to_string_lossy().into();
    b.scratch_dir = Path::new(dir).join("scratch").to_string_lossy().into();
    for a in &mut b.artifacts {
        ensure!(
            Path::new(&a.filename).file_name() == Some(a.filename.as_ref()),
            "Invalid asset filename"
        );
        a.file_path = Path::new(&b.assets_dir)
            .join(&a.filename)
            .to_string_lossy()
            .into();
        a.thumb_path = find_thumb(dir, &a.id);
    }
    Ok(b)
}
type Repair = OnceLock<Result<Option<String>, String>>;
#[derive(Default)]
struct Session {
    repairs: HashMap<String, Arc<Repair>>,
    selection: SelectionSnapshot,
    backfilling: bool,
    updated_assets: Option<HashMap<String, String>>,
    negative: HashMap<String, (u64, std::time::SystemTime)>,
    #[cfg(test)]
    attempts: usize,
    #[cfg(test)]
    fail_write: bool,
}
pub struct Store {
    sessions: Mutex<HashMap<String, Arc<Mutex<Session>>>>,
    active: Mutex<String>,
    changed: Arc<dyn Fn(SpaceBoard) + Send + Sync>,
}
impl Store {
    pub fn new(changed: Arc<dyn Fn(SpaceBoard) + Send + Sync>) -> Self {
        Self {
            sessions: Default::default(),
            active: Default::default(),
            changed,
        }
    }
    fn session(&self, d: &str) -> Arc<Mutex<Session>> {
        self.sessions
            .lock()
            .unwrap()
            .entry(d.into())
            .or_default()
            .clone()
    }
    pub fn repair_thumbnail(&self, dir: &str, artifact_id: &str) -> Result<Option<String>> {
        ensure!(valid_artifact_id(artifact_id), "Invalid artifact id");
        let dir = absolute(Path::new(dir))?;
        let session = self.session(&dir);
        let job = session
            .lock()
            .unwrap()
            .repairs
            .entry(artifact_id.to_owned())
            .or_default()
            .clone();
        let result =
            job.get_or_init(|| repair_one(&dir, artifact_id, &session).map_err(|e| e.to_string()));
        let mut guard = session.lock().unwrap();
        if guard
            .repairs
            .get(artifact_id)
            .is_some_and(|current| Arc::ptr_eq(current, &job))
        {
            guard.repairs.remove(artifact_id);
        }
        result.clone().map_err(anyhow::Error::msg)
    }
    pub fn active(&self) -> String {
        self.active.lock().unwrap().clone()
    }
    pub fn select(&self, d: &str, s: SelectionSnapshot) -> Result<()> {
        let d = absolute(Path::new(d))?;
        self.select_absolute(d, s, |_, _| {});
        Ok(())
    }
    pub(crate) fn select_absolute(
        &self,
        d: String,
        s: SelectionSnapshot,
        changed: impl FnOnce(&str, &SelectionSnapshot),
    ) {
        let session = self.session(&d);
        let mut session = session.lock().unwrap();
        session.selection = s;
        changed(&d, &session.selection);
        drop(session);
        *self.active.lock().unwrap() = d;
    }
    pub fn selection(&self, d: &str) -> Result<SelectionSnapshot> {
        let d = absolute(Path::new(d))?;
        Ok(self.session(&d).lock().unwrap().selection.clone())
    }
    pub fn list_workspace_files(&self, dir: &str) -> Result<Vec<WorkspaceFileEntry>> {
        let base = PathBuf::from(absolute(Path::new(dir))?);
        let mut files = Vec::new();
        for (scope, depth) in [("scratch", 2), ("assets", 1)] {
            let root = base.join(scope);
            if root.try_exists()? && fs::symlink_metadata(&root)?.is_dir() {
                scan_files(&root, &root, scope, depth, &mut files)?;
            }
        }
        files.sort_by(|a, b| {
            b.modified_at
                .cmp(&a.modified_at)
                .then_with(|| a.file_path.cmp(&b.file_path))
        });
        Ok(files)
    }
    pub fn open(&self, path: &Path, title: Option<String>) -> Result<SpaceBoard> {
        if title.is_some() {
            fs::create_dir_all(path)?
        }
        let d = absolute(path)?;
        let session = self.session(&d);
        let mut guard = session.lock().unwrap();
        let file = path.join("board.json");
        let fresh = !file.try_exists()?;
        let b = if fresh {
            let title = title.context("No board.json")?;
            ensure!(!title.trim().is_empty(), "Empty title");
            SpaceBoard {
                id: id(),
                title,
                space_dir: d.clone(),
                assets_dir: path_for(&d, "assets"),
                scratch_dir: path_for(&d, "scratch"),
                ..Default::default()
            }
        } else {
            ensure!(title.is_none(), "Space already exists");
            read(&d)?
        };
        for p in [&b.assets_dir, &b.scratch_dir] {
            fs::create_dir_all(p)?
        }
        thumbs_dir(&d, true)?;
        *self.active.lock().unwrap() = d.clone();
        if fresh {
            atomic(&file, &serde_json::to_vec_pretty(&b)?)?;
            (self.changed)(b.clone())
        } else if !guard.backfilling && b.artifacts.iter().any(needs_thumb) {
            guard.backfilling = true;
            drop(guard);
            let artifacts = b.artifacts.clone();
            let changed = self.changed.clone();
            let worker = session.clone();
            if std::thread::Builder::new()
                .name("thumbnail-backfill".into())
                .spawn(move || {
                    backfill_thumbs(&d, &worker, artifacts, &*changed);
                })
                .is_err()
            {
                session.lock().unwrap().backfilling = false;
            }
        }
        Ok(b)
    }
    #[cfg(test)]
    pub(crate) fn backfill_state(&self, d: &str) -> (bool, usize) {
        let session = self.session(d);
        let g = session.lock().unwrap();
        (g.backfilling, g.attempts)
    }
    #[cfg(test)]
    pub(crate) fn fail_next_write(&self, d: &str) {
        self.session(d).lock().unwrap().fail_write = true;
    }
    /// Allow nested scratch and asset paths, but never follow a link in the path.
    pub fn space_file_path(&self, dir: &str, file_path: &str) -> Result<PathBuf> {
        let space = Path::new(dir);
        ensure!(
            space.is_absolute()
                && !space
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir)),
            "Invalid space"
        );
        ensure!(!is_linked_dir(space)?, "Linked space");
        let board = fs::symlink_metadata(space.join("board.json"))?;
        ensure!(board.is_file() && !linked(&board), "Invalid board");
        let file = Path::new(file_path);
        let rel = if file.is_absolute() {
            file.strip_prefix(space)?
        } else {
            file
        };
        let mut parts = rel.components();
        ensure!(
            matches!(
                parts.next().and_then(|p| p.as_os_str().to_str()),
                Some("assets" | "thumbs" | "scratch")
            ),
            "Outside space storage"
        );
        let mut path = space.to_owned();
        for part in rel.components() {
            ensure!(
                matches!(part, std::path::Component::Normal(_))
                    && !part.as_os_str().to_string_lossy().contains([':', '\\']),
                "Invalid path"
            );
            path.push(part);
            ensure!(!linked(&fs::symlink_metadata(&path)?), "Linked file")
        }
        ensure!(
            path.is_file() && path.canonicalize()?.starts_with(space.canonicalize()?),
            "Unsafe file"
        );
        Ok(path)
    }
    /// Resolve only direct, regular files from the board, including cached thumbnails.
    pub fn media_path(&self, dir: &str, id: &str, thumb: bool) -> Result<PathBuf> {
        let space = Path::new(dir);
        ensure!(
            valid_artifact_id(id)
                && space.is_absolute()
                && !space
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir)),
            "Invalid media request"
        );
        ensure!(
            !is_linked_dir(space)? && !linked(&fs::symlink_metadata(space.join("board.json"))?),
            "Linked space"
        );
        let artifact = self
            .board(dir)?
            .artifacts
            .into_iter()
            .find(|a| a.id == id)
            .context("Unknown artifact")?;
        let root = space.join(if thumb { "thumbs" } else { "assets" });
        ensure!(!is_linked_dir(&root)?, "Linked media directory");
        let path = PathBuf::from(if thumb {
            artifact.thumb_path.context("No thumbnail")?
        } else {
            artifact.file_path
        });
        let meta = fs::symlink_metadata(&path)?;
        ensure!(
            meta.is_file()
                && !linked(&meta)
                && path.canonicalize()?.parent() == Some(root.canonicalize()?.as_path()),
            "Unsafe media file"
        );
        Ok(contained_file(&root, &path)?.into())
    }

    pub fn external_artifact_path(&self, dir: &str, id: &str) -> Result<String> {
        let artifact = self
            .board(dir)?
            .artifacts
            .into_iter()
            .find(|a| a.id == id)
            .context("Unknown artifact")?;
        let assets = Path::new(dir).join("assets");
        ensure!(!is_linked_dir(&assets)?, "Unsafe assets directory");
        contained_file(&assets, Path::new(&artifact.file_path))
    }

    pub fn save_pasted_image_base64(
        &self,
        space_dir: &str,
        filename: Option<&str>,
        mime_type: &str,
        encoded: &str,
    ) -> Result<WorkspaceFileEntry> {
        ensure!(
            encoded.len() <= MAX_PASTE.div_ceil(3) * 4,
            "Image exceeds 16 MiB"
        );
        self.save_pasted_image(space_dir, filename, mime_type, &STANDARD.decode(encoded)?)
    }
    pub fn save_pasted_image(
        &self,
        space_dir: &str,
        _filename: Option<&str>,
        mime_type: &str,
        bytes: &[u8],
    ) -> Result<WorkspaceFileEntry> {
        ensure!(
            !bytes.is_empty() && bytes.len() <= MAX_PASTE,
            "Expected an image up to 16 MiB"
        );
        let b = self.board(space_dir)?;
        let (mime, _, _) = media(bytes)?;
        ensure!(
            mime.starts_with("image/") && mime == mime_type,
            "Invalid image MIME type"
        );
        let ext = if mime == "image/jpeg" {
            "jpg"
        } else {
            &mime[6..]
        };
        let name = format!(
            "pasted-{}-{}.{}",
            Utc::now().timestamp_millis(),
            &id()[..8],
            ext
        );
        let scratch = Path::new(&b.scratch_dir);
        fs::create_dir_all(scratch)?;
        ensure!(
            absolute(scratch)? == b.scratch_dir,
            "Invalid scratch directory"
        );
        let path = scratch.join(&name);
        atomic(&path, bytes)?;
        let modified: chrono::DateTime<Utc> = path.metadata()?.modified()?.into();
        Ok(WorkspaceFileEntry {
            relative_path: format!("scratch/{name}"),
            name,
            file_path: display_path(&path),
            scope: "scratch".into(),
            mime_type: mime.into(),
            is_media: true,
            size_bytes: bytes.len() as u64,
            modified_at: modified.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
        })
    }
    pub fn board(&self, d: &str) -> Result<SpaceBoard> {
        read(&absolute(Path::new(d))?)
    }
    pub fn update_artifact_label(
        &self,
        dir: &str,
        artifact_id: &str,
        label: Option<String>,
    ) -> Result<SpaceBoard> {
        ensure!(valid_artifact_id(artifact_id), "Invalid artifact id");
        let label = label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(240).collect());
        self.update(dir, |b| {
            b.artifacts
                .iter_mut()
                .find(|a| a.id == artifact_id)
                .context("Unknown artifact")?
                .label = label;
            Ok(b.clone())
        })
    }
    pub fn update_artifact_annotation(
        &self,
        dir: &str,
        artifact_id: &str,
        annotation: Option<String>,
    ) -> Result<SpaceBoard> {
        ensure!(valid_artifact_id(artifact_id), "Invalid artifact id");
        let annotation = annotation
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(240).collect());
        self.update(dir, |b| {
            b.artifacts
                .iter_mut()
                .find(|a| a.id == artifact_id)
                .context("Unknown artifact")?
                .annotation = annotation;
            Ok(b.clone())
        })
    }
    pub fn set_local_only(&self, dir: &str, local_only: bool) -> Result<SpaceBoard> {
        self.update(dir, |b| {
            b.local_only = local_only;
            Ok(b.clone())
        })
    }

    pub fn update<T>(&self, d: &str, f: impl FnOnce(&mut SpaceBoard) -> Result<T>) -> Result<T> {
        let d = absolute(Path::new(d))?;
        let session = self.session(&d);
        let mut guard = session.lock().unwrap();
        let mut b = read(&d)?;
        b.seq += 1;
        let result = f(&mut b)?;
        let board_path = Path::new(&d).join("board.json");
        #[cfg(test)]
        let board_path = if std::mem::take(&mut guard.fail_write) {
            // A directory cannot be replaced by the temporary board file.
            Path::new(&d).join("assets")
        } else {
            board_path
        };
        atomic(&board_path, &serde_json::to_vec_pretty(&b)?)?;
        if guard.backfilling {
            guard.updated_assets = Some(
                b.artifacts
                    .iter()
                    .filter(|a| needs_thumb(a))
                    .map(|a| (a.id.clone(), a.filename.clone()))
                    .collect(),
            );
        }
        (self.changed)(b);
        Ok(result)
    }
    pub fn edit(
        &self,
        d: &str,
        notes: bool,
        moves: Vec<Move>,
        ids: Vec<String>,
    ) -> Result<SpaceBoard> {
        let mut removed = Vec::new();
        let board = self.update(d, |b| {
            macro_rules! edit {
                ($items:expr) => {{
                    $items.retain(|a| !ids.contains(&a.id));
                    for m in moves {
                        if let Some(a) = $items.iter_mut().find(|a| a.id == m.id) {
                            a.x = m.x;
                            a.y = m.y;
                            a.w = m.w.unwrap_or(a.w).max(1.);
                            a.h = m.h.unwrap_or(a.h).max(1.);
                        }
                    }
                }};
            }
            if notes {
                edit!(b.notes)
            } else {
                removed.extend(
                    b.artifacts
                        .iter()
                        .filter(|a| ids.contains(&a.id))
                        .map(|a| a.id.clone()),
                );
                edit!(b.artifacts);
            }
            Ok(b.clone())
        })?;
        for rid in removed {
            remove_thumb(&board.space_dir, &rid);
            self.session(&board.space_dir)
                .lock()
                .unwrap()
                .negative
                .remove(&rid);
        }
        Ok(board)
    }

    pub fn batch_move(
        &self,
        d: &str,
        artifacts: Vec<Move>,
        notes: Vec<Move>,
        sections: Vec<Move>,
    ) -> Result<SpaceBoard> {
        self.update(d, |b| {
            macro_rules! apply_moves {
                ($items:expr,$moves:expr,$w:expr,$h:expr) => {
                    for m in $moves {
                        if let Some(a) = $items.iter_mut().find(|a| a.id == m.id) {
                            a.x = m.x;
                            a.y = m.y;
                            a.w = m.w.unwrap_or(a.w).max($w);
                            a.h = m.h.unwrap_or(a.h).max($h);
                        }
                    }
                };
            }
            apply_moves!(b.artifacts, artifacts, 1., 1.);
            apply_moves!(b.notes, notes, 1., 1.);
            apply_moves!(b.sections, sections, 160., 120.);
            Ok(b.clone())
        })
    }

    pub fn delete_canvas(
        &self,
        d: &str,
        artifact_ids: &[String],
        note_ids: &[String],
        section_ids: &[String],
    ) -> Result<(usize, usize, usize, u64)> {
        let mut removed = Vec::new();
        let (dir, counts) = self.update(d, |b| {
            let notes = b.notes.len();
            let sections = b.sections.len();
            b.notes.retain(|n| !note_ids.contains(&n.id));
            b.sections.retain(|s| !section_ids.contains(&s.id));
            b.artifacts.retain(|a| {
                if artifact_ids.contains(&a.id) {
                    removed.push((a.id.clone(), Some(a.filename.clone())));
                    false
                } else {
                    true
                }
            });
            for a in &mut b.artifacts {
                a.parent_ids.retain(|id| !artifact_ids.contains(id));
                if a.mask_for_id
                    .as_ref()
                    .is_some_and(|id| artifact_ids.contains(id))
                {
                    a.mask_for_id = None;
                }
                for (_, name) in &mut removed {
                    if name.as_ref() == Some(&a.filename) {
                        *name = None;
                    }
                }
            }
            Ok((
                b.space_dir.clone(),
                (
                    removed.len(),
                    notes - b.notes.len(),
                    sections - b.sections.len(),
                    b.seq,
                ),
            ))
        })?;
        // Only unlink files once the board update has persisted.
        let session = self.session(&dir);
        let mut guard = session.lock().unwrap();
        let assets = Path::new(&dir).join("assets");
        for (id, name) in removed {
            remove_thumb(&dir, &id);
            guard.negative.remove(&id);
            if let Some(name) = name {
                // read() validates single-component filenames. Never follow linked assets.
                let path = assets.join(name);
                if matches!(is_linked_dir(&assets), Ok(false))
                    && fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && !linked(&m))
                    && contained_file(&assets, &path).is_ok()
                {
                    let _ = fs::remove_file(path);
                }
            }
        }
        Ok(counts)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn arrange_section(
        &self,
        d: &str,
        id: Option<String>,
        title: String,
        artifact_ids: &[String],
        cols: Option<usize>,
        gap: Option<f64>,
        padding: f64,
        x: Option<f64>,
        y: Option<f64>,
        color: Option<String>,
    ) -> Result<(CanvasSection, usize, u64)> {
        self.update(d, |b| {
            let mut available: HashMap<_, _> = b
                .artifacts
                .iter()
                .enumerate()
                .map(|(i, a)| (a.id.as_str(), i))
                .collect();
            let members: Vec<_> = artifact_ids
                .iter()
                .filter_map(|id| available.remove(id.as_str()))
                .collect();
            let count = members.len();
            ensure!(count > 0, "No matching artifacts");
            let pad = padding.clamp(12., 200.);
            let top_pad = pad.max(44.);
            let gap = gap.unwrap_or(28.).clamp(8., 160.);
            let cols = cols
                .unwrap_or_else(|| {
                    if count <= 4 {
                        count
                    } else {
                        ((count as f64).sqrt().ceil() as usize).min(5)
                    }
                })
                .clamp(1, count);
            let mut positions = Vec::with_capacity(count);
            let (mut grid_w, mut grid_h) = (0_f64, 0_f64);
            for row in members.chunks(cols) {
                if !positions.is_empty() {
                    grid_h += gap;
                }
                let (mut left, mut height) = (0., 0_f64);
                for &i in row {
                    let a = &b.artifacts[i];
                    positions.push((i, left, grid_h));
                    height = height.max(a.h);
                    left += a.w + gap;
                }
                grid_w = grid_w.max(left - gap);
                grid_h += height;
            }
            let w = (grid_w + 2. * pad).max(160.);
            let h = (grid_h + top_pad + pad).max(120.);
            let old = b.sections.iter().find(|s| Some(&s.id) == id.as_ref());
            let (mut sx, mut sy) = old.map_or((80., 80.), |s| (s.x, s.y));
            sx = x.unwrap_or(sx);
            sy = y.unwrap_or(sy);
            let obstacles: Vec<_> = b
                .sections
                .iter()
                .filter(|s| Some(&s.id) != id.as_ref())
                .map(|s| (s.x, s.y, s.w, s.h))
                .chain(b.notes.iter().map(|n| (n.x, n.y, n.w, n.h)))
                .chain(available.values().map(|&i| {
                    let a = &b.artifacts[i];
                    (a.x, a.y, a.w, a.h)
                }))
                .collect();
            if (old.is_none() && x.is_none() && y.is_none())
                || obstacles
                    .iter()
                    .any(|&r| rect_overlap((sx, sy, w, h), r, 0.))
            {
                (sx, sy) = free_in_rows(&obstacles, (sx, sy, w, h), sx, sx + 3120.)?;
            }
            for (i, dx, dy) in positions {
                b.artifacts[i].x = sx + pad + dx;
                b.artifacts[i].y = sy + top_pad + dy;
            }
            let section = Self::put_section(
                b,
                Move {
                    id: id.unwrap_or_default(),
                    x: sx,
                    y: sy,
                    w: Some(w),
                    h: Some(h),
                },
                title,
                color,
            );
            Ok((section, count, b.seq))
        })
    }

    pub fn section_around(
        &self,
        d: &str,
        id: Option<String>,
        title: String,
        artifact_ids: &[String],
        padding: f64,
        color: Option<String>,
    ) -> Result<CanvasSection> {
        self.update(d, |b| {
            let pad = padding.clamp(8., 200.);
            let mut cards = b.artifacts.iter().filter(|a| artifact_ids.contains(&a.id));
            let a = cards.next().context("No matching artifacts")?;
            let (mut x, mut y, mut right, mut bottom) = (a.x, a.y, a.x + a.w, a.y + a.h);
            for a in cards {
                x = x.min(a.x);
                y = y.min(a.y);
                right = right.max(a.x + a.w);
                bottom = bottom.max(a.y + a.h);
            }
            let m = Move {
                id: id.unwrap_or_default(),
                x: x - pad,
                y: y - pad,
                w: Some(right - x + 2. * pad),
                h: Some(bottom - y + 2. * pad),
            };
            Ok(Self::put_section(b, m, title, color))
        })
    }
    pub fn section(
        &self,
        d: &str,
        m: Move,
        title: String,
        color: Option<String>,
    ) -> Result<CanvasSection> {
        self.section_placed(d, false, m, title, color)
    }
    pub(crate) fn section_placed(
        &self,
        d: &str,
        auto: bool,
        mut m: Move,
        title: String,
        color: Option<String>,
    ) -> Result<CanvasSection> {
        self.update(d, |b| {
            if auto {
                (m.x, m.y) = if let Some(old) = b.sections.iter().find(|s| s.id == m.id) {
                    (old.x, old.y)
                } else {
                    place(
                        b,
                        &[],
                        m.w.unwrap_or(640.).max(160.),
                        m.h.unwrap_or(420.).max(120.),
                        None,
                        None,
                        None,
                    )?
                };
            }
            Ok(Self::put_section(b, m, title, color))
        })
    }
    fn put_section(
        b: &mut SpaceBoard,
        m: Move,
        title: String,
        color: Option<String>,
    ) -> CanvasSection {
        let title = title.trim();
        let mut section = CanvasSection {
            id: if m.id.is_empty() { id() } else { m.id },
            title: if title.is_empty() { "섹션" } else { title }.into(),
            color,
            x: m.x,
            y: m.y,
            w: m.w.unwrap_or(640.).max(160.),
            h: m.h.unwrap_or(420.).max(120.),
            created_at: Utc::now().to_rfc3339(),
        };
        if let Some(old) = b.sections.iter_mut().find(|a| a.id == section.id) {
            section.created_at = old.created_at.clone();
            section.w = m.w.unwrap_or(old.w).max(160.);
            section.h = m.h.unwrap_or(old.h).max(120.);
            *old = section.clone();
        } else {
            b.sections.push(section.clone())
        }
        section
    }
    pub fn edit_sections(&self, d: &str, moves: Vec<Move>, ids: Vec<String>) -> Result<SpaceBoard> {
        self.update(d, |b| {
            b.sections.retain(|a| !ids.contains(&a.id));
            for m in moves {
                if let Some(a) = b.sections.iter_mut().find(|a| a.id == m.id) {
                    a.x = m.x;
                    a.y = m.y;
                    a.w = m.w.unwrap_or(a.w).max(160.);
                    a.h = m.h.unwrap_or(a.h).max(120.);
                }
            }
            Ok(b.clone())
        })
    }
    pub fn note(&self, d: &str, m: Move, text: String) -> Result<CanvasNote> {
        self.note_placed(d, false, m, text, None)
    }
    pub(crate) fn note_placed(
        &self,
        d: &str,
        auto: bool,
        mut m: Move,
        text: String,
        section: Option<&str>,
    ) -> Result<CanvasNote> {
        self.update(d, |b| {
            if let Some(id) = section {
                ensure!(b.sections.iter().any(|s| s.id == id), "Unknown section");
            }
            if auto {
                (m.x, m.y) = place(
                    b,
                    &[],
                    m.w.unwrap_or(240.),
                    m.h.unwrap_or(160.),
                    None,
                    None,
                    section,
                )?;
            }
            let mut n = CanvasNote {
                id: if m.id.is_empty() { id() } else { m.id },
                text,
                x: m.x,
                y: m.y,
                w: m.w.unwrap_or(240.),
                h: m.h.unwrap_or(160.),
                created_at: Utc::now().to_rfc3339(),
            };
            if let Some(old) = b.notes.iter_mut().find(|a| a.id == n.id) {
                n.created_at = old.created_at.clone();
                n.w = m.w.unwrap_or(old.w);
                n.h = m.h.unwrap_or(old.h);
                *old = n.clone()
            } else {
                b.notes.push(n.clone())
            }
            Ok(n)
        })
    }
    pub fn bytes(
        &self,
        d: &str,
        name: String,
        mime: String,
        data: String,
        opt: Import,
    ) -> Result<CanvasArtifact> {
        let bytes = STANDARD.decode(data.rsplit(',').next().unwrap())?;
        ensure!(
            media_named(&bytes, Path::new(&name))?.0 == mime,
            "MIME type mismatch"
        );
        self.commit(d, name, bytes, opt)
    }
    pub(crate) fn agent_file(
        &self,
        d: &str,
        path: &Path,
        mut opt: Import,
        explicit_label: Option<String>,
    ) -> Result<CanvasArtifact> {
        let Some(ids) = opt.parent_ids.as_ref().filter(|v| !v.is_empty()) else {
            return self.file(d, path, opt);
        };
        let board = self.board(d)?;
        let parents: Vec<_> = ids
            .iter()
            .filter_map(|id| board.artifacts.iter().find(|a| a.id == *id))
            .collect();
        let recipe = opt.recipe.as_mut().context("Missing commit recipe")?;
        ensure!(path.is_file(), "Expected an existing media file");
        if matches!(recipe.stage, Some(ArtifactStage::Final)) {
            for parent in &parents {
                if files_equal(Path::new(&parent.file_path), path).unwrap_or(false) {
                    return self.update(d, |b| {
                        let a = b
                            .artifacts
                            .iter_mut()
                            .find(|a| a.id == parent.id)
                            .context("Parent removed")?;
                        let current = a.recipe.get_or_insert_with(|| recipe.clone());
                        current.stage = Some(ArtifactStage::Final);
                        if let Some(v) = opt.annotation.clone() {
                            a.annotation = Some(v)
                        }
                        if let Some(m) = recipe.metadata.as_ref().and_then(|v| v.as_object()) {
                            if let Some(dest) = current
                                .metadata
                                .get_or_insert_with(|| serde_json::json!({}))
                                .as_object_mut()
                            {
                                dest.extend(m.clone())
                            }
                        }
                        if let Some(v) = explicit_label.filter(|s| !s.trim().is_empty()) {
                            a.label = Some(v)
                        }
                        if let Some(v) = recipe.summary.clone().filter(|s| !s.trim().is_empty()) {
                            current.summary = Some(v)
                        }
                        if let Some(v) = recipe.method.clone().filter(|s| !s.trim().is_empty()) {
                            current.method = Some(v)
                        }
                        Ok(a.clone())
                    });
                }
            }
        }
        let mut sources: Vec<_> = parents.iter().filter_map(|a| a.recipe.as_ref()).collect();
        sources.sort_by_key(|p| {
            ![&p.checkpoint, &p.model, &p.plugin_id]
                .iter()
                .any(|v| v.as_ref().is_some_and(|s| !s.trim().is_empty()))
        });
        for p in sources {
            for (field, source) in [
                (&mut recipe.plugin_id, &p.plugin_id),
                (&mut recipe.model, &p.model),
                (&mut recipe.checkpoint, &p.checkpoint),
                (&mut recipe.prompt, &p.prompt),
                (&mut recipe.job_id, &p.job_id),
            ] {
                if field.as_ref().is_none_or(|s| s.trim().is_empty()) {
                    *field = source.clone();
                }
            }
            recipe.seed = recipe.seed.or(p.seed);
            recipe.steps = recipe.steps.or(p.steps);
            recipe.cfg = recipe.cfg.or(p.cfg);
            if recipe.loras.as_ref().is_none_or(Vec::is_empty) {
                recipe.loras = p.loras.clone()
            }
            for (field, source) in [
                (&mut recipe.params, &p.params),
                (&mut recipe.metadata, &p.metadata),
            ] {
                if field.as_ref().is_none_or(|v| {
                    v.is_null()
                        || v.as_object().is_some_and(|o| o.is_empty())
                        || v.as_array().is_some_and(Vec::is_empty)
                        || v.as_str().is_some_and(|s| s.trim().is_empty())
                }) {
                    *field = source.clone()
                }
            }
        }
        self.file(d, path, opt)
    }
    pub fn file(&self, d: &str, path: &Path, opt: Import) -> Result<CanvasArtifact> {
        ensure!(path.is_file(), "Expected an existing media file");
        // Reject unsupported sources before copying what may be gigabytes.
        media_kind(media_from_file(path)?.0, opt.media_kind)?;
        let mut source = std::io::BufReader::with_capacity(1024 * 1024, fs::File::open(path)?);
        let mut staged = stage(d)?;
        std::io::copy(&mut source, &mut staged)?;
        staged.as_file().sync_all()?;
        let staged = staged.into_temp_path();
        // The source may have changed during the copy, so describe what was copied.
        let info = media_file_named(&staged, path)?;
        let name = path.file_name().unwrap().to_string_lossy().into();
        self.commit_staged(d, name, staged, info, opt)
    }
    pub fn commit(
        &self,
        d: &str,
        name: String,
        data: Vec<u8>,
        opt: Import,
    ) -> Result<CanvasArtifact> {
        let info = media_named(&data, Path::new(&name))?;
        media_kind(info.0, opt.media_kind)?;
        let mut staged = stage(d)?;
        staged.write_all(&data)?;
        staged.as_file().sync_all()?;
        self.commit_staged(d, name, staged.into_temp_path(), info, opt)
    }
    /// Publishes a complete file already staged in the assets directory. Decoding happens before
    /// the board is locked.
    fn commit_staged(
        &self,
        d: &str,
        name: String,
        staged: tempfile::TempPath,
        (mime, width, height): (&'static str, u32, u32),
        opt: Import,
    ) -> Result<CanvasArtifact> {
        let mime = if mime == "video/mp4"
            && Path::new(&name)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("mov"))
        {
            "video/quicktime"
        } else {
            mime
        };

        let kind = media_kind(mime, opt.media_kind)?;
        let len = fs::metadata(&staged)?.len();
        let (w, h) = card_size(width, height, kind);
        let duration_secs = if kind == MediaKind::Audio {
            audio_duration(&staged, mime)
        } else {
            None
        };
        let uid = id();
        let stem = Path::new(&name)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .filter(|c| c.is_alphanumeric() || "-_ ".contains(*c))
            .take(48)
            .collect::<String>();
        let ext = match mime {
            "video/quicktime" => "mov",
            "audio/mpeg" => "mp3",
            "audio/mp4" => "m4a",
            _ => mime.rsplit('/').next().unwrap(),
        };
        let filename = format!("{stem}-{uid}.{ext}");
        let thumb = if !thumb_worthwhile(kind, width, height, len) {
            None
        } else if kind == MediaKind::Video {
            build_video_thumb(&staged)
        } else if mime != "image/gif" && len <= MAX_SOURCE {
            build_thumb(&fs::read(&staged)?, mime, width, height, kind)
        } else {
            None
        };
        let mut written = None;
        let mut written_thumb = None;
        let mut negative = None;
        let result = self.update(d, |b| {
            let parents = opt.parent_ids.unwrap_or_default();
            let generated = GENERATION_SECTION.try_with(Clone::clone).ok();
            let (x, y) = if generated.is_some() {
                (None, None)
            } else {
                (opt.x, opt.y)
            };
            let (x, y) = place(
                b,
                &parents,
                w,
                h,
                x,
                y,
                opt.section_id.as_deref().or(generated.as_deref()),
            )?;
            let file_path = path_for(&b.assets_dir, &filename);
            persist(staged, Path::new(&file_path))?;
            written = Some(file_path.clone());
            let thumb_path = if let Some((ext, bytes)) = &thumb {
                let tp = thumb_path(&thumbs_dir(&b.space_dir, true)?, &uid, ext)?;
                atomic(&tp, bytes)?;
                written_thumb = Some((b.space_dir.clone(), uid.clone()));
                Some(tp.to_string_lossy().into())
            } else {
                None
            };
            let a = CanvasArtifact {
                id: uid,
                filename,
                file_path,
                thumb_path,
                mime_type: mime.into(),
                media_kind: kind,
                duration_secs,
                width,
                height,
                x,
                y,
                w,
                h,
                parent_ids: parents,
                mask_for_id: opt.mask_for_id,
                label: opt.label,
                annotation: opt.annotation,
                recipe: opt.recipe,
                created_at: Utc::now().to_rfc3339(),
            };
            if needs_thumb(&a) && thumb_worthwhile(kind, width, height, len) {
                if let Ok(modified) = fs::metadata(&a.file_path).and_then(|m| m.modified()) {
                    negative = Some((self.session(&b.space_dir), a.id.clone(), modified));
                }
            }
            b.artifacts.push(a.clone());
            Ok(a)
        });
        if result.is_ok() {
            if let Some((session, id, modified)) = negative {
                session.lock().unwrap().negative.insert(id, (len, modified));
            }
        } else {
            if let Some(p) = written {
                let _ = fs::remove_file(p);
            }
            if let Some((dir, uid)) = written_thumb {
                remove_thumb(&dir, &uid);
            }
        }
        result
    }
}
fn path_for(d: &str, name: &str) -> String {
    Path::new(d).join(name).to_string_lossy().into()
}
fn stage(d: &str) -> Result<tempfile::NamedTempFile> {
    let assets = Path::new(&absolute(Path::new(d))?).join("assets");
    Ok(tempfile::NamedTempFile::new_in(assets)?)
}
pub(crate) fn media_kind(mime: &str, requested: Option<MediaKind>) -> Result<MediaKind> {
    let video = mime.starts_with("video/");
    let audio = mime.starts_with("audio/");
    let kind = requested.unwrap_or(if audio {
        MediaKind::Audio
    } else if video {
        MediaKind::Video
    } else {
        MediaKind::Image
    });
    ensure!(
        video == (kind == MediaKind::Video) && audio == (kind == MediaKind::Audio),
        "Media kind mismatch"
    );
    Ok(kind)
}
fn files_equal(a: &Path, b: &Path) -> Result<bool> {
    const CHUNK: u64 = 64 * 1024;
    let (ma, mb) = (fs::metadata(a)?, fs::metadata(b)?);
    if !ma.is_file() || !mb.is_file() || ma.len() != mb.len() {
        return Ok(false);
    }
    let (mut a, mut b) = (fs::File::open(a)?, fs::File::open(b)?);
    let (mut x, mut y) = (Vec::new(), Vec::new());
    loop {
        x.clear();
        y.clear();
        // `read_to_end` fills whole chunks, so short reads cannot misalign the streams.
        Read::by_ref(&mut a).take(CHUNK).read_to_end(&mut x)?;
        Read::by_ref(&mut b).take(CHUNK).read_to_end(&mut y)?;
        if x != y {
            return Ok(false);
        }
        if x.is_empty() {
            return Ok(true);
        }
    }
}
// Box sizes include their headers. A zero size extends to the end of the parent.
fn boxes_of<'a>(mut data: &'a [u8], kind: &'static [u8; 4]) -> impl Iterator<Item = &'a [u8]> {
    std::iter::from_fn(move || loop {
        let tag = data.get(4..8)?;
        let (header, size) = match u32::from_be_bytes(data[..4].try_into().ok()?) {
            0 => (8, data.len()),
            1 => (
                16,
                usize::try_from(u64::from_be_bytes(data.get(8..16)?.try_into().ok()?)).ok()?,
            ),
            n => (8, n as usize),
        };
        let payload = data.get(header..size)?;
        data = &data[size..];
        if tag == kind {
            return Some(payload);
        }
    })
}
fn track_size(data: &[u8]) -> Option<(u32, u32)> {
    let matrix = match data.first()? {
        0 => 40,
        1 => 52,
        _ => return None,
    };
    let field = |i: usize| Some(u32::from_be_bytes(data.get(i..i + 4)?.try_into().ok()?));
    let (w, h) = (field(matrix + 36)? >> 16, field(matrix + 40)? >> 16);
    if w == 0 || h == 0 {
        return None;
    }
    let swap = field(matrix)? == 0
        && field(matrix + 16)? == 0
        && field(matrix + 4)? != 0
        && field(matrix + 12)? != 0;
    Some(if swap { (h, w) } else { (w, h) })
}
const AUDIO_WIDTH: u32 = 320;
const AUDIO_HEIGHT: u32 = 112;
type MediaInfo = (&'static str, u32, u32);

fn audio_info(mime: &'static str) -> MediaInfo {
    (mime, AUDIO_WIDTH, AUDIO_HEIGHT)
}

fn audio_header(data: &[u8], name: &Path) -> Option<MediaInfo> {
    let mime = if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WAVE") {
        "audio/wav"
    } else if data.starts_with(b"OggS") {
        "audio/ogg"
    } else if data.starts_with(b"fLaC") {
        "audio/flac"
    } else if data.starts_with(b"ID3")
        || (data.len() >= 2
            && data[0] == 0xff
            && data[1] & 0xe0 == 0xe0
            && (name
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("mp3"))
                || (data.len() >= 4
                    && data[1] & 0x18 != 0x08
                    && data[1] & 6 == 2
                    && (1..15).contains(&(data[2] >> 4))
                    && data[2] & 12 != 12
                    && data[3] & 3 != 2)))
    {
        "audio/mpeg"
    } else {
        return None;
    };
    Some(audio_info(mime))
}

fn mp4_info(head: &[u8], moov: &[u8], name: &Path) -> MediaInfo {
    let mut sound = false;
    let mut video = false;
    for handler in boxes_of(moov, b"trak")
        .flat_map(|t| boxes_of(t, b"mdia"))
        .flat_map(|m| boxes_of(m, b"hdlr"))
    {
        match handler.get(8..12) {
            Some(b"vide") => video = true,
            Some(b"soun") => sound = true,
            _ => (),
        }
    }
    let brand = &head[8..12];
    if !video
        && (sound
            || matches!(brand, b"M4A " | b"M4B ")
            || name
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("m4a")))
    {
        return audio_info("audio/mp4");
    }
    let (w, h) = tracks_dimensions(boxes_of(moov, b"trak")).unwrap_or((320, 180));
    let mime = if brand == b"qt  " {
        "video/quicktime"
    } else {
        "video/mp4"
    };
    (mime, w, h)
}

fn tracks_dimensions<'a>(tracks: impl Iterator<Item = &'a [u8]>) -> Option<(u32, u32)> {
    tracks
        .filter_map(|trak| {
            let handler = boxes_of(trak, b"mdia")
                .flat_map(|m| boxes_of(m, b"hdlr"))
                .next()?;
            if handler.get(8..12)? != b"vide" {
                return None;
            }
            let tkhd = boxes_of(trak, b"tkhd").next()?;
            let (w, h) = track_size(tkhd)?;
            Some((tkhd[3] & 1 != 0, w, h))
        })
        .max_by_key(|&(enabled, w, h)| (enabled, u64::from(w) * u64::from(h)))
        .map(|(_, w, h)| (w, h))
}
// Reads an EBML variable-length integer as (raw, value, length).
fn vint(data: &[u8]) -> Option<(u64, u64, usize)> {
    let len = data.first()?.leading_zeros() as usize + 1;
    if len > 8 {
        return None;
    }
    let raw = data
        .get(..len)?
        .iter()
        .fold(0, |n, b| (n << 8) | u64::from(*b));
    Some((raw, raw & ((1 << (7 * len)) - 1), len))
}
// Live recorders leave the Segment size unknown, and files may be cut short.
// Both cases extend to the end of the parent.
fn ebml_of(mut data: &[u8], id: u64) -> impl Iterator<Item = &[u8]> {
    std::iter::from_fn(move || loop {
        let (tag, _, n) = vint(data)?;
        let (_, size, m) = vint(&data[n..])?;
        let body = &data[n + m..];
        let unknown = size == (1 << (7 * m)) - 1;
        let end = if unknown {
            body.len()
        } else {
            usize::try_from(size).map_or(body.len(), |s| s.min(body.len()))
        };
        let (payload, rest) = body.split_at(end);
        data = rest;
        if tag == id {
            return Some(payload);
        }
    })
}
fn webm_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    const SEGMENT: u64 = 0x1853_8067;
    const TRACKS: u64 = 0x1654_AE6B;
    const TRACK_ENTRY: u64 = 0xAE;
    const VIDEO: u64 = 0xE0;
    const PIXEL_WIDTH: u64 = 0xB0;
    const PIXEL_HEIGHT: u64 = 0xBA;
    let size = |video: &[u8], id| {
        let raw = ebml_of(video, id).next().filter(|v| v.len() <= 8)?;
        let n = raw.iter().fold(0, |n, b| (n << 8) | u64::from(*b));
        u32::try_from(n).ok().filter(|n| *n > 0)
    };
    ebml_of(data, SEGMENT)
        .flat_map(|s| ebml_of(s, TRACKS))
        .flat_map(|t| ebml_of(t, TRACK_ENTRY))
        .flat_map(|t| ebml_of(t, VIDEO))
        .find_map(|v| Some((size(v, PIXEL_WIDTH)?, size(v, PIXEL_HEIGHT)?)))
}
pub(crate) fn media(data: &[u8]) -> Result<(&'static str, u32, u32)> {
    media_named(data, Path::new(""))
}
pub fn import_mime(data: &[u8], name: &Path) -> Result<&'static str> {
    Ok(media_named(data, name)?.0)
}
fn media_named(data: &[u8], name: &Path) -> Result<MediaInfo> {
    if let Some(info) = audio_header(data, name) {
        return Ok(info);
    }
    if data.len() >= 12 && &data[4..8] == b"ftyp" {
        let moov = boxes_of(data, b"moov").next();
        let info = mp4_info(data, moov.unwrap_or_default(), name);
        ensure!(
            info.0 == "audio/mp4" || (moov.is_some() && boxes_of(data, b"mdat").next().is_some()),
            "Incomplete MP4"
        );
        return Ok(info);
    }
    if data.starts_with(b"\x1a\x45\xdf\xa3")
        && data[..data.len().min(4096)]
            .windows(4)
            .any(|s| s == b"webm")
    {
        let (w, h) = webm_dimensions(data).unwrap_or((320, 180));
        return Ok(("video/webm", w, h));
    }
    image_info(Cursor::new(data), supported_image(data)?)
}
fn supported_image(head: &[u8]) -> Result<image::ImageFormat> {
    use image::ImageFormat::*;
    let format = image::guess_format(head)?;
    ensure!(
        matches!(format, Png | Jpeg | WebP | Gif),
        "Unsupported format"
    );
    Ok(format)
}
fn image_info(
    source: impl std::io::BufRead + Seek,
    format: image::ImageFormat,
) -> Result<(&'static str, u32, u32)> {
    let (w, h) = image::ImageReader::with_format(source, format).into_dimensions()?;
    ensure!(w > 0 && h > 0, "Empty image");
    Ok((format.to_mime_type(), w, h))
}
/// Walks the top-level boxes without reading media data. Returns the movie metadata and whether media data was found.
fn mp4_moov(file: &mut fs::File) -> Result<(Option<Vec<u8>>, bool)> {
    const MAX_MOOV: u64 = 32 * 1024 * 1024;
    const MAX_BOXES: usize = 4096;
    let len = file.metadata()?.len();
    let (mut at, mut mdat, mut moov) = (0u64, false, None);
    for _ in 0..MAX_BOXES {
        file.seek(SeekFrom::Start(at))?;
        let mut head = Vec::with_capacity(16);
        Read::by_ref(file).take(16).read_to_end(&mut head)?;
        if head.len() < 8 {
            break;
        }
        let (header, size) = match u32::from_be_bytes(head[..4].try_into()?) {
            0 => (8, len.saturating_sub(at)),
            1 if head.len() == 16 => (16, u64::from_be_bytes(head[8..].try_into()?)),
            1 => break,
            n => (8, u64::from(n)),
        };
        if size < header {
            break;
        }
        match &head[4..8] {
            b"mdat" => mdat = true,
            b"moov" if moov.is_none() => {
                let mut payload = Vec::new();
                if size - header <= MAX_MOOV {
                    file.seek(SeekFrom::Start(at + header))?;
                    Read::by_ref(file)
                        .take(size - header)
                        .read_to_end(&mut payload)?;
                }
                moov = Some(payload);
            }
            _ => (),
        }
        if mdat && moov.is_some() {
            break;
        }
        // Sizes are at least 8, so this always advances.
        at = match at.checked_add(size) {
            Some(next) if next < len => next,
            _ => break,
        };
    }
    Ok((moov, mdat))
}
/// Like `media`, but bounded in memory however large the file is.
pub(crate) fn media_from_file(path: &Path) -> Result<(&'static str, u32, u32)> {
    media_file_named(path, path)
}
fn media_file_named(path: &Path, name: &Path) -> Result<MediaInfo> {
    const WEBM_PREFIX: u64 = 512 * 1024;
    let mut file = fs::File::open(path)?;
    let mut head = Vec::new();
    Read::by_ref(&mut file).take(4096).read_to_end(&mut head)?;
    if let Some(info) = audio_header(&head, name) {
        return Ok(info);
    }
    if head.len() >= 12 && &head[4..8] == b"ftyp" {
        let (moov, mdat) = mp4_moov(&mut file)?;
        let info = mp4_info(&head, moov.as_deref().unwrap_or_default(), name);
        ensure!(
            info.0 == "audio/mp4" || (moov.is_some() && mdat),
            "Incomplete MP4"
        );
        return Ok(info);
    }
    if head.starts_with(b"\x1a\x45\xdf\xa3") {
        Read::by_ref(&mut file)
            .take(WEBM_PREFIX - head.len() as u64)
            .read_to_end(&mut head)?;
        return media(&head);
    }
    let format = supported_image(&head)?;
    file.rewind()?;
    image_info(std::io::BufReader::new(file), format)
}
const THUMB_MAX_EDGE: u32 = 768;
const THUMB_MIN_BYTES: usize = 256 * 1024;
const THUMB_EXTS: [&str; 3] = ["jpg", "webp", "png"];

pub(crate) fn valid_artifact_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

const MAX_SOURCE: u64 = 64 * 1024 * 1024;

pub(crate) fn is_linked_dir(path: &Path) -> Result<bool> {
    let meta = fs::symlink_metadata(path)?;
    Ok(!meta.is_dir() || linked(&meta))
}
pub(crate) fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.is_symlink()
}

// Always derive the path from the board filename, never a persisted absolute path.
// Videos have no size limit, because ffmpeg reads them from the returned path.
fn open_asset(dir: &str, filename: &str, kind: MediaKind) -> Result<Option<(PathBuf, fs::File)>> {
    ensure!(
        Path::new(filename).file_name() == Some(filename.as_ref()),
        "Invalid asset filename"
    );
    let assets = Path::new(dir).join("assets");
    ensure!(!is_linked_dir(&assets)?, "Unsafe assets directory");
    let path = assets.join(filename);
    let meta = match fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(meta.is_file() && !meta.is_symlink(), "Unsafe asset file");
    let file = fs::File::open(&path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && (kind == MediaKind::Video || meta.len() <= MAX_SOURCE),
        "Invalid or oversized thumbnail source"
    );
    ensure!(
        path.canonicalize()?.parent() == Some(assets.canonicalize()?.as_path())
            && !is_linked_dir(&assets)?,
        "Unsafe asset path"
    );
    Ok(Some((path, file)))
}
fn read_asset(file: fs::File) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(MAX_SOURCE + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_SOURCE,
        "Oversized thumbnail source"
    );
    Ok(bytes)
}
fn board_artifact(dir: &str, id: &str) -> Result<Option<CanvasArtifact>> {
    let b: SpaceBoard = serde_json::from_slice(&fs::read(Path::new(dir).join("board.json"))?)?;
    Ok(b.artifacts.into_iter().find(|a| a.id == id))
}
fn repair_one(dir: &str, id: &str, session: &Mutex<Session>) -> Result<Option<String>> {
    let Some(a) = board_artifact(dir, id)? else {
        return Ok(None);
    };
    thumbs_dir(dir, true)?;
    if a.media_kind == MediaKind::Audio || a.mime_type == "image/gif" {
        return Ok(None);
    }
    let Some((path, file)) = open_asset(dir, &a.filename, a.media_kind)? else {
        return Ok(None);
    };
    let image = if a.media_kind == MediaKind::Video {
        None
    } else {
        let data = read_asset(file)?;
        let (mime, w, h) = media(&data)?;
        if !mime.starts_with("image/") || mime == "image/gif" {
            return Ok(None);
        }
        Some((data, mime, w, h))
    };
    #[cfg(test)]
    {
        session.lock().unwrap().attempts += 1;
    }
    let result = match &image {
        Some((data, mime, w, h)) => build_thumb(data, mime, *w, *h, a.media_kind),
        None => build_video_thumb(&path),
    };
    let mut guard = session.lock().unwrap();
    if !board_artifact(dir, id)?
        .is_some_and(|now| now.filename == a.filename && now.media_kind == a.media_kind)
    {
        return Ok(None);
    }
    let thumbs = thumbs_dir(dir, false)?;
    guard.negative.remove(id);
    let mut repaired = None;
    for ext in THUMB_EXTS {
        let path = thumb_path(&thumbs, id, ext)?;
        if let Some((_, bytes)) = result.as_ref().filter(|(kind, _)| *kind == ext) {
            atomic(&path, bytes)?;
            repaired = Some(path.to_string_lossy().into_owned());
        } else if path.try_exists()? {
            fs::remove_file(path)?;
        }
    }
    Ok(repaired)
}
fn thumbs_dir(dir: &str, create: bool) -> Result<PathBuf> {
    let path = Path::new(dir).join("thumbs");
    if create {
        if let Err(e) = fs::create_dir(&path) {
            ensure!(e.kind() == std::io::ErrorKind::AlreadyExists, "{e}");
        }
    }
    ensure!(!is_linked_dir(&path)?, "Unsafe thumbnail directory");
    Ok(path)
}

fn thumb_path(thumbs: &Path, id: &str, ext: &str) -> Result<PathBuf> {
    ensure!(
        valid_artifact_id(id) && THUMB_EXTS.contains(&ext),
        "Invalid thumbnail name"
    );
    let name = format!("{id}.{ext}");
    let path = thumbs.join(&name);
    ensure!(
        path.parent() == Some(thumbs) && path.file_name() == Some(name.as_ref()),
        "Invalid thumbnail path"
    );
    match fs::symlink_metadata(&path) {
        Ok(meta) => ensure!(meta.is_file(), "Unsafe thumbnail file"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    Ok(path)
}

fn find_thumb(dir: &str, id: &str) -> Option<String> {
    let thumbs = thumbs_dir(dir, false).ok()?;
    THUMB_EXTS.iter().find_map(|ext| {
        let p = thumb_path(&thumbs, id, ext).ok()?;
        let mut header = [0; 12];
        let mut file = fs::File::open(&p).ok()?;
        file.read_exact(&mut header).ok()?;
        if !(header.starts_with(&[0xff, 0xd8, 0xff])
            || header.starts_with(b"\x89PNG\r\n\x1a\n")
            || (header.starts_with(b"RIFF") && &header[8..] == b"WEBP"))
        {
            return None;
        }
        std::io::Seek::rewind(&mut file).ok()?;
        let (w, h) = image::ImageReader::new(std::io::BufReader::new(file))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()?;
        (w > 0 && h > 0 && w.max(h) <= THUMB_MAX_EDGE).then(|| p.to_string_lossy().into())
    })
}

fn remove_thumb(dir: &str, id: &str) {
    let Ok(thumbs) = thumbs_dir(dir, false) else {
        return;
    };
    for ext in THUMB_EXTS {
        if let Ok(p) = thumb_path(&thumbs, id, ext) {
            let _ = fs::remove_file(p);
        }
    }
}

fn build_thumb(
    data: &[u8],
    mime: &str,
    width: u32,
    height: u32,
    kind: MediaKind,
) -> Option<(&'static str, Vec<u8>)> {
    if matches!(kind, MediaKind::Audio | MediaKind::Video) || mime == "image/gif" {
        return None;
    }
    if width.max(height) <= THUMB_MAX_EDGE && data.len() <= THUMB_MIN_BYTES {
        return None;
    }
    if data.len() as u64 > MAX_SOURCE {
        return None;
    }
    let mut reader = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP)
    ) {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    let resized = if img.width().max(img.height()) > THUMB_MAX_EDGE {
        img.resize(
            THUMB_MAX_EDGE,
            THUMB_MAX_EDGE,
            image::imageops::FilterType::Triangle,
        )
    } else {
        img
    };
    let needs_alpha = kind == MediaKind::Mask
        || (resized.color().has_alpha() && resized.to_rgba8().pixels().any(|p| p.0[3] < 255));
    let mut buf = Vec::new();
    let ext = if needs_alpha {
        resized
            .write_to(&mut Cursor::new(&mut buf), image::ImageFormat::WebP)
            .ok()?;
        "webp"
    } else {
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 82);
        enc.encode_image(&resized.to_rgb8()).ok()?;
        "jpg"
    };
    (buf.len() < data.len()).then_some((ext, buf))
}

/// Extracts a poster frame with ffmpeg, which reads the file from disk.
fn build_video_thumb(path: &Path) -> Option<(&'static str, Vec<u8>)> {
    // Shared by both attempts, so a stuck decoder cannot take twice as long.
    let deadline = Instant::now() + Duration::from_secs(15);
    // Frame 0 is often black, but very short clips have nothing later.
    let jpeg =
        video_frame(path, Some("0.1"), deadline).or_else(|| video_frame(path, None, deadline))?;
    Some(("jpg", jpeg))
}

fn video_frame(path: &Path, seek: Option<&str>, deadline: Instant) -> Option<Vec<u8>> {
    const MAX_FRAME: u64 = 16 * 1024 * 1024;
    let mut cmd = Command::new("ffmpeg");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error"])
        .args(["-protocol_whitelist", "file"]);
    if let Some(seek) = seek {
        cmd.args(["-ss", seek]);
    }
    let edge = THUMB_MAX_EDGE;
    let scale =
        format!("scale='min({edge},iw)':'min({edge},ih)':force_original_aspect_ratio=decrease");
    cmd.arg("-i")
        .arg(path)
        .args(["-frames:v", "1", "-vf", &scale, "-q:v", "4"])
        .args(["-f", "image2pipe", "-vcodec", "mjpeg", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let bytes = bounded_output(cmd, deadline, MAX_FRAME)?;
    bytes.starts_with(&[0xff, 0xd8, 0xff]).then_some(bytes)
}

fn audio_duration(path: &Path, mime: &str) -> Option<f64> {
    let mut cmd = Command::new("ffprobe");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.args([
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-show_entries",
        "format=duration",
        "-of",
        "default=noprint_wrappers=1:nokey=1",
        "-i",
    ])
    .arg(path)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    bounded_output(cmd, Instant::now() + Duration::from_secs(5), 128)
        .and_then(|out| std::str::from_utf8(&out).ok()?.trim().parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d > 0.)
        .or_else(|| {
            if mime == "audio/wav" {
                wav_duration(path)
            } else {
                None
            }
        })
}

fn wav_duration(path: &Path) -> Option<f64> {
    let mut file = fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut at = 12;
    let mut rate = None;
    for _ in 0..256 {
        file.seek(SeekFrom::Start(at)).ok()?;
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk).ok()?;
        let size = u32::from_le_bytes(chunk[4..].try_into().ok()?) as u64;
        at += 8 + size;
        if at > len {
            return None;
        }
        match &chunk[..4] {
            b"fmt " if size >= 16 => {
                let mut fmt = [0; 12];
                file.read_exact(&mut fmt).ok()?;
                rate = Some(u32::from_le_bytes(fmt[8..].try_into().ok()?)).filter(|r| *r > 0);
            }
            b"data" if size > 0 => return Some(size as f64 / rate? as f64),
            _ => (),
        }
        at += size % 2;
    }
    None
}

fn bounded_output(mut cmd: Command, deadline: Instant, limit: u64) -> Option<Vec<u8>> {
    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take()?;
    // Read concurrently so a full pipe cannot stall the child or the timeout.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout.take(limit).read_to_end(&mut bytes);
        let _ = tx.send(result.map(|_| bytes));
    });
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let bytes = rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .ok()?
        .ok()?;
    status.success().then_some(bytes)
}

fn needs_thumb(a: &CanvasArtifact) -> bool {
    a.media_kind != MediaKind::Audio
        && a.thumb_path.is_none()
        && valid_artifact_id(&a.id)
        && a.mime_type != "image/gif"
}

/// Small images are shown as they are. Every video needs a poster.
fn thumb_worthwhile(kind: MediaKind, width: u32, height: u32, len: u64) -> bool {
    if kind == MediaKind::Audio {
        return false;
    }
    kind == MediaKind::Video || width.max(height) > THUMB_MAX_EDGE || len > THUMB_MIN_BYTES as u64
}

fn backfill_thumbs(
    dir: &str,
    session: &Mutex<Session>,
    artifacts: Vec<CanvasArtifact>,
    changed: &dyn Fn(SpaceBoard),
) {
    let mut created = false;
    for a in artifacts.iter().filter(|a| needs_thumb(a)) {
        let Ok(Some((path, file))) = open_asset(dir, &a.filename, a.media_kind) else {
            continue;
        };
        let Ok(meta) = file.metadata() else {
            continue;
        };
        if !meta.is_file() || !thumb_worthwhile(a.media_kind, a.width, a.height, meta.len()) {
            continue;
        }
        let stamp = meta.modified().ok().map(|m| (meta.len(), m));
        if stamp.is_some() && session.lock().unwrap().negative.get(&a.id).copied() == stamp {
            continue;
        }
        let data = if a.media_kind == MediaKind::Video {
            None
        } else {
            let Ok(data) = read_asset(file) else {
                continue;
            };
            Some(data)
        };
        #[cfg(test)]
        {
            session.lock().unwrap().attempts += 1;
        }
        let thumb = match &data {
            Some(data) => build_thumb(data, &a.mime_type, a.width, a.height, a.media_kind),
            None => build_video_thumb(&path),
        };
        let Some((ext, bytes)) = thumb else {
            if let Some(stamp) = stamp {
                session.lock().unwrap().negative.insert(a.id.clone(), stamp);
            }
            continue;
        };
        // Serialize publication with edits so deletion during decode wins.
        let guard = session.lock().unwrap();
        if guard
            .updated_assets
            .as_ref()
            .is_some_and(|items| items.get(&a.id) != Some(&a.filename))
        {
            continue;
        }
        let Ok(path) = thumbs_dir(dir, false).and_then(|t| thumb_path(&t, &a.id, ext)) else {
            continue;
        };
        created |= atomic(&path, &bytes).is_ok();
    }
    let mut guard = session.lock().unwrap();
    guard.backfilling = false;
    guard.updated_assets = None;
    if created {
        if let Ok(board) = read(dir) {
            changed(board);
        }
    }
}

type Rect = (f64, f64, f64, f64);
fn rect_overlap((x, y, w, h): Rect, (ox, oy, ow, oh): Rect, gap: f64) -> bool {
    x < ox + ow + gap && x + w + gap > ox && y < oy + oh + gap && y + h + gap > oy
}

fn overlaps_section(b: &SpaceBoard, ignore_idx: usize, rect: Rect) -> bool {
    const SEC_GAP: f64 = 16.;
    b.sections
        .iter()
        .enumerate()
        .any(|(i, s)| i != ignore_idx && rect_overlap(rect, (s.x, s.y, s.w, s.h), SEC_GAP))
}

// Sweep right across each row, then resume below the tallest blocker encountered.
fn free_in_rows(
    obstacles: &[Rect],
    (mut x, mut y, w, h): Rect,
    left: f64,
    right: f64,
) -> Result<(f64, f64)> {
    let mut bottom = y;
    for _ in 0..=obstacles.len() {
        let Some(&(ox, oy, ow, oh)) = obstacles
            .iter()
            .find(|&&r| rect_overlap((x, y, w, h), r, 64.))
        else {
            return Ok((x, y));
        };
        x = ox + ow + 64.;
        bottom = bottom.max(oy + oh + 64.);
        if x + w > right {
            x = left;
            y = bottom;
        }
    }
    bail!("Cannot find free canvas space")
}

fn place(
    b: &mut SpaceBoard,
    ids: &[String],
    w: f64,
    h: f64,
    x: Option<f64>,
    y: Option<f64>,
    section_id: Option<&str>,
) -> Result<(f64, f64)> {
    let parents: Vec<_> = b.artifacts.iter().filter(|a| ids.contains(&a.id)).collect();
    let mut cards: Vec<_> = b
        .artifacts
        .iter()
        .map(|a| (a.x, a.y, a.w, a.h))
        .chain(b.notes.iter().map(|a| (a.x, a.y, a.w, a.h)))
        .collect();
    let mut blocked_section = false;
    if x.is_none() && y.is_none() {
        const PAD: f64 = 32.;
        let contains = |s: &CanvasSection, x: f64, y: f64| {
            x >= s.x && x <= s.x + s.w && y >= s.y && y <= s.y + s.h
        };
        let explicit_section = b
            .sections
            .iter()
            .position(|s| Some(s.id.as_str()) == section_id);
        let inferred_section = || {
            b.sections
                .iter()
                .enumerate()
                .filter(|(_, s)| {
                    parents
                        .iter()
                        .any(|a| contains(s, a.x + a.w / 2., a.y + a.h / 2.))
                })
                .min_by(|(_, a), (_, b)| (a.w * a.h).total_cmp(&(b.w * b.h)))
                .map(|(i, _)| i)
        };
        if let Some(i) = explicit_section.or_else(inferred_section) {
            let s = &b.sections[i];
            let left = s.x + PAD;
            let top = s.y + PAD;
            let mut px = left;
            let mut py = top;
            let mut bottom = top;
            for &(cx, cy, cw, ch) in &cards {
                if contains(s, cx + cw / 2., cy + ch / 2.) {
                    bottom = bottom.max(cy + ch + PAD);
                    if cx + cw + PAD > px {
                        px = cx + cw + PAD;
                        py = cy.max(top);
                    }
                }
            }
            let right = px;
            if px + w + PAD > s.x + s.w {
                px = left;
                py = bottom;
            }
            // Move below each obstruction, including cards crossing the section boundary.
            let mut obstacles: Vec<_> = cards
                .iter()
                .filter(|&&(cx, _, cw, _)| px < cx + cw && px + w > cx)
                .collect();
            obstacles.sort_by(|a, b| a.1.total_cmp(&b.1));
            for &(_, cy, _, ch) in obstacles {
                if py < cy + ch && py + h > cy {
                    py = cy + ch + PAD;
                }
            }
            let fit = |x, y| {
                let nw = s.w.max(x + w + PAD - s.x);
                let nh = s.h.max(y + h + PAD - s.y);
                (!overlaps_section(b, i, (s.x, s.y, nw, nh))
                    && !overlaps_section(b, i, (x, y, w, h)))
                .then_some((x, y, nw, nh))
            };
            let candidate = fit(px, py).or_else(|| {
                explicit_section?;
                let mut rx = right;
                while let Some(&(cx, _, cw, _)) = cards
                    .iter()
                    .find(|&&r| rect_overlap((rx, top, w, h), r, 0.))
                {
                    rx = cx + cw + PAD;
                }
                fit(rx, top)
            });
            if let Some((x, y, nw, nh)) = candidate {
                b.sections[i].w = nw;
                b.sections[i].h = nh;
                return Ok((x, y));
            }
            blocked_section = true;
        }
        cards.extend(
            b.sections
                .iter()
                .map(|s| (s.x - PAD, s.y - PAD, s.w + 2. * PAD, s.h + 2. * PAD)),
        );
    }
    let anchor = if parents.is_empty() {
        let mut best: Option<(f64, f64)> = None;
        for &(cx, cy, cw, _) in &cards {
            let right = cx + cw;
            if best.is_none_or(|(br, _)| right >= br) {
                best = Some((right, cy));
            }
        }
        best
    } else {
        let right = parents.iter().map(|a| a.x + a.w).reduce(f64::max).unwrap();
        let avg_y = parents.iter().map(|a| a.y).sum::<f64>() / parents.len() as f64;
        Some((right, avg_y))
    };
    let mut px = x.unwrap_or_else(|| anchor.map_or(80., |(r, _)| r + 64.));
    let mut py = y.unwrap_or_else(|| anchor.map_or(80., |(_, ay)| ay));
    let min_x = b
        .artifacts
        .iter()
        .map(|a| a.x)
        .reduce(f64::min)
        .unwrap_or(80.);
    if !blocked_section && x.is_none() && y.is_none() {
        const WIDTH: f64 = 2600.;
        if parents.is_empty() {
            // A distant manually placed cluster starts its own grid.
            let mut by_x: Vec<_> = b.artifacts.iter().collect();
            by_x.sort_by(|a, b| a.x.total_cmp(&b.x));
            let (mut left, mut top) = (min_x, by_x.first().map_or(80., |a| a.y));
            let mut right = left;
            for a in by_x {
                if a.x > right + 2200. {
                    left = a.x;
                    top = a.y;
                }
                top = top.min(a.y);
                right = right.max(a.x + a.w);
            }
            return free_in_rows(&cards, (left, top, w, h), left, left + WIDTH);
        }
        if px > min_x + 2200. || px + w > min_x + WIDTH {
            px = min_x;
            py = parents.iter().map(|a| a.y + a.h).reduce(f64::max).unwrap() + 64.;
        } else if let Some(&(_, cy, _, ch)) =
            cards.iter().find(|&&r| rect_overlap((px, py, w, h), r, 0.))
        {
            // Keep the first sibling below the existing child, then fill that row.
            py = cy + ch + 64.;
        }
        return free_in_rows(&cards, (px, py, w, h), min_x, min_x + WIDTH);
    }
    for _ in 0..=cards.len() {
        if let Some((_, cy, _, ch)) = cards
            .iter()
            .find(|&&(cx, cy, cw, ch)| px < cx + cw && px + w > cx && py < cy + ch && py + h > cy)
        {
            py = cy + ch + 32.
        } else {
            return Ok((px, py));
        }
    }
    bail!("Cannot place card")
}
pub fn list_spaces(root: &Path, mut paths: Vec<PathBuf>) -> Result<Vec<SpaceSummary>> {
    if root.exists() {
        paths.extend(fs::read_dir(root)?.flatten().map(|e| e.path()))
    }
    let mut result = HashMap::new();
    for path in paths {
        if let Ok(d) = absolute(&path) {
            if let Ok(b) = read(&d) {
                let t: chrono::DateTime<Utc> =
                    path.join("board.json").metadata()?.modified()?.into();
                result.insert(
                    d.clone(),
                    SpaceSummary {
                        id: b.id,
                        title: b.title,
                        space_dir: d,
                        artifact_count: b.artifacts.len(),
                        updated_at: t.to_rfc3339(),
                    },
                );
            }
        }
    }
    let mut out: Vec<_> = result.into_values().collect();
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(out)
}

fn scan_files(
    root: &Path,
    dir: &Path,
    scope: &str,
    depth: usize,
    out: &mut Vec<WorkspaceFileEntry>,
) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name.ends_with('~') || name.starts_with("~$") {
            continue;
        }
        let path = entry.path();
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        if matches!(ext.as_str(), "tmp" | "temp" | "part" | "swp" | "crdownload") {
            continue;
        }
        let meta = match entry.metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            result => result?,
        };
        if meta.is_dir() && depth > 1 {
            scan_files(root, &path, scope, depth - 1, out)?;
        }
        if !meta.is_file() {
            continue;
        }
        let mime = match ext.as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            "gif" => "image/gif",
            "bmp" => "image/bmp",
            "svg" => "image/svg+xml",
            "mp4" | "m4v" => "video/mp4",
            "mov" => "video/quicktime",
            "webm" => "video/webm",
            "mp3" => "audio/mpeg",
            "wav" => "audio/wav",
            "ogg" => "audio/ogg",
            "flac" => "audio/flac",
            "m4a" => "audio/mp4",
            "txt" | "md" | "json" | "jsonl" | "py" | "sh" | "ps1" | "bat" | "csv" | "toml"
            | "yaml" | "yml" | "js" | "ts" | "html" | "css" | "rs" | "log" => "text/plain",
            _ => "application/octet-stream",
        };
        let modified: chrono::DateTime<Utc> = meta.modified()?.into();
        out.push(WorkspaceFileEntry {
            name,
            relative_path: path
                .strip_prefix(root)?
                .to_string_lossy()
                .replace('\\', "/"),
            file_path: path.to_string_lossy().into_owned(),
            scope: scope.into(),
            mime_type: mime.into(),
            is_media: mime.starts_with("audio/")
                || mime.starts_with("image/")
                || mime.starts_with("video/"),
            size_bytes: meta.len(),
            modified_at: modified.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
        });
    }
    Ok(())
}

pub(crate) fn card_size(width: u32, height: u32, kind: MediaKind) -> (f64, f64) {
    if kind == MediaKind::Audio {
        return (AUDIO_WIDTH as f64, AUDIO_HEIGHT as f64);
    }
    let video = kind == MediaKind::Video;
    if width == 0 || height == 0 {
        return if video { (384., 216.) } else { (320., 320.) };
    }
    let ratio = width as f64 / height as f64;
    let mut w = (330. * ratio.sqrt()).clamp(220., 540.);
    let h = w / ratio;
    if h > 480. {
        w = (480. * ratio).clamp(160., 540.)
    } else if h < 140. {
        w = (140. * ratio).clamp(220., 540.)
    }
    (w, w / ratio)
}
const WORKSPACE_LIMIT: usize = 2 * 1024 * 1024;

fn space_root(space_dir: &str) -> Result<PathBuf> {
    let root = PathBuf::from(absolute(Path::new(space_dir))?);
    ensure!(root.is_dir(), "Invalid Space directory");
    Ok(root)
}

pub fn read_workspaces(space_dir: &str) -> Result<Option<serde_json::Value>> {
    let path = space_root(space_dir)?.join("workspaces.json");
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(meta.is_file(), "Expected a regular workspaces.json file");
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(WORKSPACE_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= WORKSPACE_LIMIT,
        "Workspace data exceeds 2 MiB"
    );
    Ok(Some(serde_json::from_slice(&bytes)?))
}

pub fn write_workspaces(space_dir: &str, data: &serde_json::Value) -> Result<()> {
    let path = space_root(space_dir)?.join("workspaces.json");
    let bytes = serde_json::to_vec(data)?;
    ensure!(
        bytes.len() <= WORKSPACE_LIMIT,
        "Workspace data exceeds 2 MiB"
    );
    atomic(&path, &bytes)
}

fn skills_dir(space_dir: &str, create: bool) -> Result<PathBuf> {
    let mut path = space_root(space_dir)?;
    for part in [".agents", "skills"] {
        path.push(part);
        if create {
            fs::create_dir_all(&path)?;
        }
        if path.try_exists()? {
            ensure!(!is_linked_dir(&path)?, "Expected a local skills directory");
        }
    }
    Ok(path)
}

pub fn ensure_space_skills_dir(space_dir: &str) -> Result<String> {
    absolute(&skills_dir(space_dir, true)?)
}

fn skill_description(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(8193)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 8192 {
        bytes.truncate(bytes[..8192].iter().rposition(|&b| b == b'\n')? + 1);
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut description = None;
    for line in lines {
        if line.trim_end() == "---" {
            return description;
        }
        if let Some(value) = line.strip_prefix("description:") {
            let value = value.trim();
            let value = ['"', '\'']
                .into_iter()
                .find_map(|q| value.strip_prefix(q)?.strip_suffix(q))
                .unwrap_or(value)
                .trim();
            if !matches!(value, "" | "|" | ">" | "|-" | ">-" | "|+" | ">+") {
                description = Some(value.to_owned());
            }
        }
    }
    None
}

pub fn list_space_skills(space_dir: &str) -> Result<Vec<SpaceSkillEntry>> {
    let dir = skills_dir(space_dir, false)?;
    if !dir.try_exists()? {
        return Ok(Vec::new());
    }
    let mut skills = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || is_linked_dir(&entry.path())? {
            continue;
        }
        let file = entry.path().join("SKILL.md");
        let has_skill_md = file.symlink_metadata().is_ok_and(|m| m.is_file());
        skills.push(SpaceSkillEntry {
            name,
            path: absolute(&entry.path())?,
            has_skill_md,
            description: if has_skill_md {
                skill_description(&file)
            } else {
                None
            },
        });
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(skills)
}

fn storage_root(dir: &str) -> Result<PathBuf> {
    ensure!(!is_linked_dir(Path::new(dir))?, "Unsafe Space directory");
    let root = PathBuf::from(absolute(Path::new(dir))?);
    let board = root.join("board.json");
    let meta = fs::symlink_metadata(&board)?;
    ensure!(meta.is_file() && !linked(&meta), "Invalid board");
    serde_json::from_slice::<SpaceBoard>(&fs::read(board)?)?;
    Ok(root)
}

fn disk_usage(path: &Path, entries: Option<&mut Vec<ScratchEntry>>) -> Result<(u64, u64)> {
    let meta = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((0, 0)),
        other => other?,
    };
    if linked(&meta) {
        return Ok((0, 0));
    }
    if meta.is_file() {
        return Ok((meta.len(), 1));
    }
    let mut entries = entries;
    let (mut bytes, mut count) = (0, 0);
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            if linked(&meta) || !(meta.is_file() || meta.is_dir()) {
                continue;
            }
            let (size_bytes, file_count) = if meta.is_file() {
                (meta.len(), 1)
            } else {
                disk_usage(&path, None)?
            };
            bytes += size_bytes;
            count += file_count;
            if let Some(list) = entries.as_mut() {
                let name = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| anyhow::anyhow!("Invalid scratch filename"))?;
                list.push(ScratchEntry {
                    relative_path: name.clone(),
                    name,
                    is_dir: meta.is_dir(),
                    size_bytes,
                    file_count,
                    modified_at: chrono::DateTime::<Utc>::from(meta.modified()?).to_rfc3339(),
                });
            }
        }
    }
    Ok((bytes, count))
}

// Validate the entire batch before removing anything. remove_dir never traverses children.
fn plan_cleanup(path: &Path, plan: &mut Vec<(PathBuf, bool)>) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        !linked(&meta) && (meta.is_dir() || meta.is_file()),
        "Unsafe scratch entry"
    );
    ensure!(
        !path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .eq_ignore_ascii_case(".plugin-jobs"),
        "Protected scratch entry"
    );
    if meta.is_dir() {
        for child in fs::read_dir(path)? {
            plan_cleanup(&child?.path(), plan)?;
        }
    }
    plan.push((path.into(), meta.is_dir()));
    Ok(())
}

impl Store {
    pub fn storage_summary(&self, dir: &str) -> Result<SpaceStorageSummary> {
        let root = storage_root(dir)?;
        let mut scratch_entries = vec![];
        let (assets_bytes, assets_count) = disk_usage(&root.join("assets"), None)?;
        let (scratch_bytes, scratch_count) =
            disk_usage(&root.join("scratch"), Some(&mut scratch_entries))?;
        let (runs_bytes, _) = disk_usage(&root.join("runs"), None)?;
        scratch_entries.sort_by_key(|e| std::cmp::Reverse(e.size_bytes));
        let mut summary = SpaceStorageSummary {
            space_dir: root.to_string_lossy().into(),
            assets_bytes,
            assets_count,
            scratch_bytes,
            scratch_count,
            runs_bytes,
            total_bytes: assets_bytes + scratch_bytes + runs_bytes,
            scratch_entries,
            ..Default::default()
        };
        storage::analyze(&root, &mut summary)?;
        Ok(summary)
    }

    pub fn delete_scratch_paths(
        &self,
        dir: &str,
        relative_paths: Vec<String>,
    ) -> Result<SpaceStorageSummary> {
        let scratch = storage_root(dir)?.join("scratch");
        ensure!(!is_linked_dir(&scratch)?, "Unsafe scratch directory");
        let root = scratch.canonicalize()?;
        let mut plan = vec![];
        let mut names = HashMap::new();
        for relative in relative_paths {
            ensure!(
                !relative.contains("..") && !relative.contains(':'),
                "Invalid scratch path"
            );
            let mut path = scratch.clone();
            for part in relative.split(['/', '\\']) {
                ensure!(
                    !part.trim().is_empty()
                        && !part.ends_with(['.', ' '])
                        && !part.eq_ignore_ascii_case(".plugin-jobs"),
                    "Invalid scratch component"
                );
                // Require an actual directory entry, excluding Windows short-name aliases.
                let entries = match names.entry(path.clone()) {
                    std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::hash_map::Entry::Vacant(e) => e.insert(
                        fs::read_dir(&path)?
                            .map(|e| e.map(|e| e.file_name()))
                            .collect::<std::io::Result<std::collections::HashSet<_>>>()?,
                    ),
                };
                ensure!(
                    entries.contains(std::ffi::OsStr::new(part)),
                    "Unknown scratch entry"
                );
                path.push(part);
                ensure!(
                    !linked(&fs::symlink_metadata(&path)?),
                    "Linked scratch entry"
                );
            }
            ensure!(path.canonicalize()?.starts_with(&root), "Outside scratch");
            plan_cleanup(&path, &mut plan)?;
        }
        let mut removed = std::collections::HashSet::new();
        for (path, is_dir) in plan {
            if !removed.insert(path.clone()) {
                continue;
            }
            ensure!(
                !linked(&fs::symlink_metadata(&path)?) && path.canonicalize()?.starts_with(&root),
                "Unsafe scratch path"
            );
            if is_dir {
                fs::remove_dir(path)?
            } else {
                fs::remove_file(path)?
            }
        }
        self.storage_summary(dir)
    }
}
