import { accessOptions, agentOptions, modelUpdate, Picker, providerKey } from "./AgentControls";
import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  Bot, Check, ChevronDown, FileJson, Folder, FolderOpen, ImageUp, Images, Info, Keyboard,
  Puzzle, KeyRound, RefreshCw, RotateCcw, SlidersHorizontal, X,
} from "lucide-react";
import { api, errorText, isTauri, mediaSrc, pickFolder, pickMediaFiles } from "../api";
import { PluginsSettings } from "./PluginsSettings";
import { ProviderLogo } from "./ProviderLogo";
import type { PluginInfo, AgentProvider, AppSettings, AppTheme, ProviderAuthSnapshot, ProviderAuthStatus, ProviderUsage, SettingsUpdate } from "../types";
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
  ["일반", SlidersHorizontal], ["에이전트", Bot], ["이미지 API", KeyRound], ["플러그인", Puzzle], ["단축키", Keyboard],
] as const;
type Category = (typeof categories)[number][0];
const effortNames: Record<string, string> = {
  low: "낮음", medium: "보통", high: "높음", xhigh: "매우 높음", max: "최대", ultra: "최상",
};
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

type AuthJob = { provider: AgentProvider; kind: "login" | "logout"; done: Promise<void> };
/** A browser login can outlive this modal, so reopening Settings must still see it. */
let authJob: AuthJob | null = null;

export function SettingsModal({ plugins, settings, onChange, onClose, onToast }: Props) {
  const [category, setCategory] = useState<Category>("일반");
  const [rootDraft, setRootDraft] = useState<string>();
  const [pathDraft, setPathDraft] = useState<string>();
  const [busy, setBusy] = useState<"refresh" | "save" | null>("refresh");
  const [refreshId, setRefreshId] = useState(0);
  const [editing, setEditing] = useState<string | null>(null);
  const locked = busy !== null;
  const root = rootDraft ?? settings?.spacesRoot ?? "";
  const path = pathDraft ?? settings?.codexPath ?? "";
  const [agyDraft, setAgyDraft] = useState<string>();
  const [provider, setProvider] = useState<AgentProvider>("codex");
  const agyPath = agyDraft ?? settings?.agyPath ?? "";
  const [claudeDraft, setClaudeDraft] = useState<string>();
  const claudePath = claudeDraft ?? settings?.claudePath ?? "";
  // Null until the first probe answers: "not logged in" is never assumed.
  const [auth, setAuth] = useState<ProviderAuthSnapshot | null>(null);
  const [authFailed, setAuthFailed] = useState(false);
  const [job, setJob] = useState<AuthJob | null>(authJob);
  const authProbe = useRef(0);
  const providers = [
    { id: "codex", name: "Codex", title: "Codex CLI", available: settings?.codexAvailable, version: settings?.codexVersion },
    { id: "antigravity", name: "AGY", title: "Antigravity CLI", available: settings?.agyAvailable, version: settings?.agyVersion },
    { id: "claude", name: "Claude", title: "Claude Code", available: settings?.claudeAvailable, version: settings?.claudeVersion?.replace(" (Claude Code)", "") },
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
      const next = await api.getProviderAuth();
      if (probe !== authProbe.current) return;
      setAuth(next);
      setAuthFailed(false);
    } catch {
      if (probe === authProbe.current) setAuthFailed(true);
    }
  }

  function changeAuth(target: AgentProvider, kind: AuthJob["kind"]) {
    if (authJob) return;
    const name = providers.find((p) => p.id === target)!.title;
    const run = async () => {
      try {
        const status = await (kind === "login" ? api.loginProviderOAuth(target) : api.logoutProviderOAuth(target));
        authProbe.current++;
        setAuth((prev) => prev && { ...prev, [target]: status });
        if (status.loggedIn === (kind === "login")) onToast(`${name} ${kind === "login" ? "로그인했습니다" : "로그아웃했습니다"}`);
        else onToast(status.detail || `${name} ${kind === "login" ? "로그인이 완료되지 않았습니다" : "로그아웃하지 못했습니다"}`, "error");
      } catch (err) {
        onToast(`${name} · ${errorText(err)}`, "error");
      } finally {
        authJob = null;
      }
      // Drain a usage request sent before the account changed, then read the new numbers.
      void refreshUsage(Infinity).then(() => refreshUsage(0));
      api.getSettings().then(onChange, () => {});
    };
    authJob = { provider: target, kind, done: run() };
    setJob(authJob);
  }

  function refresh() {
    setBusy("refresh");
    setRefreshId((id) => id + 1);
  }

  async function save(update: SettingsUpdate, message?: string) {
    if (locked) return false;
    setBusy("save");
    try {
      onChange(await api.updateSettings(update));
      if (message) onToast(message);
      return true;
    } catch (err) {
      onToast(update.geminiApiKey !== undefined || update.openaiApiKey !== undefined
        ? "API 키를 변경하지 못했습니다."
        : `설정을 저장하지 못했습니다: ${errorText(err)}`, "error");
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
            {settings && category === "에이전트" && (
              <>
                <Card>
                  <div className={row}>
                    <span className={label}>기본값을 설정할 CLI</span>
                    {retry}
                  </div>
                  <div className="grid gap-2 p-3 @[480px]:grid-cols-3">
                    {providers.map(({ id, title, available, version }) => (
                      <button key={id} aria-pressed={provider === id} onClick={() => setProvider(id)}
                        className="min-w-0 rounded-[9px] border border-line px-3 py-3 text-left hover:bg-tint/5 aria-pressed:border-accent aria-pressed:bg-base">
                        <span className={label + " flex items-center gap-2"}><ProviderLogo provider={id} size={15} /><span className="truncate">{title}</span></span>
                        <span role="status" className={muted + " mt-1.5 flex items-center gap-1.5"}>
                          <Dot active={available} />
                          <span className="truncate" title={version ?? undefined}>{available ? version || "감지됨" : "CLI 미감지"}</span>
                        </span>
                        {available && (
                          <span className={muted + " flex items-center gap-1.5"}>
                            <Dot active={auth?.[id].loggedIn} />{authLabel(auth?.[id], authFailed)}
                          </span>
                        )}
                      </button>
                    ))}
                  </div>
                  <AccountRow available={!!settings[`${providerKey(provider)}Available`]} status={auth?.[provider]} failed={authFailed}
                    running={job?.provider === provider ? job.kind : undefined} disabled={job !== null}
                    onAction={(kind) => changeAuth(provider, kind)} />
                </Card>
                <UsageCard />
                <QuotaPlacement />
                <Defaults provider={provider} settings={settings} disabled={locked} save={save} />
                <Card title="고급 경로">
                  <PathRow title="Codex 실행 파일 경로" description="비워두면 PATH에서 자동 감지합니다."
                    value={path} disabled={locked} dirty={path.trim() !== settings.codexPath} onChange={setPathDraft}
                    onSave={async () => {
                      if (await save({ codexPath: path.trim() }, "실행 파일 경로를 저장했습니다")) { setPathDraft(undefined); void loadAuth(); }
                    }} />
                  <PathRow title="Antigravity (agy) 실행 파일 경로" description="비워두면 PATH와 Windows 기본 설치 위치에서 찾습니다."
                    value={agyPath} disabled={locked} dirty={agyPath.trim() !== settings.agyPath} onChange={setAgyDraft}
                    onSave={async () => {
                      if (await save({ agyPath: agyPath.trim() }, "실행 파일 경로를 저장했습니다")) { setAgyDraft(undefined); void loadAuth(); }
                    }} />
                  <PathRow title="Claude Code (claude) 실행 파일 경로" description="비워두면 PATH와 ~/.local/bin에서 자동 감지합니다."
                    value={claudePath} disabled={locked} dirty={claudePath.trim() !== settings.claudePath} onChange={setClaudeDraft}
                    onSave={async () => {
                      if (await save({ claudePath: claudePath.trim() }, "실행 파일 경로를 저장했습니다")) { setClaudeDraft(undefined); void loadAuth(); }
                    }} />
                </Card>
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
  return (
    <button role="switch" aria-checked={on} className={row + " w-full rounded-[11px] text-left hover:bg-tint/[0.035]"} onClick={() => setToggle(pref, !on)}>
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
        <span className={label}>에이전트 한도 표시 위치</span>
        <div role="group" aria-label="에이전트 한도 표시 위치" className="flex gap-1">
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

function AccountRow({ available, status, failed, running, disabled, onAction }: {
  available: boolean; status?: ProviderAuthStatus; failed: boolean; running?: AuthJob["kind"]; disabled: boolean;
  onAction: (kind: AuthJob["kind"]) => void;
}) {
  const loggedIn = !!status?.loggedIn;
  const text = !available ? "CLI 미감지"
    : status && !loggedIn ? "미연결 · 브라우저에서 OAuth 로그인"
    : [authLabel(status, failed), status?.account].filter(Boolean).join(" · ");
  const kind = running ?? (loggedIn ? "logout" : "login");
  return (
    <div className={row}>
      <span role="status" className="flex min-w-0 items-center gap-2 text-[12.5px] text-fg-soft">
        <Dot active={available && loggedIn} />
        <span className="truncate" title={status?.detail || text}>{text}</span>
        {available && loggedIn && status?.plan && (
          <span className="shrink-0 rounded-full border-[0.5px] border-line-2 px-1.5 text-[11px] text-fg-muted capitalize">{status.plan}</span>
        )}
      </span>
      {available && (status || failed) && (
        <button className={primary(kind === "login")} disabled={disabled} aria-busy={!!running} onClick={() => onAction(kind)}>
          {running && <RefreshCw size={13} className="animate-spin" />}
          {kind === "logout" ? running ? "로그아웃 중…" : "로그아웃" : running ? "브라우저에서 로그인 중…" : "OAuth 로그인"}
        </button>
      )}
    </div>
  );
}

function UsageCard() {
  const { snapshot, loading, error } = useUsage();
  useEffect(() => {
    void refreshUsage(30_000);
  }, []);
  const items: [string, ProviderUsage | undefined][] = [["Codex · GPT", snapshot?.codex], ["Antigravity · AGY", snapshot?.antigravity], ["Claude", snapshot?.claude]];
  return (
    <section>
      <div className="mb-2 flex items-center justify-between px-1">
        <h3 className="text-[12.5px] font-medium text-fg-muted">연결된 계정 사용량</h3>
        <button className="icon-btn h-[24px]! w-[24px]!" title="사용량 새로고침" aria-label="사용량 새로고침" disabled={loading} onClick={() => void refreshUsage(0)}>
          <RefreshCw size={13} className={loading ? "animate-spin" : ""} />
        </button>
      </div>
      <div className="divide-y divide-line rounded-[12px] border-[0.5px] border-line bg-band/65">
        {!snapshot && (
          <div className={row + " " + muted}>{loading ? "사용량을 확인하는 중…" : error ? `사용량을 불러오지 못했습니다: ${error}` : "사용량 정보가 없습니다."}</div>
        )}
        {snapshot && items.map(([name, usage]) => (
          <div key={name} className="space-y-2.5 px-4 py-3.5">
            <div className="flex items-center justify-between gap-3">
              <span className={label + " flex items-center gap-2"}>
                <Dot active={usage?.status === "available"} />{name}
                {usage?.plan && <span className="rounded-full border-[0.5px] border-line-2 px-1.5 text-[11px] font-normal text-fg-muted capitalize">{usage.plan}</span>}
              </span>
              {usage?.updatedAt && <span className="text-[11.5px] text-fg-faint tabular-nums">{resetClock(usage.updatedAt)?.replace(" 리셋", "")} 기준</span>}
            </div>
            {usage?.status === "available" && usage.windows.length ? (
              <div className="grid gap-2.5">
                {usage.windows.map((w) => (
                  <div key={w.id} className="grid grid-cols-[minmax(84px,auto)_minmax(60px,1fr)_auto] items-center gap-x-3 gap-y-1 text-[12px]">
                    <span className="truncate text-fg-soft">{w.label}</span>
                    <span className="usage-track" role="meter" aria-label={`${w.label} 남은 사용량`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(w.remainingPct)}>
                      <span className="usage-fill block" data-level={w.remainingPct < 15 ? "low" : undefined} style={{ width: pct(w.remainingPct) }} />
                    </span>
                    <span className="text-right text-fg tabular-nums">{pct(w.remainingPct)} 남음</span>
                    {w.resetsAt && (
                      <span className="col-span-3 text-[11.5px] text-fg-muted tabular-nums">
                        {[resetClock(w.resetsAt), resetIn(w.resetsAt)].filter(Boolean).join(" · ")}
                      </span>
                    )}
                  </div>
                ))}
              </div>
            ) : (
              <p className={muted}>{usage?.note || "사용량을 확인할 수 없습니다. CLI 설치와 로그인 상태를 확인하세요."}</p>
            )}
          </div>
        ))}
      </div>
    </section>
  );
}

function Dot({ active }: { active?: boolean }) {
  return <span aria-hidden className={`size-[6px] shrink-0 rounded-full ${active ? "bg-emerald-400" : "bg-fg-faint"}`} />;
}

function Card({ title, children }: { title?: string; children: ReactNode }) {
  return (
    <section>
      {title && <h3 className="mb-2 px-1 text-[12.5px] font-medium text-fg-muted">{title}</h3>}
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

function Defaults({ provider, settings, disabled, save }: {
  provider: AgentProvider; settings: AppSettings; disabled: boolean; save: (update: SettingsUpdate) => void;
}) {
  const key = providerKey(provider);
  const models = settings[`${key}Models`];
  const { model: slug, reasoningEffort: effort, accessMode } = agentOptions(settings, provider);
  const model = models.find((option) => option.slug === slug);
  const efforts = model?.reasoningEfforts ?? [];

  return (
    <Card title="실행 기본값">
      <Dropdown title="기본 모델" description={model?.slug ?? "CLI 기본값"}
        disabled={disabled || !model} value={model?.slug ?? ""} onChange={(value) => save(modelUpdate(settings, provider, value))}
        options={models.map(({ slug, displayName }) => ({
          value: slug, label: displayName === slug ? slug : `${displayName} · ${slug}`,
        }))} />
      {efforts.length > 0 && <Dropdown title="기본 추론 강도" description="답변에 들이는 추론량입니다."
        disabled={disabled || !efforts.length} value={effort ?? ""}
        onChange={(value) => save({ [`${key}ReasoningEffort`]: value })}
        options={efforts.map((value) => ({ value, label: effortNames[value] ?? value }))} />}
      <div className="space-y-2 px-4 py-3.5">
        <div className={label}>기본 실행 모드</div>
        <div role="group" aria-label="기본 실행 모드" className="grid gap-1">
          {accessOptions(provider).map(({ value, label, desc }) => (
            <button key={value} disabled={disabled} aria-pressed={accessMode === value}
              className="flex items-center gap-3 rounded-[9px] border-[0.5px] border-transparent px-3 py-2 text-left hover:bg-tint/5 aria-pressed:border-line-2 aria-pressed:bg-base"
              onClick={() => save({ [`${key}AccessMode`]: value })}>
              <span className={`size-3 shrink-0 rounded-full ${accessMode === value ? "border-[3px] border-accent" : "border border-tint/25"}`} />
              <span className="flex flex-wrap items-baseline gap-x-3">
                <span className="w-24 text-[13px] text-fg">{label}</span>
                <span className={muted}>{desc}</span>
              </span>
            </button>
          ))}
        </div>
      </div>
    </Card>
  );
}

function Dropdown({ title, description, disabled, value, onChange, options }: {
  title: string; description: string; disabled: boolean; value: string;
  onChange: (value: string) => void; options: { value: string; label: string }[];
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
