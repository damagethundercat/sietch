import { AssetChip, MarkdownView } from "./MarkdownView";
import { useEffect, useState } from "react";
import { FolderOpen, Lock, RefreshCw, Square } from "lucide-react";
import { api, onAgentEvent, errorText, mediaSrc } from "../api";
import type { RunLogEntry, SpaceBoard, SpaceSkillEntry, WorkspaceFileEntry } from "../types";
import type { AgentSession } from "../agentSession";
import { usageSummary } from "../lib/usage";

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

const statuses = { running: "실행 중", done: "완료", cancelled: "중단", error: "실패" };
const modes = { default: "기본", plan: "계획", "accept-edits": "편집 허용", auto: "자동", "full-access": "전체 권한" };

export function Runs({ session, focus, board, onFocusArtifact }: {
  session: AgentSession;
  focus: (id: string) => void;
  board: SpaceBoard;
  onFocusArtifact: (id: string) => void;
}) {
  const [logs, setLogs] = useState<RunLogEntry[]>([]);
  const [expanded, setExpanded] = useState("");
  const [error, setError] = useState("");
  const { spaceDir } = board;
  useEffect(() => {
    let version = 0;
    let active = true;
    async function refresh() {
      const request = ++version;
      try {
        const entries = await api.listRunLogs(spaceDir);
        if (!active || version !== request) return;
        setLogs(entries);
        setError("");
      } catch (err) {
        if (active && version === request) setError(errorText(err));
      }
    }
    const off = onAgentEvent(e => {
      if (active && (e.kind === "finished" || e.kind === "error")) void refresh();
    });
    void refresh();
    return () => { active = false; void off.then(stop => stop()); };
  }, [spaceDir]);

  type Row = {
    prompt: string; status: RunLogEntry["status"]; commands: number; results: number;
    chatId?: string; log?: RunLogEntry;
  };
  const recent: [string, Row][] = [];
  for (const chat of session.sessions) {
    chat.turns.forEach((t, i) => {
      if (t.role !== "assistant") return;
      const prompt = chat.turns[i - 1];
      recent.push([t.runId ?? t.id, {
        prompt: prompt?.role === "user" ? prompt.text : "에이전트 작업",
        status: t.status, commands: t.items.filter(x => x.type === "command").length,
        results: t.items.filter(x => x.type === "artifact").length, chatId: chat.id,
      }]);
    });
  }
  const rows = new Map<string, Row>();
  for (const log of logs) {
    rows.set(log.runId, {
      log, prompt: log.prompt, status: log.status, commands: log.commands.length, results: log.committedArtifactIds.length,
    });
  }
  const live = recent.reverse().filter(([id, row]) => row.status === "running" || !rows.has(id));
  for (const [id] of live) rows.delete(id);
  return (
    <div className="scroll-thin overflow-auto px-2 text-[12px] text-fg-muted tabular-nums">
      <h2 className="drawer-heading">실행 이력</h2>
      {session.sessions.map(chat => (
        <button key={chat.id} className="session-row w-full" onClick={() => focus(chat.id)}>
          {chat.title}
          <span className="text-[11px] text-fg-muted">{chat.provider === "antigravity" ? "AGY" : "Codex"}</span>
        </button>
      ))}
      {error && <p className="text-danger">{error}</p>}
      {!rows.size && !live.length && <p className="px-1">아직 실행한 작업이 없습니다</p>}
      {[...live, ...rows].map(([id, row]) => {
        const { log, chatId } = row;
        const open = expanded === id;
        return <div key={id}>
          <div className="flex items-center rounded-md hover:bg-hover">
            <button className="min-w-0 flex-1 px-1 py-2 text-left" aria-expanded={log ? open : undefined}
              onClick={() => chatId ? focus(chatId) : setExpanded(open ? "" : id)}>
              <div className="truncate text-[13px] text-fg">{row.prompt}</div>
              {statuses[row.status]} · 명령 {row.commands}개 · 결과 {row.results}개
            </button>
            {chatId && row.status === "running" &&
              <button className="icon-btn" title="중단" onClick={() => void session.cancelFor(chatId)}>
                <Square size={12} fill="currentColor" />
              </button>}
          </div>
          {open && log && <div className="space-y-2 rounded-lg border-[0.5px] border-line bg-sheet p-2 [overflow-wrap:anywhere]">
            <div className="rounded bg-base p-1 text-fg-soft">
              {[log.provider === "antigravity" ? "AGY" : "Codex", log.model, modes[log.accessMode ?? "default"]].filter(Boolean).join(" · ")}
            </div>
            <div>{new Date(log.startedAt).toLocaleString("ko-KR")}</div>
            <p className="whitespace-pre-wrap text-fg select-text">{log.prompt}</p>
            <div>명령 {row.commands}개 · 결과 {row.results}개</div>
            {log.usage && <div className="text-fg-soft" title={`총 ${log.usage.totalTokens.toLocaleString("ko-KR")} 토큰`}>{usageSummary(log.usage)}</div>}
            <div className="flex flex-wrap gap-1">{log.committedArtifactIds.map(id => {
              const a = board.artifacts.find(a => a.id === id);
              return a ? <AssetChip key={id} a={a} onFocusArtifact={onFocusArtifact} spaceDir={spaceDir} /> : <span key={id}>삭제된 결과</span>;
            })}</div>
            {log.error && <p className="text-danger">{log.error}</p>}
            {log.responseText && <details className="text-fg-soft">
              <summary className="mb-2 cursor-pointer">응답 보기</summary>
              <MarkdownView text={log.responseText} board={board} onFocusArtifact={onFocusArtifact} />
            </details>}
            <button
              className="btn w-full justify-center text-[12px]"
              disabled={!session.hydrated}
              title={session.hydrated ? undefined : "대화 기록을 불러오는 중…"}
              onClick={() => {
                const id = session.openFromLog(log, board, logs);
                if (id) focus(id);
              }}
            >
              {log.threadId ? "이어서 대화" : "채팅에서 열기"}
            </button>
          </div>}
        </div>;
      })}
    </div>
  );
}
