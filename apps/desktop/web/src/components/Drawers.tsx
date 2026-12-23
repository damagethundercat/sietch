import { useEffect, useMemo, useState } from "react";
import { FolderOpen, Lock, RefreshCw, Square } from "lucide-react";
import { api, errorText, mediaSrc } from "../api";
import type { CanvasArtifact, PluginInfo, SpaceBoard, SpaceSkillEntry, WorkspaceFileEntry } from "../types";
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

function size(n: number) {
  return n < 1024 ? n + " B" : n < 1048576 ? (n / 1024).toFixed(1) + " KB" : (n / 1048576).toFixed(1) + " MB";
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

function Skills({ spaceDir }: { spaceDir: string }) {
  const [skills, setSkills] = useState<SpaceSkillEntry[] | null>(null);
  const [refresh, setRefresh] = useState(0);
  const [error, setError] = useState("");
  const reload = () => {
    setError("");
    setRefresh((x) => x + 1);
  };
  useEffect(() => {
    let live = true;
    api.listSpaceSkills(spaceDir).then(
      (list) => live && setSkills(list),
      (e) => live && setError(errorText(e)),
    );
    return () => {
      live = false;
    };
  }, [spaceDir, refresh]);
  async function openFolder() {
    let failure = "";
    try {
      await api.openSpaceSkillsFolder(spaceDir);
    } catch (e) {
      failure = errorText(e);
    }
    reload();
    setError(failure);
  }
  return (
    <section>
      <div className="drawer-heading">
        스킬
        <span className="ml-2 truncate text-[12px] text-fg-faint">.agents/skills/</span>
        <button className="icon-btn ml-auto" title="폴더 열기" aria-label="스킬 폴더 열기" onClick={() => void openFolder()}>
          <FolderOpen size={14} />
        </button>
        <button className="icon-btn" title="새로고침" aria-label="스킬 새로고침" onClick={reload}>
          <RefreshCw size={14} />
        </button>
      </div>
      {error && <p className="px-1 pb-2 text-danger [overflow-wrap:anywhere]">{error}</p>}
      {skills && !skills.length && (
        <p className="px-1 pb-3">
          등록된 Space 스킬 없음
          <span className="block text-fg-faint">.agents/skills/</span>
        </p>
      )}
      {!!skills?.length && (
        <div className="flex flex-wrap gap-1 px-1 pt-1.5 pb-3">
          {skills.map((skill) => (
            <span
              key={skill.path}
              title={skill.description ?? skill.path}
              className={`flex max-w-full items-center gap-1 rounded-full border-[0.5px] border-line px-2 py-0.5 ${skill.hasSkillMd ? "bg-base text-fg-soft" : "text-fg-muted"}`}
            >
              <span className="truncate">{skill.name}</span>
              {!skill.hasSkillMd && <span className="shrink-0 text-[11px] text-fg-faint">SKILL.md 없음</span>}
            </span>
          ))}
        </div>
      )}
    </section>
  );
}

export function Files({ board, promote }: { board: SpaceBoard; promote: (paths: string[]) => void }) {
  const [files, setFiles] = useState<WorkspaceFileEntry[]>([]);
  const [refresh, setRefresh] = useState(0);
  const [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    setError("");
    api.listWorkspaceFiles(board.spaceDir).then(
      (f) => live && setFiles(f),
      (e) => live && setError(errorText(e)),
    );
    return () => {
      live = false;
    };
  }, [board.spaceDir, board.seq, refresh]);
  return (
    <div className="scroll-thin overflow-auto px-2 text-[12px] text-fg-muted tabular-nums">
      <Skills spaceDir={board.spaceDir} />
      {error}
      {(["scratch", "assets"] as const).map((scope) => {
        const rows = files.filter((f) => f.scope === scope);
        return (
          <section key={scope}>
            <div className="drawer-heading">
              {scope === "scratch" ? "작업실" : "캔버스 에셋"}
              <span className="ml-2 text-[12px] text-fg-faint">{scope}/</span>
              {scope === "scratch" && (
                <button className="icon-btn ml-auto" title="새로고침" onClick={() => setRefresh((x) => x + 1)}>
                  <RefreshCw size={14} />
                </button>
              )}
            </div>
            {!rows.length && <p className="px-1 pb-3">파일이 없습니다</p>}
            {rows.map((f) => {
              const canAdd = f.isMedia && scope === "scratch";
              return (
                <button
                  disabled={!canAdd}
                  key={f.filePath}
                  title={f.relativePath}
                  onClick={() => promote([f.filePath])}
                  className="group flex w-full items-center gap-2 rounded-[6px] px-1 py-1.5 text-left enabled:hover:bg-hover"
                >
                  {f.isMedia &&
                    (f.mimeType.startsWith("video/") ? (
                      <video
                        muted
                        preload="metadata"
                        className="size-[36px] shrink-0 rounded-[6px] bg-sheet object-cover outline-[0.5px] -outline-offset-1 outline-line-2"
                        src={mediaSrc(f.filePath)}
                      />
                    ) : (
                      <img
                        loading="lazy"
                        alt=""
                        className="size-[36px] shrink-0 rounded-[6px] bg-sheet object-cover outline-[0.5px] -outline-offset-1 outline-line-2"
                        src={mediaSrc(f.filePath)}
                      />
                    ))}
                  <span className="flex-1 truncate text-fg-soft">{f.name}</span>
                  <span className={canAdd ? "w-[54px] text-right group-hover:hidden group-focus:hidden" : ""}>{size(f.sizeBytes)}</span>
                  {canAdd && <span className="hidden w-[54px] text-right text-fg group-hover:block group-focus:block">+ 캔버스</span>}
                </button>
              );
            })}
          </section>
        );
      })}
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
  const className = "size-[36px] shrink-0 rounded-[6px] bg-sheet object-cover outline-[0.5px] -outline-offset-1 outline-line-2";
  return a.mediaKind === "video"
    ? <video muted preload="metadata" className={className} src={src} />
    : <img loading="lazy" alt="" draggable={false} className={className} src={src} onError={onError} />;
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
