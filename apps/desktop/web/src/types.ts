// IPC_CONTRACT.md v0.2

export type MediaKind = "image" | "video" | "mask";

export type ArtifactStage = "draft" | "final";

export type AgentProvider = "codex" | "antigravity";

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

export type AppTheme = "dark" | "light" | "glass-anime" | "liquid-glass";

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
  windowMinutes?: number;
  resetsAt?: string;
}

export interface ProviderUsage {
  provider: AgentProvider;
  status: "available" | "unavailable" | "error";
  plan?: string;
  updatedAt?: string;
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
  agyPath: string;
  agyModel: string;
  agyReasoningEffort: string;
  agyAccessMode: AgentAccessMode;
  agyModels: CodexModelOption[];
  agyAvailable: boolean;
  agyVersion: string | null;
}

export interface SettingsUpdate {
  spacesRoot?: string;
  codexPath?: string;
  codexModel?: string;
  codexReasoningEffort?: string;
  codexAccessMode?: AgentAccessMode;
  agyPath?: string;
  agyModel?: string;
  agyReasoningEffort?: string;
  agyAccessMode?: AgentAccessMode;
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

export interface AgentOptions {
  provider?: AgentProvider;
  model?: string;
  reasoningEffort?: string;
  accessMode?: AgentAccessMode;
}

export interface PanelWindowArgs {
  x?: number;
  y?: number;
  panelId: string;
  title: string;
  spaceDir: string;
  width?: number;
  height?: number;
}

export type ImageModelId = "gemini-nano-banana-3" | "gpt-image-2.6-flare" | "gpt-image-2.6-sunburst";
export type ImageSize = "1K" | "2K" | "4K";

export interface MoveSpec {
  id: string;
  x: number;
  y: number;
  w?: number;
  h?: number;
}

export interface ImportBytesArgs {
  spaceDir: string;
  filename: string;
  mimeType: string;
  bytesBase64: string;
  x?: number;
  y?: number;
  mediaKind?: MediaKind;
  parentIds?: string[];
  maskForId?: string;
  label?: string;
}

export interface GenerateImageArgs {
  spaceDir: string;
  modelId: ImageModelId;
  prompt: string;
  aspectRatio?: string;
  imageSize?: ImageSize;
  parentIds?: string[];
  targetX?: number;
  targetY?: number;
}

export interface UpsertNoteArgs {
  spaceDir: string;
  id?: string;
  text: string;
  x: number;
  y: number;
  w?: number;
  h?: number;
}

export const IMAGE_MODELS: { id: ImageModelId; label: string; provider: "gemini" | "openai" }[] = [
  { id: "gemini-nano-banana-3", label: "Nano Banana 3", provider: "gemini" },
  { id: "gpt-image-2.6-flare", label: "GPT Image 2.6 Flare", provider: "openai" },
  { id: "gpt-image-2.6-sunburst", label: "GPT Image 2.6 Sunburst", provider: "openai" },
];

export const ASPECT_RATIOS = ["auto", "1:1", "4:3", "3:4", "16:9", "9:16", "3:2", "2:3", "21:9"] as const;
