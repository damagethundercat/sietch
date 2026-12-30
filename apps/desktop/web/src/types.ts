// IPC_CONTRACT.md v0.7

export type MediaKind = "image" | "video" | "mask" | "audio";

export type ArtifactStage = "draft" | "final";

export type AgentProvider = "codex" | "antigravity" | "claude" | "acp";

/** A CLI that speaks the Agent Client Protocol over stdio. */
export interface AcpProviderSpec {
  id: string;
  name: string;
  command: string;
  args: string[];
  env?: Record<string, string>;
  defaultModel?: string;
  homepage?: string;
  builtin?: boolean;
}
export interface AcpProviderStatus {
  spec: AcpProviderSpec;
  available: boolean;
  resolvedPath?: string | null;
  version?: string | null;
}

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

export interface RecipeLora {
  name: string;
  strength: number;
  mode?: string;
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
  available?: boolean;
  acceptedReferenceKinds?: string[];
  maxReferences?: number;
  resourceGroup?: string;
  modelId: string;
  pluginId: string;
  generatorId: string;
  label: string;
  description?: string;
  mediaKind: MediaKind;
  supportsReferences: boolean;
  supportsMask?: boolean;
  promptGuide?: PromptGuideSpec;
  promptGuides?: Record<string, PromptGuideSpec>;
  paramsSchema: PluginFieldSchema[];
}

export interface PluginActionSpec {
  resourceGroup?: string;
  readOnly?: boolean;
  touchesMedia?: boolean;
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
export type PluginWidgetSlot = "topbar-left" | "topbar-right";
export interface PluginWidgetPopover {
  entry: string;
  width?: number;
  height?: number;
}
export interface PluginWidgetSpec {
  /** `widget:<pluginId>:<widgetId>` */
  id: string;
  pluginId: string;
  widgetId: string;
  title: string;
  entry: string;
  slot: PluginWidgetSlot;
  width?: number;
  popover?: PluginWidgetPopover;
}
export type PluginActivation = "on-demand" | "eager";
export type PluginCardTarget = "image" | "video" | "audio" | "mask" | "note" | "section" | "any";
export type PluginCardActionMode = "action" | "panel" | "prompt";
export interface PluginCardActionSpec {
  /** `card-action:<pluginId>:<actionId>` */
  id: string;
  pluginId: string;
  actionId: string;
  label: string;
  icon?: string;
  targets: PluginCardTarget[];
  multiSelect?: boolean;
  mode: PluginCardActionMode;
  backendAction?: string;
  panelId?: string;
  promptTemplate?: string;
  params?: Record<string, unknown>;
}
export type PluginThemeBase = "dark" | "light";
export interface PluginThemePreview {
  bg: string;
  tile: string;
  rim: string;
  ink: string;
}
export interface PluginThemeSpec {
  /** `plugin:<pluginId>:<themeId>` */
  id: string;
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
  /** Exact lowercase types, or prefixes ending with "/". */
  mimeTypes?: string[];
  /** Lowercase, without the leading dot. */
  extensions?: string[];
  recipePluginIds?: string[];
  recipeMethods?: string[];
}
export interface PluginCardRendererSpec {
  /** `card-renderer:<pluginId>:<rendererId>` */
  id: string;
  pluginId: string;
  rendererId: string;
  title: string;
  entry: string;
  match: PluginCardRendererMatch;
  /** Default 0. */
  priority?: number;
  /** Default false. */
  interactive?: boolean;
}
export interface PluginCardRendererSessionInfo {
  rendererUrl: string;
  mediaBaseUrl: string;
}
export type PluginSlashCommandMode = "prompt" | "action" | "panel";
export interface PluginSlashCommandSpec {
  /** `slash:<pluginId>:<commandId>` */
  id: string;
  pluginId: string;
  commandId: string;
  /** Trigger without the leading "/". */
  name: string;
  label: string;
  description?: string;
  argumentHint?: string;
  icon?: string;
  mode: PluginSlashCommandMode;
  promptTemplate?: string;
  /** Default true for `prompt`. */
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
  /** `composer-control:<pluginId>:<controlId>` */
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
  /** `hook:<pluginId>:<hookId>` */
  id: string;
  pluginId: string;
  hookId: string;
  event: PluginHookEvent;
  action: string;
  mediaKinds?: MediaKind[];
  timeoutMs?: number;
}
export interface PluginInfo {
  activation?: PluginActivation;
  panels: PluginPanelSpec[];
  widgets?: PluginWidgetSpec[];
  cardActions?: PluginCardActionSpec[];
  themes?: PluginThemeSpec[];
  cardRenderers?: PluginCardRendererSpec[];
  slashCommands?: PluginSlashCommandSpec[];
  composerControls?: PluginComposerControlSpec[];
  hooks?: PluginHookSpec[];
  /** Grows with every reload, so open panels and widgets know to load again. */
  reloadSeq?: number;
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
  mediaBaseUrl: string;
  commitUrl: string;
  snapshotUrl: string;
}

export interface RunLogCommand {
  id: string;
  command: string;
  exitCode?: number;
  output?: string;
}

export type BuiltinTheme = "dark" | "light" | "glass-anime" | "liquid-glass";
export type AppTheme = BuiltinTheme | `plugin:${string}:${string}`;

export interface RunLogUsage {
  inputTokens: number;
  cachedInputTokens: number;
  outputTokens: number;
  reasoningOutputTokens?: number;
  totalTokens: number;
  contextTokens?: number;
  contextWindow?: number;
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

export interface ProviderAuthStatus {
  provider: AgentProvider;
  loggedIn: boolean;
  method?: string;
  account?: string;
  plan?: string;
  expiresAt?: string;
  detail?: string;
}

export interface ProviderAuthSnapshot {
  codex: ProviderAuthStatus;
  antigravity: ProviderAuthStatus;
  claude: ProviderAuthStatus;
}

export interface ProviderAccount {
  id: string;
  provider: AgentProvider;
  label: string;
  configDir?: string;
  isDefault?: boolean;
  enabled: boolean;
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
  id: string;
  name: string;
  role?: string;
  provider: AgentProvider;
  /** Which ACP provider, when `provider` is `acp`. */
  acpProviderId?: string;
  model: string;
  reasoningEffort: string;
  accessMode: AgentAccessMode;
  fastMode?: boolean;
  contextWindow?: number;
  accountId?: string;
  systemPrompt?: string;
  /** When to delegate to this profile, for the user and the lead agent. */
  notes?: string;
}

export interface SteerResult {
  delivered: boolean;
  reason?: "unsupported" | "not_running" | "closed";
}

export type AgentErrorKind = "quota" | "auth" | "resume_missing" | "cancelled" | "other";

export interface UsageSnapshot {
  codex: ProviderUsage;
  antigravity: ProviderUsage;
  claude: ProviderUsage;
}

export interface RunReference {
  alias: string;
  kind: MediaKind | "note";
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

export interface RunLogEntry {
  blindMode?: boolean;
  runId: string;
  parentRunId?: string;
  rootRunId?: string;
  title?: string;
  role?: string;
  spaceDir: string;
  provider: AgentProvider;
  acpProviderId?: string;
  accountId?: string;
  profileId?: string;
  model?: string;
  reasoningEffort?: string;
  accessMode?: AgentAccessMode;
  threadId?: string;
  prompt: string;
  selectedArtifactIds: string[];
  selectedNoteIds: string[];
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
  durationSecs?: number;     // Playback length of audio, when known
  label?: string;
  annotation?: string;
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

/** Whether an agent hears about cross-provider workers: not at all, as an option, or as its way of working. */
export type DelegationMode = "off" | "available" | "orchestrator";

/** What Sietch adds to an agent's prompt, and what it keeps the provider CLIs from adding. */
export interface HarnessConfig {
  isolateCli: boolean;
  includeBridgeGuide: boolean;
  includePlugins: boolean;
  includeSkills: boolean;
  /** Legacy form of `delegation`, always `delegation !== "off"`. */
  includeSwarm: boolean;
  /** Missing in settings saved before it existed; read it with `delegationMode`. */
  delegation?: DelegationMode;
  /** Replaces the built-in core prompt. Empty uses the default. */
  corePromptOverride: string;
  autoAiTitle: boolean;
}

export type HarnessLayerDelivery = "fresh" | "changed" | "on-demand" | "always";

export interface HarnessLayer {
  id: "core" | "bridge" | "plugins" | "skills" | "swarm" | "custom" | "profile" | "blind";
  title: string;
  description: string;
  enabled: boolean;
  configurable: boolean;
  delivery: HarnessLayerDelivery;
  chars: number;
  estTokens: number;
  content: string;
}

export interface ProviderIsolationStatus {
  provider: AgentProvider;
  isolated: boolean;
  summary: string;
  details: string[];
}

export interface HarnessPreview {
  freshChars: number;
  freshEstTokens: number;
  resumedChars: number;
  resumedEstTokens: number;
  defaultCorePrompt: string;
  renderedFresh: string;
  renderedResumed: string;
  layers: HarnessLayer[];
  isolation: ProviderIsolationStatus[];
}

export interface ContextGuardConfig {
  enabled: boolean;
  idleMinutes: number;
  claudeIdleMinutes: number;
  maxIdleMinutes: number;
  minIdleTokens: number;
  hardCapTokens: number;
  cooldownMinutes: number;
}

export interface AppSettings {
  contextGuard: ContextGuardConfig;
  spacesRoot: string;        // Default: a Sietch folder under the user's home, chosen by the backend
  codexPath: string;         // Default "" (auto-detect `codex` on PATH)
  codexModel: string;        // Default "" (use Codex config default or first discovered model)
  codexReasoningEffort: string; // Default "medium" (or "" for Codex default)
  codexAccessMode: AgentAccessMode; // Default "auto"
  codexFastMode: boolean;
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
  claudePath: string;
  claudeModel: string;
  claudeReasoningEffort: string;
  claudeAccessMode: AgentAccessMode;
  claudeFastMode: boolean;
  claudeModels: CodexModelOption[];
  claudeAvailable: boolean;
  claudeVersion: string | null;
  customAcpProviders?: AcpProviderSpec[];
  acpProviderId?: string;
  /** Belongs to `acpProviderId`. Empty uses that provider's default. */
  acpModel?: string;
  acpAccessMode?: AgentAccessMode;
  acpReasoningEffort?: string;
  acpProviders?: AcpProviderStatus[]; // Read-only: built-in and custom ones with their detection result
  acpAvailable?: boolean;
  accounts: ProviderAccount[];
  agentProfiles: AgentProfile[];
  defaultProfileId?: string;
  autoFailover: boolean;
  contextWindowOverrides?: Record<string, number>;
  customHarnessPrompt?: string;
  harness?: HarnessConfig;
}

export interface SettingsUpdate {
  contextGuard?: ContextGuardConfig;
  spacesRoot?: string;
  codexPath?: string;
  codexModel?: string;
  codexReasoningEffort?: string;
  codexAccessMode?: AgentAccessMode;
  codexFastMode?: boolean;
  agyPath?: string;
  agyModel?: string;
  agyReasoningEffort?: string;
  agyAccessMode?: AgentAccessMode;
  claudePath?: string;
  claudeModel?: string;
  claudeReasoningEffort?: string;
  claudeAccessMode?: AgentAccessMode;
  claudeFastMode?: boolean;
  customAcpProviders?: AcpProviderSpec[];
  acpProviderId?: string;
  acpModel?: string;
  acpAccessMode?: AgentAccessMode;
  acpReasoningEffort?: string;
  geminiApiKey?: string;     // Empty string "" clears key; undefined leaves unchanged
  openaiApiKey?: string;
  defaultProfileId?: string;
  autoFailover?: boolean;
  contextWindowOverrides?: Record<string, number>;
  customHarnessPrompt?: string;
  harness?: HarnessConfig;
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
  instanceId?: string;
  windowLabel: string;       // e.g. "panel-canvas"
  open: boolean;
}

export interface PanelDockEvent {
  panelId: string;
  instanceId?: string;
  over: boolean;
  /** Normalized 0..1 drop coordinate relative to the main window outer rect. */
  relX: number;
  relY: number;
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
  id: string;
  panelId?: string;
  spacer?: boolean;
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

export type SkillScope = "global" | "space";

export interface SkillEntry {
  slug: string;
  name: string;
  description?: string;
  tags?: string[];
  scope: SkillScope;
  path: string;
  hasSkillMd: boolean;
  enabled: boolean;
  overridesGlobal: boolean;
  fileCount: number;
}

export interface SkillDetail {
  entry: SkillEntry;
  content: string;
  files: string[];
}

export interface ExternalSkillSource {
  id: string;
  label: string;
  path: string;
  skillCount: number;
}

export interface SpaceChangedEvent {
  hostId?: string;
  spaceDir: string;
}

export interface FocusArtifactEvent {
  hostId?: string;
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

export interface AgentQuestion {
  question: string;
  options: string[];
  multiSelect?: boolean;
}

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
  | { kind: "user_steered"; runId: string; text: string }
  | { kind: "questions_asked"; runId: string; id: string; questions: AgentQuestion[] }
  | { kind: "finished"; runId: string; threadId?: string; accountId?: string; usage?: RunLogUsage }
  | { kind: "error"; runId: string; message: string; errorKind?: AgentErrorKind };

export interface AgentOptions {
  /** Put before the prompt on its way to the agent. The chat keeps showing what the user wrote. Never sent as an option. */
  promptPrefixes?: string[];
  blindMode?: boolean;
  /** Lets the agent create, edit and reload plugins. */
  creatorMode?: boolean;
  provider?: AgentProvider;
  acpProviderId?: string;
  model?: string;
  reasoningEffort?: string;
  accessMode?: AgentAccessMode;
  fastMode?: boolean;
  handoffContext?: string;
  references?: RunReference[];
  extraImages?: string[];
  accountId?: string;
  profileId?: string;
  autoFailover?: boolean;
}

export interface UpsertSectionArgs {
  spaceDir: string;
  id?: string;
  title: string;
  x: number;
  y: number;
  w: number;
  h: number;
  color?: string;
}

export interface PanelWindowArgs {
  x?: number;
  y?: number;
  panelId: string;
  instanceId?: string;
  title: string;
  hostId?: string;
  spaceDir: string;
  width?: number;
  height?: number;
}

export type CloudImageModelId = "gemini-nano-banana-3" | "gpt-image-2.6-flare" | "gpt-image-2.6-sunburst";
export type ImageModelId = CloudImageModelId | (string & {});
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
  params?: Record<string, unknown>;
  jobId?: string;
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

export const IMAGE_MODELS: { id: CloudImageModelId; label: string; provider: "gemini" | "openai" }[] = [
  { id: "gemini-nano-banana-3", label: "Nano Banana 3", provider: "gemini" },
  { id: "gpt-image-2.6-flare", label: "GPT Image 2.6 Flare", provider: "openai" },
  { id: "gpt-image-2.6-sunburst", label: "GPT Image 2.6 Sunburst", provider: "openai" },
];

export const ASPECT_RATIOS = ["auto", "1:1", "4:3", "3:4", "16:9", "9:16", "3:2", "2:3", "21:9"] as const;

export type MarketplaceCategory = "viewer" | "engine" | "tool";

export interface MarketplaceArchive {
  url: string;
  sha256?: string;
}

export interface MarketplaceSource {
  repo?: string;
  gitRef?: string;
  subdir?: string;
  archives?: Record<string, MarketplaceArchive>;
}

export interface MarketplaceItem {
  id: string;
  name: string;
  version: string;
  category: MarketplaceCategory;
  description: string;
  author?: string;
  homepage?: string;
  tags: string[];
  platforms: string[];
  runtime: "ui-only" | "stdio-jsonrpc";
  requirements: string[];
  source: MarketplaceSource;
  installed: boolean;
  installedVersion?: string;
  updateAvailable: boolean;
  managed: boolean;
}

export interface MarketplaceCatalog {
  registryUrl: string;
  updatedAt?: string;
  offlineFallback: boolean;
  items: MarketplaceItem[];
}

export type MarketplaceStage = "downloading" | "extracting" | "building" | "registering" | "done" | "error";

export interface MarketplaceProgressEvent {
  itemId: string;
  stage: MarketplaceStage;
  message: string;
  percent?: number;
}

export type HostStatus = "online" | "connecting" | "offline" | "error";
export type HostTransport = "local" | "direct" | "relay";

export interface HostEntry {
  id: string;                // "local" or remote serverId
  name: string;
  isLocal: boolean;
  serverId: string;
  platform: string;          // "windows" | "macos" | "linux"
  hostname: string;
  version: string;
  status: HostStatus;
  transport: HostTransport;
  gpuBusy: boolean;
  error?: string;
  directUrls?: string[];
  relayUrl?: string | null;
  pairedAt?: string;
}

export interface HostEventEnvelope {
  hostId: string;
  event: string;
  payload: unknown;
}

export interface ProxyInfo {
  baseUrl: string;
  nonce: string;
}

export interface PairedClientInfo {
  clientId: string;
  name: string;
  platform: string;
  publicKeyFingerprint: string;
  pairedAt: string;
  lastSeenAt?: string;
}

export interface RemoteDaemonStatus {
  enabled: boolean;
  port: number;
  listenAddr?: string;
  directUrls: string[];
  daemonPubKey: string;
  relayUrl?: string | null;
  relayConnected?: boolean;
  relayError?: string;
  relaySecretConfigured?: boolean;
  error?: string;
  pairedClients: PairedClientInfo[];
}

export interface PairingOfferResponse {
  offerUri: string;
  expiresAt: string;
  directUrls: string[];
}
