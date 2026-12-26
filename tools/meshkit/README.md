# meshkit

A standalone Rust modeling library and script runner. Run Cargo from this directory.
Keep Cargo.lock with the package. csgrs 0.20.1 depends on the yanked core2 0.4.0
release. The runner seeds a new cache from the checked-in lockfile.

```powershell
cargo build --release --bin meshkit
$cli = (Resolve-Path target/release/meshkit.exe).Path
& $cli warm
& $cli run examples/desk_lamp.rs -- --glb target/poc/desk_lamp.glb --sheet target/poc/desk_lamp_4view.png
```

The runner compiles trusted Rust programs with the local Cargo toolchain. Scripts
run with the caller's privileges and working directory. Source is copied into a
single cached crate, so use runtime paths for Space assets. Relative mod and
include! paths resolve in the cache. Runs sharing a cache are serialized.
Use SIETCH_MESHKIT_PATH for the package directory and SIETCH_MESHKIT_CACHE
to override ~/.sietch/cache/meshkit. Run `meshkit info` to check both paths.

```rust
use meshkit::prelude::*;

fn main() -> Result<()> {
    let mut scene = Scene::new("Stand");
    let base = scene.add("Foot", Mesh::cylinder(mm(60.), mm(12.), 64).place_on_ground(),
                         metal("#45504d", 0.33));
    scene.add("Post", Mesh::rounded_box(mm(25.), cm(18.), mm(25.), mm(4.), 4)
              .place_on_top_of(&base), wood("#ae754a"));
    scene.export_glb("stand.glb")?;
    scene.render_sheet("stand.png", SheetOptions::default())?;
    println!("{}", serde_json::to_string(&scene.report())?);
    Ok(())
}
```

Geometry is right-handed, in meters, with +Y up and +Z toward the front camera.
Mesh rotations and radial arrays take degrees. Use deg() for radians in trig.
Positions are baked into geometry. Mirroring and arrays act about the origin.
Material hex values are sRGB, float channels are linear.

Use simple polygons, positive dimensions, at least three radial segments, and
bevels small enough to keep inset edges from crossing. Supply loft rings with
matching vertex order and planar ends. Revolve follows a radius/Y outline.
Include axis endpoints for caps or repeat the first point for a closed shell.
Avoid abrupt reversals and bends tighter than the sweep radius. Invalid builder
inputs can panic. Use closed solids for booleans, with cutters extending through
the target wall. Dense or nearly coincident BSP surfaces can be expensive.
Merge and arrays concatenate geometry without removing internal surfaces.

The preview approximates reflections, transparency and contact shadows.
The GLB is uncompressed, with a separate indexed primitive for each nonempty part.
The viewport limit is six million combined vertices and index entries.

## Windows PoC measurement

Rust 1.98.0, release CLI, a new SIETCH_MESHKIT_CACHE under target, previously
downloaded Cargo registry dependencies. A single warm took 44,831 ms. The first
desk_lamp.rs build took 896 ms and execution took 329 ms (142 ms for the sheet).
Changing REACH from 106.0 to 116.0 in a temporary copy took 875 ms to rebuild and
302 ms to execute (149 ms for the sheet). These are individual wall-clock samples.

The original has 37 parts, 50,176 triangles and 32,490 vertices. The 1,413,248-byte
GLB passed the viewport3d.js glb() parser in Node. The 1600 x 1200 preview was
520,745 bytes. Both files were byte-identical on a second original run.
