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
