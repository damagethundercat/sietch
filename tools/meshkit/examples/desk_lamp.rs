//! Articulated task light. Dimensions in this design are millimeters.
use meshkit::prelude::*;
use std::{path::PathBuf, time::Instant};

const REACH: f32 = 106.0;
fn rod(a: Vec3, b: Vec3, r: f32) -> Mesh {
    Mesh::sweep_tube(&[a.into(), b.into()], r, 20)
}
fn lamp() -> Scene {
    let mut s = Scene::new("ORBIT  /  01");
    let enamel = Material::hex("#396861").metallic(0.38).roughness(0.29);
    let brass = metal("#edb875", 0.32);
    let dark = metal("#42474b", 0.38);
    let rubber = matte("#303235");
    let mut add = |name: &str, m: Mesh, mat: Material| s.add(name, m.scale_uniform(mm(1.)), mat);
    let foot = add(
        "Rubber foot",
        Mesh::cylinder(92., 4., 80).place_on_ground(),
        rubber,
    );
    let base = Mesh::revolve(
        &[
            [0., 0.],
            [93., 0.],
            [98., 2.],
            [99., 4.],
            [99., 12.],
            [97., 15.],
            [91., 19.],
            [86., 20.],
            [0., 20.],
        ],
        80,
    );
    let pocket = Mesh::cylinder(14., 14., 36).translate(38., 20., 46.);
    add(
        "Cast plinth",
        base.difference(&pocket)
            .with_smooth_normals(32.)
            .place_on_top(foot.max.y * 1000.),
        enamel,
    );
    add(
        "Plinth reveal",
        Mesh::torus(98.8, 0.9, 80, 10).translate(0., 11., 0.),
        brass,
    );
    add(
        "Switch gasket",
        Mesh::tube(13.9, 11.4, 5., 40).translate(38., 20., 46.),
        rubber,
    );
    add(
        "Power switch",
        Mesh::revolve(
            &[[0., 17.], [10.8, 17.], [10.8, 24.], [10., 25.], [0., 25.]],
            48,
        )
        .translate(38., 0., 46.),
        brass,
    );
    add(
        "Indicator",
        Mesh::box_size(1.6, 0.35, 6.).translate(38., 25., 46.),
        enamel,
    );
    add(
        "Turntable",
        Mesh::revolve(
            &[
                [0., 24.],
                [39., 24.],
                [39., 27.],
                [36., 30.],
                [24., 30.],
                [20., 34.],
                [20., 49.],
                [17., 52.],
                [0., 52.],
            ],
            56,
        )
        .translate(-22., 0., 0.),
        dark,
    );
    add(
        "Turntable band",
        Mesh::cylinder(20.6, 4., 56).translate(-22., 39., 0.),
        brass,
    );
    let a = Vec3::new(-22., 66., 0.);
    let b = Vec3::new(-165., 288., 0.);
    let c = Vec3::new(REACH, 453., 0.);
    add(
        "Fork",
        Mesh::rounded_box(27., 32., 35., 6., 4).translate(a.x, 56., 0.),
        enamel,
    );
    for (i, (p, q)) in [(a, b), (b, c)].into_iter().enumerate() {
        let axis = (q - p).normalize();
        let offset = Vec3::new(-axis.y, axis.x, 0.) * 11.;
        let rails = |start, end, r| {
            rod(p + axis * start + offset, q - axis * end + offset, r).merge(&rod(
                p + axis * start - offset,
                q - axis * end - offset,
                r,
            ))
        };
        add(&format!("Link {} rails", i + 1), rails(6., 6., 5.2), enamel);
        add(
            &format!("Link {} ferrules", i + 1),
            rails(9., (q - p).length() - 31., 6.1).merge(&rails((q - p).length() - 31., 9., 6.1)),
            brass,
        );
        add(
            &format!("Link {} tensioner", i + 1),
            rod(p + axis * 19., q - axis * 19., 2.1),
            dark,
        );
        let coils: Vec<_> = (0..=600)
            .map(|j| {
                let t = j as f32 / 600.;
                let angle = t * std::f32::consts::TAU * 16.;
                (p + axis * (36. + t * 68.)
                    + offset.normalize() * angle.cos() * 4.
                    + Vec3::Z * angle.sin() * 4.)
                    .into()
            })
            .collect();
        add(
            &format!("Link {} spring", i + 1),
            Mesh::sweep_tube(&coils, 1.15, 12),
            brass,
        );
    }
    for (i, p) in [a, b, c].into_iter().enumerate() {
        let pivot = |r, h, z| {
            Mesh::cylinder(r, h, 48)
                .rotate_x(90.)
                .translate(p.x, p.y, z)
        };
        add(&format!("Pivot {}", i + 1), pivot(19., 39., 0.), enamel);
        add(
            &format!("Pivot {} washers", i + 1),
            pivot(15., 4., 21.).sym_z(),
            dark,
        );
        add(
            &format!("Pivot {} dial", i + 1),
            pivot(11., 9., 26.).sym_z(),
            brass,
        );
        add(
            &format!("Pivot {} fastener", i + 1),
            Mesh::cylinder(5., 2., 6)
                .rotate_x(90.)
                .translate(p.x, p.y, 31.)
                .sym_z(),
            dark,
        );
    }
    let crown = c + Vec3::new(58., -16., 0.);
    let head = |m: Mesh| m.rotate_z(27.).translate(crown.x, crown.y, crown.z);
    add("Neck", rod(c, crown, 9.), dark);
    add(
        "Socket",
        head(Mesh::revolve(
            &[
                [0., -18.],
                [25., -18.],
                [25., -5.],
                [22., 0.],
                [15., 0.],
                [15., 12.],
                [12., 15.],
                [0., 15.],
            ],
            56,
        )),
        brass,
    );
    // Closed thin wall with an annular return, slotted before the final tilt.
    let shell = Mesh::revolve(
        &[
            [107., -148.],
            [109., -146.],
            [108., -143.],
            [50., -51.],
            [44., -21.],
            [39., -16.],
            [0., -16.],
            [0., -19.],
            [38., -19.],
            [41., -22.],
            [47., -52.],
            [105., -145.],
            [105., -148.],
            [107., -148.],
        ],
        64,
    );
    let vents = Mesh::box_size(6., 21., 22.)
        .translate(0., -36., 46.)
        .radial_array(16, 360.);
    add(
        "Vented spun shade",
        head(shell.difference(&vents).with_smooth_normals(28.)),
        enamel,
    );
    add(
        "Rolled lip",
        head(Mesh::torus(107., 2.6, 80, 12).translate(0., -147., 0.)),
        brass,
    );
    add(
        "Reflector",
        head(Mesh::revolve(
            &[
                [45., -92.],
                [44., -91.],
                [22., -63.],
                [22., -20.],
                [19., -20.],
                [19., -64.],
                [43., -92.],
                [45., -92.],
            ],
            48,
        )),
        brass,
    );
    add(
        "Opal globe",
        head(Mesh::sphere(37., 48).translate(0., -118., 0.)),
        emissive_hex("#ffcb84", 3.8),
    );
    let cable: Vec<_> = (0..=90)
        .map(|i| {
            let t = i as f32 / 90.;
            [
                -15. - 180. * t * t + 34. * (t * 6.).sin(),
                3.5 + 9. * (1. - t * 3.).max(0.).powi(3),
                -91. - 145. * t - 23. * (t * 5.).sin(),
            ]
        })
        .collect();
    add(
        "Power cord",
        Mesh::sweep_tube(&cable, 3.5, 14).place_on_ground(),
        rubber,
    );
    add(
        "Strain relief",
        Mesh::cylinder(6., 23., 24)
            .rotate_x(90.)
            .translate(-10., 12., -99.),
        dark,
    );
    s
}
fn main() -> Result<()> {
    let mut glb = PathBuf::from("desk_lamp.glb");
    let mut sheet = PathBuf::from("desk_lamp_4view.png");
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let path = args
            .next()
            .ok_or_else(|| std::io::Error::other("expected output path"))?;
        if arg == "--glb" {
            glb = path.into()
        } else if arg == "--sheet" {
            sheet = path.into()
        } else {
            return Err(std::io::Error::other("expected --glb or --sheet").into());
        }
    }
    let scene = lamp();
    scene.export_glb(glb)?;
    let start = Instant::now();
    scene.render_sheet(sheet, SheetOptions::default())?;
    eprintln!("sheet: {}ms", start.elapsed().as_millis());
    println!("{}", serde_json::to_string_pretty(&scene.report())?);
    Ok(())
}
