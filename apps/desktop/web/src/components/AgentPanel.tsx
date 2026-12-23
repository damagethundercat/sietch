import { MarkdownView } from "./MarkdownView";
import { AgentControls, agentOptions, Menu, providerKey } from "./AgentControls";
import { ArrowUp, ChevronRight, ImageUp, Loader2, Play, Plus, Square, StickyNote, TriangleAlert } from "lucide-react";
import { useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type Ref } from "react";
import { artifactCaption, useArtifactSrc } from "../lib/artifact";
import { commandLabel } from "../lib/commandLabel";
import { contextUsage } from "../lib/usage";
import { Ring } from "./Ring";
import type { AgentSession, AssistantItem, Turn, TurnRef } from "../agentSession";
import type { AgentProvider, AppSettings, CanvasArtifact, CanvasNote, SelectionSnapshot, SpaceBoard } from "../types";

export interface AgentPanelHandle {
  focus(insert?: string): void;
}

interface Props {
  panelButtons?: import("react").ReactNode;
  ref?: Ref<AgentPanelHandle>;
  session: AgentSession;
  sessionId?: string;
  settings: AppSettings | null;
  board: SpaceBoard | null;
  selection: SelectionSnapshot;
  onOpenSettings: () => void;
  onFocusArtifact: (id: string) => void;
  /** Opens the file picker. Imported files land on the canvas and are attached. */
  onAttach: () => void;
  onSelect: (selection: SelectionSnapshot) => void;
  update: (u: import("../types").SettingsUpdate) => void;
}

const missingCli: Record<AgentProvider, string> = {
  codex: "Codex를 찾지 못했습니다",
  antigravity: "Antigravity (agy)를 찾지 못했습니다",
  claude: "Claude Code (claude)를 찾지 못했습니다",
};

/** Below this composer width the toolbar collapses into one button. */
const COMPACT_W = 430;

/** Unsent messages by Space and session. They outlive the tile, which remounts when it switches sessions. */
const savedDrafts = new Map<string, string>();

interface Chip {
  key: string;
  index: number;
  kind: TurnRef["kind"];
  artifact?: CanvasArtifact;
  note?: CanvasNote;
}

export function AgentPanel({ panelButtons, ref, session, sessionId, settings, board, selection, onOpenSettings, onFocusArtifact, onAttach, onSelect, update }: Props) {
  const id = sessionId ?? session.id;
  // sessions.json still loading: block every mutation so nothing can be saved over it.
  const loading = !session.hydrated;
  const { turns = [], running = false, provider = "codex", usage } = session.get(id) ?? {};
  const draftKey = JSON.stringify([board?.spaceDir, id]);
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const input = drafts[draftKey] ?? savedDrafts.get(draftKey) ?? "";
  const setInput = (text: string) => {
    savedDrafts.set(draftKey, text);
    setDrafts(prev => ({ ...prev, [draftKey]: text }));
  };
  useEffect(() => { stickRef.current = true; }, [id]);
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
      setInput(input + text);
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
    const resize = () => {
      ta.style.height = "0px";
      ta.style.height = `${Math.min(ta.scrollHeight, 220)}px`;
    };
    resize();
    let width = ta.offsetWidth;
    const observer = new ResizeObserver(() => {
      if (width === ta.offsetWidth) return;
      width = ta.offsetWidth;
      resize();
    });
    observer.observe(ta);
    return () => observer.disconnect();
  }, [input, chips.length]);

  // Stick to bottom while streaming unless the user scrolled up.
  useEffect(() => {
    const el = scrollRef.current;
    if (el && stickRef.current) el.scrollTop = el.scrollHeight;
  }, [turns]);

  // A narrower tile wraps text taller. Keep the latest reply, or the line being read, in place.
  const seenRef = useRef({ w: 0, h: 0, top: 0 });
  const readingRef = useRef<{ el: Element; ratio: number } | null>(null);
  useLayoutEffect(() => {
    const el = scrollRef.current!;
    const observer = new ResizeObserver(() => {
      const reading = readingRef.current;
      if (stickRef.current) el.scrollTop = el.scrollHeight;
      else if (reading?.el.isConnected && el.clientWidth !== seenRef.current.w) {
        const r = reading.el.getBoundingClientRect();
        el.scrollTop += r.top + r.height * reading.ratio - el.getBoundingClientRect().top;
      }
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
    readingRef.current = stickRef.current ? null : readingAnchor(el);
  };

  const send = () => {
    const text = input.trim();
    if (!text || !board || board.localOnly || running || loading) return;
    const refs: TurnRef[] = chips.map((c) => ({ index: c.index, kind: c.kind, artifactId: c.artifact?.id, noteId: c.note?.id }));
    setInput("");
    stickRef.current = true;
    void session.sendFor(id, text, selection, refs, settings ? agentOptions(settings, provider) : { provider });
  };

  const available = settings?.[`${providerKey(provider)}Available`];

  const context = contextUsage(usage, provider, settings ? agentOptions(settings, provider).model : undefined);
  const composerRef = useRef<HTMLDivElement>(null);
  const [compact, setCompact] = useState(true);
  useLayoutEffect(() => {
    const el = composerRef.current!;
    const measure = () => setCompact(el.offsetWidth < COMPACT_W);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  const canSend = !!input.trim() && !!board && !board.localOnly && !loading;

  return (
    <div className="agent-panel flex h-full min-w-0 flex-col bg-sheet">
      {!available && (
        <div className="flex items-center gap-2 border-b border-line px-3 py-1 text-[12px] text-fg-muted">
          <TriangleAlert size={14} /> {missingCli[provider]}
          <button className="btn btn-ghost ml-auto" onClick={onOpenSettings}>
            설정 열기
          </button>
        </div>
      )}
      {/* Transcript */}
      <div
        ref={scrollRef}
        className="scroll-thin min-h-0 flex-1 overflow-y-auto px-[16px] py-[16px] [overflow-wrap:anywhere]"
        onScroll={onScroll}
      >
        <div className="mx-auto flex min-h-full w-full max-w-[760px] flex-col gap-[16px]">
          {loading && turns.length === 0 ? (
            <div role="status" className="flex flex-1 items-center justify-center gap-2 px-4 text-[13px] text-fg-muted">
              <Loader2 size={14} className="animate-spin" /> 대화 기록을 불러오는 중…
            </div>
          ) : turns.length === 0 ? (
            <div className="flex flex-1 items-center justify-center px-4 text-center text-balance break-keep text-[14px] text-fg-muted">
              캔버스에서 항목을 선택하고 지시하세요
            </div>
          ) : (
            turns.map((t) => <TurnView key={t.id} turn={t} board={board} onFocusArtifact={onFocusArtifact} />)
          )}
        </div>
      </div>
      {/* Floating composer */}
      <div className="shrink-0 px-[12px] pb-[12px]">
        <div ref={composerRef} className="composer mx-auto w-full max-w-[760px] p-[10px]">
          {chips.length > 0 && (
            <div className="scroll-thin flex gap-1.5 overflow-x-auto px-2 pb-1">
              {chips.map((c) => (
                <button
                  key={c.key}
                  className="flex h-[24px] shrink-0 items-center gap-1.5 rounded-[6px] bg-tint/[0.06] pr-2 pl-1 text-[12px] text-fg-soft transition-colors hover:bg-tint/[0.1]"
                  onClick={() => (c.index ? insertAtCursor(`@${c.index}`) : c.artifact ? onFocusArtifact(c.artifact.id) : undefined)}
                  title={c.index ? `@${c.index} 입력` : "메모"}
                >
                  {c.artifact && <Thumb a={c.artifact} size={20} spaceDir={board?.spaceDir} />}
                  {c.index > 0 && <span className="font-medium tabular-nums">{c.index}</span>}
                  {c.kind === "mask" && <span className="text-fg-muted">마스크</span>}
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
          {board?.localOnly && (
            <p className="px-3 py-2 text-xs leading-relaxed text-fg-soft" role="status">
              로컬 전용 모드 — 외부 프론티어 모델 전송이 차단되었습니다. 캔버스에서 로컬 엔진과 프로파일로 직접 생성하세요.
              {panelButtons}
            </p>
          )}
          <textarea
            disabled={!!board?.localOnly}
            ref={taRef}
            aria-label="에이전트 메시지"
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
            placeholder={loading ? "대화 기록을 불러오는 중…" : chips.length ? `선택 ${chips.length}개 · 무엇을 할까요? (@1, @2)` : "무엇을 만들어 볼까요?"}
            className="scroll-thin block max-h-[220px] min-h-[44px] w-full resize-none bg-transparent px-[8px] pt-[4px] pb-[6px] text-[14px] leading-[22px] text-fg outline-none placeholder:text-fg-faint"
          />
          <div className="composer-footer flex min-w-0 items-center gap-[2px] pt-[6px]">
            <AttachMenu board={board} selection={selection} onAttach={onAttach} onSelect={onSelect} />
            {settings && <AgentControls compact={compact} settings={settings} update={update} provider={provider} locked={loading || running}
              onProviderChange={(p) => void session.setProvider(id, p)} />}
            <div className="ml-auto flex shrink-0 items-center gap-2 pl-1">
              <span role="meter" aria-label={context.label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(context.value * 100)}
                title={context.label} className="context-ring">
                <Ring value={context.value} size={18} />
              </span>
              {running ? (
                <button className="send-btn" onClick={() => void session.cancelFor(id)} title="중단">
                  <Square size={12} fill="currentColor" />
                </button>
              ) : (
                <button className="send-btn" disabled={!canSend} onClick={send} title={loading ? "대화 기록을 불러오는 중…" : "전송 (Enter)"}>
                  <ArrowUp size={16} />
                </button>
              )}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

/** The innermost element crossing the top edge of the transcript, and how far down it the edge is. */
function readingAnchor(scroller: Element): { el: Element; ratio: number } | null {
  const top = scroller.getBoundingClientRect().top;
  let found: { el: Element; ratio: number } | null = null;
  for (let el: Element | undefined = scroller; el; ) {
    el = [...el.children].find((child) => child.getBoundingClientRect().bottom > top + 1);
    if (!el) break;
    const r = el.getBoundingClientRect();
    found = { el, ratio: r.height ? (top - r.top) / r.height : 0 };
    if (r.top >= top) break;
  }
  return found;
}

/** `+` menu: attach a local file, or pick recent canvas items without leaving the composer. */
function AttachMenu({ board, selection, onAttach, onSelect }: Pick<Props, "board" | "selection" | "onAttach" | "onSelect">) {
  // Thumbnails load only while the menu is open.
  const [open, setOpen] = useState(false);
  const recent = open && board ? board.artifacts.slice(-12).reverse() : [];
  return (
    <Menu title="첨부" trigger={<Plus size={17} />} chevron={false} className="icon-btn rounded-full!" onOpen={() => setOpen(true)} onClose={() => setOpen(false)}>
      <button className="menu-item" disabled={!board} onClick={onAttach}>
        <ImageUp size={14} />이미지·영상 첨부
      </button>
      {recent.length > 0 && (
        <div role="group" aria-label="캔버스에서 선택" onClick={(e) => e.stopPropagation()}>
          <div className="menu-sep" />
          <div className="px-2.5 pt-1 pb-1.5 text-[11.5px] text-fg-muted">캔버스에서 선택</div>
          <div className="grid grid-cols-4 gap-1.5 px-2 pb-2">
            {recent.map((a) => {
              const at = selection.artifactIds.indexOf(a.id);
              return (
                <button key={a.id} title={artifactCaption(a)} aria-label={artifactCaption(a)} aria-pressed={at >= 0} className="attach-thumb"
                  onClick={() => onSelect({ ...selection, artifactIds: at >= 0 ? selection.artifactIds.filter((x) => x !== a.id) : [...selection.artifactIds, a.id] })}>
                  <Thumb a={a} size={50} spaceDir={board?.spaceDir} />
                  {at >= 0 && <span className="absolute top-0.5 right-0.5 rounded-[4px] bg-scrim px-1 text-[11px] text-white tabular-nums">{at + 1}</span>}
                </button>
              );
            })}
          </div>
        </div>
      )}
    </Menu>
  );
}

function Thumb({ a, size, spaceDir }: { a: CanvasArtifact; size: number; spaceDir?: string }) {
  const { src, onError } = useArtifactSrc(a, false, spaceDir);
  return (
    <span
      className={`relative block shrink-0 overflow-hidden rounded-[4px] ${a.mediaKind === "mask" ? "checker" : "bg-layer-1"}`}
      style={{ width: size, height: size }}
    >
      {a.mediaKind === "video" ? (
        <video src={src} muted playsInline preload="metadata" className="h-full w-full object-cover" />
      ) : (
        <img
          src={src}
          onError={onError}
          alt=""
          draggable={false}
          className={`h-full w-full object-cover ${a.mediaKind === "mask" ? "opacity-80" : ""}`}
        />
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
                    className="inline-flex h-[20px] items-center gap-1 rounded-[4px] bg-tint/[0.08] pr-1.5 pl-0.5 text-[12px] leading-none text-fg-soft hover:bg-tint/[0.14]"
                    onClick={() => r.artifactId && onFocusArtifact(r.artifactId)}
                  >
                    {a ? <Thumb a={a} size={16} spaceDir={board?.spaceDir} /> : r.kind === "note" ? <StickyNote size={12} className="ml-0.5" /> : null}
                    {r.kind === "note" ? "메모" : `@${r.index}`}
                    {r.kind === "mask" && <span className="text-fg-muted">마스크</span>}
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
    <div className="space-y-[10px]">
      {groupSteps(turn.items).map((item, i) => Array.isArray(item)
        ? <Steps key={i + turn.status} items={item} running={turn.status === "running"} board={board} onFocusArtifact={onFocusArtifact} />
        : <AssistantItemView key={i} item={item} board={board} onFocusArtifact={onFocusArtifact} />)}
      {turn.status === "running" && !turn.items.length && (
        <div className="flex items-center gap-2 text-[13px] text-fg-muted">
          <Loader2 size={13} className="animate-spin" /> 생각 중…
        </div>
      )}
    </div>
  );
}

type ItemProps = Pick<Props, "board" | "onFocusArtifact">;
type Step = Extract<AssistantItem, { type: "thinking" | "command" }>;

function groupSteps(items: AssistantItem[]) {
  const groups: (AssistantItem | Step[])[] = [];
  for (const item of items) {
    const last = groups.at(-1);
    if (item.type !== "command" && item.type !== "thinking") groups.push(item);
    else if (Array.isArray(last)) last.push(item);
    else groups.push([item]);
  }
  return groups;
}

function Steps({ items, running, ...props }: ItemProps & { items: Step[]; running: boolean }) {
  const [open, setOpen] = useState(false);
  const commands = items.filter(i => i.type === "command").length;
  const last = items[items.length - 1];
  return <div className="space-y-2">
    <button className="flex w-full items-center gap-1.5 rounded-md bg-band p-2 text-xs text-fg-muted hover:text-fg"
      aria-expanded={open} onClick={() => setOpen(!open)}>
      <ChevronRight size={14} className={open ? "rotate-90" : ""} />
      {running ? <>
        <Loader2 size={12} className="shrink-0 animate-spin" />
        <span className="shrink-0">작업 중 · {items.length}단계</span>
        <span className="truncate">{last.type === "thinking" ? last.text : commandLabel(last.command)}</span>
      </> : <>작업 과정 · 명령 {commands}개 · 생각 {items.length - commands}개</>}
    </button>
    {open && items.map((item, i) => <AssistantItemView key={i} item={item} {...props} />)}
  </div>;
}

function AssistantItemView({ item, board, onFocusArtifact }: ItemProps & { item: AssistantItem }) {
  const [open, setOpen] = useState(false);
  switch (item.type) {
    case "text":
      return (
        <div className="max-w-[72ch] text-[14px] leading-[23px] text-fg select-text">
          <MarkdownView text={item.text} board={board} onFocusArtifact={onFocusArtifact} />
          {item.streaming && <span className="pulse-dot ml-0.5 inline-block h-[15px] w-[2px] translate-y-[3px] bg-fg-muted" />}
        </div>
      );
    case "thinking":
      return (
        <button className="block w-full text-left" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
          <div className="flex items-center gap-1 text-[13px] text-fg-muted hover:text-fg">
            <ChevronRight size={14} className={`transition-transform ${open ? "rotate-90" : ""}`} /> 생각
          </div>
          {open && (
            <div className="mt-1 border-l border-line-2 pl-3 text-[13px] leading-[20px] whitespace-pre-wrap text-fg-muted select-text">
              {item.text}
            </div>
          )}
        </button>
      );
    case "command": {
      const ok = item.exitCode === undefined || item.exitCode === 0;
      const dot = item.running ? "bg-fg-muted pulse-dot" : ok ? "bg-fg" : "bg-danger";
      return (
        <div className="shell-output">
          <button
            className="flex min-h-[32px] w-full items-center gap-2 px-2.5 py-1.5 text-left hover:bg-tint/[0.03]"
            aria-expanded={open}
            onClick={() => setOpen((o) => !o)}
          >
            <span className={`h-1.5 w-1.5 shrink-0 rounded-full ${dot}`} />
            <span className={`min-w-0 flex-1 font-mono text-[12px] text-fg-soft ${open ? "whitespace-pre-wrap break-all" : "truncate"}`}>{item.command}</span>
            {!item.running && !ok && <span className="shrink-0 font-mono text-[12px] text-danger">종료 코드 {item.exitCode}</span>}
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
          className="group flex w-full items-center gap-2.5 rounded-[10px] border-[0.5px] border-line-2 bg-band p-2 text-left transition-colors hover:bg-base"
          onClick={() => onFocusArtifact(a.id)}
          title="캔버스에서 보기"
        >
          <span className="relative">
            <Thumb a={a} size={40} spaceDir={board?.spaceDir} />
            {a.mediaKind === "video" && (
              <Play size={12} className="absolute inset-0 m-auto text-white drop-shadow" fill="currentColor" />
            )}
          </span>
          <span className="min-w-0 flex-1">
            <span className="block truncate text-[13px] text-fg">{artifactCaption(a)}</span>
            <span className="block text-[12px] text-fg-muted">{a.recipe?.stage === "draft" ? <span className="stage-pill">시안</span> : "캔버스에 추가됨"}
              {a.recipe?.method && " · " + a.recipe.method}</span>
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
