# Plugin Tile SDK v2

## Register a tile

Place `sietch-plugin.json` in the plugin root. A UI-only plugin can render directly in the iframe.

```json
{
  "protocolVersion": 1, "id": "sketch", "name": "Sketch", "version": "0.1.0",
  "backend": { "type": "ui-only" },
  "panels": [{ "id": "preview", "title": "Preview", "entry": "ui/index.html" }]
}
```

For native processing, ship the executable alongside the UI.

```json
{
  "protocolVersion": 1, "id": "render", "name": "Render", "version": "0.1.0",
  "backend": {
    "type": "stdio-jsonrpc",
    "command": { "windows": "bin/render.exe", "default": "bin/render" }
  },
  "panels": [{ "id": "preview", "title": "Preview", "entry": "ui/index.html" }]
}
```

Exchange one JSON-RPC 2.0 message per line and log to stderr. Answer `plugin.describe` with generators, actions and health. Omit `panels` to keep the manifest list. See [IPC contract](../IPC_CONTRACT.md#stdio-plugin-protocol-sietch-pluginjson--json-rpc-20-ndjson) for backend methods.

## Connect from ui/index.html

```html
<link rel="stylesheet" href="/plugin-sdk/v2/sietch-panel.css">
<script src="/plugin-sdk/v2/sietch-panel.js"></script>
<canvas id="preview"></canvas>
<button id="capture" disabled>Capture</button>
<script>
  const panel = SietchPanel.connect();
  const canvas = document.querySelector("#preview");
  const capture = document.querySelector("#capture");
  panel.onContext(ctx => {
    capture.disabled = !ctx.urls?.commitUrl;
  });
  capture.onclick = () => canvas.toBlob(async blob => {
    if (!blob) return panel.toast("Capture failed", "error");
    try {
      const artifact = await panel.commit(blob, { stage: "final", label: "Preview" });
      panel.focusArtifact(artifact.id);
    } catch (error) {
      panel.toast(error.message, "error");
    }
  }, "image/png");
</script>
```

Connect once per frame. The SDK pins the parent origin, applies theme variables and forwards dock shortcuts. Wait for context before calling helpers. Each subscription returns an unsubscribe function. Read current state with `getContext()`. Pass `{ timeoutMs: 60000 }` to override the five-minute default. A timeout leaves backend jobs running. Track `onProgress(event => ...)` and use `cancel(event.jobId)` when needed. Show errors with `error.toasted` inline to avoid duplicate notifications.

## Document to live preview to capture

1. Use `docList()` and `docRead(path)` under the current Space's `docs/<pluginId>/`. Save text with `docWrite(path, content, previous?.revision)`. On conflict, reread and reconcile edits. Keep preferences in `storageGet(key)` and `storageSet(key, value)`.
2. Render the returned document. Handle `onDocChanged(doc => ...)` for the active path and `onOpenDoc(({ path }) => ...)` to reopen an artifact's source. Read selected media from `ctx.selection[].mediaUrl`. Pause animation when hidden and throttle GPU work while `gpuBusy` is true in context or `onLifecycle(({ visible, gpuBusy }) => ...)`.
3. Capture the rendered frame. Include `docPath`, `docRevision`, `uniforms` and relevant `parentIds` in commit metadata for reproducibility. Use a typed PNG, JPEG, WebP, MP4 or WebM Blob up to 64 MiB. The SDK supplies Space, plugin and panel IDs.

## Agent feedback

After each render or compile, send `panel.diagnostics({ docPath, ok, errors, fps, uniforms })`. Agents can edit the document through the authenticated bridge, read `GET /panels/{pluginId}/{panelId}/diagnostics` and request a frame via `POST /panels/{pluginId}/{panelId}/snapshot`. Answer within three seconds to avoid a cached frame. Capture a fresh PNG even if the animation is paused.

```js
panel.onSnapshotRequest(({ requestId }) => {
  canvas.toBlob(blob => {
    if (blob) panel.snapshot(blob, { requestId }).catch(console.error);
  }, "image/png");
});
```

Include `docPath` and `revision` when known. Snapshots go to Space scratch. Use `commit` for Canvas artifacts. Keep nonce URLs in memory and never embed agent credentials in the tile.

## Mixdog conventions

Use sheet and base surfaces, muted labels, 0.5px hairlines and neutral keyboard focus outlines. Reserve accent blue for selection. The stylesheet provides buttons, `.badge` and custom range controls. Label controls and keep the preview usable at the default 340 x 240 minimum.

## Theme sync and agent-declared controls

Load both SDK assets and call `SietchPanel.connect()`. Each context updates the document root's `data-theme` and replaces the previous host `cssVars`. These include `--color-*`, background, text and border aliases, `--font-sans`, `--font-mono`, radius tokens, `--bg-panel-glass` and `--is-light`. Only `light` uses light surfaces. Both glass themes use light text on dark surfaces. Use `.sietch-viewer-root` on the body, with optional `.sietch-empty-hint`, `.sietch-floating-bar` and `.sietch-icon-btn` helpers.

**Viewer first. Render zero controls unless declared by the agent or document.** Mount into an empty child of the viewer. Missing or empty declarations clear and hide that child. Never infer controls from every uniform.

```json
{
  "controls": [
    { "id": "gain", "label": "Gain", "type": "range", "min": 0, "max": 2, "step": 0.05, "default": 1, "unit": "×", "group": "Tone" },
    { "id": "invert", "label": "Invert", "type": "toggle", "default": false },
    { "id": "mode", "label": "Mode", "type": "select", "options": ["Normal", { "value": "add", "label": "Add" }] },
    { "id": "tint", "label": "Tint", "type": "color", "default": "#5bb0ff" },
    { "id": "center", "label": "Center", "type": "xy", "default": [0.5, 0.5] },
    { "id": "shuffle", "label": "Shuffle", "type": "action" }
  ]
}
```

`SietchPanel.controls` and `panel.controls` expose the same API. `normalize(input)` accepts the wrapper above or its array. Each spec needs a unique string ID and a supported type. Label defaults to ID. Group is optional. Numeric bounds default to 0–1 with step 0.01. Range starts at the minimum and XY at the midpoint, with Y increasing downward. Other defaults are false, the first option and white. Actions have no value.

```glsl
// @uniform float uGlow = 0.4 [0, 2] "글로우" step=0.05 unit="×" group="Tone"
// @uniform bool uInvert = false "반전"
// @uniform vec2 uCenter = 0.5,0.5 [0, 1] "중심"
// @uniform vec3 uTint = #5bb0ff "색조"
```

Use one annotation per line. A vec3 also accepts comma-separated RGB components in 0–1, returned as hex.

```js
const { controls } = panel;
const tray = controls.mount(document.querySelector("#controls"), {
  specs: controls.parseShaderPragmas(source), // or the JSON document
  values: savedValues, title: "Controls", collapsed: false,
  onChange(id, value, spec) { preview.set(id, value); },
  onAction(id, spec) { preview.run(id); },
  onReset(values) { preview.apply(values); }
});
preview.apply(tray.getValues());
```

`update(specs, values?)` rebuilds from defaults and overrides. `setValues(patch)` silently updates known values. `setCollapsed(flag)` changes visibility and `destroy()` clears the mount. Double-clicking a range label resets that value through `onChange`. Reset restores all defaults and fires only `onReset`. Persistence belongs to the tile.
