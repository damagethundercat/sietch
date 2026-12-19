import { ArrowUp, ChevronRight, Loader2, MessageSquarePlus, Play, Sparkles, Square, StickyNote, Terminal, TriangleAlert } from "lucide-react";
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
}

interface Chip {
  key: string;
  index: number;
  kind: TurnRef["kind"];
  artifact?: CanvasArtifact;
  note?: CanvasNote;
}

export function AgentPanel({ ref, session, settings, board, selection, onOpenSettings, onFocusArtifact }: Props) {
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

  return (
    <div className="flex h-full min-w-0 flex-col bg-basalt">
      {/* Header */}
      <div className="flex h-11 shrink-0 items-center gap-2 border-b border-hairline px-3.5">
        <Sparkles size={14} className="text-sand" />
        <span className="text-[13px] font-semibold text-ink">Creative Agent</span>
        {settings &&
          (codexOk ? (
            <span className="flex items-center gap-1.5 rounded-full border border-hairline px-2 py-0.5 text-[10.5px] text-dust" title={settings.codexVersion ?? undefined}>
              <span className="h-1.5 w-1.5 rounded-full bg-[#7fb77e] shadow-[0_0_6px_#7fb77e]" /> GPT (OAuth)
              {settings.codexVersion && <span className="font-mono text-mute">{settings.codexVersion.replace(/^codex-cli\s*/i, "")}</span>}
            </span>
          ) : (
            <button className="flex items-center gap-1.5 rounded-full border border-crimson/40 bg-crimson/10 px-2 py-0.5 text-[10.5px] text-[#f3a29d] hover:bg-crimson/20" onClick={onOpenSettings}>
              <TriangleAlert size={10} /> Codex CLI 미감지
            </button>
          ))}
        <button className="btn btn-ghost ml-auto px-2! py-1! text-[11.5px]!" onClick={session.reset} title="새 대화">
          <MessageSquarePlus size={13} /> 새 대화
        </button>
      </div>

      {/* Timeline */}
      <div
        ref={scrollRef}
        className="scroll-thin flex-1 space-y-4 overflow-y-auto px-3.5 py-4"
        onScroll={(e) => {
          const el = e.currentTarget;
          stickRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
        }}
      >
        {session.turns.length === 0 ? (
          <EmptyTimeline />
        ) : (
          session.turns.map((t) => <TurnView key={t.id} turn={t} board={board} onFocusArtifact={onFocusArtifact} />)
        )}
      </div>

      {/* Selection context strip */}
      <div className="shrink-0 border-t border-hairline px-3 pt-2.5">
        {chips.length ? (
          <div className="scroll-thin flex gap-1.5 overflow-x-auto pb-2">
            {chips.map((c) => (
              <button
                key={c.key}
                className="group flex shrink-0 items-center gap-1.5 rounded-[8px] border border-hairline-2 bg-obsidian py-1 pr-2 pl-1 transition-colors hover:border-sand/60"
                onClick={() => (c.index ? insertAtCursor(`@${c.index}`) : c.artifact ? onFocusArtifact(c.artifact.id) : undefined)}
                title={c.index ? `@${c.index} 입력` : "메모"}
              >
                {c.index > 0 && <span className="flex h-4 min-w-4 items-center justify-center rounded-full bg-sand px-1 text-[10px] font-bold text-[#17120b]">{c.index}</span>}
                {c.artifact && <Thumb a={c.artifact} size={26} />}
                {c.kind === "mask" && <span className="text-[9.5px] font-semibold tracking-wider text-[#f3a29d]">MASK</span>}
                {c.kind === "video" && <span className="text-[9.5px] font-semibold tracking-wider text-dust">VIDEO</span>}
                {c.note && (
                  <span className="flex max-w-[120px] items-center gap-1 text-[11px] text-[#e6d3b3]">
                    <StickyNote size={11} className="shrink-0 text-sand/80" />
                    <span className="truncate">{c.note.text.trim() || "메모"}</span>
                  </span>
                )}
              </button>
            ))}
          </div>
        ) : (
          <div className="pb-2 text-[11.5px] text-mute">캔버스에서 이미지·마스크·메모를 선택하면 자동으로 첨부됩니다</div>
        )}
      </div>

      {/* Composer */}
      <div className="shrink-0 px-3 pb-3">
        <div className="rounded-[12px] border border-hairline-2 bg-obsidian transition-colors focus-within:border-sand/60">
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
            className="scroll-thin block max-h-[220px] w-full resize-none bg-transparent px-3 pt-2.5 pb-1 text-[13px] leading-relaxed text-ink outline-none placeholder:text-mute"
          />
          <div className="flex items-center justify-between px-2 pb-2">
            <span className="pl-1 text-[10.5px] text-mute">
              {session.running ? (
                <span className="flex items-center gap-1.5 text-sand-2">
                  <span className="pulse-dot h-1.5 w-1.5 rounded-full bg-sand" /> 작업 중…
                </span>
              ) : (
                "Enter 전송 · Shift+Enter 줄바꿈"
              )}
            </span>
            {session.running ? (
              <button className="btn px-2.5! py-1! text-[12px]! hover:text-crimson!" onClick={() => void session.cancel()}>
                <Square size={11} fill="currentColor" /> 중단
              </button>
            ) : (
              <button
                className="flex h-7 w-7 items-center justify-center rounded-[8px] bg-sand text-[#17120b] transition-colors hover:bg-sand-2 disabled:bg-ash disabled:text-mute"
                disabled={!input.trim() || !board}
                onClick={send}
                title="전송 (Enter)"
              >
                <ArrowUp size={15} strokeWidth={2.4} />
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}

function EmptyTimeline() {
  return (
    <div className="flex h-full flex-col items-center justify-center px-6 text-center">
      <div className="mb-3 flex h-10 w-10 items-center justify-center rounded-full border border-sand/30 bg-sand/10">
        <Sparkles size={17} className="text-sand" />
      </div>
      <div className="mb-1.5 text-[13px] font-medium text-ink">무엇이든 지시하세요</div>
      <div className="text-[12px] leading-relaxed text-mute">
        캔버스에서 고른 이미지·마스크·메모가 그대로 첨부됩니다.
        <br />
        결과물은 계보 선과 함께 캔버스에 바로 놓여요.
      </div>
    </div>
  );
}

function Thumb({ a, size }: { a: CanvasArtifact; size: number }) {
  const src = mediaSrc(a.filePath);
  return (
    <span className={`relative block shrink-0 overflow-hidden rounded-[5px] ${a.mediaKind === "mask" ? "checker" : "bg-ash"}`} style={{ width: size, height: size }}>
      {a.mediaKind === "video" ? (
        <video src={src} muted playsInline preload="metadata" className="h-full w-full object-cover" />
      ) : (
        <img src={src} alt="" draggable={false} className={`h-full w-full object-cover ${a.mediaKind === "mask" ? "opacity-80" : ""}`} />
      )}
      {a.mediaKind === "mask" && <span className="absolute inset-0 bg-crimson/30 mix-blend-multiply" />}
    </span>
  );
}

function TurnView({ turn, board, onFocusArtifact }: { turn: Turn; board: SpaceBoard | null; onFocusArtifact: (id: string) => void }) {
  if (turn.role === "user") {
    return (
      <div className="flex flex-col items-end gap-1">
        {turn.refs.length > 0 && (
          <div className="flex flex-wrap justify-end gap-1">
            {turn.refs.map((r, i) => {
              const a = r.artifactId ? board?.artifacts.find((x) => x.id === r.artifactId) : undefined;
              return (
                <button
                  key={i}
                  className="flex items-center gap-1 rounded-[6px] border border-hairline bg-obsidian py-0.5 pr-1.5 pl-0.5 text-[10px] text-dust hover:border-sand/50"
                  onClick={() => r.artifactId && onFocusArtifact(r.artifactId)}
                >
                  {a ? <Thumb a={a} size={16} /> : r.kind === "note" ? <StickyNote size={10} className="ml-0.5 text-sand/80" /> : null}
                  {r.kind === "note" ? "메모" : `@${r.index}`}
                  {r.kind === "mask" && <span className="text-[#f3a29d]">MASK</span>}
                </button>
              );
            })}
          </div>
        )}
        <div className="max-w-[88%] rounded-[12px] rounded-br-[4px] bg-[#2a2219] px-3 py-2 text-[13px] leading-relaxed whitespace-pre-wrap text-[#f2e6d3] select-text">
          {turn.text}
        </div>
      </div>
    );
  }
  return (
    <div className="space-y-2">
      {turn.items.map((it, i) => (
        <AssistantItemView key={i} item={it} onFocusArtifact={onFocusArtifact} />
      ))}
      {turn.status === "running" && !turn.items.some((it) => it.type === "text" && it.streaming) && (
        <div className="flex items-center gap-2 text-[12px] text-mute">
          <Loader2 size={12} className="animate-spin text-sand" /> 생각 중…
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
        <div className="text-[13px] leading-relaxed whitespace-pre-wrap text-ink/90 select-text">
          {item.text}
          {item.streaming && <span className="pulse-dot ml-0.5 inline-block h-3.5 w-[2px] translate-y-0.5 bg-sand" />}
        </div>
      );
    case "thinking":
      return (
        <button className="block w-full text-left" onClick={() => setOpen((o) => !o)}>
          <div className="flex items-center gap-1 text-[11.5px] text-mute hover:text-dust">
            <ChevronRight size={12} className={`transition-transform ${open ? "rotate-90" : ""}`} /> 생각
          </div>
          {open && <div className="mt-1 border-l border-hairline-2 pl-3 text-[12px] leading-relaxed whitespace-pre-wrap text-mute select-text">{item.text}</div>}
        </button>
      );
    case "command": {
      const ok = item.exitCode === undefined || item.exitCode === 0;
      return (
        <div className="overflow-hidden rounded-[9px] border border-hairline bg-obsidian">
          <button className="flex w-full items-center gap-2 px-2.5 py-1.5 text-left" onClick={() => setOpen((o) => !o)}>
            <ChevronRight size={12} className={`shrink-0 text-mute transition-transform ${open ? "rotate-90" : ""}`} />
            <Terminal size={12} className="shrink-0 text-dust" />
            <span className="min-w-0 flex-1 truncate font-mono text-[11px] text-dust">{item.command}</span>
            {item.running ? (
              <Loader2 size={12} className="shrink-0 animate-spin text-sand" />
            ) : (
              <span className={`shrink-0 font-mono text-[10px] ${ok ? "text-[#7fb77e]" : "text-crimson"}`}>{item.exitCode === undefined ? "완료" : `exit ${item.exitCode}`}</span>
            )}
          </button>
          {open && (
            <div className="border-t border-hairline">
              <pre className="scroll-thin max-h-60 overflow-auto px-3 py-2 font-mono text-[10.5px] leading-relaxed whitespace-pre-wrap break-all text-dust select-text">
                <span className="text-sand-2">$ {item.command}</span>
                {"\n"}
                {item.output || (item.running ? "실행 중…" : "(출력 없음)")}
              </pre>
            </div>
          )}
        </div>
      );
    }
    case "artifact": {
      const a = item.artifact;
      return (
        <button
          className="group flex w-full items-center gap-2.5 rounded-[10px] border border-sand/25 bg-sand/[0.06] p-1.5 text-left transition-colors hover:border-sand/60 hover:bg-sand/10"
          onClick={() => onFocusArtifact(a.id)}
          title="캔버스에서 보기"
        >
          <span className="relative">
            <Thumb a={a} size={44} />
            {a.mediaKind === "video" && <Play size={12} className="absolute inset-0 m-auto text-white drop-shadow" fill="currentColor" />}
          </span>
          <span className="min-w-0 flex-1">
            <span className="block text-[11px] font-medium text-sand-2">캔버스에 추가됨</span>
            <span className="block truncate text-[12px] text-dust">{a.label || a.recipe?.prompt || a.filename}</span>
          </span>
          <ChevronRight size={14} className="mr-1 text-mute group-hover:text-sand" />
        </button>
      );
    }
    case "error":
      return (
        <div className="flex items-start gap-2 rounded-[9px] border border-crimson/30 bg-crimson/[0.08] px-2.5 py-2 text-[12px] text-[#f3a29d]">
          <TriangleAlert size={13} className="mt-0.5 shrink-0" /> <span className="select-text">{item.message}</span>
        </div>
      );
  }
}
