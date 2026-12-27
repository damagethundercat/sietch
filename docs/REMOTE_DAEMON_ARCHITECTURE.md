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

## 5. Subsequent Phases Summary

### Phase 2: `sietch-protocol` (Noise E2EE + Multiplexing) + Direct Remote & Multi-Host UI
- `Noise_NK_25519_ChaChaPoly_SHA256` handshake + multiplexed RPC/event/media/panel streams.
- Persistent X25519 daemon keypair (`daemon-keypair.json`, `0600`), 5-minute single-use pairing offers (`sietchd pair`), revocable `authorized_clients.json`.
- `HostRegistry` + local caching loopback proxy in `apps/desktop/src-tauri` for remote media & plugin panels.
- Frontend Paseo-style Host-grouped sidebar (`(hostId, spaceDir)`), remote upload/download bridges, pairing dialog.

### Phase 3: `crates/sietch-relay` (Untrusted Blind Relay) + External Access
- Stateless Rust/Axum WS relay with Ed25519/X25519 challenge-response `serverId` registration, Dockerfile + deployment templates.
- Outbound relay connector in `sietch-daemon`, automatic Direct <-> Relay fallback, Settings UI for pairing & paired device management.

### Phase 4: OS Background Services & Remote Media Polish
- Windows auto-start/tray & macOS LaunchAgent (`sietchd service install/uninstall/status`).
- Remote thumbnail LRU disk cache, resumable large uploads, sleep/wake auto-reconnect, cross-host artifact copy.
