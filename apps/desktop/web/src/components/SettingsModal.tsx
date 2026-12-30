import { access, accessOptions, agentOptions, effortLabels, effortTitle, hasFastMode, Menu, Picker, profileSettings, providerKey, providerModels, reasoningEfforts } from "./AgentControls";
import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  BookOpen, Bot, Check, ChevronDown, FileJson, Folder, FolderOpen, ImageUp, Images, Keyboard,
  Pencil, Plug, Plus, Puzzle, Radio, RefreshCw, RotateCcw, SlidersHorizontal, Trash2, X, Zap,
} from "lucide-react";
import { api, errorText, getActiveHostId, isTauri, localMediaSrc, pickFolder, pickMediaFiles } from "../api";
import { HarnessSettings } from "./HarnessSettings";
import { PluginsSettings } from "./PluginsSettings";
import { RemoteSettings } from "./RemoteSettings";
import { SkillsSettings } from "./SkillsSettings";
import { ProviderLogo, providerLabel, providerNames } from "./ProviderLogo";
import type { HostEntry, AcpProviderSpec, PluginInfo, AgentProfile, AgentProvider, AppSettings, AppTheme, BuiltinTheme, ProviderAccount, ProviderAccountAuthStatus, ProviderAccountUsage, ProviderAuthStatus, SettingsUpdate, UsageWindow } from "../types";
import { bundledWallpaper, GLASS_BLUR, GLASS_OPACITY, isGlassTheme, THEMES, toCssUrl, updateTheme, usePluginThemes, useTheme } from "../lib/theme";
import { isPluginThemeId, themeSwatch } from "../lib/pluginThemes";
import { compactTokens, defaultContextWindow, pct, refreshUsage, resetClock, resetCountdown, useUsage } from "../lib/usage";
import { QuotaWindowToggle } from "./QuotaRings";
import { UI_SCALES, setUiScale, useUiScale, setQuotaPosition, setToggle, useQuotaPosition, useToggle, type TogglePref } from "../lib/prefs";
import { acpCommandLine, acpProvidersOf, DEFAULT_ACP_PROVIDER, defaultAcpProviderId, EMPTY_ACP_DRAFT, parseAcpDraft, shortVersion } from "../lib/acp";
import { ModalSurface } from "./ModalSurface";
import { osLabel } from "../lib/hosts";

interface Props {
  /** The remote host these settings belong to, or null when it is unknown. Missing for this device. */
  remoteHost?: HostEntry | null;
  /** Back to this device, on the same page. */
  onGoLocal: (category: Category) => void;
  plugins: PluginInfo[];
  /** The open Space, for its own skills. */
  spaceDir?: string;
  initialCategory?: Category;
  /** Slug of the skill to open right away. */
  initialSkill?: string;
  settings: AppSettings | null;
  onChange: (s: AppSettings) => void;
  onClose: () => void;
  onToast: (msg: string, kind?: "info" | "error") => void;
}

const categories = [
  ["일반", SlidersHorizontal], ["프로바이더", Plug], ["에이전트", Bot], ["스킬", BookOpen], ["플러그인", Puzzle], ["원격 접속", Radio], ["단축키", Keyboard],
] as const;
export type Category = (typeof categories)[number][0];
const folders = [
  [Images, "assets/", "캔버스에 추가한 이미지·영상·오디오"],
  [Folder, "scratch/", "에이전트의 임시 작업 파일"],
  [FileJson, "board.json", "로컬 보드의 배치와 메모"],
] as const;
const IS_MAC = typeof navigator !== "undefined" && /Mac/i.test(navigator.platform || navigator.userAgent);
const ALT = IS_MAC ? "Option" : "Alt";
const MOD = IS_MAC ? "⌘" : "Ctrl";
const shortcuts: [string, string[][], string?][] = [
  ["화면 배율", [
    ["축소", MOD, "−"], ["확대", MOD, "= / +"], ["100%로 재설정", MOD, "0"],
  ]],
  ["캔버스", [
    ["캔버스 이동", "Space", "드래그"], ["다중 선택", "Shift", "드래그"],
    ["전체 맞춤", "Shift", "1"], ["섹션 추가", "F"], ["메모 추가", "T"], ["크게 보기", "Space"],
    ["이미지 붙여넣기", "Ctrl", "V"], ["선택 삭제", "Delete"],
  ]],
  ["크게 보기", [
    ["이전 항목", "←"], ["다음 항목", "→"], ["닫기", "Esc"],
  ]],
  ["타일 레이아웃", [
    ["인접 타일로 포커스 이동", ALT, "방향키"], ["포커스 타일 위치 이동", ALT, "Shift", "방향키"], ["포커스 타일 확대 · 해제", ALT, "Z"],
    ["스크래치패드 열기 · 숨기기", ALT, "S"], ["포커스 타일을 스크래치패드로", ALT, "Shift", "S"], ["커맨드 팔레트", IS_MAC ? "⌘" : "Ctrl", "K"],
  ], `입력창에 커서가 있을 때 ${ALT}+방향키는 단어 단위 이동·선택에 쓰입니다.`],
  ["에이전트", [
    ["메시지 전송", "Enter"], ["줄바꿈", "Shift", "Enter"], ["모달 닫기 · 선택 해제", "Esc"],
  ]],
];

const row = "flex items-center justify-between gap-4 px-4 py-3.5";
const label = "text-[13.5px] font-medium text-fg";
const muted = "text-[12px] leading-5 text-fg-muted";
const field = "h-8 min-w-0 rounded-[8px] border-[0.5px] border-line-2 bg-sheet px-2.5 text-[12px] text-fg hover:border-line-3";
/** Same quiet focus as the transcript: the global outline is blue on the light theme. */
const quiet = "outline-none! focus-visible:ring-1 focus-visible:ring-line-3";
const button = "btn h-8 shrink-0 rounded-[8px] text-[12px] " + quiet;
const primary = (enabled: boolean) => enabled ? button + " btn-primary" : button;
const keycap = "rounded-[5px] border-[0.5px] border-line-2 bg-layer-1 px-1.5 py-0.5 font-mono text-[11.5px] text-fg-soft";

const badge = "shrink-0 rounded-full border-[0.5px] border-line-2 px-1.5 text-[11px] leading-[17px] text-fg-muted";

type AuthJob = { accountId: string; kind: "login" | "logout"; done: Promise<void> };
/** A browser login can outlive this modal, so reopening Settings must still see it. By host, one each. */
const authJobs = new Map<string, AuthJob>();

/** Drains a request sent before the accounts changed, then reads the new numbers. */
const reloadUsage = () => void refreshUsage(Infinity).then(() => refreshUsage(0));

export function SettingsModal({ remoteHost, onGoLocal, plugins, spaceDir, initialCategory = "일반", initialSkill, settings, onChange, onClose, onToast }: Props) {
  const isRemote = remoteHost !== undefined;
  // A switch of the host opens a new modal.
  const [hostId] = useState(getActiveHostId);
  const [category, setCategory] = useState<Category>(initialCategory);
  const [skill, setSkill] = useState(initialSkill);
  const [rootDraft, setRootDraft] = useState<string>();
  const [busy, setBusy] = useState<"refresh" | "save" | null>("refresh");
  const [refreshId, setRefreshId] = useState(0);
  const [editing, setEditing] = useState<string | null>(null);
  const pane = useRef<HTMLDivElement>(null);
  const detailBack = useRef<(() => void) | null>(null);
  const locked = busy !== null;
  const root = rootDraft ?? settings?.spacesRoot ?? "";
  // Null until the first probe answers: "not logged in" is never assumed.
  const [auth, setAuth] = useState<ProviderAccountAuthStatus[] | null>(null);
  const [authFailed, setAuthFailed] = useState(false);
  const [job, setJob] = useState<AuthJob | null>(authJobs.get(hostId) ?? null);
  const authProbe = useRef(0);
  const providers = [
    { id: "codex", name: "Codex", title: "Codex", available: settings?.codexAvailable, version: settings?.codexVersion },
    { id: "claude", name: "Claude", title: "Claude", available: settings?.claudeAvailable, version: settings?.claudeVersion?.replace(" (Claude Code)", "") },
    { id: "antigravity", name: "AGY", title: "Antigravity", available: settings?.agyAvailable, version: settings?.agyVersion },
  ] as const;

  useEffect(() => {
    let active = true;
    api.getSettings().then(
      (s) => { if (active) onChange(s); },
      (err) => { if (active) onToast(`설정을 불러오지 못했습니다: ${errorText(err)}`, "error"); },
    ).finally(() => { if (active) setBusy(null); });
    void loadAuth();
    return () => { active = false; };
    // Refresh only on open or explicit retry, independent of parent renders.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [refreshId]);

  // Browsers let a dialog refuse only the first of several Escapes in a row, so leaving a detail view step by step
  // has to stop the key itself. On the window, since focus may have been on something that just went away.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.isComposing || !detailBack.current || document.querySelector(":popover-open")) return;
      event.preventDefault();
      if (!event.repeat) detailBack.current();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    if (!job) return;
    let active = true;
    void job.done.then(() => {
      if (!active) return;
      setJob(null);
      void loadAuth();
    });
    return () => { active = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [job]);

  /** Only the newest probe may land, so a slow one never overwrites a later login or logout. */
  async function loadAuth() {
    const probe = ++authProbe.current;
    try {
      const next = await api.getAccountsAuth();
      if (probe !== authProbe.current) return;
      setAuth(next);
      setAuthFailed(false);
    } catch {
      if (probe === authProbe.current) setAuthFailed(true);
    }
  }

  function changeAuth(account: ProviderAccount, kind: AuthJob["kind"]) {
    if (authJobs.has(hostId)) return;
    const name = `${providerNames[account.provider]} · ${account.label}`;
    const run = async () => {
      try {
        const status = await (kind === "login" ? api.loginAccountOAuth(account.id) : api.logoutAccountOAuth(account.id));
        authProbe.current++;
        setAuth((prev) => prev && [...prev.filter((a) => a.accountId !== account.id), status]);
        if (status.loggedIn === (kind === "login")) onToast(`${name} ${kind === "login" ? "로그인했습니다" : "로그아웃했습니다"}`);
        else onToast(status.detail || `${name} ${kind === "login" ? "로그인이 완료되지 않았습니다" : "로그아웃하지 못했습니다"}`, "error");
      } catch (err) {
        onToast(`${name} · ${errorText(err)}`, "error");
      } finally {
        authJobs.delete(hostId);
      }
      if (hostId !== getActiveHostId()) return;
      reloadUsage();
      api.getSettings().then(onChange, () => {});
    };
    const next = { accountId: account.id, kind, done: run() };
    authJobs.set(hostId, next);
    setJob(next);
  }

  function refresh() {
    void refreshUsage(0);
    setBusy("refresh");
    setRefreshId((id) => id + 1);
  }

  const save = (update: SettingsUpdate, message?: string) => mutate(() => api.updateSettings(update), message,
    // The error of a key change could quote the key.
    update.geminiApiKey !== undefined || update.openaiApiKey !== undefined ? "API 키를 변경하지 못했습니다." : undefined);

  /** Runs one change at a time. Every settings command answers with the new settings. */
  async function mutate(change: () => Promise<AppSettings>, message?: string, failure?: string) {
    if (locked) return false;
    setBusy("save");
    try {
      onChange(await change());
      if (message) onToast(message);
      return true;
    } catch (err) {
      onToast(failure ?? `설정을 저장하지 못했습니다: ${errorText(err)}`, "error");
      return false;
    } finally {
      setBusy(null);
    }
  }

  async function browse() {
    try {
      const dir = await pickFolder("Space 기본 폴더");
      if (dir) setRootDraft(dir);
    } catch (err) {
      onToast(errorText(err), "error");
    }
  }

  const profileEditor = (profile?: AgentProfile) => settings && (
    <ProfileEditor key={profile?.id ?? "new"} profile={profile} settings={settings} disabled={locked} cancel={() => setEditing(null)}
      commit={async (next) => {
        if (await mutate(() => api.upsertAgentProfile(next), "프로필을 저장했습니다")) setEditing(null);
      }} />
  );

  const retry = (
    <button className={button} disabled={locked} onClick={refresh}>
      <RefreshCw size={13} className={busy === "refresh" ? "animate-spin" : ""} /> 다시 확인
    </button>
  );

  return (
    <ModalSurface
      aria-label="설정"
      onCancel={(event) => {
        event.preventDefault();
        if (editing) setEditing(null);
        else if (detailBack.current) detailBack.current();
        else onClose();
      }}
      // Browsers close the dialog without asking when Escape repeats with no other input in between.
      // StrictMode's extra mount also fires this, but by then the dialog is open again.
      onClose={(event) => { if (!event.currentTarget.open) onClose(); }}
      className="fixed inset-0 z-[70] flex items-center justify-center bg-scrim"
      onPointerDown={(event) => event.target === event.currentTarget && onClose()}
    >
      <div className="glass-panel pop-in grid h-[min(620px,calc(100vh-48px))] w-[min(860px,calc(100vw-32px))] grid-cols-[216px_minmax(0,1fr)] grid-rows-[minmax(0,1fr)] overflow-hidden rounded-[14px] border-[0.5px] border-line-2 bg-sheet break-keep shadow-[0_20px_48px_rgb(0_0_0/55%),0_2px_8px_rgb(0_0_0/30%)] max-sm:grid-cols-[52px_minmax(0,1fr)]">
        <nav aria-label="설정 카테고리" className="scroll-thin flex flex-col gap-0.5 overflow-y-auto border-r border-line bg-band p-3.5 max-sm:px-2">
          <div className="px-2.5 pt-1 pb-3 text-[13px] font-medium text-fg-muted max-sm:sr-only">설정</div>
          {categories.map(([name, Icon]) => (
            <button
              key={name}
              aria-current={category === name ? "page" : undefined}
              title={name}
              onClick={() => { setEditing(null); setSkill(undefined); setCategory(name); }}
              className={`flex h-8 shrink-0 items-center gap-2.5 rounded-[8px] px-2.5 text-[13px] transition-colors max-sm:justify-center max-sm:px-0 ${quiet} ${
                category === name ? "bg-tint/[0.09] font-medium text-fg" : "text-fg-soft hover:bg-tint/[0.05] hover:text-fg"
              }`}
            >
              <Icon size={16} /><span className="max-sm:sr-only">{name}</span>
            </button>
          ))}
          <div className="mt-auto border-t border-line px-2.5 pt-3 text-[11.5px] text-fg-muted max-sm:px-0">
            <div className="mb-1 font-medium text-fg-soft max-sm:hidden">Sietch</div>
            {providers.map(({ name, available, version }) => (
              <div key={name} className="flex items-center gap-1.5 max-sm:justify-center" title={version ?? name}>
                <Dot active={available} />
                <span className="shrink-0 max-sm:sr-only">{name} {available == null ? "확인 중" : available ? "감지됨" : "미감지"}</span>
                <span className="truncate max-sm:hidden">{version}</span>
              </div>
            ))}
          </div>
        </nav>
        <div className="flex min-h-0 min-w-0 flex-col bg-sheet">
          <header className="flex h-[56px] shrink-0 items-center justify-between border-b border-line px-8 max-sm:px-4">
            <h2 className="text-[15px] font-semibold text-fg">{category}</h2>
            <div className="flex items-center gap-1.5">
              <button className={`icon-btn ${quiet}`} title="닫기 (Esc)" aria-label="닫기" onClick={onClose}><X size={16} /></button>
            </div>
          </header>
          {isRemote && (
            <div role="note" className="flex shrink-0 items-center justify-between gap-3 border-b-[0.5px] border-line bg-band/65 px-8 py-2 text-[12px] text-fg-muted max-sm:px-4">
              <span className="min-w-0 [overflow-wrap:anywhere]">{`원격 호스트 · ${remoteHost ? `${remoteHost.name} (${osLabel(remoteHost.platform)})` : "알 수 없음"}의 설정을 보고 있습니다`}</span>
              <button className={`shrink-0 rounded-[6px] px-1.5 py-0.5 text-fg-soft hover:bg-hover hover:text-fg ${quiet}`} onClick={() => onGoLocal(category)}>로컬로 돌아가기</button>
            </div>
          )}
          <div key={category} ref={pane} className="scroll-thin @container flex-1 space-y-6 overflow-y-auto px-8 py-6 max-sm:px-4">
            {category === "원격 접속" && <RemoteSettings onToast={onToast} />}
            {category === "플러그인" && <PluginsSettings plugins={plugins} onToast={onToast} pane={pane} back={detailBack} />}
            {category === "스킬" && <SkillsSettings spaceDir={spaceDir} initialSkill={skill} onToast={onToast} pane={pane} back={detailBack} />}
            {!settings && category !== "스킬" && category !== "플러그인" && category !== "원격 접속" && category !== "단축키" && (
              <Card><div className={row}>{locked ? "설정을 불러오는 중…" : "설정을 불러오지 못했습니다."}{retry}</div></Card>
            )}
            {category === "일반" && <Appearance onToast={onToast} />}
            {category === "일반" && (
              <Card title="알림">
                <ToggleRow pref="notifyOnComplete" title="작업 완료 알림" description="앱이 백그라운드에 있을 때 OS 알림 표시" />
                <ToggleRow pref="notifySound" title="완료 알림음" description="작업 완료 시 은은한 알림음 재생" />
              </Card>
            )}
            {category === "일반" && <QuotaPlacement />}
            {settings && category === "일반" && (
              <>
                <Card title="저장 공간">
                  <PathRow title="Space 기본 폴더" description={isRemote ? "새 Space를 저장할 원격 호스트의 경로입니다." : "새 Space를 저장할 위치입니다."} value={root}
                    disabled={locked} dirty={!!root.trim() && root.trim() !== settings.spacesRoot}
                    onChange={setRootDraft} onSave={async () => {
                      if (await save({ spacesRoot: root.trim() }, "기본 폴더를 저장했습니다")) setRootDraft(undefined);
                    }}>
                    {!isRemote && <button type="button" className={button} disabled={!isTauri || locked} onClick={browse}>
                      <FolderOpen size={14} /> 찾아보기
                    </button>}
                  </PathRow>
                </Card>
                <Card title="작업 공간 구조">
                  {folders.map(([Icon, name, description]) => (
                    <div key={name} className={row + " @max-[340px]:flex-col @max-[340px]:items-start @max-[340px]:gap-1"}>
                      <span className="flex items-center gap-2.5 font-mono text-[13px] text-fg">
                        <Icon size={15} className="text-fg-muted" />{name}
                      </span>
                      <span className={muted}>{description}</span>
                    </div>
                  ))}
                </Card>
              </>
            )}
            {settings && category === "프로바이더" && (
              <>
                <section>
                  <h3 className="mb-2 px-1 text-[12.5px] leading-5 font-medium text-fg-muted">OAuth 프로바이더</h3>
                  <div className="space-y-3">
                    {providers.map(({ id, title, available, version }) => {
                      const accounts = settings.accounts.filter((a) => a.provider === id);
                      const adding = editing === "account:" + id;
                      return (
                        <div key={id} role="group" aria-label={title} className="divide-y-[0.5px] divide-line rounded-[12px] border-[0.5px] border-line bg-band/65">
                          <div className="flex h-11 items-center gap-2.5 pr-2.5 pl-4">
                            <ProviderLogo provider={id} size={16} />
                            <h4 className="text-[13.5px] font-medium text-fg" title={version ?? undefined}>{title}</h4>
                            {available && version && <VersionPill version={version} />}
                            <span className="text-[12px] text-fg-muted tabular-nums">{available ? `계정 ${accounts.length}개` : "CLI 미감지"}</span>
                            <div className="ml-auto flex items-center gap-0.5">
                              <button className={`icon-btn h-7! w-7! ${quiet}`} title="다시 확인" aria-label={`${title} 다시 확인`} disabled={locked} onClick={refresh}>
                                <RefreshCw size={13} className={busy === "refresh" ? "animate-spin" : ""} />
                              </button>
                              <button className={`icon-btn h-7! w-7! ${quiet}`} title="계정 추가" aria-label={`${title} 계정 추가`} aria-expanded={adding}
                                onClick={() => setEditing(adding ? null : "account:" + id)}>
                                <Plus size={15} />
                              </button>
                            </div>
                          </div>
                          {adding && (
                            <AccountForm disabled={locked} cancel={() => setEditing(null)} commit={async (name) => {
                              if (!(await mutate(() => api.addProviderAccount(id, name), "계정을 추가했습니다"))) return;
                              setEditing(null);
                              void loadAuth();
                              reloadUsage();
                            }} />
                          )}
                          {accounts.map((account) => (
                            <AccountItem key={account.id} account={account} available={!!available}
                              status={auth?.find((a) => a.accountId === account.id)} failed={authFailed}
                              running={job?.accountId === account.id ? job.kind : undefined} jobActive={job !== null} disabled={locked}
                              onAuth={(kind) => changeAuth(account, kind)}
                              onDefault={() => void mutate(() => api.updateProviderAccount(account.id, { isDefault: true }))}
                              onRemove={async () => {
                                if (await mutate(() => api.removeProviderAccount(account.id), "계정을 삭제했습니다")) reloadUsage();
                              }} />
                          ))}
                        </div>
                      );
                    })}
                  </div>
                </section>
                <AcpProviders settings={settings} disabled={locked} adding={editing === "acp:"} setAdding={(on) => setEditing(on ? "acp:" : null)} save={save}
                  onRefresh={() => mutate(async () => {
                    const acpProviders = await api.listAcpProviders();
                    return { ...settings, acpProviders, acpAvailable: acpProviders.some((p) => p.available) };
                  }, undefined, "ACP 에이전트 상태를 확인하지 못했습니다")} />
                <Card title="자동 이어달리기">
                  <SwitchRow title="한도 도달 시 자동 전환" description="실행 중 크레딧·한도에 도달하면 같은 프로바이더의 다음 활성 계정으로 자동 이어달리기"
                    on={settings.autoFailover} disabled={locked} onClick={() => void save({ autoFailover: !settings.autoFailover })} />
                </Card>
                <Card title="이미지 API">
                  {([
                    ["Google Gemini", "Nano Banana 3", "geminiApiKey", settings.geminiApiKeyConfigured, settings.geminiApiKeyHint],
                    ["OpenAI", "GPT Image 2.6 Flare / Sunburst", "openaiApiKey", settings.openaiApiKeyConfigured, settings.openaiApiKeyHint],
                  ] as const).map(([name, model, key, configured, hint]) => (
                    <Provider key={key} name={name} model={model} configured={configured} hint={hint}
                      disabled={locked} open={editing === key} toggle={() => setEditing(editing === key ? null : key)}
                      commit={async (value) => {
                        if (await save({ [key]: value }, `${name} API 키를 ${value ? "저장" : "삭제"}했습니다`)) setEditing(null);
                      }} />
                  ))}
                  <p className={muted + " px-4 py-2.5"}>
                    키는 로컬 <code className="break-all">~/.sietch/secrets.json</code>에만 저장되며, 이미지 빠른 생성과 에이전트의 <code>/generate</code>에 사용됩니다.
                  </p>
                </Card>
              </>
            )}
            {settings && category === "에이전트" && (
              <>
                <Card title="프로필" action={<AddButton onClick={() => setEditing("profile:")}>프로필 추가</AddButton>}>
                  {editing === "profile:" && profileEditor()}
                  {!settings.agentProfiles.length && editing !== "profile:" && (
                    <p className={muted + " px-4 py-3.5"}>프로필을 만들면 역할별 모델·권한·지침을 빠르게 전환하고 추후 스웜에 활용할 수 있습니다.</p>
                  )}
                  {settings.agentProfiles.map((profile) => editing === "profile:" + profile.id ? profileEditor(profile) : (
                    <ProfileItem key={profile.id} profile={profile} settings={settings} disabled={locked}
                      onDefault={() => void save({ defaultProfileId: settings.defaultProfileId === profile.id ? "" : profile.id })}
                      onEdit={() => setEditing("profile:" + profile.id)}
                      onRemove={() => void mutate(() => api.deleteAgentProfile(profile.id), "프로필을 삭제했습니다")} />
                  ))}
                </Card>
                <HarnessSettings settings={settings} plugins={plugins} spaceDir={spaceDir} disabled={locked} save={save} onToast={onToast}>
                  <ContextLimits settings={settings} disabled={locked}
                    onSave={(contextWindowOverrides) => save({ contextWindowOverrides }, "컨텍스트 한도를 저장했습니다")} />
                </HarnessSettings>
              </>
            )}
            {category === "단축키" && shortcuts.map(([title, actions, note]) => (
              <Card key={title} title={title}>
                {actions.map(([action, ...keys]) => (
                  <div key={action} className={row + " flex-wrap gap-y-2 py-2.5 text-[13px] text-fg-soft"}>
                    {action}
                    <span className="flex items-center gap-1.5">
                      {keys.map((key, index) => (
                        <span key={key} className="flex items-center gap-1.5 text-fg-muted">
                          {index > 0 && "+"}<kbd className={keycap}>{key}</kbd>
                        </span>
                      ))}
                    </span>
                  </div>
                ))}
                {note && <p className={muted + " px-4 py-2.5"}>{note}</p>}
              </Card>
            ))}
          </div>
        </div>
      </div>
    </ModalSurface>
  );
}

const SWATCH: Record<BuiltinTheme, { bg: string; tile: string; rim: string; ink: string; glass?: boolean }> = {
  dark: { bg: "#18181b", tile: "#111113", rim: "rgba(255,255,255,0.1)", ink: "rgba(233,233,233,0.5)" },
  light: { bg: "#e8e8ec", tile: "#f8f8fa", rim: "rgba(0,0,0,0.1)", ink: "rgba(24,24,27,0.35)" },
  "glass-anime": { bg: "", tile: "rgba(17,17,21,0.6)", rim: "rgba(255,255,255,0.2)", ink: "rgba(244,244,246,0.6)", glass: true },
  "liquid-glass": { bg: "", tile: "rgba(13,19,36,0.5)", rim: "rgba(255,255,255,0.32)", ink: "rgba(242,245,251,0.7)", glass: true },
};
const IMAGE_EXT = /\.(png|jpe?g|webp|gif|bmp|avif)$/i;

function Appearance({ onToast }: { onToast: Props["onToast"] }) {
  const { theme, customWallpaper, glassBlur, glassOpacity } = useTheme();
  const pluginThemes = usePluginThemes();
  const scale = useUiScale();
  const glass = isGlassTheme(theme);
  const fileName = customWallpaper.split(/[\\/]/).pop();

  async function pickWallpaper() {
    try {
      const paths = await pickMediaFiles();
      if (!paths?.length) return;
      const image = paths.find((p) => IMAGE_EXT.test(p));
      if (image) updateTheme({ customWallpaper: image });
      else onToast("배경으로는 이미지 파일만 사용할 수 있습니다", "error");
    } catch (err) {
      onToast(errorText(err), "error");
    }
  }

  return (
    <Card title="외관 · 테마">
      <div className={row + " flex-wrap gap-y-2"}>
        <span className={label}>화면 배율</span>
        <div role="group" aria-label="화면 배율" className="flex flex-wrap gap-1">
          {UI_SCALES.map((value) => (
            <button key={value} aria-pressed={scale === value} className="segment" onClick={() => setUiScale(value)}>
              {Math.round(value * 100)}%
            </button>
          ))}
        </div>
      </div>
      <div role="radiogroup" aria-label="테마" className="grid grid-cols-2 gap-2 p-3 @[560px]:grid-cols-4">
        {[
          ...THEMES.map((t) => ({ ...t, sw: SWATCH[t.id] })),
          ...pluginThemes.map((t) => ({ id: t.id as AppTheme, label: t.label, hint: t.hint, sw: { ...themeSwatch(t, SWATCH[t.base]), glass: false } })),
        ].map(({ id, label, hint, sw }) => {
          const bg = sw.glass
            ? `${toCssUrl(id === theme && customWallpaper ? localMediaSrc(customWallpaper) : bundledWallpaper(id))} center / cover, ${id === "liquid-glass" ? "#0d1324" : "#0c0c11"}`
            : sw.bg;
          const tile = {
            background: sw.tile,
            boxShadow: `inset 0 0 0 0.5px ${sw.rim}${sw.glass ? ", inset 0 1px 0 rgba(255,255,255,0.18)" : ""}`,
            backdropFilter: sw.glass ? "blur(6px) saturate(160%)" : undefined,
            WebkitBackdropFilter: sw.glass ? "blur(6px) saturate(160%)" : undefined,
          };
          return (
            <button key={id} role="radio" aria-checked={theme === id} aria-pressed={theme === id} className="theme-card focus-visible:outline-line-3!" onClick={() => updateTheme({ theme: id })}>
              <span className="theme-swatch" style={{ background: bg }} aria-hidden>
                <span />
                <span style={tile} />
                <span style={tile} className="flex flex-col justify-end p-[3px]">
                  <span className="block h-[6px] rounded-[3px]" style={{ background: sw.ink, opacity: 0.55 }} />
                </span>
              </span>
              <span className="flex items-start justify-between gap-1.5 px-1">
                <span className="min-w-0">
                  <span className="block text-[12.5px] leading-snug font-medium [overflow-wrap:anywhere] whitespace-normal text-fg">{label}</span>
                  {hint && <span className="mt-0.5 block text-[11.5px] leading-snug whitespace-normal text-fg-muted">{hint}</span>}
                  {isPluginThemeId(id) && (
                    <span className="mt-1 inline-block rounded-[4px] border-[0.5px] border-line-2 px-1 text-[10.5px] leading-[15px] text-fg-muted">플러그인</span>
                  )}
                </span>
                {theme === id && <Check size={14} className="mt-px shrink-0 text-accent" />}
              </span>
            </button>
          );
        })}
      </div>
      {glass && (
        <>
          <div className={row + " flex-wrap gap-y-3"}>
            <div className="min-w-0">
              <div className={label}>배경 이미지</div>
              <div className={muted + " truncate"} title={customWallpaper || undefined}>
                {customWallpaper ? fileName : theme === "liquid-glass" ? "기본 일러스트 · 하늘과 바다" : "기본 일러스트 · 황혼의 아틀리에"}
              </div>
            </div>
            <div className="flex flex-wrap justify-end gap-2">
              <button type="button" className={button} disabled={!isTauri} title={isTauri ? undefined : "데스크톱 앱에서 사용 가능"} onClick={() => void pickWallpaper()}>
                <ImageUp size={14} /> 이미지 선택
              </button>
              <button type="button" className={button + " btn-ghost"} disabled={!customWallpaper} onClick={() => updateTheme({ customWallpaper: "" })}>
                <RotateCcw size={13} /> 기본 일러스트
              </button>
            </div>
          </div>
          <Slider title="글래스 블러" description="패널 뒤 배경을 흐리는 정도입니다." value={glassBlur}
            min={GLASS_BLUR.min} max={GLASS_BLUR.max} step={1} format={(v) => `${v}px`}
            onChange={(v) => updateTheme({ glassBlur: v })} />
          <Slider title="글래스 불투명도" description="높을수록 글자가 또렷하고 배경은 옅어집니다." value={glassOpacity}
            min={GLASS_OPACITY.min} max={GLASS_OPACITY.max} step={0.01} format={(v) => pct(v * 100)}
            onChange={(v) => updateTheme({ glassOpacity: v })} />
        </>
      )}
    </Card>
  );
}

function Slider({ title, description, value, min, max, step, format, onChange }: {
  title: string; description: string; value: number; min: number; max: number; step: number;
  format: (v: number) => string; onChange: (v: number) => void;
}) {
  return (
    <label className={row + " flex-wrap gap-y-2"}>
      <span className="min-w-0">
        <span className={label + " block"}>{title}</span>
        <span className={muted + " block"}>{description}</span>
      </span>
      <span className="flex w-[min(260px,100%)] items-center gap-3">
        <input type="range" className="theme-range" min={min} max={max} step={step} value={value}
          onChange={(e) => onChange(Number(e.target.value))} />
        <span className="w-11 shrink-0 text-right text-[12px] text-fg-soft tabular-nums">{format(value)}</span>
      </span>
    </label>
  );
}

function ToggleRow({ pref, title, description }: { pref: TogglePref; title: string; description: string }) {
  const on = useToggle(pref);
  return <SwitchRow title={title} description={description} on={on} onClick={() => setToggle(pref, !on)} />;
}

function SwitchRow({ title, description, on, disabled, onClick }: {
  title: string; description: string; on: boolean; disabled?: boolean; onClick: () => void;
}) {
  return (
    <button role="switch" aria-checked={on} disabled={disabled} className={`${row} w-full rounded-[11px] text-left hover:bg-tint/[0.035] ${quiet}`} onClick={onClick}>
      <span className="min-w-0">
        <span className={label + " block"}>{title}</span>
        <span className={muted + " block"}>{description}</span>
      </span>
      <span className="switch" />
    </button>
  );
}

function QuotaPlacement() {
  const position = useQuotaPosition();
  return (
    <Card title="사용량 표시">
      <div className={row + " flex-wrap gap-y-2"}>
        <span className={label}>한도 링 표시 위치</span>
        <div role="group" aria-label="한도 링 표시 위치" className="flex gap-1">
          {([["rail", "좌측 하단"], ["topbar", "상단 바"]] as const).map(([value, name]) => (
            <button key={value} aria-pressed={position === value} className={`segment aria-pressed:border-line-3! ${quiet}`} onClick={() => setQuotaPosition(value)}>{name}</button>
          ))}
        </div>
      </div>
      <div className={row}>
        <span className={label}>한도 표시 기간</span>
        <QuotaWindowToggle />
      </div>
    </Card>
  );
}

/** The number alone. The full version string is in the tooltip. */
function VersionPill({ version }: { version: string }) {
  return <span className={badge + " max-w-[120px] truncate font-mono tabular-nums"} title={version}>{shortVersion(version)}</span>;
}

/** CLIs that speak ACP. They sign in by themselves, so there is only something to detect here. */
function AcpProviders({ settings, disabled, adding, setAdding, save, onRefresh }: {
  settings: AppSettings; disabled: boolean; adding: boolean; setAdding: (on: boolean) => void;
  save: (update: SettingsUpdate, message?: string) => Promise<boolean>; onRefresh: () => Promise<boolean>;
}) {
  const [probing, setProbing] = useState(false);
  const providers = acpProvidersOf(settings);
  const custom = settings.customAcpProviders ?? [];
  const refresh = async () => {
    setProbing(true);
    await onRefresh();
    setProbing(false);
  };
  const remove = (id: string) => void save({
    customAcpProviders: custom.filter((c) => c.id !== id),
    // The saved choice has to stay a provider that exists.
    ...(settings.acpProviderId === id && { acpProviderId: DEFAULT_ACP_PROVIDER, acpModel: "" }),
  }, "ACP 프로바이더를 삭제했습니다");
  return (
    <Card title="ACP 에이전트 프로바이더" action={
      <div className="flex items-center gap-1">
        <button className={`flex h-6 items-center gap-1 rounded-[6px] px-1.5 text-[12px] text-fg-soft hover:bg-hover hover:text-fg disabled:opacity-50 ${quiet}`}
          disabled={disabled} aria-busy={probing} onClick={() => void refresh()}>
          <RefreshCw size={12} className={probing ? "animate-spin" : ""} />상태 새로고침
        </button>
        <AddButton onClick={() => setAdding(true)}>커스텀 ACP 추가</AddButton>
      </div>
    }>
      {adding && (
        <AcpForm taken={[...providers.map((p) => p.spec.id), ...custom.map((c) => c.id)]} disabled={disabled} cancel={() => setAdding(false)}
          commit={async (spec) => {
            if (await save({ customAcpProviders: [...custom, spec] }, `${spec.name} 프로바이더를 추가했습니다`)) setAdding(false);
          }} />
      )}
      {providers.map(({ spec, available, version, resolvedPath }) => {
        const command = acpCommandLine(spec);
        return (
          <div key={spec.id} data-acp-provider={spec.id} className="flex items-center gap-3 px-4 py-3">
            <ProviderLogo provider="acp" size={16} />
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2">
                <span className="truncate text-[13px] font-medium text-fg" title={spec.id}>{spec.name}</span>
                <span className={badge + " flex items-center gap-1"}><Dot active={available} />{available ? "설치됨" : "미설치"}</span>
                {available && version && <VersionPill version={version} />}
              </div>
              <div className="mt-0.5 truncate font-mono text-[11.5px] leading-[18px] text-fg-muted" title={resolvedPath || command}>
                {command}{spec.defaultModel && ` · ${spec.defaultModel}`}
              </div>
            </div>
            {custom.some((c) => c.id === spec.id) && <RemoveButton name={spec.name} disabled={disabled} onRemove={() => remove(spec.id)} />}
          </div>
        );
      })}
      {!providers.length && <p className={muted + " px-4 py-3.5"}>감지된 정보가 없습니다. 상태를 새로고침하세요.</p>}
      <p className={muted + " px-4 py-2.5"}>로그인과 사용량은 각 CLI에서 관리합니다. 커스텀 명령은 이 컴퓨터에서 그대로 실행되므로 신뢰하는 프로그램만 추가하세요.</p>
    </Card>
  );
}

function AcpForm({ taken, disabled, commit, cancel }: {
  taken: string[]; disabled: boolean; commit: (spec: AcpProviderSpec) => void; cancel: () => void;
}) {
  const [draft, setDraft] = useState(EMPTY_ACP_DRAFT);
  const { spec, errors } = parseAcpDraft(draft, taken);
  const inputs = [
    ["id", "ID", "my-agent", 48], ["name", "이름", "My Agent", 60], ["command", "실행 명령", "my-agent 또는 전체 경로", 1000],
    ["args", "인자 (공백 구분)", "acp --stdio", 2000], ["defaultModel", "기본 모델 (선택)", "CLI 기본 모델", 200],
  ] as const;
  // An empty field is not a mistake yet.
  const problem = inputs.map(([key]) => draft[key].trim() && errors[key]).find(Boolean);
  return (
    <form aria-label="커스텀 ACP 추가" className="space-y-3 px-4 py-3.5" onSubmit={(event) => {
      event.preventDefault();
      if (spec && !disabled) commit(spec);
    }}>
      <div className="grid gap-x-3 gap-y-2.5 @[460px]:grid-cols-2">
        {inputs.map(([key, name, placeholder, maxLength], index) => (
          <label key={key} className="grid min-w-0 gap-1 text-[12px] text-fg-muted">{name}
            <input autoFocus={index === 0} className={field + " outline-none! focus:border-line-3" + (key === "name" ? "" : " font-mono")} placeholder={placeholder}
              maxLength={maxLength} spellCheck={false} autoComplete="off" autoCapitalize="off" value={draft[key]}
              aria-invalid={!!draft[key].trim() && !!errors[key]} onChange={(event) => setDraft({ ...draft, [key]: event.target.value })} />
          </label>
        ))}
      </div>
      <div className="flex items-center justify-end gap-2">
        <span role="status" className="mr-auto min-w-0 text-[12px] leading-[18px] text-danger">{problem}</span>
        <button type="button" className={`${button} btn-ghost`} onClick={cancel}>취소</button>
        <button className={primary(!!spec)} disabled={!spec || disabled}>추가</button>
      </div>
    </form>
  );
}

function authLabel(status: ProviderAuthStatus | undefined, failed: boolean) {
  if (!status) return failed ? "계정 확인 실패" : "계정 확인 중…";
  if (!status.loggedIn) return "로그인 필요";
  return status.method === "api-key" ? "API 키 연결됨" : "OAuth 연결됨";
}

/** One account: who it is, its controls, and how much of its quota is used. */
function AccountItem({ account, available, status, failed, running, jobActive, disabled, onAuth, onDefault, onRemove }: {
  account: ProviderAccount; available: boolean; status?: ProviderAuthStatus; failed: boolean; running?: AuthJob["kind"];
  /** Some account is logging in or out. Only one can at a time. */
  jobActive: boolean; disabled: boolean;
  onAuth: (kind: AuthJob["kind"]) => void; onDefault: () => void; onRemove: () => void;
}) {
  const usage = useUsage().accounts?.find((u) => u.accountId === account.id);
  useEffect(() => {
    void refreshUsage(30_000);
  }, []);
  const loggedIn = !!status?.loggedIn;
  const connected = available && loggedIn;
  const plan = connected ? status?.plan ?? usage?.plan : undefined;
  const text = !available ? "CLI 미감지"
    : loggedIn ? [status?.account, authLabel(status, failed)].filter(Boolean).join(" · ")
    : status?.detail || authLabel(status, failed);
  const kind = running ?? (loggedIn ? "logout" : "login");
  return (
    <div className="px-4 py-3">
      <div className="flex items-center gap-3">
        <div className="flex min-w-0 flex-1 items-center gap-2">
          <span className="truncate text-[13px] font-medium text-fg" title={account.label}>{account.label}</span>
          {account.isDefault ? (
            <span className={badge + " flex items-center gap-1"}>{connected && <Dot active />}기본</span>
          ) : (
            <button className={`shrink-0 rounded-[5px] px-1 text-[11.5px] text-fg-muted hover:bg-hover hover:text-fg ${quiet}`} disabled={disabled}
              onClick={onDefault}>기본으로 설정</button>
          )}
          {plan && <span className={badge + " max-w-[96px] truncate capitalize"}>{plan}</span>}
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {available && (status || failed || running) && (
            <button className={`btn h-7 rounded-[7px] px-2.5 text-[12px] ${quiet}`} disabled={jobActive} aria-busy={!!running}
              title={running === "login" ? "브라우저에서 로그인을 마치세요" : undefined} onClick={() => onAuth(kind)}>
              {running && <RefreshCw size={12} className="animate-spin" />}
              {kind === "logout" ? running ? "해제 중…" : "연결 해제" : running ? "로그인 중…" : "로그인"}
            </button>
          )}
          {!account.isDefault && <RemoveButton name={account.label} disabled={disabled || !!running} onRemove={onRemove} />}
        </div>
      </div>
      <div role="status" className="truncate text-[12px] leading-[18px] text-fg-muted" title={status?.detail || text}>{text}</div>
      {connected && <UsageBars usage={usage} />}
    </div>
  );
}

/** `5H`, `7D`, `Gemini · 5H`. Windows of another length keep the name the provider gave them. */
function windowLabel({ label, windowMinutes }: UsageWindow) {
  const is = (minutes: number, name: RegExp) => (windowMinutes == null ? name.test(label) : windowMinutes === minutes);
  const short = is(300, /(?:^|\D)5\s*(?:h|시간)/i) ? "5H" : is(10080, /주간|weekly/i) ? "7D" : null;
  if (!short) return label.replace(/\s*한도$/, "");
  const split = label.lastIndexOf(" · ");
  return split < 0 ? short : label.slice(0, split + 3) + short;
}

function UsageBars({ usage }: { usage?: ProviderAccountUsage }) {
  if (!usage) return null;
  if (usage.status !== "available" || !usage.windows.length)
    return <p className="mt-1.5 truncate text-[11.5px] text-fg-muted" title={usage.note}>{usage.note || "사용량을 확인할 수 없습니다"}</p>;
  return (
    <div className="mt-2.5 space-y-2.5">
      {usage.windows.map((w) => (
        <div key={w.id}>
          <div className="flex items-center justify-between gap-3 text-[11.5px] leading-4">
            <span className="flex min-w-0 items-center gap-2">
              <span className="truncate font-medium text-fg-soft" title={w.label}>{windowLabel(w)}</span>
              <span className="shrink-0 text-fg-muted tabular-nums">{resetCountdown(w.resetsAt)}</span>
            </span>
            <span className="shrink-0 text-fg-soft tabular-nums" title={[`남음 ${pct(w.remainingPct)}`, resetClock(w.resetsAt)].filter(Boolean).join(" · ")}>{pct(w.usedPct)}</span>
          </div>
          <div className="usage-track mt-1.5 h-[3px]!" role="meter" aria-label={`${w.label} 사용량`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(Math.max(0, Math.min(100, w.usedPct)))}>
            <div className="usage-fill" data-level={w.remainingPct < 15 ? "low" : undefined} style={{ width: pct(w.usedPct) }} />
          </div>
        </div>
      ))}
    </div>
  );
}

/** Asks once, in place, before removing. */
function RemoveButton({ name, disabled, onRemove }: { name: string; disabled: boolean; onRemove: () => void }) {
  const [asking, setAsking] = useState(false);
  return asking ? (
    <button autoFocus className={`btn h-7 rounded-[7px] px-2 text-[12px] text-danger! ${quiet}`} disabled={disabled} aria-label={`${name} 삭제 확인`}
      onBlur={() => setAsking(false)} onClick={onRemove}>삭제</button>
  ) : (
    <button className={`icon-btn h-7! w-7! ${quiet}`} title="삭제" aria-label={`${name} 삭제`} disabled={disabled} onClick={() => setAsking(true)}><Trash2 size={14} /></button>
  );
}

function AddButton({ onClick, children }: { onClick: () => void; children: ReactNode }) {
  return (
    <button className={`flex h-6 items-center gap-1 rounded-[6px] px-1.5 text-[12px] text-fg-soft hover:bg-hover hover:text-fg ${quiet}`} onClick={onClick}>
      <Plus size={13} />{children}
    </button>
  );
}

function AccountForm({ disabled, commit, cancel }: { disabled: boolean; commit: (name: string) => void; cancel: () => void }) {
  const [name, setName] = useState("");
  return (
    <form className="flex items-center gap-2 px-4 py-3" onSubmit={(event) => {
      event.preventDefault();
      if (!disabled && name.trim()) commit(name.trim());
    }}>
      <input autoFocus className={field + " flex-1"} aria-label="계정 이름" placeholder="계정 이름 (예: 팀 계정)" maxLength={40} value={name}
        onChange={(event) => setName(event.target.value)} />
      <button className={primary(!!name.trim())} disabled={disabled || !name.trim()}>추가</button>
      <button type="button" className={`${button} btn-ghost`} onClick={cancel}>취소</button>
    </form>
  );
}

/** Tokens the backend accepts as a context limit, in K. */
const LIMIT_K = { min: 10, max: 10_000 };
/** `400` → 400,000 tokens. Null when it is not a usable limit. */
function parseLimit(text: string): number | null {
  const k = Number(text.trim());
  return text.trim() && k >= LIMIT_K.min && k <= LIMIT_K.max ? Math.round(k * 1000) : null;
}
const limitDigits = (text: string) => text.replace(/[^\d.]/g, "").slice(0, 7);
const KEY_MODELS = ["gemini-4-neon"];

/** When a model counts as full. Models without a limit of their own follow what each run reports. */
function ContextLimits({ settings, disabled, onSave }: {
  settings: AppSettings; disabled: boolean; onSave: (overrides: Record<string, number>) => Promise<boolean>;
}) {
  const overrides = settings.contextWindowOverrides ?? {};
  const [added, setAdded] = useState<string[]>([]);
  const models = new Map((["codex", "claude", "antigravity"] as const).flatMap((provider) =>
    settings[`${providerKey(provider)}Models`].map((m) => [m.slug, { name: m.displayName, provider }] as const)));
  const shown = [...new Set([...KEY_MODELS, ...Object.keys(overrides), ...added])];
  const rest = [...models].filter(([slug]) => slug && !shown.includes(slug));
  const remove = async (slug: string) => {
    const { [slug]: old, ...others } = overrides;
    if (old === undefined || await onSave(others)) setAdded((prev) => prev.filter((s) => s !== slug));
  };
  return (
    <div className="px-4 py-3.5">
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0">
          <div className={label}>모델별 컨텍스트 한도</div>
          <p className={muted}>컨텍스트 링의 기준이 되는 실사용 한도입니다. 프로필에 지정한 한도가 우선합니다.</p>
        </div>
        {rest.length > 0 && (
          <Menu title="모델 추가" chevron={false} trigger={<><Plus size={13} />모델 추가</>}
            className={`flex h-6 shrink-0 items-center gap-1 rounded-[6px] px-1.5 text-[12px] text-fg-soft hover:bg-hover hover:text-fg ${quiet}`}>
            {rest.map(([slug, { name, provider }]) => (
              <button key={slug} type="button" className="menu-item" onClick={() => setAdded((prev) => [...prev, slug])}>
                <ProviderLogo provider={provider} size={13} /><span>{name}</span>
              </button>
            ))}
          </Menu>
        )}
      </div>
      <ul className="mt-2 divide-y-[0.5px] divide-line">
        {shown.map((slug) => (
          <LimitRow key={slug} slug={slug} name={models.get(slug)?.name ?? slug} value={overrides[slug]} disabled={disabled}
            onSave={(tokens) => onSave({ ...overrides, [slug]: tokens })}
            onRemove={overrides[slug] !== undefined || !KEY_MODELS.includes(slug) ? () => void remove(slug) : undefined} />
        ))}
      </ul>
    </div>
  );
}

function LimitRow({ slug, name, value, disabled, onSave, onRemove }: {
  slug: string; name: string; value?: number; disabled: boolean; onSave: (tokens: number) => Promise<boolean>; onRemove?: () => void;
}) {
  const [draft, setDraft] = useState<string>();
  const fallback = defaultContextWindow(slug);
  const current = value ?? fallback;
  const text = draft ?? (value ? String(value / 1000) : "");
  const next = parseLimit(text);
  const dirty = draft !== undefined && next !== null && next !== value;
  const commit = async (tokens: number) => {
    if (!disabled && await onSave(tokens)) setDraft(undefined);
  };
  return (
    <li data-limit={slug} className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2 py-2.5">
      <div className="min-w-0 flex-[1_1_130px]">
        <div className="truncate text-[13px] text-fg" title={slug}>{name}</div>
        <div className="text-[11.5px] leading-[17px] text-fg-muted tabular-nums">
          {value ? `${value.toLocaleString("ko-KR")} · 사용자 설정` : fallback ? `${fallback.toLocaleString("ko-KR")} · 기본값` : "모델 보고값 사용"}
        </div>
      </div>
      <form className="flex items-center gap-1" onSubmit={(event) => {
        event.preventDefault();
        if (dirty) void commit(next);
      }}>
        {[200, 400, 1000].map((k) => (
          <button key={k} type="button" aria-pressed={current === k * 1000} disabled={disabled} className={`segment tabular-nums aria-pressed:border-line-3! ${quiet}`}
            onClick={() => void commit(k * 1000)}>{k}K</button>
        ))}
        <input className={field + " ml-1 h-7! w-[64px] text-right tabular-nums"} inputMode="decimal" aria-label={`${name} 컨텍스트 한도 (K 토큰)`}
          title={`${LIMIT_K.min}–${LIMIT_K.max.toLocaleString("ko-KR")}K`} aria-invalid={!!text && next === null}
          placeholder={fallback ? String(fallback / 1000) : "직접"} value={text} onChange={(event) => setDraft(limitDigits(event.target.value))} />
        <span className="text-[12px] text-fg-muted">K</span>
        {dirty && <button className={`btn btn-primary ml-1 h-7 rounded-[7px] px-2 text-[12px] ${quiet}`} disabled={disabled}>저장</button>}
        <button type="button" className={`icon-btn h-7! w-7! ${onRemove ? "" : "invisible"} ${quiet}`} disabled={disabled || !onRemove}
          title="기본값으로 되돌리기" aria-label={`${name} 한도 해제`} onClick={() => { setDraft(undefined); onRemove?.(); }}><X size={13} /></button>
      </form>
    </li>
  );
}

function ProfileItem({ profile, settings, disabled, onDefault, onEdit, onRemove }: {
  profile: AgentProfile; settings: AppSettings; disabled: boolean; onDefault: () => void; onEdit: () => void; onRemove: () => void;
}) {
  const isDefault = settings.defaultProfileId === profile.id;
  const model = profile.model ? providerModels(settings, profile.provider).find((m) => m.slug === profile.model)?.displayName ?? profile.model : "기본 모델";
  const acp = profile.provider === "acp";
  const detail = [
    acp && providerLabel("acp", profile.acpProviderId ?? defaultAcpProviderId(settings), settings.acpProviders), model, effortLabels[profile.reasoningEffort] ?? profile.reasoningEffort, access.find((a) => a.value === profile.accessMode)?.label,
    !acp && (settings.accounts.find((a) => a.id === profile.accountId)?.label ?? "자동"),
    hasFastMode(profile.provider) && profile.fastMode && "Fast",
    !!profile.contextWindow && `컨텍스트 ${compactTokens(profile.contextWindow)}`,
  ].filter(Boolean).join(" · ");
  return (
    <div className="flex items-center gap-3 px-4 py-3">
      <ProviderLogo provider={profile.provider} size={16} />
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          <span className="truncate text-[13px] font-medium text-fg">{profile.name}</span>
          {profile.role && <span className={badge + " max-w-[96px] truncate"}>{profile.role}</span>}
        </div>
        <div className="mt-0.5 truncate text-[12px] leading-[18px] text-fg-muted" title={detail}>{detail}</div>
      </div>
      <div className="flex shrink-0 items-center gap-1">
        <button aria-pressed={isDefault} title={isDefault ? "새 대화의 기본 프로필 해제" : "새 대화를 이 프로필로 시작"} disabled={disabled}
          className={`h-6 rounded-[6px] border-[0.5px] border-transparent px-2 text-[11.5px] text-fg-faint hover:bg-hover hover:text-fg aria-pressed:border-line-2 aria-pressed:text-fg-soft ${quiet}`}
          onClick={onDefault}>기본</button>
        <button className={`icon-btn h-7! w-7! ${quiet}`} title="편집" aria-label={`${profile.name} 편집`} disabled={disabled} onClick={onEdit}><Pencil size={13} /></button>
        <RemoveButton name={profile.name} disabled={disabled} onRemove={onRemove} />
      </div>
    </div>
  );
}

function ProfileEditor({ profile, settings, disabled, commit, cancel }: {
  profile?: AgentProfile; settings: AppSettings; disabled: boolean; commit: (profile: AgentProfile) => void; cancel: () => void;
}) {
  const [draft, setDraft] = useState<AgentProfile>(() => profile
    ?? { id: "", name: "", provider: "codex", model: "", reasoningEffort: settings.codexReasoningEffort, accessMode: settings.codexAccessMode });
  const set = (patch: Partial<AgentProfile>) => setDraft((d) => ({ ...d, ...patch }));
  const { provider } = draft;
  const models = providerModels(settings, provider);
  const acp = provider === "acp";
  const acpProviders = acpProvidersOf(settings);
  const acpProviderId = acp ? draft.acpProviderId ?? defaultAcpProviderId(settings) : undefined;
  const acpProvider = acpProviders.find((p) => p.spec.id === acpProviderId);
  // What a run with this draft would use, so an effort the model lacks is never shown or saved.
  const { model, reasoningEffort, fastMode } = agentOptions(profileSettings(settings, draft), provider);
  const efforts = reasoningEfforts(settings, provider, model);
  const accounts = settings.accounts.filter((a) => a.provider === provider);
  const [limit, setLimit] = useState(profile?.contextWindow ? String(profile.contextWindow / 1000) : "");
  const contextWindow = parseLimit(limit);
  const badLimit = !!limit && contextWindow === null;
  const ready = !!draft.name.trim() && !badLimit && !disabled;
  const cell = "flex min-w-0 items-center justify-between gap-3 text-[12.5px] text-fg-soft [&>.agent-picker]:min-w-0 [&>.agent-picker]:border-[0.5px] [&>.agent-picker]:border-line-2 [&>.agent-picker]:outline-none!";
  return (
    <form className="space-y-3 px-4 py-3.5" onSubmit={(event) => {
      event.preventDefault();
      if (ready) commit({
        ...draft, acpProviderId, model: draft.model.trim(), name: draft.name.trim(), role: draft.role?.trim() || undefined, reasoningEffort: reasoningEffort || "medium", fastMode,
        systemPrompt: draft.systemPrompt?.trim() || undefined, notes: draft.notes?.trim() || undefined, contextWindow: contextWindow ?? undefined,
      });
    }}>
      <div className="flex gap-2">
        <input autoFocus required className={field + " flex-[2]"} aria-label="이름" placeholder="이름" maxLength={40} value={draft.name} onChange={(e) => set({ name: e.target.value })} />
        <input className={field + " flex-1"} aria-label="역할" placeholder="역할 (예: 구현)" maxLength={12} value={draft.role ?? ""} onChange={(e) => set({ role: e.target.value })} />
      </div>
      <ProviderSegments value={provider} onChange={(next) => next !== provider && set({ provider: next, acpProviderId: undefined, model: "", accountId: undefined, ...(!hasFastMode(next) && { fastMode: undefined }) })} />
      <div className="grid gap-x-8 gap-y-2 @[460px]:grid-cols-2">
        {acp && (
          <div className={cell}>ACP 프로바이더
            <Picker title="ACP 프로바이더" value={acpProviderId} change={(value) => value !== acpProviderId && set({ acpProviderId: value, model: "" })}
              options={[
                ...acpProviders.map(({ spec, available }) => ({ value: spec.id, label: spec.name, desc: available ? undefined : "미설치" })),
                // Deleted in the meantime.
                ...(acpProvider ? [] : [{ value: acpProviderId!, label: acpProviderId!, desc: "등록되지 않음" }]),
              ]} />
          </div>
        )}
        {acp ? (
          <label className={cell}>모델
            <input className={field + " h-[26px]! w-[150px] font-mono outline-none! focus:border-line-3"} placeholder={acpProvider?.spec.defaultModel || "CLI 기본 모델"} maxLength={200}
              spellCheck={false} autoComplete="off" value={draft.model} onChange={(event) => set({ model: event.target.value })} />
          </label>
        ) : (
          <div className={cell}>모델
            <Picker title="모델" value={draft.model} change={(value) => set({ model: value })}
              options={[{ value: "", label: "기본값" }, ...models.map((m) => ({ value: m.slug, label: m.displayName }))]} />
          </div>
        )}
        <div className={cell}>추론 강도
          {efforts.length ? <Picker title={effortTitle(provider)} value={reasoningEffort} change={(value) => set({ reasoningEffort: value })}
            options={efforts.map((value) => ({ value, label: effortLabels[value] ?? value }))} /> : <span className={muted}>모델 기본값</span>}
        </div>
        <div className={cell}>실행 모드
          <Picker title="실행 모드" value={draft.accessMode} options={accessOptions(provider)}
            change={(value) => set({ accessMode: value as AgentProfile["accessMode"] })} />
        </div>
        {!acp && (
          <div className={cell}>계정
            <Picker title="계정" value={draft.accountId ?? ""} change={(value) => set({ accountId: value || undefined })}
              options={[{ value: "", label: "자동 (Failover)" }, ...accounts.map((a) => ({ value: a.id, label: a.label }))]} />
          </div>
        )}
        <label className={cell}>컨텍스트 한도 (K 토큰)
          <input className={field + " h-[26px]! w-[104px] text-right tabular-nums"} inputMode="decimal" placeholder="모델 기본값" value={limit}
            aria-invalid={badLimit} title={badLimit ? `${LIMIT_K.min}–${LIMIT_K.max.toLocaleString("ko-KR")} 사이로 입력하세요` : "비워 두면 모델 기본값을 사용합니다"}
            onChange={(event) => setLimit(limitDigits(event.target.value))} />
        </label>
        {hasFastMode(provider) && (
          <button type="button" role="switch" aria-checked={!!fastMode} className={`${cell} h-[26px] rounded-[6px] text-left ${quiet}`} onClick={() => set({ fastMode: !fastMode })}>
            <span className="flex items-center gap-1.5"><Zap size={13} className="shrink-0 text-fg-muted" />빠른 모드 (Fast)</span>
            <span className="switch" />
          </button>
        )}
      </div>
      <textarea rows={3} aria-label="지침" placeholder="지침 (선택) · 이 프로필로 실행할 때마다 함께 전달됩니다" maxLength={4000} value={draft.systemPrompt ?? ""}
        className={field + " scroll-thin block h-auto! w-full resize-y py-2 leading-[19px]"} onChange={(e) => set({ systemPrompt: e.target.value })} />
      <textarea rows={2} aria-label="위임 기준 / 메모" placeholder="위임 기준 / 메모 (선택) · 어떤 작업을 이 프로필에 맡길지 적어 두세요" maxLength={1000} value={draft.notes ?? ""}
        className={field + " scroll-thin block h-auto! w-full resize-y py-2 leading-[19px]"} onChange={(e) => set({ notes: e.target.value })} />
      <div className="flex justify-end gap-2">
        <button type="button" className={`${button} btn-ghost`} onClick={cancel}>취소</button>
        <button className={primary(ready)} disabled={!ready}>저장</button>
      </div>
    </form>
  );
}

function ProviderSegments({ value, onChange }: { value: AgentProvider; onChange: (provider: AgentProvider) => void }) {
  return (
    <div role="group" aria-label="프로바이더" className="flex flex-wrap gap-1">
      {(["codex", "claude", "antigravity", "acp"] as const).map((id) => (
        <button key={id} type="button" aria-pressed={value === id} className={`segment flex items-center gap-1.5 aria-pressed:border-line-3! ${quiet}`} onClick={() => onChange(id)}>
          <ProviderLogo provider={id} size={12} />{providerNames[id]}
        </button>
      ))}
    </div>
  );
}

function Dot({ active }: { active?: boolean }) {
  return <span aria-hidden className={`size-[6px] shrink-0 rounded-full ${active ? "bg-emerald-400" : "bg-fg-faint"}`} />;
}

function Card({ title, action, children }: { title?: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section>
      {title && (
        <div className="mb-2 flex h-5 items-center justify-between px-1">
          <h3 className="text-[12.5px] font-medium text-fg-muted">{title}</h3>
          {action}
        </div>
      )}
      <div className="divide-y-[0.5px] divide-line rounded-[12px] border-[0.5px] border-line bg-band/65">{children}</div>
    </section>
  );
}

function PathRow({ title, description, value, dirty, disabled, onChange, onSave, children }: {
  title: string; description: string; value: string; dirty: boolean; disabled: boolean;
  onChange: (value: string) => void; onSave: () => void; children?: ReactNode;
}) {
  return (
    <form className={row + " flex-wrap gap-y-3"} onSubmit={(event) => {
      event.preventDefault();
      if (dirty && !disabled) onSave();
    }}>
      <div>
        <div className={label}>{title}</div>
        <div className={muted}>{description}</div>
      </div>
      <div className="flex min-w-0 flex-[1_1_310px] flex-wrap justify-end gap-2">
        <input className={field + " flex-[1_1_145px] font-mono"} aria-label={title} title={value}
          value={value} placeholder="폴더 경로" disabled={disabled} spellCheck={false}
          onChange={(event) => onChange(event.target.value)} />
        {children}
        {(dirty || children) && <button className={primary(dirty)} disabled={!dirty || disabled}>저장</button>}
      </div>
    </form>
  );
}

function Provider({ name, model, configured, hint, disabled, open, toggle, commit }: {
  name: string; model: string; configured: boolean; hint: string | null; disabled: boolean;
  open: boolean; toggle: () => void; commit: (value: string) => void;
}) {
  const trigger = useRef<HTMLButtonElement>(null);
  return (
    <div>
      <button ref={trigger} aria-expanded={open} onClick={toggle} disabled={disabled}
        className={row + " w-full flex-wrap gap-y-2 rounded-[11px] text-left hover:bg-tint/[0.035] " + quiet}>
        <span>
          <span className={label}>{name}</span>
          <span className={muted + " block"}>{model}</span>
        </span>
        <span className="flex items-center gap-3">
          <span className="flex items-center gap-1.5 rounded-full border-[0.5px] border-line bg-sheet px-2 py-1 text-[11.5px] text-fg-soft">
            <Dot active={configured} />{configured ? "설정됨" : "미설정"}
            {configured && hint && <span className="font-mono text-fg-muted">· ****{hint.slice(-4)}</span>}
          </span>
          <ChevronDown size={15} className={`text-fg-muted transition-transform ${open ? "rotate-180" : ""}`} />
        </span>
      </button>
      {open && <KeyEditor name={name} configured={configured} disabled={disabled} commit={commit}
        cancel={() => { toggle(); trigger.current?.focus(); }} />}
    </div>
  );
}

function KeyEditor({ name, configured, disabled, commit, cancel }: {
  name: string; configured: boolean; disabled: boolean; commit: (value: string) => void; cancel: () => void;
}) {
  const [value, setValue] = useState("");
  return (
    <form className="flex flex-wrap items-center justify-end gap-2 px-4 pb-4"
      onKeyDown={(event) => {
        if (event.key === "Escape" && !event.nativeEvent.isComposing) {
          event.preventDefault();
          event.stopPropagation();
          cancel();
        }
      }}
      onSubmit={(event) => {
        event.preventDefault();
        if (!disabled && value.trim()) commit(value.trim());
      }}>
      <input autoFocus type="password" autoComplete="off" className={field + " flex-[1_1_160px] font-mono"}
        aria-label={name + " API 키"} placeholder={configured ? "새 API 키로 교체" : "API 키 입력"}
        value={value} disabled={disabled} onChange={(event) => setValue(event.target.value)} />
      <button className={primary(!!value.trim())} disabled={disabled || !value.trim()}>저장</button>
      {configured && <button type="button" className={button + " hover:text-danger!"} disabled={disabled} onClick={() => commit("")}>삭제</button>}
      <button type="button" className={button + " btn-ghost"} onClick={cancel}>취소</button>
    </form>
  );
}
