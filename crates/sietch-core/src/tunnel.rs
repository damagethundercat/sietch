use crate::store::Store;
use anyhow::{ensure, Context, Result};
use axum::{
    body::Body,
    http::{header, HeaderMap, Method, Request, StatusCode},
    response::{IntoResponse, Response},
};
use std::collections::HashMap;

pub async fn serve(store: &Store, bridge: &str, req: Request<Body>) -> Result<Response> {
    let path = req.uri().path().to_owned();
    if let Some(rest) = path.strip_prefix("/bridge/") {
        ensure!(
            matches!(
                rest.split('/').next(),
                Some(
                    "plugin-ui"
                        | "plugin-sdk"
                        | "plugin-media"
                        | "plugin-commit"
                        | "plugin-snapshot"
                )
            ),
            "unknown route"
        );
        ensure!(
            !rest.contains('\\')
                && !rest.to_ascii_lowercase().contains("%2e")
                && !rest.split('/').any(|p| p == ".." || p == "."),
            "unsafe path"
        );
        let target = format!(
            "{}{}",
            bridge.trim_end_matches('/'),
            req.uri()
                .path_and_query()
                .unwrap()
                .as_str()
                .strip_prefix("/bridge")
                .unwrap()
        );
        let mut call = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()?
            .request(req.method().clone(), target);
        for (k, v) in req.headers() {
            if matches!(
                k.as_str(),
                "content-type"
                    | "range"
                    | "if-none-match"
                    | "x-sietch-meta"
                    | "accept"
                    | "if-range"
            ) {
                call = call.header(k, v)
            }
        }
        if req.method() != Method::GET && req.method() != Method::HEAD {
            call = call.body(reqwest::Body::wrap_stream(
                req.into_body().into_data_stream(),
            ))
        }
        let result = call.send().await?;
        let mut out = Response::builder().status(result.status());
        for (k, v) in result.headers() {
            if !matches!(
                k.as_str(),
                "transfer-encoding" | "connection" | "set-cookie" | "keep-alive"
            ) {
                out = out.header(k, v)
            }
        }
        return Ok(out.body(Body::from_stream(result.bytes_stream()))?);
    }
    ensure!(
        req.method() == Method::GET || req.method() == Method::HEAD,
        "invalid method"
    );
    let q: HashMap<_, _> =
        url::form_urlencoded::parse(req.uri().query().unwrap_or_default().as_bytes()).collect();
    let dir = q.get("space").context("missing space")?;
    let file = if path == "/api/file" {
        store.space_file_path(dir, q.get("path").context("missing path")?)?
    } else {
        store.media_path(
            dir,
            path.strip_prefix("/api/media/").context("unknown route")?,
            q.get("thumb").is_some_and(|s| s == "1"),
        )?
    };
    let filename = file
        .file_name()
        .context("Missing filename")?
        .to_string_lossy();
    let encoded_name =
        url::form_urlencoded::byte_serialize(filename.as_bytes()).collect::<String>();
    let meta = tokio::fs::metadata(&file).await?;
    let tag = format!(
        "\"{:x}-{:x}\"",
        meta.len(),
        meta.modified()?
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    );
    let mut res = if matches_tag(req.headers(), &tag) {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        tower_http::services::ServeFile::new(file)
            .try_call(req)
            .await?
            .into_response()
    };
    if path.starts_with("/api/media/") {
        res.headers_mut()
            .insert("x-sietch-filename", encoded_name.parse()?);
    }
    res.headers_mut().insert(header::ETAG, tag.parse()?);
    Ok(res)
}
pub fn matches_tag(headers: &HeaderMap, tag: &str) -> bool {
    headers
        .get(header::IF_NONE_MATCH)
        .and_then(|h| h.to_str().ok())
        .is_some_and(|h| {
            h.split(',')
                .any(|s| s.trim() == "*" || s.trim().trim_start_matches("W/") == tag)
        })
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, sync::Arc};
    #[test]
    fn only_unlinked_space_files() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let space = tmp.path().canonicalize()?;
        let dir = space.to_str().unwrap();
        let store = Store::new(Arc::new(|_| {}));
        fs::create_dir_all(space.join("scratch/nested"))?;
        let file = space.join("scratch/nested/item");
        fs::write(&file, "test")?;
        assert!(store.space_file_path(dir, file.to_str().unwrap()).is_err());
        fs::write(space.join("board.json"), "{}")?;
        assert_eq!(store.space_file_path(dir, file.to_str().unwrap())?, file);
        assert_eq!(store.space_file_path(dir, "scratch/nested/item")?, file);
        for p in [
            "board.json",
            "scratch/../board.json",
            "scratch/nested",
            "scratch/nested/item:stream",
            "../scratch/nested/item",
        ] {
            assert!(store.space_file_path(dir, p).is_err(), "{p}")
        }
        #[cfg(unix)]
        {
            let alias = tempfile::tempdir()?;
            std::os::unix::fs::symlink(space.parent().unwrap(), alias.path().join("parent"))?;
            let nested = alias.path().join("parent").join(space.file_name().unwrap());
            assert!(store
                .space_file_path(nested.to_str().unwrap(), "scratch/nested/item")
                .is_ok());
            std::os::unix::fs::symlink(&space, alias.path().join("space"))?;
            assert!(store
                .space_file_path(
                    alias.path().join("space").to_str().unwrap(),
                    "scratch/nested/item"
                )
                .is_err());
            std::os::unix::fs::symlink(&file, space.join("scratch/link"))?;
            std::os::unix::fs::symlink(space.join("scratch/nested"), space.join("assets"))?;
            assert!(store.space_file_path(dir, "scratch/link").is_err());
            assert!(store.space_file_path(dir, "assets/item").is_err());
        }
        Ok(())
    }
}
