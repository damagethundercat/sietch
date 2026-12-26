use super::*;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, process::Command, time::Duration};

fn children(dir: &Path) -> Result<Vec<PathBuf>> {
    match fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() && !linked(&m) => Ok(fs::read_dir(dir)?
            .map(|e| e.map(|e| e.path()))
            .collect::<std::io::Result<_>>()?),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(vec![]),
    }
}

// Check each component again before opening or unlinking a scanned path.
fn local(root: &Path, path: &Path) -> Result<fs::Metadata> {
    let mut p = root.to_owned();
    ensure!(!is_linked_dir(root)?, "Unsafe directory");
    for part in path.strip_prefix(root)?.components() {
        ensure!(
            matches!(part, std::path::Component::Normal(_)),
            "Invalid path"
        );
        p.push(part);
        ensure!(!linked(&fs::symlink_metadata(&p)?), "Linked entry");
    }
    let meta = fs::symlink_metadata(&p)?;
    ensure!(!linked(&meta), "Linked entry");
    Ok(meta)
}

fn files(
    dir: &Path,
    scratch: bool,
    visit: &mut impl FnMut(&Path, u64) -> Result<()>,
) -> Result<()> {
    for path in children(dir)? {
        if scratch
            && path
                .file_name()
                .unwrap()
                .eq_ignore_ascii_case(".plugin-jobs")
        {
            continue;
        }
        let m = fs::symlink_metadata(&path)?;
        if linked(&m) {
            continue;
        }
        if m.is_dir() {
            files(&path, scratch, visit)?;
        } else if m.is_file() {
            visit(&path, m.len())?;
        }
    }
    Ok(())
}

fn hash(root: &Path, p: &Path) -> Result<[u8; 32]> {
    ensure!(local(root, p)?.is_file(), "Expected file");
    let mut f = fs::File::open(p)?;
    let mut digest = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
    }
    Ok(digest.finalize().into())
}

fn duplicates(root: &Path, mut found: impl FnMut(&Path, &Path, u64) -> Result<()>) -> Result<()> {
    let mut by_size = HashMap::<u64, Vec<PathBuf>>::new();
    files(&root.join("assets"), false, &mut |p, n| {
        // Ignore encoder and import staging files.
        if !p.file_name().unwrap().to_string_lossy().starts_with(".tmp") {
            by_size.entry(n).or_default().push(p.into());
        }
        Ok(())
    })?;
    let mut hashes = HashMap::new();
    files(&root.join("scratch"), true, &mut |p, n| {
        let Some(paths) = by_size.get(&n) else {
            return Ok(());
        };
        if let std::collections::hash_map::Entry::Vacant(e) = hashes.entry(n) {
            let mut index = HashMap::new();
            for asset in paths {
                if let Ok(key) = hash(root, asset) {
                    index.insert(key, asset);
                }
            }
            e.insert(index);
        }
        if let Ok(key) = hash(root, p) {
            if let Some(asset) = hashes[&n].get(&key) {
                found(p, asset, n)?;
            }
        }
        Ok(())
    })
}

fn stale_job(root: &Path, path: &Path) -> Result<(Vec<(PathBuf, bool)>, u64)> {
    local(root, path)?;
    let mut plan = vec![];
    plan_cleanup(path, &mut plan)?;
    let mut bytes = 0;
    for (p, dir) in &plan {
        let m = local(root, p)?;
        ensure!(
            m.modified()?.elapsed()? >= Duration::from_secs(600),
            "Recent plugin job"
        );
        if !dir {
            bytes += m.len();
        }
    }
    Ok((plan, bytes))
}

fn jobs(root: &Path) -> Result<Vec<PathBuf>> {
    let scratch = root.join("scratch");
    if !matches!(is_linked_dir(&scratch), Ok(false)) {
        return Ok(vec![]);
    }
    children(&scratch.join(".plugin-jobs"))
}

fn orphan(path: &Path, live: &HashSet<String>) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| THUMB_EXTS.contains(&e))
        && path
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|id| !live.contains(&id.to_lowercase()))
}

fn candidate(a: &CanvasArtifact, n: u64) -> Option<CompressibleAsset> {
    if a.mask_for_id.is_some() {
        return None;
    }
    let ext = Path::new(&a.filename)
        .extension()?
        .to_str()?
        .to_ascii_lowercase();
    let rate = match (a.media_kind, ext.as_str()) {
        (MediaKind::Image, "png" | "bmp" | "tif" | "tiff") if n >= 512 * 1024 => 65,
        (MediaKind::Video, "mp4" | "mov" | "webm" | "mkv") if n >= 3 * 1024 * 1024 => 45,
        _ => return None,
    };
    Some(CompressibleAsset {
        artifact_id: a.id.clone(),
        filename: a.filename.clone(),
        media_kind: a.media_kind,
        size_bytes: n,
        width: a.width,
        height: a.height,
        estimated_saved_bytes: n / 100 * rate,
    })
}

fn load_board(root: &Path) -> Result<SpaceBoard> {
    Ok(serde_json::from_slice(&fs::read(root.join("board.json"))?)?)
}

pub(super) fn analyze(root: &Path, s: &mut SpaceStorageSummary) -> Result<()> {
    let b = load_board(root)?;
    let live = b.artifacts.iter().map(|a| a.id.to_lowercase()).collect();
    for p in children(&root.join("thumbs"))? {
        let m = fs::symlink_metadata(&p)?;
        if linked(&m) || !m.is_file() {
            continue;
        }
        s.thumbs_count += 1;
        s.thumbs_bytes += m.len();
        if orphan(&p, &live) {
            s.orphan_thumbs_count += 1;
            s.orphan_thumbs_bytes += m.len();
        }
    }
    s.total_bytes += s.thumbs_bytes;
    for p in jobs(root)? {
        if let Ok((_, n)) = stale_job(root, &p) {
            s.plugin_jobs_count += 1;
            s.plugin_jobs_bytes += n;
        }
    }
    duplicates(root, |p, _, n| {
        if let Some(name) = p.strip_prefix(root.join("scratch"))?.to_str() {
            s.duplicate_scratch_paths.push(name.replace('\\', "/"));
            s.duplicate_scratch_bytes += n;
        }
        Ok(())
    })?;
    s.duplicate_scratch_paths.sort();
    for a in b.artifacts {
        if Path::new(&a.filename).file_name() != Some(a.filename.as_ref()) {
            continue;
        }
        if let Ok(m) = local(root, &root.join("assets").join(&a.filename)) {
            if m.is_file() {
                s.compressible_assets.extend(candidate(&a, m.len()));
            }
        }
    }
    s.compressible_assets
        .sort_by_key(|a| std::cmp::Reverse(a.size_bytes));
    Ok(())
}

impl Store {
    pub fn cleanup_space_caches(
        &self,
        dir: &str,
        options: CacheCleanupOptions,
    ) -> Result<SpaceStorageSummary> {
        let root = storage_root(dir)?;
        let session = self.session(&absolute(&root)?);
        if options.remove_duplicate_scratch {
            duplicates(&root, |p, asset, _| {
                let _guard = session.lock().unwrap();
                if hash(&root, p)? == hash(&root, asset)? && local(&root, p)?.is_file() {
                    fs::remove_file(p)?;
                }
                Ok(())
            })?;
        }
        if options.clear_plugin_jobs {
            for p in jobs(&root)? {
                if let Ok((plan, _)) = stale_job(&root, &p) {
                    for (path, is_dir) in plan {
                        let m = local(&root, &path)?;
                        if is_dir {
                            fs::remove_dir(path)?;
                        } else if m.is_file()
                            && m.modified()?.elapsed()? >= Duration::from_secs(600)
                        {
                            fs::remove_file(path)?;
                        }
                    }
                }
            }
        }
        if options.prune_orphan_thumbs {
            let _guard = session.lock().unwrap();
            let live = load_board(&root)?
                .artifacts
                .into_iter()
                .map(|a| a.id.to_lowercase())
                .collect();
            for p in children(&root.join("thumbs"))? {
                if orphan(&p, &live) && local(&root, &p).is_ok_and(|m| m.is_file()) {
                    fs::remove_file(p)?;
                }
            }
        }
        self.storage_summary(dir)
    }
}

impl bridge::Backend {
    pub fn cleanup_space_caches(
        &self,
        dir: &str,
        options: CacheCleanupOptions,
    ) -> Result<SpaceStorageSummary> {
        self.store.cleanup_space_caches(dir, options)
    }
    pub fn compress_space_assets(
        &self,
        dir: &str,
        request: CompressAssetsRequest,
    ) -> Result<CompressAssetsResult> {
        self.store.compress_space_assets(dir, request)
    }
}

fn encode(input: &Path, output: &Path, video: bool, request: &CompressAssetsRequest) -> Result<()> {
    let crf = request.video_crf.unwrap_or(24).clamp(18, 32).to_string();
    let mut last = String::new();
    for encoder in if video {
        &["libx265", "libx264"][..]
    } else {
        &["libwebp"][..]
    } {
        for copy in [true, false] {
            let mut cmd = Command::new("ffmpeg");
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x08000000);
            }
            cmd.args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-xerror",
                "-y",
                "-protocol_whitelist",
                "file",
                "-i",
            ])
            .arg(input)
            .args(["-c:v", encoder]);
            if video {
                cmd.args([
                    "-map",
                    "0:v",
                    "-map",
                    "0:a?",
                    "-crf",
                    &crf,
                    "-preset",
                    "medium",
                    "-movflags",
                    "+faststart",
                ]);
                if *encoder == "libx265" {
                    cmd.args(["-tag:v", "hvc1"]);
                } else {
                    cmd.args(["-pix_fmt", "yuv420p"]);
                }
                if copy {
                    cmd.args(["-c:a", "copy"]);
                } else {
                    cmd.args(["-c:a", "aac", "-b:a", "192k"]);
                }
            } else {
                cmd.args(["-compression_level", "5"]);
                match request.image_mode {
                    ImageMode::WebpHigh => cmd.args(["-quality", "92"]),
                    ImageMode::WebpLossless => cmd.args(["-lossless", "1", "-pix_fmt", "bgra"]),
                };
            }
            let status = cmd.arg(output).output().context(
                "FFmpeg unavailable. Install ffmpeg with libwebp and H.265 or H.264 support",
            )?;
            if status.status.success() {
                return Ok(());
            }
            last = String::from_utf8_lossy(&status.stderr)
                .chars()
                .take(320)
                .collect();
            if !video {
                break;
            }
        }
    }
    bail!("FFmpeg failed: {last}")
}

impl Store {
    pub fn compress_space_assets(
        &self,
        dir: &str,
        request: CompressAssetsRequest,
    ) -> Result<CompressAssetsResult> {
        self.compress_with(dir, request, encode)
    }

    pub(crate) fn compress_with(
        &self,
        dir: &str,
        request: CompressAssetsRequest,
        encode: impl Fn(&Path, &Path, bool, &CompressAssetsRequest) -> Result<()>,
    ) -> Result<CompressAssetsResult> {
        let root = storage_root(dir)?;
        let assets = root.join("assets");
        ensure!(!is_linked_dir(&assets)?, "Unsafe assets directory");
        let mut result = CompressAssetsResult::default();
        let mut seen = HashSet::new();
        let board = self.board(dir)?;
        for key in &request.artifact_ids {
            if !seen.insert(key) {
                continue;
            }
            result.processed += 1;
            let Some(a) = board.artifacts.iter().find(|a| &a.id == key) else {
                result.skipped += 1;
                continue;
            };
            let original = assets.join(&a.filename);
            let attempt = (|| -> Result<Option<u64>> {
                let before = local(&root, &original)?;
                ensure!(before.is_file(), "Invalid source");
                let n = before.len();
                result.bytes_before += n;
                if candidate(a, n).is_none() {
                    return Ok(None);
                }
                let video = a.media_kind == MediaKind::Video;
                let (ext, mime) = if video {
                    (".mp4", "video/mp4")
                } else {
                    (".webp", "image/webp")
                };
                let tmp = tempfile::Builder::new().suffix(ext).tempfile_in(&assets)?;
                encode(&original, tmp.path(), video, &request)?;
                let output = local(&root, tmp.path())?;
                ensure!(output.is_file() && output.len() > 0, "Empty encoder output");
                if output.len() >= n {
                    return Ok(None);
                }
                tmp.as_file().sync_all()?;
                let filename = format!("{}{ext}", id());
                let dest = assets.join(&filename);
                let mut persisted = false;
                let update = self.update(dir, |b| {
                    let now = local(&root, &original)?;
                    ensure!(
                        now.len() == n && now.modified()? == before.modified()?,
                        "Source changed during compression"
                    );
                    ensure!(
                        !b.artifacts.iter().any(|other| other.id != a.id
                            && other.filename.eq_ignore_ascii_case(&a.filename)),
                        "Shared asset"
                    );
                    let art = b
                        .artifacts
                        .iter_mut()
                        .find(|item| {
                            item.id == a.id
                                && item.filename == a.filename
                                && candidate(item, n).is_some()
                        })
                        .context("Artifact changed during compression")?;
                    tmp.persist_noclobber(&dest)?;
                    persisted = true;
                    art.filename = filename;
                    art.file_path = dest.to_string_lossy().into();
                    art.mime_type = mime.into();
                    // Thumbnails are keyed by stable artifact ID. read() already refreshed thumb_path.
                    Ok(())
                });
                if let Err(e) = update {
                    if persisted && local(&root, &dest).is_ok_and(|m| m.is_file()) {
                        fs::remove_file(&dest)?;
                    }
                    return Err(e);
                }
                // Serialize retirement with cache cleanup and other board writers.
                let session = self.session(&board.space_dir);
                let _guard = session.lock().unwrap();
                ensure!(
                    !load_board(&root)?
                        .artifacts
                        .iter()
                        .any(|item| item.filename.eq_ignore_ascii_case(&a.filename)),
                    "Original still referenced"
                );
                let now = local(&root, &original)?;
                ensure!(
                    now.len() == n && now.modified()? == before.modified()?,
                    "Original changed after compression"
                );
                fs::remove_file(&original)
                    .context("Board saved but original could not be removed")?;
                Ok(Some(n - output.len()))
            })();
            match attempt {
                Ok(Some(saved)) => {
                    result.compressed += 1;
                    result.saved_bytes += saved;
                }
                Ok(None) => result.skipped += 1,
                Err(e) => result.errors.push(format!("{}: {e:#}", a.filename)),
            }
        }
        result.bytes_after = result.bytes_before - result.saved_bytes;
        result.summary = self.storage_summary(dir)?;
        Ok(result)
    }
}
