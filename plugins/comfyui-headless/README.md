# ComfyUI 헤드리스

Build with `cargo build --release` in this directory and install the directory through Sietch. Keep the manifest, ui/ directory and release executable together. The host requires the Protocol v1 backend spelling `stdio-jsonrpc`. Remove the registration to detach the plugin. Saved recipes remain in `~/.sietch/plugins-data/comfyui-headless/recipes.json`.

## Server

The default server is `http://127.0.0.1:8188`. Use a trusted HTTP server and trusted workflows only. Prompts and references travel over HTTP and WS without TLS. Use a dedicated instance since cancellation and unloading can affect other clients.

`plugin.describe` and `doctor` only probe. Generation and `inspect_nodes` can start a local server unless `autoStart` is false. Managed startup accepts only 127.0.0.1 or localhost. Set `comfyDir` and `pythonPath` to pin a trusted installation. They take precedence over `COMFYUI_DIR` and `COMFYUI_PYTHON`, then bounded directory discovery and Python lookup. Extra arguments use shell-style quoting without running a shell.

Sietch schedules generation and inspection in `gpu-vram` with a 300-second idle timeout. When idle, unload requests model and memory release through `/free` and stops any server started by this plugin. External servers stay running.

## Recipes

1. Call `import_workflow` with `{"path":"…"}`. Copy the returned API graph into `workflow`. A UI export returns active nodes, widgets and links for conversion. Use `inspect_nodes` with optional `query` and `limit` to check input names.
2. Call `save_recipe` with a recipe object or with `{"recipe":…,"setDefault":true}`. The nested recipe may also be JSON text. The first recipe becomes the default. Use `list_recipes` to review or `delete_recipe` with `name` to remove. Saving and deleting recipes signal the host to refresh cached options.
3. Generate with `comfyui-headless:workflow` and a recipe name. The request prompt, seed and uploaded references populate matching bindings. Other parameters override recipe defaults. A negative seed randomizes. Use `params.seed` for seed and `params.overrides` for custom keys, as an object or JSON string.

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

Other keys include `negativePrompt`, `width`, `height`, `batchCount` (1–8), `image`, `mask` and `video`. Repeated references use suffixes starting at 2. Set `mediaKind` to `video` for video recipes. Use a fresh output directory per job. WebSocket previews appear under `previews/`. History polling works without a socket. The first download is returned in `path` and subsequent downloads in `extraPaths`.

Run `cargo test` for isolated store and loopback HTTP/WS tests. They require no installed server or GPU.

## Studio and LoRAs

The Studio panel uses the host for all actions and generation. Select a recipe, edit its prompt, and press Ctrl+Enter or Cmd+Enter to generate. Only inputs with matching recipe bindings receive dimensions, batch count, negative prompt or canvas references.

Use `list_loras` with an optional case-insensitive `query` and `limit` (50 by default, up to 200). Pass the returned relative `name` unchanged in each `params.loras` entry, together with a numeric `strength` from −5 to 5 and optional boolean `enabled`. Omit the array to inherit `defaults.loras`. An explicit empty array disables injection. Embedded adapters remain part of the graph.

For ambiguous graphs, set `loraHook` on the recipe to an object with a `model` output and optional `clip` output. Each output is a pair of node ID string and zero-based slot number. Omitting `clip` on an explicit hook selects model-only injection. The plugin redirects every consumer of those outputs through the stack in array order.
