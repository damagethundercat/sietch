# ComfyUI Headless

Build with `cargo build --release` in this directory and install the directory through Sietch. Keep the manifest, ui/ directory and release executable together. The host requires the Protocol v1 backend spelling `stdio-jsonrpc`. Remove the registration to detach the plugin. Saved recipes remain in `~/.sietch/plugins-data/comfyui-headless/recipes.json`.

## Server

The default server is `http://127.0.0.1:8188`. Use a trusted HTTP server and trusted workflows only. Prompts and references travel over HTTP and WS without TLS. Use a dedicated instance since cancellation and unloading can affect other clients.

`plugin.describe` and `doctor` only probe. Generation and `inspect_nodes` can start a local server unless `autoStart` is false. Managed startup accepts only 127.0.0.1 or localhost. Set `comfyDir` and `pythonPath` to pin a trusted installation. They take precedence over `COMFYUI_DIR` and `COMFYUI_PYTHON`, then bounded directory discovery and Python lookup. Extra arguments use shell-style quoting without running a shell.

ComfyUI sends no live previews by default. Managed startup adds `--preview-method auto` unless `extraArgs` sets a method. For a server started elsewhere without that flag, each prompt requests `auto` through `extra_data.preview_method`, which older ComfyUI versions ignore. A method chosen at server startup always wins, including `none`. `doctor` and `comfyui_url` report which case applies and whether the server is external.

Sietch schedules generation and inspection in `gpu-vram` with a 300-second idle timeout. When idle, unload requests model and memory release through `/free` and stops any server started by this plugin. External servers stay running.

The `doctor` action returns `modelsDir` for the configured or detected ComfyUI installation, or `null` if its `models/` directory is missing. Keep reusable checkpoints in `checkpoints/`, diffusion models in `diffusion_models/`, text encoders in `text_encoders/`, VAEs in `vae/` and LoRAs in `loras/` under `modelsDir`. ComfyUI can load these files directly in workflows through `POST /generate`. Reserve Space `scratch/` for temporary work.

## Recipes

1. Call `import_workflow` with `{"path":"…"}`. Copy the returned API graph into `workflow`. A UI export returns active nodes, widgets and links for conversion. Use `inspect_nodes` with optional `query` and `limit` to check input names.
2. Call `save_recipe` with a recipe object or with `{"recipe":…,"setDefault":true}`. The nested recipe may also be JSON text. The first recipe becomes the default. Use `list_recipes` to review or `delete_recipe` with `name` to remove. Saving and deleting recipes signal the host to refresh cached options.
3. Generate with `comfyui-headless:workflow` and a recipe name. The request prompt, seed and uploaded references populate matching bindings. Other parameters override recipe defaults. A negative seed randomizes. Use `params.seed` for seed and `params.overrides` for custom keys, as an object or JSON string.

For a first run, use `create_starter_recipe` with optional `checkpoint` and `name`. It saves a core txt2img graph under a unique name. `comfyui_url` reports the endpoint and ownership. Pass `ensureRunning: true` to request background startup.

- `import_workflow` accepts a JSON or PNG path, JSON `content`, or `base64Png` and optional `filename` (16 MiB decoded limit). PNG metadata must use uncompressed `tEXt` or `iTXt`. For UI-only exports, run once in ComfyUI and call `import_last_run` to inspect the latest non-Sietch graph among 20 entries. Both API imports suggest bindings and a LoRA hook.
- `inspect_nodes` accepts `exact` or `names` for detailed schemas. Combo previews show up to 60 options. A `query` matches class names, display names, categories and descriptions, ignoring case. `validate_recipe` checks graph links, bindings, controls and available models. With a live server it also reports missing required inputs and INT or FLOAT values outside the node's `min` and `max`, including bound defaults. Set `checkServer: false` for local checks only.
- `get_recipe` reads a recipe by name. `update_recipe_defaults` merges a defaults object by name. Overwriting via `save_recipe` retains one snapshot in `recipes.json.bak`. Changes emit `recipes_changed`. `set_active_recipe` takes `spaceDir` and `recipe`. Generation uses an explicit recipe first, then the closest matching Space, then the global default.
- Optional fields include free-form `family`, `sizes` as width/height pairs and SDK v2 `exposedControls` with IDs matching binding keys. `list_recipes` reports capabilities and socket nodes. `list_node_options` accepts a recipe name and falls back to local models and standard samplers. Use `model_preview` with a relative model name and optional kind (`checkpoint` or `unet`), or `list_upscalers` for upscale model names.
- `promptStyle` is `tags` or `natural`. Studio offers Danbooru autocomplete and a tag count only for `tags`. When it is omitted, null or blank, the style follows `promptGuide`: wording such as "natural language", "sentence" or "자연어" selects `natural`, anything else `tags`. `list_recipes` and `get_recipe` report the style in use as `promptStyle` and add `explicitPromptStyle` when the recipe sets one. In `get_recipe` both sit beside `recipe`.
- `promptGuide` tells agents how to write prompts for the recipe. Pass plain text or `{"summary":"…","content":"…"}` with optional `id` and `revision`. Plain text is saved as `content`, with its first non-empty line (up to 120 characters) as `summary`. `summary` is the short hint and `content` holds the full guide. `id` defaults to the recipe name and `revision` to a content hash.
- Generation accepts `upscaleMode` values `workflow` (default), `off` and `model`. Legacy `upscaleEnabled: false` selects off when mode is omitted. Model mode replaces the output upscale chain with `upscaleModel`. Optional `upscaleTargetScale` (alias `upscaleScale`) is the desired final multiplier in (0.1, 8]. The Lanczos correction divides it by the model factor inferred from 2x, 3x, 4x or 8x in the filename (default 4x). Omit the target for native model output. For custom nodes, set `outputHook` to e.g. `{"node":"9","input":"images","upscaleNode":"8","preUpscale":["7",0]}`. The last two fields are optional.

Example recipe fragment (supply the complete API graph including an output node):

```json
{
  "name": "Study",
  "mediaKind": "image",
  "workflow": {},
  "bindings": {
    "prompt": {"node":"6","input":"text"},
    "seed": {"node":"9","input":"seed"},
    "strength": {"node":"9","input":"denoise"}
  },
  "defaults": {"strength":0.65}
}
```

Other keys include `negativePrompt`, `width`, `height`, `batchCount` (1–8), `image`, `mask` and `video`. Repeated references use suffixes starting at 2. Set `mediaKind` to `video` for video recipes. Use a fresh output directory per job. WebSocket previews appear under `previews/` while a job runs. The host removes that folder after import. History polling works without a socket. The first download is returned in `path` and subsequent downloads in `extraPaths`.

Run `cargo test` for isolated store and loopback HTTP/WS tests. They require no installed server or GPU.

## Prompt rewriting

`rewrite_prompt` rewrites or translates a draft with a local [Ollama](https://ollama.com) model. The style and guide come from `promptStyle` and `promptGuide` in the request, then from the saved `recipe`, then default to `natural`. Up to four base64 `images` can be attached for vision models. It returns `prompt`, `originalPrompt`, `model`, `mode` and `usedVision`.

- `ollamaUrl` accepts plain HTTP servers. The build has no TLS.
- `promptLlmModel` must already be installed (`ollama pull <model>`). It is empty by default, which uses the first installed model that is not an embedding model. Requests fail with an install hint when there is none.
- `promptLlmMode` `gpu-unload` asks ComfyUI to release its models first and unloads the Ollama model right after the answer. `cpu-only` leaves ComfyUI loaded and runs Ollama without GPU layers. Requests can override both with `mode` and `model`.

`prompt_llm_status` reports whether Ollama is reachable, which `model` applies, whether it is installed and whether it supports vision. It never loads a model and never fails when Ollama is offline.

In the Studio, Rewrite (`변환`) rewrites the prompt and Original (`원본`) restores the draft. Auto (`자동`) rewrites a changed prompt before each generation. Use images (`이미지 참고`) also sends up to two selected canvas images and is off by default.

## Studio and LoRAs

The Local Studio panel (`studio`) uses the host for all actions and generation. It lists saved recipes and, when the `local-inference` plugin is enabled, that plugin's `sd-cpp` profiles in the same picker. Profiles run through `local-inference:sd-cpp` and keep their own drafts, models, LoRAs and samplers. Saving defaults updates the profile and leaves the settings Studio does not show untouched. Canvas images are sent to a profile only if it sets `referenceMode`.

Select a recipe, edit its prompt, and press Ctrl+Enter or Cmd+Enter to generate. Only inputs with matching recipe bindings receive dimensions, batch count, negative prompt or canvas references.

Use `list_loras` with an optional case-insensitive `query` and `limit` (50 by default, up to 200). Pass the returned relative `name` unchanged in each `params.loras` entry, together with a numeric `strength` from −5 to 5 and optional boolean `enabled`. Omit the array to inherit `defaults.loras`. An explicit empty array disables injection. Embedded adapters remain part of the graph.

LoRA listings report one canonical `baseModel` per family, so `MOSS Image Base` is `MOSS` and `H3` is `MiniMax H3`. Missing or generic metadata (`Unknown`, `Other`) falls back to the top-level folder. Filters accept the old names too, and the values saved on disk stay unchanged. The `baseModels` of `list_loras` cover the selected `folder` only.

For ambiguous graphs, set `loraHook` on the recipe to an object with a `model` output and optional `clip` output. Each output is a pair of node ID string and zero-based slot number. Omitting `clip` on an explicit hook selects model-only injection. The plugin redirects every consumer of those outputs through the stack in array order.
