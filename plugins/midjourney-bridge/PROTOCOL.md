# Midjourney Bridge Protocol (v2 — Minimal Pure-Prompt + Floating Pill)

Shared contract between:
1. **Sietch Core (`crates/sietch-core`)**: Generic `plugin.commit` stdio JSON-RPC notification allowing any `stdio-jsonrpc` plugin to commit staged media file(s) directly to the active Sietch Space canvas (no panel tile required, no blocking `plugin.generate` required).
2. **Rust plugin (`plugins/midjourney-bridge/`)**: Headless `stdio-jsonrpc` plugin (no panel UI, no blocking generator, pure prompt queue only) + local `127.0.0.1:<port>` HTTP/SSE bridge.
3. **Chrome Extension (`extensions/sietch-midjourney-chrome/`)**: Manifest V3 extension with compact toolbar `popup` (setup only) + ultra-slim in-page floating pill/mini-bar on `midjourney.com/*`. All bridge HTTP/SSE traffic runs in `background.js` (service worker, `chrome-extension://` origin) and is relayed to `content.js` and `popup.js`.

---

## 1. Sietch Core Generic `plugin.commit` Notification

Any `stdio-jsonrpc` plugin may emit a JSON-RPC 2.0 notification on stdout:

```json
{
  "jsonrpc": "2.0",
  "method": "plugin.commit",
  "params": {
    "paths": ["C:/Users/.../staging/mj-0.png", "C:/Users/.../staging/mj-1.png"],
    "spaceDir": "",
    "label": "Midjourney",
    "prompt": "sunlit brutalist concrete atrium...",
    "method": "midjourney-web-bridge",
    "model": "midjourney-v9",
    "stage": "draft",
    "metadata": {
      "mjJobId": "optional-uuid",
      "mjPageUrl": "https://www.midjourney.com/jobs/...",
      "mjImageUrls": ["https://cdn.midjourney.com/..."]
    },
    "removeSource": true
  }
}
```
- Accepts either `paths: string[]` or single `path: string`.
- `spaceDir`: optional. When empty/omitted, host commits to `store.active()` (the currently open Space in Sietch).
- Host imports files sequentially into the target Space via `store.commit(...)` (placing multiple files horizontally side-by-side in a batch with `batchIndex` / `batchCount` metadata, `createdBy: "user"`, `pluginId: <plugin_id>`), which persists `board.json`, generates thumbnails, and emits `sietch:board-changed` immediately.
- When `removeSource == true`, host removes each source file after successful import.
- Errors are logged to the plugin's log buffer and stderr without crashing the plugin or host.

---

## 2. Local Bridge Server (`127.0.0.1:<port>`)

- Default port: `47621` (configurable in `settingsSchema`: `bridgePort`, `1024..=65535`).
- Binds strictly to `127.0.0.1:<port>`.
- **Pairing token**:
  - Uses `pairingToken` plugin setting if non-empty; otherwise auto-generates/persists a 32-char lowercase hex token at `~/.sietch/midjourney-bridge-token`.
  - Displayed in `plugin.describe` `doctor` detail so users can view/copy it directly from Sietch Settings → Plugins (no panel tile needed).
- **Auth & CORS on `/api/*`**:
  - If `Origin` header is present, MUST be `chrome-extension://<id>` (reject web origins with `403`).
  - Every non-`OPTIONS` request MUST present matching token in `X-Sietch-Bridge-Token` header or `?token=` query param (`401` otherwise).
  - Note: Chrome `content.js` runs in `https://www.midjourney.com` origin, so ALL `/api/*` requests MUST be performed by `background.js` (service worker).

---

## 3. Data Schemas (`camelCase`)

### `PromptItem`
```json
{
  "id": "mj-1234",
  "createdAt": "2026-12-25T14:20:00Z",
  "prompt": "sunlit brutalist concrete atrium with lone traveler in linen coat, soft overcast light",
  "label": "선택적 라벨",
  "status": "queued",
  "references": [
    {
      "index": 0,
      "filename": "ref-0.png",
      "mimeType": "image/png",
      "url": "/api/prompts/mj-1234/references/0"
    }
  ]
}
```
- **Pure prompt only**: No `--ar`, `--v`, `--s`, `--c`, `--w`, `--raw`, `--no`, `--sref`, `--oref`, `--p` parameters. Backend strips any accidental Midjourney `--flag` tokens so only clean visual prompt text reaches Midjourney web.
- `status`: `"queued"` | `"filled"`

### `BridgeStateSnapshot`
```json
{
  "version": "0.2.0",
  "port": 47621,
  "bridgeUrl": "http://127.0.0.1:47621",
  "extensionConnected": true,
  "prompts": [],
  "queuedCount": 2
}
```

---

## 4. HTTP / SSE Endpoints (`http://127.0.0.1:<port>/api/...`)

1. `GET /api/health`
   - Returns `{ ok: true, plugin: "midjourney-bridge", version: "0.2.0", port, extensionConnected, queuedCount }`
2. `GET /api/state`
   - Returns `BridgeStateSnapshot`
3. `GET /api/events?token=<token>`
   - SSE stream (`event: state` on connect and state change; `event: ping` every 15s).
4. `GET /api/prompts/{id}/references/{index}`
   - Streams raw image bytes for optional attached reference image(s).
5. `POST /api/prompts/{id}/filled`
   - Marks a prompt as `"filled"` (still visible until dismissed or cleared) and broadcasts state. Returns `{ ok: true }`.
6. `DELETE /api/prompts/{id}`
   - Removes a prompt from the queue and broadcasts state. Returns `{ ok: true }`.
7. `POST /api/commit` (JSON body, max 64 MiB)
   - Commits 1..=8 user-selected Midjourney images directly into the active Sietch Space canvas via `plugin.commit`!
   - Body:
     ```json
     {
       "images": [
         {
           "dataBase64": "...",
           "mimeType": "image/png",
           "filename": "mj-1.png",
           "mjJobId": "",
           "mjImageUrl": "",
           "mjPageUrl": "",
           "imageIndex": 0,
           "actualPrompt": ""
         }
       ],
       "promptId": "optional-prompt-id",
       "prompt": "optional fallback prompt",
       "label": "optional label"
     }
     ```
   - Backend decodes images, writes temporary files to `~/.sietch/midjourney-bridge-staging/`, emits `plugin.commit` notification to Sietch host (using the prompt's `spaceDir` if `promptId` matched, otherwise omitting `spaceDir` so Sietch commits into the currently active Space), and returns `{ ok: true, count }`.

---

## 5. Sietch Plugin Manifest & Actions (`plugins/midjourney-bridge`)

- **No `panels`**, **No `generators`** (non-blocking only; no agent waiting, no pending canvas card).
- `capabilities`: `["action"]`
- `idleTimeoutSecs`: `0` (stays resident so Chrome stays connected)
- `settingsSchema`:
  - `bridgePort` (`number`, default `47621`, min `1024`, max `65535`)
  - `pairingToken` (`text`, optional, placeholder `"비워두면 자동 생성 (환경 진단에서 확인)"`)
- **Actions**:
  1. `send_prompt`:
     - Description explicitly instructs agents: send pure Midjourney v9 visual prompt(s) without trailing `--` flags (`--ar`, `--v`, `--sref`, `--p`, etc. — user controls those directly in Midjourney web). Non-blocking; returns immediately.
     - Params:
       - `prompt` (`text`, optional if `prompts` provided): single pure prompt
       - `prompts` (`text`, optional): JSON array of strings (or newline-separated prompts) to send multiple prompts in one call
       - `label` (`text`, optional): short Korean/English label
       - `referencePaths` (`text`, optional): JSON array of local image file paths (or single path) if canvas reference images should accompany the prompt
     - Returns `{ ok: true, count, ids, prompts, extensionConnected, queuedCount }`.
  2. `clear_queue`:
     - Clears all queued prompts (or removes one by `id`).
     - Returns `{ ok: true, remaining }`.
