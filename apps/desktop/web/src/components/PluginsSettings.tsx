import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { Check, ChevronRight, FolderOpen, RefreshCw, Search, X } from "lucide-react";
import { api, errorText, isTauri, onMarketplaceProgress, pickFile, pickFolder } from "../api";
import type {
  MarketplaceCatalog, MarketplaceCategory, MarketplaceItem, MarketplaceProgressEvent, MarketplaceStage,
  PluginFieldSchema, PluginInfo, RecipeLora,
} from "../types";
import { Picker } from "./AgentControls";

type Values = Record<string, unknown>;
const field = "h-8 min-w-0 rounded-[8px] border-[0.5px] border-line-2 bg-sheet px-2 text-[12px] text-fg outline-none! focus:border-line-3";
const button = "btn h-8 shrink-0 rounded-[8px] text-[12px]";
const card = "divide-y divide-line rounded-[12px] border-[0.5px] border-line bg-band/65 text-[12px] text-fg-soft";
const list = "rounded-[12px] border-[0.5px] border-line bg-band/65 text-[12px] text-fg-soft";
const pill = "rounded-full bg-tint/[0.07] px-1.5 text-[11px] leading-[18px] text-fg-muted";
const alert = "break-all rounded-lg border-[0.5px] border-line-2 p-3 text-[12px] text-fg select-text";
const statuses = { idle: "대기 중", running: "실행 중", disabled: "비활성", unsupported: "미지원 OS", error: "오류", stopped: "중지" };

export function schemaValues(schema: PluginFieldSchema[], saved: Values): Values {
  const result: Values = {};
  for (const f of schema) {
    const raw = saved[f.key];
    let v = (raw === undefined || raw === null || ((f.kind === "path" || f.kind === "folder") && raw === ""))
      ? f.defaultValue
      : raw;
    if (f.kind === "boolean") v = v === true;
    if (f.kind === "select" && !f.options?.some(o => o.value === v))
      v = f.options?.find(o => o.value === f.defaultValue)?.value ?? (f.required ? f.options?.[0]?.value : undefined);
    if (f.kind === "loras") v = Array.isArray(v) ? v.filter(l => l && Number.isFinite(l.strength) && f.options?.some(o => o.value === l.name)) : [];
    if (v != null) result[f.key] = v;
  }
  return result;
}

export function schemaValid(schema: PluginFieldSchema[], values: Values) {
  return schema.every(f => {
    const v = values[f.key];
    if (v == null || String(v).trim() === "") return !f.required;
    if (f.kind === "loras") return Array.isArray(v) && v.every(l => Number.isFinite(l.strength));
    if (f.kind !== "number") return true;
    if (typeof v !== "number" || !Number.isFinite(v) || v < (f.min ?? -Infinity) || v > (f.max ?? Infinity)) return false;
    const steps = (v - (f.min ?? 0)) / (f.step || 1);
    return !f.step || Math.abs(Math.round(steps) - steps) < 1e-7;
  });
}

export function SchemaFields({ schema, values, change }: {
  schema: PluginFieldSchema[];
  values: Values;
  change: (key: string, value: unknown) => void;
}) {
  const [error, setError] = useState("");
  return <>
    {schema.map(f => {
      const value = values[f.key];
      const set = (v: unknown) => change(f.key, v);
      const options = (f.options ?? []).map(o => ({ ...o, desc: o.hint }));
      const loras: RecipeLora[] = Array.isArray(value) ? value : [];
      const remaining = options.filter(o => !loras.some(l => l.name === o.value));
      const numeric = f.kind === "number";
      const browse = async () => {
        setError("");
        try {
          const path = await (f.kind === "folder" ? pickFolder : pickFile)(f.label);
          if (path) set(path);
        } catch (err) { setError(errorText(err)); }
      };
      return <div key={f.key} className="space-y-1 py-1 text-[12px] text-fg-soft">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className={(f.kind === "path" || f.kind === "folder") ? "w-48 shrink-0 break-keep" : "break-all"}>{f.label}{f.required && " *"}</span>
          {f.kind === "boolean" ?
            <button role="switch" aria-label={f.label} aria-checked={!!value} onClick={() => set(!value)}
              className="btn h-7 rounded-full px-3 aria-checked:bg-layer-1 aria-checked:text-fg">{value ? "켜짐" : "꺼짐"}</button>
          : f.kind === "select" ?
            options.length ? <Picker title={f.label} options={f.required || options.some(o => !o.value) ? options :
              [{ label: "기본값", value: "" }, ...options]} value={String(value ?? "")}
              change={v => set(v === "" && !options.some(o => !o.value) ? f.defaultValue : v)} />
              : <span className="text-fg-muted">선택할 항목이 없습니다</span>
          : f.kind === "loras" ?
            remaining.length ? <Picker title="LoRA 추가" value="" options={[{ label: "LoRA 추가", value: "" }, ...remaining]}
              change={name => { if (name) set([...loras, { name, strength: 1 }]); }} />
            : <span className="text-fg-muted">{options.length ? "모두 추가됨" : "사용 가능한 LoRA가 없습니다"}</span>
          : <div className={"flex min-w-0 gap-1 " + (numeric ? "w-24" : "flex-[1_1_180px]")}>
              <input className={field + " w-full"} type={numeric ? "number" : "text"} aria-label={f.label}
                min={f.min} max={f.max} step={f.step ?? "any"} placeholder={f.placeholder} required={f.required}
                value={String(value ?? "")} onChange={e => set(numeric ? (e.target.value === "" ? undefined : e.target.valueAsNumber) : e.target.value)} />
              {isTauri && (f.kind === "folder" || f.kind === "path") &&
                <button className="icon-btn shrink-0" title={f.kind === "folder" ? "폴더 선택" : "파일 선택"} onClick={browse}><FolderOpen size={15} /></button>}
            </div>}
        </div>
        {f.kind === "loras" && loras.map((l, i) =>
          <div key={l.name} className="flex items-center gap-2 rounded-lg bg-base p-1 pl-2">
            <span className="flex-1 truncate" title={l.name}>{options.find(o => o.value === l.name)?.label ?? l.name}</span>
            <input className={field + " w-20"} aria-label={l.name + " 강도"} type="number" step="0.1"
              value={Number.isFinite(l.strength) ? l.strength : ""}
              onChange={e => set(loras.map((item, j) => i === j ? { ...item, strength: e.target.valueAsNumber } : item))} />
            <button className="icon-btn" title={l.name + " 제거"} onClick={() => set(loras.filter((_, j) => j !== i))}><X size={12} /></button>
          </div>)}
        {f.description && <p className="text-fg-muted">{f.description}</p>}
        {!schemaValid([f], values) && <p role="alert">
          {f.kind === "select" && !options.length ? "플러그인 설정에서 경로를 확인하고 리로드해 주세요." :
            numeric ? ["숫자를 확인해 주세요.", f.min != null && "최소 " + f.min, f.max != null && "최대 " + f.max,
              f.step && "간격 " + f.step].filter(Boolean).join(" · ") : "값을 입력해 주세요."}
        </p>}
      </div>;
    })}
    {error && <p role="alert">{error}</p>}
  </>;
}

type Run = (task: () => Promise<unknown>) => Promise<void>;
type Toast = (msg: string, kind?: "info" | "error") => void;
type Tab = "market" | "installed";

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

export function PluginsSettings({ plugins, onToast }: { plugins: PluginInfo[]; onToast: Toast }) {
  const [tab, setTab] = useState<Tab>("market");
  const [catalog, setCatalog] = useState<MarketplaceCatalog>();
  const [loading, setLoading] = useState(true);
  const [catalogError, setCatalogError] = useState("");
  const [registryUrl, setRegistryUrl] = useState(readRegistryUrl);
  const [focused, setFocused] = useState("");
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

  useEffect(() => {
    if (!focused) return;
    document.getElementById("plugin-" + focused)?.scrollIntoView({ block: "start" });
    const timer = setTimeout(() => setFocused(""), 1800);
    return () => clearTimeout(timer);
  }, [focused]);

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

  return <div className="min-w-0 space-y-4">
    <div className="flex items-center gap-2">
      <div role="group" aria-label="플러그인 보기" className="flex gap-0.5 rounded-[9px] border-[0.5px] border-line bg-band p-0.5">
        {([["market", "마켓플레이스"], ["installed", `설치됨 (${plugins.length})`]] as const).map(([id, name]) =>
          <button key={id} aria-pressed={tab === id} onClick={() => setTab(id)}
            className="h-7 rounded-[7px] px-3 text-[12px] text-fg-muted transition-colors hover:text-fg aria-pressed:bg-tint/[0.09] aria-pressed:font-medium aria-pressed:text-fg">{name}</button>)}
      </div>
      <div className="ml-auto flex items-center gap-1.5">
        {tab === "market" && catalog?.offlineFallback === true &&
          <span className={pill} title="원격 카탈로그에 연결하지 못해 내장 목록을 표시합니다.">오프라인</span>}
        <button className="icon-btn" title={refreshTitle} aria-label={refreshTitle}
          disabled={refreshing || (tab === "installed" && !plugins.length)}
          onClick={() => tab === "market" ? load(true) : reloadAll()}>
          <RefreshCw size={14} className={refreshing ? "animate-spin motion-reduce:animate-none" : ""} />
        </button>
      </div>
    </div>

    {/* Both views stay mounted so searches and unsaved settings survive switching. */}
    <div hidden={tab !== "market"}>
      <Marketplace catalog={catalog} loading={loading} error={catalogError} progress={progress}
        install={item => void installItem(item, registryUrl, onToast)}
        open={id => { setTab("installed"); setFocused(id); }} />
    </div>

    <fieldset hidden={tab !== "installed"} disabled={busy} className="min-w-0 space-y-4">
      {error && <p className={alert} role="alert">{error}</p>}
      {!plugins.length && <div className={list + " flex items-center justify-between gap-3 px-4 py-3"}>
        아직 설치된 플러그인이 없습니다.
        <button className={button} onClick={() => setTab("market")}>마켓플레이스 보기</button>
      </div>}
      {plugins.map(p => <PluginCard key={p.id} plugin={p} run={run} onToast={onToast} highlighted={focused === p.id}
        managed={catalog?.items.find(i => i.id === p.id)?.managed || /[\\/]\.sietch[\\/]plugins[\\/]/.test(p.path)} />)}
      <DeveloperInstall run={run} registryUrl={registryUrl} applyRegistry={applyRegistry} />
    </fieldset>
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
      <div className="relative min-w-0 flex-[1_1_200px]">
        <Search size={13} className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-fg-faint" />
        <input className={field + " w-full pl-8!"} aria-label="플러그인 · 로컬 엔진 검색" placeholder="플러그인 · 로컬 엔진 검색"
          value={query} onChange={e => setQuery(e.target.value)} />
      </div>
      <div role="group" aria-label="분류" className="flex gap-1">
        {filters.map(([id, name]) =>
          <button key={id} className="segment" aria-pressed={filter === id} onClick={() => setFilter(id)}>{name}</button>)}
      </div>
    </div>
    {error && <p className={alert} role="alert">목록을 불러오지 못했습니다. {error}</p>}
    {items.length ? <ul className={list + " divide-y-[0.5px] divide-line overflow-hidden"}>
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
    <div className="min-w-0 flex-1 space-y-1">
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
        <strong className="text-[13px] font-medium text-fg">{item.name}</strong>
        <span className="text-[11px] text-fg-faint">v{item.version}</span>
        <span className={pill}>{categoryNames[item.category]}</span>
        {item.requirements.map(r => <span key={r} title="필요한 외부 프로그램"
          className="rounded-full border-[0.5px] border-line-2 px-1.5 text-[11px] leading-[18px] text-fg-muted">{r}</span>)}
      </div>
      <p className="truncate text-fg-muted" title={item.description}>{item.description}</p>
      {progress?.stage === "error" && <p role="alert" className="text-danger select-text [overflow-wrap:anywhere]">{progress.message}</p>}
    </div>
    {running ? <button className={button} disabled aria-live="polite" title={progress?.message || undefined}>{stageNames[progress!.stage]}</button>
      : !item.installed ? <button className={button} aria-label={item.name + " 설치"} onClick={install}>설치</button>
      : item.updateAvailable ? <button className={button + " border-accent!"} aria-label={item.name + " 업데이트"}
          title={item.installedVersion && `v${item.installedVersion} → v${item.version}`} onClick={install}>업데이트</button>
      : <button className={button + " border-transparent! bg-transparent! text-fg-muted! hover:text-fg!"}
          aria-label={item.name + " 설치됨, 설정 보기"} title="설정 보기" onClick={open}><Check size={13} />설치됨</button>}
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
    <summary className="flex w-fit cursor-pointer list-none items-center gap-1 rounded-md py-1 text-fg-muted hover:text-fg [&::-webkit-details-marker]:hidden">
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

function PluginCard({ plugin: p, managed, highlighted, run, onToast }: {
  plugin: PluginInfo;
  managed: boolean;
  highlighted: boolean;
  run: Run;
  onToast: Toast;
}) {
  const [draft, setDraft] = useState<Values>({});
  const [logs, setLogs] = useState<string[]>();
  const [removing, setRemoving] = useState(false);
  const values = { ...schemaValues(p.settingsSchema, p.config), ...draft };
  const refresh = () => run(async () => setLogs(await api.getPluginLogs(p.id)));
  return <section id={"plugin-" + p.id} className={card + " scroll-mt-2 transition-colors duration-300 [overflow-wrap:anywhere]" + (highlighted ? " border-accent!" : "")}>
    <div className="space-y-2 p-4">
      <div className="flex flex-wrap items-center gap-2">
        <strong className="text-sm text-fg">{p.name}</strong> v{p.version}
        <span className="text-fg-muted">{p.id}</span>
        <span className="ml-auto rounded-full bg-base px-2 py-1">{statuses[p.status]}</span>
        <button role="switch" aria-label={p.name + " 사용"} aria-checked={p.enabled} title={p.enabled ? "끄기" : "켜기"} disabled={!p.supported && !p.enabled}
          onClick={() => run(() => api.setPluginEnabled(p.id, !p.enabled))}
          className="group/switch h-[18px] w-8 shrink-0 rounded-full bg-layer-3 p-0.5 transition-colors aria-checked:bg-accent disabled:opacity-40">
          <span className="block size-3.5 rounded-full bg-white transition-transform group-aria-checked/switch:translate-x-3.5" />
        </button>
      </div>
      {p.description && <p>{p.description}</p>}
      <p className="select-text font-mono text-fg-muted">{p.path}</p>
      {p.error && <p role="alert" className="rounded-lg border border-line-2 bg-sheet p-2 text-fg select-text">오류 · {p.error}</p>}
      <div className="flex flex-wrap gap-2">
        <button className={button} onClick={() => run(() => api.reloadPlugin(p.id))}>리로드</button>
        <button className={button} aria-expanded={!!logs} onClick={() => logs ? setLogs(undefined) : refresh()}>로그</button>
        <button className={button + " ml-auto"} aria-expanded={removing} onClick={() => setRemoving(!removing)}>제거</button>
      </div>
      {removing && <div className="flex flex-wrap items-center gap-2">
        {managed ? "플러그인과 내려받은 파일을 삭제할까요?" : "등록만 해제하고 로컬 파일은 그대로 둡니다. 제거할까요?"}
        <button className={button} onClick={() => run(async () => {
          await api.uninstallMarketplacePlugin(p.id);
          onToast(`${p.name} 플러그인을 제거했습니다.`);
        })}>제거</button>
        <button className={button} onClick={() => setRemoving(false)}>취소</button>
      </div>}
    </div>
    {logs && <div className="p-4">
      <button className={button} onClick={refresh}>로그 새로고침</button>
      <pre className="scroll-thin mt-2 max-h-48 overflow-auto rounded-lg bg-sheet p-2 whitespace-pre-wrap select-text">{logs.join("\n") || "기록이 없습니다."}</pre>
    </div>}
    {!!(p.generators.length || p.actions.length) && <div className="flex flex-wrap gap-2 p-4">
      {p.generators.map(g => <span className="rounded-md bg-base px-2 py-1" key={g.modelId}>생성기 · {g.label}</span>)}
      {p.actions.map(a => <span className="rounded-md bg-base px-2 py-1" key={a.id} title={a.description}>에이전트 · {a.label}</span>)}
    </div>}
    {!!p.doctor.length && <div className="space-y-1 p-4">
      <h4 className="font-medium text-fg">환경 진단</h4>
      {p.doctor.map((d, i) => <div className="flex items-baseline gap-2" key={i}>
        <span className={"size-1.5 shrink-0 rounded-full " + (d.ok ? "bg-fg" : "bg-fg-faint")} />
        <span className="shrink-0 whitespace-nowrap">{d.ok ? "정상" : "확인 필요"} · {d.name}</span>
        <span className="min-w-0 text-fg-muted">{d.detail}</span>
      </div>)}
    </div>}
    {!!p.settingsSchema.length && <div className="space-y-1 p-4">
      <SchemaFields schema={p.settingsSchema} values={values} change={(key, v) => setDraft(old => ({ ...old, [key]: v }))} />
      <button className={button + " btn-primary mt-2"} disabled={!schemaValid(p.settingsSchema, values)} onClick={() => run(async () => {
        await api.updatePluginConfig(p.id, { ...p.config, ...values });
        setDraft({});
        onToast("설정을 저장하고 적용했습니다.");
      })}>설정 저장 및 적용</button>
    </div>}
  </section>;
}
