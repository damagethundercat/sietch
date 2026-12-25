use super::*;
use axum::body::Bytes;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::io::Read;
use tempfile::NamedTempFile;

fn save(path: &Path, data: &[u8]) -> Result<()> {
    let dir = path.parent().context("No parent directory")?;
    fs::create_dir_all(dir)?;
    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(data)?;
    tmp.persist(path)?;
    Ok(())
}
pub fn token(root: &Path, config: &V) -> Result<String> {
    if let Some(t) = field(config, "pairingToken") {
        return Ok(t.to_owned());
    }
    let path = root.join("midjourney-bridge-token");
    if !path.exists() {
        fs::create_dir_all(root)?;
        let mut tmp = NamedTempFile::new_in(root)?;
        write!(tmp, "{:032x}", rand::random::<u128>())?;
        if let Err(e) = tmp.persist_noclobber(&path) {
            if e.error.kind() != io::ErrorKind::AlreadyExists {
                return Err(e.into());
            }
        }
    }
    let s = fs::read_to_string(path)?.trim().to_owned();
    ensure!(
        s.len() == 32
            && s.bytes()
                .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f')),
        "Invalid saved pairing token"
    );
    Ok(s)
}

fn image_type(
    bytes: &[u8],
    mime: Option<&str>,
    name: Option<&str>,
) -> Result<(&'static str, &'static str)> {
    let (kind, ext) = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        ("image/png", "png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        ("image/jpeg", "jpg")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        ("image/webp", "webp")
    } else {
        bail!("Expected PNG, JPEG or WebP image")
    };
    if let Some(m) = mime {
        ensure!(m.eq_ignore_ascii_case(kind), "Image MIME mismatch");
    }
    if let Some(filename) = name {
        let suffix = Path::new(filename)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        ensure!(
            suffix.eq_ignore_ascii_case(ext)
                || (ext == "jpg" && suffix.eq_ignore_ascii_case("jpeg")),
            "Image extension mismatch"
        );
    }
    Ok((kind, ext))
}

// Freeze the validated bytes at registration. Never reopen a host path from HTTP.
pub fn references(refs: &[String]) -> Result<(Vec<V>, Vec<Bytes>)> {
    let mut public = Vec::new();
    let mut data = Vec::new();
    let mut remaining = LIMIT;
    for (index, r) in refs.iter().enumerate() {
        let path = Path::new(r);
        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .context("Invalid reference name")?;
        ensure!(path.is_file(), "Missing reference file");
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take((remaining + 1) as u64)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= remaining, "Reference too large");
        remaining -= bytes.len();
        let (mime, _) = image_type(&bytes, None, Some(filename))?;
        public.push(json!({"index":index,"filename":filename,"mimeType":mime}));
        data.push(bytes.into());
    }
    Ok((public, data))
}

fn decode(meta: &V) -> Result<(Vec<u8>, &'static str)> {
    let raw = required(meta, "dataBase64")?;
    let (prefix, encoded) = if let Some(uri) = raw.strip_prefix("data:") {
        let (kind, s) = uri.split_once(";base64,").context("Invalid data URI")?;
        (Some(kind).filter(|k| !k.is_empty()), s)
    } else {
        (None, raw)
    };
    let bytes = STANDARD.decode(encoded)?;
    let name = field(meta, "filename");
    if let Some(n) = name {
        ensure!(!n.contains(['/', '\\', ':', '\0']), "Invalid filename");
    }
    let (mime, ext) = image_type(&bytes, field(meta, "mimeType"), name)?;
    ensure!(
        prefix.is_none_or(|p| p.eq_ignore_ascii_case(mime)),
        "Data URI MIME mismatch"
    );
    Ok((bytes, ext))
}

// Remove partially staged batches if validation, writing or stdout fails.
#[derive(Default)]
struct Batch(Vec<PathBuf>);
impl Batch {
    fn write(&mut self, path: PathBuf, bytes: &[u8]) -> Result<()> {
        save(&path, bytes)?;
        self.0.push(path);
        Ok(())
    }
}
impl Drop for Batch {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

pub fn commit(state: Shared, body: V) -> Result<V> {
    let images = body["images"].as_array().context("Missing images")?;
    ensure!((1..=8).contains(&images.len()), "Expected 1 to 8 images");
    let (root, notify, space, queued) = {
        let s = state.lock().unwrap();
        let item = field(&body, "promptId")
            .and_then(|id| s.find(id))
            .map(|i| &s.prompts[i]);
        (
            s.root.clone(),
            s.notify.clone(),
            item.and_then(|p| p.space_dir.clone()),
            item.map(|p| p.public.clone()).unwrap_or_default(),
        )
    };
    let dir = root.join("midjourney-bridge-staging");
    let id = uid("mj");
    let mut batch = Batch::default();
    for (i, image) in images.iter().enumerate() {
        let (bytes, ext) = decode(image)?;
        batch.write(dir.join(format!("{id}-{i}.{ext}")), &bytes)?;
    }
    let first = |key: &str| {
        images
            .iter()
            .find_map(|image| field(image, key))
            .or_else(|| field(&body, key))
    };
    let actual = first("actualPrompt");
    let mut params = json!({
        "paths":batch.0,
        "label":field(&body,"label").or_else(||field(&queued,"label")).unwrap_or("Midjourney"),
        "prompt":field(&queued,"prompt").or_else(||field(&body,"prompt")).or(actual).unwrap_or_default(),
        "method":"midjourney-web-bridge","model":"midjourney-v9","stage":"draft","removeSource":true,
        "metadata":{"mjJobId":first("mjJobId"),"mjPageUrl":first("mjPageUrl"),
            "mjImageUrls":images.iter().filter_map(|image|field(image,"mjImageUrl")).collect::<Vec<_>>(),"actualPrompt":actual}
    });
    if let Some(space) = space {
        params["spaceDir"] = json!(space);
    }
    notify(json!({"jsonrpc":"2.0","method":"plugin.commit","params":params}))?;
    batch.0.clear();
    Ok(json!({"ok":true,"count":images.len()}))
}
