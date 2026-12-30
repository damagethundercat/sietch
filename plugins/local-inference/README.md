# Sietch Local Inference

This standalone Rust executable implements Sietch Plugin Protocol v1 on Windows and Linux. It starts H3 Studio or stable-diffusion.cpp directly. No ComfyUI installation, service, workflow, or Python runtime is required. Models, inference binaries, drivers, and Tela are supplied separately.

## Build and install

From this directory, run the following commands with stable Rust.

```sh
cargo fmt -- --check
cargo test
cargo build --release
```

Register this directory in Sietch's plugin settings. The manifest expects the binary under `target/release` in this directory. The local workspace and lockfile are independent of Sietch. Keep generated `target/` files out of source control.

## Discovery

| Setting | Search order after the configured path |
| --- | --- |
| `h3StudioPath` | `H3_STUDIO_PATH`, then `h3-studio` on PATH, then `h3-studio/` or `h3-studio/target/release/` under a search root |
| `h3DllPath` | H3 Studio's own Tela discovery, including `H3_DLL_PATH` |
| `sdCliPath` | `SD_CLI_PATH`, then `sd-cli` or `sd` on PATH, then common stable-diffusion.cpp folders (`sd-cpp/`, `stable-diffusion.cpp/build/bin/`, `bin/`) under a search root |
| `modelsRoot` | `SIETCH_MODELS_DIR`, `COMFYUI_MODELS`, `SD_MODELS_DIR`, then the best populated ComfyUI-style models folder within four levels of a search root |

Search roots are the folders in `SIETCH_LOCAL_INFERENCE_ROOTS` (absolute paths, separated like `PATH`), then standard per-user and system locations such as the home folder. Other drives are never scanned, so set a path or add a root for tools and models kept elsewhere, for example `SIETCH_LOCAL_INFERENCE_ROOTS=E:\ai;F:\models`.

Use absolute paths. Set `sdCliPath` explicitly if another program named `sd` is on PATH. Reload the plugin after changing model files. H3 Studio supplies its catalog through `models --json`. SD.cpp options come from recursive folder scans for GGUF, safetensors and CKPT files. A file match does not guarantee model compatibility. The plugin reports healthy when H3's doctor passes or SD.cpp has an executable and at least one checkpoint candidate.

## GPU lifecycle and catalog queries

The manifest and both generators share `resourceGroup` of `gpu-vram`. The manifest requests a 180-second idle timeout (`idleTimeoutSecs`). `plugin.unload` immediately returns `{"unloaded":true,"activeJobs":0}` with the current job count. Active jobs continue and each child releases its VRAM on exit.

For `list_models` and `list_loras`, pass optional filters in the action's nested `params` object.

```json
{"jsonrpc":"2.0","id":4,"method":"plugin.action","params":{"action":"list_loras","params":{"query":"blue","kind":"all","limit":5}}}
```

`query` matches a substring of the label, value or hint. Both search and `kind` (`h3`, `sdCpp`, default `all`) ignore case. The response echoes the supplied query and effective `limit` (default 30, clamped to 1-500). Each selected backend returns a page for LoRAs or one page per model category. Each page includes `items`, matching `total` before limiting, `returned` and `truncated`.

## Stdio

Send one UTF-8 JSON object per line. Match replies by ID. Generation, discovery and actions may finish out of order. Progress events carry the job ID. Use a fresh output directory per job. Only send trusted paths and prompts, as the recorded command includes the prompt and local file names.

```jsonl
{"jsonrpc":"2.0","id":1,"method":"plugin.describe","params":{"config":{},"hostPlatform":"windows"}}
{"jsonrpc":"2.0","id":2,"method":"plugin.action","params":{"action":"doctor","config":{}}}
{"jsonrpc":"2.0","id":3,"method":"plugin.generate","params":{"jobId":"demo","generatorId":"h3-ref2va","prompt":"@1 turns toward the light","references":[{"id":"a","mediaKind":"image","path":"D:/inputs/portrait.png"}],"outputDir":"D:/outputs/demo","params":{"preset":"pika","dryRun":true},"config":{}}}
{"jsonrpc":"2.0","id":4,"method":"plugin.cancel","params":{"jobId":"demo"}}
```

The other actions are `list_models`, `list_loras`, `list_profiles`, `save_profile`, and `delete_profile`. Saved profiles live in `~/.sietch/plugins-data/local-inference/profiles.json` and merge underneath per-request `params` when selected via `profile` or marked `setDefault: true` for a generator. Use each option's `value` for model parameters and LoRA names. LoRA entries take the form `{"name":"...","strength":0.8}`. H3 also accepts `mode` set to `fold` or `branch`.

### H3 Ref2VA

H3 Studio needs Tela, FFmpeg, FFprobe and matching weights. Image and video mentions use the original reference order and separate per-type counters. Explicit `<Picture` or `<Video` tags disable substitution. Auto audio uses the CLI default. On selects generation and off disables audio. H3 can snap requested frame counts to its supported grid. Live PNG previews appear under `previews/` and completed video is saved as `h3_output.mp4`.

A dry run calls `ref2va --dry-run --json` without loading weights. The v1 host imports a media path on every successful generation. Since validation creates no media, a passed check emits a `validated` progress event followed by a JSON-RPC error carrying “Dry run passed”, the resolved checkpoint and validation report. Turn off `dryRun` to render.

### SD.cpp

Select a checkpoint from `checkpoints/`, `diffusion_models/` or `unet/`. GGUF and split diffusion weights use `--diffusion-model`. Other checkpoints use `-m`. Optional components come from `vae/`, `clip/`, `text_encoders/` and `loras/`. Encoder filenames determine the T5, LLM or CLIP-L flag. Nested LoRA tags retain the path relative to `loras/` without the extension.

Supply one image for img2img and optionally a mask with the matching `maskForId` for inpainting. Without an image the plugin uses text-to-image. The default 1024 × 1024 pair lets `imageSize` set the long edge and `aspectRatio` set the short edge rounded to 64 pixels. Changing either dimension uses the specified pair. Seed -1 picks a nonnegative seed before launch so the recipe can replay it. Output is `sd_output.png`.
