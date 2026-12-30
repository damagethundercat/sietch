import { Ban, Square } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { AgentSession, SubagentRun } from "../agentSession";
import { errorText } from "../api";
import type { SpaceBoard } from "../types";
import { AssistantItemView, hasTime, QUIET_FOCUS, RunItems, RunTime, SubagentStatus, type PreviewMediaFile } from "./AgentPanel";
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

export function SubagentViewerPanel({ runId, session, ...view }: Props) {
  const worker = findWorker(session, runId);
  if (!worker) return <div className="grid h-full place-items-center bg-sheet text-[13px] text-fg-muted">서브에이전트 기록을 찾을 수 없습니다</div>;
  return <WorkerTranscript key={runId} worker={worker} onStop={session.cancelSubagent} {...view} />;
}

const BADGE = "max-w-[160px] min-w-0 truncate rounded-[4px] bg-tint/[0.06] px-1.5 text-[11px] leading-[17px]";

function WorkerTranscript({ worker, onStop, ...view }: Omit<Props, "runId" | "session"> & {
  worker: SubagentRun; onStop: AgentSession["cancelSubagent"];
}) {
  const { items, status, error } = worker;
  const running = status === "running";
  const [stopping, setStopping] = useState(false);
  const [failure, setFailure] = useState("");
  const stop = () => {
    setStopping(true);
    setFailure("");
    onStop(worker.runId).catch((err) => setFailure(errorText(err))).finally(() => setStopping(false));
  };

  // Stick to bottom like the main chat, unless the user scrolled up.
  const scrollRef = useRef<HTMLDivElement>(null);
  const stickRef = useRef(true);
  const seenRef = useRef({ w: 0, h: 0, top: 0 });
  useEffect(() => {
    const el = scrollRef.current!;
    if (stickRef.current) el.scrollTop = el.scrollHeight;
  }, [items, status, failure]);
  useLayoutEffect(() => {
    const el = scrollRef.current!;
    const observer = new ResizeObserver(() => {
      if (stickRef.current) el.scrollTop = el.scrollHeight;
      seenRef.current = { w: el.clientWidth, h: el.clientHeight, top: el.scrollTop };
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  const onScroll = () => {
    const el = scrollRef.current!;
    const seen = seenRef.current;
    // Mid-resize the content has already reflowed: the observer above settles it.
    if (el.clientWidth !== seen.w || el.clientHeight !== seen.h) return;
    if (el.scrollHeight - el.scrollTop - el.clientHeight < 40) stickRef.current = true;
    // Only the user moves up. Growing content alone never lets go of the bottom.
    else if (el.scrollTop < seen.top) stickRef.current = false;
    seen.top = el.scrollTop;
  };

  return (
    <div className="flex h-full min-w-0 flex-col bg-sheet">
      <div className="flex shrink-0 items-center gap-2 border-b border-line px-4 py-2.5 text-[12px] text-fg-muted">
        <ProviderLogo provider={worker.provider} size={14} />
        <span className="min-w-16 truncate font-medium text-fg" title={worker.title}>{worker.title}</span>
        {worker.role && <span className={BADGE} title={worker.role}>{worker.role}</span>}
        {worker.model && <span className={BADGE} title={worker.model}>{worker.model}</span>}
        <span className="ml-auto flex shrink-0 items-center gap-2">
          {hasTime(worker) && <RunTime run={worker} className="justify-items-end text-[11px]" />}
          <SubagentStatus status={status} />
          {running && (
            <button
              className={`flex size-[20px] items-center justify-center rounded-[5px] hover:bg-hover hover:text-fg disabled:opacity-40 ${QUIET_FOCUS}`}
              title="서브에이전트 중단"
              aria-label={`${worker.title} 중단`}
              disabled={stopping}
              onClick={stop}
            >
              <Square size={9} fill="currentColor" />
            </button>
          )}
        </span>
      </div>
      <div ref={scrollRef} className="scroll-thin min-h-0 flex-1 overflow-y-auto px-[16px] py-[16px] [overflow-wrap:anywhere]" onScroll={onScroll}>
        <div className="mx-auto w-full max-w-[760px] space-y-[10px]">
          <RunItems items={items} status={status} {...view} />
          {status === "cancelled" && !items.some((i) => i.type === "cancelled") && (
            <div data-cancelled className="flex items-center gap-1.5 text-[12.5px] text-fg-muted"><Ban size={12} className="shrink-0" />작업이 중단되었습니다</div>
          )}
          {status === "done" && !items.length && <div className="text-[12.5px] text-fg-muted">응답이 없습니다</div>}
          {status === "error" && !items.some((i) => i.type === "error" && (!error || i.message === error)) && (
            <AssistantItemView item={{ type: "error", message: error || "작업에 실패했습니다" }} {...view} />
          )}
          {running && failure && <div role="alert" className="text-[12px] text-danger select-text">중단하지 못했습니다: {failure}</div>}
        </div>
      </div>
    </div>
  );
}
