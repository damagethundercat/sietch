use super::*;
use tempfile::tempdir;

#[test]
fn rpc_envelope() {
    assert_eq!(parse("{").unwrap_err()["error"]["code"], -32700);
    assert_eq!(
        parse(r#"{"method":"x"}"#).unwrap_err()["error"]["code"],
        -32600
    );
    let v = parse(r#"{"jsonrpc":"2.0","id":"abc","method":"plugin.describe"}"#).unwrap();
    assert_eq!(response(v["id"].clone(), Ok(json!(true)), 0)["id"], "abc");
    assert_eq!(
        notification("j", "render", Some(25.), "ok", None)["params"]["percent"],
        25.
    );
}
#[test]
fn discovery_without_install() {
    let info = blender::describe(None, None);
    assert_eq!(info["healthy"], true);
    assert_eq!(info["generators"].as_array().unwrap().len(), 2);
    assert!(info["generators"]
        .as_array()
        .unwrap()
        .iter()
        .all(|g| g["available"] == false));
    assert_eq!(
        blender::describe(Some("Blender"), None)["generators"][1]["available"],
        true
    );
}
fn read(space: &Path, path: &str) -> Result<V> {
    blender::query(
        false,
        &json!({"spaceDir":space,"action":"read_binary_doc","params":{"path":path}}),
    )
}
#[test]
fn binary_doc() {
    let t = tempdir().unwrap();
    let root = t.path().join("docs/blender-stage/nested");
    fs::create_dir_all(&root).unwrap();
    let file = root.join("proxy.glb");
    fs::write(&file, b"glTF").unwrap();
    let result = read(t.path(), "nested/proxy.glb").unwrap();
    assert_eq!(result["base64"], "Z2xURg==");
    assert_eq!(result["sizeBytes"], 4);
    fs::File::create(file)
        .unwrap()
        .set_len(32 * 1024 * 1024 + 1)
        .unwrap();
    assert!(read(t.path(), "nested/proxy.glb").is_err());
}
#[test]
fn reject_traversal() {
    let t = tempdir().unwrap();
    for name in [
        "../x.glb",
        "./x.glb",
        "/x.glb",
        "a//b.glb",
        "a/../x.glb",
        r"..\x.glb",
        "C:/x.glb",
        "a:b.glb",
        ".. /x.glb",
    ] {
        assert!(blender::local(t.path(), name).is_err(), "{name}");
    }
}
#[cfg(unix)]
#[test]
fn reject_link() {
    let t = tempdir().unwrap();
    let root = t.path().join("docs/blender-stage");
    fs::create_dir_all(&root).unwrap();
    fs::write(t.path().join("out.glb"), b"glTF").unwrap();
    std::os::unix::fs::symlink(t.path(), root.join("link")).unwrap();
    assert!(read(t.path(), "link/out.glb").is_err());
}
#[test]
fn samples() {
    assert_eq!(blender::fraction("Fra:1 | Sample 4/16"), Some(0.25));
    assert_eq!(blender::fraction("Sample 1/0"), None);
}
#[test]
fn invalid_turntable() {
    let t = tempdir().unwrap();
    let out = t.path().join("scratch/.plugin-jobs/123");
    fs::create_dir_all(&out).unwrap();
    fs::create_dir_all(t.path().join("docs/blender-stage")).unwrap();
    fs::write(t.path().join("docs/blender-stage/scene.json"), "{}").unwrap();
    let r=serde_json::from_value(json!({"generatorId":"render_turntable","jobId":"test","outputDir":out,"params":{"frames":241}})).unwrap();
    assert_eq!(
        generate(r, &AtomicBool::new(false))
            .unwrap_err()
            .to_string(),
        "Invalid frames"
    );
}
