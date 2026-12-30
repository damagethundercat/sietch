# Shader Probe FX

A panel-only plugin that runs a live WebGL2/GLSL ES 3.00 effect on the selected Canvas image. It has no backend process and works in local-only Spaces. Install this directory through Sietch settings, then open **Shader Probe FX** from the tile menu. Removing the registration detaches it. Documents and captures stay in the Space.

## Use

1. Select an image on the Canvas. Without one the panel renders a neutral procedural gradient. Images are scaled down to 2048 px on the longest side.
2. Move the sliders. Double-click a slider row to restore its default.
3. Edit the shader in the GLSL code drawer (`GLSL 코드`), or let an agent edit `<spaceDir>/docs/shader-probe/main.frag.glsl` (also reachable at `PUT /docs/shader-probe/main.frag.glsl`). The panel recompiles on every change. After a compile error the last valid shader keeps running.
4. Commit to Canvas (`캔버스에 커밋`) saves the visible frame as a new artifact linked to its source image. Open in panel (`패널에서 열기`) in the artifact viewer restores the document, uniforms, time and source.

The recipe records the document path and revision, not the shader text. Reopening uses the current document. Feedback history is not stored either, so a restored frame converges on the original look instead of matching it pixel for pixel.

## Shader contract

Start the document with `#version 300 es` on the first line. Read `v_uv` and write one `out vec4`. Each directive below adds a slider for a `float`, `int` or `bool` uniform that you also declare:

```glsl
// @uniform <name> <min> <max> <default>
```

| Uniform | Meaning |
| --- | --- |
| `sampler2D u_image` | Source image |
| `sampler2D u_prev` | Previous output, for feedback |
| `vec2 u_resolution` | Output size in pixels |
| `float u_time` | Seconds |
| `int u_frame` | Frames since the last feedback reset |

Agents can read `GET /panels/shader-probe/fx/diagnostics` for compile errors, FPS and uniforms, and call `POST /panels/shader-probe/fx/snapshot` for the current frame.

## WebView spike

The strip under the image shows FPS, average frame interval, `isSecureContext` (`SEC`), WebGPU presence (`WGPU`) and the renderer. Rendering pauses when the panel is hidden and drops to about 10 fps while `GPU BUSY` is shown.

Record these on both WebView2 and WKWebView:

- FPS in a docked tile and in a detached window. A steady 30 fps on macOS points to WKWebView iframe throttling.
- `SEC` and `WGPU` values.
- FPS and VRAM while `local-inference` or `comfyui-headless` is generating.
