use crate::*;
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::Utc;
use std::{
    collections::HashMap,
    fs,
    io::{Cursor, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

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
fn absolute(p: &Path) -> Result<String> {
    let path = fs::canonicalize(p)?;
    let s = path.to_string_lossy();
    #[cfg(windows)]
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return Ok(format!(r"\\{}", rest));
    }
    Ok(s.trim_start_matches(r"\\?\").into())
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
#[derive(Default)]
struct Session {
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
    pub fn active(&self) -> String {
        self.active.lock().unwrap().clone()
    }
    pub fn select(&self, d: &str, s: SelectionSnapshot) -> Result<()> {
        let d = absolute(Path::new(d))?;
        self.session(&d).lock().unwrap().selection = s;
        *self.active.lock().unwrap() = d;
        Ok(())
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
    pub fn board(&self, d: &str) -> Result<SpaceBoard> {
        read(&absolute(Path::new(d))?)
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
    pub fn note(&self, d: &str, m: Move, text: String) -> Result<CanvasNote> {
        self.update(d, |b| {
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
        ensure!(media(&bytes)?.0 == mime, "MIME type mismatch");
        self.commit(d, name, bytes, opt)
    }
    pub fn file(&self, d: &str, path: &Path, opt: Import) -> Result<CanvasArtifact> {
        ensure!(path.is_file(), "Expected an existing media file");
        self.commit(
            d,
            path.file_name().unwrap().to_string_lossy().into(),
            fs::read(path)?,
            opt,
        )
    }
    pub fn commit(
        &self,
        d: &str,
        name: String,
        data: Vec<u8>,
        opt: Import,
    ) -> Result<CanvasArtifact> {
        let (mime, width, height) = media(&data)?;
        let video = mime == "video/mp4";
        let kind = opt.media_kind.unwrap_or(if video {
            MediaKind::Video
        } else {
            MediaKind::Image
        });
        ensure!(video == (kind == MediaKind::Video), "Media kind mismatch");
        let (w, h) = card_size(width, height, video);
        let uid = id();
        let stem = Path::new(&name)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .filter(|c| c.is_alphanumeric() || "-_ ".contains(*c))
            .take(48)
            .collect::<String>();
        let filename = format!("{}-{}.{}", stem, uid, mime.split('/').last().unwrap());
        let thumb = build_thumb(&data, mime, width, height, kind);
        let mut written = None;
        let mut written_thumb = None;
        let mut negative = None;
        let result = self.update(d, |b| {
            let parents = opt.parent_ids.unwrap_or_default();
            let (x, y) = place(b, &parents, w, h, opt.x, opt.y)?;
            let file_path = path_for(&b.assets_dir, &filename);
            atomic(Path::new(&file_path), &data)?;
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
                width,
                height,
                x,
                y,
                w,
                h,
                parent_ids: parents,
                mask_for_id: opt.mask_for_id,
                label: opt.label,
                recipe: opt.recipe,
                created_at: Utc::now().to_rfc3339(),
            };
            if needs_thumb(&a)
                && (width.max(height) > THUMB_MAX_EDGE || data.len() > THUMB_MIN_BYTES)
            {
                if let Ok(modified) = fs::metadata(&a.file_path).and_then(|m| m.modified()) {
                    negative = Some((self.session(&b.space_dir), a.id.clone(), modified));
                }
            }
            b.artifacts.push(a.clone());
            Ok(a)
        });
        if result.is_ok() {
            if let Some((session, id, modified)) = negative {
                session
                    .lock()
                    .unwrap()
                    .negative
                    .insert(id, (data.len() as u64, modified));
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
fn media(data: &[u8]) -> Result<(&'static str, u32, u32)> {
    if data.len() >= 24
        && &data[4..8] == b"ftyp"
        && data.windows(4).any(|s| s == b"mdat")
        && data.windows(4).any(|s| s == b"moov")
    {
        return Ok(("video/mp4", 320, 180));
    }
    let format = image::guess_format(data)?;
    use image::ImageFormat::*;
    ensure!(
        matches!(format, Png | Jpeg | WebP | Gif),
        "Unsupported format"
    );
    let (w, h) = image::ImageReader::with_format(Cursor::new(data), format).into_dimensions()?;
    ensure!(w > 0 && h > 0, "Empty image");
    Ok((format.to_mime_type(), w, h))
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

fn thumbs_dir(dir: &str, create: bool) -> Result<PathBuf> {
    let path = Path::new(dir).join("thumbs");
    if create {
        if let Err(e) = fs::create_dir(&path) {
            ensure!(e.kind() == std::io::ErrorKind::AlreadyExists, "{e}");
        }
    }
    let meta = fs::symlink_metadata(&path)?;
    ensure!(meta.is_dir(), "Unsafe thumbnail directory");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "Thumbnail directory is a reparse point"
        );
    }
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
        p.is_file().then(|| p.to_string_lossy().into())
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
    if kind == MediaKind::Video || mime == "image/gif" {
        return None;
    }
    if width.max(height) <= THUMB_MAX_EDGE && data.len() <= THUMB_MIN_BYTES {
        return None;
    }
    let img = image::load_from_memory(data).ok()?;
    let resized = if width.max(height) > THUMB_MAX_EDGE {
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

fn needs_thumb(a: &CanvasArtifact) -> bool {
    a.thumb_path.is_none()
        && valid_artifact_id(&a.id)
        && a.media_kind != MediaKind::Video
        && a.mime_type != "image/gif"
}

fn backfill_thumbs(
    dir: &str,
    session: &Mutex<Session>,
    artifacts: Vec<CanvasArtifact>,
    changed: &dyn Fn(SpaceBoard),
) {
    let mut created = false;
    for a in artifacts.iter().filter(|a| needs_thumb(a)) {
        let Ok(meta) = fs::symlink_metadata(&a.file_path) else {
            continue;
        };
        if !meta.is_file()
            || (a.width.max(a.height) <= THUMB_MAX_EDGE && meta.len() <= THUMB_MIN_BYTES as u64)
        {
            continue;
        }
        let stamp = meta.modified().ok().map(|m| (meta.len(), m));
        if stamp.is_some() && session.lock().unwrap().negative.get(&a.id).copied() == stamp {
            continue;
        }
        let Ok(data) = fs::read(&a.file_path) else {
            continue;
        };
        #[cfg(test)]
        {
            session.lock().unwrap().attempts += 1;
        }
        let Some((ext, bytes)) = build_thumb(&data, &a.mime_type, a.width, a.height, a.media_kind)
        else {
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

fn place(
    b: &SpaceBoard,
    ids: &[String],
    w: f64,
    h: f64,
    x: Option<f64>,
    y: Option<f64>,
) -> Result<(f64, f64)> {
    let parents: Vec<_> = b.artifacts.iter().filter(|a| ids.contains(&a.id)).collect();
    let cards: Vec<_> = b
        .artifacts
        .iter()
        .map(|a| (a.x, a.y, a.w, a.h))
        .chain(b.notes.iter().map(|a| (a.x, a.y, a.w, a.h)))
        .collect();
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
    let px = x.unwrap_or_else(|| anchor.map_or(80., |(r, _)| r + 64.));
    let mut py = y.unwrap_or_else(|| anchor.map_or(80., |(_, ay)| ay));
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
            is_media: mime.starts_with("image/") || mime.starts_with("video/"),
            size_bytes: meta.len(),
            modified_at: modified.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
        });
    }
    Ok(())
}

pub(crate) fn card_size(width: u32, height: u32, video: bool) -> (f64, f64) {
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
