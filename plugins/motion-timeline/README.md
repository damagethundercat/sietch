# Motion Timeline

Build from this directory with `cargo build --release`. Register this directory in Sietch and open the Motion Timeline tile. The preview needs only the host Panel SDK v2. MP4 requires FFmpeg with libx264 and AAC. Set `ffmpegPath` or put FFmpeg on PATH. Run `cargo test` with ffmpeg and ffprobe on PATH for the mux test.

## Viewer

The agent writes `docs/motion-timeline/motion.json` and the tile previews it live. Without a document the tile shows only a hint and writes nothing. An invalid document keeps the last valid picture. Diagnostics then list one error per broken track with its id, field and expected value, for example `keyframes` that is not an array of `{"t": ...}` objects. Space toggles playback, dragging the ruler or lanes scrubs, and clicking a clip highlights it. Layers, keys and timing are edited in the file.

```json
{
  "version": 1, "title": "Orbit", "width": 1280, "height": 720,
  "fps": 30, "duration": 6, "background": "#111113",
  "tracks": [
    {"id":"orbit","name":"Orbit","type":"shape","shape":"ring","width":460,"height":220,
     "strokeWidth":6,"color":"#ccccd0","start":0,"end":6,
     "keyframes":[{"t":0,"x":640,"y":360,"scale":0.72,"rotation":-14,"opacity":0,"ease":"easeOut"},
                  {"t":0.8,"scale":1,"rotation":0,"opacity":1},{"t":6,"rotation":20}]},
    {"id":"title","name":"Headline","type":"text","text":"SIETCH","fontSize":80,"fontWeight":700,
     "x":640,"y":360,"start":0.3,"end":5.8,"color":"#f4f4f5"}
  ]
}
```

Use even pixel dimensions 2–8192, integer fps 12–60, seconds up to 3600 and six-digit hex backgrounds. Tracks have unique string IDs, a `start` and an `end`. `duration` works in place of `end`. Array order is back to front. Visibility is start-inclusive and end-exclusive. Keys use increasing absolute seconds. Each channel interpolates independently and holds its endpoints. Coordinates are pixels from the top left, anchored at the object center. Rotation is clockwise in degrees. Uniform scale multiplies scaleX and scaleY. Opacity is 0–1. Curves are linear, easeIn, easeOut, easeInOut or spring.

- Shape supports rect, circle, pill and ring with width, height, radius, color, fill (boolean or CSS color) and strokeWidth.
- Text accepts text, fontSize, fontWeight, fontFamily, color, align and letterSpacing in pixels.
- Image uses artifactId, width, height, fit (contain, cover or fill) and borderRadius. The panel resolves media URLs at runtime.
- Video uses `artifactId` of a Canvas MP4 or WebM. See [Video tracks](#video-tracks).
- One audio clip uses filePath relative to the Space under assets/, scratch/ or docs/motion-timeline/, plus volume 0–1. Use forward slashes. The import_audio action copies audio to scratch/. read_audio supplies preview bytes. Both are limited to 32 MiB. Keep the copy while the document references it. Browser codec support varies.

## Video tracks

Place clips directly. Never convert a video to sprite sheets or image keyframes.

```json
{"id":"clip","type":"video","artifactId":"<Canvas artifact id>","start":1,"duration":4,
 "trimStart":2,"playbackRate":1,"volume":0.8,"fit":"cover","x":640,"y":360,"width":1280,"height":720,
 "keyframes":[{"t":1,"opacity":0},{"t":1.5,"opacity":1}]}
```

| Field | Meaning |
| --- | --- |
| `artifactId` | Canvas MP4 or WebM. Preferred, streamed and without a size limit |
| `src` | Instead of `artifactId`, an mp4, m4v, mov or webm path relative to the Space, such as `scratch/clip.mp4`. Preview limit 64 MiB. `artifactId` wins if both are set |
| `trimStart`, `trimEnd` | Seconds in the source, default 0 and its end |
| `playbackRate` | 0.0625 to 16, default 1. Sound keeps its pitch |
| `volume`, `muted` | 0 to 1, default 1, and default false |
| `fit` | `contain` (default), `cover` or `fill` |

Timeline time `t` shows source time `trimStart + (t - start) * playbackRate`. With `trimEnd`, `end` and `duration` may both be omitted. The clip disappears when its source runs out. The box defaults to the whole canvas, centred. `x`, `y`, `scale`, `scaleX`, `scaleY`, `rotation`, `opacity`, keyframes and `borderRadius` work as for images. Up to 16 video tracks. Scrubbing is silent, and files without sound are fine.

To animate a Shader Lab look, record it there with the `record` control, then use the id of the committed clip. See [Shader Lab](../shader-lab/README.md#from-shader-lab-to-motion-timeline).

## Controls

The tray appears only when the document has a non-empty `controls` array. See the schema in [Plugin Tile SDK](../../docs/PLUGIN_TILE_SDK.md#theme-sync-and-agent-declared-controls).

```json
{
  "controls": [
    {"id":"duration","type":"range","min":2,"max":20,"step":1,"label":"Length"},
    {"id":"tint","type":"color","default":"#5bb0ff","label":"Color"},
    {"id":"export_mp4","type":"action","label":"MP4"}
  ],
  "params": {"tint":"#5bb0ff"},
  "tracks": [{"id":"dot","type":"shape","shape":"circle","color":{"param":"tint"},"start":0,"end":2}]
}
```

- The ids `title`, `width`, `height`, `fps`, `duration` and `background` change that document field. Any other id, with or without a `params.` prefix, changes `params.<id>`.
- `{"param":"tint"}` in place of any track or keyframe value reads that parameter, or the control default when it is unset. For XY values add `"index": 0` or `1`. A toggle on `opacity` becomes 0 or 1. Top-level fields must stay literal. Panel export supports params in every track field. The headless generator does not resolve them: it rejects a param in `type`, `shape`, `text`, `artifactId`, `src`, `start`, `end`, any other video field or any keyframe value, and needs literal audio values.
- Reset restores declared `default` values. Controls without one keep their value.
- Changes preview at once and are saved to the document after a short pause. A change that makes the document invalid is refused. If the agent edits the file meanwhile, the file wins.
- Built-in actions are `play`, `capture` (PNG to the Canvas) and `export_mp4` (press again to cancel).

## Export

The `export_mp4` action control renders every layer in the panel. It calls export_begin with dimensions, fps, totalFrames, document provenance and optional audioRelPath or audioBase64/audioExt plus start, end and volume. `videos` lists the tracks whose sound FFmpeg mixes in, because their picture is already in the frames. Push contiguous zero-based frames via export_push_frames with exportId and frames containing index, dataBase64 and a consistent png or jpg ext. The response counts all received frames. Use export_cancel before encoding and plugin.cancel with jobId during encoding. inspect_space returns docs, audioFiles and FFmpeg status.

Generate with model `motion-timeline:export_mp4` and params.exportId to consume the sequence. Preview, snapshot, PNG and frame export use the same Canvas2D evaluator. Frame i samples i/fps. H.264 compression and YUV conversion can change pixel values. Temporary frames require disk space until encoding ends. Session IDs live in the plugin process. The panel seeks every video to each frame, so long clips with sparse keyframes export slowly.

Without exportId the generator reads docPath (default motion.json) in the Space inferred from the host job output directory. This headless mode composes the background, video tracks and audio in FFmpeg. It does not draw shapes, text or images, and it rejects video tracks with keyframes or borderRadius. Use the panel for those. Optional params include width, height, fps, crf (10–35), label and docRevision.
