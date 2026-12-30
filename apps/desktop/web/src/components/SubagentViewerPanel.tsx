import { useEffect, useState } from "react";
import type { AgentSession, SubagentRun } from "../agentSession";
import { errorText } from "../api";
import { classifyStep, liveStep, summarizeSteps } from "../lib/commandLabel";
import type { SpaceBoard } from "../types";
import { QuestionCard, SubagentStatus, type PreviewMediaFile } from "./AgentPanel";
import { MarkdownView } from "./MarkdownView";
import { MediaThumb } from "./MediaThumb";
import { ProviderLogo } from "./ProviderLogo";

interface Props {
  runId: string;
  session: AgentSession;
  board: SpaceBoard | null;
  onFocusArtifact: (id: string) => void;
  onPreviewFile?: (file: PreviewMediaFile) => void;
}

export function findWorker(session: AgentSession, runId: string) {
  for (const chat of session.sessions) {
    for (const turn of chat.turns) {
      if (turn.role !== "assistant") continue;
      const worker = turn.subagents?.find(w => w.runId === runId);
      if (worker) return worker;
    }
  }
}

function Duration({ worker }: { worker: SubagentRun }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (worker.status !== "running") return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [worker.status]);
  const end = worker.status === "running" ? now : Date.parse(worker.finishedAt ?? "");
  const seconds = Math.max(0, Math.floor((end - Date.parse(worker.startedAt)) / 1000));
  if (!Number.isFinite(seconds)) return null;
  return <span className="tabular-nums">{seconds >= 60 && `${Math.floor(seconds / 60)}분 `}{seconds % 60}초</span>;
}

export function SubagentViewerPanel({ runId, session, board, onFocusArtifact, onPreviewFile }: Props) {
  const worker = findWorker(session, runId);
  const [stopping, setStopping] = useState(false);
  const [failure, setFailure] = useState("");
  if (!worker) return <div className="grid h-full place-items-center text-[13px] text-fg-muted">서브에이전트 기록을 찾을 수 없습니다</div>;
  const running = worker.status === "running";
  const commands = worker.items.flatMap(i => i.type === "command" ? [{ command: i.command, failed: !!i.exitCode }] : []);
  const summary = summarizeSteps(commands, worker.items.filter(i => i.type === "thinking").length);
  const stop = async () => {
    setStopping(true);
    setFailure("");
    try { await session.cancelSubagent(runId); }
    catch (err) { setFailure(errorText(err)); }
    finally { setStopping(false); }
  };
  const badge = "max-w-full truncate rounded bg-tint/[0.06] px-1.5 py-0.5";
  return (
    <div className="flex h-full flex-col text-[13px] text-fg-soft">
      <div className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-3 text-[11px] text-fg-muted">
        <ProviderLogo provider={worker.provider} size={15} />
        <span className="min-w-16 flex-1 truncate text-[13px] font-medium text-fg" title={worker.title}>{worker.title}</span>
        {worker.role && <span className={badge}>{worker.role}</span>}
        {worker.model && <span className={badge}>{worker.model}</span>}
        <Duration worker={worker} />
        <SubagentStatus status={worker.status} />
        {running && <button className="pill-btn" disabled={stopping} onClick={stop}>{stopping ? "중단 중…" : "중단"}</button>}
      </div>
      <div className="scroll-thin min-h-0 flex-1 space-y-3 overflow-y-auto p-5 wrap-anywhere select-text">
        {summary && <div className="text-xs text-fg-muted">{summary}</div>}
        {worker.items.map((item, index) => {
          switch (item.type) {
            case "thinking":
            case "command": {
              const step = item.type === "command" ? classifyStep(item.command) : null;
              const label = item.type === "thinking" ? "생각 · " + item.text :
                item.running ? liveStep(item.command) : [step?.verb, step?.detail].filter(Boolean).join(" · ");
              return (
                <details key={index} className="text-xs text-fg-muted">
                  <summary className="cursor-pointer truncate outline-none hover:text-fg focus-visible:bg-hover">› {label}</summary>
                  <pre className="mt-2 rounded-lg bg-band p-3 whitespace-pre-wrap text-fg-soft">
                    {item.type === "thinking" ? item.text : [item.command, item.output, item.exitCode ? `종료 코드 ${item.exitCode}` : ""].filter(Boolean).join("\n")}
                  </pre>
                </details>
              );
            }
            case "text":
              return <MarkdownView key={index} text={item.text} board={board} onFocusArtifact={onFocusArtifact} />;
            case "artifact": {
              const a = item.artifact;
              return (
                <div key={index} className="flex items-center gap-2">
                  <button className="pill-btn min-w-0" onClick={() => onFocusArtifact(a.id)}>
                    <MediaThumb a={a} spaceDir={board?.spaceDir} still className="size-5 shrink-0 rounded" iconSize={12} />
                    <span className="truncate">{a.filename}</span>
                  </button>
                  {onPreviewFile && <button className="pill-btn shrink-0" onClick={() => onPreviewFile({
                    filePath: a.filePath, name: a.filename, mediaKind: a.mediaKind === "mask" ? "image" : a.mediaKind, durationSecs: a.durationSecs,
                  })}>미리보기</button>}
                </div>
              );
            }
            case "questions":
              return <QuestionCard key={index} item={item} />;
            case "error":
              return <div key={index} className="text-danger">{item.message}</div>;
          }
        })}
        {worker.status === "cancelled" && <p className="text-fg-muted">작업이 중단되었습니다</p>}
        {worker.status === "done" && !worker.items.length && <p className="text-fg-muted">응답이 없습니다</p>}
        {worker.status === "error" && !worker.items.some(i => i.type === "error" && (!worker.error || i.message === worker.error)) &&
          <p className="text-danger">{worker.error || "작업에 실패했습니다"}</p>}
        {failure && running && <p role="alert" className="text-danger">{failure}</p>}
      </div>
    </div>
  );
}
