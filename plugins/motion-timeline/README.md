# Motion Timeline

Build from this directory with `cargo build --release`. Register this directory in Sietch and open the Motion Timeline tile. The preview needs only the host Panel SDK v2. MP4 requires FFmpeg with libx264 and AAC. Set `ffmpegPath` or put FFmpeg on PATH. Run `cargo test` with ffmpeg and ffprobe on PATH for the mux test.

## Editing

Opening an empty Space creates `docs/motion-timeline/motion.json`. Space toggles playback. Scrub the ruler, move a clip to shift its keys, or trim a handle to change visibility. Opacity and scale edits set keys at the playhead. Easing buttons set the outgoing curve for the entire clip. Use JSON for individual keys, typography, layout and shape options. Edits save with the last revision. On conflict copy the draft, reload the current document and merge in the JSON drawer.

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

Use even pixel dimensions 2–8192, integer fps 12–60, seconds up to 3600 and six-digit hex backgrounds. Tracks have unique string IDs. Array order is back to front. Visibility is start-inclusive and end-exclusive. Keys use increasing absolute seconds. Each channel interpolates independently and holds its endpoints. Coordinates are pixels from the top left, anchored at the object center. Rotation is clockwise in degrees. Uniform scale multiplies scaleX and scaleY. Opacity is 0–1. Curves are linear, easeIn, easeOut, easeInOut or spring.

- Shape supports rect, circle, pill and ring with width, height, radius, color, fill (boolean or CSS color) and strokeWidth.
- Text accepts text, fontSize, fontWeight, fontFamily, color, align and letterSpacing in pixels.
- Image uses artifactId, width, height, fit (contain or cover) and borderRadius. The panel resolves media URLs at runtime.
- One audio clip uses filePath relative to the Space under assets/, scratch/ or docs/motion-timeline/, plus volume 0–1. Use forward slashes. The picker copies audio to scratch/ via import_audio. read_audio supplies preview bytes. Both are limited to 32 MiB. Keep the copy while the document references it. Browser codec support varies.

## Export

The panel calls export_begin with dimensions, fps, totalFrames, document provenance and optional audioRelPath or audioBase64/audioExt plus start, end and volume. Push contiguous zero-based frames via export_push_frames with exportId and frames containing index, dataBase64 and a consistent png or jpg ext. The response counts all received frames. Use export_cancel before encoding and plugin.cancel with jobId during encoding. inspect_space returns docs, audioFiles and FFmpeg status.

Generate with model `motion-timeline:export_mp4` and params.exportId to consume the sequence. Preview, snapshot, PNG and frame export use the same Canvas2D evaluator. Frame i samples i/fps. H.264 compression and YUV conversion can change pixel values. Temporary frames require disk space until encoding ends. Session IDs live in the plugin process.

Without exportId the generator reads docPath (default motion.json) in the Space inferred from the host job output directory. This headless mode renders only the solid background and optional audio. Use the panel for all visual layers. Optional params include width, height, fps, crf (10–35), label and docRevision.
