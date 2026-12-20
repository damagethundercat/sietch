# Sietch Desktop IPC Contract (v0.2)

Exact contract between `apps/desktop/src-tauri` (Rust) and `apps/desktop/web` (TypeScript).
All JSON field names use `camelCase`.

## Core Data Types

```ts
export type MediaKind = "image" | "video" | "mask";

export type ArtifactStage = "draft" | "final";

export type AgentProvider = "codex" | "antigravity"; // Defaults to Codex when omitted
export type AgentAccessMode = "default" | "plan" | "accept-edits" | "auto" | "full-access";

export interface CodexModelOption {
  slug: string;
  displayName: string;
  defaultReasoningEffort: string;
  reasoningEfforts: string[]; // e.g. ["low", "medium", "high", "xhigh", "max"]
}

export interface WorkspaceFileEntry {
  name: string;
  relativePath: string;   // relative to scratchDir or assetsDir
  filePath: string;       // absolute path on disk
  scope: "scratch" | "assets";
  mimeType: string;
  isMedia: boolean;       // true for supported image/video files
  sizeBytes: number;
  modifiedAt: string;     // ISO-8601
}

export interface ArtifactRecipe {
  model?: string;
  provider?: string;
  method?: string;
  summary?: string;
  prompt?: string;
  aspectRatio?: string;
  imageSize?: string;
  command?: string;
  runId?: string;
  stage?: ArtifactStage;
  createdBy: "user" | "agent";
}

export interface RunLogCommand {
  id: string;
  command: string;
  exitCode?: number;
  output?: string;
}

export interface RunLogUsage {
  inputTokens: number;
  cachedInputTokens: number;
  outputTokens: number;
  reasoningOutputTokens?: number;
  totalTokens: number;
}

export interface UsageWindow {
  id: string;
  label: string;
  usedPct: number;
  remainingPct: number;
  windowMinutes?: number;    // e.g. 300 (5h), 10080 (weekly)
  resetsAt?: string;         // ISO-8601
}

export interface ProviderUsage {
  provider: AgentProvider;
  status: "available" | "unavailable" | "error";
  plan?: string;
  updatedAt?: string;        // ISO-8601
  windows: UsageWindow[];
  note?: string;
}

export interface UsageSnapshot {
  codex: ProviderUsage;
  antigravity: ProviderUsage;
}

export interface RunLogEntry {
  runId: string;
  spaceDir: string;
  provider: AgentProvider;
  model?: string;
  reasoningEffort?: string;
  accessMode?: AgentAccessMode;
  threadId?: string;
  prompt: string;
  selectedArtifactIds: string[];
  selectedNoteIds: string[];
  status: "running" | "done" | "error" | "cancelled";
  startedAt: string;
  finishedAt?: string;
  thinking: string[];
  commands: RunLogCommand[];
  committedArtifactIds: string[];
  responseText: string;
  usage?: RunLogUsage;
  error?: string;
}

export interface CanvasArtifact {
  id: string;
  filename: string;
  filePath: string;          // Absolute path on disk (for Tauri convertFileSrc & agent)
  thumbPath?: string;        // Optional lightweight canvas thumbnail (<spaceDir>/thumbs/<id>.*)
  mimeType: string;
  mediaKind: MediaKind;
  width: number;             // Natural width if known, else card default
  height: number;
  x: number;
  y: number;
  w: number;                 // Canvas card width (default 280)
  h: number;                 // Canvas card height (clamped 140..480)
  parentIds: string[];       // Ordered lineage / reference IDs
  maskForId?: string;        // When mediaKind === "mask", which artifact it masks
  label?: string;
  recipe?: ArtifactRecipe;
  createdAt: string;         // ISO-8601
}

export interface CanvasNote {
  id: string;
  text: string;
  x: number;
  y: number;
  w: number;
  h: number;
  createdAt: string;
}

export interface SpaceBoard {
  id: string;
  title: string;
  spaceDir: string;          // Absolute path to space folder
  scratchDir: string;        // <spaceDir>/scratch
  assetsDir: string;         // <spaceDir>/assets
  seq: number;
  artifacts: CanvasArtifact[];
  notes: CanvasNote[];
}

export interface SpaceSummary {
  id: string;
  title: string;
  spaceDir: string;
  artifactCount: number;
  updatedAt: string;
}

export interface AppSettings {
  spacesRoot: string;        // Default: D:\Projects\Spaces (win) or ~/Projects/Spaces (mac/linux)
  agyPath: string;           // Empty resolves PATH, then %LOCALAPPDATA%/agy/bin on Windows
  agyModel: string;          // Base slug from agy models
  agyReasoningEffort: string; // Default "medium", empty for models without thought levels
  agyAccessMode: AgentAccessMode; // Default "auto"
  agyModels: CodexModelOption[]; // Grouped by base slug, empty efforts hide the picker
  agyAvailable: boolean;     // CLI probe only, does not indicate login
  agyVersion: string | null;
  codexPath: string;         // Default "" (auto-detect `codex` on PATH)
  codexModel: string;        // Default "" (use Codex config default or first discovered model)
  codexReasoningEffort: string; // Default "medium" (or "" for Codex default)
  codexAccessMode: AgentAccessMode; // Default "auto"
  codexModels: CodexModelOption[];  // Discovered from $CODEX_HOME/models_cache.json (visibility === "list") with fallback
  geminiApiKeyConfigured: boolean;
  geminiApiKeyHint: string | null;
  openaiApiKeyConfigured: boolean;
  openaiApiKeyHint: string | null;
  codexAvailable: boolean;
  codexVersion: string | null;
}

export interface SettingsUpdate {
  spacesRoot?: string;
  agyPath?: string;
  agyModel?: string;
  agyReasoningEffort?: string;
  agyAccessMode?: AgentAccessMode;
  codexPath?: string;
  codexModel?: string;
  codexReasoningEffort?: string;
  codexAccessMode?: AgentAccessMode;
  geminiApiKey?: string;     // Empty string "" clears key; undefined leaves unchanged
  openaiApiKey?: string;
}

export interface SelectionSnapshot {
  artifactIds: string[];     // Ordered selection (1, 2, 3...)
  noteIds: string[];
}

export interface SelectionChangedEvent {
  spaceDir: string;
  selection: SelectionSnapshot;
}

export interface PanelWindowEvent {
  panelId: string;           // e.g. "canvas" | "agent"
  windowLabel: string;       // e.g. "panel-canvas"
  open: boolean;
}

export interface SpaceChangedEvent {
  spaceDir: string;
}

export interface FocusArtifactEvent {
  spaceDir: string;
  artifactId: string;
}

export type AgentEvent =
  | { kind: "started"; runId: string; threadId?: string }
  | { kind: "thread"; runId: string; threadId: string }
  | { kind: "thinking"; runId: string; text: string }
  | { kind: "command_start"; runId: string; id: string; command: string }
  | { kind: "command_end"; runId: string; id: string; command: string; exitCode?: number; output?: string }
  | { kind: "message_delta"; runId: string; text: string }
  | { kind: "message_done"; runId: string; text: string }
  | {
      kind: "artifact_pending";
      runId: string;
      pendingId: string;
      spaceDir: string;
      parentIds: string[];
      label: string;
      method?: string;
      stage?: ArtifactStage;
    }
  | { kind: "artifact_pending_done"; runId: string; pendingId: string; artifactId?: string }
  | { kind: "artifact_committed"; runId: string; artifact: CanvasArtifact; pendingId?: string }
  | { kind: "finished"; runId: string; threadId?: string; usage?: RunLogUsage }
  | { kind: "error"; runId: string; message: string };
```

## Tauri Commands (`invoke`)

1. **`get_settings`** `()` -> `AppSettings`
2. **`update_settings`** `({ update: SettingsUpdate })` -> `AppSettings`
3. **`list_spaces`** `()` -> `SpaceSummary[]`
4. **`create_space`** `({ title: string, customDir?: string })` -> `SpaceBoard`
5. **`open_space`** `({ spaceDir: string })` -> `SpaceBoard`
6. **`rename_space`** `({ spaceDir: string, title: string })` -> `SpaceBoard`
7. **`get_board`** `({ spaceDir: string })` -> `SpaceBoard`
8. **`import_files`** `({ spaceDir: string, paths: string[], x?: number, y?: number })` -> `CanvasArtifact[]`
9. **`import_bytes`** `({ spaceDir: string, filename: string, mimeType: string, bytesBase64: string, x?: number, y?: number, mediaKind?: MediaKind, parentIds?: string[], maskForId?: string, label?: string })` -> `CanvasArtifact`
10. **`move_artifacts`** `({ spaceDir: string, moves: { id: string; x: number; y: number; w?: number; h?: number }[] })` -> `SpaceBoard`
11. **`delete_artifacts`** `({ spaceDir: string, ids: string[] })` -> `SpaceBoard`
12. **`upsert_note`** `({ spaceDir: string, id?: string, text: string, x: number, y: number, w?: number, h?: number })` -> `CanvasNote`
13. **`move_notes`** `({ spaceDir: string, moves: { id: string; x: number; y: number; w?: number; h?: number }[] })` -> `SpaceBoard`
14. **`delete_notes`** `({ spaceDir: string, ids: string[] })` -> `SpaceBoard`
15. **`sync_selection`** `({ spaceDir: string, selection: SelectionSnapshot })` -> `void` (also emits `sietch:selection-changed` to all windows)
16. **`get_selection`** `({ spaceDir: string })` -> `SelectionSnapshot`
17. **`list_workspace_files`** `({ spaceDir: string })` -> `WorkspaceFileEntry[]`
18. **`generate_image`** `({ spaceDir: string, modelId: "gemini-nano-banana-3" | "gpt-image-2.6-flare" | "gpt-image-2.6-sunburst", prompt: string, aspectRatio?: string, imageSize?: "1K" | "2K" | "4K", parentIds?: string[], targetX?: number, targetY?: number })` -> `CanvasArtifact`
19. **`run_agent`** `({ spaceDir: string, prompt: string, threadId?: string, selection: SelectionSnapshot, provider?: AgentProvider, model?: string, reasoningEffort?: string, accessMode?: AgentAccessMode })` -> `{ runId: string }`
    - Keep thread IDs scoped to their provider. Antigravity uses ACP over stdio and opens a new session if resume fails. Auto approves one-time requests, Full Access additionally bypasses CLI permission checks.
20. **`cancel_agent`** `({ runId: string })` -> `void`
21. **`open_panel_window`** `({ panelId: string, title: string, spaceDir: string, width?: number, height?: number })` -> `{ windowLabel: string }`
22. **`close_panel_window`** `({ panelId: string })` -> `void`
23. **`broadcast_active_space`** `({ spaceDir: string })` -> `void`
24. **`broadcast_focus_artifact`** `({ spaceDir: string, artifactId: string })` -> `void`
25. **`list_run_logs`** `({ spaceDir: string })` -> `RunLogEntry[]` (newest first, up to 50)
26. **`get_run_log`** `({ spaceDir: string, runId: string })` -> `RunLogEntry`
27. **`get_sessions`** `({ spaceDir: string })` -> `unknown | null` (persisted `<spaceDir>/sessions.json` chat sessions)
28. **`save_sessions`** `({ spaceDir: string, data: unknown })` -> `void` (atomic write to `<spaceDir>/sessions.json`)
29. **`get_provider_usage`** `()` -> `UsageSnapshot` (reads Codex rollout rate limits and official `agy usage --json`)
30. **`repair_thumbnail`** `({ spaceDir: string, artifactId: string })` -> `string | null` (removes corrupt cached thumb and regenerates from `assets/` original)

## Tauri Events (`listen`)

- **`sietch:board-changed`**: payload `SpaceBoard` (broadcast to all windows on any UI or HTTP bridge mutation)
- **`sietch:selection-changed`**: payload `SelectionChangedEvent` (broadcast to all windows on `sync_selection`)
- **`sietch:agent-event`**: payload `AgentEvent` (streamed live to all windows during `run_agent`)
- **`sietch:panel-window`**: payload `PanelWindowEvent` (emitted when a popped-out panel window opens or closes/destroys)
- **`sietch:space-changed`**: payload `SpaceChangedEvent` (emitted on `broadcast_active_space`)
- **`sietch:focus-artifact`**: payload `FocusArtifactEvent` (emitted on `broadcast_focus_artifact`)

## Pop-out Window URL Convention

Popped-out native windows created via `open_panel_window` load:
`index.html?popout=<panelId>&space=<urlEncodedSpaceDir>`
with window label `panel-<sanitizedPanelId>`, `shadow: true`, `backgroundColor: "#18181b"`, and platform chrome (`decorations: false` on Windows/Linux; `decorations: true` + `titleBarStyle: "Overlay"` + `hiddenTitle: true` on macOS).
Capabilities in `apps/desktop/src-tauri/capabilities/default.json` cover `["main", "panel-*"]`.

## Local HTTP Bridge (for Agent / Codex shell tools)

Endpoints on `127.0.0.1:0` with `Authorization: Bearer $SIETCH_API_TOKEN`:
- `GET /context`
- `POST /pending` (`{ spaceDir?, runId?, label, method?, parentIds?, stage? }`) -> `{ pendingId }` (emits `artifact_pending`)
- `POST /commit` (`{ spaceDir?, runId?, path, parentIds?, label?, pendingId?, method?, summary?, stage?, prompt?, model?, command? }`) -> `CanvasArtifact` (emits `artifact_committed` + `artifact_pending_done` if `pendingId` given)
- `POST /note` (`{ spaceDir?, runId?, text, x?, y? }`) -> `CanvasNote`
- `POST /generate` (`{ spaceDir?, runId?, modelId?, prompt, aspectRatio?, imageSize?, parentIds?, targetX?, targetY?, stage?, summary? }`) -> `CanvasArtifact` (auto-emits `artifact_pending` at start and `artifact_pending_done` + `artifact_committed` on finish)
