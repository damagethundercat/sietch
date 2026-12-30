import { DEFAULT_GUARD } from "./lib/contextGuard";
import { DEFAULT_HARNESS, delegationMode } from "./lib/harness";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import type {
  PluginCardRendererSessionInfo, PluginInfo, PluginProgressEvent, AgentEvent, RunLogEntry,
  GpuBusyEvent,
  PanelDiagnosticsReport,
  PanelOpenRequestEvent,
  PanelSnapshotRequestEvent,
  PluginDocChangedEvent,
  PluginDocSnapshot,
  PluginPanelSessionInfo,
  AgentOptions, RunLogUsage,
  AgentProfile,
  AcpProviderSpec,
  AcpProviderStatus,
  AgentProvider,
  PanelWindowArgs,
  WorkspaceFileEntry,
  SelectionChangedEvent,
  PanelWindowEvent,
  PanelDockEvent,
  SpaceChangedEvent,
  FocusArtifactEvent,
  AppSettings,
  CanvasArtifact,
  CanvasNote,
  CanvasSection,
  ExternalSkillSource,
  GenerateImageArgs,
  HarnessConfig,
  HarnessLayer,
  HarnessPreview,
  ImportBytesArgs,
  MarketplaceCatalog,
  MarketplaceItem,
  MarketplaceProgressEvent,
  MediaKind,
  MoveSpec,
  ProviderAccount,
  ProviderAccountAuthStatus,
  ProviderAccountUsage,
  ProviderAuthSnapshot,
  ProviderAuthStatus,
  ProviderUsage,
  SelectionSnapshot,
  SettingsUpdate,
  SkillDetail,
  SkillEntry,
  SkillScope,
  SteerResult,
  SpaceBoard,
  SpaceSkillEntry,
  CacheCleanupOptions, CompressAssetsRequest, CompressAssetsResult, CompressibleAsset,
  SpaceStorageSummary,
  SpaceSummary,
  SpaceWorkspacesState,
  TerminalDataEvent,
  TerminalExitEvent,
  TerminalInfo,
  UpsertNoteArgs,
  UpsertSectionArgs,
  UsageSnapshot,
} from "./types";

export const BOARD_CHANGED_EVENT = "sietch:board-changed";
export const AGENT_EVENT = "sietch:agent-event";

export type PanelStorageScope = "space" | "global";

/** True when running inside the Tauri webview (vs. plain `npm run dev` browser preview). */
export const isTauri: boolean = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

export interface SietchApi {
  getSettings(): Promise<AppSettings>;
  updateSettings(update: SettingsUpdate): Promise<AppSettings>;
  /** Exactly what Sietch adds to an agent's prompt with the current settings. */
  previewAgentHarness(opts?: HarnessPreviewOptions): Promise<HarnessPreview>;
  listSpaces(): Promise<SpaceSummary[]>;
  createSpace(title: string, customDir?: string): Promise<SpaceBoard>;
  openSpace(spaceDir: string): Promise<SpaceBoard>;
  renameSpace(spaceDir: string, title: string): Promise<SpaceBoard>;
  setSpaceLocalOnly(spaceDir: string, localOnly: boolean): Promise<SpaceBoard>;
  getBoard(spaceDir: string): Promise<SpaceBoard>;
  importFiles(spaceDir: string, paths: string[], x?: number, y?: number): Promise<CanvasArtifact[]>;
  importBytes(args: ImportBytesArgs): Promise<CanvasArtifact>;
  moveArtifacts(spaceDir: string, moves: MoveSpec[]): Promise<SpaceBoard>;
  deleteArtifacts(spaceDir: string, ids: string[]): Promise<SpaceBoard>;
  upsertNote(args: UpsertNoteArgs): Promise<CanvasNote>;
  moveNotes(spaceDir: string, moves: MoveSpec[]): Promise<SpaceBoard>;
  deleteNotes(spaceDir: string, ids: string[]): Promise<SpaceBoard>;
  /** Creates or updates a section frame. The cards inside are never touched. */
  upsertSection(args: UpsertSectionArgs): Promise<CanvasSection>;
  moveSections(spaceDir: string, moves: MoveSpec[]): Promise<SpaceBoard>;
  deleteSections(spaceDir: string, ids: string[]): Promise<SpaceBoard>;
  syncSelection(spaceDir: string, selection: SelectionSnapshot): Promise<void>;
  getSelection(spaceDir: string): Promise<SelectionSnapshot>;
  listWorkspaceFiles(spaceDir: string): Promise<WorkspaceFileEntry[]>;
  /** Walks the Space folder on disk, so call it on demand rather than on every board change. */
  cleanupSpaceCaches(spaceDir: string, options: CacheCleanupOptions): Promise<SpaceStorageSummary>;
  compressSpaceAssets(spaceDir: string, request: CompressAssetsRequest): Promise<CompressAssetsResult>;
  getSpaceStorageSummary(spaceDir: string): Promise<SpaceStorageSummary>;
  /** Permanently deletes paths inside `scratch/` and returns the new summary. */
  deleteScratchPaths(spaceDir: string, relativePaths: string[]): Promise<SpaceStorageSummary>;
  openPanelWindow(args: PanelWindowArgs): Promise<{ windowLabel: string }>;
  closePanelWindow(panelId: string, instanceId?: string): Promise<void>;
  broadcastActiveSpace(spaceDir: string): Promise<void>;
  broadcastFocusArtifact(spaceDir: string, artifactId: string): Promise<void>;
  getPluginPanelUrl(pluginId: string, panelId: string): Promise<string>;
  getPluginPanelSession(pluginId: string, panelId: string): Promise<PluginPanelSessionInfo>;
  getPluginWidgetUrl(pluginId: string, widgetId: string, popover?: boolean): Promise<string>;
  getPluginCardRendererSession(pluginId: string, rendererId: string): Promise<PluginCardRendererSessionInfo>;
  getPanelStorage(spaceDir: string, pluginId: string, scope?: PanelStorageScope): Promise<Record<string, unknown>>;
  /** A null value deletes the key. */
  setPanelStorage(spaceDir: string, pluginId: string, key: string, value: unknown, scope?: PanelStorageScope): Promise<void>;
  listPluginDocs(spaceDir: string, pluginId: string): Promise<string[]>;
  readPluginDoc(spaceDir: string, pluginId: string, path: string): Promise<PluginDocSnapshot | null>;
  /** Rejects when expectedRevision is given and stale. */
  writePluginDoc(spaceDir: string, pluginId: string, path: string, content: string, expectedRevision?: string): Promise<PluginDocSnapshot>;
  reportPanelDiagnostics(report: Omit<PanelDiagnosticsReport, "updatedAt">): Promise<void>;
  watchSpaceDocs(spaceDir: string): Promise<void>;
  invokePluginAction: SietchApi["runPluginAction"];
  listPlugins(): Promise<PluginInfo[]>;
  installPlugin(path: string): Promise<PluginInfo>;
  removePlugin(pluginId: string): Promise<void>;
  setPluginEnabled(pluginId: string, enabled: boolean): Promise<PluginInfo>;
  diagnosePlugin(id: string): Promise<PluginInfo>;
  reloadPlugin(pluginId: string): Promise<PluginInfo>;
  updatePluginConfig(pluginId: string, config: Record<string, unknown>): Promise<PluginInfo>;
  getPluginLogs(pluginId: string): Promise<string[]>;
  listMarketplacePlugins(opts?: { registryUrl?: string; refresh?: boolean }): Promise<MarketplaceCatalog>;
  installMarketplacePlugin(itemId: string, registryUrl?: string): Promise<PluginInfo>;
  /** Unregisters the plugin and deletes managed files; externally linked folders stay on disk. */
  uninstallMarketplacePlugin(pluginId: string): Promise<void>;
  runPluginAction(pluginId: string, action: string, params?: Record<string, unknown>, spaceDir?: string): Promise<unknown>;
  cancelPluginJob(pluginId: string, jobId: string): Promise<void>;
  generateImage(args: GenerateImageArgs): Promise<CanvasArtifact>;
  compactAgentThread(spaceDir: string, threadId: string, options: AgentOptions): Promise<{ threadId?: string; usage?: RunLogUsage | null; compacted: boolean }>;
  runAgent(
    spaceDir: string,
    prompt: string,
    threadId: string | undefined,
    selection: SelectionSnapshot,
    options?: AgentOptions,
  ): Promise<{ runId: string }>;
  /** Hands a message to a run that is still working. `delivered: false` means it has to wait for the next run. */
  steerAgent(runId: string, prompt: string, extraImages?: string[]): Promise<SteerResult>;
  /** Stores a clipboard image in `scratch/`, where a chat can attach it without touching the canvas. */
  savePastedImage(spaceDir: string, mimeType: string, bytesBase64: string, filename?: string): Promise<WorkspaceFileEntry>;
  listRunLogs(spaceDir: string): Promise<RunLogEntry[]>;
  getRunLog(spaceDir: string, runId: string): Promise<RunLogEntry>;
  getSessions(spaceDir: string): Promise<unknown | null>;
  saveSessions(spaceDir: string, data: unknown): Promise<void>;
  /** A short title written by a lightweight model of the provider. */
  generateSessionTitle(spaceDir: string, provider: AgentProvider, prompt: string, responseSnippet?: string): Promise<string>;
  /** Null when the Space has no workspaces.json yet. */
  getWorkspaces(spaceDir: string): Promise<SpaceWorkspacesState | null>;
  saveWorkspaces(spaceDir: string, data: SpaceWorkspacesState): Promise<void>;
  listSpaceSkills(spaceDir: string): Promise<SpaceSkillEntry[]>;
  /** Creates the folder if needed, opens it and returns its path. */
  openSpaceSkillsFolder(spaceDir: string): Promise<string>;
  /** Global skills, plus those of the Space when given. */
  listSkills(spaceDir?: string): Promise<SkillEntry[]>;
  readSkill(slug: string, options?: { spaceDir?: string; scope?: SkillScope }): Promise<SkillDetail>;
  /** Creates the skill or replaces its SKILL.md. The `space` scope needs a `spaceDir`. */
  saveSkill(scope: SkillScope, slug: string, content: string, spaceDir?: string): Promise<SkillDetail>;
  deleteSkill(scope: SkillScope, slug: string, spaceDir?: string): Promise<void>;
  copySkill(spaceDir: string, from: SkillScope, to: SkillScope, slug: string, overwrite?: boolean): Promise<SkillEntry>;
  /** Turns a skill on or off for one Space. */
  setSkillEnabled(spaceDir: string, slug: string, enabled: boolean): Promise<void>;
  importSkillsLocal(scope: SkillScope, sourceDir: string, options?: { spaceDir?: string; overwrite?: boolean }): Promise<SkillEntry[]>;
  importSkillsGithub(scope: SkillScope, url: string, options?: { spaceDir?: string; overwrite?: boolean }): Promise<SkillEntry[]>;
  /** Skill folders of other tools found on this machine. */
  listExternalSkillSources(): Promise<ExternalSkillSource[]>;
  /** Opens the folder of a scope, or of one skill, and returns its path. */
  openSkillsFolder(scope: SkillScope, options?: { spaceDir?: string; slug?: string }): Promise<string>;
  cancelAgent(runId: string): Promise<void>;
  getProviderUsage(): Promise<UsageSnapshot>;
  /** Looks for every registered ACP CLI again. */
  listAcpProviders(): Promise<AcpProviderStatus[]>;
  getProviderAuth(): Promise<ProviderAuthSnapshot>;
  /** Runs the official CLI's browser login. Resolves when that flow ends, which can take minutes. */
  loginProviderOAuth(provider: AgentProvider): Promise<ProviderAuthStatus>;
  logoutProviderOAuth(provider: AgentProvider): Promise<ProviderAuthStatus>;
  addProviderAccount(provider: AgentProvider, label: string): Promise<AppSettings>;
  updateProviderAccount(id: string, patch: Partial<Pick<ProviderAccount, "label" | "enabled" | "isDefault">>): Promise<AppSettings>;
  removeProviderAccount(id: string): Promise<AppSettings>;
  getAccountsAuth(): Promise<ProviderAccountAuthStatus[]>;
  /** Like `loginProviderOAuth`, inside the isolated environment of one account. */
  loginAccountOAuth(accountId: string): Promise<ProviderAccountAuthStatus>;
  logoutAccountOAuth(accountId: string): Promise<ProviderAccountAuthStatus>;
  getAccountsUsage(): Promise<ProviderAccountUsage[]>;
  /** A blank id creates a profile. */
  upsertAgentProfile(profile: AgentProfile): Promise<AppSettings>;
  deleteAgentProfile(id: string): Promise<AppSettings>;
  /** Regenerate a corrupt cached thumbnail; returns the fresh thumb path or null. */
  repairThumbnail(spaceDir: string, artifactId: string): Promise<string | null>;
  /** Opens an http(s) URL in the default browser. */
  openExternalUrl(url: string): Promise<void>;
  /** Opens a registered artifact in the OS default application. */
  openArtifactExternal(spaceDir: string, artifactId: string): Promise<void>;
  /** A null or blank label clears it. */
  updateArtifactLabel(spaceDir: string, artifactId: string, label: string | null): Promise<SpaceBoard>;
  /** The user's own text above a card. A null or blank annotation clears it. */
  updateArtifactAnnotation(spaceDir: string, artifactId: string, annotation: string | null): Promise<SpaceBoard>;
  /** Shows the artifact's file selected in the OS file manager. */
  revealArtifactInFolder(spaceDir: string, artifactId: string): Promise<void>;
  /** Opens the Space's own folder in the OS file manager. */
  openSpaceFolder(spaceDir: string): Promise<void>;
  /** Puts the file itself on the OS clipboard, ready to paste into other apps. */
  copyArtifactFileToClipboard(spaceDir: string, artifactId: string): Promise<void>;
  notifyCompletion(title: string, body: string): Promise<void>;
  /** Starts an interactive shell. Subscribe to its events first, or its first output is lost. */
  spawnTerminal(args: SpawnTerminalArgs): Promise<TerminalInfo>;
  writeTerminal(id: string, data: string): Promise<void>;
  resizeTerminal(id: string, cols: number, rows: number): Promise<void>;
  closeTerminal(id: string): Promise<void>;
}

/** The backend's estimate: a token per four UTF-8 bytes. */
export const estimateTokens = (text: string) => Math.ceil(new TextEncoder().encode(text).length / 4);

export interface HarnessPreviewOptions {
  spaceDir?: string;
  provider?: AgentProvider;
  profileId?: string;
  blindMode?: boolean;
  resuming?: boolean;
}

export interface SpawnTerminalArgs {
  id?: string;
  cwd: string;
  cols: number;
  rows: number;
  shell?: string;
}

const tauriApi: SietchApi = {
  getSettings: () => invoke("get_settings"),
  updateSettings: (update) => invoke("update_settings", { update }),
  previewAgentHarness: (opts) => invoke<HarnessPreview>("preview_agent_harness", {
    spaceDir: opts?.spaceDir ?? null, provider: opts?.provider ?? null, profileId: opts?.profileId ?? null,
    blindMode: opts?.blindMode ?? null, resuming: opts?.resuming ?? null,
  }),
  listSpaces: () => invoke("list_spaces"),
  createSpace: (title, customDir) => invoke("create_space", { title, customDir }),
  openSpace: (spaceDir) => invoke("open_space", { spaceDir }),
  renameSpace: (spaceDir, title) => invoke("rename_space", { spaceDir, title }),
  setSpaceLocalOnly: (spaceDir, localOnly) => invoke("set_space_local_only", { spaceDir, localOnly }),
  getBoard: (spaceDir) => invoke("get_board", { spaceDir }),
  importFiles: (spaceDir, paths, x, y) => invoke("import_files", { spaceDir, paths, x, y }),
  importBytes: (args) => invoke("import_bytes", { ...args }),
  moveArtifacts: (spaceDir, moves) => invoke("move_artifacts", { spaceDir, moves }),
  deleteArtifacts: (spaceDir, ids) => invoke("delete_artifacts", { spaceDir, ids }),
  upsertNote: (args) => invoke("upsert_note", { ...args }),
  moveNotes: (spaceDir, moves) => invoke("move_notes", { spaceDir, moves }),
  deleteNotes: (spaceDir, ids) => invoke("delete_notes", { spaceDir, ids }),
  upsertSection: (args) => invoke("upsert_section", { ...args }),
  moveSections: (spaceDir, moves) => invoke("move_sections", { spaceDir, moves }),
  deleteSections: (spaceDir, ids) => invoke("delete_sections", { spaceDir, ids }),
  syncSelection: (spaceDir, selection) => invoke("sync_selection", { spaceDir, selection }),
  getSelection: (spaceDir) => invoke("get_selection", { spaceDir }),
  listWorkspaceFiles: (spaceDir) => invoke("list_workspace_files", { spaceDir }),
  cleanupSpaceCaches: (spaceDir, options) => invoke("cleanup_space_caches", { spaceDir, options }),
  compressSpaceAssets: (spaceDir, request) => invoke("compress_space_assets", { spaceDir, request }),
  getSpaceStorageSummary: (spaceDir) => invoke("get_space_storage_summary", { spaceDir }),
  deleteScratchPaths: (spaceDir, relativePaths) => invoke("delete_scratch_paths", { spaceDir, relativePaths }),
  openPanelWindow: ({ x, y, instanceId, ...args }) => invoke("open_panel_window", { ...args, instanceId, x, y }),
  closePanelWindow: (panelId, instanceId) => invoke("close_panel_window", { panelId, instanceId }),
  broadcastActiveSpace: (spaceDir) => invoke("broadcast_active_space", { spaceDir }),
  broadcastFocusArtifact: (spaceDir, artifactId) => invoke("broadcast_focus_artifact", { spaceDir, artifactId }),
  getPluginPanelUrl: (pluginId, panelId) => invoke("get_plugin_panel_url", { pluginId, panelId }),
  getPluginPanelSession: (pluginId, panelId) => invoke("get_plugin_panel_session", { pluginId, panelId }),
  getPluginWidgetUrl: (pluginId, widgetId, popover) => invoke<string>("get_plugin_widget_url", { pluginId, widgetId, popover: !!popover }),
  getPluginCardRendererSession: (pluginId, rendererId) => invoke("get_plugin_card_renderer_session", { pluginId, rendererId }),
  getPanelStorage: (spaceDir, pluginId, scope) => invoke("get_panel_storage", { spaceDir, pluginId, scope }),
  setPanelStorage: (spaceDir, pluginId, key, value, scope) =>
    invoke("set_panel_storage", { spaceDir, pluginId, key, value: value ?? null, scope }),
  listPluginDocs: (spaceDir, pluginId) => invoke("list_plugin_docs", { spaceDir, pluginId }),
  readPluginDoc: (spaceDir, pluginId, path) => invoke("read_plugin_doc", { spaceDir, pluginId, path }),
  writePluginDoc: (spaceDir, pluginId, path, content, expectedRevision) =>
    invoke("write_plugin_doc", { spaceDir, pluginId, path, content, expectedRevision }),
  reportPanelDiagnostics: (report) => invoke("report_panel_diagnostics", { ...report }),
  watchSpaceDocs: (spaceDir) => invoke("watch_space_docs", { spaceDir }),
  invokePluginAction: (...args) => tauriApi.runPluginAction(...args),
  listPlugins: () => invoke("list_plugins"),
  installPlugin: (path) => invoke("install_plugin", { path }),
  removePlugin: (pluginId) => invoke("remove_plugin", { pluginId }),
  setPluginEnabled: (pluginId, enabled) => invoke("set_plugin_enabled", { pluginId, enabled }),
  diagnosePlugin: (id) => invoke("diagnose_plugin", { id }),
  reloadPlugin: (pluginId) => invoke("reload_plugin", { pluginId }),
  updatePluginConfig: (pluginId, config) => invoke("update_plugin_config", { pluginId, config }),
  getPluginLogs: (pluginId) => invoke("get_plugin_logs", { pluginId }),
  listMarketplacePlugins: ({ registryUrl, refresh } = {}) => invoke("list_marketplace_plugins", { registryUrl, refresh }),
  installMarketplacePlugin: (itemId, registryUrl) => invoke("install_marketplace_plugin", { itemId, registryUrl }),
  uninstallMarketplacePlugin: (pluginId) => invoke("uninstall_marketplace_plugin", { pluginId }),
  runPluginAction: (pluginId, action, params, spaceDir) => invoke("run_plugin_action", { pluginId, action, params, spaceDir }),
  cancelPluginJob: (pluginId, jobId) => invoke("cancel_plugin_job", { pluginId, jobId }),
  generateImage: (args) => invoke("generate_image", { ...args }),
  compactAgentThread: (spaceDir, threadId, options) => invoke("compact_agent_thread", { spaceDir, threadId, options }),
  runAgent: (spaceDir, prompt, threadId, selection, options) =>
    invoke("run_agent", {
      spaceDir, prompt, threadId, selection,
      provider: options?.provider, acpProviderId: options?.acpProviderId, model: options?.model, reasoningEffort: options?.reasoningEffort, accessMode: options?.accessMode, fastMode: options?.fastMode, blindMode: options?.blindMode, creatorMode: options?.creatorMode,
      handoffContext: options?.handoffContext, references: options?.references,
      extraImages: options?.extraImages?.length ? options.extraImages : undefined,
      accountId: options?.accountId, profileId: options?.profileId, autoFailover: options?.autoFailover,
    }),
  steerAgent: (runId, prompt, extraImages) => invoke("steer_agent", { runId, prompt, extraImages: extraImages?.length ? extraImages : undefined }),
  savePastedImage: (spaceDir, mimeType, bytesBase64, filename) => invoke("save_pasted_image", { spaceDir, filename, mimeType, bytesBase64 }),
  listRunLogs: (spaceDir) => invoke("list_run_logs", { spaceDir }),
  getRunLog: (spaceDir, runId) => invoke("get_run_log", { spaceDir, runId }),
  getSessions: (spaceDir) => invoke("get_sessions", { spaceDir }),
  saveSessions: (spaceDir, data) => invoke("save_sessions", { spaceDir, data }),
  generateSessionTitle: (spaceDir, provider, prompt, responseSnippet) =>
    invoke("generate_session_title", { spaceDir, provider, prompt, responseSnippet }),
  getWorkspaces: (spaceDir) => invoke("get_workspaces", { spaceDir }),
  saveWorkspaces: (spaceDir, data) => invoke("save_workspaces", { spaceDir, data }),
  listSpaceSkills: (spaceDir) => invoke("list_space_skills", { spaceDir }),
  openSpaceSkillsFolder: (spaceDir) => invoke("open_space_skills_folder", { spaceDir }),
  listSkills: (spaceDir) => invoke("list_skills", { spaceDir: spaceDir ?? null }),
  readSkill: (slug, options) => invoke("read_skill", { spaceDir: options?.spaceDir ?? null, scope: options?.scope ?? null, slug }),
  saveSkill: (scope, slug, content, spaceDir) => invoke("save_skill", { spaceDir: spaceDir ?? null, scope, slug, content }),
  deleteSkill: (scope, slug, spaceDir) => invoke("delete_skill", { spaceDir: spaceDir ?? null, scope, slug }),
  copySkill: (spaceDir, from, to, slug, overwrite) => invoke("copy_skill", { spaceDir, from, to, slug, overwrite: overwrite ?? false }),
  setSkillEnabled: (spaceDir, slug, enabled) => invoke("set_skill_enabled", { spaceDir, slug, enabled }),
  importSkillsLocal: (scope, sourceDir, options) =>
    invoke("import_skills_local", { spaceDir: options?.spaceDir ?? null, scope, sourceDir, overwrite: options?.overwrite ?? false }),
  importSkillsGithub: (scope, url, options) =>
    invoke("import_skills_github", { spaceDir: options?.spaceDir ?? null, scope, url, overwrite: options?.overwrite ?? false }),
  listExternalSkillSources: () => invoke("list_external_skill_sources"),
  openSkillsFolder: (scope, options) => invoke("open_skills_folder", { scope, spaceDir: options?.spaceDir ?? null, slug: options?.slug ?? null }),
  cancelAgent: (runId) => invoke("cancel_agent", { runId }),
  getProviderUsage: () => invoke("get_provider_usage"),
  listAcpProviders: () => invoke("list_acp_providers"),
  getProviderAuth: () => invoke("get_provider_auth"),
  loginProviderOAuth: (provider) => invoke("login_provider_oauth", { provider }),
  logoutProviderOAuth: (provider) => invoke("logout_provider_oauth", { provider }),
  addProviderAccount: (provider, label) => invoke("add_provider_account", { provider, label }),
  updateProviderAccount: (id, patch) => invoke("update_provider_account", { id, ...patch }),
  removeProviderAccount: (id) => invoke("remove_provider_account", { id }),
  getAccountsAuth: () => invoke("get_accounts_auth"),
  loginAccountOAuth: (accountId) => invoke("login_account_oauth", { accountId }),
  logoutAccountOAuth: (accountId) => invoke("logout_account_oauth", { accountId }),
  getAccountsUsage: () => invoke("get_accounts_usage"),
  upsertAgentProfile: (profile) => invoke("upsert_agent_profile", { profile }),
  deleteAgentProfile: (id) => invoke("delete_agent_profile", { id }),
  repairThumbnail: (spaceDir, artifactId) => invoke("repair_thumbnail", { spaceDir, artifactId }),
  openExternalUrl: (url) => invoke("open_external_url", { url }),
  openArtifactExternal: (spaceDir, artifactId) => invoke("open_artifact_external", { spaceDir, artifactId }),
  updateArtifactLabel: (spaceDir, artifactId, label) => invoke("update_artifact_label", { spaceDir, artifactId, label }),
  updateArtifactAnnotation: (spaceDir, artifactId, annotation) => invoke("update_artifact_annotation", { spaceDir, artifactId, annotation }),
  revealArtifactInFolder: (spaceDir, artifactId) => invoke("reveal_artifact_in_folder", { spaceDir, artifactId }),
  openSpaceFolder: (spaceDir) => invoke("open_space_folder", { spaceDir }),
  copyArtifactFileToClipboard: (spaceDir, artifactId) => invoke("copy_artifact_file_to_clipboard", { spaceDir, artifactId }),
  notifyCompletion: (title, body) => invoke("notify_completion", { title, body }),
  spawnTerminal: (args) => invoke("spawn_terminal", { ...args }),
  writeTerminal: (id, data) => invoke("write_terminal", { id, data }),
  resizeTerminal: (id, cols, rows) => invoke("resize_terminal", { id, cols, rows }),
  closeTerminal: (id) => invoke("close_terminal", { id }),
};

function subscribe<T>(event: string) {
  return (cb: (payload: T) => void): Promise<UnlistenFn> =>
    isTauri ? listen<T>(event, (e) => cb(e.payload)) : Promise.resolve(mock.subscribe(event, cb as Listener));
}
export const onPluginsChanged = subscribe<PluginInfo[]>("sietch:plugins-changed");
export const onPluginProgress = subscribe<PluginProgressEvent>("sietch:plugin-progress");
export const onMarketplaceProgress = subscribe<MarketplaceProgressEvent>("sietch:marketplace-progress");
export const onPluginDocChanged = subscribe<PluginDocChangedEvent>("sietch:plugin-doc-changed");
export const onGpuBusy = subscribe<GpuBusyEvent>("sietch:gpu-busy");
export const onPanelSnapshotRequest = subscribe<PanelSnapshotRequestEvent>("sietch:panel-snapshot-request");
/** An agent asked to open or focus a plugin panel tile. */
export const onOpenPanelRequest = subscribe<PanelOpenRequestEvent>("sietch:open-panel-request");

export const onTerminalData = subscribe<TerminalDataEvent>("sietch:terminal-data");
export const onTerminalExit = subscribe<TerminalExitEvent>("sietch:terminal-exit");

export async function pickFile(title = "파일 선택"): Promise<string | null> {
  if (!isTauri) return null;
  const res = await openDialog({ directory: false, multiple: false, title });
  return typeof res === "string" ? res : null;
}

export const onBoardChanged = subscribe<SpaceBoard>(BOARD_CHANGED_EVENT);
export const onAgentEvent = subscribe<AgentEvent>(AGENT_EVENT);
export const onSelectionChanged = subscribe<SelectionChangedEvent>("sietch:selection-changed");
export const onPanelWindow = subscribe<PanelWindowEvent>("sietch:panel-window");
/** A popped-out panel is dragged over (or away from) the main window. */
export const onPanelDockHover = subscribe<PanelDockEvent>("sietch:panel-dock-hover");
/** A popped-out panel was dropped back on the main window. Its window closes right after. */
export const onPanelRedock = subscribe<PanelDockEvent>("sietch:panel-redock");
export const onSpaceChanged = subscribe<SpaceChangedEvent>("sietch:space-changed");
export const onFocusArtifact = subscribe<FocusArtifactEvent>("sietch:focus-artifact");

/** Native folder picker. Returns null when cancelled or unavailable (browser preview). */
export async function pickFolder(title = "폴더 선택"): Promise<string | null> {
  if (!isTauri) return null;
  const res = await openDialog({ directory: true, multiple: false, title });
  return typeof res === "string" ? res : null;
}

/** Audio files the canvas takes, by extension. */
const AUDIO_MIME: Record<string, string> = { mp3: "audio/mpeg", wav: "audio/wav", m4a: "audio/mp4", ogg: "audio/ogg", flac: "audio/flac" };
/** For `<input accept>`: the OS does not always map these extensions to an audio type. */
export const AUDIO_ACCEPT = Object.keys(AUDIO_MIME).map((ext) => `.${ext}`).join(",");

/** The MIME type of a file. Audio often arrives without a type or with a legacy one, so its extension decides. */
export function mediaMime(name: string, type = ""): string {
  const ext = name.split(".").pop()!.toLowerCase();
  const audio = Object.hasOwn(AUDIO_MIME, ext) ? AUDIO_MIME[ext] : undefined;
  return audio && !/^(image|video)\//.test(type) ? audio : type || "application/octet-stream";
}
export const isMediaMime = (mime: string) => /^(image|video|audio)\//.test(mime);

/** Native multi-file picker for media. Returns null in browser preview (caller falls back to <input type=file>). */
export async function pickMediaFiles(): Promise<string[] | null> {
  if (!isTauri) return null;
  const res = await openDialog({
    multiple: true,
    title: "파일 가져오기",
    filters: [{ name: "이미지·영상·오디오", extensions: ["png", "jpg", "jpeg", "webp", "gif", "bmp", "mp4", "webm", "mov", ...Object.keys(AUDIO_MIME)] }],
  });
  if (!res) return [];
  return Array.isArray(res) ? res : [res];
}

/** Resolve an on-disk artifact path into a URL usable by <img>/<video>/<audio>. */
export function mediaSrc(filePath: string): string {
  if (isTauri) return convertFileSrc(filePath);
  return mock.media.get(filePath) ?? filePath;
}

export function errorText(err: unknown): string {
  if (typeof err === "string") return err;
  if (err instanceof Error) return err.message;
  if (err && typeof err === "object" && "message" in err) return String((err as { message: unknown }).message);
  try {
    return JSON.stringify(err);
  } catch {
    return String(err);
  }
}

export function blobToBase64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const s = String(reader.result ?? "");
      const i = s.indexOf(",");
      resolve(i >= 0 ? s.slice(i + 1) : s);
    };
    reader.onerror = () => reject(reader.error ?? new Error("파일을 읽지 못했습니다"));
    reader.readAsDataURL(blob);
  });
}

export function mediaKindForMime(mime: string): "image" | "video" | "audio" {
  return mime.startsWith("video/") ? "video" : mime.startsWith("audio/") ? "audio" : "image";
}

// ---------------------------------------------------------------------------
// In-memory browser preview backend (plain Vite, no Tauri)
// ---------------------------------------------------------------------------

type Listener = (payload: unknown) => void;

function uid(prefix: string) {
  return `${prefix}_${Math.random().toString(36).slice(2, 10)}${Date.now().toString(36).slice(-4)}`;
}

function clamp(v: number, lo: number, hi: number) {
  return Math.max(lo, Math.min(hi, v));
}

function cardSize(width: number, height: number) {
  const scale = width > 0 && height > 0 ? Math.sqrt(clamp(width / height, 0.25, 4)) : 1;
  const w = Math.round(330 * scale);
  const h = Math.round(330 / scale);
  return { w, h };
}

/** Card size of audio, as in the backend. */
const AUDIO_CARD = { width: 320, height: 112 };

function measureAudio(url: string): Promise<number | undefined> {
  return new Promise((resolve) => {
    const audio = new Audio();
    const done = () => {
      window.clearTimeout(timer);
      resolve(Number.isFinite(audio.duration) ? audio.duration : undefined);
    };
    const timer = window.setTimeout(done, 4000);
    audio.preload = "metadata";
    audio.onloadedmetadata = done;
    audio.onerror = done;
    audio.src = url;
  });
}

function measureMedia(url: string, kind: MediaKind): Promise<{ width: number; height: number }> {
  return new Promise((resolve) => {
    const fallback = { width: 1024, height: 1024 };
    const timer = window.setTimeout(() => resolve(fallback), 4000);
    if (kind === "video") {
      const v = document.createElement("video");
      v.preload = "metadata";
      v.onloadedmetadata = () => {
        window.clearTimeout(timer);
        resolve({ width: v.videoWidth || 1280, height: v.videoHeight || 720 });
      };
      v.onerror = () => {
        window.clearTimeout(timer);
        resolve({ width: 1280, height: 720 });
      };
      v.src = url;
      return;
    }
    const img = new Image();
    img.onload = () => {
      window.clearTimeout(timer);
      resolve({ width: img.naturalWidth || 1024, height: img.naturalHeight || 1024 });
    };
    img.onerror = () => {
      window.clearTimeout(timer);
      resolve(fallback);
    };
    img.src = url;
  });
}

function placeholderSvg(prompt: string, ratio: string): { url: string; width: number; height: number } {
  const [rw, rh] = ratio && ratio !== "auto" && ratio.includes(":") ? ratio.split(":").map(Number) : [1, 1];
  const width = 1024;
  const height = Math.round((1024 * (rh || 1)) / (rw || 1));
  const hue = Math.floor(Math.random() * 40) + 20;
  const safe = prompt.replace(/[<&>"]/g, " ").slice(0, 60);
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}">
<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="hsl(${hue},55%,22%)"/><stop offset="1" stop-color="hsl(${hue + 20},60%,55%)"/></linearGradient></defs>
<rect width="100%" height="100%" fill="url(#g)"/>
<circle cx="${width * 0.68}" cy="${height * 0.34}" r="${Math.min(width, height) * 0.12}" fill="hsl(${hue + 10},80%,78%)" opacity="0.85"/>
<path d="M0 ${height * 0.72} Q ${width * 0.3} ${height * 0.58} ${width * 0.55} ${height * 0.7} T ${width} ${height * 0.66} V ${height} H 0 Z" fill="hsl(${hue},40%,14%)" opacity="0.9"/>
<text x="48" y="${height - 56}" font-family="sans-serif" font-size="34" fill="#f5e6cf" opacity="0.85">${safe}</text>
</svg>`;
  return { url: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`, width, height };
}

type MockMarketplaceItem = Omit<MarketplaceItem, "installed" | "installedVersion" | "updateAvailable" | "managed">
  & { settingsSchema: PluginInfo["settingsSchema"] };

function mockMarketplaceItem(
  item: Pick<MarketplaceItem, "id" | "name" | "category" | "description" | "tags" | "requirements">
    & Partial<Pick<MarketplaceItem, "runtime">> & { settingsSchema?: PluginInfo["settingsSchema"] },
): MockMarketplaceItem {
  const subdir = `plugins/${item.id}`;
  return {
    version: "0.1.0", author: "Sietch", runtime: "stdio-jsonrpc", settingsSchema: [],
    homepage: `https://github.com/damagethundercat/sietch/tree/master/${subdir}`,
    platforms: ["windows", "macos", "linux"],
    source: { repo: "damagethundercat/sietch", gitRef: "master", subdir },
    ...item,
  };
}

/** Mirrors the official entries in plugins/marketplace.json for browser previews. */
const MOCK_MARKETPLACE: MockMarketplaceItem[] = [
  mockMarketplaceItem({
    id: "comfyui-headless", name: "ComfyUI 스튜디오", category: "engine",
    description: "로컬 ComfyUI 워크플로를 백그라운드에서 자동 관리하며 이미지·LoRA 생성을 통합 실행합니다.",
    tags: ["ComfyUI", "Anima", "LoRA", "이미지 생성"], requirements: ["ComfyUI"],
    settingsSchema: [
      { key: "serverUrl", kind: "text", label: "ComfyUI 서버 URL", defaultValue: "http://127.0.0.1:8188" },
      { key: "comfyDir", kind: "folder", label: "ComfyUI 폴더" },
      { key: "autoStart", kind: "boolean", label: "필요 시 자동 기동", defaultValue: true },
    ],
  }),
  mockMarketplaceItem({
    id: "local-inference", name: "로컬 추론 엔진", category: "engine",
    description: "로컬 이미지·영상 추론(SD.cpp, MiniMax H3 등)과 모델별 프롬프트 가이드를 제공합니다.",
    tags: ["로컬 엔진", "SD.cpp", "H3", "영상 생성"], requirements: ["로컬 추론 바이너리"],
    settingsSchema: [{ key: "modelsRoot", kind: "folder", label: "로컬 모델 폴더" }],
  }),
  mockMarketplaceItem({
    id: "shader-lab", name: "Shader Lab", category: "viewer", runtime: "ui-only",
    description: "에이전트가 작성한 실시간 GLSL 비주얼·피드백·인스턴싱을 60fps로 미리보는 셰이더 뷰어입니다.",
    tags: ["GLSL", "WebGL2", "실시간 비주얼"], requirements: [],
  }),
  mockMarketplaceItem({
    id: "blender-stage", name: "Blender Stage", category: "viewer",
    description: "에이전트가 구성한 Blender 3D 씬을 실시간 3D 뷰포트로 확인하고 Cycles·EEVEE로 렌더링합니다.",
    tags: ["3D", "Blender", "GLB", "Cycles"], requirements: ["Blender 4.0+"],
    settingsSchema: [
      { key: "blenderPath", kind: "path", label: "Blender 실행 파일 (자동 탐지)" },
      { key: "defaultSamples", kind: "number", label: "샘플", min: 4, max: 512, defaultValue: 32 },
    ],
  }),
  mockMarketplaceItem({
    id: "motion-timeline", name: "Motion Timeline", category: "viewer",
    description: "에이전트가 구성한 선언형 모션 그래픽과 멀티트랙 타임라인을 실시간 프리뷰하고 MP4로 렌더링합니다.",
    tags: ["모션 그래픽", "타임라인", "FFmpeg", "MP4"], requirements: ["FFmpeg"],
    settingsSchema: [{ key: "defaultFps", kind: "number", label: "기본 FPS", min: 12, max: 60, defaultValue: 30 }],
  }),
];

const MOCK_ENGINE = "local-inference";
function mockInstalledPlugin(item: MockMarketplaceItem, config: PluginInfo["config"] = {}): PluginInfo {
  const { id, name, version, description, platforms, settingsSchema } = item;
  const engine = id === MOCK_ENGINE;
  return {
    id, name, version, description, platforms, config, settingsSchema: structuredClone(settingsSchema),
    path: "C:\\Users\\preview\\.sietch\\plugins\\" + id, panels: [], enabled: true, supported: true, healthy: true,
    status: item.runtime === "ui-only" ? "idle" : "running", doctor: [], capabilities: engine ? ["generator"] : [],
    generators: engine ? [{
      modelId: id + ":sd-cpp", pluginId: id, generatorId: "sd-cpp", label: "SD.cpp",
      mediaKind: "image", supportsReferences: true, paramsSchema: [],
    }] : [],
    actions: engine ? ["list_profiles", "save_profile", "list_models", "list_loras", "list_samplers", "warm_server"]
      .map(id => ({ id, label: id, description: "SD.cpp 미리보기" })) : [],
    cardActions: engine ? [
      { id: `card-action:${id}:warm`, pluginId: id, actionId: "warm", label: "로컬 엔진 예열", icon: "play",
        targets: ["any"], multiSelect: true, mode: "action", backendAction: "warm_server" },
      { id: `card-action:${id}:variations`, pluginId: id, actionId: "variations", label: "변형 요청 작성", icon: "wand",
        targets: ["image"], multiSelect: true, mode: "prompt", promptTemplate: "{{label}} 등 {{count}}장을 바탕으로 변형 시안을 만들어줘." },
    ] : [],
    cardRenderers: engine ? [
      { id: `card-renderer:${id}:frame-info`, pluginId: id, rendererId: "frame-info", title: "프레임 정보", entry: "card.html",
        match: { mediaKinds: ["image"], mimeTypes: ["image/"] }, priority: 0, interactive: true },
    ] : [],
    slashCommands: engine ? [
      { id: `slash:${id}:film`, pluginId: id, commandId: "film", name: "film", label: "필름 톤 시안", argumentHint: "<분위기>", icon: "sparkles",
        description: "선택한 이미지를 필름 톤으로 다시 그립니다", mode: "prompt",
        promptTemplate: "{{selection}} 이미지를 필름 톤으로 다시 그려줘. 분위기: {{args}}" },
      { id: `slash:${id}:brief`, pluginId: id, commandId: "brief", name: "brief", label: "시안 브리프 작성", icon: "layers",
        description: "브리프 양식을 입력창에 채웁니다", mode: "prompt", autoSend: false,
        promptTemplate: "참조: {{selection}}\n목표: {{args}}\n피할 요소: " },
      { id: `slash:${id}:warm`, pluginId: id, commandId: "warm", name: "warm", label: "로컬 엔진 예열", icon: "play",
        description: "첫 생성이 빨라지도록 모델을 미리 올립니다", mode: "action", backendAction: "warm_server" },
    ] : [],
    composerControls: engine ? [
      { id: `composer-control:${id}:cinematic`, pluginId: id, controlId: "cinematic", label: "시네마틱", tooltip: "모든 요청에 시네마틱 조명 지시를 더합니다",
        icon: "sparkles", kind: "toggle", promptPrefix: "[스타일] 시네마틱 조명과 얕은 심도를 유지한다." },
      { id: `composer-control:${id}:ratio`, pluginId: id, controlId: "ratio", label: "화면비", tooltip: "생성 화면비", icon: "layers", kind: "select",
        defaultValue: "auto", options: [
          { value: "auto", label: "자동" },
          { value: "wide", label: "16:9", promptPrefix: "[화면비] 16:9 가로 구도로 만든다." },
          { value: "tall", label: "9:16", promptPrefix: "[화면비] 9:16 세로 구도로 만든다." },
        ] },
      { id: `composer-control:${id}:warm`, pluginId: id, controlId: "warm", label: "예열", tooltip: "로컬 엔진을 미리 준비합니다", icon: "play",
        kind: "action", backendAction: "warm_server" },
    ] : [],
    hooks: engine ? [
      { id: `hook:${id}:label`, pluginId: id, hookId: "label", event: "beforeCommit", action: "on_before_commit", mediaKinds: ["image"], timeoutMs: 1500 },
    ] : [],
    themes: engine ? [
      { id: `plugin:${id}:slate`, pluginId: id, themeId: "slate", label: "Slate", hint: "차분한 청회색", base: "dark", tokens: {
        "--color-band": "#171b20", "--color-sheet": "#101418", "--color-base": "#20262c", "--color-composer": "#20262c",
        "--color-line": "rgba(210,225,240,0.09)", "--color-fg-muted": "#a3adb8" } },
      { id: `plugin:${id}:linen`, pluginId: id, themeId: "linen", label: "Linen", hint: "따뜻한 종이", base: "light", tokens: {
        "--color-band": "#e9e6e0", "--color-sheet": "#f8f6f2", "--color-fg-muted": "#5c574e" },
        preview: { bg: "#e9e6e0", tile: "#f8f6f2", rim: "rgba(0,0,0,0.1)", ink: "rgba(60,54,44,0.4)" } },
    ] : [],
  };
}

/** A small widget page for browser previews, or its popover. It speaks the same messages as a real one. */
const mockWidgetHtml = (popover: boolean) => `<!doctype html><meta charset="utf-8"><style>
:root{color-scheme:dark}:root[data-theme=light]{color-scheme:light}
*{box-sizing:border-box}html,body{height:100%;margin:0}
body{font:11px var(--font-sans,sans-serif);color:var(--color-fg-soft,#ccc)}
button{font:inherit;color:inherit;background:none;border:0;cursor:pointer}
#widget{display:flex;width:100%;height:100%;align-items:center;justify-content:center;gap:6px;padding:0 8px;white-space:nowrap}
i{width:5px;height:5px;border-radius:50%;background:currentColor}
main{padding:14px;display:grid;gap:10px;line-height:18px}main button{justify-self:start;padding:3px 8px;border:.5px solid currentColor;border-radius:6px}
</style>${popover
  ? '<main><b id="name"></b><span id="space"></span><button id="run">상태 확인</button><output id="out"></output></main>'
  : '<button id="widget"><i></i><span id="name">…</span></button>'}<script>
const post = msg => parent.postMessage(msg, location.origin), $ = id => document.getElementById(id);
addEventListener("message", ({ data }) => {
  if (data.type === "sietch:context") {
    document.documentElement.dataset.theme = data.theme;
    for (const [key, value] of Object.entries(data.cssVars)) document.documentElement.style.setProperty(key, value);
    $("name").textContent = $("space") ? data.plugin.name : "미리보기 r" + (data.plugin.reloadSeq || 0);
    if ($("space")) $("space").textContent = data.spaceTitle || "";
  }
  if (data.type === "sietch:actionResult") $("out").textContent = data.ok ? JSON.stringify(data.data) : data.error;
});
if ($("run")) $("run").onclick = () => post({ type: "sietch:action", id: "status", action: "status" });
if ($("widget")) $("widget").onclick = () => post({ type: "sietch:widgetTogglePopover" });
addEventListener("keydown", e => { if (e.key === "Escape") post({ type: "sietch:widgetTogglePopover", open: false }); });
post({ type: "sietch:ready" });
<\/script>`;

/** A card page for browser previews: a badge, and composition guides once the card is interactive. Media stays the thumbnail below. */
const mockCardRendererHtml = `<!doctype html><meta charset="utf-8"><style>
:root{color-scheme:dark}:root[data-theme=light]{color-scheme:light}
*{box-sizing:border-box}html,body{height:100%;margin:0;overflow:hidden;background:transparent}
body{font:11px var(--font-sans,sans-serif);color:#fff}
#hud{position:absolute;left:8px;top:8px;display:flex;gap:4px}
#hud>*{height:20px;padding:0 6px;border:0;border-radius:4px;background:rgb(0 0 0/60%);color:inherit;font:inherit;line-height:20px}
button{cursor:pointer}#guides{display:none;position:absolute;inset:0}#guides.on{display:block}
#guides i{position:absolute;background:rgb(255 255 255/55%)}
</style><div id="guides"><i style="left:33.3%;width:1px;height:100%"></i><i style="left:66.6%;width:1px;height:100%"></i><i style="top:33.3%;height:1px;width:100%"></i><i style="top:66.6%;height:1px;width:100%"></i></div>
<div id="hud"><span id="info"></span><button id="grid">구도선</button><button id="run">예열</button></div><script>
const post = msg => parent.postMessage(msg, location.origin), $ = id => document.getElementById(id);
addEventListener("message", ({ data }) => {
  if (data.type === "sietch:context") {
    document.documentElement.dataset.theme = data.theme;
    for (const [key, value] of Object.entries(data.cssVars)) document.documentElement.style.setProperty(key, value);
    $("info").textContent = data.artifact.width + "×" + data.artifact.height + (data.selected ? " · 선택됨" : "");
  }
  if (data.type === "sietch:actionResult") post({ type: "sietch:toast", message: data.ok ? "예열을 마쳤습니다" : data.error, kind: data.ok ? "info" : "error" });
});
$("grid").onclick = () => $("guides").classList.toggle("on");
$("run").onclick = () => post({ type: "sietch:action", id: "warm", action: "warm_server" });
addEventListener("dblclick", () => post({ type: "sietch:openLightbox" }));
addEventListener("keydown", e => post({ type: "sietch:keydown", key: e.key, code: e.code, altKey: e.altKey, ctrlKey: e.ctrlKey, metaKey: e.metaKey, shiftKey: e.shiftKey }));
post({ type: "sietch:ready" });
<\/script>`;

const mockPrompt = (cwd: string) => `\x1b[36m${cwd.split(/[\\/]/).pop()}\x1b[0m \x1b[90m❯\x1b[0m `;

/** Skill files by relative path. `SKILL.md` is missing for a folder that is not a skill yet. */
type MockSkillFiles = Record<string, string>;

const mockSkillMd = (name: string, description: string, tags: string[], body: string) =>
  `---\nname: ${name}\ndescription: ${description}\ntags: [${tags.join(", ")}]\n---\n\n${body}\n`;

const mockGlobalSkills = (): [string, MockSkillFiles][] => [
  ["silver-gelatin-grade", {
    "SKILL.md": mockSkillMd("Silver Gelatin Grade", "은염 인화지 느낌의 깊은 흑백 톤으로 보정합니다", ["grade", "monochrome", "photo"],
      "# Silver Gelatin Grade\n\n1. 채도를 제거하고 중간 톤 대비를 올립니다.\n2. 암부는 완전한 검정 직전에서 멈춥니다.\n3. 하이라이트에 옅은 웜 톤을 더합니다."),
    "references/tone-curve.md": "# Tone curve\n\n0:6 · 64:48 · 128:132 · 192:208 · 255:248\n",
  }],
  ["storyboard-beats", {
    "SKILL.md": mockSkillMd("Storyboard Beats", "짧은 시놉시스를 6컷 스토리보드로 나눕니다", ["storyboard", "video"],
      "# Storyboard Beats\n\n컷마다 샷 크기, 카메라 움직임, 핵심 동작을 한 줄씩 적습니다."),
  }],
];

const mockSpaceSkills = (): [string, MockSkillFiles][] => [
  ["film-grain-35mm", {
    "SKILL.md": mockSkillMd("35mm Film Grain", "35mm 필름 그레인과 헐레이션을 자연스럽게 입힙니다", ["film", "texture", "photo"],
      "# 35mm Film Grain\n\n- 그레인은 중간 톤에서 가장 강하게 둡니다.\n- 헐레이션은 밝은 경계에만 적용합니다."),
    "scripts/grain.py": "# preview only\n",
  }],
  ["lookbook-draft", { "notes.txt": "SKILL.md 작성 전\n" }],
];

const MOCK_CORE_PROMPT = `You are the creative agent inside Sietch, a visual canvas workspace.
Work in the Space's scratch folder and put finished results on the canvas.
Use sietch-bridge for canvas and generation work. It handles auth and runId; never print the token.`;
const MOCK_BRIDGE_GUIDE = `sietch-bridge generate --prompt "..." --model MODEL | pending | progress | commit <path> | tools [id]
Before slow work create a pending card, then commit the result to it.`;

/** Pi is missing here, and so is every custom provider: the preview cannot look for programs. */
function mockAcpProviders(custom: AcpProviderSpec[]): AcpProviderStatus[] {
  const found = (id: string, name: string, command: string, args: string[], homepage: string, version?: string): AcpProviderStatus =>
    ({ spec: { id, name, command, args, env: {}, homepage, builtin: true }, available: !!version, version, resolvedPath: version && `/usr/local/bin/${command}` });
  return [
    found("opencode", "OpenCode", "opencode", ["acp"], "https://opencode.ai", "1.4.2"),
    found("pi", "Pi", "pi-acp", [], "https://github.com/badlogic/pi-mono"),
    found("gemini-cli", "Gemini CLI", "gemini", ["--experimental-acp"], "https://github.com/google-gemini/gemini-cli", "0.42.0"),
    ...custom.map((spec) => ({ spec, available: false })),
  ];
}
/** An ACP CLI signs in by itself, so it has no account, login or quota here. */
type AccountProvider = keyof ProviderAuthSnapshot;
function accountProvider(provider: AgentProvider): AccountProvider {
  if (provider === "acp") throw new Error("ACP 로그인은 각 CLI에서 관리합니다");
  return provider;
}

class MockBackend {
  media = new Map<string, string>();
  private selections = new Map<string, SelectionSnapshot>();
  private boards = new Map<string, SpaceBoard>();
  private updatedAt = new Map<string, string>();
  private listeners = new Map<string, Set<Listener>>();
  private settings: AppSettings = {
    spacesRoot: "/Users/creator/Sietch/Spaces",
    agyPath: "",
    agyModel: "gemini-4-neon",
    agyReasoningEffort: "medium",
    agyAccessMode: "auto",
    agyAvailable: true,
    agyVersion: "1.6.1 (preview)",
    agyModels: [
      ["gemini-4-neon", "Gemini 4 Neon"],
      ["claude-opus-5-5", "Claude Opus 5.5"],
      ["claude-sonnet-5-5", "Claude Sonnet 5.5"],
    ].map(([slug, displayName], i) => ({
      slug, displayName, defaultReasoningEffort: "medium",
      reasoningEfforts: i ? ["low", "medium", "high"] : ["low", "medium", "high", "xhigh"],
    })),
    codexPath: "",
    codexModel: "",
    codexReasoningEffort: "medium",
    codexAccessMode: "auto",
    codexFastMode: false,
    codexModels: ["GPT-6.3-Astra", "GPT-6.2-Sol", "GPT-6.1 Terra"].map((displayName, i) => ({
      displayName,
      slug: displayName.toLowerCase().replace(" ", "-"),
      defaultReasoningEffort: "medium",
      reasoningEfforts: ["low", "medium", "high", "xhigh", "max"].slice(0, 5 - i),
    })),
    geminiApiKeyConfigured: false,
    geminiApiKeyHint: null,
    openaiApiKeyConfigured: false,
    openaiApiKeyHint: null,
    codexAvailable: true,
    codexVersion: "codex-cli 0.150.0",
    claudePath: "",
    claudeModel: "opus",
    claudeReasoningEffort: "medium",
    claudeAccessMode: "auto",
    claudeFastMode: false,
    claudeModels: [
      { slug: "opus", displayName: "Claude Opus", defaultReasoningEffort: "medium", reasoningEfforts: ["low", "medium", "high", "xhigh", "max"] },
      { slug: "sonnet", displayName: "Claude Sonnet", defaultReasoningEffort: "medium", reasoningEfforts: ["low", "medium", "high", "xhigh", "max"] },
      { slug: "haiku", displayName: "Claude Haiku", defaultReasoningEffort: "medium", reasoningEfforts: ["low", "medium", "high"] },
    ],
    claudeAvailable: true,
    claudeVersion: "2.1.355 (Claude Code)",
    customAcpProviders: [],
    acpProviderId: "opencode",
    acpModel: "",
    acpAccessMode: "auto",
    acpReasoningEffort: "medium",
    acpProviders: mockAcpProviders([]),
    acpAvailable: true,
    accounts: [
      { id: "codex-default", provider: "codex", label: "기본 계정", isDefault: true, enabled: true },
      { id: "codex-a1b2c3d4", provider: "codex", label: "팀 계정", configDir: "C:\\Users\\preview\\.sietch\\accounts\\codex-a1b2c3d4", isDefault: false, enabled: true },
      { id: "claude-default", provider: "claude", label: "기본 계정", isDefault: true, enabled: true },
      { id: "antigravity-default", provider: "antigravity", label: "기본 계정", isDefault: true, enabled: true },
    ],
    agentProfiles: [],
    autoFailover: true,
    customHarnessPrompt: "",
    contextGuard: { ...DEFAULT_GUARD },
    harness: { ...DEFAULT_HARNESS },
  };
  /** Mirrors the backend's layers. Swarm shows without profiles too, so its modes can be tried here. */
  private harnessPreview({ provider, profileId, blindMode }: HarnessPreviewOptions, skills: SkillEntry[]): HarnessPreview {
    const harness: HarnessConfig = this.settings.harness!;
    const delegation = delegationMode(this.settings);
    const plugins = [...this.plugins.values()].filter((p) => p.enabled).map((p) => p.id);
    const usable = skills.filter((s) => s.enabled && s.hasSkillMd);
    const profile = this.settings.agentProfiles.find((p) => p.id === profileId);
    const layer = (id: HarnessLayer["id"], title: string, description: string, delivery: HarnessLayer["delivery"],
      content: string, on = true, configurable = false): HarnessLayer =>
      ({ id, title, description, delivery, content, configurable, enabled: on && !!content, chars: content.length, estTokens: estimateTokens(content) });
    const layers = [
      layer("core", "코어 지침", "Sietch 에이전트의 역할과 기본 규칙", "changed", harness.corePromptOverride || MOCK_CORE_PROMPT, true, true),
      layer("bridge", "브리지 가이드", "캔버스·생성 명령 사용법", "fresh", MOCK_BRIDGE_GUIDE, harness.includeBridgeGuide, true),
      layer("plugins", "플러그인", "사용 중인 플러그인 ID 목록", "changed",
        plugins.length ? `Plugins (details: sietch-bridge tools <id>): ${plugins.join(", ")}` : "", harness.includePlugins, true),
      layer("skills", "스킬", "스킬 이름만 알리고 본문은 필요할 때 조회", "on-demand",
        usable.length ? `Skills (read: sietch-bridge skill read <slug>): ${usable.map((s) => s.slug).join(", ")}` : "", harness.includeSkills, true),
      layer("swarm", "서브에이전트", "작업을 나눠 맡기는 스웜 명령", "fresh",
        delegation === "off" ? "" : delegation === "orchestrator"
          ? "Cross-provider worker profiles are available via sietch-bridge swarm profiles | spawn | status | wait | stop. Follow your role or custom instructions for delegation policy."
          : "Optional cross-provider workers are available via sietch-bridge swarm profiles | spawn | status | wait | stop.", delegation !== "off", true),
      layer("custom", "추가 지침", "모든 에이전트에 공통으로 더할 작업 지침", "changed", this.settings.customHarnessPrompt ?? "", true, true),
      layer("profile", "프로필 지침", "선택한 프로필의 역할 지침", "changed", profile?.systemPrompt ?? ""),
      layer("blind", "블라인드 모드", "캔버스 미디어와 프롬프트 숨김", "always",
        blindMode ? "BLIND MODE ACTIVE: Do not read or list canvas media, labels or generation prompts." : ""),
    ];
    const text = (id: HarnessLayer["id"]) => layers.filter((l) => l.id === id && l.enabled).map((l) => l.content);
    const renderedFresh = layers.filter((l) => l.enabled).map((l) => l.content).join("\n\n");
    const renderedResumed = ["Use sietch-bridge with the current SIETCH_RUN_ID.", ...text("blind")].join("\n\n");
    const on = harness.isolateCli;
    const inherited = "전역 지침·메모리·스킬·MCP를 CLI 설정 그대로 상속";
    return {
      freshChars: renderedFresh.length, freshEstTokens: estimateTokens(renderedFresh),
      resumedChars: renderedResumed.length, resumedEstTokens: estimateTokens(renderedResumed),
      defaultCorePrompt: MOCK_CORE_PROMPT, renderedFresh, renderedResumed, layers,
      isolation: ([
        { provider: "codex", isolated: on, summary: on ? "격리됨" : "전역 설정 상속", details: on ? ["전역 AGENTS.md 제외", "메모리·외부 스킬 비활성", "사용자 MCP 서버 제외"] : [inherited] },
        { provider: "claude", isolated: on, summary: on ? "격리됨" : "전역 설정 상속", details: on ? ["전역 CLAUDE.md·메모리 제외", "사용자 스킬 비활성", "사용자 MCP 서버 제외"] : [inherited] },
        { provider: "antigravity", isolated: true, summary: "기본 격리", details: ["ACP 세션은 Sietch가 전달한 컨텍스트만 사용"] },
      ] as HarnessPreview["isolation"]).filter((s) => !provider || s.provider === provider),
    };
  }
  /** Skills by root folder, then slug. */
  private skillRoots = new Map<string, Map<string, MockSkillFiles>>();
  /** Slugs turned off, by Space. */
  private disabledSkills = new Map<string, Set<string>>();
  private skillRoot(scope: SkillScope, dir?: string) {
    if (scope === "global") return "C:/Users/preview/.sietch/skills";
    if (!dir) throw new Error("Space 스킬에는 Space 경로가 필요합니다");
    return dir + "/.agents/skills";
  }
  private skillsIn(scope: SkillScope, dir?: string) {
    const root = this.skillRoot(scope, dir);
    let skills = this.skillRoots.get(root);
    if (!skills) this.skillRoots.set(root, (skills = new Map(scope === "global" ? mockGlobalSkills() : mockSpaceSkills())));
    return skills;
  }
  private skillDetail(scope: SkillScope, slug: string, dir?: string): SkillDetail {
    const files = this.skillsIn(scope, dir).get(slug);
    if (!files) throw new Error(`스킬을 찾을 수 없습니다: ${slug}`);
    const content = files["SKILL.md"] ?? "";
    const front = /^---\r?\n([\s\S]*?)\r?\n---/.exec(content)?.[1] ?? "";
    const field = (key: string) => new RegExp(`^${key}:[ \\t]*(.+)$`, "m").exec(front)?.[1].trim().replace(/^"(.*)"$/, "$1");
    const tags = field("tags")?.replace(/^\[|\]$/g, "").split(",").map((t) => t.trim()).filter(Boolean);
    // Only the supporting files, like the backend.
    const paths = Object.keys(files).filter((path) => path !== "SKILL.md").sort();
    return {
      entry: {
        slug, name: field("name") ?? slug, description: field("description"), tags, scope,
        path: `${this.skillRoot(scope, dir)}/${slug}`,
        hasSkillMd: "SKILL.md" in files,
        enabled: !dir || !this.disabledSkills.get(dir)?.has(slug),
        overridesGlobal: scope === "space" && this.skillsIn("global").has(slug),
        fileCount: paths.length,
      },
      content,
      files: paths,
    };
  }
  private putSkill(scope: SkillScope, slug: string, files: MockSkillFiles, dir?: string, overwrite = false) {
    if (!/^(?!\.)(?!.*\.\.)[\w.-]{1,64}$/.test(slug)) throw new Error(`사용할 수 없는 스킬 이름입니다: ${slug}`);
    const skills = this.skillsIn(scope, dir);
    if (skills.has(slug) && !overwrite) throw new Error(`이미 있는 스킬입니다: ${slug}`);
    skills.set(slug, { ...files });
    return this.skillDetail(scope, slug, dir);
  }
  /** The preview cannot read the source, so it imports one skill named after it. */
  private importSkill(scope: SkillScope, source: string, options?: { spaceDir?: string; overwrite?: boolean }) {
    const slug = source.replace(/[\\/]+$/, "").split(/[\\/]/).pop()!.replace(/\.git$/, "").toLowerCase().replace(/[^\w.-]+/g, "-");
    const content = mockSkillMd(slug, `${source}에서 가져온 미리보기용 스킬`, ["imported"], `# ${slug}`);
    return [this.putSkill(scope, slug, { "SKILL.md": content }, options?.spaceDir, options?.overwrite).entry];
  }
  /** Accounts other than the default ones, whose state lives in `auth`. */
  private extraAuth = new Map<string, ProviderAuthStatus>([
    ["codex-a1b2c3d4", { provider: "codex", loggedIn: true, method: "chatgpt", account: "team@example.com", plan: "team" }],
  ]);
  private account(id: string) {
    const account = this.settings.accounts.find((a) => a.id === id);
    if (!account) throw new Error("계정을 찾을 수 없습니다");
    return account;
  }
  private accountAuth({ id, provider, label }: ProviderAccount): ProviderAccountAuthStatus {
    const status = id === `${provider}-default` ? this.auth[accountProvider(provider)] : this.extraAuth.get(id) ?? { provider, loggedIn: false };
    return { ...status, accountId: id, label };
  }
  private setAccountAuth(id: string, loggedIn: boolean) {
    const account = this.account(id);
    const provider = accountProvider(account.provider);
    const status = loggedIn ? this.accounts[provider] : { provider, loggedIn };
    if (id === `${provider}-default`) this.auth[provider] = status;
    else this.extraAuth.set(id, status);
    return this.accountAuth(account);
  }
  private patchSettings(patch: Partial<AppSettings>) {
    Object.assign(this.settings, patch);
    return structuredClone(this.settings);
  }
  private readonly accounts: ProviderAuthSnapshot = {
    codex: { provider: "codex", loggedIn: true, method: "chatgpt", account: "you@example.com", plan: "plus" },
    antigravity: { provider: "antigravity", loggedIn: true, method: "google", account: "you@example.com" },
    claude: { provider: "claude", loggedIn: true, method: "claude.ai", account: "you@example.com", plan: "pro" },
  };
  private auth: ProviderAuthSnapshot = { ...this.accounts };
  private logs = new Map<string, RunLogEntry>();
  private cancelled = new Set<string>();
  /** Messages steered into a run, answered before its final reply. */
  private steered = new Map<string, string[]>();

  subscribe(event: string, cb: Listener): UnlistenFn {
    let set = this.listeners.get(event);
    if (!set) this.listeners.set(event, (set = new Set()));
    set.add(cb);
    return () => set!.delete(cb);
  }

  private async playSwarm(lead: RunLogEntry) {
    const { runId: parentRunId, spaceDir } = lead;
    const emit = (e: AgentEvent) => this.emit(AGENT_EVENT, e);
    const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
    const live = (log: RunLogEntry) => !this.cancelled.has(log.runId);
    const finish = (log: RunLogEntry) => {
      log.status = "done";
      log.finishedAt = new Date().toISOString();
      emit({ kind: "finished", runId: log.runId, threadId: log.threadId, accountId: log.accountId });
    };
    /** Streams a reply. False when the run was stopped on the way. */
    const say = async (log: RunLogEntry, text: string) => {
      for (const part of text.match(/.{1,6}/gs) ?? []) {
        if (!live(log)) return false;
        log.responseText += part;
        emit({ kind: "message_delta", runId: log.runId, text: part });
        await sleep(40);
      }
      if (!live(log)) return false;
      emit({ kind: "message_done", runId: log.runId, text });
      return true;
    };
    const think = (log: RunLogEntry, text: string) => {
      log.thinking.push(text);
      emit({ kind: "thinking", runId: log.runId, text });
    };
    const work = async (
      worker: { provider: AgentProvider; title: string; role: string; model: string },
      thought: string, steps: [string, string][], reply: string, artifactLabel?: string,
    ) => {
      const runId = uid("run");
      const log: RunLogEntry = {
        ...worker, runId, parentRunId, rootRunId: parentRunId, spaceDir, prompt: worker.title,
        selectedArtifactIds: [], selectedNoteIds: [], startedAt: new Date().toISOString(), status: "running",
        thinking: [], commands: [], committedArtifactIds: [], responseText: "",
      };
      this.logs.set(runId, log);
      emit({ kind: "started", runId, parentRunId, rootRunId: parentRunId, ...worker });
      await sleep(500);
      if (!live(log)) return;
      think(log, thought);
      for (const [i, [command, output]] of steps.entries()) {
        const id = `w${i}`;
        await sleep(400);
        if (!live(log)) return;
        emit({ kind: "command_start", runId, id, command });
        await sleep(1300);
        if (!live(log)) return;
        log.commands.push({ id, command, exitCode: 0, output });
        emit({ kind: "command_end", runId, id, command, exitCode: 0, output });
      }
      if (artifactLabel) {
        const pendingId = uid("pending");
        const method = "GLSL";
        emit({ kind: "artifact_pending", runId, spaceDir, parentIds: [], label: artifactLabel, method, stage: "draft", pendingId });
        await sleep(700);
        if (!live(log)) return;
        const ph = placeholderSvg(artifactLabel, "16:9");
        const artifact = await this.addArtifact(this.board(spaceDir), ph.url, "shader.png", "image/svg+xml", "image", {
          label: artifactLabel, parentIds: [], width: ph.width, height: ph.height,
          recipe: { createdBy: "agent", provider: worker.provider, runId, stage: "draft", prompt: worker.title, method },
        });
        log.committedArtifactIds.push(artifact.id);
        emit({ kind: "artifact_committed", runId, artifact, pendingId });
        emit({ kind: "artifact_pending_done", runId, pendingId, artifactId: artifact.id });
      }
      if (await say(log, reply)) finish(log);
    };

    think(lead, "작업을 두 서브에이전트에 분배합니다");
    await sleep(500);
    if (!live(lead)) return;
    await Promise.all([
      work({ provider: "codex", title: "쉐이더 코드 구현", role: "구현", model: "gpt-6.3-astra" }, "노이즈 함수와 색상 램프를 먼저 나눕니다.",
        [["Read shaders/base.glsl", "void main() {}"], ["Edit shaders/ripple.glsl", "1 file changed"], ["npm run check:shaders", "ok"]],
        "`ripple.glsl`에 **물결 쉐이더**를 구현했습니다.\n\n- 노이즈 2옥타브\n- 색상 램프 분리", "물결 쉐이더"),
      work({ provider: "claude", title: "UI 레이아웃 검수", role: "검수", model: "claude-opus-5-6" }, "좁은 폭에서 패널이 겹치는지 확인합니다.",
        [["Read src/layout.css", ".panel { min-width: 320px }"], ["Grep min-width src", "3 matches"]],
        "레이아웃을 검수했습니다. **320px** 폭에서도 겹치지 않습니다."),
    ]);
    if (!live(lead)) return;
    await sleep(400);
    const stopped = [...this.logs.values()].filter((l) => l.parentRunId === parentRunId && l.status === "cancelled").map((l) => l.title);
    const summary = stopped.length
      ? `중단된 작업(${stopped.join(", ")})을 빼고 결과를 정리했습니다.`
      : "두 서브에이전트의 결과를 합쳤습니다.\n\n- **쉐이더**: 물결 효과 구현 완료\n- **레이아웃**: 좁은 폭 검수 통과";
    if (await say(lead, summary)) finish(lead);
  }

  private emit(event: string, payload: unknown) {
    this.listeners.get(event)?.forEach((cb) => cb(payload));
  }

  private board(spaceDir: string): SpaceBoard {
    const b = this.boards.get(spaceDir);
    if (!b) throw new Error(`Space를 찾을 수 없습니다: ${spaceDir}`);
    return b;
  }

  private snapshot(b: SpaceBoard): SpaceBoard {
    return structuredClone(b);
  }

  private touch(b: SpaceBoard) {
    b.seq++;
    this.updatedAt.set(b.spaceDir, new Date().toISOString());
    this.emit(BOARD_CHANGED_EVENT, this.snapshot(b));
  }

  private placeBeside(b: SpaceBoard, parentIds: string[] | undefined, w: number): { x: number; y: number } {
    const parents = (parentIds ?? []).map((id) => b.artifacts.find((a) => a.id === id)).filter(Boolean) as CanvasArtifact[];
    if (parents.length) {
      const right = Math.max(...parents.map((p) => p.x + p.w));
      const top = Math.min(...parents.map((p) => p.y));
      let y = top;
      const x = right + 80;
      while (b.artifacts.some((a) => Math.abs(a.x - x) < w && Math.abs(a.y - y) < 120)) y += 140;
      return { x, y };
    }
    if (!b.artifacts.length && !b.notes.length) return { x: 0, y: 0 };
    const right = Math.max(...b.artifacts.map((a) => a.x + a.w), ...b.notes.map((n) => n.x + n.w));
    const top = Math.min(...b.artifacts.map((a) => a.y), ...b.notes.map((n) => n.y));
    return { x: right + 48, y: top };
  }

  private async addArtifact(
    b: SpaceBoard,
    url: string,
    filename: string,
    mimeType: string,
    mediaKind: MediaKind,
    opts: {
      x?: number;
      y?: number;
      parentIds?: string[];
      maskForId?: string;
      label?: string;
      recipe?: CanvasArtifact["recipe"];
      width?: number;
      height?: number;
    },
  ): Promise<CanvasArtifact> {
    const audio = mediaKind === "audio";
    const dims = audio ? AUDIO_CARD : opts.width && opts.height ? { width: opts.width, height: opts.height } : await measureMedia(url, mediaKind);
    const { w, h } = audio ? { w: dims.width, h: dims.height } : cardSize(dims.width, dims.height);
    const pos = opts.x !== undefined && opts.y !== undefined ? { x: opts.x, y: opts.y } : this.placeBeside(b, opts.parentIds, w);
    const id = uid("art");
    const filePath = `${b.assetsDir}/${id}-${filename}`;
    this.media.set(filePath, url);
    const art: CanvasArtifact = {
      id,
      filename,
      filePath,
      mimeType,
      mediaKind,
      width: dims.width,
      height: dims.height,
      x: pos.x,
      y: pos.y,
      w,
      h,
      parentIds: opts.parentIds ?? [],
      maskForId: opts.maskForId,
      durationSecs: audio ? await measureAudio(url) : undefined,
      label: opts.label,
      recipe: opts.recipe ?? { createdBy: "user" },
      createdAt: new Date().toISOString(),
    };
    b.artifacts.push(art);
    this.touch(b);
    return structuredClone(art);
  }

  private plugins = new Map<string, PluginInfo>([
    [MOCK_ENGINE, mockInstalledPlugin(MOCK_MARKETPLACE.find(item => item.id === MOCK_ENGINE)!)],
  ]);
  private managedPlugins = new Set([MOCK_ENGINE]);
  private profiles = new Map<string, Record<string, unknown>>();
  private defaults: Record<string, string> = {};
  private pluginJobs = new Map<string, string>();
  private plugin(id: string) {
    const plugin = this.plugins.get(id);
    if (!plugin) throw new Error("등록되지 않은 플러그인입니다.");
    return plugin;
  }

  private workspaces = new Map<string, SpaceWorkspacesState>();
  private panelStorage = new Map<string, Record<string, unknown>>();
  private storageKey = (dir: string, pluginId: string, scope: PanelStorageScope = "space") =>
    JSON.stringify([scope === "global" ? null : dir, pluginId]);
  private docs = new Map<string, Map<string, PluginDocSnapshot>>();
  private docRevision = 0;
  private pluginDocs(dir: string, pluginId: string) {
    const key = JSON.stringify([dir, pluginId]);
    let docs = this.docs.get(key);
    if (!docs) this.docs.set(key, (docs = new Map()));
    return docs;
  }

  private scratch = new Map<string, WorkspaceFileEntry[]>();
  /** Enough generated frames and clips to exercise paging, filtering and cleanup. */
  private scratchFiles(b: SpaceBoard): WorkspaceFileEntry[] {
    let files = this.scratch.get(b.spaceDir);
    if (files) return files;
    const image = placeholderSvg("미리보기", "1:1").url;
    const modifiedAt = new Date().toISOString();
    const add = (relativePath: string, mimeType: string, sizeBytes: number): WorkspaceFileEntry => {
      const filePath = `${b.scratchDir}/${relativePath}`;
      const isMedia = /^(image|video)\//.test(mimeType);
      if (isMedia) this.media.set(filePath, mimeType.startsWith("video/") ? "data:video/mp4;base64," : image);
      return { scope: "scratch", filePath, name: relativePath.split("/").pop()!, relativePath, modifiedAt, isMedia, mimeType, sizeBytes };
    };
    const number = (i: number) => String(i + 1).padStart(3, "0");
    files = [
      add("sample.png", "image/png", 4_200_000),
      add("sample.svg", "image/svg+xml", 1024),
      add("run.json", "application/json", 240),
      ...Array.from({ length: 24 }, (_, i) => add(`clips/take-${number(i)}.mp4`, "video/mp4", 148_000_000 + i * 1_000_000)),
      ...Array.from({ length: 120 }, (_, i) => add(`frames/frame-${number(i)}.svg`, "image/svg+xml", 1_400_000)),
      ...Array.from({ length: 6 }, (_, i) => add(`logs/render-${number(i)}.txt`, "text/plain", 18_000)),
    ];
    this.scratch.set(b.spaceDir, files);
    return files;
  }
  private mockSizes = new Map<string, number>();
  private clearedJobs = new Set<string>();
  private clearedThumbs = new Set<string>();
  private assetSize(a: CanvasArtifact) {
    return this.mockSizes.get(a.filePath) ?? this.media.get(a.filePath)?.length ?? 0;
  }

  private storageSummary(b: SpaceBoard): SpaceStorageSummary {
    const files = this.scratchFiles(b);
    const entries = new Map<string, SpaceStorageSummary["scratchEntries"][number]>();
    for (const f of files) {
      const name = f.relativePath.split("/")[0];
      const entry = entries.get(name)
        ?? { name, relativePath: name, isDir: name !== f.relativePath, sizeBytes: 0, fileCount: 0, modifiedAt: f.modifiedAt };
      entry.sizeBytes += f.sizeBytes;
      entry.fileCount++;
      entries.set(name, entry);
    }
    const scratchBytes = files.reduce((sum, f) => sum + f.sizeBytes, 0);
    const assetsBytes = b.artifacts.reduce((sum, a) => sum + this.assetSize(a), 0);
    const compressibleAssets: CompressibleAsset[] = [];
    for (const a of b.artifacts) {
      const sizeBytes = this.assetSize(a);
      const image = a.mediaKind === "image" && !a.maskForId && /[.](png|bmp|tiff?)$/i.test(a.filename) && sizeBytes >= 524288;
      const video = a.mediaKind === "video" && /[.](mp4|mov|webm|mkv)$/i.test(a.filename) && sizeBytes >= 3145728;
      if (image || video) compressibleAssets.push({
        artifactId: a.id, filename: a.filename, width: a.width, height: a.height, sizeBytes,
        mediaKind: image ? "image" : "video", estimatedSavedBytes: Math.floor(sizeBytes * (image ? .65 : .45)),
      });
    }
    const duplicates = files.filter(f => f.isMedia && b.artifacts.some(a =>
      this.assetSize(a) === f.sizeBytes && this.media.get(a.filePath) === this.media.get(f.filePath)));
    const pluginJobsCount = this.clearedJobs.has(b.spaceDir) ? 0 : 2;
    const pluginJobsBytes = pluginJobsCount * 8000000;
    const orphanThumbsCount = this.clearedThumbs.has(b.spaceDir) ? 0 : 4;
    const thumbsCount = orphanThumbsCount + b.artifacts.length;
    const thumbsBytes = thumbsCount * 64000;
    const runsBytes = 48_000;
    return {
      spaceDir: b.spaceDir, totalBytes: scratchBytes + pluginJobsBytes + assetsBytes + runsBytes + thumbsBytes,
      scratchBytes: scratchBytes + pluginJobsBytes, assetsBytes, runsBytes, pluginJobsCount, pluginJobsBytes,
      thumbsBytes, thumbsCount, orphanThumbsCount, orphanThumbsBytes: orphanThumbsCount * 64000,
      duplicateScratchPaths: duplicates.map(f => f.relativePath),
      duplicateScratchBytes: duplicates.reduce((sum, f) => sum + f.sizeBytes, 0),
      compressibleAssets: compressibleAssets.sort((a, b) => b.sizeBytes - a.sizeBytes),
      scratchCount: files.length, assetsCount: b.artifacts.length,
      scratchEntries: [...entries.values()].sort((a, z) => z.sizeBytes - a.sizeBytes),
    };
  }

  private terminals = new Map<string, { cwd: string; line: string }>();
  private print(id: string, data: string) {
    this.emit("sietch:terminal-data", { id, data } satisfies TerminalDataEvent);
  }
  /** A line editor with a few commands, enough to try the terminal tile without a real shell. */
  private typeInto(id: string, term: { cwd: string; line: string }, data: string) {
    // Arrow and function keys have no meaning here.
    for (const ch of data.replace(/\x1b(\[[0-9;?]*[ -/]*[@-~]|O.|.)?/g, "")) {
      if (ch === "\r") {
        const [name = "", ...args] = term.line.trim().split(/\s+/);
        term.line = "";
        this.print(id, "\r\n");
        if (name === "exit") {
          this.terminals.delete(id);
          this.emit("sietch:terminal-exit", { id, exitCode: Number(args[0]) || 0 } satisfies TerminalExitEvent);
          return;
        }
        const output: Record<string, string> = {
          "": "", pwd: term.cwd, echo: args.join(" "), clear: "\x1b[2J\x1b[3J\x1b[H",
          ls: "\x1b[34massets\x1b[0m  \x1b[34mruns\x1b[0m  \x1b[34mscratch\x1b[0m  board.json  sessions.json",
        };
        const text = Object.hasOwn(output, name) ? output[name] : `\x1b[31m${name}: 명령을 찾을 수 없습니다\x1b[0m`;
        this.print(id, (text && name !== "clear" ? text + "\r\n" : text) + mockPrompt(term.cwd));
      } else if (ch === "\x03") {
        term.line = "";
        this.print(id, "^C\r\n" + mockPrompt(term.cwd));
      } else if (ch === "\x7f") {
        const chars = [...term.line];
        const last = chars.pop();
        if (last === undefined) continue;
        term.line = chars.join("");
        // Hangul and other wide characters take two cells.
        this.print(id, last.charCodeAt(0) > 0x10ff ? "\b\b  \b\b" : "\b \b");
      } else if (ch >= " ") {
        term.line += ch;
        this.print(id, ch);
      }
    }
  }

  private savePlugin(plugin: PluginInfo) {
    this.plugins.set(plugin.id, plugin);
    this.emit("sietch:plugins-changed", structuredClone([...this.plugins.values()]));
    return structuredClone(plugin);
  }

  api: SietchApi = {
    getPluginPanelUrl: async (plugin, panel) => new URL(`/plugin-ui/mock/${plugin}/${panel}/index.html`, location.origin).href,
    getPluginPanelSession: async (plugin, panel) => {
      const at = (path: string) => new URL(path, location.origin).href;
      return {
        panelUrl: await this.api.getPluginPanelUrl(plugin, panel),
        mediaBaseUrl: at("/plugin-media/mock"),
        commitUrl: at("/plugin-commit/mock"),
        snapshotUrl: at("/plugin-snapshot/mock"),
      };
    },
    getPluginWidgetUrl: async (pluginId, widgetId, popover = false) => {
      const widget = this.plugin(pluginId).widgets?.find((w) => w.widgetId === widgetId);
      if (!widget || (popover && !widget.popover)) throw new Error("사용할 수 없는 위젯입니다.");
      return URL.createObjectURL(new Blob([mockWidgetHtml(popover)], { type: "text/html" }));
    },
    getPluginCardRendererSession: async (pluginId, rendererId) => {
      const plugin = this.plugin(pluginId);
      if (!plugin.enabled || !plugin.cardRenderers?.some((r) => r.rendererId === rendererId)) throw new Error("사용할 수 없는 카드 렌더러입니다.");
      return {
        rendererUrl: URL.createObjectURL(new Blob([mockCardRendererHtml], { type: "text/html" })),
        mediaBaseUrl: new URL("/plugin-media/mock", location.origin).href,
      };
    },
    getPanelStorage: async (dir, pluginId, scope) => structuredClone(this.panelStorage.get(this.storageKey(dir, pluginId, scope)) ?? {}),
    setPanelStorage: async (dir, pluginId, key, value, scope) => {
      const id = this.storageKey(dir, pluginId, scope);
      const values = { ...this.panelStorage.get(id) };
      if (value == null) delete values[key];
      else values[key] = structuredClone(value);
      this.panelStorage.set(id, values);
    },
    listPluginDocs: async (dir, pluginId) => [...this.pluginDocs(dir, pluginId).keys()].sort(),
    readPluginDoc: async (dir, pluginId, path) => {
      const doc = this.pluginDocs(dir, pluginId).get(path);
      return doc ? { ...doc } : null;
    },
    writePluginDoc: async (dir, pluginId, path, content, expectedRevision) => {
      const docs = this.pluginDocs(dir, pluginId);
      if (expectedRevision !== undefined && docs.get(path)?.revision !== expectedRevision) throw new Error("문서가 이미 변경되었습니다.");
      const doc: PluginDocSnapshot = { pluginId, path, content, revision: `mock-${++this.docRevision}`, modifiedAt: new Date().toISOString() };
      docs.set(path, doc);
      this.emit("sietch:plugin-doc-changed", { spaceDir: dir, pluginId, path, content, revision: doc.revision } satisfies PluginDocChangedEvent);
      return { ...doc };
    },
    reportPanelDiagnostics: async () => {},
    watchSpaceDocs: async () => {},
    invokePluginAction: (...args) => this.api.runPluginAction(...args),
    listPlugins: async () => structuredClone([...this.plugins.values()]),
    installPlugin: async (path) => {
      const id = "preview-" + (path.split(/[\\/]/).filter(Boolean).pop() || "local");
      const options = ["필름", "수채화", "연필"].map(value => ({ value, label: value }));
      return this.savePlugin({
        id, path, panels: [], widgets: [{
          id: `widget:${id}:status`, pluginId: id, widgetId: "status", title: "미리보기 상태", entry: "widget.html",
          slot: "topbar-right", width: 104, popover: { entry: "popover.html", width: 240, height: 160 },
        }],
        name: "로컬 생성기 · " + id, version: "1.0", description: "브라우저 미리보기용 모의 플러그인",
        status: "running", supported: true, enabled: true, healthy: true, platforms: [], capabilities: ["generator"],
        config: {}, settingsSchema: [
          { key: "binary", kind: "path", label: "실행 파일" },
          { key: "models", kind: "folder", label: "모델 폴더" },
          { key: "gpu", kind: "boolean", label: "GPU 사용", defaultValue: true },
        ],
        doctor: [{ name: "실행 환경", ok: true, detail: "미리보기 모드" }],
        actions: [{ id: "status", label: "상태 확인", description: "생성기 상태 확인" }],
        generators: [{
          modelId: id + ":image", pluginId: id, generatorId: "image", label: "로컬 이미지 · " + id,
          mediaKind: "image", supportsReferences: true, paramsSchema: [
            { key: "checkpoint", kind: "select", label: "체크포인트", options, defaultValue: "필름" },
            { key: "steps", kind: "number", label: "스텝", min: 1, max: 100, step: 1, defaultValue: 20 },
            { key: "negative", kind: "text", label: "제외할 요소" },
            { key: "fast", kind: "boolean", label: "빠른 생성" },
            { key: "loras", kind: "loras", label: "LoRA", options },
          ],
        }],
      });
    },
    listMarketplacePlugins: async ({ registryUrl } = {}) => structuredClone({
      registryUrl: registryUrl ?? "https://raw.githubusercontent.com/damagethundercat/sietch/master/plugins/marketplace.json",
      updatedAt: "2026-12-23T00:00:00Z",
      offlineFallback: false,
      items: MOCK_MARKETPLACE.map(({ settingsSchema: _, ...item }) => {
        const installedVersion = this.plugins.get(item.id)?.version;
        return {
          ...item, installed: installedVersion !== undefined, installedVersion,
          updateAvailable: installedVersion !== undefined && installedVersion !== item.version,
          managed: this.managedPlugins.has(item.id),
        };
      }),
    }),
    installMarketplacePlugin: async itemId => {
      const item = MOCK_MARKETPLACE.find(i => i.id === itemId);
      if (!item) throw new Error("마켓플레이스에 없는 플러그인입니다.");
      const steps = [["downloading", 25], ["extracting", 50], ["building", 75], ["registering", 95]] as const;
      for (const [stage, percent] of steps) {
        this.emit("sietch:marketplace-progress", { itemId, stage, percent, message: item.name } satisfies MarketplaceProgressEvent);
        await new Promise(resolve => setTimeout(resolve, 350));
      }
      this.managedPlugins.add(itemId);
      const plugin = this.savePlugin(mockInstalledPlugin(item, this.plugins.get(itemId)?.config));
      this.emit("sietch:marketplace-progress", { itemId, stage: "done", percent: 100, message: item.name } satisfies MarketplaceProgressEvent);
      return plugin;
    },
    uninstallMarketplacePlugin: id => this.api.removePlugin(id),
    removePlugin: async id => {
      this.plugins.delete(id);
      this.managedPlugins.delete(id);
      this.emit("sietch:plugins-changed", await this.api.listPlugins());
    },
    setPluginEnabled: async (id, enabled) => this.savePlugin({ ...this.plugin(id), enabled, status: enabled ? "running" : "disabled" }),
    diagnosePlugin: async id => {
      const plugin = this.plugin(id);
      if (plugin.status !== "running" || plugin.doctor.some(check => check.name === "ui-only")) {
        return this.api.reloadPlugin(id);
      }
      return this.savePlugin({ ...plugin });
    },
    reloadPlugin: async id => this.savePlugin({ ...this.plugin(id), reloadSeq: (this.plugin(id).reloadSeq ?? 0) + 1 }),
    updatePluginConfig: async (id, config) => this.savePlugin({ ...this.plugin(id), config }),
    getPluginLogs: async id => [this.plugin(id).name + " · " + (this.plugin(id).enabled ? "실행 중" : "비활성")],
    runPluginAction: async (id, action, params = {}) => {
      if (id === MOCK_ENGINE && this.plugin(id).enabled) {
        const page = (values: string[]) => ({
          items: values.map(value => ({ label: value, value })), total: values.length, returned: values.length, truncated: false,
        });
        switch (action) {
          case "list_profiles":
            return structuredClone({ profiles: [...this.profiles.values()], defaults: this.defaults });
          case "save_profile": {
            const name = typeof params.name === "string" ? params.name.trim() : "";
            if (!name) throw new Error("프로파일 이름을 입력하세요.");
            const saved = { ...params, name, generatorId: "sd-cpp" };
            this.profiles.set(name, structuredClone(saved));
            if (params.setDefault) this.defaults["sd-cpp"] = name;
            return structuredClone({ saved, defaults: this.defaults, refreshDescribe: true });
          }
          case "list_models":
            return { sdCpp: { checkpoints: page(["preview.safetensors"]), vaes: page([]), textEncoders: page([]) } };
          case "list_loras": return { sdCpp: page(["preview-lora.safetensors"]) };
          case "list_samplers": return { samplers: ["euler", "euler_a"], schedulers: ["discrete", "karras"] };
          case "warm_server": return { ready: true, mock: true };
        }
      }
      if (action !== "status") throw new Error("지원하지 않는 작업입니다.");
      return { status: this.plugin(id).status };
    },
    cancelPluginJob: async (id, jobId) => {
      if (this.pluginJobs.get(jobId) === id) this.pluginJobs.delete(jobId);
    },
    getSettings: async () => structuredClone(this.settings),
    updateSettings: async (u) => {
      const s = this.settings;
      s.agyPath = u.agyPath ?? s.agyPath;
      s.agyModel = u.agyModel ?? s.agyModel;
      s.agyReasoningEffort = u.agyReasoningEffort ?? s.agyReasoningEffort;
      s.agyAccessMode = u.agyAccessMode ?? s.agyAccessMode;
      s.claudePath = u.claudePath ?? s.claudePath;
      s.claudeModel = u.claudeModel ?? s.claudeModel;
      s.claudeReasoningEffort = u.claudeReasoningEffort ?? s.claudeReasoningEffort;
      s.claudeAccessMode = u.claudeAccessMode ?? s.claudeAccessMode;
      s.codexReasoningEffort = u.codexReasoningEffort ?? s.codexReasoningEffort;
      s.codexAccessMode = u.codexAccessMode ?? s.codexAccessMode;
      s.codexFastMode = u.codexFastMode ?? s.codexFastMode;
      s.claudeFastMode = u.claudeFastMode ?? s.claudeFastMode;
      if (u.customAcpProviders) {
        s.customAcpProviders = structuredClone(u.customAcpProviders);
        s.acpProviders = mockAcpProviders(s.customAcpProviders);
      }
      s.acpProviderId = u.acpProviderId ?? s.acpProviderId;
      s.acpModel = u.acpModel ?? s.acpModel;
      s.acpAccessMode = u.acpAccessMode ?? s.acpAccessMode;
      s.acpReasoningEffort = u.acpReasoningEffort ?? s.acpReasoningEffort;
      s.autoFailover = u.autoFailover ?? s.autoFailover;
      if (u.contextWindowOverrides) s.contextWindowOverrides = { ...u.contextWindowOverrides };
      if (u.customHarnessPrompt !== undefined) s.customHarnessPrompt = u.customHarnessPrompt.trim();
      if (u.contextGuard) s.contextGuard = { ...u.contextGuard };
      if (u.harness) s.harness = { ...u.harness, corePromptOverride: u.harness.corePromptOverride.trim() };
      if (u.defaultProfileId !== undefined) s.defaultProfileId = u.defaultProfileId || undefined;
      if (u.spacesRoot !== undefined) s.spacesRoot = u.spacesRoot;
      if (u.codexPath !== undefined) s.codexPath = u.codexPath;
      if (u.codexModel !== undefined) s.codexModel = u.codexModel;
      if (u.geminiApiKey !== undefined) {
        s.geminiApiKeyConfigured = u.geminiApiKey !== "";
        s.geminiApiKeyHint = u.geminiApiKey ? `••••${u.geminiApiKey.slice(-4)}` : null;
      }
      if (u.openaiApiKey !== undefined) {
        s.openaiApiKeyConfigured = u.openaiApiKey !== "";
        s.openaiApiKeyHint = u.openaiApiKey ? `sk-…${u.openaiApiKey.slice(-4)}` : null;
      }
      return structuredClone(s);
    },
    previewAgentHarness: async (opts = {}) => this.harnessPreview(opts, await this.api.listSkills(opts.spaceDir)),
    listSpaces: async () =>
      [...this.boards.values()]
        .map((b) => ({
          id: b.id,
          title: b.title,
          spaceDir: b.spaceDir,
          artifactCount: b.artifacts.length,
          updatedAt: this.updatedAt.get(b.spaceDir) ?? new Date().toISOString(),
        }))
        .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt)),
    createSpace: async (title, customDir) => {
      const id = uid("space");
      const spaceDir = customDir ?? `${this.settings.spacesRoot}/${title.replace(/[\\/:*?"<>|]/g, "_")}-${id.slice(-4)}`;
      const b: SpaceBoard = {
        id,
        title,
        spaceDir,
        scratchDir: `${spaceDir}/scratch`,
        assetsDir: `${spaceDir}/assets`,
        seq: 0,
        artifacts: [],
        notes: [],
      };
      this.boards.set(spaceDir, b);
      this.updatedAt.set(spaceDir, new Date().toISOString());
      return this.snapshot(b);
    },
    openSpace: async (spaceDir) => {
      if (!this.boards.has(spaceDir)) return this.api.createSpace(spaceDir.split(/[\\/]/).pop() || "Space", spaceDir);
      return this.snapshot(this.board(spaceDir));
    },
    renameSpace: async (spaceDir, title) => {
      const b = this.board(spaceDir);
      b.title = title;
      this.touch(b);
      return this.snapshot(b);
    },
    setSpaceLocalOnly: async (spaceDir, localOnly) => {
      const b = this.board(spaceDir);
      b.localOnly = localOnly;
      this.touch(b);
      return this.snapshot(b);
    },
    getBoard: async (spaceDir) => this.snapshot(this.board(spaceDir)),
    listWorkspaceFiles: async (dir) => {
      const b = this.board(dir);
      return [
        ...this.scratchFiles(b),
        ...b.artifacts.map((a) => ({
          scope: "assets" as const,
          filePath: a.filePath,
          name: a.filename,
          relativePath: a.filename,
          modifiedAt: a.createdAt,
          isMedia: true,
          mimeType: a.mimeType,
          sizeBytes: this.assetSize(a),
        })),
      ];
    },
    getSpaceStorageSummary: async (dir) => this.storageSummary(this.board(dir)),
    cleanupSpaceCaches: async (dir, options) => {
      const board = this.board(dir);
      if (options.clearPluginJobs) this.clearedJobs.add(dir);
      if (options.pruneOrphanThumbs) this.clearedThumbs.add(dir);
      if (options.removeDuplicateScratch) {
        const paths = new Set(this.storageSummary(board).duplicateScratchPaths);
        this.scratch.set(dir, this.scratchFiles(board).filter(f => !paths.has(f.relativePath)));
      }
      return this.storageSummary(board);
    },
    compressSpaceAssets: async (dir, request) => {
      const b = this.board(dir);
      const ids = new Set(request.artifactIds);
      const chosen = this.storageSummary(b).compressibleAssets.filter(a => ids.has(a.artifactId));
      let bytesBefore = 0, savedBytes = 0;
      for (const item of chosen) {
        const a = b.artifacts.find(a => a.id === item.artifactId)!;
        const video = item.mediaKind === "video";
        const saved = !video && request.imageMode === "webp_lossless" ? Math.floor(item.sizeBytes * .2) : item.estimatedSavedBytes;
        bytesBefore += item.sizeBytes;
        savedBytes += saved;
        const old = a.filePath;
        a.filename = uid("compressed") + (video ? ".mp4" : ".webp");
        a.filePath = b.assetsDir + "/" + a.filename;
        a.mimeType = video ? "video/mp4" : "image/webp";
        this.media.set(a.filePath, this.media.get(old)!);
        this.media.delete(old);
        this.mockSizes.delete(old);
        this.mockSizes.set(a.filePath, item.sizeBytes - saved);
      }
      if (chosen.length) this.touch(b);
      return { processed: ids.size, compressed: chosen.length, skipped: ids.size - chosen.length, errors: [],
        bytesBefore, bytesAfter: bytesBefore - savedBytes, savedBytes, summary: this.storageSummary(b) };
    },
    deleteScratchPaths: async (dir, relativePaths) => {
      const b = this.board(dir);
      const kept = this.scratchFiles(b).filter((f) => !relativePaths.some((p) => f.relativePath === p || f.relativePath.startsWith(p + "/")));
      this.scratch.set(dir, kept);
      return this.storageSummary(b);
    },
    importFiles: async (dir, paths, x, y) =>
      Promise.all(
        paths.map(async (path) => {
          const b = this.board(dir);
          const url = this.media.get(path);
          const file = this.scratchFiles(b).find((f) => f.filePath === path);
          if (!url || !file) throw new Error("파일을 찾을 수 없습니다");
          const art = await this.addArtifact(b, url, file.name, file.mimeType, mediaKindForMime(file.mimeType), { x, y });
          this.mockSizes.set(art.filePath, file.sizeBytes);
          return art;
        }),
      ),
    importBytes: async (a) => {
      const b = this.board(a.spaceDir);
      const url = `data:${a.mimeType};base64,${a.bytesBase64}`;
      const kind = a.mediaKind ?? mediaKindForMime(a.mimeType);
      return this.addArtifact(b, url, a.filename, a.mimeType, kind, {
        x: a.x,
        y: a.y,
        parentIds: a.parentIds,
        maskForId: a.maskForId,
        label: a.label,
      });
    },
    moveArtifacts: async (spaceDir, moves) => {
      const b = this.board(spaceDir);
      for (const m of moves) {
        const a = b.artifacts.find((x) => x.id === m.id);
        if (!a) continue;
        a.x = m.x;
        a.y = m.y;
        if (m.w !== undefined) a.w = m.w;
        if (m.h !== undefined) a.h = m.h;
      }
      this.touch(b);
      return this.snapshot(b);
    },
    deleteArtifacts: async (spaceDir, ids) => {
      const b = this.board(spaceDir);
      const set = new Set(ids);
      b.artifacts = b.artifacts.filter((a) => !set.has(a.id));
      this.touch(b);
      return this.snapshot(b);
    },
    upsertNote: async (a) => {
      const b = this.board(a.spaceDir);
      let n = a.id ? b.notes.find((x) => x.id === a.id) : undefined;
      if (n) {
        Object.assign(n, { text: a.text, x: a.x, y: a.y, w: a.w ?? n.w, h: a.h ?? n.h });
      } else {
        n = { id: uid("note"), text: a.text, x: a.x, y: a.y, w: a.w ?? 240, h: a.h ?? 160, createdAt: new Date().toISOString() };
        b.notes.push(n);
      }
      this.touch(b);
      return { ...n };
    },
    moveNotes: async (spaceDir, moves) => {
      const b = this.board(spaceDir);
      for (const m of moves) {
        const n = b.notes.find((x) => x.id === m.id);
        if (!n) continue;
        n.x = m.x;
        n.y = m.y;
        if (m.w !== undefined) n.w = m.w;
        if (m.h !== undefined) n.h = m.h;
      }
      this.touch(b);
      return this.snapshot(b);
    },
    deleteNotes: async (spaceDir, ids) => {
      const b = this.board(spaceDir);
      const set = new Set(ids);
      b.notes = b.notes.filter((n) => !set.has(n.id));
      this.touch(b);
      return this.snapshot(b);
    },
    upsertSection: async ({ spaceDir, id, ...fields }) => {
      const b = this.board(spaceDir);
      const sections = (b.sections ??= []);
      let section = sections.find((s) => s.id === id);
      if (section) Object.assign(section, fields);
      else {
        section = { ...fields, id: id ?? uid("section"), createdAt: new Date().toISOString() };
        sections.push(section);
      }
      this.touch(b);
      return { ...section };
    },
    moveSections: async (spaceDir, moves) => {
      const b = this.board(spaceDir);
      for (const { id, x, y, w, h } of moves) {
        const s = b.sections?.find((item) => item.id === id);
        if (s) Object.assign(s, { x, y, w: w ?? s.w, h: h ?? s.h });
      }
      this.touch(b);
      return this.snapshot(b);
    },
    deleteSections: async (spaceDir, ids) => {
      const b = this.board(spaceDir);
      b.sections = b.sections?.filter((s) => !ids.includes(s.id));
      this.touch(b);
      return this.snapshot(b);
    },
    syncSelection: async (spaceDir, selection) => {
      this.selections.set(spaceDir, selection);
      this.emit("sietch:selection-changed", { spaceDir, selection });
    },
    getSelection: async (dir) => this.selections.get(dir) ?? { artifactIds: [], noteIds: [] },
    openPanelWindow: async () => {
      throw new Error("별도 창 분리는 데스크톱 앱에서 지원됩니다");
    },
    closePanelWindow: async () => {},
    broadcastActiveSpace: async (spaceDir) => this.emit("sietch:space-changed", { spaceDir }),
    broadcastFocusArtifact: async (spaceDir, artifactId) => this.emit("sietch:focus-artifact", { spaceDir, artifactId }),
    generateImage: async (a) => {
      if (this.board(a.spaceDir).localOnly && !a.modelId.includes(":")) throw new Error("로컬 전용 Space에서는 클라우드 모델을 사용할 수 없습니다");
      const pluginId = a.modelId.includes(":") ? a.modelId.split(":")[0] : undefined;
      if (pluginId) {
        const plugin = this.plugin(pluginId);
        if (!plugin.enabled || !plugin.generators.some(g => g.modelId === a.modelId)) throw new Error("사용할 수 없는 생성기입니다.");
        const jobId = a.jobId ?? crypto.randomUUID();
        this.pluginJobs.set(jobId, pluginId);
        this.emit("sietch:gpu-busy", { busy: true, resourceGroup: "gpu-vram", ownerPluginId: pluginId } satisfies GpuBusyEvent);
        try {
          for (let percent = 0; percent <= 100; percent += 10) {
            await new Promise(resolve => setTimeout(resolve, 250));
            if (!this.pluginJobs.has(jobId)) throw new Error("생성을 취소했습니다.");
            this.emit("sietch:plugin-progress", { pluginId, jobId, spaceDir: a.spaceDir, percent,
              stage: "미리보기", message: "이미지 생성 중",
              previewPath: percent === 40 ? placeholderSvg(a.prompt, "auto").url : undefined } satisfies PluginProgressEvent);
          }
        } finally {
          this.pluginJobs.delete(jobId);
          this.emit("sietch:gpu-busy", { busy: false, resourceGroup: "gpu-vram" } satisfies GpuBusyEvent);
        }
      } else await new Promise((r) => setTimeout(r, 1400));
      const b = this.board(a.spaceDir);
      const ph = placeholderSvg(a.prompt, a.aspectRatio ?? "auto");
      return this.addArtifact(b, ph.url, "generated.svg", "image/svg+xml", "image", {
        x: a.targetX,
        y: a.targetY,
        parentIds: a.parentIds,
        width: ph.width,
        height: ph.height,
        recipe: { createdBy: "user", model: a.modelId, pluginId, jobId: a.jobId, params: a.params,
          checkpoint: typeof a.params?.checkpoint === "string" ? a.params.checkpoint : undefined,
          steps: typeof a.params?.steps === "number" ? a.params.steps : undefined,
          loras: Array.isArray(a.params?.loras) ? a.params.loras : undefined, prompt: a.prompt, aspectRatio: a.aspectRatio, imageSize: a.imageSize,
          method: pluginId && "Local · 미리보기",
          metadata: pluginId ? { recipe: "ANIMA", sampler: "er_sde_cns", scheduler: "sgm_uniform", batchCount: 1, batchIndex: 0, outputCount: 1, promptId: a.jobId } : undefined },
      });
    },
    listRunLogs: async (dir) => structuredClone([...this.logs.values()].filter(r => r.spaceDir === dir).reverse().slice(0, 50)),
    getRunLog: async (dir, id) => {
      const log = this.logs.get(id);
      if (!log || log.spaceDir !== dir) throw new Error("실행 기록을 찾을 수 없습니다");
      return structuredClone(log);
    },
    getSessions: async (dir) => {
      try {
        const raw = localStorage.getItem("sietch.mockSessions." + dir);
        return raw ? JSON.parse(raw) : null;
      } catch {
        return null;
      }
    },
    saveSessions: async (dir, data) => {
      try {
        localStorage.setItem("sietch.mockSessions." + dir, JSON.stringify(data));
      } catch {
        /* ignore quota errors in preview */
      }
    },
    generateSessionTitle: async (dir, _provider, prompt) => {
      if (this.board(dir).localOnly) throw new Error("로컬 전용 Space에서는 제목을 생성할 수 없습니다");
      if (this.settings.harness?.autoAiTitle) await new Promise((resolve) => setTimeout(resolve, 600));
      const words = prompt.replace(/@\w+\S*/g, "").trim().split(/\s+/).filter(Boolean).slice(0, 3).join(" ");
      return `${words || "캔버스"} 작업`;
    },
    getWorkspaces: async (dir) => structuredClone(this.workspaces.get(dir) ?? null),
    saveWorkspaces: async (dir, data) => {
      this.workspaces.set(dir, structuredClone(data));
    },
    listSpaceSkills: async (dir) => [
      { name: "color-grading", path: dir + "/.agents/skills/color-grading", hasSkillMd: true, description: "톤과 색감을 맞추는 미리보기용 스킬" },
      { name: "storyboard", path: dir + "/.agents/skills/storyboard", hasSkillMd: false },
    ],
    openSpaceSkillsFolder: async (dir) => dir + "/.agents/skills",
    listSkills: async (dir) => {
      const own = dir ? this.skillsIn("space", dir) : new Map<string, MockSkillFiles>();
      // A Space skill replaces the global one of the same name.
      return [
        ...[...own.keys()].map((slug) => this.skillDetail("space", slug, dir).entry),
        ...[...this.skillsIn("global").keys()].filter((slug) => !own.has(slug)).map((slug) => this.skillDetail("global", slug, dir).entry),
      ].sort((a, b) => a.slug.localeCompare(b.slug));
    },
    readSkill: async (slug, { spaceDir, scope } = {}) =>
      this.skillDetail(scope ?? (spaceDir && this.skillsIn("space", spaceDir).has(slug) ? "space" : "global"), slug, spaceDir),
    saveSkill: async (scope, slug, content, spaceDir) =>
      this.putSkill(scope, slug, { ...this.skillsIn(scope, spaceDir).get(slug), "SKILL.md": content }, spaceDir, true),
    deleteSkill: async (scope, slug, spaceDir) => {
      if (!this.skillsIn(scope, spaceDir).delete(slug)) throw new Error(`스킬을 찾을 수 없습니다: ${slug}`);
    },
    copySkill: async (dir, from, to, slug, overwrite) => {
      const files = this.skillsIn(from, dir).get(slug);
      if (!files) throw new Error(`스킬을 찾을 수 없습니다: ${slug}`);
      return this.putSkill(to, slug, files, dir, overwrite).entry;
    },
    setSkillEnabled: async (dir, slug, enabled) => {
      const off = this.disabledSkills.get(dir) ?? new Set<string>();
      if (enabled) off.delete(slug);
      else off.add(slug);
      this.disabledSkills.set(dir, off);
    },
    importSkillsLocal: async (scope, sourceDir, options) => this.importSkill(scope, sourceDir, options),
    importSkillsGithub: async (scope, url, options) => {
      if (!/^https:\/\/github\.com\/[^/]+\/[^/]+/.test(url)) throw new Error("GitHub 저장소 주소가 아닙니다");
      return this.importSkill(scope, url, options);
    },
    listExternalSkillSources: async () => [
      { id: "claude", label: "Claude Code", path: "C:/Users/preview/.claude/skills", skillCount: 4 },
      { id: "codex", label: "Codex", path: "C:/Users/preview/.codex/skills", skillCount: 2 },
    ],
    openSkillsFolder: async (scope, { spaceDir, slug } = {}) => this.skillRoot(scope, spaceDir) + (slug ? `/${slug}` : ""),
    compactAgentThread: async (_, threadId) => ({ threadId, compacted: true }),
    runAgent: async (spaceDir, prompt, threadId, selection, options) => {
      if (this.board(spaceDir).localOnly) throw new Error("로컬 전용 Space에서는 외부 에이전트를 실행할 수 없습니다");
      const runId = uid("run");
      const provider = options?.provider ?? "codex";
      const accounts = this.settings.accounts.filter((a) => a.provider === provider);
      let accountId = options?.accountId ?? accounts.find((a) => a.isDefault)?.id;
      let thread = threadId ?? uid("thread");
      const log: RunLogEntry = {
        ...options, blindMode: options?.blindMode ?? false, provider, accountId, runId, spaceDir, prompt, threadId: thread,
        selectedArtifactIds: selection.artifactIds, selectedNoteIds: selection.noteIds,
        startedAt: new Date().toISOString(), status: "running", thinking: [], commands: [],
        committedArtifactIds: [], responseText: "",
      };
      this.logs.set(runId, log);
      const emit = (e: AgentEvent) => this.emit(AGENT_EVENT, e);
      const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
      void (async () => {
        const live = () => !this.cancelled.has(runId);
        this.emit(AGENT_EVENT, { kind: "started", runId, threadId: thread, accountId } satisfies AgentEvent);
        await sleep(300);
        if (!live()) return;
        // `스웜` in a prompt plays a lead with two parallel subagents.
        if (/스웜|swarm/i.test(prompt)) return this.playSwarm(log);
        // `한도` in a prompt plays a run that hits the quota of its account.
        if (prompt.includes("한도")) {
          const next = (options?.autoFailover ?? this.settings.autoFailover) && accounts.find((a) => a.enabled && a.id !== accountId);
          if (!next) {
            log.status = "error";
            emit({ kind: "error", runId, message: "사용 한도에 도달했습니다", errorKind: "quota" });
            return;
          }
          emit({ kind: "message_done", runId, text: `사용 한도에 도달해 **${next.label}** 계정으로 이어서 진행합니다.` });
          log.accountId = accountId = next.id;
          log.threadId = thread = uid("thread");
          emit({ kind: "thread", runId, threadId: thread, accountId });
        }
        log.thinking.push("선택한 자료와 캔버스 구성을 확인합니다.");
        if (log.provider === "claude") {
          // Claude streams its thinking in small pieces, the other CLIs send whole blocks.
          log.thinking[0] += " 배경과 인물의 톤을 비교합니다.\n\n시안을 먼저 만들고 최종본을 다듬습니다.";
          for (const text of log.thinking[0].match(/.{1,4}/gs) ?? []) emit({ kind: "thinking", runId, text, delta: true });
        } else emit({ kind: "thinking", runId, text: log.thinking[0] });
        if (prompt.includes("질문 카드")) {
          emit({ kind: "questions_asked", runId, id: uid("ask"), questions: [
            { question: "어떤 톤으로 만들까요?", options: ["따뜻한 필름 톤", "차가운 스튜디오 톤"] },
            { question: "필요한 비율을 모두 골라 주세요.", options: ["1:1", "16:9", "9:16"], multiSelect: true },
          ] });
        }
        const cmd = `curl -s "$SIETCH_API_URL/context"`;
        this.emit(AGENT_EVENT, { kind: "command_start", runId, id: "c1", command: cmd } satisfies AgentEvent);
        await sleep(700);
        if (!live()) return;
        const b = this.board(spaceDir);
        const command = { id: "c1", command: cmd, exitCode: 0, output: JSON.stringify({ ...selection, references: options?.references }, null, 2) };
        log.commands.push(command);
        emit({ kind: "command_end", runId, ...command });
        // Images the run looks at on the way. The last one is gone from the disk by the time it is shown.
        const frames = ["check-1.png", "check-2.png"].map((name) => `${b.scratchDir}/${name}`);
        for (const [i, path] of frames.entries()) this.media.set(path, placeholderSvg(`확인 ${i + 1}`, "1:1").url);
        // One of each step kind, a failure and an empty thought, as real runs send them.
        const steps: [string, number, string][] = [
          ["Read /Users/creator/Sietch/Spaces/lookbook/scratch/palette.json", 0, '{ "tone": "warm" }'],
          ["Edit scratch/compose.py", 0, "1 file changed"],
          [`Read ${frames[0]}`, 0, "image/svg+xml"],
          ["python scratch/preview.py", 0, `saved ${frames[1]}\nsaved scratch/deleted.png`],
          ["WebFetch", 0, "200 OK"],
          ["python scratch/compose.py --preview", 1, "ModuleNotFoundError: No module named 'cv2'"],
        ];
        for (const [i, [text, exitCode, output]] of steps.entries()) {
          const id = `s${i}`;
          emit({ kind: "command_start", runId, id, command: text });
          await sleep(120);
          if (!live()) return;
          log.commands.push({ id, command: text, exitCode, output });
          emit({ kind: "command_end", runId, id, command: text, exitCode, output });
          if (!i) emit({ kind: "thinking", runId, text: " \n" });
        }
        let parentIds = selection.artifactIds;
        let path = "";
        for (const stage of ["draft", "final"] as const) {
          const draft = stage === "draft";
          // Let the canvas receive the draft board before positioning its child.
          if (!draft) await sleep(32);
          if (!live()) return;
          const method = draft ? "API · Nano Banana 3" : "API · Nano Banana 3 + Python 합성";
          const label = draft ? "룩북 시안" : "룩북 최종본";
          const pendingId = uid("pending");
          emit({ kind: "artifact_pending", runId, spaceDir, parentIds, label, method, stage, pendingId });
          for (const percent of [20, 60, 90]) {
            await sleep(200);
            if (!live()) return;
            emit({ kind: "artifact_pending_progress", runId, pendingId, spaceDir, percent, stage: "render" });
          }
          const ph = placeholderSvg(label, "16:9");
          const artifact = await this.addArtifact(b, ph.url, draft ? "draft.png" : "lookbook.png", "image/svg+xml", "image", {
            label, parentIds, width: ph.width, height: ph.height,
            recipe: { createdBy: "agent", provider: log.provider, runId, stage, prompt, method, model: "Nano Banana 3",
              aspectRatio: "16:9", summary: draft ? "1차 시안 생성" : "배경 누끼 및 톤 보정 완료" },
          });
          log.committedArtifactIds.push(artifact.id);
          emit({ kind: "artifact_committed", runId, artifact, pendingId });
          emit({ kind: "artifact_pending_done", runId, pendingId, artifactId: artifact.id });
          parentIds = [artifact.id];
          path = encodeURI(artifact.filePath.replaceAll("\\", "/").replace(/^\/+/, "")).replaceAll("#", "%23");
        }
        for (const text of this.steered.get(runId) ?? []) emit({ kind: "message_done", runId, text: `추가 지시를 반영했습니다: ${text}` });
        this.steered.delete(runId);
        const reply = "### 주요 수정 사항\n- **배경**을 제거했습니다.\n- `Python`으로 톤을 보정했습니다.\n\n[lookbook.png](file:///" + path + ")";
        let acc = "";
        for (const ch of reply.match(/.{1,6}/gs) ?? []) {
          if (!live()) return;
          acc += ch;
          this.emit(AGENT_EVENT, { kind: "message_delta", runId, text: ch } satisfies AgentEvent);
          await sleep(28);
        }
        if (!live()) return;
        log.responseText = acc;
        log.status = "done";
        log.finishedAt = new Date().toISOString();
        this.emit(AGENT_EVENT, { kind: "message_done", runId, text: acc } satisfies AgentEvent);
        log.usage = { inputTokens: 83512, cachedInputTokens: 77660, outputTokens: 695, reasoningOutputTokens: 212, totalTokens: 84207, contextTokens: 114200, contextWindow: provider === "antigravity" ? 1_000_000 : 272_000 };
        this.emit(AGENT_EVENT, { kind: "finished", runId, threadId: thread, accountId, usage: log.usage } satisfies AgentEvent);
      })();
      return { runId };
    },
    steerAgent: async (runId, prompt) => {
      const log = this.logs.get(runId);
      await new Promise((r) => setTimeout(r, 80));
      if (!log || log.status !== "running") return { delivered: false, reason: "not_running" };
      this.steered.set(runId, [...(this.steered.get(runId) ?? []), prompt]);
      this.emit(AGENT_EVENT, { kind: "user_steered", runId, text: prompt } satisfies AgentEvent);
      return { delivered: true };
    },
    savePastedImage: async (spaceDir, mimeType, bytesBase64, filename) => {
      const b = this.board(spaceDir);
      if (!/^image\/(png|jpeg|webp|gif)$/.test(mimeType)) throw new Error("지원하지 않는 이미지 형식입니다");
      const relativePath = `${uid("pasted")}.${mimeType.slice(6).replace("jpeg", "jpg")}`;
      const filePath = `${b.scratchDir}/${relativePath}`;
      this.media.set(filePath, `data:${mimeType};base64,${bytesBase64}`);
      const entry: WorkspaceFileEntry = {
        scope: "scratch", filePath, name: filename || relativePath, relativePath, mimeType, isMedia: true,
        sizeBytes: Math.floor(bytesBase64.length * 0.75), modifiedAt: new Date().toISOString(),
      };
      this.scratch.set(spaceDir, [...this.scratchFiles(b), entry]);
      return entry;
    },
    getProviderUsage: async () => {
      const at = (h: number) => new Date(Date.now() + h * 3600_000).toISOString();
      const now = new Date().toISOString();
      const ifLoggedIn = (usage: ProviderUsage): ProviderUsage => this.auth[accountProvider(usage.provider)].loggedIn
        ? usage : { provider: usage.provider, status: "unavailable", windows: [], note: "로그인이 필요합니다" };
      return {
        codex: ifLoggedIn({
          provider: "codex", status: "available", plan: "plus", updatedAt: now,
          windows: [
            { id: "primary", label: "5시간 한도", windowMinutes: 300, usedPct: 38, remainingPct: 62, resetsAt: at(2.4) },
            { id: "secondary", label: "주간 한도", windowMinutes: 10080, usedPct: 71, remainingPct: 29, resetsAt: at(70) },
          ],
        }),
        antigravity: ifLoggedIn({
          provider: "antigravity", status: "available", updatedAt: now,
          windows: [
            { id: "gemini-5h", label: "Gemini · 5h", windowMinutes: 300, usedPct: 12, remainingPct: 88, resetsAt: at(4.1) },
            { id: "gemini-weekly", label: "Gemini · 주간", windowMinutes: 10080, usedPct: 94, remainingPct: 6, resetsAt: at(30) },
          ],
        }),
        claude: ifLoggedIn({
          provider: "claude", status: "available", plan: "pro", updatedAt: now,
          windows: [
            { id: "five_hour", label: "5시간 한도", windowMinutes: 300, usedPct: 24, remainingPct: 76, resetsAt: at(3.2) },
            { id: "seven_day", label: "주간 한도", windowMinutes: 10080, usedPct: 45, remainingPct: 55, resetsAt: at(96) },
          ],
        }),
      } satisfies UsageSnapshot;
    },
    listAcpProviders: async () => {
      await new Promise((r) => setTimeout(r, 400));
      return mockAcpProviders(this.settings.customAcpProviders ?? []);
    },
    getProviderAuth: async () => ({ ...this.auth }),
    loginProviderOAuth: async (provider) => {
      await new Promise((r) => setTimeout(r, 1800));
      const key = accountProvider(provider);
      return (this.auth[key] = this.accounts[key]);
    },
    logoutProviderOAuth: async (provider) => {
      await new Promise((r) => setTimeout(r, 250));
      return (this.auth[accountProvider(provider)] = { provider, loggedIn: false });
    },
    addProviderAccount: async (provider, label) =>
      this.patchSettings({ accounts: [...this.settings.accounts, { id: `${provider}-${uid("a").slice(2, 10)}`, provider, label, isDefault: false, enabled: true }] }),
    updateProviderAccount: async (id, patch) => {
      const { provider } = this.account(id);
      return this.patchSettings({
        accounts: this.settings.accounts.map((a) => {
          if (a.id === id) return { ...a, ...patch, enabled: patch.isDefault || (patch.enabled ?? a.enabled) };
          return patch.isDefault && a.provider === provider ? { ...a, isDefault: false } : a;
        }),
      });
    },
    removeProviderAccount: async (id) => {
      if (this.account(id).isDefault) throw new Error("기본 계정은 삭제할 수 없습니다");
      this.extraAuth.delete(id);
      return this.patchSettings({
        accounts: this.settings.accounts.filter((a) => a.id !== id),
        agentProfiles: this.settings.agentProfiles.map((p) => (p.accountId === id ? { ...p, accountId: undefined } : p)),
      });
    },
    getAccountsAuth: async () => this.settings.accounts.map((a) => this.accountAuth(a)),
    loginAccountOAuth: async (id) => {
      await new Promise((r) => setTimeout(r, 1800));
      return this.setAccountAuth(id, true);
    },
    logoutAccountOAuth: async (id) => {
      await new Promise((r) => setTimeout(r, 250));
      return this.setAccountAuth(id, false);
    },
    getAccountsUsage: async () => {
      const usage = await this.api.getProviderUsage();
      return this.settings.accounts.map((a): ProviderAccountUsage => {
        const owner = { accountId: a.id, label: a.label, provider: a.provider };
        const { loggedIn, plan } = this.accountAuth(a);
        if (!loggedIn) return { ...owner, status: "unavailable", windows: [], note: "로그인이 필요합니다" };
        if (a.id === `${a.provider}-default`) return { ...usage[accountProvider(a.provider)], ...owner };
        return {
          ...owner, plan, status: "available", updatedAt: new Date().toISOString(),
          windows: [["primary", "5시간 한도", 300, 100, 5], ["secondary", "주간 한도", 10080, 52, 90]].map(([id, label, windowMinutes, left, hours]) => ({
            id: String(id), label: String(label), windowMinutes: Number(windowMinutes), remainingPct: Number(left), usedPct: 100 - Number(left),
            resetsAt: new Date(Date.now() + Number(hours) * 3600_000).toISOString(),
          })),
        };
      });
    },
    upsertAgentProfile: async (profile) => {
      const saved = { ...profile, id: profile.id || uid("profile") };
      const profiles = this.settings.agentProfiles;
      return this.patchSettings({
        agentProfiles: profiles.some((p) => p.id === saved.id) ? profiles.map((p) => (p.id === saved.id ? saved : p)) : [...profiles, saved],
      });
    },
    deleteAgentProfile: async (id) =>
      this.patchSettings({
        agentProfiles: this.settings.agentProfiles.filter((p) => p.id !== id),
        defaultProfileId: this.settings.defaultProfileId === id ? undefined : this.settings.defaultProfileId,
      }),
    repairThumbnail: async () => null,
    openExternalUrl: async (url) => {
      window.open(url, "_blank", "noopener,noreferrer");
    },
    openArtifactExternal: async () => {},
    updateArtifactLabel: async (spaceDir, artifactId, label) => {
      const b = this.board(spaceDir);
      const a = b.artifacts.find((x) => x.id === artifactId);
      if (!a) throw new Error("항목을 찾을 수 없습니다");
      a.label = label?.trim() || undefined;
      this.touch(b);
      return this.snapshot(b);
    },
    updateArtifactAnnotation: async (spaceDir, artifactId, annotation) => {
      const b = this.board(spaceDir);
      const a = b.artifacts.find((x) => x.id === artifactId);
      if (!a) throw new Error("항목을 찾을 수 없습니다");
      a.annotation = annotation?.trim() || undefined;
      this.touch(b);
      return this.snapshot(b);
    },
    spawnTerminal: async ({ id = uid("terminal"), cwd }) => {
      this.terminals.set(id, { cwd, line: "" });
      this.print(id, `\x1b[1mSietch 터미널\x1b[0m \x1b[90m· 브라우저 미리보기\x1b[0m\r\n\x1b[90mls, pwd, echo, clear, exit\x1b[0m\r\n\r\n${mockPrompt(cwd)}`);
      return { id, shell: "mock", cwd };
    },
    writeTerminal: async (id, data) => {
      const term = this.terminals.get(id);
      if (!term) throw new Error("실행 중인 터미널이 아닙니다");
      this.typeInto(id, term, data);
    },
    resizeTerminal: async () => {},
    closeTerminal: async (id) => {
      this.terminals.delete(id);
    },
    revealArtifactInFolder: async () => {},
    openSpaceFolder: async () => {},
    copyArtifactFileToClipboard: async () => {},
    notifyCompletion: async (title, body) => {
      if (typeof Notification !== "undefined" && Notification.permission === "granted") new Notification(title, { body });
    },
    cancelAgent: async (runId) => {
      const log = this.logs.get(runId);
      if (!log || log.status !== "running") return;
      log.status = "cancelled";
      log.finishedAt = new Date().toISOString();
      this.cancelled.add(runId);
      this.emit(AGENT_EVENT, { kind: "error", runId, message: "사용자가 중단했습니다", errorKind: "cancelled" } satisfies AgentEvent);
      // Stopping a lead stops its subagents.
      for (const child of this.logs.values()) if (child.parentRunId === runId) await this.api.cancelAgent(child.runId);
    },
  };
}

const mock = new MockBackend();

export const api: SietchApi = isTauri ? tauriApi : mock.api;
