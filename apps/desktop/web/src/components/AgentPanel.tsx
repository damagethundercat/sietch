import { ArrowUp, ChevronRight, Loader2, Play, Plus, Square, StickyNote, TriangleAlert, X } from "lucide-react";
import { useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type Ref } from "react";
import { mediaSrc } from "../api";
import type { AgentSession, AssistantItem, Turn, TurnRef } from "../agentSession";
import type { AppSettings, CanvasArtifact, CanvasNote, SelectionSnapshot, SpaceBoard } from "../types";

export interface AgentPanelHandle {
  focus(insert?: string): void;
}

interface Props {
  ref?: Ref<AgentPanelHandle>;
  session: AgentSession;
  settings: AppSettings | null;
  board: SpaceBoard | null;
  selection: SelectionSnapshot;
  onOpenSettings: () => void;
  onFocusArtifact: (id: string) => void;
  onClose?: () => void;
}

interface Chip {
  key: string;
  index: number;
  kind: TurnRef["kind"];
  artifact?: CanvasArtifact;
  note?: CanvasNote;
}

export function AgentPanel({ ref, session, settings, board, selection, onOpenSettings, onFocusArtifact, onClose }: Props) {
  const [input, setInput] = useState("");
  const taRef = useRef<HTMLTextAreaElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const stickRef = useRef(true);

  const chips: Chip[] = useMemo(() => {
    if (!board) return [];
    const out: Chip[] = [];
    selection.artifactIds.forEach((id, i) => {
      const a = board.artifacts.find((x) => x.id === id);
      if (a) out.push({ key: id, index: i + 1, kind: a.mediaKind, artifact: a });
    });
    selection.noteIds.forEach((id) => {
      const n = board.notes.find((x) => x.id === id);
      if (n) out.push({ key: id, index: 0, kind: "note", note: n });
    });
    return out;
  }, [board, selection]);

  const insertAtCursor = (text: string) => {
    const ta = taRef.current;
    if (!ta) {
      setInput((v) => v + text);
      return;
    }
    const start = ta.selectionStart ?? input.length;
    const end = ta.selectionEnd ?? input.length;
    const before = input.slice(0, start);
    const pad = before && !/\s$/.test(before) ? " " : "";
    const next = `${before}${pad}${text} ${input.slice(end)}`;
    setInput(next);
    const caret = before.length + pad.length + text.length + 1;
    requestAnimationFrame(() => {
      ta.focus();
      ta.setSelectionRange(caret, caret);
    });
  };

  useImperativeHandle(ref, () => ({
    focus(insert?: string) {
      if (insert) insertAtCursor(insert);
      else requestAnimationFrame(() => taRef.current?.focus());
    },
  }));

  // Auto-grow composer.
  useLayoutEffect(() => {
    const ta = taRef.current;
    if (!ta) return;
    ta.style.height = "0px";
    ta.style.height = `${Math.min(ta.scrollHeight, 220)}px`;
  }, [input]);

  // Stick to bottom while streaming unless the user scrolled up.
  useEffect(() => {
    const el = scrollRef.current;
    if (el && stickRef.current) el.scrollTop = el.scrollHeight;
  }, [session.turns]);

  const send = () => {
    const text = input.trim();
    if (!text || !board || session.running) return;
    const refs: TurnRef[] = chips.map((c) => ({ index: c.index, kind: c.kind, artifactId: c.artifact?.id, noteId: c.note?.id }));
    setInput("");
    stickRef.current = true;
    void session.send(board.spaceDir, text, selection, refs);
  };

  const codexOk = !!settings?.codexAvailable;
  const canSend = !!input.trim() && !!board;

  return (
    <div className="flex h-full min-w-0 flex-col bg-sheet">
      {/* Dock header */}
      <div className="flex h-[38px] shrink-0 items-center gap-2 border-b border-line pr-2 pl-[14px]">
        <span className="text-[13px] font-medium text-fg">Agent</span>
        {settings && (
          <button
            className="flex items-center gap-1.5 rounded-[4px] px-1 text-[12px] text-fg-muted hover:text-fg"
            onClick={codexOk ? undefined : onOpenSettings}
            title={codexOk ? (settings.codexVersion ?? "Codex CLI 연결됨") : "Codex CLI를 찾지 못했습니다 — 설정 열기"}
          >
            <span className={`h-1.5 w-1.5 rounded-full ${codexOk ? "bg-success" : "bg-warning"}`} />
            {codexOk ? "OAuth GPT" : "Codex 미감지"}
          </button>
        )}
        <div className="ml-auto flex items-center gap-0.5">
          <button className="icon-btn" onClick={session.reset} title="새 대화">
            <Plus size={16} />
          </button>
          {onClose && (
            <button className="icon-btn" onClick={onClose} title="도크 닫기">
              <X size={16} />
            </button>
          )}
        </div>
      </div>

      {/* Transcript */}
      <div
        ref={scrollRef}
        className="scroll-thin min-h-0 flex-1 space-y-4 overflow-y-auto px-4 py-4"
        onScroll={(e) => {
          const el = e.currentTarget;
          stickRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
        }}
      >
        {session.turns.length === 0 ? (
          <div className="flex h-full items-center justify-center px-6 text-center text-[14px] text-fg-muted">캔버스에서 항목을 선택하고 지시하세요</div>
        ) : (
          session.turns.map((t) => <TurnView key={t.id} turn={t} board={board} onFocusArtifact={onFocusArtifact} />)
        )}
      </div>

      {/* Floating composer */}
      <div className="shrink-0 px-3 pb-3">
        <div className="composer">
          {chips.length > 0 && (
            <div className="scroll-thin flex gap-1.5 overflow-x-auto px-2.5 pt-2.5">
              {chips.map((c) => (
                <button
                  key={c.key}
                  className="flex h-7 shrink-0 items-center gap-1.5 rounded-[6px] bg-white/[0.06] pr-2 pl-1 text-[12px] text-fg-soft transition-colors hover:bg-white/[0.1]"
                  onClick={() => (c.index ? insertAtCursor(`@${c.index}`) : c.artifact ? onFocusArtifact(c.artifact.id) : undefined)}
                  title={c.index ? `@${c.index} 입력` : "메모"}
                >
                  {c.artifact && <Thumb a={c.artifact} size={20} />}
                  {c.index > 0 && <span className="font-medium tabular-nums">{c.index}</span>}
                  {c.kind === "mask" && <span className="text-fg-muted">MASK</span>}
                  {c.kind === "video" && <span className="text-fg-muted">영상</span>}
                  {c.note && (
                    <span className="flex max-w-[120px] items-center gap-1">
                      <StickyNote size={13} className="shrink-0 text-fg-muted" />
                      <span className="truncate">{c.note.text.trim() || "메모"}</span>
                    </span>
                  )}
                </button>
              ))}
            </div>
          )}
          <textarea
            ref={taRef}
            value={input}
            onChange={(e) => setInput(e.target.value)}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                send();
              }
            }}
            rows={1}
            placeholder={chips.length ? `선택한 ${chips.length}개로 무엇을 할까요? (@1, @2로 지칭)` : "무엇을 만들어 볼까요?"}
            className="scroll-thin block max-h-[220px] min-h-[44px] w-full resize-none bg-transparent px-[14px] pt-[10px] pb-1 text-[14px] leading-[22px] text-fg outline-none placeholder:text-fg-faint"
          />
          <div className="flex items-center justify-between pt-1 pr-2 pb-2 pl-3">
            <span className="text-[12px] text-fg-muted">
              {session.running ? (
                <span className="flex items-center gap-1.5">
                  <span className="pulse-dot h-1.5 w-1.5 rounded-full bg-fg-muted" /> 작업 중…
                </span>
              ) : chips.length ? (
                `${chips.length}개 첨부됨`
              ) : codexOk ? (
                "OAuth GPT"
              ) : (
                "Shift+Enter 줄바꿈"
              )}
            </span>
            {session.running ? (
              <button className="send-btn" onClick={() => void session.cancel()} title="중단">
                <Square size={12} fill="currentColor" />
              </button>
            ) : (
              <button className="send-btn" disabled={!canSend} onClick={send} title="전송 (Enter)">
                <ArrowUp size={16} />
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}

function Thumb({ a, size }: { a: CanvasArtifact; size: number }) {
  const src = mediaSrc(a.filePath);
  return (
    <span className={`relative block shrink-0 overflow-hidden rounded-[4px] ${a.mediaKind === "mask" ? "checker" : "bg-layer-1"}`} style={{ width: size, height: size }}>
      {a.mediaKind === "video" ? (
        <video src={src} muted playsInline preload="metadata" className="h-full w-full object-cover" />
      ) : (
        <img src={src} alt="" draggable={false} className={`h-full w-full object-cover ${a.mediaKind === "mask" ? "opacity-80" : ""}`} />
      )}
      {a.mediaKind === "mask" && <span className="absolute inset-0 bg-danger/25 mix-blend-multiply" />}
    </span>
  );
}

function TurnView({ turn, board, onFocusArtifact }: { turn: Turn; board: SpaceBoard | null; onFocusArtifact: (id: string) => void }) {
  if (turn.role === "user") {
    return (
      <div className="flex flex-col items-end gap-1">
        <div className="user-bubble whitespace-pre-wrap select-text">
          {turn.refs.length > 0 && (
            <span className="mr-1.5 inline-flex flex-wrap gap-1 align-[1px]">
              {turn.refs.map((r, i) => {
                const a = r.artifactId ? board?.artifacts.find((x) => x.id === r.artifactId) : undefined;
                return (
                  <button
                    key={i}
                    className="inline-flex h-[20px] items-center gap-1 rounded-[4px] bg-white/[0.08] pr-1.5 pl-0.5 text-[12px] leading-none text-fg-soft hover:bg-white/[0.14]"
                    onClick={() => r.artifactId && onFocusArtifact(r.artifactId)}
                  >
                    {a ? <Thumb a={a} size={16} /> : r.kind === "note" ? <StickyNote size={12} className="ml-0.5" /> : null}
                    {r.kind === "note" ? "메모" : `@${r.index}`}
                    {r.kind === "mask" && <span className="text-fg-muted">MASK</span>}
                  </button>
                );
              })}
            </span>
          )}
          {turn.text}
        </div>
      </div>
    );
  }
  return (
    <div className="space-y-2.5">
      {turn.items.map((it, i) => (
        <AssistantItemView key={i} item={it} onFocusArtifact={onFocusArtifact} />
      ))}
      {turn.status === "running" && !turn.items.some((it) => it.type === "text" && it.streaming) && (
        <div className="flex items-center gap-2 text-[13px] text-fg-muted">
          <Loader2 size={13} className="animate-spin" /> 생각 중…
        </div>
      )}
    </div>
  );
}

function AssistantItemView({ item, onFocusArtifact }: { item: AssistantItem; onFocusArtifact: (id: string) => void }) {
  const [open, setOpen] = useState(false);
  switch (item.type) {
    case "text":
      return (
        <div className="text-[14.5px] leading-[23px] whitespace-pre-wrap text-fg select-text">
          {item.text}
          {item.streaming && <span className="pulse-dot ml-0.5 inline-block h-[15px] w-[2px] translate-y-[3px] bg-fg-muted" />}
        </div>
      );
    case "thinking":
      return (
        <button className="block w-full text-left" onClick={() => setOpen((o) => !o)}>
          <div className="flex items-center gap-1 text-[13px] text-fg-muted hover:text-fg">
            <ChevronRight size={14} className={`transition-transform ${open ? "rotate-90" : ""}`} /> 생각
          </div>
          {open && <div className="mt-1 border-l border-line-2 pl-3 text-[13px] leading-[20px] whitespace-pre-wrap text-fg-muted select-text">{item.text}</div>}
        </button>
      );
    case "command": {
      const ok = item.exitCode === undefined || item.exitCode === 0;
      const dot = item.running ? "bg-fg-muted pulse-dot" : ok ? "bg-success" : "bg-danger";
      return (
        <div className="shell-output">
          <button className="flex h-8 w-full items-center gap-2 px-2.5 text-left hover:bg-white/[0.03]" onClick={() => setOpen((o) => !o)}>
            <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${dot}`} />
            <span className="min-w-0 flex-1 truncate font-mono text-[12px] text-fg-soft">{item.command}</span>
            {!item.running && !ok && <span className="shrink-0 font-mono text-[12px] text-danger">exit {item.exitCode}</span>}
            <ChevronRight size={14} className={`shrink-0 text-fg-muted transition-transform ${open ? "rotate-90" : ""}`} />
          </button>
          {open && (
            <pre className="scroll-thin max-h-60 overflow-auto border-t border-line px-3 py-2 font-mono text-[12px] leading-[18px] whitespace-pre-wrap break-all text-fg-muted select-text">
              {item.output || (item.running ? "실행 중…" : "(출력 없음)")}
            </pre>
          )}
        </div>
      );
    }
    case "artifact": {
      const a = item.artifact;
      return (
        <button
          className="group flex w-full items-center gap-2.5 rounded-[10px] border-[0.5px] border-line-2 bg-band p-1.5 text-left transition-colors hover:bg-base"
          onClick={() => onFocusArtifact(a.id)}
          title="캔버스에서 보기"
        >
          <span className="relative">
            <Thumb a={a} size={40} />
            {a.mediaKind === "video" && <Play size={12} className="absolute inset-0 m-auto text-white drop-shadow" fill="currentColor" />}
          </span>
          <span className="min-w-0 flex-1">
            <span className="block truncate text-[13px] text-fg">{a.label || a.recipe?.prompt || a.filename}</span>
            <span className="block text-[12px] text-fg-muted">캔버스에 추가됨</span>
          </span>
          <ChevronRight size={15} className="mr-1 text-fg-faint group-hover:text-fg-muted" />
        </button>
      );
    }
    case "error":
      return (
        <div className="flex items-start gap-2 rounded-[10px] border border-danger/25 bg-danger-bg/60 px-3 py-2 text-[13px] text-fg">
          <TriangleAlert size={15} className="mt-0.5 shrink-0 text-danger" /> <span className="select-text">{item.message}</span>
        </div>
      );
  }
}
