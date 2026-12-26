import { memo, useEffect, useMemo, useRef, useState } from "react";
import { Check, File, Film, Folder, FolderOpen, Lock, Plus, RefreshCw, SlidersHorizontal, Square } from "lucide-react";
import { api, errorText, mediaSrc } from "../api";
import type { CanvasArtifact, PluginInfo, SkillEntry, SpaceBoard, SpaceStorageSummary, WorkspaceFileEntry } from "../types";
import {
  canCancel,
  cancelActivity,
  cancelsRun,
  formatProgressStatus,
  jobName,
  pluginName,
  recentGenerations,
  useActivity,
  useNow,
  type ActivityJob,
  type ActivitySource,
  type Generation,
} from "../lib/activity";
import { useArtifactSrc } from "../lib/artifact";
import { notifySkillsChanged, useSkillsVersion } from "../lib/skills";

function size(n: number) {
  if (n < 1024) return n + " B";
  if (n < 1024 ** 2) return (n / 1024).toFixed(1) + " KB";
  if (n < 1024 ** 3) return (n / 1024 ** 2).toFixed(n < 100 * 1024 ** 2 ? 1 : 0) + " MB";
  return (n / 1024 ** 3).toFixed(2) + " GB";
}

/** Renames something in place. `onDone(null)` means nothing changed. */
export function InlineEditor({ initial, placeholder, className = "", onDone }: {
  initial: string;
  placeholder?: string;
  className?: string;
  onDone: (value: string | null) => void;
}) {
  const [value, setValue] = useState(initial);
  // Closing the input also blurs it, which must not save twice or undo a cancel.
  const done = useRef(false);
  const finish = (next: string | null) => {
    if (done.current) return;
    done.current = true;
    onDone(next);
  };
  return (
    <input
      autoFocus
      value={value}
      placeholder={placeholder}
      aria-label={placeholder ?? "이름"}
      spellCheck={false}
      onFocus={(e) => e.currentTarget.select()}
      onChange={(e) => setValue(e.target.value)}
      onBlur={() => finish(value === initial ? null : value)}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.nativeEvent.isComposing || e.keyCode === 229) return;
        if (e.key === "Enter") finish(value);
        if (e.key === "Escape") {
          e.preventDefault(); // Keeps a surrounding popover open.
          finish(null);
        }
      }}
      className={`field px-2! ${className}`}
    />
  );
}

/** Blocks external agents and cloud image generation for this Space. */
export function LocalOnlyToggle({ on, toggle }: { on: boolean; toggle: () => void }) {
  return (
    <button role="switch" aria-checked={on} title="외부 에이전트 및 클라우드 이미지 생성 차단" className="session-row shrink-0 text-fg-muted!" onClick={toggle}>
      <Lock size={13} className="shrink-0" />
      <span className="flex-1">로컬 전용</span>
      <span className="switch" />
    </button>
  );
}

const SKILLS_PAGE = 40;
/** Every tab has one row of actions above one scrolling body. */
const PANE_BAR = "flex h-[34px] shrink-0 items-center gap-1 pl-1";
const PANE_BODY = "scroll-thin -mr-1 min-h-0 flex-1 overflow-y-auto pr-1 pb-2";

/** The skills agents can use in this Space, its own first. */
function useSpaceSkills(spaceDir: string) {
  const version = useSkillsVersion();
  const [skills, setSkills] = useState<SkillEntry[] | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    api.listSkills(spaceDir).then(
      (list) => live && setSkills([...list.filter((s) => s.scope === "space"), ...list.filter((s) => s.scope === "global")]),
      (e) => live && setError(errorText(e)),
    );
    return () => {
      live = false;
    };
  }, [spaceDir, version]);
  return { skills, error, setError };
}

/** `onOpen` without a slug opens the whole list. */
function Skills({ spaceDir, state: { skills, error, setError }, onOpen }: {
  spaceDir: string; state: ReturnType<typeof useSpaceSkills>; onOpen?: (slug?: string) => void;
}) {
  const [limit, setLimit] = useState(SKILLS_PAGE);
  const act = async (task: () => Promise<unknown>) => {
    setError("");
    try {
      await task();
    } catch (e) {
      setError(errorText(e));
    }
    notifySkillsChanged();
  };
  return (
    <>
      <div className={PANE_BAR}>
        <span className="min-w-0 flex-1 truncate text-[11.5px]">{skills && `${skills.filter((s) => s.enabled).length}개 사용 중`}</span>
        <span className="flex">
          {onOpen && (
            <button className="icon-btn" title="스킬 관리" aria-label="스킬 관리" onClick={() => onOpen()}>
              <SlidersHorizontal size={14} />
            </button>
          )}
          <button className="icon-btn" title="폴더 열기" aria-label="스킬 폴더 열기" onClick={() => void act(() => api.openSkillsFolder("space", { spaceDir }))}>
            <FolderOpen size={14} />
          </button>
          <button className="icon-btn" title="새로고침" aria-label="스킬 새로고침" onClick={() => void act(async () => {})}>
            <RefreshCw size={14} />
          </button>
        </span>
      </div>
      <div className={PANE_BODY}>
      {error && <p role="alert" className="px-1 pb-2 text-danger [overflow-wrap:anywhere]">{error}</p>}
      {skills && !skills.length && <p className="px-1 pb-3">사용할 수 있는 스킬이 없습니다</p>}
      {!!skills?.length && (
        <div className="pb-3">
          {skills.slice(0, limit).map((skill) => {
            const scope = skill.scope === "space" ? "Space" : "전역";
            return (
              <div key={skill.slug} className="flex h-[30px] items-center rounded-[6px] hover:bg-hover">
                <button
                  title={[skill.name, skill.description, `/${skill.slug} · ${scope}`].filter(Boolean).join("\n")}
                  className="flex h-full min-w-0 flex-1 items-center gap-2 rounded-[6px] px-1 text-left"
                  onClick={() => onOpen?.(skill.slug)}
                >
                  <span className={`min-w-0 truncate ${skill.enabled && skill.hasSkillMd ? "text-fg-soft" : ""}`}>{skill.name}</span>
                  <span className="ml-auto shrink-0 text-[11px] text-fg-faint">{skill.hasSkillMd ? scope : "SKILL.md 없음"}</span>
                </button>
                <button role="switch" aria-checked={skill.enabled} aria-label={`${skill.name} 사용`} title={skill.enabled ? "끄기" : "켜기"}
                  className="flex h-full shrink-0 items-center rounded-[6px] pl-1"
                  onClick={() => void act(() => api.setSkillEnabled(spaceDir, skill.slug, !skill.enabled))}>
                  <span className="switch" />
                </button>
              </div>
            );
          })}
          <MoreButton left={skills.length - limit} onClick={() => setLimit(Infinity)} />
        </div>
      )}
      </div>
    </>
  );
}

const PAGE = 60;
const TILE = "size-[36px] shrink-0 rounded-[6px] bg-sheet outline-[0.5px] -outline-offset-1 outline-line-2";

/** A static tile. A <video> per row would start one decoder each and stall the webview. */
function IconTile({ icon: Icon }: { icon: typeof Film }) {
  return <span className={`flex items-center justify-center text-fg-muted ${TILE}`}><Icon size={15} /></span>;
}

type PreviewFile = (file: import("./AgentPanel").PreviewMediaFile) => void;

const FileRow = memo(function FileRow({ file, selected, onSelect, onAdd, onPreviewFile }: {
  file: WorkspaceFileEntry;
  selected: boolean;
  onSelect: (path: string) => void;
  onPreviewFile?: PreviewFile;
  onAdd?: (path: string) => void;
}) {
  const video = file.mimeType.startsWith("video/");
  return (
    <div data-file={file.relativePath} className={`group relative rounded-[6px] ${selected ? "bg-pressed" : "hover:bg-hover"}`}>
      <button
        onDoubleClick={() => file.isMedia && onPreviewFile?.({ filePath: file.filePath, name: file.name, mediaKind: video ? "video" : "image" })}
        aria-pressed={selected}
        title={file.relativePath}
        onClick={() => onSelect(file.filePath)}
        className="flex w-full items-center gap-2 rounded-[6px] px-1 py-1.5 text-left"
      >
        {file.isMedia && !video
          ? <img loading="lazy" decoding="async" draggable={false} alt="" className={`object-cover ${TILE}`} src={mediaSrc(file.filePath)} />
          : <IconTile icon={video ? Film : File} />}
        <span className="min-w-0 flex-1">
          <span className="block truncate text-fg-soft">{file.name}</span>
        </span>
        <span className={onAdd ? `group-focus-within:opacity-0 group-hover:opacity-0 ${selected ? "opacity-0" : ""}` : ""}>{size(file.sizeBytes)}</span>
      </button>
      {selected && (
        <div className="mr-2 ml-12 pb-1 text-[11px] leading-[15px] text-fg-muted select-text [overflow-wrap:anywhere]">
          {file.relativePath}
          <span className="block text-fg-faint">{new Date(file.modifiedAt).toLocaleString("ko-KR", { dateStyle: "medium", timeStyle: "short" })}</span>
        </div>
      )}
      {onAdd && (
        <button
          title="캔버스에 추가"
          aria-label={`${file.name} 캔버스에 추가`}
          onClick={() => onAdd(file.filePath)}
          className={`icon-btn absolute top-[11px] right-1 size-[26px]! border-[0.5px] border-line-2 bg-base group-focus-within:opacity-100 group-hover:opacity-100 ${selected ? "" : "opacity-0"}`}
        >
          <Plus size={14} />
        </button>
      )}
    </div>
  );
});

function MoreButton({ left, onClick }: { left: number; onClick: () => void }) {
  return left > 0 ? <button className="session-row justify-center text-[12px]! text-fg-muted!" onClick={onClick}>{left}개 더 보기</button> : null;
}

/** What takes up space in `scratch/`, largest first, with a confirmed delete. */
function ScratchCleaner({ summary, onDelete }: { summary: SpaceStorageSummary; onDelete: (paths: string[]) => Promise<void> }) {
  const [checked, setChecked] = useState<ReadonlySet<string>>(new Set());
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [limit, setLimit] = useState(PAGE);
  const entries = summary.scratchEntries;
  const chosen = entries.filter((e) => checked.has(e.relativePath));
  const toggle = (path: string) => {
    setConfirming(false);
    setChecked((old) => {
      const next = new Set(old);
      if (!next.delete(path)) next.add(path);
      return next;
    });
  };
  const remove = async () => {
    setBusy(true);
    await onDelete(chosen.map((e) => e.relativePath));
    setChecked(new Set());
    setConfirming(false);
    setBusy(false);
  };
  if (!entries.length) return <p className="px-1 pt-1 pb-2">정리할 파일이 없습니다</p>;
  return (
    <div role="group" aria-label="작업실 정리" className="mb-2 rounded-[8px] border-[0.5px] border-line p-1">
      <div className="scroll-thin max-h-[264px] overflow-y-auto">
        {entries.slice(0, limit).map((e) => {
          const on = checked.has(e.relativePath);
          return (
            <button key={e.relativePath} role="checkbox" aria-checked={on} disabled={busy} title={e.relativePath}
              className="flex h-[30px] w-full items-center gap-2 rounded-[6px] px-1 text-left hover:bg-hover" onClick={() => toggle(e.relativePath)}>
              <span className={`flex size-[14px] shrink-0 items-center justify-center rounded-[4px] border-[0.5px] ${on ? "border-transparent bg-fg text-(--mx-on-primary)" : "border-line-3"}`}>
                {on && <Check size={11} />}
              </span>
              {e.isDir ? <Folder size={13} className="shrink-0" /> : <File size={13} className="shrink-0" />}
              <span className="min-w-0 flex-1 truncate text-fg-soft">{e.name}</span>
              {e.isDir && <span className="shrink-0 text-[11px] text-fg-faint">{e.fileCount}개</span>}
              <span className="shrink-0">{size(e.sizeBytes)}</span>
            </button>
          );
        })}
        <MoreButton left={entries.length - limit} onClick={() => setLimit(limit + PAGE)} />
      </div>
      {chosen.length > 0 && (
        <div className="mt-1 flex items-center justify-end gap-1 border-t border-line pt-1">
          {confirming ? (
            <>
              <span className="mr-auto min-w-0 truncate pl-1">{size(chosen.reduce((sum, e) => sum + e.sizeBytes, 0))} 영구 삭제</span>
              <button className="btn btn-ghost h-[24px]! px-2! text-[12px]!" disabled={busy} onClick={() => setConfirming(false)}>취소</button>
              <button className="btn h-[24px]! px-2! text-[12px]! text-danger!" disabled={busy} onClick={() => void remove()}>{busy ? "삭제 중…" : "삭제"}</button>
            </>
          ) : (
            <button className="btn btn-ghost h-[24px]! px-2! text-[12px]!" onClick={() => setConfirming(true)}>선택 삭제 ({chosen.length})</button>
          )}
        </div>
      )}
    </div>
  );
}

type FileScope = WorkspaceFileEntry["scope"];
const SCOPES = {
  scratch: { name: "작업실", kinds: [["미디어", (f) => f.isMedia]] },
  assets: { name: "에셋", kinds: [["이미지", (f) => !f.mimeType.startsWith("video/")], ["영상", (f) => f.mimeType.startsWith("video/")]] },
} satisfies Record<FileScope, { name: string; kinds: [string, (f: WorkspaceFileEntry) => boolean][] }>;

/** One folder of the Space: its size, a filter and its files. */
function FilePane({ scope, files, summary, onReload, onOpenFolder, onClean, onAdd, onPreviewFile }: {
  scope: FileScope;
  /** Null until loaded. */
  files: WorkspaceFileEntry[] | null;
  summary: SpaceStorageSummary | null;
  onReload: () => void;
  onOpenFolder: () => void;
  onClean?: (paths: string[]) => Promise<void>;
  onAdd?: (path: string) => void;
  onPreviewFile?: PreviewFile;
}) {
  const { name, kinds } = SCOPES[scope];
  const [selected, setSelected] = useState<string | null>(null);
  const [kind, setKind] = useState("");
  const [query, setQuery] = useState("");
  const [cleaning, setCleaning] = useState(false);
  const [limit, setLimit] = useState(PAGE);
  const [select] = useState(() => (path: string) => setSelected((cur) => (cur === path ? null : path)));
  const all = files ?? [];
  // A filter that would keep everything or nothing is no choice.
  const options = kinds.filter(([, test]) => all.some(test) && !all.every(test));
  const test = options.find(([label]) => label === kind)?.[1];
  const q = query.trim().toLowerCase();
  const rows = all.filter((f) => (!test || test(f)) && f.relativePath.toLowerCase().includes(q));
  return (
    <>
      <div className={PANE_BAR}>
        <span data-storage className="min-w-0 flex-1 truncate text-[11.5px]" title={summary ? `Space 전체 ${size(summary.totalBytes)}` : undefined}>
          {summary && `${name} ${size(scope === "scratch" ? summary.scratchBytes : summary.assetsBytes)}`}
        </span>
        {onClean && summary && (
          <button aria-expanded={cleaning} className={`pill-btn h-[22px]! text-[11.5px]! ${cleaning ? "bg-pressed text-fg!" : ""}`}
            onClick={() => setCleaning(!cleaning)}>정리</button>
        )}
        <span className="flex">
          <button className="icon-btn" title="Space 폴더 열기" aria-label="Space 폴더 열기" onClick={onOpenFolder}>
            <FolderOpen size={14} />
          </button>
          <button className="icon-btn" title="새로고침" aria-label="파일 새로고침" onClick={onReload}>
            <RefreshCw size={14} />
          </button>
        </span>
      </div>
      {all.length > 0 && (
        <div className="flex shrink-0 items-center gap-1 pb-1.5">
          <input
            aria-label={`${name} 파일 검색`}
            placeholder="파일 검색…"
            spellCheck={false}
            value={query}
            className="field h-[26px]! min-w-0 flex-1 border-[0.5px]! px-2! text-[12px]!"
            onChange={(e) => setQuery(e.target.value)}
          />
          {options.length > 0 && (
            <span role="group" aria-label="파일 종류" className="flex shrink-0">
              {["전체", ...options.map(([label]) => label)].map((label) => {
                const on = label === "전체" ? !test : label === kind;
                return (
                  <button key={label} aria-pressed={on} className={`pill-btn h-[22px]! px-1.5! text-[11.5px]! ${on ? "bg-pressed text-fg!" : ""}`}
                    onClick={() => setKind(label)}>{label}</button>
                );
              })}
            </span>
          )}
        </div>
      )}
      <div data-scope={scope} className={PANE_BODY}>
        {onClean && cleaning && summary && <ScratchCleaner summary={summary} onDelete={onClean} />}
        {files && !rows.length && <p className="px-1 py-1">{all.length ? "검색 결과 없음" : "파일이 없습니다"}</p>}
        {rows.slice(0, limit).map((f) => (
          <FileRow key={f.filePath} file={f} onPreviewFile={onPreviewFile} selected={selected === f.filePath} onSelect={select} onAdd={f.isMedia ? onAdd : undefined} />
        ))}
        <MoreButton left={rows.length - limit} onClick={() => setLimit(limit + PAGE)} />
      </div>
    </>
  );
}

const TABS = [["scratch", "작업실"], ["assets", "에셋"], ["skills", "스킬"]] as const;
type Tab = (typeof TABS)[number][0];
/** The drawer unmounts when it closes, and comes back on the same tab. */
let lastTab: Tab = "scratch";

export function Files({ board, promote, onPreviewFile, onOpenSkill }: { onPreviewFile?: PreviewFile; onOpenSkill?: (slug?: string) => void; board: SpaceBoard; promote: (paths: string[]) => void }) {
  const { spaceDir } = board;
  const [files, setFiles] = useState<WorkspaceFileEntry[] | null>(null);
  const [summary, setSummary] = useState<SpaceStorageSummary | null>(null);
  const [refresh, setRefresh] = useState(0);
  const [error, setError] = useState("");
  const [tab, setTab] = useState(lastTab);
  const skills = useSpaceSkills(spaceDir);
  // Moving a card changes the board but no file.
  const assetKey = board.artifacts.map((a) => a.id).join();
  useEffect(() => {
    let live = true;
    api.listWorkspaceFiles(spaceDir).then(
      (f) => live && setFiles(f),
      (e) => live && setError(errorText(e)),
    );
    return () => {
      live = false;
    };
  }, [spaceDir, assetKey, refresh]);
  // Measuring walks the whole folder, so it runs on open, on refresh and after a cleanup only.
  useEffect(() => {
    let live = true;
    api.getSpaceStorageSummary(spaceDir).then(
      (s) => live && setSummary(s),
      (e) => live && setError(errorText(e)),
    );
    return () => {
      live = false;
    };
  }, [spaceDir, refresh]);
  const reload = () => {
    setError("");
    setRefresh((x) => x + 1);
  };
  const clean = async (paths: string[]) => {
    let failure = "";
    try {
      setSummary(await api.deleteScratchPaths(spaceDir, paths));
    } catch (e) {
      failure = errorText(e);
    }
    // Also after a failure: some of the paths may be gone.
    reload();
    setError(failure);
  };
  const promoteRef = useRef(promote);
  promoteRef.current = promote;
  const [add] = useState(() => (path: string) => promoteRef.current([path]));
  const openTab = (next: Tab) => {
    lastTab = next;
    setTab(next);
  };
  const byScope = useMemo(() => ({
    scratch: files?.filter((f) => f.scope === "scratch") ?? null,
    assets: files?.filter((f) => f.scope === "assets") ?? null,
  }), [files]);
  const counts = { scratch: byScope.scratch?.length, assets: byScope.assets?.length, skills: skills.skills?.length };
  return (
    <div className="flex min-h-0 flex-1 flex-col px-2 pt-1.5 text-[12px] text-fg-muted tabular-nums">
      <div
        role="tablist"
        aria-label="파일과 스킬"
        className="flex shrink-0 gap-0.5 rounded-[8px] border-[0.5px] border-line bg-sheet p-0.5"
        onKeyDown={(e) => {
          const step = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
          if (!step || e.altKey) return;
          e.preventDefault();
          const next = (TABS.findIndex(([id]) => id === tab) + step + TABS.length) % TABS.length;
          openTab(TABS[next][0]);
          (e.currentTarget.children[next] as HTMLElement).focus();
        }}
      >
        {TABS.map(([id, label]) => (
          <button key={id} role="tab" aria-selected={tab === id} tabIndex={tab === id ? 0 : -1} onClick={() => openTab(id)}
            className={`flex h-[24px] min-w-0 flex-1 items-center justify-center gap-1 rounded-[6px] ${tab === id ? "bg-pressed text-fg" : "hover:bg-hover hover:text-fg"}`}>
            {label}
            {counts[id] !== undefined && <span className="truncate text-[11px] text-fg-faint">{counts[id]}</span>}
          </button>
        ))}
      </div>
      <div role="tabpanel" aria-label={TABS.find(([id]) => id === tab)![1]} className="flex min-h-0 flex-1 flex-col">
        {tab !== "skills" && error && <p role="alert" className="px-1 pt-2 text-danger [overflow-wrap:anywhere]">{error}</p>}
        {tab === "skills" ? <Skills spaceDir={spaceDir} state={skills} onOpen={onOpenSkill} /> : (
          <FilePane
            key={tab}
            scope={tab}
            files={byScope[tab]}
            summary={summary}
            onReload={reload}
            onOpenFolder={() => void api.openSpaceFolder(spaceDir).catch((e) => setError(errorText(e)))}
            onClean={tab === "scratch" ? clean : undefined}
            onAdd={tab === "scratch" ? add : undefined}
            onPreviewFile={onPreviewFile}
          />
        )}
      </div>
    </div>
  );
}

const MAX_RECENT = 60;

function timeAgo(iso: string, now: number) {
  const date = new Date(iso);
  const minutes = Math.floor((now - date.getTime()) / 60_000);
  if (minutes < 1) return "방금";
  if (minutes < 60) return `${minutes}분 전`;
  if (minutes < 24 * 60) return `${Math.floor(minutes / 60)}시간 전`;
  return date.toLocaleDateString("ko-KR", { month: "numeric", day: "numeric" });
}

function SourceBadge({ source }: { source: ActivitySource }) {
  return (
    <span className="shrink-0 rounded-[4px] border-[0.5px] border-line-2 px-1 text-[10.5px] leading-[15px] text-fg-muted">
      {source === "local" ? "로컬" : "클라우드"}
    </span>
  );
}

function JobCard({ job, plugins, elsewhere, onError }: { job: ActivityJob; plugins: PluginInfo[]; elsewhere: boolean; onError: (msg: string) => void }) {
  const percent = job.percent == null ? undefined : Math.max(0, Math.min(100, job.percent));
  const name = jobName(job, plugins);
  const status = formatProgressStatus(job);
  const cancelLabel = cancelsRun(job) ? "취소 (에이전트 실행 중단)" : "생성 취소";
  return (
    <div data-job={job.id} className="rounded-[8px] border-[0.5px] border-line bg-base px-2 py-1.5">
      <div className="flex h-[22px] items-center gap-1.5">
        <SourceBadge source={job.source} />
        <span className="min-w-0 flex-1 truncate text-[12.5px] text-fg" title={name}>{name}</span>
        {canCancel(job) && (
          <button
            className="icon-btn size-[22px]!"
            title={cancelLabel}
            aria-label={cancelLabel}
            disabled={job.cancelling}
            onClick={() => void cancelActivity(job).catch((e) => onError(errorText(e)))}
          >
            <Square size={10} fill="currentColor" />
          </button>
        )}
      </div>
      {job.prompt && <div className="line-clamp-2 leading-[17px] text-fg-soft [overflow-wrap:anywhere]" title={job.prompt}>{job.prompt}</div>}
      <div className="flex gap-2 text-[11.5px]">
        <span className="min-w-0 flex-1 truncate" title={status}>{elsewhere ? `다른 Space · ${status}` : status}</span>
        {percent !== undefined && <span className="shrink-0">{Math.round(percent)}%</span>}
      </div>
      <div
        className="activity-track mt-1.5 mb-0.5"
        role="progressbar"
        aria-label={name}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent === undefined ? undefined : Math.round(percent)}
      >
        <div data-indeterminate={percent === undefined || undefined} style={percent === undefined ? undefined : { width: `${percent}%` }} />
      </div>
    </div>
  );
}

function GenerationThumb({ a, spaceDir }: { a: CanvasArtifact; spaceDir: string }) {
  const { src, onError } = useArtifactSrc(a, false, spaceDir);
  return a.mediaKind === "video"
    ? <IconTile icon={Film} />
    : <img loading="lazy" alt="" draggable={false} className={`object-cover ${TILE}`} src={src} onError={onError} />;
}

function GenerationRow({ item, spaceDir, now, onFocus }: { item: Generation; spaceDir: string; now: number; onFocus: (id: string) => void }) {
  return (
    <button
      className="flex w-full items-start gap-2 rounded-[6px] px-1 py-2 text-left hover:bg-hover"
      title={`${item.name}\n${item.prompt}`}
      onClick={() => onFocus(item.artifact.id)}
    >
      <GenerationThumb a={item.artifact} spaceDir={spaceDir} />
      <span className="min-w-0 flex-1">
        <span className="line-clamp-2 text-[12.5px] leading-[17px] text-fg [overflow-wrap:anywhere]">{item.prompt}</span>
        <span className="mt-1 flex items-center gap-1.5 text-[11px]">
          <SourceBadge source={item.source} />
          <span className="min-w-0 truncate">{item.name}</span>
          {item.count > 1 && <span className="shrink-0 text-fg-soft">×{item.count}</span>}
          <time className="ml-auto shrink-0 text-fg-faint" dateTime={item.createdAt} title={new Date(item.createdAt).toLocaleString("ko-KR")}>
            {timeAgo(item.createdAt, now)}
          </time>
        </span>
      </span>
    </button>
  );
}

/** Live local and cloud generation jobs, then what this Space generated lately. */
export function ActivityDrawer({ board, plugins, onFocusArtifact, onError }: {
  board: SpaceBoard;
  plugins: PluginInfo[];
  onFocusArtifact: (id: string) => void;
  onError: (msg: string) => void;
}) {
  const { jobs, gpu } = useActivity();
  const now = useNow();
  const recent = useMemo(() => recentGenerations(board.artifacts, plugins), [board.artifacts, plugins]);
  const owner = pluginName(gpu.pluginId, plugins);
  return (
    <div className="scroll-thin overflow-auto px-2 pb-2 text-[12px] text-fg-muted tabular-nums">
      <h2 className="drawer-heading">생성 활동</h2>
      <div role="status" className="mt-0.5 mb-2 flex h-[24px] items-center gap-1.5 rounded-full border-[0.5px] border-line px-2.5 text-[11.5px]">
        <span className={`size-1.5 shrink-0 rounded-full ${gpu.busy ? "pulse-dot bg-fg" : "bg-tint/20"}`} />
        <span className="truncate">{gpu.busy ? ["GPU 사용 중", owner].filter(Boolean).join(" · ") : "로컬 GPU 유휴"}</span>
      </div>
      {jobs.length > 0 && (
        <section aria-label="진행 중" className="mb-2">
          <h3 className="px-1 pt-1 pb-1.5 text-[11.5px]">진행 중</h3>
          <div className="space-y-1.5">
            {jobs.map((job) => <JobCard key={job.id} job={job} plugins={plugins} elsewhere={job.spaceDir !== board.spaceDir} onError={onError} />)}
          </div>
        </section>
      )}
      <section aria-label="최근 생성">
        <h3 className="px-1 pt-1 pb-1 text-[11.5px]">최근 생성</h3>
        {!recent.length && <p className="px-1 py-1 text-fg-faint">아직 생성한 결과가 없습니다</p>}
        {recent.slice(0, MAX_RECENT).map((item) => (
          <GenerationRow key={item.id} item={item} spaceDir={board.spaceDir} now={now} onFocus={onFocusArtifact} />
        ))}
      </section>
    </div>
  );
}
