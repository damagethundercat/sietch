import { useEffect, useState } from "react";
import { RefreshCw, Square } from "lucide-react";
import { api, errorText, mediaSrc } from "../api";
import type { SpaceBoard, WorkspaceFileEntry } from "../types";
import type { AgentSession } from "../agentSession";

function size(n: number) {
  return n < 1024 ? n + " B" : n < 1048576 ? (n / 1024).toFixed(1) + " KB" : (n / 1048576).toFixed(1) + " MB";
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

export function Runs({ session, focus }: { session: AgentSession; focus: (id: string) => void }) {
  const turns = session.sessions.flatMap((chat) => chat.turns.map((t, i) => ({ chat, t, prompt: chat.turns[i - 1] })));
  return (
    <div className="scroll-thin overflow-auto px-2 text-[12px] text-fg-muted tabular-nums">
      <h2 className="drawer-heading">실행 이력</h2>
      {session.sessions.map(chat => (
        <button key={chat.id} className="session-row w-full" onClick={() => focus(chat.id)}>
          {chat.title}
          <span className="text-[11px] text-fg-muted">{chat.provider === "antigravity" ? "AGY" : "Codex"}</span>
        </button>
      ))}
      {!turns.length && <p className="px-1">아직 실행한 작업이 없습니다</p>}
      {turns
        .map(({ chat, t, prompt }) => {
          if (t.role !== "assistant") return null;
          const running = t.status === "running";
          return (
            <div key={t.id} className="flex items-center rounded-[6px] px-1 hover:bg-hover">
              <button
                className="min-w-0 flex-1 py-2 text-left"
                onClick={() => focus(chat.id)}
              >
                <div className="mb-0.5 truncate text-[13px] text-fg-soft">
                  <span
                    className={
                      "mr-2 inline-block size-1.5 rounded-full " +
                      (running ? "pulse-dot bg-fg" : t.status === "error" ? "bg-danger" : "bg-fg-muted")
                    }
                  />
                  {prompt?.role === "user" ? prompt.text : "에이전트 작업"}
                </div>
                {chat.title} · {running ? "실행 중" : t.status === "error" ? "중단 또는 실패" : "완료"} · 명령{" "}
                {t.items.filter((x) => x.type === "command").length}개 · 결과 {t.items.filter((x) => x.type === "artifact").length}개
              </button>
              {running && (
                <button className="icon-btn" title="중단" onClick={() => void session.cancelFor(chat.id)}>
                  <Square size={12} fill="currentColor" />
                </button>
              )}
            </div>
          );
        })
        .reverse()}
    </div>
  );
}
