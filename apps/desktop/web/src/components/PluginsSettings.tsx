import { useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type RefObject } from "react";
import { Check, ChevronRight, CircleAlert, FolderOpen, RefreshCw, Search } from "lucide-react";
import { api, errorText, isTauri, onMarketplaceProgress, pickFolder } from "../api";
import type {
  MarketplaceCatalog, MarketplaceCategory, MarketplaceItem, MarketplaceProgressEvent, MarketplaceStage, PluginInfo,
} from "../types";
import { PluginDetailView } from "./PluginDetailView";
import type { Values } from "./pluginSchema";
import { alert, button, EnabledSwitch, field, iconButton, list, pill, PluginAvatar, pluginIssue, quiet, rows, statuses, type Run, type Toast } from "./pluginUi";

export { SchemaFields, schemaValid, schemaValues } from "./pluginSchema";

type Tab = "market" | "installed";

const noDraft: Values = {};
const REGISTRY_KEY = "sietch.marketplaceRegistryUrl";
const categoryNames: Record<MarketplaceCategory, string> = { viewer: "뷰어", engine: "로컬 엔진", tool: "도구" };
const filters = [["all", "전체"], ["viewer", "뷰어"], ["engine", "로컬 엔진"]] as const;
type Filter = (typeof filters)[number][0];
const stageNames: Record<MarketplaceStage, string> = {
  downloading: "다운로드 중…", extracting: "압축 해제 중…", building: "빌드 중…", registering: "등록 중…",
  done: "마무리 중…", error: "설치 실패",
};

// Installs outlive this view (closing settings must not re-enable the button), so their state is module-level.
// An entry with stage "error" is a finished, failed install; anything else is still running.
let installs: Record<string, MarketplaceProgressEvent> = {};
const installListeners = new Set<() => void>();
const subscribeInstalls = (cb: () => void) => { installListeners.add(cb); return () => { installListeners.delete(cb); }; };
const isRunning = (e?: MarketplaceProgressEvent) => !!e && e.stage !== "error";
function setInstall(itemId: string, entry?: MarketplaceProgressEvent) {
  const { [itemId]: _, ...rest } = installs;
  installs = entry ? { ...rest, [itemId]: entry } : rest;
  installListeners.forEach(cb => cb());
}
async function installItem(item: MarketplaceItem, registryUrl: string, onToast: Toast) {
  if (isRunning(installs[item.id])) return;
  setInstall(item.id, { itemId: item.id, stage: "downloading", message: "" });
  try {
    await api.installMarketplacePlugin(item.id, registryUrl || undefined);
    setInstall(item.id);
    onToast(`${item.name} ${item.installed ? "업데이트" : "설치"}를 마쳤습니다.`);
  } catch (err) {
    setInstall(item.id, { itemId: item.id, stage: "error", message: errorText(err) });
    onToast(`${item.name} 설치에 실패했습니다.`, "error");
  }
}

function readRegistryUrl() {
  try { return localStorage.getItem(REGISTRY_KEY) ?? ""; } catch { return ""; }
}

export function PluginsSettings({ plugins, onToast, pane, back }: {
  plugins: PluginInfo[];
  onToast: Toast;
  /** The scrolling element around this view. */
  pane?: RefObject<HTMLElement | null>;
  /** Set while a plugin is open: goes back to the list. */
  back?: RefObject<(() => void) | null>;
}) {
  const [tab, setTab] = useState<Tab>("installed");
  const [openId, setOpenId] = useState<string>();
  // Unsaved settings by plugin, so they survive going back to the list.
  const [drafts, setDrafts] = useState<Record<string, Values>>({});
  const [catalog, setCatalog] = useState<MarketplaceCatalog>();
  const [loading, setLoading] = useState(true);
  const [catalogError, setCatalogError] = useState("");
  const [registryUrl, setRegistryUrl] = useState(readRegistryUrl);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const progress = useSyncExternalStore(subscribeInstalls, () => installs);
  const request = useRef(0);
  const loadedUrl = useRef(registryUrl);

  const load = useCallback(async (refresh: boolean) => {
    const id = ++request.current;
    setLoading(true);
    setCatalogError("");
    try {
      const next = await api.listMarketplacePlugins({ registryUrl: registryUrl || undefined, refresh });
      if (id === request.current) setCatalog(next);
    } catch (err) {
      if (id === request.current) setCatalogError(errorText(err));
    } finally {
      if (id === request.current) setLoading(false);
    }
  }, [registryUrl]);

  // Status-only plugin events must not refetch; only installs, removals and version changes matter.
  const installedKey = plugins.map(p => p.id + "@" + p.version).join("|");
  const runningKey = Object.keys(progress).filter(id => isRunning(progress[id])).join("|");
  useEffect(() => {
    const urlChanged = loadedUrl.current !== registryUrl;
    loadedUrl.current = registryUrl;
    void load(urlChanged);
    return () => { request.current++; };
  }, [load, registryUrl, installedKey, runningKey]);

  useEffect(() => {
    const listener = onMarketplaceProgress(e => {
      // The install promise decides success or failure; events only advance a running install.
      if (isRunning(installs[e.itemId]) && e.stage !== "done" && e.stage !== "error") setInstall(e.itemId, e);
    });
    return () => { void listener.then(stop => stop()); };
  }, []);

  // Always the live plugin: an uninstall anywhere closes its detail view.
  const plugin = plugins.find(p => p.id === openId);
  const shownId = plugin?.id;
  const updatingOpen = !!openId && isRunning(progress[openId]);
  useEffect(() => {
    // An update may drop the plugin from the list for a moment.
    if (openId && !shownId && !updatingOpen) setOpenId(undefined);
  }, [openId, shownId, updatingOpen]);

  const tabs = useRef<HTMLDivElement>(null);
  const origin = useRef<{ top: number; opener: Element | null }>(null);
  const open = (id: string) => {
    origin.current = { top: pane?.current?.scrollTop ?? 0, opener: document.activeElement?.closest("li")?.querySelector("button:not([aria-hidden])") ?? null };
    setError("");
    setOpenId(id);
  };
  const close = useCallback(() => { setError(""); setOpenId(undefined); }, []);
  // The detail starts at the top; the list comes back where it was left.
  useLayoutEffect(() => {
    if (shownId) {
      pane?.current?.scrollTo(0, 0);
    } else if (origin.current) {
      const { top, opener } = origin.current;
      origin.current = null;
      // An uninstalled plugin has no row to return to.
      const target = opener?.isConnected ? opener : tabs.current?.querySelector('[aria-pressed="true"]');
      if (target instanceof HTMLElement) target.focus({ preventScroll: true });
      pane?.current?.scrollTo(0, top);
    }
    if (!back || !shownId) return;
    back.current = close;
    return () => { back.current = null; };
  }, [shownId, pane, back, close]);

  const run: Run = async task => {
    setBusy(true);
    setError("");
    try { await task(); }
    catch (err) { setError(errorText(err)); }
    finally { setBusy(false); }
  };
  const reloadAll = () => run(async () => {
    const results = await Promise.allSettled(plugins.map(p => api.reloadPlugin(p.id)));
    const failure = results.find(r => r.status === "rejected");
    if (failure) throw failure.reason;
  });
  const applyRegistry = (url: string) => {
    try {
      if (url) localStorage.setItem(REGISTRY_KEY, url);
      else localStorage.removeItem(REGISTRY_KEY);
    } catch { /* storage unavailable: keep it for this session */ }
    if (url !== registryUrl) setCatalog(undefined);
    setRegistryUrl(url);
    onToast(url ? "카탈로그 주소를 적용했습니다." : "기본 카탈로그를 사용합니다.");
  };
  const refreshing = tab === "market" ? loading : busy;
  const refreshTitle = tab === "market" ? "마켓플레이스 새로고침" : "모든 플러그인 리로드";

  const item = (id: string) => catalog?.items.find(i => i.id === id);
  const update = (id: string) => {
    const found = item(id);
    return found?.updateAvailable ? () => void installItem(found, registryUrl, onToast) : undefined;
  };

  return <>
    {plugin && <PluginDetailView key={plugin.id} plugin={plugin} busy={busy} error={error} run={run} onToast={onToast} onBack={close}
      managed={item(plugin.id)?.managed || /[\\/]\.sietch[\\/]plugins[\\/]/.test(plugin.path)}
      update={update(plugin.id)} updateVersion={item(plugin.id)?.version}
      updating={updatingOpen ? stageNames[progress[plugin.id].stage] : undefined}
      updateError={progress[plugin.id]?.stage === "error" ? progress[plugin.id].message : undefined}
      draft={drafts[plugin.id] ?? noDraft} setDraft={next => setDrafts(old => ({ ...old, [plugin.id]: next }))} />}
    {/* The lists stay mounted so searches and filters survive a visit to a plugin. */}
    <div hidden={!!plugin} className="min-w-0 space-y-4">
      <div className="flex items-center gap-2">
        <div ref={tabs} role="group" aria-label="플러그인 보기" className="flex gap-0.5 rounded-[9px] border-[0.5px] border-line bg-band p-0.5">
          {([["installed", `설치됨 (${plugins.length})`], ["market", "마켓플레이스"]] as const).map(([id, name]) =>
            <button key={id} aria-pressed={tab === id} onClick={() => setTab(id)}
              className={"h-7 rounded-[7px] px-3 text-[12px] text-fg-muted transition-colors hover:text-fg aria-pressed:bg-tint/[0.09] aria-pressed:font-medium aria-pressed:text-fg " + quiet}>{name}</button>)}
        </div>
        <div className="ml-auto flex items-center gap-1.5">
          {catalog?.offlineFallback === true &&
            <span className={pill} title="원격 카탈로그에 연결하지 못해 내장 목록을 표시합니다.">오프라인</span>}
          <button className={iconButton} title={refreshTitle} aria-label={refreshTitle}
            disabled={refreshing || (tab === "installed" && !plugins.length)}
            onClick={() => tab === "market" ? load(true) : reloadAll()}>
            <RefreshCw size={14} className={refreshing ? "animate-spin motion-reduce:animate-none" : ""} />
          </button>
        </div>
      </div>

      <div hidden={tab !== "market"}>
        <Marketplace catalog={catalog} loading={loading} error={catalogError} progress={progress}
          install={item => void installItem(item, registryUrl, onToast)} open={open} />
      </div>

      <div hidden={tab !== "installed"} className="space-y-4">
        {error && <p className={alert} role="alert">{error}</p>}
        {plugins.length ? <InstalledList plugins={plugins} busy={busy} run={run} open={open}
          badge={id => isRunning(progress[id]) ? stageNames[progress[id].stage] : item(id)?.updateAvailable ? "업데이트" : undefined} />
        : <div className={list + " flex items-center justify-between gap-3 px-4 py-3"}>
          아직 설치된 플러그인이 없습니다.
          <button className={button} onClick={() => setTab("market")}>마켓플레이스 보기</button>
        </div>}
        <fieldset disabled={busy} className="min-w-0">
          <DeveloperInstall run={run} registryUrl={registryUrl} applyRegistry={applyRegistry} />
        </fieldset>
      </div>
    </div>
  </>;
}

const rowButton = "absolute inset-0 transition-colors hover:bg-tint/[0.035] outline-none! focus-visible:ring-1 focus-visible:ring-line-3 focus-visible:ring-inset";

function SearchField({ label, value, change }: { label: string; value: string; change: (value: string) => void }) {
  return <div className="relative min-w-0 flex-[1_1_200px]">
    <Search size={13} className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-fg-faint" />
    <input className={field + " w-full pl-8!"} aria-label={label} placeholder={label} value={value} onChange={e => change(e.target.value)} />
  </div>;
}

function InstalledList({ plugins, busy, run, open, badge }: {
  plugins: PluginInfo[];
  busy: boolean;
  run: Run;
  open: (id: string) => void;
  badge: (id: string) => string | undefined;
}) {
  const [query, setQuery] = useState("");
  const searchable = plugins.length > 1;
  const needle = searchable ? query.trim().toLowerCase() : "";
  const shown = plugins.filter(p => [p.name, p.id, p.description, statuses[p.status]].some(text => text?.toLowerCase().includes(needle)));
  return <div className="space-y-3">
    {searchable && <SearchField label="설치된 플러그인 검색" value={query} change={setQuery} />}
    {shown.length ? <ul className={rows + " overflow-hidden"}>
      {shown.map(p => {
        const issue = pluginIssue(p);
        const extra = badge(p.id);
        return <li key={p.id} className="relative flex items-center gap-3 px-4 py-3">
          <PluginAvatar name={p.name} />
          <div className="min-w-0 flex-1 space-y-0.5">
            <div className="flex items-center gap-2">
              <strong className="truncate text-[13px] font-medium text-fg">{p.name}</strong>
              <span className="shrink-0 text-[11px] text-fg-faint">v{p.version}</span>
              <span className={pill}>{statuses[p.status]}</span>
              {extra && <span className="shrink-0 rounded-full border-[0.5px] border-line-2 px-1.5 text-[11px] leading-[18px] text-fg-soft">{extra}</span>}
              {issue && <CircleAlert size={13} role="img" aria-label="확인 필요" className="shrink-0 text-danger" />}
            </div>
            <p className="truncate leading-[18px] text-fg-muted">{p.description || p.id}</p>
          </div>
          {/* Covers the row; the switch sits above it as a sibling, since buttons cannot nest. */}
          <button className={rowButton} aria-label={p.name + " 설정 열기"} title={issue ?? p.description} onClick={() => open(p.id)} />
          <span className="relative flex"><EnabledSwitch plugin={p} busy={busy} run={run} /></span>
          <ChevronRight size={14} className="shrink-0 text-fg-faint" />
        </li>;
      })}
    </ul> : <p className="py-8 text-center text-[12px] text-fg-muted">조건에 맞는 플러그인이 없습니다.</p>}
  </div>;
}

function Marketplace({ catalog, loading, error, progress, install, open }: {
  catalog?: MarketplaceCatalog;
  loading: boolean;
  error: string;
  progress: Record<string, MarketplaceProgressEvent>;
  install: (item: MarketplaceItem) => void;
  open: (id: string) => void;
}) {
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const needle = query.trim().toLowerCase();
  const items = (catalog?.items ?? []).filter(i => (filter === "all" || i.category === filter) &&
    [i.id, i.name, i.description, categoryNames[i.category], ...i.tags, ...i.requirements].some(text => text?.toLowerCase().includes(needle)));
  return <div className="space-y-3">
    <div className="flex flex-wrap items-center gap-2">
      <SearchField label="플러그인 · 로컬 엔진 검색" value={query} change={setQuery} />
      <div role="group" aria-label="분류" className="flex gap-1">
        {filters.map(([id, name]) =>
          <button key={id} className={"segment aria-pressed:border-line-3! " + quiet} aria-pressed={filter === id} onClick={() => setFilter(id)}>{name}</button>)}
      </div>
    </div>
    {error && <p className={alert} role="alert">목록을 불러오지 못했습니다. {error}</p>}
    {items.length ? <ul className={rows + " overflow-hidden"}>
      {items.map(item => <MarketplaceRow key={item.id} item={item} progress={progress[item.id]}
        install={() => install(item)} open={() => open(item.id)} />)}
    </ul> : (catalog || loading) && <p className="py-8 text-center text-[12px] text-fg-muted">
      {!catalog ? "목록을 불러오는 중…" : catalog.items.length ? "조건에 맞는 플러그인이 없습니다." : "카탈로그가 비어 있습니다."}
    </p>}
  </div>;
}

function MarketplaceRow({ item, progress, install, open }: {
  item: MarketplaceItem;
  progress?: MarketplaceProgressEvent;
  install: () => void;
  open: () => void;
}) {
  const running = isRunning(progress);
  return <li className="relative flex items-center gap-4 px-4 py-3">
    {/* Mouse shortcut for the button on the right, which keyboards and screen readers use. */}
    {item.installed && <button tabIndex={-1} aria-hidden className={rowButton} title={item.description} onClick={open} />}
    <div className="min-w-0 flex-1 space-y-1">
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
        <strong className="text-[13px] font-medium text-fg">{item.name}</strong>
        <span className="text-[11px] text-fg-faint">v{item.version}</span>
        <span className={pill}>{categoryNames[item.category]}</span>
        {item.requirements.map(r => <span key={r} title="필요한 외부 프로그램"
          className="rounded-full border-[0.5px] border-line-2 px-1.5 text-[11px] leading-[18px] text-fg-muted">{r}</span>)}
      </div>
      <p className="truncate text-fg-muted" title={item.description}>{item.description}</p>
      {progress?.stage === "error" && <p role="alert" className="relative w-fit text-danger select-text [overflow-wrap:anywhere]">{progress.message}</p>}
    </div>
    {running ? <button className={button + " relative"} disabled aria-live="polite" title={progress?.message || undefined}>{stageNames[progress!.stage]}</button>
      : !item.installed ? <button className={button} aria-label={item.name + " 설치"} onClick={install}>설치</button>
      : item.updateAvailable ? <button className={button + " relative"} aria-label={item.name + " 업데이트"}
          title={item.installedVersion && `v${item.installedVersion} → v${item.version}`} onClick={install}>업데이트</button>
      : <button className={button + " relative border-transparent! bg-transparent! text-fg-muted! hover:text-fg!"}
          aria-label={item.name + " 설치됨, 설정 열기"} title="설정 열기" onClick={open}><Check size={13} />설치됨</button>}
    {running && <span role="progressbar" aria-label={item.name + " 설치 진행률"} aria-valuemin={0} aria-valuemax={100} aria-valuenow={progress?.percent}
      className={"absolute bottom-0 left-0 h-px bg-accent transition-[width] duration-300 " + (progress?.percent == null ? "animate-pulse" : "")}
      style={{ width: `${progress?.percent ?? 100}%` }} />}
  </li>;
}

function DeveloperInstall({ run, registryUrl, applyRegistry }: {
  run: Run;
  registryUrl: string;
  applyRegistry: (url: string) => void;
}) {
  const [path, setPath] = useState("");
  const [url, setUrl] = useState(registryUrl);
  return <details className="group text-[12px] text-fg-soft">
    <summary className="flex w-fit cursor-pointer list-none items-center gap-1 rounded-md py-1 text-fg-muted outline-none! hover:text-fg focus-visible:ring-1 focus-visible:ring-line-3 [&::-webkit-details-marker]:hidden">
      <ChevronRight size={13} className="transition-transform group-open:rotate-90" />로컬 폴더에서 직접 설치 (개발자)
    </summary>
    <div className={list + " mt-2 space-y-4 p-4"}>
      <div className="space-y-2">
        <p className="text-fg-muted">sietch-plugin.json이 있는 신뢰하는 폴더를 선택하세요.</p>
        <div className="flex flex-wrap gap-2">
          {!isTauri && <input className={field + " flex-1"} aria-label="플러그인 폴더" placeholder="미리보기용 폴더 경로" value={path} onChange={e => setPath(e.target.value)} />}
          <button className={button} disabled={!isTauri && !path.trim()} onClick={() => run(async () => {
            const folder = isTauri ? await pickFolder("플러그인 폴더 선택") : path.trim();
            if (folder) { await api.installPlugin(folder); setPath(""); }
          })}><FolderOpen size={14} /> 폴더에서 설치</button>
        </div>
      </div>
      <form className="space-y-2" onSubmit={e => { e.preventDefault(); setUrl(url.trim()); applyRegistry(url.trim()); }}>
        <p className="text-fg-muted">카탈로그 주소 (선택) · 비우면 기본 마켓플레이스를 사용합니다.</p>
        <div className="flex gap-2">
          <input className={field + " flex-1"} type="url" aria-label="카탈로그 주소" placeholder="https://…/marketplace.json" value={url} onChange={e => setUrl(e.target.value)} />
          <button className={button} disabled={url.trim() === registryUrl}>적용</button>
        </div>
      </form>
    </div>
  </details>;
}
