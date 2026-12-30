# Shader Lab

A panel-only plugin for real-time GLSL visuals. It runs WebGL2 shaders on the selected Canvas image or video and reacts to audio, an LFO and the pointer. There is no backend process, so it also works in local-only Spaces. Install this directory through Sietch settings, then open **Shader Lab** from the tile menu.

## Use

The tile is a viewer shared with the agent. It has no presets or editor.

- Without a document it shows the selected Canvas image or video unchanged, or a short hint when nothing is selected. It never writes a document itself.
- An agent writes `<spaceDir>/docs/shader-lab/main.glsl` (any `.glsl` or `.frag` outside `backup/` works, one complete shader per file). The tile switches to the document written last and recompiles on every change. After an error the last valid picture stays.
- While a document runs, clearing the Canvas selection keeps the current source.
- Hover to reach Add to Canvas (`캔버스에 담기`, PNG with recipe), Record clip (`영상 클립 녹화`) and Fullscreen (`전체화면`).
- The picture starts below the floating titlebar, so nothing at its top edge is covered.

## Controls

Nothing appears unless the agent declares controls, either in the shader:

```glsl
// @uniform float uGlow = 0.4 [0, 2] "Glow" step=0.05 group="Tone"
// @uniform bool uInvert = false "Invert"
// @uniform vec2 uCenter = 0.5,0.5 [0, 1] "Center"
// @uniform vec3 uTint = #5bb0ff "Tint"
```

or in `docs/shader-lab/controls.json` as `{ "controls": [...] }`, using the schema in [Plugin Tile SDK](../../docs/PLUGIN_TILE_SDK.md#theme-sync-and-agent-declared-controls). That file replaces the annotations in the tray for every shader in the Space, and `[]` hides the tray. Annotated defaults still apply.

Each `id` is the uniform name. Also declare the uniform in GLSL, unless it only drives an engine pass listed below. Colours arrive as 0..1 RGB in a `vec3`, toggles as `bool`, XY as `vec2` (y increases downward), and select options as their numeric value, or their index when not numeric. The ids `lfoHz` (range) and `lfoWave` (select: `sin`, `tri`, `saw`) drive the LFO.

`action` controls with these ids work directly: `reset`, `pause`, `capture`, `record` (alias `capture_video`), `fullscreen`, `beat`, `mic`, `audio` (choose a file, then play or pause) and `audioFile` (choose another file). They are the only way to start audio input.

User values are kept per Space and document until the agent changes that control's default.

## Capture

| | `capture` | `record` |
| --- | --- | --- |
| Result | One PNG | MP4 (H.264), or WebM where the WebView cannot encode MP4 |
| Length | Current frame | 5 seconds. A `recordSeconds` range control sets 1 to 30 |
| Use as | `image` track, reference, still | `video` track |

Both use the full output size and commit to the Canvas with document, uniforms and source in the recipe. A clip also stores `width`, `height` and `duration` in its metadata. Recording runs in real time at up to 30 fps without sound. Press again to finish early. It resumes a paused shader. Changing the source ends the clip and keeps it. Hiding the tile or switching Space discards it.

### From Shader Lab to Motion Timeline

Recording needs the visible tile, so an agent declares the control and the user presses it. The agent bridge cannot start it.

1. Declare the controls in `docs/shader-lab/controls.json`. This file replaces the annotated controls in the tray, so repeat the ones to keep:

```json
{ "controls": [
  { "id": "recordSeconds", "type": "range", "min": 1, "max": 30, "step": 1, "default": 5, "unit": "s", "label": "Length" },
  { "id": "record", "type": "action", "label": "Record" }
] }
```

2. Ask the user to press **Record**, or the record button in the corner. The clip appears on the Canvas with the method `shader-lab:record`.
3. Use its artifact id in `docs/motion-timeline/motion.json`, as `{"id":"look","type":"video","artifactId":"<id>","start":0,"duration":5,"fit":"cover"}`. See [Video tracks](../motion-timeline/README.md#video-tracks).

Do not port the shader to Python or build sprite sheets to move a look into the timeline.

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
