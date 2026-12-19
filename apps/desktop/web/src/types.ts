// Mirrors IPC_CONTRACT.md (v0.1) exactly. All JSON fields are camelCase.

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
  filePath: string;
  mimeType: string;
  mediaKind: MediaKind;
  width: number;
  height: number;
  x: number;
  y: number;
  w: number;
  h: number;
  parentIds: string[];
  maskForId?: string;
  label?: string;
  recipe?: ArtifactRecipe;
  createdAt: string;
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
  spaceDir: string;
  scratchDir: string;
  assetsDir: string;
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
  spacesRoot: string;
  codexPath: string;
  codexModel: string;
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
  geminiApiKey?: string;
  openaiApiKey?: string;
}

export interface SelectionSnapshot {
  artifactIds: string[];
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
