# Shader Lab

A panel-only plugin for real-time GLSL visuals. It runs WebGL2 shaders on the selected Canvas image or video and reacts to audio, an LFO and the pointer. There is no backend process, so it also works in local-only Spaces. Install this directory through Sietch settings, then open **Shader Lab** from the tile menu.

## Use

The tile is a viewer shared with the agent. It has no presets or editor.

- Without a document it shows the selected Canvas image or video unchanged, or a short hint when nothing is selected. It never writes a document itself.
- An agent writes `<spaceDir>/docs/shader-lab/main.glsl` (any `.glsl` or `.frag` outside `backup/` works, one complete shader per file). The tile switches to the document written last and recompiles on every change. After an error the last valid picture stays.
- While a document runs, clearing the Canvas selection keeps the current source.
- Hover to reach **캔버스에 담기** (PNG with recipe) and **전체화면**.

## Controls

Nothing appears unless the agent declares controls, either in the shader:

```glsl
// @uniform float uGlow = 0.4 [0, 2] "글로우" step=0.05 group="Tone"
// @uniform bool uInvert = false "반전"
// @uniform vec2 uCenter = 0.5,0.5 [0, 1] "중심"
// @uniform vec3 uTint = #5bb0ff "색조"
```

or in `docs/shader-lab/controls.json` as `{ "controls": [...] }`, using the schema in [Plugin Tile SDK](../../docs/PLUGIN_TILE_SDK.md#theme-sync-and-agent-declared-controls). That file replaces the annotations in the tray for every shader in the Space, and `[]` hides the tray. Annotated defaults still apply.

Each `id` is the uniform name. Also declare the uniform in GLSL, unless it only drives an engine pass listed below. Colours arrive as 0..1 RGB in a `vec3`, toggles as `bool`, XY as `vec2` (y increases downward), and select options as their numeric value, or their index when not numeric. The ids `lfoHz` (range) and `lfoWave` (select: `sin`, `tri`, `saw`) drive the LFO.

`action` controls with these ids work directly: `reset`, `pause`, `capture`, `fullscreen`, `beat`, `mic`, `audio` (choose a file, then play or pause) and `audioFile` (choose another file). They are the only way to start audio input.

User values are kept per Space and document until the agent changes that control's default.

## Shader contract

A document is one fragment shader. The first line must be `#version 300 es`. Read `in vec2 vUv` (origin bottom left) and write a `vec4` to location 0.

Older `// @uniform <name> <min> <max> <default> <label>` lines still set default values but no longer add a control.

| Uniform | Meaning |
| --- | --- |
| `vec2 uResolution` | Output size in pixels, 960 to 1920 on the long side |
| `float uTime`, `float uDelta` | Seconds, seconds since the last frame |
| `int uFrame` | Frames since the last reset or compile |
| `sampler2D uSource` | Selected media, or a moving grey test scene without one |
| `sampler2D uPrev` | Previous `feedbackOut`, or the previous output without one |
| `sampler2D uNoise` | `xy` curl flow, `z` fbm, `w` source brightness. All 0..1, so subtract 0.5 from `xy` |
| `sampler2D uInstances` | Instanced grid, premultiplied colour and coverage |
| `sampler2DArray uHistory` | Last 16 stored frames, at most 960 x 540, or 540 x 960 in portrait (about 32 MiB) |
| `int uHistoryHead`, `int uHistoryCount` | Newest layer, number of filled layers |
| `float uHistoryPhase` | Fraction of a step since the newest layer was stored |
| `vec4 uPointer` | `x`, `y`, pressed, speed. All 0..1 |
| `vec4 uAudio` | Bass, mid, high, energy. All 0..1 |
| `float uBeat` | 1 on a beat, then decays to 0 |
| `vec4 uLfo` | Sine, triangle, saw (-1..1) and phase (0..1) |
| `float uLfoOut` | The waveform set by `lfoWave`, -1..1 |

Optional extra outputs, at locations 1 to 3:

- `feedbackOut` is what `uPrev` returns next frame. It keeps final grading out of the loop.
- `historyOut` is what the history stores. Without it the final output is stored.

The noise, instancing and history passes only run when the shader reads their sampler. These slider names control them: `uNoiseScale`, `uNoiseSpeed`, `uHistoryStep` (1/60 s between layers), `uGrid`, `uSize`, `uDepth`, `uRound`, `uOrbit`, `uTilt`, `uDistance`, `uWave`.

## Agent loop

1. Write `docs/shader-lab/main.glsl`. The tile recompiles on every change.
2. Read `GET /panels/shader-lab/lab/diagnostics` for `ok`, `errors`, `docPath`, `fps` and `uniforms` (control values in use). Error lines (`ERROR: 0:<line>`) match the file.
3. Call `POST /panels/shader-lab/lab/snapshot` for a frame. This also works while the tile is hidden.

## Limits

- Rendering and audio stop while the tile is hidden. Rendering drops to about 15 fps while another job uses the GPU.
- Recipes store the document revision, not the shader text. Feedback and history are not stored, so a reopened look converges on the original instead of matching it exactly.
