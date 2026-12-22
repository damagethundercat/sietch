# Shader Lab

A panel-only plugin for real-time GLSL visuals. It runs WebGL2 shaders on the selected Canvas image or video and reacts to audio, an LFO and the pointer. There is no backend process, so it also works in local-only Spaces. Install this directory through Sietch settings, then open **Shader Lab** from the tile menu.

## Use

1. Select an image or video on the Canvas. Without one, a moving grey test scene is used.
2. Pick a preset. It is written to `<spaceDir>/docs/shader-lab/main.frag.glsl`. An edited shader is first copied to `docs/shader-lab/backup/`, and **되돌리기** brings it back.
3. **조절** holds the sliders. Double-click a row to restore its default. Moved sliders are saved per Space, document and preset.
4. **반응** holds audio file, microphone, beat and LFO controls. **비트 리셋** clears the feedback on each beat.
5. **GLSL** opens the editor. Valid edits save automatically. Broken drafts stay in the tile unless you press Ctrl+S.
6. **패스** shows live thumbnails of the source, noise, feedback and final passes.
7. **커밋** adds the current frame to the Canvas as a PNG. **녹화** adds a silent clip of up to 30 seconds.
8. **라이브** or `F` hides everything but the picture. `Esc` or `F` returns.

| Preset | Technique |
| --- | --- |
| 피드백 | Ping-pong feedback with decay, zoom, rotation and beat pulse |
| 왜곡 | Curl noise and brightness-driven UV displacement with chromatic split |
| 시간 잔상 | Slit scan, time echo and ghost trail from a 16-layer history |
| 인스턴싱 | One instanced quad per grid cell, coloured and raised by the source. Drag to orbit |

## Shader contract

A document is one fragment shader. The first line must be `#version 300 es`. Read `in vec2 vUv` (origin bottom left) and write a `vec4` to location 0.

```glsl
// @uniform <name> <min> <max> <default> <label>
```

Each such line adds a slider for a `float`, `int` or `bool` uniform. Declare the uniform as well, unless it only drives an engine pass listed below. `// @preset <id>` highlights the matching preset button and is optional.

| Uniform | Meaning |
| --- | --- |
| `vec2 uResolution` | Output size in pixels, 960 to 1920 on the long side |
| `float uTime`, `float uDelta` | Seconds, seconds since the last frame |
| `int uFrame` | Frames since the last reset or compile |
| `sampler2D uSource` | Selected media or the test scene |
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
| `float uLfoOut` | The waveform picked in **반응**, -1..1 |

Optional extra outputs, at locations 1 to 3:

- `feedbackOut` is what `uPrev` returns next frame. It keeps final grading out of the loop.
- `historyOut` is what the history stores. Without it the final output is stored.

The noise, instancing and history passes only run when the shader reads their sampler. These slider names control them: `uNoiseScale`, `uNoiseSpeed`, `uHistoryStep` (1/60 s between layers), `uGrid`, `uSize`, `uDepth`, `uRound`, `uOrbit`, `uTilt`, `uDistance`, `uWave`.

## Agent loop

1. Edit `docs/shader-lab/main.frag.glsl`. The tile recompiles on every change.
2. Read `GET /panels/shader-lab/lab/diagnostics` for `ok`, `errors`, `fps` and `uniforms`. Error lines (`ERROR: 0:<line>`) match the file. After an error the last valid shader keeps running.
3. Call `POST /panels/shader-lab/lab/snapshot` for a frame. This also works while the tile is hidden or paused.

Sliders the user moved override new defaults in the document. The reported `uniforms` are the values in use.

## Limits

- The plugin iframe currently grants neither microphone nor fullscreen permission. **마이크** then shows an error, and **라이브** fills the tile or pop-out window instead of the screen.
- Rendering stops while the tile is hidden and drops to about 15 fps while **GPU 양보 중** is shown. An audio file keeps playing.
- Recipes store the document revision, not the shader text. Feedback and history are not stored, so a reopened look converges on the original instead of matching it exactly.
