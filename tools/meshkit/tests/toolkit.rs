use meshkit::prelude::*;
use std::{fs, path::PathBuf, process::Command};

fn check(m: &Mesh) -> f32 {
    assert_eq!(m.indices().len() % 3, 0);
    assert_eq!(m.positions().len(), m.normals().len());
    let mut volume = 0.;
    for t in m.indices().as_chunks::<3>().0 {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| m.positions()[i as usize]);
        let n = (b - a).cross(c - a);
        assert!(n.is_finite() && n.length() > 0.);
        for i in t {
            let v = m.normals()[*i as usize];
            assert!(v.is_normalized() && v.dot(n) > 0., "{v:?} versus {n:?}")
        }
        volume += a.dot(b.cross(c)) / 6.;
    }
    assert!(volume > 0.);
    volume
}
fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-4, "{a} != {b}")
}
#[test]
fn materials_and_units() {
    near(mm(10.), cm(1.));
    near(deg(180.), std::f32::consts::PI);
    near(Material::hex("#808080").base_color[0], 0.21586);
    assert!(glass("#ffffff").double_sided);
    near(emissive_hex("#ff0000", 2.).emissive[0], 2.)
}
#[test]
fn primitives() {
    for m in [
        Mesh::box_size(1., 2., 3.),
        Mesh::rounded_box(1., 2., 3., 0.5, 4),
        Mesh::cylinder(1., 2., 32),
        Mesh::frustum(1., 0., 2., 24),
        Mesh::tube(1., 0.6, 2., 24),
        Mesh::sphere(1., 24),
        Mesh::capsule(1., 3., 24),
        Mesh::torus(2., 0.5, 24, 12),
    ] {
        check(&m);
        assert!(m.bounds().center().length() < 1e-5)
    }
}
#[test]
fn normals_and_placement() {
    let m = Mesh::box_size(1., 2., 3.).with_smooth_normals(45.);
    assert_eq!(m.positions().len(), 24);
    assert_eq!(m.clone().with_smooth_normals(150.).positions().len(), 8);
    for b in [
        m.clone().mirror_x(),
        m.clone().mirror_z(),
        m.clone().scale(-2., 1., 0.5),
    ] {
        near(check(&b), 6.)
    }
    let base = m.clone().place_on_ground().bounds();
    near(m.clone().place_on_top_of(&base).bounds().min.y, 2.);
    near(m.clone().place_under(1.).bounds().max.y, 1.);
    assert_eq!(
        m.clone().linear_array(3, [2., 0., 0.]).bounds().size().x,
        5.
    );
    assert_eq!(
        m.clone().radial_array(4, 360.).indices().len(),
        4 * m.indices().len()
    );
    check(&m.rotate_z(34.).scale(2., 3., 1.).with_flat_normals());
}
#[test]
fn booleans() {
    let a = Mesh::box_size(2., 2., 2.);
    let b = a.clone().translate(1., 0., 0.);
    near(check(&a.union(&b)), 12.);
    near(check(&a.intersect(&b)), 4.);
    near(check(&a.difference(&b)), 4.);
    let cut = Mesh::cylinder(0.5, 3., 32);
    near(check(&a.difference(&cut)), 8. - check(&cut) * 2. / 3.);
    assert!(a.intersect(&b.translate(4., 0., 0.)).indices().is_empty())
}
#[test]
fn lathe_loft_sweep() {
    let profile = [[0., -1.], [1., -1.], [0., 1.]];
    let cone = Mesh::revolve(&profile, 32);
    assert_eq!(cone.indices().len(), 32 * 6);
    check(&cone);
    let mut reversed = profile;
    reversed.reverse();
    near(check(&Mesh::revolve(&reversed, 32)), check(&cone));
    let ring = |y| vec![[0., y, 0.], [0., y, 1.], [1., y, 1.], [1., y, 0.]];
    near(check(&Mesh::loft(&[ring(0.), ring(1.)], true)), 1.);
    check(&Mesh::sweep_tube(
        &[[0., 0., 0.], [0., 1., 0.], [1., 2., 0.], [2., 2., 1.]],
        0.1,
        16,
    ));
}
#[test]
fn profiles() {
    let p = Profile2D::polygon(vec![
        [0., 0.],
        [2., 0.],
        [2., 1.],
        [1., 1.],
        [1., 2.],
        [0., 2.],
        [0., 0.],
    ]);
    near(check(&Mesh::extrude(&p, 2.)), 6.);
    for p in [
        Profile2D::rounded_rect(2., 1., 0.5, 5),
        Profile2D::circle(1., 24),
        Profile2D::regular_polygon(6, 1.),
    ] {
        check(&Mesh::extrude_beveled(&p, 1., 0.1, 4));
    }
}
fn scene() -> Scene {
    let mut s = Scene::new("test");
    s.add(
        "cube",
        Mesh::box_size(1., 2., 3.).place_on_ground(),
        metal("#d38723", 0.3),
    );
    s
}
fn output(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target/tests")
        .join(name)
}
#[test]
fn binary_gltf() -> Result<()> {
    let s = scene();
    assert!(s.report().grounded);
    let p = output("cube.glb");
    s.export_glb(&p)?;
    let b = fs::read(p)?;
    let word = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize;
    assert_eq!(
        [word(0), word(4), word(8), word(16)],
        [0x46546c67, 2, b.len(), 0x4e4f534a]
    );
    let end = 20 + word(12);
    assert_eq!(word(end + 4), 0x004e4942);
    assert_eq!(end + 8 + word(end), b.len());
    let g: serde_json::Value = serde_json::from_slice(&b[20..end])?;
    assert_eq!(
        g["accessors"][0]["min"],
        serde_json::json!([-0.5, 0.0, -1.5])
    );
    assert_eq!(g["accessors"][2]["componentType"], 5125);
    assert_eq!(g["meshes"][0]["primitives"][0]["mode"], 4);
    for view in g["bufferViews"].as_array().unwrap() {
        assert_eq!(view["byteOffset"].as_u64().unwrap() % 4, 0)
    }
    Ok(())
}
#[test]
fn png_sheet() -> Result<()> {
    let path = output("cube.png");
    let s = scene();
    s.render_sheet(
        &path,
        SheetOptions {
            width: 401,
            height: 301,
            wireframe: true,
        },
    )?;
    let mut r = png::Decoder::new(fs::File::open(path)?).read_info()?;
    let mut buf = vec![0; r.output_buffer_size()];
    let f = r.next_frame(&mut buf)?;
    assert_eq!((f.width, f.height), (401, 301));
    assert!(buf.iter().any(|v| *v > 200));
    Ok(())
}
#[test]
fn runner_smoke() -> Result<()> {
    let cwd = output("space with spaces");
    fs::create_dir_all(&cwd)?;
    let cache = output("runner-cache");
    let cli = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_meshkit"))
            .current_dir(&cwd)
            .env("SIETCH_MESHKIT_CACHE", &cache)
            .env("SIETCH_MESHKIT_PATH", env!("CARGO_MANIFEST_DIR"))
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    cli(&["warm"]);
    assert!(cli(&["info"]).contains("warmed: true"));
    fs::write(
        cwd.join("model.rs"),
        r#"use meshkit::prelude::*;
fn main(){assert_eq!(cm(1.),mm(10.));assert!(std::path::Path::new("model.rs").exists());println!("{}",std::env::args().nth(1).unwrap());}"#,
    )?;
    let run = || cli(&["run", "model.rs", "--", "hello world"]);
    assert_eq!(run().trim(), "hello world");
    let modified = || {
        fs::metadata(cache.join("runner/src/main.rs"))
            .unwrap()
            .modified()
            .unwrap()
    };
    let before = modified();
    run();
    assert_eq!(before, modified());
    Ok(())
}
