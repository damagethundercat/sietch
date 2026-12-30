---
name: rust-3d-modeling
description: Build parametric and CSG 3D models in fast headless Rust with meshkit, export standard .glb, inspect via 4-view PNG sheets, and hand off to blender-stage when photoreal rendering is needed.
tags:
  - 3d
  - modeling
  - rust
  - glb
  - meshkit
---

# Rust Code-to-3D Modeling (`meshkit`)

Write single-file Rust scripts using `meshkit` for fast, type-checked procedural & CSG 3D modeling instead of slow/brittle Blender Python (`bpy`). Typical edit -> rebuild -> GLB + 4-view PNG loop is **~1.2 seconds**.

## Workflow Loop

1. Write a self-contained script in the Space's `scratch/` folder (e.g. `scratch/prop.rs`).
2. Run it with `meshkit` (pre-warmed cache in `~/.sietch/cache/meshkit`):
   ```bash
   meshkit run scratch/prop.rs -- --glb scratch/prop.glb --sheet scratch/prop_4view.png
   ```
   *(If `meshkit` is not on `PATH`, run `~/.sietch/bin/meshkit` or build it with `cargo build --release --bin meshkit` in the meshkit package. First run on a new machine: `meshkit warm`.)*
3. **Always inspect the 4-view PNG** (`3/4 HERO`, `FRONT +Z`, `RIGHT +X`, `TOP +Y`) and the JSON `SceneReport` (`triangles`, `size`, `grounded`, `warnings`).
4. Iterate parameters/proportions in `scratch/prop.rs` and re-run (~1s) until silhouette, clearances, and grounding are right.
5. Deliver outputs:
   - Commit the inspection sheet PNG to the Sietch canvas with `sietch-bridge commit --stage draft|final --method meshkit --params-json ...`.
   - For **interactive 3D preview** in Sietch's `blender-stage` tile: copy the `.glb` to `<space>/docs/blender-stage/proxy.glb` (the tile auto-reloads it, converting standard glTF Y-up to Blender Z-up automatically).
   - For **photoreal lighting / Cycles / turntable renders**: hand off the `.glb` to `blender-stage` only after geometry is finalized.

## Script Skeleton

```rust
use meshkit::prelude::*;

fn main() -> Result<()> {
    let mut scene = Scene::new("Prop Name");

    let base = scene.add(
        "Base",
        Mesh::cylinder(mm(60.), mm(12.), 64).place_on_ground(),
        metal("#3a4246", 0.32),
    );
    scene.add(
        "Body",
        Mesh::rounded_box(mm(48.), mm(90.), mm(48.), mm(6.), 4).place_on_top_of(&base),
        matte("#d8d6d0"),
    );

    scene.export_glb("scratch/prop.glb")?;
    scene.render_sheet("scratch/prop_4view.png", SheetOptions::default())?;
    println!("{}", serde_json::to_string_pretty(&scene.report())?);
    Ok(())
}
```

## API Cheat Sheet

### Conventions & Units
- Right-handed **Y-up** (`+X` right, `+Y` up, `+Z` front toward camera), **meters**, CCW front faces.
- Helpers: `mm(v)`, `cm(v)`, `deg(v)` (note: `Mesh::rotate_*` and `radial_array` take **degrees**; use `deg()` only for `sin`/`cos`).
- Tip: author dimensions in millimeters and scale once in a small helper: `s.add(name, m.scale_uniform(mm(1.)), mat)`.

### Materials (`Material` + presets)
- `Material::hex("#rrggbb")` (sRGB hex converted to linear), `.metallic(0..1)`, `.roughness(0..1)`, `.alpha(0..1)`, `.emissive_rgb(r, g, b)`, `.double_sided(bool)`.
- Presets: `matte(hex)`, `metal(hex, roughness)`, `plastic(hex, roughness)`, `glass(hex)`, `wood(hex)`, `emissive_hex(hex, strength)`.

### Primitives & Procedural Builders (`Mesh`)
- **Primitives** (centered at origin):
  - `Mesh::box_size(w, h, d)` · `Mesh::rounded_box(w, h, d, r, segs)`
  - `Mesh::cylinder(r, h, segs)` · `Mesh::frustum(r_bot, r_top, h, segs)` · `Mesh::tube(outer_r, inner_r, h, segs)`
  - `Mesh::sphere(r, segs)` · `Mesh::capsule(r, total_h, segs)` · `Mesh::torus(major_r, minor_r, major_segs, minor_segs)`
- **2D Profiles (`Profile2D`)**: `rect(w, h)`, `rounded_rect(w, h, r, segs)`, `circle(r, segs)`, `regular_polygon(sides, r)`, `polygon(vec![[x, z], ...])`.
- **Extrude / Revolve / Loft / Sweep**:
  - `Mesh::extrude(&profile, height)` · `Mesh::extrude_beveled(&profile, height, bevel, segs)`
  - `Mesh::revolve(&[[r, y], ...], segs)` — lathe around Y; include `r = 0.0` endpoints to cap, or close the outline loop for thin-walled shells.
  - `Mesh::loft(&rings, closed_caps)` — skin matching cross-section rings.
  - `Mesh::sweep_tube(&path_xyz, radius, radial_segs)` — cables, springs, pipes, frames.

### Booleans, Transforms & Normals
- **CSG Booleans**: `a.union(&b)`, `a.difference(&b)`, `a.intersect(&b)` (use closed solids; extend cutters slightly past target walls; follow with `.with_smooth_normals(28..35.)`).
- **Fast Combine**: `a.merge(&b)` (concatenates without boolean cost when parts touch or share a material).
- **Placement**: `.translate(x, y, z)`, `.rotate_x/y/z(deg)`, `.scale(sx, sy, sz)`, `.scale_uniform(s)`, `.place_on_ground()`, `.place_on_top_of(&bounds)`, `.place_on_top(y)`, `.place_under(y)`, `.center_xz()`, `.center_all()`.
- **Symmetry & Arrays** (around origin): `.mirror_x()`, `.mirror_z()`, `.sym_x()`, `.sym_z()`, `.linear_array(n, [dx, dy, dz])`, `.radial_array(n, total_deg)`.
- **Normals**: `.with_flat_normals()` · `.with_smooth_normals(crease_deg)` (use `28.0..35.0` on machined/beveled/CSG parts).

### Export & Inspection
- `scene.export_glb(path)` — uncompressed glTF 2.0 `.glb` (direct `blender-stage` compatible; keep total vertices + indices under 6M).
- `scene.render_sheet(path, SheetOptions { width: 1600, height: 1200, wireframe: false })` — fast CPU 4-view PNG.
- `scene.report()` — returns `SceneReport` with `part_count`, `triangles`, `vertices`, `bounds_min`, `bounds_max`, `size`, `grounded`, `warnings`.

## Modeling Best Practices
- Put key dimensions at the top of the script as `const` parameters so iterations are 1-line edits.
- Keep separate materials as separate `scene.add(...)` parts (e.g. body, trim, fasteners, glass, emissive) so both the 4-view sheet and Blender materials read clearly.
- Avoid dense meshes inside CSG booleans; keep boolean operands clean (32–64 radial segments) and use `.merge()` for non-intersecting sub-parts.
- Reference full example: `examples/desk_lamp.rs` in the meshkit package (`meshkit info` prints its path).
