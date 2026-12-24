import { access, accessOptions, agentOptions, effortLabels, modelUpdate, Picker, profileSettings, providerKey } from "./AgentControls";
import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  Bot, Check, ChevronDown, FileJson, Folder, FolderOpen, ImageUp, Images, Info, Keyboard,
  Pencil, Plug, Plus, Puzzle, KeyRound, RefreshCw, RotateCcw, SlidersHorizontal, Trash2, X,
} from "lucide-react";
import { api, errorText, isTauri, mediaSrc, pickFolder, pickMediaFiles } from "../api";
import { PluginsSettings } from "./PluginsSettings";
import { ProviderLogo, providerNames } from "./ProviderLogo";
import type { PluginInfo, AgentProfile, AgentProvider, AppSettings, AppTheme, ProviderAccount, ProviderAccountAuthStatus, ProviderAccountUsage, ProviderAuthStatus, SettingsUpdate } from "../types";
import { bundledWallpaper, GLASS_BLUR, GLASS_OPACITY, isGlassTheme, THEMES, toCssUrl, updateTheme, useTheme } from "../lib/theme";
import { pct, refreshUsage, resetClock, resetIn, useUsage } from "../lib/usage";
import { setQuotaPosition, setToggle, useQuotaPosition, useToggle, type TogglePref } from "../lib/prefs";
import { ModalSurface } from "./ModalSurface";

interface Props {
  plugins: PluginInfo[];
  settings: AppSettings | null;
  onChange: (s: AppSettings) => void;
  onClose: () => void;
  onToast: (msg: string, kind?: "info" | "error") => void;
}

const categories = [
  ["일반", SlidersHorizontal], ["프로바이더", Plug], ["에이전트", Bot], ["이미지 API", KeyRound], ["플러그인", Puzzle], ["단축키", Keyboard],
] as const;
type Category = (typeof categories)[number][0];
const folders = [
  [Images, "assets/", "캔버스에 추가한 이미지와 영상"],
  [Folder, "scratch/", "에이전트의 임시 작업 파일"],
  [FileJson, "board.json", "로컬 보드의 배치와 메모"],
] as const;
const IS_MAC = typeof navigator !== "undefined" && /Mac/i.test(navigator.platform || navigator.userAgent);
const ALT = IS_MAC ? "Option" : "Alt";
const shortcuts: [string, string[][], string?][] = [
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
  ], `입력창에 커서가 있을 때 ${ALT}+방향키는 단어 단위 이동·선택에 쓰입니다.`],
  ["에이전트", [
    ["메시지 전송", "Enter"], ["줄바꿈", "Shift", "Enter"], ["모달 닫기 · 선택 해제", "Esc"],
  ]],
];

const row = "flex items-center justify-between gap-4 px-4 py-3.5";
const label = "text-[13.5px] font-medium text-fg";
const muted = "text-[12px] leading-5 text-fg-muted";
const field = "h-8 min-w-0 rounded-[8px] border-[0.5px] border-line-2 bg-sheet px-2.5 text-[12px] text-fg hover:border-line-3";
const button = "btn h-8 shrink-0 rounded-[8px] text-[12px]";
const primary = (enabled: boolean) => enabled ? button + " btn-primary" : button;
const keycap = "rounded-[5px] border-[0.5px] border-line-2 bg-layer-1 px-1.5 py-0.5 font-mono text-[11.5px] text-fg-soft";

/** Same quiet focus as the transcript: the global outline is blue on the light theme. */
const quiet = "outline-none! focus-visible:ring-1 focus-visible:ring-line-3";
const badge = "shrink-0 rounded-full border-[0.5px] border-line-2 px-1.5 text-[11px] leading-[17px] text-fg-muted";

type AuthJob = { accountId: string; kind: "login" | "logout"; done: Promise<void> };
/** A browser login can outlive this modal, so reopening Settings must still see it. */
let authJob: AuthJob | null = null;

/** Drains a request sent before the accounts changed, then reads the new numbers. */
const reloadUsage = () => void refreshUsage(Infinity).then(() => refreshUsage(0));

const cliPaths = [
  ["codexPath", "Codex", "비워두면 PATH에서 자동 감지합니다."],
  ["claudePath", "Claude Code", "비워두면 PATH와 ~/.local/bin에서 찾습니다."],
  ["agyPath", "Antigravity (agy)", "비워두면 PATH와 기본 설치 위치에서 찾습니다."],
] as const;
type PathKey = (typeof cliPaths)[number][0];

export function SettingsModal({ plugins, settings, onChange, onClose, onToast }: Props) {
  const [category, setCategory] = useState<Category>("일반");
  const [rootDraft, setRootDraft] = useState<string>();
  const [pathDrafts, setPathDrafts] = useState<Partial<Record<PathKey, string>>>({});
  const [busy, setBusy] = useState<"refresh" | "save" | null>("refresh");
  const [refreshId, setRefreshId] = useState(0);
  const [editing, setEditing] = useState<string | null>(null);
  const locked = busy !== null;
  const root = rootDraft ?? settings?.spacesRoot ?? "";
  const [provider, setProvider] = useState<AgentProvider>("codex");
  // Null until the first probe answers: "not logged in" is never assumed.
  const [auth, setAuth] = useState<ProviderAccountAuthStatus[] | null>(null);
  const [authFailed, setAuthFailed] = useState(false);
  const [job, setJob] = useState<AuthJob | null>(authJob);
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
    if (authJob) return;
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
        authJob = null;
      }
      reloadUsage();
      api.getSettings().then(onChange, () => {});
    };
    authJob = { accountId: account.id, kind, done: run() };
    setJob(authJob);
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
        else onClose();
      }}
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
              onClick={() => { setEditing(null); setCategory(name); }}
              className={`flex h-8 shrink-0 items-center gap-2.5 rounded-[8px] px-2.5 text-[13px] transition-colors max-sm:justify-center max-sm:px-0 ${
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
              <button className="icon-btn" title="닫기 (Esc)" aria-label="닫기" onClick={onClose}><X size={16} /></button>
            </div>
          </header>
          <div key={category} className="scroll-thin @container flex-1 space-y-6 overflow-y-auto px-8 py-6 max-sm:px-4">
            {category === "플러그인" && <PluginsSettings plugins={plugins} onToast={onToast} />}
            {!settings && category !== "플러그인" && category !== "단축키" && (
              <Card><div className={row}>{locked ? "설정을 불러오는 중…" : "설정을 불러오지 못했습니다."}{retry}</div></Card>
            )}
            {category === "일반" && <Appearance onToast={onToast} />}
            {category === "일반" && (
              <Card title="알림">
                <ToggleRow pref="notifyOnComplete" title="작업 완료 알림" description="앱이 백그라운드에 있을 때 OS 알림 표시" />
                <ToggleRow pref="notifySound" title="완료 알림음" description="작업 완료 시 은은한 알림음 재생" />
              </Card>
            )}
            {settings && category === "일반" && (
              <>
                <Card title="저장 공간">
                  <PathRow title="Space 기본 폴더" description="새 Space를 저장할 위치입니다." value={root}
                    disabled={locked} dirty={!!root.trim() && root.trim() !== settings.spacesRoot}
                    onChange={setRootDraft} onSave={async () => {
                      if (await save({ spacesRoot: root.trim() }, "기본 폴더를 저장했습니다")) setRootDraft(undefined);
                    }}>
                    <button type="button" className={button} disabled={!isTauri || locked} onClick={browse}>
                      <FolderOpen size={14} /> 찾아보기
                    </button>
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
                <div className="flex items-stretch gap-2">
                  <div role="group" aria-label="프로바이더" className="grid min-w-0 flex-1 grid-cols-3 gap-1.5">
                    {providers.map(({ id, title, available, version }) => (
                      <button key={id} aria-pressed={provider === id} title={[title, available ? version : "CLI 미감지"].filter(Boolean).join(" · ")}
                        onClick={() => { setEditing(null); setProvider(id); }}
                        className={`flex min-w-0 items-center gap-2 rounded-[9px] border-[0.5px] border-line px-3 py-2 text-left hover:bg-tint/5 aria-pressed:border-line-3 aria-pressed:bg-tint/[0.07] ${quiet}`}>
                        <ProviderLogo provider={id} size={15} />
                        <span className="min-w-0">
                          <span className="flex items-center gap-1.5 text-[12.5px] font-medium text-fg"><span className="truncate">{title}</span><Dot active={available} /></span>
                          <span className="block truncate text-[11.5px] text-fg-muted tabular-nums">{available ? /\d+(\.\d+)+/.exec(version ?? "")?.[0] ?? "감지됨" : "미감지"}</span>
                        </span>
                      </button>
                    ))}
                  </div>
                  <button className={`icon-btn h-auto! ${quiet}`} title="다시 확인" aria-label="다시 확인" disabled={locked} onClick={refresh}>
                    <RefreshCw size={14} className={busy === "refresh" ? "animate-spin" : ""} />
                  </button>
                </div>
                <Card title="계정" action={<AddButton onClick={() => setEditing("account")}>계정 추가</AddButton>}>
                  {editing === "account" && (
                    <AccountForm disabled={locked} cancel={() => setEditing(null)} commit={async (name) => {
                      if (!(await mutate(() => api.addProviderAccount(provider, name), "계정을 추가했습니다"))) return;
                      setEditing(null);
                      void loadAuth();
                      reloadUsage();
                    }} />
                  )}
                  {settings.accounts.filter((a) => a.provider === provider).map((account) => (
                    <AccountItem key={account.id} account={account} available={!!settings[`${providerKey(provider)}Available`]}
                      status={auth?.find((a) => a.accountId === account.id)} failed={authFailed}
                      running={job?.accountId === account.id ? job.kind : undefined} jobActive={job !== null} disabled={locked}
                      onAuth={(kind) => changeAuth(account, kind)}
                      onUpdate={(patch) => void mutate(() => api.updateProviderAccount(account.id, patch))}
                      onRemove={async () => {
                        if (await mutate(() => api.removeProviderAccount(account.id), "계정을 삭제했습니다")) reloadUsage();
                      }} />
                  ))}
                </Card>
                <Card title="자동 이어달리기">
                  <SwitchRow title="한도 도달 시 자동 전환" description="실행 중 크레딧·한도에 도달하면 같은 프로바이더의 다음 활성 계정으로 자동 이어달리기"
                    on={settings.autoFailover} disabled={locked} onClick={() => void save({ autoFailover: !settings.autoFailover })} />
                </Card>
                <QuotaPlacement />
                <details className="group rounded-[12px] border-[0.5px] border-line bg-band/65">
                  <summary className={`flex cursor-pointer list-none items-center justify-between rounded-[11px] px-4 py-3 text-[13px] text-fg-soft hover:bg-tint/[0.035] [&::-webkit-details-marker]:hidden ${quiet}`}>
                    고급 · CLI 경로
                    <ChevronDown size={15} className="text-fg-muted transition-transform group-open:rotate-180" />
                  </summary>
                  <div className="divide-y-[0.5px] divide-line border-t-[0.5px] border-line">
                    {cliPaths.map(([key, title, description]) => {
                      const value = pathDrafts[key] ?? settings[key];
                      return (
                        <PathRow key={key} title={title} description={description} value={value} disabled={locked} dirty={value.trim() !== settings[key]}
                          onChange={(next) => setPathDrafts((d) => ({ ...d, [key]: next }))}
                          onSave={async () => {
                            if (!(await save({ [key]: value.trim() }, "실행 파일 경로를 저장했습니다"))) return;
                            setPathDrafts((d) => ({ ...d, [key]: undefined }));
                            void loadAuth();
                          }} />
                      );
                    })}
                  </div>
                </details>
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
                <Defaults provider={provider} onProvider={setProvider} settings={settings} disabled={locked} save={save} />
              </>
            )}
            {settings && category === "이미지 API" && (
              <>
                <div className="flex gap-2.5 rounded-[10px] border border-line bg-band px-4 py-3 text-[12px] leading-relaxed text-fg-soft">
                  <Info size={15} className="mt-0.5 shrink-0 text-fg-muted" />
                  <div>
                    API 키는 로컬 <code className="break-all">~/.sietch/secrets.json</code>에만 저장되며 원문은 다시 표시되지 않습니다.
                    <p className="mt-1 text-fg-muted">클라우드 이미지 빠른 생성과 에이전트의 <code>/generate</code>에 선택적으로 사용됩니다.</p>
                  </div>
                </div>
                <Card title="연결된 프로바이더">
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
                </Card>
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

const SWATCH: Record<AppTheme, { bg: string; tile: string; rim: string; ink: string; glass?: boolean }> = {
  dark: { bg: "#18181b", tile: "#111113", rim: "rgba(255,255,255,0.1)", ink: "rgba(233,233,233,0.5)" },
  light: { bg: "#e8e8ec", tile: "#f8f8fa", rim: "rgba(0,0,0,0.1)", ink: "rgba(24,24,27,0.35)" },
  "glass-anime": { bg: "", tile: "rgba(17,17,21,0.6)", rim: "rgba(255,255,255,0.2)", ink: "rgba(244,244,246,0.6)", glass: true },
  "liquid-glass": { bg: "", tile: "rgba(13,19,36,0.5)", rim: "rgba(255,255,255,0.32)", ink: "rgba(242,245,251,0.7)", glass: true },
};
const IMAGE_EXT = /\.(png|jpe?g|webp|gif|bmp|avif)$/i;

function Appearance({ onToast }: { onToast: Props["onToast"] }) {
  const { theme, customWallpaper, glassBlur, glassOpacity } = useTheme();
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
      <div role="radiogroup" aria-label="테마" className="grid grid-cols-2 gap-2 p-3 @[560px]:grid-cols-4">
        {THEMES.map(({ id, label, hint }) => {
          const sw = SWATCH[id];
          const bg = sw.glass
            ? `${toCssUrl(id === theme && customWallpaper ? mediaSrc(customWallpaper) : bundledWallpaper(id))} center / cover, ${id === "liquid-glass" ? "#0d1324" : "#0c0c11"}`
            : sw.bg;
          const tile = {
            background: sw.tile,
            boxShadow: `inset 0 0 0 0.5px ${sw.rim}${sw.glass ? ", inset 0 1px 0 rgba(255,255,255,0.18)" : ""}`,
            backdropFilter: sw.glass ? "blur(6px) saturate(160%)" : undefined,
            WebkitBackdropFilter: sw.glass ? "blur(6px) saturate(160%)" : undefined,
          };
          return (
            <button key={id} role="radio" aria-checked={theme === id} aria-pressed={theme === id} className="theme-card" onClick={() => updateTheme({ theme: id })}>
              <span className="theme-swatch" style={{ background: bg }} aria-hidden>
                <span />
                <span style={tile} />
                <span style={tile} className="flex flex-col justify-end p-[3px]">
                  <span className="block h-[6px] rounded-[3px]" style={{ background: sw.ink, opacity: 0.55 }} />
                </span>
              </span>
              <span className="flex items-start justify-between gap-1.5 px-1">
                <span className="min-w-0">
                  <span className="block text-[12.5px] leading-snug font-medium text-fg">{label}</span>
                  <span className="mt-0.5 block text-[11.5px] leading-snug whitespace-normal text-fg-muted">{hint}</span>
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
    <Card>
      <div className={row + " flex-wrap gap-y-2"}>
        <span className={label}>한도 링 표시 위치</span>
        <div role="group" aria-label="한도 링 표시 위치" className="flex gap-1">
          {([["rail", "좌측 하단"], ["topbar", "상단 중앙"]] as const).map(([value, name]) => (
            <button key={value} aria-pressed={position === value} className="segment" onClick={() => setQuotaPosition(value)}>{name}</button>
          ))}
        </div>
      </div>
    </Card>
  );
}

function authLabel(status: ProviderAuthStatus | undefined, failed: boolean) {
  if (!status) return failed ? "계정 확인 실패" : "계정 확인 중…";
  if (!status.loggedIn) return "로그인 필요";
  return status.method === "api-key" ? "API 키 연결됨" : "OAuth 연결됨";
}

/** One account: who it is, what is left of its quota, and its controls. */
function AccountItem({ account, available, status, failed, running, jobActive, disabled, onAuth, onUpdate, onRemove }: {
  account: ProviderAccount; available: boolean; status?: ProviderAuthStatus; failed: boolean; running?: AuthJob["kind"];
  /** Some account is logging in or out. Only one can at a time. */
  jobActive: boolean; disabled: boolean;
  onAuth: (kind: AuthJob["kind"]) => void; onUpdate: (patch: Partial<Pick<ProviderAccount, "enabled" | "isDefault">>) => void; onRemove: () => void;
}) {
  const usage = useUsage().accounts?.find((u) => u.accountId === account.id);
  useEffect(() => {
    void refreshUsage(30_000);
  }, []);
  const loggedIn = !!status?.loggedIn;
  const text = available ? [authLabel(status, failed), loggedIn && status?.account, loggedIn && status?.plan].filter(Boolean).join(" · ") : "CLI 미감지";
  const kind = running ?? (loggedIn ? "logout" : "login");
  return (
    <div className="px-4 py-3">
      <div className="flex flex-wrap items-center justify-end gap-x-3 gap-y-2">
        <div className="min-w-0 flex-[1_1_200px]">
          <div className="flex h-[18px] items-center gap-2">
            <Dot active={available && loggedIn} />
            <span className="truncate text-[13px] font-medium text-fg">{account.label}</span>
            {account.isDefault ? <span className={badge}>기본</span> : (
              <button className={`shrink-0 rounded-[5px] px-1 text-[11.5px] text-fg-faint hover:bg-hover hover:text-fg ${quiet}`} disabled={disabled}
                onClick={() => onUpdate({ isDefault: true })}>기본으로 설정</button>
            )}
          </div>
          <div role="status" className="mt-0.5 truncate pl-[14px] text-[12px] leading-[18px] text-fg-muted" title={status?.detail || text}>{text}</div>
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          {available && (status || failed || running) && (
            <button className={`btn h-7 rounded-[7px] text-[12px] ${kind === "logout" ? "btn-ghost" : ""} ${quiet}`} disabled={jobActive} aria-busy={!!running}
              title={running === "login" ? "브라우저에서 로그인을 마치세요" : undefined} onClick={() => onAuth(kind)}>
              {running && <RefreshCw size={12} className="animate-spin" />}
              {kind === "logout" ? running ? "로그아웃 중…" : "로그아웃" : running ? "로그인 중…" : "로그인"}
            </button>
          )}
          <button role="switch" aria-checked={account.enabled} aria-label={`${account.label} Failover`} title="한도 도달 시 자동 전환 대상에 포함" disabled={disabled}
            className={`flex h-7 items-center gap-1.5 rounded-[7px] pr-1 pl-2 text-[11.5px] text-fg-muted hover:bg-hover ${quiet}`}
            onClick={() => onUpdate({ enabled: !account.enabled })}>
            Failover<span className="switch mr-0!" />
          </button>
          {account.isDefault ? <span className="w-7" aria-hidden /> : <RemoveButton name={account.label} disabled={disabled || !!running} onRemove={onRemove} />}
        </div>
      </div>
      {loggedIn && <UsageBars usage={usage} />}
    </div>
  );
}

function UsageBars({ usage }: { usage?: ProviderAccountUsage }) {
  if (!usage) return null;
  if (usage.status !== "available" || !usage.windows.length)
    return <p className="mt-1.5 truncate pl-[14px] text-[11.5px] text-fg-faint" title={usage.note}>{usage.note || "사용량을 확인할 수 없습니다"}</p>;
  return (
    <div className="mt-2 grid grid-cols-[repeat(auto-fill,minmax(180px,1fr))] gap-x-5 gap-y-1 pl-[14px]">
      {usage.windows.map((w) => (
        <div key={w.id} className="flex items-center gap-2 text-[11.5px] text-fg-muted"
          title={[`${w.label} · ${pct(w.remainingPct)} 남음`, resetClock(w.resetsAt), resetIn(w.resetsAt)].filter(Boolean).join(" · ")}>
          <span className="shrink-0">{w.label.replace(/\s*한도$/, "")}</span>
          <span className="usage-track h-[3px]! min-w-6 flex-1" role="meter" aria-label={`${w.label} 남은 사용량`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(w.remainingPct)}>
            <span className="usage-fill block" data-level={w.remainingPct < 15 ? "low" : undefined} style={{ width: pct(w.remainingPct) }} />
          </span>
          <span className="w-8 shrink-0 text-right text-fg-soft tabular-nums">{pct(w.remainingPct)}</span>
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
      <button className={`${primary(!!name.trim())} ${quiet}`} disabled={disabled || !name.trim()}>추가</button>
      <button type="button" className={`${button} btn-ghost ${quiet}`} onClick={cancel}>취소</button>
    </form>
  );
}

function ProfileItem({ profile, settings, disabled, onDefault, onEdit, onRemove }: {
  profile: AgentProfile; settings: AppSettings; disabled: boolean; onDefault: () => void; onEdit: () => void; onRemove: () => void;
}) {
  const isDefault = settings.defaultProfileId === profile.id;
  const model = profile.model ? settings[`${providerKey(profile.provider)}Models`].find((m) => m.slug === profile.model)?.displayName ?? profile.model : "기본 모델";
  const detail = [
    model, effortLabels[profile.reasoningEffort] ?? profile.reasoningEffort, access.find((a) => a.value === profile.accessMode)?.label,
    settings.accounts.find((a) => a.id === profile.accountId)?.label ?? "자동",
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
  const models = settings[`${providerKey(provider)}Models`];
  // What a run with this draft would use, so an effort the model lacks is never shown or saved.
  const { model, reasoningEffort } = agentOptions(profileSettings(settings, draft), provider);
  const efforts = models.find((m) => m.slug === model)?.reasoningEfforts ?? [];
  const accounts = settings.accounts.filter((a) => a.provider === provider);
  const ready = !!draft.name.trim() && !disabled;
  const cell = "flex min-w-0 items-center justify-between gap-3 text-[12.5px] text-fg-soft [&>.agent-picker]:min-w-0 [&>.agent-picker]:border-[0.5px] [&>.agent-picker]:border-line-2 [&>.agent-picker]:outline-none!";
  return (
    <form className="space-y-3 px-4 py-3.5" onSubmit={(event) => {
      event.preventDefault();
      if (ready) commit({
        ...draft, name: draft.name.trim(), role: draft.role?.trim() || undefined, reasoningEffort: reasoningEffort || "medium",
        systemPrompt: draft.systemPrompt?.trim() || undefined,
      });
    }}>
      <div className="flex gap-2">
        <input autoFocus required className={field + " flex-[2]"} aria-label="이름" placeholder="이름" maxLength={40} value={draft.name} onChange={(e) => set({ name: e.target.value })} />
        <input className={field + " flex-1"} aria-label="역할" placeholder="역할 (예: 구현)" maxLength={12} value={draft.role ?? ""} onChange={(e) => set({ role: e.target.value })} />
      </div>
      <ProviderSegments value={provider} onChange={(next) => next !== provider && set({ provider: next, model: "", accountId: undefined })} />
      <div className="grid gap-x-8 gap-y-2 @[460px]:grid-cols-2">
        <div className={cell}>모델
          <Picker title="모델" value={draft.model} change={(value) => set({ model: value })}
            options={[{ value: "", label: "기본값" }, ...models.map((m) => ({ value: m.slug, label: m.displayName }))]} />
        </div>
        <div className={cell}>추론 강도
          {efforts.length ? <Picker title="추론 강도" value={reasoningEffort} change={(value) => set({ reasoningEffort: value })}
            options={efforts.map((value) => ({ value, label: effortLabels[value] ?? value }))} /> : <span className={muted}>모델 기본값</span>}
        </div>
        <div className={cell}>실행 모드
          <Picker title="실행 모드" value={draft.accessMode} options={accessOptions(provider)}
            change={(value) => set({ accessMode: value as AgentProfile["accessMode"] })} />
        </div>
        <div className={cell}>계정
          <Picker title="계정" value={draft.accountId ?? ""} change={(value) => set({ accountId: value || undefined })}
            options={[{ value: "", label: "자동 (Failover)" }, ...accounts.map((a) => ({ value: a.id, label: a.label }))]} />
        </div>
      </div>
      <textarea rows={3} aria-label="지침" placeholder="지침 (선택) · 이 프로필로 실행할 때마다 함께 전달됩니다" maxLength={4000} value={draft.systemPrompt ?? ""}
        className={field + " scroll-thin block h-auto! w-full resize-y py-2 leading-[19px]"} onChange={(e) => set({ systemPrompt: e.target.value })} />
      <div className="flex justify-end gap-2">
        <button type="button" className={`${button} btn-ghost ${quiet}`} onClick={cancel}>취소</button>
        <button className={`${primary(ready)} ${quiet}`} disabled={!ready}>저장</button>
      </div>
    </form>
  );
}

function ProviderSegments({ value, onChange }: { value: AgentProvider; onChange: (provider: AgentProvider) => void }) {
  return (
    <div role="group" aria-label="프로바이더" className="flex flex-wrap gap-1">
      {(["codex", "claude", "antigravity"] as const).map((id) => (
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
      <div className="divide-y divide-line rounded-[12px] border-[0.5px] border-line bg-band/65">{children}</div>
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
          value={value} placeholder={children ? "폴더 경로" : "PATH 자동 감지"} disabled={disabled} spellCheck={false}
          onChange={(event) => onChange(event.target.value)} />
        {children}
        {(dirty || children) && <button className={primary(dirty)} disabled={!dirty || disabled}>저장</button>}
      </div>
    </form>
  );
}

/** What a conversation without a profile runs with. */
function Defaults({ provider, onProvider, settings, disabled, save }: {
  provider: AgentProvider; onProvider: (provider: AgentProvider) => void; settings: AppSettings; disabled: boolean; save: (update: SettingsUpdate) => void;
}) {
  const key = providerKey(provider);
  const models = settings[`${key}Models`];
  const { model: slug, reasoningEffort: effort, accessMode } = agentOptions(settings, provider);
  const model = models.find((option) => option.slug === slug);
  const efforts = model?.reasoningEfforts ?? [];

  return (
    <Card title="기본 모델 설정">
      <div className="px-4 py-3"><ProviderSegments value={provider} onChange={onProvider} /></div>
      <Dropdown title="기본 모델" description={model?.slug ?? "CLI 기본값"}
        disabled={disabled || !model} value={model?.slug ?? ""} onChange={(value) => save(modelUpdate(settings, provider, value))}
        options={models.map(({ slug, displayName }) => ({
          value: slug, label: displayName === slug ? slug : `${displayName} · ${slug}`,
        }))} />
      {efforts.length > 0 && <Dropdown title="기본 추론 강도" description="답변에 들이는 추론량입니다."
        disabled={disabled || !efforts.length} value={effort ?? ""}
        onChange={(value) => save({ [`${key}ReasoningEffort`]: value })}
        options={efforts.map((value) => ({ value, label: effortLabels[value] ?? value }))} />}
      <Dropdown title="기본 실행 모드" description="에이전트가 묻지 않고 할 수 있는 범위입니다." disabled={disabled} value={accessMode ?? ""}
        onChange={(value) => save({ [`${key}AccessMode`]: value })} options={accessOptions(provider)} />
    </Card>
  );
}

function Dropdown({ title, description, disabled, value, onChange, options }: {
  title: string; description: string; disabled: boolean; value: string;
  onChange: (value: string) => void; options: { value: string; label: string; desc?: string }[];
}) {
  return (
    <div className={row + " flex-wrap gap-y-2"}>
      <span className="min-w-0">
        <span className={label}>{title}</span>
        <span className={muted + " block truncate"}>{description}</span>
      </span>
      <div className="max-w-full [&>.agent-picker]:max-w-[220px]">
        {disabled ? <span className={muted}>{options.find((o) => o.value === value)?.label ?? "자동"}</span>
          : <Picker title={title} value={value} options={options} change={onChange} />}
      </div>
    </div>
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
        className={row + " w-full flex-wrap gap-y-2 rounded-[11px] text-left hover:bg-tint/[0.035]"}>
        <span>
          <span className={label}>{name}</span>
          <span className={muted + " block"}>{model}</span>
        </span>
        <span className="flex items-center gap-3">
          <span className="flex items-center gap-1.5 rounded-full border border-line bg-sheet px-2 py-1 text-[11.5px] text-fg-soft">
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
