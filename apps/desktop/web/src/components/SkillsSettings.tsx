import { useCallback, useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { ChevronRight, Download, FolderOpen, Plus, RefreshCw } from "lucide-react";
import { api, canPickPath, errorText, isRemoteHost, pickFolder } from "../api";
import { notifySkillsChanged, skillTemplate, useSkillsVersion, validSkillSlug } from "../lib/skills";
import type { ExternalSkillSource, SkillEntry, SkillScope } from "../types";
import { alert, button, field, iconButton, list, pill, PluginAvatar, rowButton, rows, SearchField, Segmented, Switch, type Run, type Toast } from "./pluginUi";
import { SkillDetailView } from "./SkillDetailView";

const scopeNames: Record<SkillScope, string> = { global: "전역", space: "Space" };
type Filter = "all" | SkillScope;
type Panel = "create" | "import";
type OpenSkill = Pick<SkillEntry, "scope" | "slug"> & { editing?: boolean };

const keyOf = (s: Pick<SkillEntry, "scope" | "slug">) => s.scope + ":" + s.slug;
const exists = (message: string) => /already exists|이미 있는/i.test(message);
const missing = (message: string) => /not found|찾을 수 없/i.test(message);

export function SkillsSettings({ spaceDir, initialSkill, onToast, pane, back }: {
  /** The open Space. Without one, only global skills exist. */
  spaceDir?: string;
  /** Slug of the skill to open first. */
  initialSkill?: string;
  onToast: Toast;
  /** The scrolling element around this view. */
  pane: RefObject<HTMLElement | null>;
  /** Set while Escape has something to leave here. */
  back: RefObject<(() => void) | null>;
}) {
  const version = useSkillsVersion();
  const [skills, setSkills] = useState<SkillEntry[]>();
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const [query, setQuery] = useState("");
  const [panel, setPanel] = useState<Panel>();
  const [opened, setOpened] = useState<OpenSkill>();
  // Unsaved SKILL.md edits by skill, so they survive going back to the list.
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const initial = useRef(initialSkill);

  useEffect(() => {
    let live = true;
    setLoading(true);
    // The list for a Space leaves out the global skills it overrides. They still show under the global filter.
    Promise.all([api.listSkills(spaceDir), spaceDir ? api.listSkills() : []]).then(([usable, globals]) => {
      if (!live) return;
      const own = new Set(usable.filter(s => s.scope === "space").map(s => s.slug));
      setSkills([...usable, ...globals.filter(s => own.has(s.slug))]);
      setLoadError("");
      const wanted = usable.find(s => s.slug === initial.current);
      initial.current = undefined;
      if (wanted) setOpened({ scope: wanted.scope, slug: wanted.slug });
    }, err => { if (live) setLoadError(errorText(err)); }).finally(() => { if (live) setLoading(false); });
    return () => { live = false; };
  }, [spaceDir, version]);

  const own = new Set(skills?.filter(s => s.scope === "space").map(s => s.slug));
  /** A global skill this Space replaces with its own. */
  const shadowed = (s: Pick<SkillEntry, "scope" | "slug">) => s.scope === "global" && own.has(s.slug);
  const needle = query.trim().toLowerCase();
  const shown = (skills ?? []).filter(s => (filter === "all" ? !shadowed(s) : s.scope === filter)
    && [s.slug, "/" + s.slug, s.name, s.description, ...(s.tags ?? [])].some(text => text?.toLowerCase().includes(needle)));
  const total = (skills ?? []).filter(s => !shadowed(s)).length;

  const top = useRef<HTMLDivElement>(null);
  const origin = useRef<{ top: number; opener: Element | null }>(null);
  const open = (skill: OpenSkill) => {
    origin.current = { top: pane.current?.scrollTop ?? 0, opener: document.activeElement?.closest("li")?.querySelector("button") ?? null };
    setError("");
    setPanel(undefined);
    setOpened(skill);
  };
  const close = useCallback(() => { setError(""); setOpened(undefined); }, []);
  const openKey = opened && keyOf(opened);
  const wasOpen = useRef(false);
  // The detail starts at the top; the list comes back where it was left.
  useLayoutEffect(() => {
    if (openKey) {
      wasOpen.current = true;
      pane.current?.scrollTo(0, 0);
    } else if (wasOpen.current) {
      wasOpen.current = false;
      const { top: scroll = 0, opener } = origin.current ?? {};
      origin.current = null;
      // A deleted skill has no row to return to.
      const target = opener?.isConnected ? opener : top.current?.querySelector("button");
      if (target instanceof HTMLElement) target.focus({ preventScroll: true });
      pane.current?.scrollTo(0, scroll);
    }
  }, [openKey, pane]);
  // While a skill is open, its own view decides what Escape leaves.
  useLayoutEffect(() => {
    if (!panel || openKey) return;
    back.current = () => { setError(""); setPanel(undefined); };
    return () => { back.current = null; };
  }, [panel, openKey, back]);

  const run: Run = async task => {
    setBusy(true);
    setError("");
    try { await task(); }
    catch (err) { setError(errorText(err)); }
    finally { setBusy(false); }
  };
  const toggle = (s: SkillEntry) => void run(async () => {
    await api.setSkillEnabled(spaceDir!, s.slug, !s.enabled);
    notifySkillsChanged();
  });
  const setDraft = (key: string, text?: string) => setDrafts(({ [key]: _, ...rest }) => text === undefined ? rest : { ...rest, [key]: text });
  const togglePanel = (next: Panel) => { setError(""); setPanel(panel === next ? undefined : next); };

  const create = (scope: SkillScope, slug: string, name: string, description: string) => run(async () => {
    // Saving replaces whatever is there, including a folder the list does not show.
    const taken = await api.readSkill(slug, { spaceDir, scope }).then(() => true, err => {
      if (missing(errorText(err))) return false;
      throw err;
    });
    if (taken) throw new Error(`이미 있는 스킬입니다: ${slug}`);
    await api.saveSkill(scope, slug, skillTemplate(name || slug, description), spaceDir);
    notifySkillsChanged();
    open({ scope, slug, editing: true });
    onToast(`${name || slug} 스킬을 만들었습니다.`);
  });
  const importFrom = (load: () => Promise<SkillEntry[]>) => run(async () => {
    try {
      const added = await load();
      setPanel(undefined);
      setFilter("all");
      setQuery("");
      onToast(`스킬 ${added.length}개를 가져왔습니다.`);
    } catch (err) {
      const message = errorText(err);
      throw exists(message) ? new Error(`같은 이름의 스킬이 이미 있습니다. 바꾸려면 '기존 스킬 덮어쓰기'를 켜세요. (${message})`) : err;
    } finally {
      // Some may have been copied before a failure.
      notifySkillsChanged();
    }
  });

  return <>
    {opened && <SkillDetailView key={openKey} scope={opened.scope} slug={opened.slug} initialEditing={opened.editing} spaceDir={spaceDir}
      shadowed={shadowed(opened)} busy={busy} error={error} run={run} onToast={onToast} back={back} onBack={close}
      toggle={toggle}
      onCopied={to => {
        const copy = { scope: to, slug: opened.slug };
        setDraft(keyOf(copy));
        // The Space now uses its copy, so that is the one to go on with.
        if (to === "space") setOpened(copy);
      }}
      draft={drafts[openKey!]} setDraft={text => setDraft(openKey!, text)} />}
    {/* The list stays mounted so its search and filter survive a visit to a skill. */}
    <div hidden={!!opened} className="min-w-0 space-y-4">
      <div ref={top} className="flex flex-wrap items-center gap-2">
        <Segmented label="스킬 범위" value={filter} change={setFilter}
          options={spaceDir ? [["all", "전체"], ["global", "전역"], ["space", "현재 Space"]] : [["all", "전체"], ["global", "전역"]]} />
        <div className="ml-auto flex items-center gap-1.5">
          <button className={button} aria-expanded={panel === "create"} onClick={() => togglePanel("create")}><Plus size={14} />새 스킬</button>
          <button className={button} aria-expanded={panel === "import"} onClick={() => togglePanel("import")}><Download size={14} />가져오기</button>
          <button className={iconButton} title="스킬 새로고침" aria-label="스킬 새로고침" disabled={loading} onClick={notifySkillsChanged}>
            <RefreshCw size={14} className={loading ? "animate-spin motion-reduce:animate-none" : ""} />
          </button>
        </div>
      </div>

      {panel === "create" && <CreatePanel spaceDir={spaceDir} busy={busy} create={create} cancel={() => togglePanel("create")} />}
      {panel === "import" && <ImportPanel spaceDir={spaceDir} busy={busy} importFrom={importFrom} />}
      {error && <p className={alert} role="alert">{error}</p>}
      {loadError && <p className={alert} role="alert">스킬을 불러오지 못했습니다. {loadError}</p>}

      <div className="space-y-3">
        <div className="flex"><SearchField label="스킬 검색" value={query} change={setQuery} /></div>
        {shown.length ? <ul className={rows + " overflow-hidden"}>
          {shown.map(s => <li key={keyOf(s)} className="relative flex items-center gap-3 px-4 py-3">
            <PluginAvatar name={s.name} />
            <div className="min-w-0 flex-1 space-y-0.5">
              <div className="flex items-center gap-2">
                <strong className="truncate text-[13px] font-medium text-fg">{s.name}</strong>
                <span className="min-w-0 truncate font-mono text-[11px] text-fg-faint">/{s.slug}</span>
                <span className={pill}>{scopeNames[s.scope]}</span>
                {s.overridesGlobal && <span className={pill}>오버라이드</span>}
                {shadowed(s) && <span className={pill}>Space 스킬로 대체됨</span>}
                {s.fileCount > 0 && <span className={pill}>파일 {s.fileCount}개</span>}
                {!s.hasSkillMd && <span className={pill + " text-danger!"}>SKILL.md 없음</span>}
                {drafts[keyOf(s)] !== undefined && <span className={pill}>저장 안 됨</span>}
              </div>
              <p className="truncate leading-[18px] text-fg-muted">{s.description || "설명이 없습니다"}</p>
            </div>
            <button className={rowButton} aria-label={s.name + " 스킬 열기"} title={s.description} onClick={() => open({ scope: s.scope, slug: s.slug })} />
            {spaceDir && !shadowed(s) && <span className="relative flex">
              <Switch on={s.enabled} label={s.name + " 사용"} title={s.enabled ? "이 Space에서 끄기" : "이 Space에서 켜기"} disabled={busy} onClick={() => toggle(s)} />
            </span>}
            <ChevronRight size={14} className="shrink-0 text-fg-faint" />
          </li>)}
        </ul> : (skills || loading) && <p className="py-8 text-center text-[12px] text-fg-muted">
          {!skills ? "스킬을 불러오는 중…" : total ? "조건에 맞는 스킬이 없습니다." : "아직 스킬이 없습니다. 새로 만들거나 가져오세요."}
        </p>}
      </div>
    </div>
  </>;
}

const caption = "text-[12px] text-fg-muted";

function ScopePicker({ spaceDir, value, change }: { spaceDir?: string; value: SkillScope; change: (scope: SkillScope) => void }) {
  return <Segmented label="대상 범위" value={value} change={change}
    options={spaceDir ? [["global", "전역"], ["space", "현재 Space"]] : [["global", "전역"]]} />;
}

function CreatePanel({ spaceDir, busy, create, cancel }: {
  spaceDir?: string;
  busy: boolean;
  create: (scope: SkillScope, slug: string, name: string, description: string) => Promise<void>;
  cancel: () => void;
}) {
  const [scope, setScope] = useState<SkillScope>(spaceDir ? "space" : "global");
  const [slug, setSlug] = useState("");
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const valid = validSkillSlug(slug);
  return <form aria-label="새 스킬" className={list + " p-4"} onSubmit={e => { e.preventDefault(); if (valid) void create(scope, slug, name.trim(), description.trim()); }}>
    <fieldset disabled={busy} className="min-w-0 space-y-3">
      <div className="flex items-center justify-between gap-3"><span className={caption}>대상 범위</span><ScopePicker spaceDir={spaceDir} value={scope} change={setScope} /></div>
      <div className="flex flex-wrap gap-2">
        <input autoFocus className={field + " flex-[1_1_180px] font-mono"} aria-label="슬러그" aria-invalid={!!slug && !valid} aria-describedby="skill-slug-hint"
          placeholder="슬러그 (예: film-grain)" spellCheck={false} autoCapitalize="off" value={slug} onChange={e => setSlug(e.target.value)} />
        <input className={field + " flex-[1_1_180px]"} aria-label="이름" placeholder="이름 (비우면 슬러그)" value={name} onChange={e => setName(e.target.value)} />
      </div>
      <input className={field + " w-full"} aria-label="한 줄 설명" placeholder="한 줄 설명 · 에이전트가 언제 쓸지 판단하는 기준입니다" value={description} onChange={e => setDescription(e.target.value)} />
      <div className="flex items-center gap-2">
        <span id="skill-slug-hint" className={"min-w-0 flex-1 text-[11.5px] leading-[17px] " + (slug && !valid ? "text-danger" : "text-fg-muted")}>
          슬러그는 영문·숫자·<code>. _ -</code>로 64자까지이며, 점으로 시작하거나 끝나거나 점이 이어질 수 없습니다.
        </span>
        <button type="button" className={button} onClick={cancel}>취소</button>
        <button className={button + (valid ? " btn-primary" : "")} disabled={!valid}>만들기</button>
      </div>
    </fieldset>
  </form>;
}

function ImportPanel({ spaceDir, busy, importFrom }: {
  spaceDir?: string;
  busy: boolean;
  importFrom: (load: () => Promise<SkillEntry[]>) => Promise<void>;
}) {
  const [scope, setScope] = useState<SkillScope>(spaceDir ? "space" : "global");
  const [overwrite, setOverwrite] = useState(false);
  const [sources, setSources] = useState<ExternalSkillSource[]>();
  const [sourceError, setSourceError] = useState("");
  const [path, setPath] = useState("");
  const [url, setUrl] = useState("");
  useEffect(() => {
    let live = true;
    api.listExternalSkillSources().then(found => { if (live) setSources(found); }, err => { if (live) setSourceError(errorText(err)); });
    return () => { live = false; };
  }, []);
  const options = { spaceDir, overwrite };
  const local = (dir: string) => void importFrom(() => api.importSkillsLocal(scope, dir, options));
  const repo = url.trim();
  const repoValid = /^https:\/\/github\.com\/[^/\s]+\/[^/\s]+/.test(repo);
  const pickLocal = async () => {
    try {
      const dir = canPickPath() ? await pickFolder("스킬 폴더 선택") : path.trim();
      if (dir) local(dir);
    } catch (err) {
      void importFrom(() => Promise.reject(err));
    }
  };
  return <section aria-label="스킬 가져오기">
    <fieldset disabled={busy} className={rows + " min-w-0"}>
      <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3">
        <ScopePicker spaceDir={spaceDir} value={scope} change={setScope} />
        <div className="flex items-center gap-2.5">
          <span className={caption}>기존 스킬 덮어쓰기</span>
          <Switch on={overwrite} label="기존 스킬 덮어쓰기" onClick={() => setOverwrite(!overwrite)} />
        </div>
      </div>
      <div className="space-y-2 px-4 py-3.5">
        <p className="text-fg">외부 도구에서 가져오기</p>
        {sources?.map(s => <div key={s.id} className="flex items-center gap-3">
          <span className="min-w-0 flex-1 truncate text-fg-muted" title={s.path}>{s.label} · {s.skillCount}개</span>
          <button type="button" className={button} aria-label={s.label + "에서 가져오기"} onClick={() => local(s.path)}>가져오기</button>
        </div>)}
        {!sources?.length && <p className="text-fg-muted">{sourceError || (sources ? "감지된 스킬 폴더가 없습니다." : "찾는 중…")}</p>}
      </div>
      <div className="space-y-2 px-4 py-3.5">
        <p className="text-fg">{isRemoteHost() ? "원격 호스트 폴더" : "로컬 폴더"}</p>
        <div className="flex flex-wrap items-center gap-2">
          {canPickPath() ? <span className="min-w-0 flex-1 text-fg-muted">스킬 폴더 하나 또는 여러 스킬이 든 상위 폴더</span>
            : <input className={field + " flex-1"} aria-label="스킬 폴더" placeholder={isRemoteHost() ? "원격 호스트의 폴더 경로" : "미리보기용 폴더 경로"} value={path} onChange={e => setPath(e.target.value)} />}
          <button type="button" className={button} disabled={!canPickPath() && !path.trim()} onClick={() => void pickLocal()}><FolderOpen size={14} />{isRemoteHost() ? "가져오기" : "폴더 선택"}</button>
        </div>
      </div>
      <form className="space-y-2 px-4 py-3.5" onSubmit={e => { e.preventDefault(); if (repoValid) void importFrom(() => api.importSkillsGithub(scope, repo, options)); }}>
        <p className="text-fg">GitHub URL</p>
        <div className="flex gap-2">
          <input className={field + " flex-1"} type="url" aria-label="GitHub URL" placeholder="https://github.com/owner/repo 또는 …/tree/main/path" value={url} onChange={e => setUrl(e.target.value)} />
          <button className={button} disabled={!repoValid}>{busy ? "가져오는 중…" : "가져오기"}</button>
        </div>
      </form>
    </fieldset>
  </section>;
}
