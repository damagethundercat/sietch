# Blender Stage

Sietch Panel SDK v2 tile and standalone JSON-RPC plugin. Build in this directory with `cargo build --release`, then enable or reload Blender Stage in Sietch. The panel uses WebGL2 and has no network dependencies. Blender and FFmpeg are optional for preview and PNG capture.

## Setup

Use Blender 4.2+ with Cycles and the glTF exporter. Discovery checks the configured executable, PATH, then standard install locations. Set `blenderPath` or `ffmpegPath` to override discovery. The settings default to Cycles, 32 samples and GPU preference. Cycles uses CPU when no supported device is found. The EEVEE identifier maps to `BLENDER_EEVEE` on Blender 5. Reload the plugin after installing tools to refresh agent discovery.

## Panel

Blender Stage is a shared, agent-first viewer. It starts with an empty grid and never creates a demo document. The agent authors `docs/blender-stage/scene.json` or syncs a trusted script to `proxy.glb`. The tile listens for scene edits and checks for proxy replacements every five seconds while visible and GPU-idle. Drag to orbit, Shift-drag or right-drag to pan, scroll to zoom and double-click to reset. The bottom dock resets the camera, toggles wireframe, cycles lighting, toggles the grid and captures a PNG to Canvas.

Drop a GLB for a temporary preview. GLBs support static uncompressed triangle meshes, nested transforms, indexed or non-indexed attributes and embedded base color images. No skinning, animation, sparse accessors, external files or compressed geometry.

An optional SDK v2 `controls` array in scene.json reveals a corner tray. Values persist in `params`. The preview applies `lightIntensity` (multiplier) and `rotationY` (degrees) immediately. Offline renders use the authored objects and lights. Action IDs include `sync_scene`, `render_cycles`, `render_eevee` and `render_turntable`.

## Scene format

Use Blender Z-up coordinates, XYZ Euler degrees, half-extents for box scale, unit radii and depth 2 for cylinders and cones. The torus has major radius 1 and tube radius 0.28. Yaw zero looks along +Y. Angles are in degrees. Colors accept sRGB hex or linear RGB triples.

```json
{
  "controls": [
    {"id":"lightIntensity","type":"range","min":0,"max":3,"default":1},
    {"id":"render_cycles","type":"action","label":"Cycles"}
  ],
  "params": {"lightIntensity":1},
  "background": "#18181b",
  "camera": {"target":[0,0,1],"yaw":30,"pitch":18,"distance":7,"fov":40},
  "objects": [
    {"type":"sphere","position":[0,0,1],"rotation":[0,0,0],"scale":[1,1,1],
     "material":{"color":"#aebac5","metallic":0.75,"roughness":0.25}}
  ],
  "lights": [{"type":"area","position":[-4,-4,6],"intensity":900,"size":4,"color":"#ffffff"}]
}
```

Supported types are `box`, `sphere`, `cylinder`, `cone`, `torus` and `plane`. Omit lights for studio lighting. Preview uses up to four light positions.

## Backend

- `inspect_space` lists stage files and tool versions. `read_binary_doc` takes a relative GLB path up to 32 MiB. Use forward slashes within the plugin's document directory.
- `sync_scene` builds a sibling blend and replaces `proxy.glb`. **Only use trusted Python sources.** A .py source executes with Blender's full user privileges. File containment does not sandbox Python.
- `render_still` and `render_turntable` accept JSON or blend inputs. Rendering JSON **replaces the sibling .blend**. Save manual edits under a different name. Default size is 1024 × 1024. Turntables require even dimensions and default to 120 frames at 24 fps. External FFmpeg encodes H.264 yuv420p with faststart. Without it, Blender encodes the animation directly using its built-in encoder.
- Protocol v1 generation resolves Space from the host's `<space>/scratch/.plugin-jobs/<id>` output directory when the host omits `spaceDir`. Temporary scripts and frames are removed after rendering or cancellation.

Run `cargo fmt --check`, `cargo test`, `node --check ui/viewport3d.js` and `node --check ui/app.js` here.
