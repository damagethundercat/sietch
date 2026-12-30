use crate::{
    catalog::{self, Provider},
    field,
};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::ImageFormat;
use reqwest::{
    multipart::{Form, Part},
    redirect::Policy,
    Client,
};
use serde::Deserialize;
use serde_json::{json, Value as V};
use std::{
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

pub const MAX_REFERENCES: usize = 8;
const REFERENCE_LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    path: PathBuf,
    media_kind: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub job_id: String,
    generator_id: String,
    prompt: String,
    output_dir: PathBuf,
    #[serde(default)]
    references: Vec<Reference>,
    aspect_ratio: Option<String>,
    image_size: Option<String>,
    #[serde(default)]
    params: V,
    #[serde(default)]
    pub config: V,
}

struct Image {
    name: String,
    mime: &'static str,
    data: Vec<u8>,
}

fn reference(r: &Reference) -> Result<Image> {
    ensure!(
        matches!(r.media_kind.as_str(), "image" | "mask"),
        "Image references required"
    );
    let name = r
        .path
        .file_name()
        .context("Missing filename")?
        .to_string_lossy()
        .into_owned();
    let mut data = Vec::new();
    fs::File::open(&r.path)
        .with_context(|| format!("Cannot open reference {name}"))?
        .take(REFERENCE_LIMIT + 1)
        .read_to_end(&mut data)?;
    ensure!(
        data.len() as u64 <= REFERENCE_LIMIT,
        "Reference exceeds 16 MiB"
    );
    let format = image::guess_format(&data).context("Unsupported reference image")?;
    ensure!(
        matches!(
            format,
            ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Gif
        ),
        "Unsupported reference image"
    );
    image::ImageReader::with_format(Cursor::new(&data), format)
        .into_dimensions()
        .context("Invalid reference image")?;
    Ok(Image {
        name,
        mime: format.to_mime_type(),
        data,
    })
}

// Keep identical to `size` in crates/sietch-core/src/generate.rs.
fn size(r: &str, s: &str) -> Result<String> {
    if r == "auto" {
        return Ok("auto".into());
    }
    let (a, b) = r.split_once(':').context("Invalid aspect ratio")?;
    let (a, b) = (a.parse::<u32>()? as f64, b.parse::<u32>()? as f64);
    ensure!(a > 0. && b > 0., "Invalid ratio");
    let scale = match s {
        "4K" => 4096.,
        "2K" => 2048.,
        _ => 1024.,
    } / a.max(b);
    let px = |n: f64| ((n * scale / 16.).round().max(1.) as u32) * 16;
    Ok(format!("{}x{}", px(a), px(b)))
}

fn output_type(data: &[u8]) -> (&'static str, &'static str) {
    match image::guess_format(data) {
        Ok(ImageFormat::Jpeg) => ("jpg", "image/jpeg"),
        Ok(ImageFormat::WebP) => ("webp", "image/webp"),
        _ => ("png", "image/png"),
    }
}

fn write_output(dir: &Path, data: &[u8]) -> Result<(PathBuf, &'static str)> {
    let (ext, mime) = output_type(data);
    fs::create_dir_all(dir)?;
    let path = dir.join(format!("generated.{ext}"));
    fs::File::create_new(&path)
        .context("Cannot create output, use a fresh outputDir")?
        .write_all(data)?;
    Ok((path, mime))
}

pub async fn generate(r: Request) -> Result<V> {
    let model = catalog::models(&r.config)
        .into_iter()
        .find(|m| m.generator_id() == r.generator_id)
        .context("Unknown generatorId")?;
    let id = &model.id;
    let key = model
        .provider
        .key(&r.config)
        .context("Configure provider API key")?;
    let base = model.provider.base_url(&r.config)?;
    // Top-level request values take precedence over the same names in `params`.
    let pick = |top: &Option<String>, name: &str, default: &str| {
        top.as_deref()
            .or_else(|| field(&r.params, name))
            .unwrap_or(default)
            .to_owned()
    };
    let ratio = pick(&r.aspect_ratio, "aspectRatio", "auto");
    let res = pick(&r.image_size, "imageSize", "1K");
    ensure!(
        matches!(res.as_str(), "1K" | "2K" | "4K"),
        "Invalid imageSize"
    );
    let dims = size(&ratio, &res)?;
    ensure!(
        r.references.len() <= MAX_REFERENCES,
        "Too many references for generator"
    );
    let refs = r
        .references
        .iter()
        .map(reference)
        .collect::<Result<Vec<_>>>()?;

    let mut params = r.params.as_object().cloned().unwrap_or_default();
    params.insert("aspectRatio".into(), json!(ratio));
    params.insert("imageSize".into(), json!(res));

    let client = Client::builder()
        .timeout(Duration::from_secs(300))
        // `x-goog-api-key` would survive a cross-host redirect.
        .redirect(Policy::none())
        .build()?;
    let google = model.provider == Provider::Google;
    let request = if google {
        let mut parts = vec![];
        for (i, image) in refs.iter().enumerate() {
            let n = i + 1;
            parts.push(json!({"text":format!("[Reference Image {n} (@{n})]")}));
            parts.push(
                json!({"inlineData":{"mimeType":image.mime,"data":STANDARD.encode(&image.data)}}),
            );
        }
        parts.push(json!({"text":r.prompt}));
        let mut config = json!({"imageSize":res});
        if ratio != "auto" {
            config["aspectRatio"] = json!(ratio);
        }
        client
            .post(format!("{base}/v1beta/models/{id}:generateContent"))
            .header("x-goog-api-key", key)
            .json(&json!({"contents":[{"role":"user","parts":parts}],
                "generationConfig":{"responseModalities":["TEXT","IMAGE"],"imageConfig":config}}))
    } else {
        params.insert("size".into(), json!(dims));
        if refs.is_empty() {
            client
                .post(format!("{base}/v1/images/generations"))
                .bearer_auth(key)
                .json(&json!({"model":id,"prompt":r.prompt,"size":dims}))
        } else {
            let mut form = Form::new().text("model", id.clone()).text("size", dims);
            let mut prompt = String::new();
            for (i, image) in refs.into_iter().enumerate() {
                let n = i + 1;
                prompt.push_str(&format!("@{n} = input image {n}\n"));
                form = form.part(
                    "image[]",
                    Part::bytes(image.data)
                        .file_name(image.name)
                        .mime_str(image.mime)?,
                );
            }
            prompt.push_str(&r.prompt);
            client
                .post(format!("{base}/v1/images/edits"))
                .bearer_auth(key)
                .multipart(form.text("prompt", prompt))
        }
    };
    let response = request
        .send()
        .await
        .map_err(reqwest::Error::without_url)
        .with_context(|| format!("{id} request failed"))?;
    if !response.status().is_success() {
        // Provider bodies can quote the API key, so only the status is reported.
        bail!("{id} returned {}", response.status());
    }
    let body: V = response
        .json()
        .await
        .map_err(reqwest::Error::without_url)
        .with_context(|| format!("{id} sent an invalid response"))?;
    let encoded = if google {
        body.pointer("/candidates/0/content/parts")
            .and_then(V::as_array)
            .and_then(|parts| {
                parts.iter().find_map(|p| {
                    p.pointer("/inlineData/data")
                        .or_else(|| p.pointer("/inline_data/data"))
                })
            })
    } else {
        body.pointer("/data/0/b64_json")
    }
    .and_then(V::as_str)
    .filter(|s| !s.is_empty())
    .context("Provider returned no image")?;
    let data = STANDARD
        .decode(encoded)
        .context("Provider returned invalid image data")?;
    // No await after this point, so a cancelled job never leaves an output file.
    let (path, mime) = write_output(&r.output_dir, &data)?;
    Ok(json!({"path":path,"mediaKind":"image","mimeType":mime,
        "method":model.method,"model":id,"params":params}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_matches_core() {
        for (ratio, res, expected) in [
            ("auto", "4K", "auto"),
            ("1:1", "1K", "1024x1024"),
            ("16:9", "1K", "1024x576"),
            ("4:5", "1K", "816x1024"),
            ("9:16", "2K", "1152x2048"),
            ("21:9", "4K", "4096x1760"),
            ("1000:1", "1K", "1024x16"),
        ] {
            assert_eq!(size(ratio, res).unwrap(), expected, "{ratio} {res}");
        }
        for bad in ["", "16x9", "0:1", "a:b", "-1:2"] {
            assert!(size(bad, "1K").is_err(), "{bad}");
        }
    }

    #[test]
    fn output_type_uses_magic_bytes() {
        assert_eq!(output_type(b"\xff\xd8\xff\xe0rest").0, "jpg");
        assert_eq!(output_type(b"RIFF\0\0\0\0WEBPVP8 ").0, "webp");
        assert_eq!(output_type(b"\x89PNG\r\n\x1a\n").0, "png");
        assert_eq!(output_type(b"unknown").0, "png");
    }

    #[test]
    fn references_are_validated() {
        let dir = tempfile::tempdir().unwrap();
        let check = |name: &str, data: &[u8], kind: &str| {
            let path = dir.path().join(name);
            fs::write(&path, data).unwrap();
            reference(&Reference {
                path,
                media_kind: kind.into(),
            })
            .map(|image| image.mime)
        };
        let mut png = Cursor::new(vec![]);
        image::DynamicImage::new_rgb8(1, 1)
            .write_to(&mut png, ImageFormat::Png)
            .unwrap();
        let mut png = png.into_inner();
        // The content decides the type, not the extension.
        assert_eq!(check("a.jpg", &png, "image").unwrap(), "image/png");
        assert_eq!(check("m.png", &png, "mask").unwrap(), "image/png");
        assert!(check("a.png", &png, "video").is_err());
        assert!(check("a.txt", b"plain text", "image").is_err());
        assert!(check("a.bmp", b"BM000000000000000000", "image").is_err());
        assert!(check("cut.png", &png[..10], "image").is_err());
        png.resize(REFERENCE_LIMIT as usize, 0);
        assert!(check("max.png", &png, "image").is_ok());
        png.push(0);
        let err = check("big.png", &png, "image").unwrap_err().to_string();
        assert_eq!(err, "Reference exceeds 16 MiB");
    }
}
