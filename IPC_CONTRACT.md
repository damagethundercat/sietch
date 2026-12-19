# Sietch Desktop IPC Contract (v0.1)

Exact contract between `apps/desktop/src-tauri` (Rust) and `apps/desktop/web` (TypeScript).
All JSON field names use `camelCase`.

## Core Data Types

```ts
export type MediaKind = "image" | "video" | "mask";

export interface ArtifactRecipe {
  model?: string;
  provider?: string;
  prompt?: string;
  aspectRatio?: string;
  imageSize?: string;
  command?: string;
  createdBy: "user" | "agent";
}

export interface CanvasArtifact {
  id: string;
  filename: string;
  filePath: string;          // Absolute path on disk (for Tauri convertFileSrc & agent)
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
  codexPath: string;         // Default "" (auto-detect `codex` on PATH)
  codexModel: string;        // Default "" (use Codex default OAuth model)
  geminiApiKeyConfigured: boolean;
  geminiApiKeyHint: string | null;
  openaiApiKeyConfigured: boolean;
  openaiApiKeyHint: string | null;
  codexAvailable: boolean;
  codexVersion: string | null;
}

export interface SettingsUpdate {
  spacesRoot?: string;
  codexPath?: string;
  codexModel?: string;
  geminiApiKey?: string;     // Empty string "" clears key; undefined leaves unchanged
  openaiApiKey?: string;
}

export interface SelectionSnapshot {
  artifactIds: string[];     // Ordered selection (1, 2, 3...)
  noteIds: string[];
}

export type AgentEvent =
  | { kind: "started"; runId: string; threadId?: string }
  | { kind: "thread"; runId: string; threadId: string }
  | { kind: "thinking"; runId: string; text: string }
  | { kind: "command_start"; runId: string; id: string; command: string }
  | { kind: "command_end"; runId: string; id: string; command: string; exitCode?: number; output?: string }
  | { kind: "message_delta"; runId: string; text: string }
  | { kind: "message_done"; runId: string; text: string }
  | { kind: "artifact_committed"; runId: string; artifact: CanvasArtifact }
  | { kind: "finished"; runId: string; threadId?: string }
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
15. **`sync_selection`** `({ spaceDir: string, selection: SelectionSnapshot })` -> `void`
16. **`generate_image`** `({ spaceDir: string, modelId: "gemini-nano-banana-3" | "gpt-image-2.6-flare" | "gpt-image-2.6-sunburst", prompt: string, aspectRatio?: string, imageSize?: "1K" | "2K" | "4K", parentIds?: string[], targetX?: number, targetY?: number })` -> `CanvasArtifact`
17. **`run_agent`** `({ spaceDir: string, prompt: string, threadId?: string, selection: SelectionSnapshot })` -> `{ runId: string }`
18. **`cancel_agent`** `({ runId: string })` -> `void`

## Tauri Events (`listen`)

- **`sietch:board-changed`**: payload `SpaceBoard` (emitted whenever board mutates via UI OR via the agent's local HTTP bridge `/commit`, `/note`, `/generate`!)
- **`sietch:agent-event`**: payload `AgentEvent` (streamed live during `run_agent`)

## Local HTTP Bridge (for Agent / Codex shell tools)

Started automatically on `127.0.0.1:0` (ephemeral port) inside `sietch-core` with a random per-launch Bearer token (`Authorization: Bearer <token>`).
Passed into Codex via environment variables:
- `SIETCH_API_URL` (e.g. `http://127.0.0.1:54321`)
- `SIETCH_API_TOKEN`
- `SIETCH_SPACE_DIR`
- `SIETCH_SCRATCH_DIR`

Endpoints:
- `GET /context` -> `{ boardTitle, spaceDir, scratchDir, selectedArtifacts, selectedNotes, allArtifacts, allNotes }` (local paths, zero base64)
- `POST /commit` -> `{ path, parentIds?, mediaKind?, maskForId?, label?, prompt?, model?, command? }` -> copies file into `<space>/assets/`, places beside parent(s), updates `board.json`, triggers board-changed callback, returns `CanvasArtifact`
- `POST /note` -> `{ text, x?, y? }` -> creates note on board, triggers board-changed callback, returns `CanvasNote`
- `POST /generate` -> `{ modelId?, prompt, aspectRatio?, imageSize?, parentIds? }` -> calls configured cloud image API, commits directly to `assets/` beside parent(s), triggers board-changed callback, returns `CanvasArtifact`
