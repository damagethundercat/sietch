import { memo, useEffect, useMemo, useRef, useState } from "react";
import { Check, Copy, File, Film, Folder, FolderOpen, Music, Plus, RefreshCw, SlidersHorizontal, Square } from "lucide-react";
import { copyText } from "../lib/clipboard";
import { useHostApi } from "../lib/useHostApi";
import { errorText, isMediaMime, mediaKindForMime, mediaMime, mediaSrc } from "../api";
import type { CacheCleanupOptions, CompressAssetsRequest, CompressAssetsResult, CanvasArtifact, PluginInfo, SkillEntry, SpaceBoard, SpaceStorageSummary, WorkspaceFileEntry } from "../types";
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
import { notifySkillsChanged, useSkillsVersion } from "../lib/skills";
import { MediaThumb } from "./MediaThumb";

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

const SKILLS_PAGE = 40;
/** Every tab has one row of actions above one scrolling body. */
const PANE_BAR = "flex h-[34px] shrink-0 items-center gap-1 pl-1";
const PANE_BODY = "scroll-thin -mr-1 min-h-0 flex-1 overflow-y-auto pr-1 pb-2";

/** The skills agents can use in this Space, its own first. */
function useSpaceSkills(spaceDir: string) {
  const api = useHostApi();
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
function Skills({ spaceDir, isRemote, state: { skills, error, setError }, onOpen }: {
  spaceDir: string; isRemote?: boolean; state: ReturnType<typeof useSpaceSkills>; onOpen?: (slug?: string) => void;
}) {
  const api = useHostApi();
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
          {!isRemote && (
            <button className="icon-btn" title="폴더 열기" aria-label="스킬 폴더 열기" onClick={() => void act(() => api.openSkillsFolder("space", { spaceDir }))}>
              <FolderOpen size={14} />
            </button>
          )}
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

/** The media kind of a file, or null for anything else. */
function fileKind(f: WorkspaceFileEntry) {
  const mime = mediaMime(f.name, f.mimeType);
  return f.isMedia || mime.startsWith("audio/") ? mediaKindForMime(isMediaMime(mime) ? mime : "image/") : null;
}

type PreviewFile = (file: import("./AgentPanel").PreviewMediaFile) => void;

const FileRow = memo(function FileRow({ file, selected, onSelect, onAdd, onPreviewFile }: {
  file: WorkspaceFileEntry;
  selected: boolean;
  onSelect: (path: string) => void;
  onPreviewFile?: PreviewFile;
  onAdd?: (path: string) => void;
}) {
  const kind = fileKind(file);
  return (
    <div data-file={file.relativePath} className={`group relative rounded-[6px] ${selected ? "bg-pressed" : "hover:bg-hover"}`}>
      <button
        onDoubleClick={() => kind && onPreviewFile?.({ filePath: file.filePath, name: file.name, mediaKind: kind })}
        aria-pressed={selected}
        title={file.relativePath}
        onClick={() => onSelect(file.filePath)}
        className="flex w-full items-center gap-2 rounded-[6px] px-1 py-1.5 text-left"
      >
        {kind === "image"
          ? <img loading="lazy" decoding="async" draggable={false} alt="" className={`object-cover ${TILE}`} src={mediaSrc(file.filePath)} />
          : <IconTile icon={kind === "video" ? Film : kind === "audio" ? Music : File} />}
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

type Optimize = {
  cleanup: (options: CacheCleanupOptions) => Promise<void>;
  compress: (request: CompressAssetsRequest) => Promise<CompressAssetsResult>;
};
const smallButton = "pill-btn h-[24px]! shrink-0 px-2! text-[11.5px]!";

function AssetCompressor({ summary, compress }: { summary: SpaceStorageSummary; compress: Optimize["compress"] }) {
  const [checked, setChecked] = useState<string[]>([]);
  const [lossless, setLossless] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const items = summary.compressibleAssets;
  const chosen = items.filter(a => checked.includes(a.artifactId));
  const all = chosen.length === items.length;
  const saving = chosen.reduce((sum, a) => sum + (lossless && a.mediaKind === "image"
    ? Math.floor(a.sizeBytes * .2) : a.estimatedSavedBytes), 0);
  const run = async () => {
    setBusy(true);
    setMessage("");
    try {
      const result = await compress({ artifactIds: chosen.map(a => a.artifactId), imageMode: lossless ? "webp_lossless" : "webp_high" });
      setChecked([]);
      setMessage(`${result.compressed}개 압축 완료 · ${size(result.savedBytes)} 절감`
        + (result.skipped ? ` · ${result.skipped}개 건너뜀` : "")
        + (result.errors.length ? ` · 실패 ${result.errors.length}개 — ${result.errors[0]}` : ""));
    } catch (e) {
      setMessage(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <fieldset disabled={busy} aria-label="에셋 압축" className="mb-2 min-w-0 space-y-1.5 rounded-[8px] border-[0.5px] border-line p-2">
      {message && <p role="status" className="text-fg-soft [overflow-wrap:anywhere]">{message}</p>}
      {!items.length ? !message && <p>압축할 에셋이 없습니다</p> : <>
        <p className="leading-relaxed">레시피와 캔버스 배치는 유지되며 원본보다 작아진 파일만 교체됩니다</p>
        {items.some(a => a.mediaKind === "image") && <div className="flex flex-wrap gap-1">
          {["고화질 WebP (92)", "무손실 WebP"].map((label, i) => (
            <button key={label} aria-pressed={lossless === !!i} className={`${smallButton} ${lossless === !!i ? "bg-pressed text-fg!" : ""}`}
              onClick={() => setLossless(!!i)}>{label}</button>
          ))}
        </div>}
        {items.some(a => a.mediaKind === "video") && <p>영상은 MP4로 손실 압축됩니다</p>}
        <div className="scroll-thin max-h-[210px] overflow-y-auto">
          {[{ artifactId: "", filename: "전체 선택", sizeBytes: 0 }, ...items].map(({ artifactId: id, filename, sizeBytes }) => {
            const on = id ? checked.includes(id) : all;
            return <button key={id} role="checkbox" aria-checked={on} title={filename}
              className="flex h-[28px] w-full items-center gap-2 rounded-[6px] px-1 text-left hover:bg-hover"
              onClick={() => setChecked(id ? (on ? checked.filter(x => x !== id) : [...checked, id]) : all ? [] : items.map(a => a.artifactId))}>
              <span className={`flex size-[14px] shrink-0 items-center justify-center rounded-[4px] border-[0.5px] ${on ? "border-transparent bg-fg text-(--mx-on-primary)" : "border-line-3"}`}>
                {on && <Check size={11} />}
              </span>
              <span className="min-w-0 flex-1 truncate text-fg-soft">{filename}</span>
              {id ? size(sizeBytes) : `${chosen.length}/${items.length}`}
            </button>;
          })}
        </div>
        <div className="flex flex-wrap items-center justify-between gap-1 border-t border-line pt-1.5">
          <span>예상 절감 {size(saving)}</span>
          <button disabled={!chosen.length || busy} className="btn h-[26px]! px-2! text-[12px]!" onClick={() => void run()}>{busy ? "압축 중…" : "선택 압축"}</button>
        </div>
      </>}
    </fieldset>
  );
}

/** What takes up space in `scratch/`, largest first, with a confirmed delete. */
function ScratchCleaner({ summary, onDelete, cleanup }: { cleanup: Optimize["cleanup"]; summary: SpaceStorageSummary; onDelete: (paths: string[]) => Promise<void> }) {
  const [checked, setChecked] = useState<ReadonlySet<string>>(new Set());
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [limit, setLimit] = useState(PAGE);
  const entries = summary.scratchEntries.filter(e => e.name.toLowerCase() !== ".plugin-jobs");
  const smart = [
    ["removeDuplicateScratch", "에셋 중복 사본", summary.duplicateScratchPaths.length, summary.duplicateScratchBytes, "중복 정리"],
    ["clearPluginJobs", "임시 플러그인 작업", summary.pluginJobsCount, summary.pluginJobsBytes, "임시 정리"],
    ["pruneOrphanThumbs", "고아 썸네일", summary.orphanThumbsCount, summary.orphanThumbsBytes, "캐시 정리"],
  ] as const;
  const clean = async (key: keyof CacheCleanupOptions) => {
    setBusy(true);
    setConfirming(false);
    setChecked(new Set());
    try {
      await cleanup({ removeDuplicateScratch: false, clearPluginJobs: false, pruneOrphanThumbs: false, [key]: true });
    } finally {
      setBusy(false);
    }
  };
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
  if (!entries.length && !smart.some(row => row[2])) return <p className="px-1 pt-1 pb-2">정리할 파일이 없습니다</p>;
  return (
    <div role="group" aria-label="작업실 정리" className="mb-2 rounded-[8px] border-[0.5px] border-line p-1">
      {smart.map(([key, label, count, bytes, action]) => count > 0 && (
        <div key={key} className="flex flex-wrap items-center justify-between gap-1 border-b border-line py-1 pl-1">
          <span>{label} {count}개 ({size(bytes)})</span>
          <button className={`${smallButton} text-fg-soft!`} disabled={busy} onClick={() => void clean(key)}>{action}</button>
        </div>
      ))}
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
  scratch: { name: "작업실", kinds: [["미디어", (f) => !!fileKind(f)]] },
  assets: { name: "에셋", kinds: [
    ["이미지", (f) => !["video", "audio"].includes(fileKind(f) ?? "")], ["영상", (f) => fileKind(f) === "video"], ["오디오", (f) => fileKind(f) === "audio"],
  ] },
} satisfies Record<FileScope, { name: string; kinds: [string, (f: WorkspaceFileEntry) => boolean][] }>;

/** One folder of the Space: its size, a filter and its files. */
function FilePane({ isRemote, cleanup, compress, scope, files, summary, onReload, onOpenFolder, onClean, onAdd, onPreviewFile }: Optimize & {
  scope: FileScope;
  /** Null until loaded. */
  files: WorkspaceFileEntry[] | null;
  summary: SpaceStorageSummary | null;
  onReload: () => void;
  /** Copies the path instead when the files are on another machine. */
  onOpenFolder: () => void;
  isRemote?: boolean;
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
        {summary && (
          <button aria-expanded={cleaning} className={`pill-btn h-[22px]! text-[11.5px]! ${cleaning ? "bg-pressed text-fg!" : ""}`}
            onClick={() => setCleaning(!cleaning)}>{onClean ? "정리" : "압축"}</button>
        )}
        <span className="flex">
          <button className="icon-btn" title={isRemote ? "Space 경로 복사" : "Space 폴더 열기"} aria-label={isRemote ? "Space 경로 복사" : "Space 폴더 열기"} onClick={onOpenFolder}>
            {isRemote ? <Copy size={14} /> : <FolderOpen size={14} />}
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
        {cleaning && summary && (onClean
          ? <ScratchCleaner summary={summary} onDelete={onClean} cleanup={cleanup} />
          : <AssetCompressor summary={summary} compress={compress} />)}
        {files && !rows.length && <p className="px-1 py-1">{all.length ? "검색 결과 없음" : "파일이 없습니다"}</p>}
        {rows.slice(0, limit).map((f) => (
          <FileRow key={f.filePath} file={f} onPreviewFile={onPreviewFile} selected={selected === f.filePath} onSelect={select} onAdd={fileKind(f) ? onAdd : undefined} />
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

export function Files({ board, isRemote, promote, onPreviewFile, onOpenSkill }: { onPreviewFile?: PreviewFile; onOpenSkill?: (slug?: string) => void; board: SpaceBoard; isRemote?: boolean; promote: (paths: string[]) => void }) {
  const api = useHostApi();
  const { spaceDir } = board;
  const [files, setFiles] = useState<WorkspaceFileEntry[] | null>(null);
  const [summary, setSummary] = useState<SpaceStorageSummary | null>(null);
  const [refresh, setRefresh] = useState(0);
  const [error, setError] = useState("");
  const [tab, setTab] = useState(lastTab);
  const skills = useSpaceSkills(spaceDir);
  // Moving a card changes the board but no file.
  const assetKey = board.artifacts.map((a) => a.filePath).join();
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
  // Ignore layout changes when refreshing disk usage.
  useEffect(() => {
    let live = true;
    api.getSpaceStorageSummary(spaceDir).then(
      (s) => live && setSummary(s),
      (e) => live && setError(errorText(e)),
    );
    return () => {
      live = false;
    };
  }, [spaceDir, assetKey, refresh]);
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
        {tab === "skills" ? <Skills spaceDir={spaceDir} isRemote={isRemote} state={skills} onOpen={onOpenSkill} /> : (
          <FilePane
            key={tab}
            scope={tab}
            files={byScope[tab]}
            summary={summary}
            onReload={reload}
            isRemote={isRemote}
            onOpenFolder={() => void (isRemote ? copyText(spaceDir) : api.openSpaceFolder(spaceDir)).catch((e) => setError(errorText(e)))}
            cleanup={async options => {
              try {
                setSummary(await api.cleanupSpaceCaches(spaceDir, options));
                reload();
              } catch (e) {
                reload();
                setError(errorText(e));
              }
            }}
            compress={async request => {
              const result = await api.compressSpaceAssets(spaceDir, request);
              setSummary(result.summary);
              return result;
            }}
            onClean={tab === "scratch" ? clean : undefined}
            // Importing reads files of this device, never those of a remote host.
            onAdd={tab === "scratch" && !isRemote ? add : undefined}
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
  return <MediaThumb a={a} spaceDir={spaceDir} still lazy className={TILE} iconSize={15} />;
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
