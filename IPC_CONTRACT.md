# Sietch Desktop IPC Contract (v0.7)

Exact contract between `apps/desktop/src-tauri` (Rust) and `apps/desktop/web` (TypeScript).
All JSON field names use `camelCase`.

## Core Data Types

```ts
export type MediaKind = "image" | "video" | "audio" | "mask";

export type ArtifactStage = "draft" | "final";

export type AgentProvider = "codex" | "antigravity" | "claude" | "acp"; // Defaults to Codex when omitted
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
  isMedia: boolean;       // true for supported image/video/audio files
  sizeBytes: number;
  modifiedAt: string;     // ISO-8601
}

export interface RecipeLora {
  name: string;
  strength: number;
  mode?: string;              // e.g. "fold" | "branch"
}

export interface ArtifactRecipe {
  metadata?: Record<string, unknown>;
  jobId?: string;
  model?: string;
  provider?: string;
  pluginId?: string;
  checkpoint?: string;
  loras?: RecipeLora[];
  seed?: number;
  steps?: number;
  cfg?: number;
  params?: Record<string, unknown>;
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

export type PluginFieldKind = "text" | "path" | "folder" | "number" | "boolean" | "select" | "loras";

export interface PromptGuideSpec {
  id: string;
  revision: string;
  summary: string;
  content: string;
}

export interface PluginFieldOption {
  value: string;
  label: string;
  hint?: string;
  guideId?: string;
}

export interface PluginFieldSchema {
  key: string;
  label: string;
  kind: PluginFieldKind;
  description?: string;
  defaultValue?: unknown;
  required?: boolean;
  min?: number;
  max?: number;
  step?: number;
  placeholder?: string;
  options?: PluginFieldOption[];
}

export interface PluginGeneratorSpec {
  cloud?: boolean;
  resourceGroup?: string;
  /** Fully-qualified modelId used in generate_image & POST /generate: "<pluginId>:<generatorId>" */
  modelId: string;
  pluginId: string;
  generatorId: string;
  label: string;
  description?: string;
  mediaKind: MediaKind;
  /** Defaults to true. Disabled generators remain visible in plugin diagnostics only. */
  available?: boolean;
  /** False rejects all references. Otherwise omitted/empty kinds allow image, video and audio, plus mask when supportsMask is true. */
  supportsReferences: boolean;
  acceptedReferenceKinds?: string[];
  /** Total input count including masks. Omitted means no declared limit. */
  maxReferences?: number;
  supportsMask?: boolean;
  promptGuide?: PromptGuideSpec;
  promptGuides?: Record<string, PromptGuideSpec>;
  paramsSchema: PluginFieldSchema[];
}

export interface PluginActionSpec {
  readOnly?: boolean; // default false
  touchesMedia?: boolean; // default true
  resourceGroup?: string;
  id: string;
  label: string;
  description: string;
  paramsSchema?: PluginFieldSchema[];
}

export interface PluginDoctorCheck {
  name: string;
  ok: boolean;
  detail: string;
}

export type PluginStatus = "idle" | "running" | "stopped" | "disabled" | "unsupported" | "error";

export interface PluginPanelSpec {
  id: string;
  pluginId: string;
  panelId: string;
  title: string;
  entry: string;
  minWidth?: number | null;
  minHeight?: number | null;
  peerPlugins?: string[];
}
export type PluginWidgetSlot = "topbar-left" | "topbar-right"
export interface PluginWidgetPopover {
  entry: string
  width?: number
  height?: number
}
export interface PluginWidgetSpec {
  id: string // widget:<pluginId>:<widgetId>
  pluginId: string
  widgetId: string
  title: string
  entry: string
  slot: PluginWidgetSlot
  width?: number
  popover?: PluginWidgetPopover
}
export type PluginActivation = "on-demand" | "eager";
export type PluginCardTarget = "image" | "video" | "audio" | "mask" | "note" | "section" | "any";
export type PluginCardActionMode = "action" | "panel" | "prompt";
export interface PluginCardActionSpec {
  id: string; // card-action:<pluginId>:<actionId>
  pluginId: string;
  actionId: string;
  label: string;
  icon?: string;
  targets: PluginCardTarget[];
  multiSelect: boolean;
  mode: PluginCardActionMode;
  backendAction?: string;
  panelId?: string;
  promptTemplate?: string;
  params?: unknown;
}
export type PluginThemeBase = "dark" | "light";
export interface PluginThemePreview { bg: string; tile: string; rim: string; ink: string }
export interface PluginThemeSpec {
  id: string; // plugin:<pluginId>:<themeId>
  pluginId: string;
  themeId: string;
  label: string;
  hint?: string;
  base: PluginThemeBase;
  tokens: Record<string, string>;
  preview?: PluginThemePreview;
}
export interface PluginCardRendererMatch {
  mediaKinds?: MediaKind[];
  mimeTypes?: string[];
  extensions?: string[];
  recipePluginIds?: string[];
  recipeMethods?: string[];
}
export interface PluginCardRendererSpec {
  id: string;
  pluginId: string;
  rendererId: string;
  title: string;
  entry: string;
  match: PluginCardRendererMatch;
  priority?: number;
  interactive?: boolean;
}
export interface PluginCardRendererSessionInfo {
  rendererUrl: string;
  mediaBaseUrl: string;
}
export type PluginSlashCommandMode = "prompt" | "action" | "panel";
export interface PluginSlashCommandSpec {
  id: string;
  pluginId: string;
  commandId: string;
  name: string;
  label: string;
  description?: string;
  argumentHint?: string;
  icon?: string;
  mode: PluginSlashCommandMode;
  promptTemplate?: string;
  autoSend?: boolean;
  backendAction?: string;
  panelId?: string;
  params?: Record<string, unknown>;
}
export type PluginComposerControlKind = "toggle" | "select" | "action";
export interface PluginComposerControlOption {
  value: string;
  label: string;
  promptPrefix?: string;
}
export interface PluginComposerControlSpec {
  id: string;
  pluginId: string;
  controlId: string;
  label: string;
  tooltip?: string;
  icon?: string;
  kind: PluginComposerControlKind;
  defaultValue?: string;
  defaultEnabled?: boolean;
  promptPrefix?: string;
  options?: PluginComposerControlOption[];
  backendAction?: string;
  panelId?: string;
  params?: Record<string, unknown>;
}
export type PluginHookEvent = "beforeCommit" | "afterGenerate" | "onSelectionChange";
export interface PluginHookSpec {
  id: string;
  pluginId: string;
  hookId: string;
  event: PluginHookEvent;
  action: string;
  mediaKinds?: MediaKind[];
  timeoutMs?: number;
}

export interface PluginInfo {
  cardRenderers?: PluginCardRendererSpec[];
  slashCommands?: PluginSlashCommandSpec[];
  composerControls?: PluginComposerControlSpec[];
  hooks?: PluginHookSpec[];
  activation: PluginActivation;
  cardActions?: PluginCardActionSpec[];
  themes?: PluginThemeSpec[];
  widgets?: PluginWidgetSpec[]
  reloadSeq: number
  panels: PluginPanelSpec[];
  resourceGroup?: string;
  idleTimeoutSecs?: number;
  id: string;
  name: string;
  version: string;
  description?: string;
  path: string;
  enabled: boolean;
  supported: boolean;
  status: PluginStatus;
  error?: string;
  platforms: string[];
  capabilities: string[];
  settingsSchema: PluginFieldSchema[];
  config: Record<string, unknown>;
  generators: PluginGeneratorSpec[];
  actions: PluginActionSpec[];
  doctor: PluginDoctorCheck[];
  healthy: boolean;
}

export interface PluginProgressEvent {
  pluginId: string;
  jobId: string;
  runId?: string;
  pendingId?: string;
  spaceDir: string;
  percent?: number;
  stage?: string;
  message?: string;
  previewPath?: string;
}

export interface PluginDocSnapshot {
  pluginId: string;
  path: string;
  content: string;
  revision: string;
  modifiedAt: string;
}

export interface PluginDocChangedEvent {
  spaceDir: string;
  pluginId: string;
  path: string;
  revision: string;
  content: string;
}

export interface GpuBusyEvent {
  busy: boolean;
  resourceGroup: string;
  ownerPluginId?: string;
}

export interface PanelDiagnosticsReport {
  spaceDir: string;
  pluginId: string;
  panelId: string;
  docPath?: string;
  ok: boolean;
  errors: string[];
  fps?: number;
  uniforms?: Record<string, unknown>;
  updatedAt: string;
}

export interface PanelSnapshotRequestEvent {
  requestId: string;
  spaceDir: string;
  pluginId: string;
  panelId: string;
}

export interface PanelOpenRequestEvent {
  spaceDir: string;
  pluginId: string;
  panelId: string;
  title: string;
  runId?: string;
}

export interface PluginPanelSessionInfo {
  panelUrl: string;
  mediaBaseUrl: string;      // Append "/<artifactId>?space=<urlEncodedSpaceDir>"
  commitUrl: string;         // POST raw binary body + X-Sietch-Meta header
  snapshotUrl: string;       // POST raw PNG body + X-Sietch-Meta header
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
  /** Latest turn prompt/context footprint in tokens (if reported by the provider). */
  contextTokens?: number;
  /** Provider/model context window limit in tokens (if known). */
  contextWindow?: number;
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

export interface ProviderAuthStatus {
  provider: AgentProvider;
  loggedIn: boolean;
  method?: string;           // e.g. "claude.ai" | "chatgpt" | "google" | "api-key"
  account?: string;          // email or account label when reported by CLI
  plan?: string;             // e.g. "pro" | "max" | "team"
  expiresAt?: string;        // ISO-8601 when reported
  detail?: string;           // short status or hint
}

export interface ProviderAuthSnapshot {
  codex: ProviderAuthStatus;
  antigravity: ProviderAuthStatus;
  claude: ProviderAuthStatus;
}

export interface ProviderAccount {
  id: string;                // e.g. "codex-default", "codex-a1b2c3d4"
  provider: AgentProvider;
  label: string;             // User-facing label, e.g. "기본 계정", "계정 2"
  configDir?: string;        // Empty/omitted = CLI default home; set = isolated dir under ~/.sietch/accounts/<id>/
  isDefault?: boolean;
  enabled: boolean;          // Participates in automatic quota failover when true
}

export interface ProviderAccountAuthStatus extends ProviderAuthStatus {
  accountId: string;
  label: string;
}

export interface ProviderAccountUsage extends ProviderUsage {
  accountId: string;
  label: string;
}

export interface AgentProfile {
  acpProviderId?: string;
  notes?: string;            // Worker selection guidance exposed on demand by GET /swarm/profiles
  id: string;
  name: string;
  role?: string;
  provider: AgentProvider;
  model: string;             // "" = provider default
  reasoningEffort: string;
  accessMode: AgentAccessMode;
  fastMode?: boolean;        // Optional Fast Mode toggle (Codex / Claude)
  accountId?: string;        // Empty/omitted = automatic (default account + failover)
  systemPrompt?: string;     // Optional role/style instruction prepended to agent prompt
}

export type AgentErrorKind = "quota" | "auth" | "resume_missing" | "cancelled" | "other";

export interface UsageSnapshot {
  codex: ProviderUsage;
  antigravity: ProviderUsage;
  claude: ProviderUsage;
}

export interface RunLogEntry {
  acpProviderId?: string;
  creatorMode: boolean
  runId: string;
  parentRunId?: string;
  rootRunId?: string;
  title?: string;
  role?: string;
  spaceDir: string;
  provider: AgentProvider;
  accountId?: string;
  profileId?: string;
  model?: string;
  reasoningEffort?: string;
  accessMode?: AgentAccessMode;
  threadId?: string;
  prompt: string;
  selectedArtifactIds: string[];
  selectedNoteIds: string[];
  selectedSectionIds?: string[];
  references?: RunReference[];
  status: "running" | "done" | "error" | "cancelled";
  startedAt: string;
  finishedAt?: string;
  plan?: PlanStep[];
  thinking: string[];
  commands: RunLogCommand[];
  committedArtifactIds: string[];
  responseText: string;
  usage?: RunLogUsage;
  error?: string;
}

export interface RunReference {
  alias: string;             // e.g. "@image1", "@video1", "@audio1", "@mask1", "@note1"
  kind: "image" | "video" | "audio" | "mask" | "note";
  artifactId?: string;
  noteId?: string;
  explicit?: boolean;
}

export interface ScratchEntry {
  name: string;
  relativePath: string;
  isDir: boolean;
  sizeBytes: number;
  fileCount: number;
  modifiedAt: string;
}

export interface CompressibleAsset {
  artifactId: string;
  filename: string;
  mediaKind: "image" | "video";
  sizeBytes: number;
  width: number;
  height: number;
  estimatedSavedBytes: number;
}
export interface CacheCleanupOptions {
  removeDuplicateScratch: boolean;
  pruneOrphanThumbs: boolean;
  clearPluginJobs: boolean;
}
export interface CompressAssetsRequest {
  artifactIds: string[];
  imageMode?: "webp_high" | "webp_lossless";
  videoCrf?: number;
}
export interface CompressAssetsResult {
  processed: number;
  compressed: number;
  skipped: number;
  bytesBefore: number;
  bytesAfter: number;
  savedBytes: number;
  errors: string[];
  summary: SpaceStorageSummary;
}

export interface SpaceStorageSummary {
  thumbsBytes: number;
  thumbsCount: number;
  orphanThumbsBytes: number;
  orphanThumbsCount: number;
  pluginJobsBytes: number;
  pluginJobsCount: number;
  duplicateScratchPaths: string[];
  duplicateScratchBytes: number;
  compressibleAssets: CompressibleAsset[];
  spaceDir: string;
  totalBytes: number;
  assetsBytes: number;
  assetsCount: number;
  scratchBytes: number;
  scratchCount: number;
  runsBytes: number;
  scratchEntries: ScratchEntry[];
}

/** Audio artifacts (MP3, WAV, M4A, Ogg, FLAC) start at 320 x 112 with no poster.
 * @audioN references are numbered from 1 and supplied by path, never as inline images.
 */
export interface CanvasArtifact {
  id: string;
  filename: string;
  filePath: string;          // Absolute path on disk (for Tauri convertFileSrc & agent)
  thumbPath?: string;        // Optional lightweight canvas thumbnail (<spaceDir>/thumbs/<id>.*)
  mimeType: string;
  mediaKind: MediaKind;
  durationSecs?: number;     // Audio duration in seconds, omitted when unknown
  width: number;             // Natural width if known, else card default
  height: number;
  x: number;
  y: number;
  w: number;                 // Canvas card width (default 280)
  h: number;                 // Canvas card height (clamped 140..480)
  parentIds: string[];       // Ordered lineage / reference IDs
  maskForId?: string;        // When mediaKind === "mask", which artifact it masks
  label?: string;            // Agent/import caption (shown on hover and Lightbox)
  annotation?: string;       // Explicit user annotation (shown above top-left of card)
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

export interface CanvasSection {
  id: string;
  title: string;
  x: number;
  y: number;
  w: number;
  h: number;
  color?: string;
  createdAt: string;
}

export interface SpaceBoard {
  localOnly?: boolean;
  id: string;
  title: string;
  spaceDir: string;          // Absolute path to space folder
  scratchDir: string;        // <spaceDir>/scratch
  assetsDir: string;         // <spaceDir>/assets
  seq: number;
  artifacts: CanvasArtifact[];
  notes: CanvasNote[];
  sections?: CanvasSection[];
}

export interface SpaceSummary {
  id: string;
  title: string;
  spaceDir: string;
  artifactCount: number;
  updatedAt: string;
}

// On load and update, all six ContextGuardConfig numeric fields reset to the
// defaults below. Only enabled is configurable. Omitted patch fields are preserved.
export interface ContextGuardConfig {
  enabled: boolean; // true
  idleMinutes: number; // 30
  claudeIdleMinutes: number; // 45
  maxIdleMinutes: number; // 60, exclusive
  minIdleTokens: number; // 150000
  hardCapTokens: number; // 400000
  cooldownMinutes: number; // 10
}

export type DelegationMode = "off" | "available" | "orchestrator";
// isolateCli, includeBridgeGuide, includePlugins and includeSkills always resolve
// to true, including when legacy settings or updates explicitly supply false.
export interface HarnessConfig {
  isolateCli: boolean;
  includeBridgeGuide: boolean;
  includePlugins: boolean;
  includeSkills: boolean;
  delegation: DelegationMode;
  includeSwarm: boolean; // Legacy mirror of delegation !== "off"
  corePromptOverride: string;
  autoAiTitle: boolean;
}

// Fresh settings default to "off". Legacy settings without delegation migrate
// to "available" only with configured profiles and includeSwarm !== false.
// A legacy patch with only includeSwarm selects "available" (true) or "off" (false).
// Explicit delegation wins over includeSwarm.
export interface AcpProviderSpec {
  id: string; // [a-z0-9][a-z0-9_-]{0,47}
  name: string; // 1–60 characters, must contain non-whitespace
  command: string; // Executable name or path
  args: string[]; // Defaults to []
  env: Record<string, string>; // Defaults to {}, rejects PATH and SIETCH_* case-insensitively
  defaultModel?: string;
  homepage?: string;
  builtin: boolean; // Defaults to false, determined by ID after merging
}
export interface AcpProviderStatus {
  spec: AcpProviderSpec;
  available: boolean; // Executable resolved, independent of version support or login
  resolvedPath: string | null;
  version: string | null;
}
export interface AppSettings {
  customAcpProviders: AcpProviderSpec[]; // Up to 32 unique overrides or additions
  acpProviderId: string; // Default "opencode"
  acpModel: string; // Default "", falls back to spec.defaultModel
  acpAccessMode: AgentAccessMode; // Default "auto"
  acpReasoningEffort: string; // Default "medium"
  acpProviders: AcpProviderStatus[];
  acpAvailable: boolean; // Any registered executable available
  harness: HarnessConfig;
  contextGuard: ContextGuardConfig;
  spacesRoot: string;        // Default ~/Documents/Sietch on Windows/macOS when Documents exists, otherwise ~/Sietch/Spaces
  agyPath: string;           // Empty resolves PATH, then %LOCALAPPDATA%/agy/bin on Windows
  agyModel: string;          // Base slug from agy models
  agyReasoningEffort: string; // Default "medium", empty for models without thought levels
  agyAccessMode: AgentAccessMode; // Default "auto"
  agyModels: CodexModelOption[]; // Grouped by base slug, empty efforts hide the picker
  agyAvailable: boolean;     // CLI probe only, does not indicate login
  agyVersion: string | null;
  claudePath: string;        // Empty resolves PATH, then ~/.local/bin/claude(.exe)
  claudeModel: string;       // Default "" (uses first model alias, e.g. "opus")
  claudeReasoningEffort: string; // Default "medium"
  claudeAccessMode: AgentAccessMode; // Default "auto"
  claudeFastMode: boolean;   // Default false (passes --settings '{"fastMode":true/false}')
  claudeModels: CodexModelOption[];  // Curated official Claude CLI aliases (opus/sonnet/haiku)
  claudeAvailable: boolean;  // CLI probe only, does not indicate login
  claudeVersion: string | null;
  codexPath: string;         // Default "" (auto-detect `codex` on PATH)
  codexModel: string;        // Default "" (use Codex config default or first discovered model)
  codexReasoningEffort: string; // Default "medium" (or "" for Codex default)
  codexAccessMode: AgentAccessMode; // Default "auto"
  codexFastMode: boolean;    // Default false (passes -c service_tier="fast" when true)
  codexModels: CodexModelOption[];  // Discovered from $CODEX_HOME/models_cache.json (visibility === "list") with fallback
  geminiApiKeyConfigured: boolean;
  geminiApiKeyHint: string | null;
  openaiApiKeyConfigured: boolean;
  openaiApiKeyHint: string | null;
  codexAvailable: boolean;
  codexVersion: string | null;
  accounts: ProviderAccount[];
  agentProfiles: AgentProfile[];
  defaultProfileId?: string;
  autoFailover: boolean;
}

export interface SettingsUpdate {
  customAcpProviders?: AcpProviderSpec[];
  acpProviderId?: string;
  acpModel?: string;
  acpAccessMode?: AgentAccessMode;
  acpReasoningEffort?: string;
  harness?: Partial<HarnessConfig>; // Omitted fields stay unchanged. Use corePromptOverride: "" to clear.
  contextGuard?: Partial<ContextGuardConfig>;
  spacesRoot?: string;
  agyPath?: string;
  agyModel?: string;
  agyReasoningEffort?: string;
  agyAccessMode?: AgentAccessMode;
  claudePath?: string;
  claudeModel?: string;
  claudeReasoningEffort?: string;
  claudeAccessMode?: AgentAccessMode;
  claudeFastMode?: boolean;
  codexPath?: string;
  codexModel?: string;
  codexReasoningEffort?: string;
  codexAccessMode?: AgentAccessMode;
  codexFastMode?: boolean;
  geminiApiKey?: string;     // Empty string "" clears key; undefined leaves unchanged
  openaiApiKey?: string;
  defaultProfileId?: string;
  autoFailover?: boolean;
}

export interface SelectionSnapshot {
  sectionIds?: string[];
  artifactIds: string[];     // Ordered selection (1, 2, 3...)
  noteIds: string[];
}

export interface SelectionChangedEvent {
  spaceDir: string;
  selection: SelectionSnapshot;
}

export interface PanelWindowEvent {
  panelId: string;           // e.g. "canvas" | "agent-1" | "plugin:shader-probe:main"
  instanceId?: string;       // Optional distinct tile instance ID (^[a-zA-Z0-9_-]+$)
  windowLabel: string;       // e.g. "panel-canvas" or "panel-plugin:shader-probe:main--inst2"
  open: boolean;
}

export type TileFitMode = "fill" | "contain" | "anchored";

export type TileAlign =
  | "center"
  | "top-left"
  | "top"
  | "top-right"
  | "left"
  | "right"
  | "bottom-left"
  | "bottom"
  | "bottom-right";

export interface TilePlacement {
  fit: TileFitMode;
  aspectRatio?: number;
  maxWidth?: number;
  maxHeight?: number;
  align?: TileAlign;
}

export interface SpaceWorkspaceLeaf {
  type: "leaf";
  id: string;                // Unique tileInstanceId inside the workspace
  panelId?: string;          // Canonical panel ID when id differs from panelId
  spacer?: boolean;          // True for intentional empty breathing-room slots
  placement?: TilePlacement;
}

export interface SpaceWorkspaceSplit {
  type: "split";
  axis: "x" | "y";
  ratio: number;
  a: SpaceWorkspaceNode;
  b: SpaceWorkspaceNode;
}

export type SpaceWorkspaceNode = SpaceWorkspaceLeaf | SpaceWorkspaceSplit;

export interface SpaceWorkspaceItem {
  id: string;
  name: string;
  tree: SpaceWorkspaceNode | null;
  selectedTileId?: string;
  zoomTileId?: string | null;
}

export interface SpaceWorkspacesState {
  version: 1;
  activeWorkspaceId: string;
  workspaces: SpaceWorkspaceItem[];
}

export interface SpaceSkillEntry {
  name: string;
  path: string;
  hasSkillMd: boolean;
  description?: string;
}

export interface SpaceChangedEvent {
  spaceDir: string;
}

export interface FocusArtifactEvent {
  spaceDir: string;
  artifactId: string;
}

export interface TerminalInfo {
  id: string;
  shell: string;
  cwd: string;
}

export interface TerminalDataEvent {
  id: string;
  data: string;
}

export interface TerminalExitEvent {
  id: string;
  exitCode?: number;
}

export type PlanStepStatus = "pending" | "in_progress" | "completed" | "skipped" | "failed";
export interface PlanStep { title: string; status: PlanStepStatus }

export type AgentEvent =
  | { kind: "plan_updated"; runId: string; steps: PlanStep[] }
  | {
      kind: "started";
      runId: string;
      threadId?: string;
      accountId?: string;
      parentRunId?: string;
      rootRunId?: string;
      title?: string;
      role?: string;
      provider?: AgentProvider;
      profileId?: string;
      model?: string;
    }
  | { kind: "thread"; runId: string; threadId: string; accountId?: string }
  | { kind: "thinking"; runId: string; text: string; delta?: boolean }
  | { kind: "questions_asked"; runId: string; id: string; questions: { question: string; options: string[]; multiSelect: boolean }[] } // Once per ACP ask_question tool call, keyed by toolCallId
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
  | {
      kind: "artifact_pending_progress";
      runId: string;
      pendingId: string;
      spaceDir: string;
      percent?: number;
      stage?: string;
      message?: string;
      previewPath?: string;
    }
  | { kind: "artifact_pending_done"; runId: string; pendingId: string; artifactId?: string }
  | { kind: "artifact_committed"; runId: string; artifact: CanvasArtifact; pendingId?: string }
  | { kind: "finished"; runId: string; threadId?: string; accountId?: string; usage?: RunLogUsage }
  | { kind: "error"; runId: string; message: string; errorKind?: AgentErrorKind };
```

## Tauri Commands (`invoke`)

Read-only `get_daemon_status()` returns `{ mode: "daemon" | "embedded", serverId, hostname, platform, version, pid?, url?, bridgeUrl? }` without credentials.

`list_active_runs({ spaceDir })` returns active run IDs for session restoration. Omitting `spaceDir` queries the whole host for desktop upgrade checks.

### Multi-Host & Remote Daemon Commands (Phase 2)
All host-routed commands accept an optional `_hostId?: string` field in their JSON arguments (default `"local"`).
- **`list_hosts`** `()` -> `HostEntry[]`
- **`pair_remote_host`** `({ offerUri: string, name?: string })` -> `HostEntry`
- **`remove_remote_host`** `({ hostId: string })` -> `void`
- **`reconnect_remote_host`** `({ hostId: string })` -> `HostEntry`
- **`rename_remote_host`** `({ hostId: string, name: string })` -> `HostEntry`
- **`list_host_spaces`** `({ hostId: string })` -> `SpaceSummary[]`
- **`get_proxy_info`** `()` -> `ProxyInfo` (`{ baseUrl: string, nonce: string }`)
- **`get_remote_daemon_status`** `({ _hostId?: string })` -> `RemoteDaemonStatus` (`{ enabled, port, listenAddr?, directUrls, daemonPubKey, relayUrl?, relayConnected?, relayError?, relaySecretConfigured?, error?, pairedClients }`)
- **`set_remote_access`** `({ _hostId?: string, enabled: boolean, port?: number, relayUrl?: string | null, relaySecret?: string | null })` -> `RemoteDaemonStatus` (local control plane only; empty `relaySecret: ""` clears stored secret, omitted leaves unchanged)
- **`create_pairing_offer`** `({ _hostId?: string, ttlSecs?: number })` -> `PairingOfferResponse` (local control plane only)
- **`revoke_paired_client`** `({ _hostId?: string, clientId: string })` -> `RemoteDaemonStatus` (local control plane only; clears outstanding pairing tokens and disconnects active sessions)

Multi-host events:
- **`sietch:hosts-changed`**: payload `HostEntry[]`
- **`sietch:host-event`**: payload `HostEventEnvelope` (`{ hostId: string, event: string, payload: unknown }`)

1. **`get_settings`** `()` -> `AppSettings`. The host caches CLI version probes in memory for up to five minutes. Each `--version` probe has a two-second timeout. Missing versions are null for Codex, Claude, Antigravity and registry entries.
1a. **`list_acp_providers`** `()` -> `AcpProviderStatus[]`. Refreshes executable paths and versions for OpenCode (`opencode acp`), Pi (`pi-acp`), Gemini CLI (`gemini --experimental-acp`) and custom entries. Matching built-in IDs replace the launch settings and retain built-in identity. Only configure trusted programs. Custom environment values are stored in settings and returned to the desktop.
2. **`update_settings`** `({ update: SettingsUpdate })` -> `AppSettings`
3. **`list_spaces`** `()` -> `SpaceSummary[]`
4. **`create_space`** `({ title: string, customDir?: string })` -> `SpaceBoard`
5. **`open_space`** `({ spaceDir: string })` -> `SpaceBoard`
6. **`rename_space`** `({ spaceDir: string, title: string })` -> `SpaceBoard`
6a. **`set_space_local_only`** `({ spaceDir: string, localOnly: boolean })` -> `SpaceBoard`. Defaults to false. Blocks new external agent runs and built-in cloud generation. Plugins remain trusted local executables.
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
18. **`generate_image`** `({ spaceDir: string, modelId: string, prompt: string, aspectRatio?: string, imageSize?: "1K" | "2K" | "4K", parentIds?: string[], targetX?: number, targetY?: number, params?: Record<string, unknown>, jobId?: string })` -> `CanvasArtifact`
    - Cloud models: `"gemini-nano-banana-3" | "gpt-image-2.6-flare" | "gpt-image-2.6-sunburst"`.
    - Plugin models: `"<pluginId>:<generatorId>"` (routed to the matching enabled plugin; `params` passes schema-driven generator options; the host persists the supplied or generated `jobId` in the recipe. An optional `jobId` lets UI track `sietch:plugin-progress` and call `cancel_plugin_job`).
18a. **`compact_agent_thread`** `({ spaceDir: string, threadId: string, options: { provider: AgentProvider, acpProviderId?: string, accountId?: string, model?: string, reasoningEffort?: string, fastMode?: boolean, blindMode?: boolean, accessMode?: AgentAccessMode } })` -> `{ threadId: string, usage: RunLogUsage | null, compacted: boolean }`. Native session maintenance rejects busy threads and creates no run or user message. The client persists a compact divider in sessions.json.
19. **`run_agent`** `({ spaceDir: string, prompt: string, threadId?: string, selection: SelectionSnapshot, provider?: AgentProvider, acpProviderId?: string, model?: string, reasoningEffort?: string, accessMode?: AgentAccessMode, fastMode?: boolean, creatorMode?: boolean, handoffContext?: string, references?: RunReference[], accountId?: string, profileId?: string, autoFailover?: boolean })` -> `{ runId: string }`
    - For `acp` the profile's explicit `acpProviderId` takes precedence over the run override and then the configured selection. The log records the resolved ID. Keep session IDs scoped to this ID. Generic ACP uses JSON-RPC over stdio, passes empty `mcpServers`, reuses warm sessions and attempts `session/load` on cold resume. Unsupported config options are tolerated. Auto and Full Access approve ACP permission requests. Other modes apply the Antigravity permission policy. Authentication is managed by the selected CLI.
    - Keep thread IDs scoped to their provider and account. Antigravity uses ACP over stdio and opens a new session if resume fails. Claude uses official `claude -p --input-format stream-json --output-format stream-json --verbose --include-partial-messages` with `--resume <session_id>`, base64 image content blocks, and per-account `rate_limit_event` persistence. Auto approves workspace actions; Full Access additionally bypasses CLI permission checks. When `threadId` is absent and `handoffContext` is supplied, the host injects a bounded prior-conversation handoff block into the initial prompt. When `references` is provided, the host uses its exact ordered aliases (`@image1`, `@video1`, etc.), prioritizes explicit references for image attachment slots, persists them in `RunLogEntry`, and exposes them in `GET /context`. When `autoFailover` is enabled (defaults to `Config.autoFailover`, `true`) and a run fails with `errorKind === "quota"`, the runner automatically switches to the next enabled account of the same provider, emits a visible failover notice, starts a fresh thread with handoff context, and reports the new `accountId`/`threadId`.
20. **`cancel_agent`** `({ runId: string })` -> `void`
21. **`open_panel_window`** `({ panelId: string, instanceId?: string, title: string, spaceDir: string, width?: number, height?: number, x?: number, y?: number })` -> `{ windowLabel: string }`
22. **`close_panel_window`** `({ panelId: string, instanceId?: string })` -> `void`
23. **`broadcast_active_space`** `({ spaceDir: string })` -> `void`
24. **`broadcast_focus_artifact`** `({ spaceDir: string, artifactId: string })` -> `void`
25. **`list_run_logs`** `({ spaceDir: string })` -> `RunLogEntry[]` (newest first, up to 50)
26. **`get_run_log`** `({ spaceDir: string, runId: string })` -> `RunLogEntry`
27. **`get_sessions`** `({ spaceDir: string })` -> `unknown | null` (persisted `<spaceDir>/sessions.json` chat sessions)
28. **`save_sessions`** `({ spaceDir: string, data: unknown })` -> `void` (atomic write to `<spaceDir>/sessions.json`)
29. **`get_provider_usage`** `()` -> `UsageSnapshot` (reads Codex rollout rate limits, official `agy usage --json`, and the cached Claude CLI `rate_limit_event` snapshot. Claude usage is unavailable until a snapshot exists.)
30. **`repair_thumbnail`** `({ spaceDir: string, artifactId: string })` -> `string | null` (removes corrupt cached thumb and regenerates from `assets/` original)
31. **`list_plugins`** `()` -> `PluginInfo[]`
32. **`install_plugin`** `({ path: string })` -> `PluginInfo` (validates `sietch-plugin.json` or `plugin.json`, registers path in `~/.sietch/plugins.json`, starts & describes plugin)
33. **`remove_plugin`** `({ pluginId: string })` -> `void` (stops subprocess and removes registration from `~/.sietch/plugins.json`; never deletes local plugin folder)
34. **`set_plugin_enabled`** `({ pluginId: string, enabled: boolean })` -> `PluginInfo`
35. **`reload_plugin`** `({ pluginId: string })` -> `PluginInfo` (restarts subprocess and re-runs `plugin.describe`)
36. **`update_plugin_config`** `({ pluginId: string, config: Record<string, unknown> })` -> `PluginInfo` (persists config and reloads plugin)
37. **`get_plugin_logs`** `({ pluginId: string })` -> `string[]` (recent stderr/lifecycle lines, up to 200)
38. **`run_plugin_action`** `({ pluginId: string, action: string, params?: Record<string, unknown>, spaceDir?: string })` -> `unknown`
39. **`cancel_plugin_job`** `({ pluginId: string, jobId: string })` -> `void`
    - Cancellation prevents dispatch of queued or starting jobs. Running jobs receive `plugin.cancel` and retain their resource group until generation finishes or the worker exits. Cancelling an agent run also cancels its linked plugin jobs.

40. **`get_plugin_panel_url`** `({ pluginId: string, panelId: string })` -> `string` (enabled, supported plugins only)
40a. **`get_plugin_widget_url`** `({ pluginId: string, widgetId: string, popover?: boolean })` -> `string` (enabled, supported plugins only). The default loads the widget. Passing `true` requires a declared popover. The localhost URL uses the panel asset server with `?token=<ui_nonce>&rev=<reloadSeq>`. The token is scoped to the UI.
- **`get_plugin_card_renderer_session`** `({ pluginId: string, rendererId: string })` -> `PluginCardRendererSessionInfo` for enabled, supported plugins. Pass the local renderer ID. The nonce-protected `rendererUrl` serves the entry and relative assets under its directory. `mediaBaseUrl` uses the same `/plugin-media/{nonce}` scope as panels.
41. **`get_plugin_panel_session`** `({ pluginId: string, panelId: string })` -> `PluginPanelSessionInfo` (enabled, supported plugins only; provides same-origin loopback URLs for panel entry, media reads, binary commits, and snapshots without exposing `$SIETCH_API_TOKEN`)
42. **`get_panel_storage`** `({ spaceDir: string, pluginId: string, scope?: "space" | "global" })` -> `Record<string, unknown>` (persisted in `<spaceDir>/panel_storage.json` or `~/.sietch/panel_storage.json`)
43. **`set_panel_storage`** `({ spaceDir: string, pluginId: string, key: string, value: unknown, scope?: "space" | "global" })` -> `void` (atomic write; `value === null` deletes `key`)
44. **`list_plugin_docs`** `({ spaceDir: string, pluginId: string })` -> `string[]` (relative POSIX paths under `<spaceDir>/docs/<pluginId>/`)
45. **`read_plugin_doc`** `({ spaceDir: string, pluginId: string, path: string })` -> `PluginDocSnapshot | null`
46. **`write_plugin_doc`** `({ spaceDir: string, pluginId: string, path: string, content: string, expectedRevision?: string })` -> `PluginDocSnapshot` (atomic write; rejects on revision mismatch if `expectedRevision` is provided and stale)
47. **`report_panel_diagnostics`** `({ spaceDir: string, pluginId: string, panelId: string, docPath?: string, ok: boolean, errors: string[], fps?: number, uniforms?: Record<string, unknown> })` -> `void`
48. **`watch_space_docs`** `({ spaceDir: string })` -> `void` (ensures background document watcher tracks `<spaceDir>/docs/` and emits `sietch:plugin-doc-changed`)
49. **`get_workspaces`** `({ spaceDir: string })` -> `SpaceWorkspacesState | null` (reads `<spaceDir>/workspaces.json`)
50. **`save_workspaces`** `({ spaceDir: string, data: SpaceWorkspacesState })` -> `void` (atomic write to `<spaceDir>/workspaces.json`, max 2 MiB)
51. **`list_space_skills`** `({ spaceDir: string })` -> `SpaceSkillEntry[]` (scans `<spaceDir>/.agents/skills/` subdirectories, parsing optional YAML frontmatter `description` from `SKILL.md`)
52. **`open_space_skills_folder`** `({ spaceDir: string })` -> `string` (creates `<spaceDir>/.agents/skills/` if missing, opens it in the OS file manager, and returns the canonical folder path)
53. **`list_marketplace_plugins`** `({ registryUrl?: string, refresh?: boolean })` -> `MarketplaceCatalog` (fetches remote catalog JSON with bundled fallback, annotated with installed/update status)
54. **`install_marketplace_plugin`** `({ itemId: string, registryUrl?: string })` -> `PluginInfo` (downloads/extracts/builds into managed `~/.sietch/plugins/<id>/` and registers via `PluginManager`; emits `sietch:marketplace-progress`)
55. **`uninstall_marketplace_plugin`** `({ pluginId: string })` -> `void` (unregisters plugin and removes managed directory under `~/.sietch/plugins/<id>/`; leaves developer-linked external folders untouched)
56. **`get_provider_auth`** `()` -> `ProviderAuthSnapshot` (probes official CLI auth status for Codex, Antigravity, and Claude in parallel without touching internal credential files)
57. **`login_provider_oauth`** `({ provider: AgentProvider })` -> `ProviderAuthStatus` (runs official CLI browser OAuth flow: `claude auth login --claudeai`, `codex login`, or `agy login`, waits for completion, and returns refreshed status)
58. **`logout_provider_oauth`** `({ provider: AgentProvider })` -> `ProviderAuthStatus` (runs official CLI logout: `claude auth logout`, `codex logout`, or `agy logout`, clears cached Claude usage on Claude logout, and returns refreshed status)
59. **`open_external_url`** `({ url: string })` -> `void` (validates `https://` or `http://` scheme only and opens in the OS default browser)
60. **`open_artifact_external`** `({ spaceDir: string, artifactId: string })` -> `void` (looks up the registered artifact in `<spaceDir>/board.json`, verifies canonical path under `<spaceDir>/assets/`, and opens it in the OS default application)
61. **`update_artifact_label`** `({ spaceDir: string, artifactId: string, label: string | null })` -> `SpaceBoard` (trims `label`, sets `None` when empty/null, persists atomically, and emits `sietch:board-changed`)
62. **`reveal_artifact_in_folder`** `({ spaceDir: string, artifactId: string })` -> `void` (verifies canonical path under `<spaceDir>/assets/` and opens the OS file manager with the file selected)
63. **`copy_artifact_file_to_clipboard`** `({ spaceDir: string, artifactId: string })` -> `void` (verifies canonical path under `<spaceDir>/assets/` and places the file object on the OS clipboard for direct paste into Explorer/Finder/chat/NLE apps)
64. **`notify_completion`** `({ title: string, body: string })` -> `void` (dispatches a non-blocking OS desktop notification)
65. **`upsert_section`** `({ spaceDir: string, id?: string, title: string, x: number, y: number, w: number, h: number, color?: string })` -> `CanvasSection` (creates or updates a Figma-style canvas section frame and emits `sietch:board-changed`)
66. **`move_sections`** `({ spaceDir: string, moves: MoveSpec[] })` -> `SpaceBoard`
67. **`delete_sections`** `({ spaceDir: string, ids: string[] })` -> `SpaceBoard`
68. **`get_space_storage_summary`** `({ spaceDir: string })` -> `SpaceStorageSummary` (computes disk usage for `assets/`, `scratch/`, `runs/`, and top-level `scratch/` entries sorted by size descending without following symlinks/junctions)
69. **`delete_scratch_paths`** `({ spaceDir: string, relativePaths: string[] })` -> `SpaceStorageSummary` (validates strict containment inside `<spaceDir>/scratch/`, deletes selected scratch files/directories safely without following symlinks, and returns updated summary)
70. **`generate_session_title`** `({ spaceDir: string, provider: AgentProvider, prompt: string, responseSnippet?: string })` -> `string` (runs a fast single-turn lightweight-model title request: Claude -> Haiku, Codex -> Luna, Antigravity -> Helium. Network title generation is blocked in `localOnly` Spaces. Generic ACP derives a local title from the prompt)
71. **`update_artifact_annotation`** `({ spaceDir: string, artifactId: string, annotation: string | null })` -> `SpaceBoard` (updates or clears the explicit user annotation shown above a canvas artifact card)
72. **`spawn_terminal`** `({ id?: string, cwd: string, cols: number, rows: number, shell?: string })` -> `TerminalInfo` (spawns an interactive OS PTY shell rooted at `cwd`, streaming `sietch:terminal-data` and `sietch:terminal-exit`)
73. **`write_terminal`** `({ id: string, data: string })` -> `void` (writes UTF-8 input bytes to a running PTY)
74. **`resize_terminal`** `({ id: string, cols: number, rows: number })` -> `void` (resizes a running PTY)
75. **`close_terminal`** `({ id: string })` -> `void` (terminates and cleans up a running PTY)
76. **`add_provider_account`** `({ provider: AgentProvider, label: string })` -> `AppSettings` (creates an isolated config directory under `~/.sietch/accounts/<id>/`, appends account, persists atomically)
77. **`update_provider_account`** `({ id: string, label?: string, enabled?: boolean, isDefault?: boolean })` -> `AppSettings`
78. **`remove_provider_account`** `({ id: string })` -> `AppSettings` (removes a non-default account and cleans up its isolated usage cache; never removes the last account for a provider)
79. **`get_accounts_auth`** `()` -> `ProviderAccountAuthStatus[]` (probes official CLI OAuth status for all configured accounts in parallel using each account's isolated environment)
80. **`login_account_oauth`** `({ accountId: string })` -> `ProviderAccountAuthStatus` (runs official CLI browser OAuth flow inside that account's isolated environment)
81. **`logout_account_oauth`** `({ accountId: string })` -> `ProviderAccountAuthStatus`
82. **`get_accounts_usage`** `()` -> `ProviderAccountUsage[]` (reads usage/rate-limit snapshots per configured account)
83. **`upsert_agent_profile`** `({ profile: AgentProfile })` -> `AppSettings` (creates or updates a named Paseo-style agent profile)
84. **`delete_agent_profile`** `({ id: string })` -> `AppSettings`
85. **`open_space_folder`** `({ spaceDir: string })` -> `void` (validates that `spaceDir` is a Sietch Space directory and opens it in the OS file manager)
86. **`steer_agent`** `({ runId: string, prompt: string, extraImages?: string[] })` -> `SteerResult` (injects a mid-turn follow-up message into an active streaming agent run without interrupting it when supported by the provider, Antigravity and generic ACP follow-up `session/prompt`, Claude `stream-json` stdin or Codex app-server `turn/steer` once a turn starts, excluding the legacy `exec` fallback; emits `user_steered` on delivery, or returns `{ delivered: false, reason: "unsupported" | "not_running" | "closed" }`)
87. **`save_pasted_image`** `({ spaceDir: string, filename?: string, mimeType: string, bytesBase64: string })` -> `WorkspaceFileEntry` (validates image MIME type and max 16 MiB size, atomically writes to `<spaceDir>/scratch/pasted-<ts>-<id>.<ext>`, and returns its workspace file entry for chat attachment without cluttering the canvas)
88. **`cleanup_space_caches`** `({ spaceDir: string, options: CacheCleanupOptions })` -> `SpaceStorageSummary` (rechecks SHA-256 duplicates against assets, orphan thumbnails by live artifact ID and whole plugin job trees idle for at least 10 minutes. Skips symlinks and junctions.)
89. **`compress_space_assets`** `({ spaceDir: string, request: CompressAssetsRequest })` -> `CompressAssetsResult` (WebP quality 92 by default or lossless, MP4 H.265 with H.264 fallback, CRF defaults to 24 and clamps to 18–32. Only smaller outputs replace originals after atomic board persistence. Emits `sietch:board-changed` on each replacement.)
90. **`diagnose_plugin`** `({ id: string })` -> `PluginInfo` (refreshes `plugin.describe` on the running subprocess, preserves `reloadSeq`, and broadcasts `sietch:plugins-changed`. Falls back to `reload_plugin` for UI-only plugins or when no runtime is running.)

Storage totals include thumbnails. Plugin job bytes and duplicate bytes are subsets of scratch. Duplicate paths are scratch-relative. Candidates are live PNG/BMP/TIFF images ≥ 512 KiB and MP4/MOV/WebM/MKV videos ≥ 3 MiB, largest first, excluding masks. Estimated savings are approximate. Compression counts unique requested IDs, with failures reported separately from skips.

## Tauri Events (`listen`)

`sietch:daemon-resync` carries `null` after lag or reconnect. Refresh the active board and plugin list.

- **`sietch:board-changed`**: payload `SpaceBoard` (broadcast to all windows on any UI or HTTP bridge mutation)
- **`sietch:selection-changed`**: payload `SelectionChangedEvent` (broadcast to all windows on `sync_selection`)
- **`sietch:agent-event`**: payload `AgentEvent` (streamed live to all windows during `run_agent`)
- **`sietch:panel-window`**: payload `PanelWindowEvent` (emitted when a popped-out panel window opens or closes/destroys)
- **`sietch:panel-dock-hover`**: payload `PanelDockEvent` (`{ panelId, instanceId?, over, relX, relY }` — emitted while a popped-out panel window is dragged over/away from the main window)
- **`sietch:panel-redock`**: payload `PanelDockEvent` (`{ panelId, instanceId?, over: true, relX, relY }` — emitted when a popped-out panel window is dropped back onto the main window, right before the pop-out closes)
- **`sietch:space-changed`**: payload `SpaceChangedEvent` (emitted on `broadcast_active_space`)
- **`sietch:focus-artifact`**: payload `FocusArtifactEvent` (emitted on `broadcast_focus_artifact`)
- **`sietch:plugins-changed`**: payload `PluginInfo[]` (broadcast whenever plugins are installed, removed, enabled/disabled, configured, diagnosed, reloaded, suspended, or awakened)
- **`sietch:plugin-progress`**: payload `PluginProgressEvent` (live generation progress from an active plugin job)
- **`sietch:plugin-doc-changed`**: payload `PluginDocChangedEvent` (emitted when a file under `<spaceDir>/docs/<pluginId>/` is created or modified on disk or via API)
- **`sietch:gpu-busy`**: payload `GpuBusyEvent` (emitted when a `gpu-vram` plugin operation acquires or releases GPU ownership)
- **`sietch:panel-snapshot-request`**: payload `PanelSnapshotRequestEvent` (emitted when an agent requests a live frame snapshot from an open plugin panel)
- **`sietch:open-panel-request`**: payload `PanelOpenRequestEvent` (emitted when an agent requests opening/focusing a plugin panel tile via `POST /panels/open`)
- **`sietch:terminal-data`**: payload `TerminalDataEvent` (`{ id, data }` — streamed UTF-8 output chunks from an interactive terminal tile PTY)
- **`sietch:terminal-exit`**: payload `TerminalExitEvent` (`{ id, exitCode? }` — emitted when a terminal tile PTY exits)
- **`sietch:marketplace-progress`**: payload `MarketplaceProgressEvent` (`{ itemId, stage, message, percent? }` — emitted during `install_marketplace_plugin`)

## Pop-out Window URL Convention

Popped-out native windows created via `open_panel_window` load:
`index.html?popout=<panelId>&space=<urlEncodedSpaceDir>` (plus `&instance=<instanceId>` when `instanceId` is provided)
with window label `panel-<sanitizedPanelId>` (or `panel-<sanitizedPanelId>--<instanceId>`), `shadow: true`, `backgroundColor: "#18181b"`, and platform chrome (`decorations: false` on Windows/Linux; `decorations: true` + `titleBarStyle: "Overlay"` + `hiddenTitle: true` on macOS).
Capabilities in `apps/desktop/src-tauri/capabilities/default.json` cover `["main", "panel-*"]`.

## Local HTTP Bridge (for Agent / Codex shell tools)

Endpoints on `127.0.0.1:0` with `Authorization: Bearer $SIETCH_API_TOKEN`:
- `X-Sietch-Slot: <slotId>` (optional request header, from `$SIETCH_SESSION_SLOT`) identifies a resident CLI process that serves many turns, so its `SIETCH_RUN_ID` may be stale. While the backend has the slot bound to a run, the binding's `runId` and `spaceDir` override those in the body or query on every endpoint that accepts them, including `/docs`, `/panels` and `/swarm`. An unknown or unbound slot returns HTTP 403. An explicit unresolved run on `/context` or a canvas write also returns 403. With neither identifier, legacy active-Space calls remain supported.
- Plan runs cannot mutate the canvas, publish pending/progress events, write documents, open panels, change Creator plugins or spawn/stop workers. Plan requires an explicit `readOnly: true` for the requested plugin action. Blind runs require `touchesMedia: false`. Both restrictions apply together. Missing or disallowed actions return HTTP 403 in restricted runs. The bridge checks the live description again after wake. Worker modes are capped after profile resolution and the effective mode is recorded in the run log.
- In blind mode, `/context`, `/commit` and `/generate` redact artifact names, paths, labels, recipe prompts, summaries, commands and nested prompt fields from responses. The stored board and desktop events retain the original artifact.
- Agent commit paths must resolve to files inside the target Space, including after symlink resolution. Notes and empty sections without coordinates use non-overlapping placement inside the board update.
- `POST /ptc/exec` (CLI `sietch-bridge exec --code-file <js>`) runs a strict synchronous JavaScript function in a fresh Boa realm. Bearer authentication, slot and query binding take precedence over body targets. Request `{runId?,spaceDir?,code:string,timeoutMs?:number,maxGenerations?:number}`. Code must be nonblank and at most 65,536 UTF-8 bytes. Timeout defaults to 30,000 ms and clamps to 1,000?300,000 ms. The generation budget defaults to 8 and clamps to 1?32 attempts.
  - HTTP 200 returns `{ok:boolean,stdout:string,value:JSON,error?:string,stats:{durationMs:number,calls:number,byTool:Record<string,number>,generations:number},truncated:boolean,outputPath?:string}`. Use `return` for a JSON value (undefined becomes null) and `print(...)` or `console.log(...)` for lines. Script errors set `ok:false`. Invalid requests and authentication use 400/401/403/422. Earlier successful calls remain effective after a later error.
  - Inline JSON is at most 9,600 bytes. Larger results are atomically saved in full at the Space-relative `scratch/ptc-outputs/ptc-<id>.json` before shortening stdout/errors and replacing large values with `{_truncated:true,bytes:number}`. Blind mode omits the file and path. Absent error and path fields are omitted.
  - `sietch.canvas.graph(opts?)` takes the /graph filters below. `canvas.inspect(ids)` takes 1?10 IDs. Under the same `sietch` namespace use `canvas.arrange([{id,x,y,w?,h?}])`, `canvas.section(title,{x?,y?,w?,h?,color?}?)`, `canvas.note(text,{title?,x?,y?,sectionId?}?)`, `canvas.commit(path,{label?,stage?,sectionId?,parentIds?,method?}?)` and `canvas.delete(ids)`. Notes use the title as the first line. Commits retain Space containment and bridge hooks.
  - `sietch.tools.list()`, `sietch.tools.describe(id)`, `sietch.plugin.action(pluginId,action,params?)` and `sietch.generate({prompt,model?,aspect?,resolution?,refs?,refFiles?,label?,stage?,sectionId?,params?,guideRev?})` reuse bridge discovery, action checks and generation policy including localOnly and prompt guides. Each generation attempt consumes budget before dispatch. Excess attempts throw.
  - `sietch.swarm.profiles()`, `sietch.swarm.spawn({profileId,prompt,role?,title?,accessMode?})`, `sietch.swarm.status(runId?)` and `sietch.swarm.wait(runIds,timeoutMs?)` require enabled delegation. Workers inherit the parent permission ceiling, depth limit and four-worker cap. Wait is bounded by remaining script time.
  - Plan allows reads and declared readOnly actions only. Blind hides protected media before delivery to JS and blocks actions that touch media. The VM has standard ECMAScript builtins, no shell, filesystem, network or environment globals, a 100,000 loop iteration limit and recursion limit 128. The host checks live run membership and deadline at each call and between bytecode batches.
- `GET /graph` (`canvas_graph`, native CLI `sietch-bridge graph`) and `GET /inspect` (`canvas_inspect`, native CLI `sietch-bridge inspect <id> [id2 ...]`) use the same read-only Bearer, slot, run and Space resolution as `/context`, including in Plan mode. A run pins artifact, note and section IDs at launch. Unknown runs return 403. Both endpoints return each blind-mode artifact as only `{id, redacted:true}`. Notes and sections remain readable.
  - `/graph` accepts `scope=summary|selection|section|lineage|all` (default `summary`), `sectionId`, `rootId`, `depth` (default 1, capped at 6), `mediaKind=image|video|audio|mask`, `stage=draft|final`, `limit` (default 20, clamped to 1..=100) and `cursor` (opaque decimal offset). CLI flags use the same names prefixed by `--`, with `--section`, `--root` and `--kind` for the three camelCase keys.
  - Summary lists directly selected artifacts and notes only, otherwise `items:[]`. Selection adds contents of selected sections and follows selected artifacts' ancestors and descendants. Lineage requires `rootId` and follows both directions from that artifact. Depth zero keeps roots. Section requires `sectionId`, which also filters all and selection. Membership requires full containment. The first containing section wins for display, and overlapping memberships count in each section. Media and stage filters exclude notes.
  - Response `{seq,scope,blindMode?:true,counts:{artifacts,notes,sections,byKind:{image,video,audio,mask},byStage:{draft,final,none}},sections:[{id,title,x,y,w,h,artifactCount,noteCount}],total,items,nextCursor:string|null}`. Counts describe the whole board. Total counts matches before paging in board order, artifacts then notes. Reuse the cursor with the same query and restart if board revision `seq` changes.
  - Artifact items contain `{id,kind,label,size?:[width,height],aspect?,section:string|null,sectionAmbiguous,parents,missingParentsCount?,children,masks,stage?,model?,method?,pluginId?,durationSecs?}`. Aspect is a reduced ratio. Multiple or partial overlaps mark membership ambiguous. Links contain surviving IDs, with deleted parents counted separately. Notes contain `{id,kind:"note",title,section,preview}` with a first-line title and up to 120 preview characters.
  - `/inspect?ids=id1,id2` requires 1 to 10 comma-separated IDs (otherwise 400). Response `{seq,items,missing:string[]}` preserves request order. Items include full artifact records with the derived links, `filePath`, optional `annotation` and `recipe` (including available `prompt`, `params`, `metadata`), full notes with `text`, or full sections with `kind:"section"`.
- `GET /context` returns space paths, title, selection, selected artifacts and notes, counts and allAvailable. An active runId pins the selection to run start. Add ?all=1 or ?all=true to include the full board in board.
- `POST /pending` (`{ spaceDir?, runId?, label, method?, parentIds?, stage? }`) -> `{ pendingId }` (emits `artifact_pending`)
- `POST /pending/{pendingId}/progress` (`{ spaceDir?, runId?, percent?, stage?, message?, previewPath? }`) -> `{ ok: true }` (emits `artifact_pending_progress`; `previewPath`, if supplied, must resolve inside `<spaceDir>`)
- `POST /commit` (`{ spaceDir?, runId?, path, parentIds?, label?, pendingId?, method?, summary?, stage?, sectionId?, prompt?, model?, command?, pluginId?, jobId?, checkpoint?, loras?, seed?, steps?, cfg?, params?, metadata? }`) -> `CanvasArtifact` (emits `artifact_committed` + `artifact_pending_done` if `pendingId` given; section-aware placement keeps cards inside matching/target sections and auto-expands sections or avoids overlapping existing sections)
- `POST /note` (`{ spaceDir?, runId?, text, x?, y? }`) -> `CanvasNote`
  A final commit identical to an ordered parent promotes the first match in place, preserving its recipe except for stage and nonblank method/summary updates. An explicit nonblank label replaces the old label. Derived files inherit missing pluginId, model, checkpoint, loras, seed, steps, cfg, params, metadata, prompt and jobId from parents, prioritizing model-bearing recipes in selection order.
- `POST /generate` (`{ spaceDir?, runId?, jobId?, modelId?, guideRev?, prompt, aspectRatio?, imageSize?, parentIds?, refFiles?, targetX?, targetY?, stage?, sectionId?, summary?, params? }`) -> `CanvasArtifact` (auto-emits `artifact_pending` at start and `artifact_pending_done` + `artifact_committed` on finish; supports both cloud models and `<pluginId>:<generatorId>` plugin models). When the resolved generator/recipe declares a `PromptGuideSpec` and `guideRev` is missing or mismatches `guide.revision`, returns **`409 Conflict`** JSON `{ error: "prompt_guide_required", guideRev: guide.revision, guide }` without creating a pending card or starting generation.
  - Optional `refFiles: string[]` (repeat `--ref-file PATH`) accepts Space-relative or contained absolute PNG/JPEG/WebP/GIF paths up to 16 MiB each. Generators receive these images in order after `parentIds`, subject to reference kind and count limits. Files create no cards or parent links.
- `GET /tools` includes configured built-in image generators (`gemini-nano-banana-3` for Google, `gpt-image-2.6-flare` and `gpt-image-2.6-sunburst` for OpenAI) with `builtin: true`, provider, label, reference support, aspect ratios and sizes. List and detail use the slot-bound, requested or active Space and hide cloud generators for localOnly Spaces or missing keys. Built-in details include CLI usage.
- `GET /tools` lists operations from running and idle plugins. Generators with available=false are excluded from discovery, tool details and generation. Actions remain usable. Generators expose `{ id, kind: "generator", pluginId, output, supportsReferences, supportsMask, acceptedReferenceKinds?, maxReferences?, resourceGroup?, hasPromptGuide? }`. Use `<pluginId>:<generatorId>` as the `modelId` for `POST /generate`. Actions expose `{ id: "<pluginId>.<actionId>", kind: "action", pluginId, endpoint: "/plugins/<pluginId>/<actionId>", readOnly, touchesMedia, description?, resourceGroup? }`.
- `GET /tools/{operationId}` adds `endpoint` (`/generate` for generators), `params` keyed by field name, and when guides exist: `promptGuide?` (generator default), `promptGuideKeys?` (`Record<string, string>` mapping guide ID to 1-line summary), and `guideEndpoint` (`/tools/{operationId}/guide`). Each field has `type` and optional `required`, `default`, `min`, `max`, `step`, `description` and `enum`. Inline at most eight values totalling at most 240 UTF-8 bytes without path separators. Other option sets use `catalog: true` and `optionsCount`. Path-valued defaults are omitted.
- `GET /tools/{operationId}/guide?key=<guideIdOrOptionValue>` resolves a prompt guide for the generator (matching option `guideId`, direct key in `promptGuides`, or falling back to generator-level `promptGuide`). Returns `{ operationId, guide: PromptGuideSpec }` or 404.
- `GET /docs/{pluginId}?spaceDir=...`, `GET /docs/{pluginId}/{*path}?spaceDir=...`, `PUT /docs/{pluginId}/{*path}` (`{ spaceDir?, content, expectedRevision? }`) read/write watched plugin documents under `<spaceDir>/docs/<pluginId>/`.
- `GET /panels/{pluginId}/{panelId}/diagnostics?spaceDir=...` returns the latest `PanelDiagnosticsReport` reported by that panel (or 404 if none).
- `POST /panels/{pluginId}/{panelId}/snapshot` (`{ spaceDir? }`) requests a live frame snapshot from an open panel (up to 3s wait, falling back to last cached snapshot), writes `<spaceDir>/scratch/panel-<pluginId>-<panelId>.png`, and returns `{ path, docPath?, diagnostics? }`.
- `POST /panels/open` (`{ runId?, spaceDir?, pluginId, panelId? }`) validates that `pluginId` is enabled and supported, resolves `panelId` (defaulting to the plugin's first panel when omitted), emits `sietch:open-panel-request`, and returns `{ ok: true, pluginId, panelId, title }`.
- `POST /sections` (`{ runId?, spaceDir?, id?, title, x?, y?, w?, h?, artifactIds?, padding?, color?, arrange?, cols?, gap? }`) -> `CanvasSection` (creates or updates a canvas section; when `artifactIds` is provided, computes a padded bounding box around those artifacts automatically). With `arrange: true`, supply nonempty `artifactIds` to move cards in order into top-aligned rows, preserving sizes. Optional `cols` and `gap` control the grid. Without explicit coordinates, reuse a clear original position or find open space.
- `POST /canvas/delete` (`{ runId?, spaceDir?, artifactIds?, noteIds?, sectionIds? }`) -> `{ ok: true, deletedArtifacts, deletedNotes, deletedSections, seq }`. Requires at least one ID. One board update removes selected items and clears dangling parent and mask links. Deleted artifacts also lose their unshared assets and thumbnails.
- `POST /canvas/move` (`{ runId?, spaceDir?, artifacts?: MoveSpec[], notes?: MoveSpec[], sections?: MoveSpec[] }`) -> `{ ok: true, seq }` (batch moves/resizes canvas cards, notes, and sections so agents can organize boards).
- **Lightweight Swarm (Paseo-style subagents, max depth 1, max 4 concurrent per parent run)**:
  - All Swarm endpoints return HTTP 403 with `{"error":"Swarm delegation is disabled in Harness settings"}` in `off` mode. With profiles configured, `available` and `orchestrator` add brief discovery guidance to lead turns. The latter defers delegation policy to role or custom instructions. Neither injects profiles into the system prefix.
  - `GET /swarm/profiles` -> `{ profiles: { id, name, role?, notes?, provider, model, reasoningEffort, accessMode }[] }` (omits `systemPrompt` and private paths).
  - `POST /swarm/spawn` (`{ runId, profileId?, profile?, title?, prompt, artifactIds?, noteIds? }`) -> `{ runId: string, parentRunId: string, logPath: string, title: string, role?: string, profileId?: string, provider: AgentProvider, model?: string, status: "running" }`. Rejects nested subagents (`parentRunId` already set) with `403`, and >4 concurrent active workers under the same parent with `429`. Cancelling a parent run automatically cascades cancellation to all active child workers.
  - `GET /swarm/status?runId=<parentRunId>&ids=<comma-separated>` -> `{ workers: { id, runId, parentRunId, title?, profileId?, provider, model?, status, elapsedMs, error?, logPath }[] }`.
  - `POST /swarm/wait` (`{ runId, workerIds?: string[], timeoutSecs?: number }`) -> `{ timedOut: boolean, workers: [...] }` (waits until all targeted workers of `runId` reach a terminal status, the timeout expires — default 300s, clamped to 1..=600s — or the parent run is cancelled).
  - Status polls omit response text. Each wait result includes the status fields plus `responseText`, `role?`, `committedArtifactIds`, `commandCount`, `startedAt` and `finishedAt?`. `id` and `runId` both identify the worker. `logPath` points to the full run JSON. Output prefers the final assistant message and retains the last 4,000 Unicode characters with a truncation notice when needed.
  - `POST /swarm/stop` (`{ runId, workerId: string }`) -> `{ ok: true, workerId }` (verifies `workerId` belongs to `runId` before cancelling).
- **Agent CLI helper (`sietch-bridge`)**: Sietch materializes a lightweight cross-platform helper in `~/.sietch/bin/` and prepends it to `PATH` for agent child processes, exposing `sietch-bridge context [--all] | tools [id] | guide <operationId> [--key K] | options <operationId> <fieldKey> [--q Q] [--limit N] | generate --prompt P ... | action <pluginId> <action> [--params-json JSON] | open-panel <pluginId> [panelId] | pending ... | progress <pendingId> ... | commit <path> ... | note <text> | section --title T [--artifact ID]... [--arrange] [--cols N] [--gap N] | delete [--artifact ID]... [--note ID]... [--section ID]... | layout (--moves-json JSON | --moves-file PATH) | swarm profiles | swarm spawn --prompt P [--profile NAME_OR_ID] [--title T] [--artifact ID] | swarm status [--id ID] | swarm wait [--id ID] [--timeout SEC] | swarm stop <workerId>` using `$SIETCH_API_URL`, `$SIETCH_API_TOKEN`, optional `$SIETCH_RUN_ID` and optional `$SIETCH_SESSION_SLOT` (sent as `X-Sietch-Slot`) without printing the token.
  - `layout --moves-file PATH` accepts a UTF-8 JSON object (optional BOM) containing at least one of the `artifacts`, `notes` or `sections` arrays.
  - The helper is the native `crates/sietch-bridge` binary when `sietch-bridge(.exe)` sits next to the running app executable, so release builds must build it too (`cargo build --release -p sietch-desktop -p sietch-bridge`). On Windows an extensionless `sh` shim runs the same `.exe` from Git Bash. Without that binary, Sietch installs the slower PowerShell (Windows) or Python (macOS/Unix) script with the same commands.
  - It prints the response body on 2xx. Otherwise it prints `HTTP <code> <reason>` and the body to stderr and exits 1. It only connects to loopback `http://` URLs, ignores proxies and never follows redirects. Timeouts: 660s for `swarm wait`, 600s for `generate` and `action`, 60s for the rest.
- `GET /tools/{operationId}/options/{fieldKey}?q=&limit=` wakes an idle plugin before searching values, labels and hints by case-insensitive substring. Returns `{ operationId, field, query?, limit, items: [{ value, label, hint? }], total, returned, truncated }` with limit default 20, clamped to 1..=200. Unknown or inactive operations and unknown fields return 404.
- `GET /plugins` and `GET /plugins/{pluginId}` return compact registered plugin metadata (404 for unknown IDs). `?full=true` adds complete operation schemas and options. Plugin and tool discovery always omit `doctor`. Both plugin views omit `config`, `path` and `settingsSchema`. Tauri `list_plugins` retains full `PluginInfo`. HTTP plugin actions replace large binary fields (over 16 KiB encoded or 16,384 bytes in arrays) with omission metadata. Tauri `plugin_action` preserves the payload.
- Successful actions and imported generations update `<settings_dir>/plugin_usage.json` atomically as `spaceDir -> operationId -> lastUsedUnixSecs`. Legacy plugin-only keys remain readable but do not rank individual operations. Prompts show up to three recent active operations or six cold-start IDs (generators first). Resumed Codex threads receive updates only on a new discovery revision.
- `POST /plugins/{pluginId}/{action}` (`{ spaceDir?, runId?, params? }`) -> `unknown` (executes a plugin action, stripping top-level management fields from object replies)

### Creator Mode and top-bar widgets

`AgentOptions.creatorMode` (`AgentRunOptions.creator_mode` in Rust) defaults to false. The top-level `run_agent` argument is recorded in the run log. Creator runs receive the built-in guide and use separate resident slots. Ordinary prompts are unchanged.

All Creator endpoints require the bridge Bearer token and an active Creator run. A supplied `X-Sietch-Slot` must resolve to a live binding. Otherwise, callers without a slot supply `X-Sietch-Run-Id` or the `runId` query parameter, in that order. Missing, inactive and ordinary runs return HTTP 403 with `{"error":"Creator mode is not active for this run"}`. The native and fallback helpers pass the run context automatically.

| HTTP | `sietch-bridge creator` arguments | Result |
| --- | --- | --- |
| GET `/creator/runtime` | `runtime` | Canonical `customPluginsDir` under settings/plugins/custom, SDK v2 URLs, widget helpers and messages, slots and installed plugins with paths, status, errors, reloadSeq, panels, widgets and capabilities |
| GET `/creator/plugins/{pluginId}/logs` | `logs <plugin-id>` | `{pluginId, logs}` with up to 200 recent lines |
| POST `/creator/plugins/install` | `install <path>` | `{path: string}` registers a directory, replacing the same ID and retaining its config |
| POST `/creator/plugins/{pluginId}/reload` | `reload <plugin-id>` | Re-read manifest and reactivate |
| POST `/creator/plugins/{pluginId}/enable` | `enable <plugin-id> [--disable]` | `{enabled: boolean}` sets availability |

Mutations return `PluginInfo` with `config` and `doctor` omitted and broadcast `sietch:plugins-changed`. Check `status` and `error` for activation failures. Runtime also omits config. Open a panel with `sietch-bridge panel-open <plugin:panel>`.

Local installs accept `plugin.json` v2 and existing `sietch-plugin.json` manifests (preferred when both exist). Protocol versions 1 and 2 use the same backend transport. Optional manifest `widgets` entries have a unique plugin-local `id` using ASCII letters, digits, hyphens or underscores, a nonblank `title`, a safe relative `entry`, and optional `slot` (default `topbar-right`), `width` (clamped to 28?360 px) and `popover` with its own safe relative entry and optional width (180?520 px) and height (120?560 px). The host derives the full widget ID and omits empty widget lists. Per-plugin `reloadSeq` starts at 1 and increases on each activation including reloads and reinstalls.

Load `/plugin-sdk/v2/sietch-panel.css` and `/plugin-sdk/v2/sietch-panel.js` and call `const sietch = SietchPanel.connect()`. The SDK sends `sietch:widgetResize` with `width` via `sietch.resizeWidget(width)` and `sietch:widgetTogglePopover` with optional `open` via `sietch.togglePopover(open?)`.

## Stdio Plugin Protocol (`sietch-plugin.json` + JSON-RPC 2.0 NDJSON)

Manifest `<pluginDir>/sietch-plugin.json`:
```json
{
  "protocolVersion": 1,
  "id": "local-inference",
  "name": "로컬 추론 엔진",
  "version": "0.1.0",
  "description": "...",
  "platforms": ["windows", "linux"],
  "capabilities": ["generator", "agent-tools", "settings"],
  "backend": {
    "type": "stdio-jsonrpc",
    "command": {
      "windows": "target/release/sietch-plugin-local-inference.exe",
      "default": "target/release/sietch-plugin-local-inference"
    },
    "args": [],
    "env": {}
  },
  "settingsSchema": []
}
```
- Generator specs may declare `cloud: true` in `plugin.describe` (default false). Discovery preserves the flag. Local-only Spaces omit cloud generators from tool and plugin listings and agent summaries, retain local generators, actions and panels, and reject cloud generation before dispatch.
- When enabled and supported, `cloud-image` owns the three legacy cloud model IDs. An omitted model defaults to `gemini-nano-banana-3`. Generation and tool detail lookups resolve these aliases to `cloud-image:<id>`, and lists advertise only qualified IDs. Without the plugin, the built-in providers remain available. Extra models use qualified IDs.
- For `cloud-image` only, missing or blank `googleApiKey` and `openaiApiKey` values in describe and generate RPCs fall back to provider settings (secrets.json, then environment). Explicit API key overrides are session-only. The host never copies keys to the registry or discovery cache. Discovery hashes key availability only. Plugins must never echo keys into descriptions, output metadata, errors or logs.
- Manifest `activation` defaults to `"on-demand"`. At startup, supported and enabled stdio plugins with `"eager"` or manifest `idleTimeoutSecs: 0` always start. Others reuse healthy discovery at `<settings_dir>/plugin-cache/<plugin-id>.json` when the manifest SHA-256, command modification time and length, and config SHA-256 match. Cache hits expose generators and actions as healthy `idle` without spawning. The cache excludes doctor checks and raw config. On a miss the host runs `plugin.describe` once and applies normal idle policy. Action, generation, options and diagnosis requests wake idle backends. Explicit reload always starts a fresh backend.
- Protocol v1 and v2 manifests may set `resourceGroup?: string` and `idleTimeoutSecs?: number`. Values returned by `plugin.describe` override the manifest. A generator's `resourceGroup` takes precedence over the plugin default. Actions opt in only through their own `resourceGroup`. Operations within a group serialize and the host requests unload from the previous owner on handoff (5s timeout).
- A positive idle timeout suspends healthy processes with no active jobs after that many seconds (absent or zero disables suspension). The host requests unload (2s timeout), stops the process and retains cached metadata. Status `"idle"` remains enabled and discoverable. Actions and generations automatically restart and describe the process.
- `backend.type` may be `"stdio-jsonrpc"` (default subprocess backend) or `"ui-only"` (UI-only cross-platform plugin with no subprocess; `command` omitted; status `"running"` and `healthy: true` when enabled & supported).
- `command` may be a string or an OS map (`windows` / `macos` / `linux` / `default`). Relative paths resolve against `<pluginDir>`.
- One JSON-RPC 2.0 message per line over stdin/stdout; stderr lines are captured into plugin logs.
- **Host → Plugin requests**:
  - `plugin.describe`: `{ config, hostPlatform }` -> `{ generators, actions, panels?, settingsSchema?, doctor, healthy, resourceGroup?, idleTimeoutSecs? }`
  - `plugin.generate`: `{ jobId, generatorId, prompt, references: [{ id, path, mimeType, mediaKind, maskForId? }], aspectRatio?, imageSize?, params, outputDir, config }` -> `{ path, extraPaths?: string[], mediaKind?, mimeType?, label?, summary?, method?, model?, checkpoint?, loras?, seed?, steps?, cfg?, command?, params?, metadata?: Record<string, unknown> }`. The primary artifact is returned. Extra outputs follow horizontally in order. Batch recipes extend metadata with zero-based batchIndex and total batchCount.
  - `plugin.action`: `{ action, params, spaceDir?, config }` -> `unknown`
  - `plugin.unload` (optional): `{}` -> `{ unloaded: boolean }`. Release resident resources. Errors including method not found (-32601) are logged and do not block handoff or suspension.
  - `plugin.cancel`: `{ jobId }` -> `{ cancelled: boolean }`
- **Plugin → Host notifications**:
  - `plugin.commit`: `{ paths: string[] | path: string, spaceDir?, label?, prompt?, method?, model?, stage?, metadata?, removeSource?: boolean }`. Imports staged media into the specified Space or the active Space when omitted or blank. Recipes record the emitting plugin and `createdBy: "user"`. Batches use a horizontal row with 24px gaps and add zero-based `batchIndex` and `batchCount` to metadata. With `removeSource: true`, each source is removed only after successful import. Errors go to stderr and plugin logs.
  - `plugin.progress`: `{ jobId, percent?, stage?, message?, previewPath? }`

## Plugin panels (protocol v1 + SDK v2, backward-compatible)

Both stdio and UI-only manifests can contribute `cardActions` and `themes`. Each entry uses a unique local `id` within its array matching `^[a-zA-Z0-9_-]+$`. The host supplies qualified IDs, `pluginId` and `actionId` or `themeId` in PluginInfo. Empty arrays are omitted.

- Up to 16 card actions can provide a nonblank label, an optional icon token (1–32 ASCII letters, digits, hyphens or underscores), optional JSON params and `multiSelect` (default false). Omitted or empty targets become `["any"]`. Mode `action` is the default and requires a nonblank `backendAction`. Mode `panel` requires a local `panelId` declared by this plugin and present in its effective panel list. Mode `prompt` requires a nonblank `promptTemplate` of up to 2,000 characters.
- Up to eight themes can supply a nonblank label (60 characters maximum), optional hint (100 characters maximum), base (default `dark`), a tokens map and optional preview colors. Preview accepts hex, common named colors and numeric RGB, HSL, OKLab and OKLCH forms.
- Allowed token keys are `--color-` followed by one of `deep, band, sheet, base, layer-1, layer-2, layer-3, composer, fg, fg-soft, fg-muted, fg-faint, accent, line, line-2, line-3` or `--mx-` followed by one of `canvas-bg, canvas-dot, hover, active, border, border-strong, rail-rim, shadow, accent, accent-soft`. Values and preview colors must be nonblank and at most 120 UTF-8 bytes. The host rejects control characters, backslashes, semicolons, braces, CSS comment delimiters, `url(`, `expression(`, `@import` and `javascript:` regardless of case or embedded whitespace.

Manifest and `plugin.describe` accept `panels?: { id: string, title: string, entry: string, minWidth?: number, minHeight?: number, peerPlugins?: string[] }[]`. A supplied describe list replaces the manifest list, including an empty list. Local IDs must be unique and match `^[a-zA-Z0-9_-]+$`. Titles must be nonblank. Entries are relative POSIX paths without traversal. Optional `peerPlugins` lists peer plugin IDs that this panel is authorized to bridge via `sietch:action`, `sietch:generate`, `sietch:cancel`, and `sietch:progress` without hardcoding plugin IDs in host code. The host assigns `plugin:<pluginId>:<panelId>` and defaults tile minima to 340 × 240. An action returning `{refreshDescribe:true}` refreshes discovery and emits `sietch:plugins-changed` before returning.

The iframe loads `GET /plugin-ui/{nonce}/{pluginId}/{panelId}/{entryFilename}` on loopback. The bare panel route redirects to that URL. Assets are confined to the entry directory. The session UI nonce is independent of agent authentication. Panel CSP allows same-origin fetch, blob workers, and WASM (`connect-src 'self' data: blob:; worker-src 'self' blob:; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'`), and MIME map covers `glb`, `gltf`, `wasm`, `mp3`, `wav`, `m4a`, `ogg`, `glsl`, `frag`, `vert`, `wgsl`. Panels remain available in local-only Spaces.

### Built-in Plugin Tile SDK v2 Static Assets
- `GET /plugin-sdk/v2/sietch-panel.js`: Zero-dependency `window.SietchPanel.connect()` helper served same-origin on loopback (`Cache-Control: no-store`). Implements handshake, exact peer origin verification, automatic `:root` CSS var injection, promise wrappers (`action`, `generate`, `cancel`, `storageGet`, `storageSet`, `docList`, `docRead`, `docWrite`, `commit`, `snapshot`), fire-and-forget helpers (`diagnostics`, `toast`, `focusArtifact`), and `Alt+*` host shortcut forwarding (`Arrows`, `KeyZ`, `Digit1..Digit9`, `Backquote`).
- `GET /plugin-sdk/v2/sietch-panel.css`: Mixdog Neutral Graphite base styles using Sietch CSS custom properties.

### Nonce-scoped Loopback Media, Commit & Snapshot Routes
- `GET /plugin-media/{nonce}/{artifactId}?space=<urlEncodedSpaceDir>`: Serves the artifact file registered in that Space's `board.json` with streaming reads and `Range: bytes=start-end` (`206 Partial Content`, `Accept-Ranges: bytes`). Same-origin with panel iframe (avoids WebGL canvas taint).
- `POST /plugin-commit/{nonce}`: Raw binary body (up to 64 MiB) with `Content-Type` (`image/png`, `image/webp`, `image/jpeg`, `video/mp4`, `video/webm`) and URL-encoded JSON header `X-Sietch-Meta` (`{ spaceDir, pluginId, panelId, filename?, parentIds?, label?, summary?, method?, stage?, docPath?, docRevision?, uniforms?, metadata? }`). Imports into `<spaceDir>/assets/`, emits `sietch:board-changed`, and returns `CanvasArtifact`.
- `POST /plugin-snapshot/{nonce}`: Raw PNG body with URL-encoded JSON header `X-Sietch-Meta` (`{ spaceDir, pluginId, panelId, requestId?, docPath?, revision? }`). Stores the snapshot in `<spaceDir>/scratch/panel-<pluginId>-<panelId>.png` and resolves any pending `POST /panels/{pluginId}/{panelId}/snapshot` request.

### sietch-panel-v1 / v2 (`postMessage`)

Use `postMessage` with the exact peer origin. The host checks both origin and frame source.

- Panel sends `{type:"sietch:ready"}`. Host sends `{type:"sietch:context",sdkVersion:2,spaceDir,spaceTitle,localOnly,theme,cssVars,plugin,peers?,selection,urls:{mediaBaseUrl,commitUrl,snapshotUrl},activeDocPath?,gpuBusy}` on readiness and context changes. `plugin` and each entry in `peers` (enabled plugins declared in `panel.peerPlugins`) omit private `config`, `path`, and `settingsSchema`. Selection is ordered and contains `{id,label?,mediaKind,mimeType,width,height,maskForId?,mediaUrl,recipe?}`. Optional `selection[].recipe` exposes `{pluginId?,model?,prompt?,seed?,steps?,cfg?,checkpoint?,loras?,method?,metadata?,params?}`.
- Panel sends `{type:"sietch:action",requestId,pluginId?,action,params?}`, `{type:"sietch:generate",requestId,pluginId?,generatorId,prompt,referenceIds?,params?}` or `{type:"sietch:cancel",requestId,pluginId?,jobId}` (nonblank string). When `pluginId` is omitted it targets the panel's own plugin; when supplied, it must match the panel's own plugin or an enabled ID in `panel.peerPlugins`. `sietch:generate` returns `{jobId,artifactId?}`.
- **SDK v2 Panel → Host requests**:
  - `{type:"sietch:storageGet",requestId,key?,scope?}` -> value or full KV map
  - `{type:"sietch:storageSet",requestId,key,value,scope?}` -> `{ok:true}`
  - `{type:"sietch:docList",requestId}` -> `string[]`
  - `{type:"sietch:docRead",requestId,path}` -> `PluginDocSnapshot | null`
  - `{type:"sietch:docWrite",requestId,path,content,expectedRevision?}` -> `PluginDocSnapshot`
  - `{type:"sietch:diagnostics",docPath?,ok,errors,fps?,uniforms?}` (fire-and-forget)
  - `{type:"sietch:keydown",key,code,altKey,shiftKey,ctrlKey,metaKey}` (forwards host tiling/workspace shortcuts from focused iframe)
- **SDK v2 Host → Panel pushes**:
  - `{type:"sietch:progress",event}` (filtered by `spaceDir` and either the panel's own `pluginId` or an enabled ID in `panel.peerPlugins`)
  - `{type:"sietch:docChanged",doc:PluginDocSnapshot}`
  - `{type:"sietch:lifecycle",visible:boolean,gpuBusy:boolean}`
  - `{type:"sietch:snapshotRequest",requestId:string}` (panel captures frame and POSTs to `urls.snapshotUrl` with `requestId`)
  - `{type:"sietch:openDoc",path:string,artifactId?:string}` (when user reopens a source doc from a Canvas artifact recipe)
  - `{type:"sietch:dropArtifacts",artifacts}` (Canvas cards dropped on the panel, same item shape as `selection`. The Canvas selection does not change)
- Host replies `{type:"sietch:response",requestId,ok:true,result}` or `{type:"sietch:response",requestId,ok:false,error,toasted?:boolean}`. When `toasted:true`, the host already showed a notification. Display the error inline without sending another toast.
- Panel may send `{type:"sietch:focusArtifact",artifactId}` and `{type:"sietch:toast",message,kind}`.
- Panel may send `{type:"sietch:dropSupport",artifacts:boolean}` at any time after `sietch:ready` to start or stop taking Canvas card drops. Off by default, and reset by every `sietch:ready`.

## Plugin Platform v2 Stage 3 contributions

Each optional manifest array uses unique local IDs matching `^[a-zA-Z0-9_-]+$`. PluginInfo omits empty arrays and supplies `pluginId`, the local ID field and a qualified `id`. These contributions are available without starting the backend.

| Array | Limit | Qualified ID |
| --- | ---: | --- |
| cardRenderers | 4 | `card-renderer:<pluginId>:<rendererId>` |
| slashCommands | 12 | `slash:<pluginId>:<commandId>` |
| composerControls | 4 | `composer-control:<pluginId>:<controlId>` |
| hooks | 8 | `hook:<pluginId>:<hookId>` |

- Renderers require a 1–60 character title, an existing safe relative HTML entry inside the plugin root and at least one nonempty match list. Each string list allows up to 16 values. MIME types are lowercase exact values or prefixes ending in `/`. Extensions are lowercase without a leading dot. Recipe filters use `recipe.pluginId` and `recipe.method`. Priority defaults to 0 and clamps to −100…100. Interactive defaults to false.
- Slash names must be unique within the plugin, match `^[a-z0-9][a-z0-9_-]{0,31}$` and exclude `compact`. Labels require 1–60 characters. Description and argument hint allow 140 and 60 characters respectively. Prompt mode requires a nonblank template up to 2000 characters and defaults autoSend to true. Action mode requires a nonblank backendAction. Panel mode requires panelId.
- Composer labels require 1–32 characters and tooltips allow 140. All prompt prefixes allow 400 characters. Toggle requires a prefix or backend action and defaults defaultEnabled to false. Action requires a prefix, backend action or panel. Select requires 1–16 options with unique values of 1–48 characters and labels of 1–40 characters. A supplied defaultValue must match an option. For commands and controls, icon must be a valid plugin ID up to 32 characters and panelId must reference a declared panel.

### Lifecycle hooks

Only stdio-jsonrpc manifests may declare hooks. Each event calls matching enabled and supported plugins in ascending plugin ID and hook ID order via `plugin.action` with the declared nonblank `action`, `spaceDir`, plugin config and the following `params`. Empty media filters match all media. Errors and timeouts are logged and fail open. Blind runs skip both media events.

- `beforeCommit` runs synchronously after path containment checks on `/commit`. Params contain `{hook, spaceDir, sourcePath, mediaKind, label, annotation, sectionId, stage, recipe}`. Timeout defaults to 1500 ms and clamps to 100–3000 ms per hook. A result of `{cancel:true, reason}` returns HTTP 422. Only a trimmed nonblank label up to 200 characters, annotation up to 500 characters, draft/final stage and a shallow object merge of metadata into recipe.metadata can change the commit. Later hooks see earlier edits.
- `afterGenerate` runs asynchronously per saved output with `{hook, spaceDir, artifact:{id, label, mediaKind, width, height, filePath, stage, recipe}, modelId, prompt}`.
- `onSelectionChange` sends the latest `{hook, spaceDir, artifactIds, noteIds, sectionIds}` after 150 ms of inactivity per Space. Missing section IDs become an empty array. Both asynchronous events ignore responses and default to 3000 ms per hook, clamped to 100–5000 ms.
