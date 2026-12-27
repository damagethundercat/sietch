# Sietch Remote Daemon & Multi-Host Architecture (#8)

Paseo-inspired cross-platform (Windows + macOS) client-daemon architecture for Sietch, enabling a MacBook (on LAN or outside via an untrusted E2EE relay) to transparently operate Spaces, agents, terminals, plugin panels, and GPU engines (ComfyUI / local-inference / Blender / Motion Timeline) running on a Windows GPU host.

## 1. Design Principles

1. **Daemon owns the Space & Compute; Desktop is a Multi-Host Client.**
   - Closing the Desktop GUI must not kill running agents, GPU generations, or remote connections.
   - Local and remote hosts share the exact same RPC, EventBus, and media contract.
2. **Untrusted Blind Relay + End-to-End Encryption (E2EE).**
   - Inspired by Paseo (`Noise_NK_25519_ChaChaPoly_SHA256`), the daemon dials outbound to `sietch-relay` over WSS (no port forwarding or firewall rules needed on Windows).
   - The relay forwards opaque encrypted bytes only and cannot decrypt prompts, canvases, media, or plugin data.
   - Smart connection preference: Direct (LAN / Tailscale) when reachable, automatic fallback to E2EE Relay when outside.
3. **Zero Token Leakage to Webview DOM / Plugin Iframes.**
   - `sietch-desktop` runs a local loopback proxy in Rust (`src-tauri`) that holds remote host credentials/Noise sessions and serves authenticated media (with Range + LRU disk cache) and plugin panel UIs to the WebView.
4. **100% Rust Single Workspace.**
   - Core, daemon, protocol, relay, and desktop adapter live in the same Cargo workspace with shared types.
5. **Incremental Vertical Slices.**
   - Every phase ships clean, tested, cross-platform Windows + macOS code with zero regression to existing local workflows.

---

## 2. Target Workspace Topology

```
crates/
  sietch-core/       # Pure Rust engine: Store, Backend, Agents, Plugins, Panels, TerminalManager,
                     # HostRuntime (RPC dispatcher + broadcast EventBus), DaemonClient
  sietch-bridge/     # Native CLI helper for agents (runs on the host alongside agents)
  sietch-daemon/     # Standalone cross-platform daemon binary (`sietchd`) [Phase 1]
  sietch-protocol/   # Wire framing, Noise_NK E2EE, multiplexed streams, PairingOffer [Phase 2]
  sietch-relay/      # Stateless untrusted Rust/Axum WS byte-router [Phase 3]
apps/
  desktop/
    src-tauri/       # Thin Tauri v2 client shell: local daemon spawn/attach, HostRegistry,
                     # local caching loopback proxy, OS-local window/dialog/clipboard commands
    web/             # React 19 UI: Host-grouped sidebar, (hostId, spaceDir) routing,
                     # pairing & remote daemon settings
```

---

## 3. Command & Event Boundary

### 3.1 Host-Side Operations (Dispatched via `HostRuntime`)
Executed on the Host that owns the Space (local `sietchd` or remote Windows `sietchd`):
- **Host Info**: `get_host_info`
- **Settings / Accounts / Profiles / Harness / Auth / Usage**:
  `get_settings`, `update_settings`, `preview_agent_harness`,
  `add_provider_account`, `update_provider_account`, `remove_provider_account`,
  `get_accounts_auth`, `get_accounts_usage`, `login_account_oauth`, `logout_account_oauth`,
  `get_provider_auth`, `get_provider_usage`, `login_provider_oauth`, `logout_provider_oauth`,
  `upsert_agent_profile`, `delete_agent_profile`
- **Spaces / Board / Canvas / Storage / Sessions / Workspaces**:
  `list_spaces`, `create_space`, `open_space`, `rename_space`, `set_space_local_only`,
  `get_board`, `import_files`, `import_bytes`, `save_pasted_image`,
  `move_artifacts`, `delete_artifacts`, `update_artifact_label`, `update_artifact_annotation`, `repair_thumbnail`,
  `upsert_note`, `move_notes`, `delete_notes`,
  `upsert_section`, `move_sections`, `delete_sections`,
  `sync_selection`, `get_selection`, `list_workspace_files`,
  `get_space_storage_summary`, `cleanup_space_caches`, `compress_space_assets`, `delete_scratch_paths`,
  `list_active_runs`, `list_run_logs`, `get_run_log`, `get_sessions`, `save_sessions`, `generate_session_title`,
  `get_workspaces`, `save_workspaces`
- **Agents & Generation**:
  `run_agent`, `steer_agent`, `cancel_agent`, `compact_agent_thread`, `generate_image`
- **Plugins, Panels, Docs, Marketplace**:
  `list_plugins`, `install_plugin`, `remove_plugin`, `set_plugin_enabled`, `reload_plugin`,
  `diagnose_plugin`, `update_plugin_config`, `get_plugin_logs`, `run_plugin_action`, `cancel_plugin_job`,
  `list_marketplace_plugins`, `install_marketplace_plugin`, `uninstall_marketplace_plugin`,
  `get_plugin_panel_url`, `get_plugin_panel_session`, `get_plugin_widget_url`,
  `get_panel_storage`, `set_panel_storage`,
  `list_plugin_docs`, `read_plugin_doc`, `write_plugin_doc`, `watch_space_docs`, `report_panel_diagnostics`
- **Skills**:
  `list_skills`, `read_skill`, `save_skill`, `delete_skill`, `copy_skill`, `set_skill_enabled`,
  `import_skills_local`, `import_skills_github`, `list_external_skill_sources`, `list_space_skills`
- **Terminal PTY**:
  `spawn_terminal`, `write_terminal`, `resize_terminal`, `close_terminal`

### 3.2 Host-Originated Real-Time Events (`HostEvent` over WS)
Broadcast by `HostRuntime` and forwarded by the client to Tauri windows:
- `sietch:board-changed`
- `sietch:selection-changed`
- `sietch:agent-event`
- `sietch:daemon-resync` (refresh board and plugins after lag or reconnect)
- `sietch:plugins-changed`
- `sietch:plugin-progress`
- `sietch:plugin-doc-changed`
- `sietch:gpu-busy`
- `sietch:panel-snapshot-request`
- `sietch:open-panel-request`
- `sietch:terminal-data`
- `sietch:terminal-exit`
- `sietch:marketplace-progress`

### 3.3 Client-Local OS Operations (Stay in `apps/desktop/src-tauri`)
Always execute on the user's client machine:
- Multi-window management & cross-window broadcasts:
  `open_panel_window`, `close_panel_window`, `broadcast_active_space`, `broadcast_focus_artifact`
- Local OS shell & UX:
  `open_external_url`, `notify_completion`, native file/folder picker dialogs
- Hybrid Local/Remote bridged commands (local OS directly in Phase 1; bridged via remote media cache/upload in Phase 2):
  - `import_files` (Phase 2 remote: read local client files & upload bytes to remote host)
  - `open_artifact_external`, `copy_artifact_file_to_clipboard` (Phase 2 remote: fetch to local cache, then open/copy)
  - `open_space_folder`, `open_space_skills_folder`, `open_skills_folder`, `reveal_artifact_in_folder` (local host only)

---

## 4. Phase 1 Specification: Standalone `sietch-daemon` & Local Desktop Attach

### 4.1 Persistent Daemon Identity & Runtime Discovery
Stored under Sietch settings home (`~/.sietch/`, or `--home <dir>`):
- **`daemon-identity.json`** (persistent, atomic write):
  ```json
  {
    "serverId": "uuid-v4",
    "createdAt": "2026-12-27T14:30:00Z"
  }
  ```
- **`daemon.json`** (ephemeral runtime discovery file, atomic write, `0600` on Unix, removed on clean shutdown):
  ```json
  {
    "serverId": "uuid-v4",
    "pid": 12345,
    "url": "http://127.0.0.1:4789",
    "token": "<high-entropy-secret>",
    "bridgeUrl": "http://127.0.0.1:<ephemeral>",
    "version": "0.1.0",
    "platform": "windows",
    "hostname": "MY-WORKSTATION",
    "startedAt": "2026-12-27T14:30:00Z"
  }
  ```
- **Single-instance guard**: Before starting, `sietchd` checks `daemon.json` and probes `GET /api/health`. If a live daemon already owns that home directory, `sietchd` exits cleanly with a descriptive message rather than clobbering it.

### 4.2 Local Control HTTP + WebSocket API (`sietchd`)
Binds to `127.0.0.1:4789` by default (falls back to `127.0.0.1:0` if 4789 is taken unless `--port` was explicitly specified).
All endpoints except `GET /api/health` require `Authorization: Bearer <token>`:
- `GET /api/health` -> `{ ok: true, serverId, version, platform, hostname }`
- `GET /api/info` -> `DaemonInfo` (`serverId`, `pid`, `url`, `bridgeUrl`, `version`, `platform`, `hostname`, `startedAt`)
- `POST /api/rpc/{method}` -> body: JSON params object (loopback limit 256 MiB, including base64 imports), response: `{ ok: true, result: <value> }` (200) or `{ ok: false, error: <string> }` (200/4xx)
- `GET /api/events` -> WebSocket upgrade (auth via `Authorization: Bearer <token>` header) streaming JSON `HostEvent` messages (`{ "event": "sietch:...", "payload": ... }`) with periodic ping/pong keepalive.
- `GET /api/media/{artifactId}?space=<spaceDir>&thumb=<0|1>` -> streams artifact asset or cached thumbnail with HTTP `Range` (`206 Partial Content`), `Accept-Ranges: bytes`, `ETag`, and `Content-Type` (strictly validates canonical path under `<spaceDir>/assets/` or `<spaceDir>/thumbs/`).
- `POST /api/shutdown` -> graceful shutdown (`TerminalManager::close_all()`, `Backend::shutdown()`, `PluginManager::stop_all()`, removes `daemon.json`).

### 4.3 `sietchd` CLI Commands
- `sietchd` / `sietchd run [--host 127.0.0.1] [--port <port>] [--home <dir>]`
- `sietchd status [--json] [--home <dir>]`
- `sietchd stop [--home <dir>]`

### 4.4 Desktop (`apps/desktop/src-tauri`) Lifecycle
1. On startup, Desktop checks `daemon.json` + probes `/api/health` + `/api/info` with the stored token.
2. Attach to a compatible daemon. If the version or binary stamp differs, verify that no runs are active before stopping it and starting the installed binary.
3. Otherwise -> locate `sietchd(.exe)` next to the desktop executable (or Cargo `target/{debug,release}` in dev), spawn it detached (Windows: `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP`; Unix: `process_group(0)`), and wait up to 10s for readiness.
4. If `sietchd` binary is absent (e.g., partial dev build), log a warning and fall back to an in-process `HostRuntime` so development never breaks.
5. Subscribe to `/api/events` over WebSocket (with exponential-backoff auto-reconnect) and emit received events to all Tauri windows.
6. On Desktop exit: disconnect WS and leave `sietchd` running in the background (opt-in `SIETCH_STOP_DAEMON_ON_EXIT=1` stops a spawned daemon on exit).
7. Expose read-only Tauri command `get_daemon_status` (`{ mode: "daemon" | "embedded", serverId, hostname, platform, version, pid?, url? }`) for diagnostics and UI indicators.

### 4.5 Packaging (Windows + macOS)
- Windows release build: `cargo build --release -p sietch-desktop -p sietch-bridge -p sietch-daemon`
- macOS bundle (`scripts/build-macos-app.sh`): builds and copies `sietchd` into `Sietch.app/Contents/MacOS/sietchd` alongside `sietch-desktop` and `sietch-bridge`.

---

## 5. Phase 2 Specification: E2EE Protocol (`sietch-protocol`), Pairing, Local Proxy & Multi-Host Direct

### 5.1 New Crate: `crates/sietch-protocol`
Pure Rust wire protocol shared by `sietch-daemon` and `apps/desktop/src-tauri` (and reused by `sietch-relay` in Phase 3):
- **Cryptography (`Noise_IK_25519_ChaChaPoly_SHA256` via `snow`)**:
  - Daemon persists a static X25519 keypair in `<home>/daemon-keypair.json` (`0600` on Unix).
  - Client persists a static X25519 keypair in `<home>/client-keypair.json` (`0600` on Unix).
  - **1-RTT Mutual Authentication Handshake**:
    - Message 1 (`client -> daemon`, Noise_IK `-> e, es, s, ss`): encrypts client's static public key + JSON `ClientHello { clientName, platform, version, pairingToken? }` to the daemon's static public key (known from the pairing offer).
    - Daemon verifies `client_static_pubkey`:
      - If present in `<home>/authorized-clients.json` -> authenticated.
      - Else if `pairingToken` matches an unexpired single-use pairing token -> registers client in `authorized-clients.json`, consumes token, authenticated.
      - Else -> closes connection with auth rejection.
    - Message 2 (`daemon -> client`, Noise_IK `<- e, ee, se`): encrypts JSON `ServerHello { serverId, hostname, platform, version, buildId, clientId }`.
- **Multiplexed Encrypted Framing (over WebSocket Binary messages)**:
  - Each Noise transport ciphertext is bounded to `<= 65535` bytes; payloads larger than `48 KiB` are transparently split into chunk frames and reassembled on the receiver.
  - Multiplexed frame types:
    - `RpcRequest { id: u64, method: String, params: Value }` (chunked automatically for large payloads like `import_bytes`, up to 256 MiB)
    - `RpcResponse { id: u64, ok: bool, result?: Value, error?: String }`
    - `Event { event: HostEvent }` (daemon -> client push)
    - `HttpOpen { streamId: u32, method: String, target: String, headers: Vec<(String, String)> }` (tunneled HTTP for `/api/file`, `/api/media`, and `/bridge/...`)
    - `HttpResponseHead { streamId: u32, status: u16, headers: Vec<(String, String)> }`
    - `HttpBody { streamId: u32, data: Vec<u8>, eof: bool }` (bidirectional chunked streaming)
    - `StreamCancel { streamId: u32 }`
    - `Ping` / `Pong`
- **Pairing Offer URI (`sietch://pair#offer=<base64url-json>`)**:
  ```json
  {
    "v": 1,
    "serverId": "<uuid>",
    "name": "MY-WINDOWS-GPU",
    "platform": "windows",
    "daemonPubKey": "<base64url-32B>",
    "directUrls": ["ws://192.168.1.42:4790/ws/remote"],
    "relayUrl": null,
    "pairingToken": "<one-time-secret>",
    "expiresAt": "2026-12-27T15:10:00Z"
  }
  ```

### 5.2 Daemon Remote Listener & Space File/Bridge Tunneling (`crates/sietch-daemon`)
- Local loopback control listener (`127.0.0.1:4789`) remains strictly loopback-only and unchanged.
- Optional **Remote E2EE Listener** configured in `<home>/remote.json` (`{ enabled: false, port: 4790, relayUrl: null }` by default):
  - Can be toggled live without restarting `sietchd` via `set_remote_access` RPC or CLI `sietchd remote enable|disable|status`.
  - Binds `0.0.0.0:<port>` and serves **ONLY** `GET /ws/remote` (Noise_IK E2EE) and minimal `GET /health` (`{ ok, serverId, version, platform }`).
- CLI additions:
  - `sietchd remote status|enable|disable [--port 4790] [--home <dir>]`
  - `sietchd pair [--ttl 300] [--home <dir>]`
- Safe Space file & bridge tunneling inside authenticated Noise sessions (`HttpOpen`):
  - `/api/file?space=<spaceDir>&path=<filePath>`: strictly validated by `Store::space_file_path` (regular non-symlink file inside `<spaceDir>/{assets,thumbs,scratch}`, no linked dirs/traversal), supports HTTP `Range` (`206 Partial Content`), `ETag`, `If-None-Match` (`304`).
  - `/api/media/{artifactId}?space=<spaceDir>&thumb=<0|1>`: same Range/ETag semantics.
  - `/bridge/{*rest}`: forwards to the daemon's local `Backend` loopback URL (for remote plugin UI, `/plugin-media/...`, `/plugin-commit/...`, `/plugin-snapshot/...`).
- Host RPCs added to `HostRuntime` / daemon control layer:
  - `get_remote_daemon_status()` -> `RemoteDaemonStatus`
  - `set_remote_access({ enabled: bool, port?: u16, relayUrl?: Option<String> })` -> `RemoteDaemonStatus`
  - `create_pairing_offer({ ttlSecs?: u64 })` -> `PairingOfferResponse`
  - `revoke_paired_client({ clientId: String })` -> `RemoteDaemonStatus` (immediately disconnects active sessions of that client)

### 5.3 Desktop `HostRegistry` & Local Caching Loopback Proxy (`apps/desktop/src-tauri`)
- **`HostRegistry`** persists paired remote hosts in `<home>/hosts.json` (`0600` on Unix) and client keypair in `<home>/client-keypair.json` (`0600` on Unix):
  - Always includes `"local"` (local `sietchd` or embedded fallback).
  - Maintains persistent Noise_IK connections to each paired remote host with exponential-backoff reconnect, ping/pong liveness, `gpuBusy` tracking, and `sietch:hosts-changed` broadcasts.
- **Unified Host Routing**:
  - Every `host_commands!` Tauri command inspects optional `_hostId?: string` in the JSON body (default `"local"`), strips `_hostId`, and routes to the target host!
  - All host events are emitted on `sietch:host-event` (`{ hostId, event, payload }`) AND legacy local events continue working seamlessly via `api.ts` active-host filtering.
- **Local Loopback Proxy (`127.0.0.1:<ephemeral>`, nonce-scoped `/proxy/<nonce>/...`)**:
  - `GET /plugin-sdk/v2/sietch-panel.js` & `.css`: served directly from embedded `sietch-core` SDK assets so remote plugin panel iframes load `/plugin-sdk/v2/...` same-origin.
  - `GET /proxy/{nonce}/hosts/{hostId}/file?space=...&path=...`: tunnels `/api/file` over Noise_IK with HTTP `Range` + `ETag` + lightweight disk cache for thumbnails under `<home>/remote-cache/<hostId>/`.
  - `ANY /proxy/{nonce}/hosts/{hostId}/bridge/{*rest}`: tunnels plugin panel UI, `/plugin-media/...`, `/plugin-commit/...`, `/plugin-snapshot/...` over Noise_IK.
  - `get_plugin_panel_url`, `get_plugin_panel_session`, `get_plugin_widget_url`: for remote hosts, transparently rewrite the remote loopback bridge URLs to `http://127.0.0.1:<proxyPort>/proxy/<nonce>/hosts/<hostId>/bridge/...`.
- **Remote-Aware Hybrid Client Commands**:
  - `import_files`: when `_hostId !== "local"`, reads local client files and imports bytes to the target remote host.
  - `open_artifact_external` & `copy_artifact_file_to_clipboard`: when `_hostId !== "local"`, fetches the artifact to `<home>/remote-cache/<hostId>/` first, then opens/copies on the client OS.
  - `open_space_folder`, `reveal_artifact_in_folder`, `open_space_skills_folder`, `open_skills_folder`: when `_hostId !== "local"`, returns a clear localized error.

### 5.4 Frontend Multi-Host UX (`apps/desktop/web`)
- `api.ts` tracks `activeHostId` (initialized from `?host=` in popout windows, else `"local"`), caches `get_proxy_info()`, attaches `_hostId` to all host commands, filters `sietch:host-event` by `activeHostId`, and resolves `mediaSrc(filePath)` via the local proxy when `activeHostId !== "local"` (while `localMediaSrc(filePath)` keeps local wallpapers working).
- Paseo-style Host-Grouped Sidebar (`SpaceSidebar.tsx`): shows local host + paired remote hosts with online/connecting/offline status dots, `Direct`/`Relay` badge, `GPU` busy indicator, per-host Spaces list (`list_host_spaces`), per-host `+ 새 스페이스`, reconnect/rename/remove actions, and `+ 원격 호스트 연결` pairing modal.
- Settings → `원격 접속` tab (`RemoteSettings.tsx`): toggle remote access, set port, generate 5-minute pairing offer URI with copy & countdown, view and revoke paired clients.

---

## 6. Subsequent Phases Summary

### Phase 3: `crates/sietch-relay` (Untrusted Blind Relay) + External Access
- Stateless Rust/Axum WS relay with Ed25519/X25519 challenge-response `serverId` registration, Dockerfile + deployment templates.
- Outbound relay connector in `sietch-daemon`, automatic Direct <-> Relay fallback, relay URL configuration in Settings UI.

### Phase 4: OS Background Services & Remote Media Polish
- Windows auto-start/tray & macOS LaunchAgent (`sietchd service install/uninstall/status`).
- Remote thumbnail LRU disk cache eviction, resumable large uploads, sleep/wake auto-reconnect, cross-host artifact copy.
