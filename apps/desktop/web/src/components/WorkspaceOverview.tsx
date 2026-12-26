import { useEffect, useRef, useState } from "react";
import { Pencil, Plus, Puzzle, Terminal, Trash2 } from "lucide-react";
import { isAgentId, type AgentSession } from "../agentSession";
import { useArtifactSrc } from "../lib/artifact";
import { boundsOf } from "../lib/layout";
import type { CanvasArtifact, SpaceBoard, SpaceWorkspaceItem } from "../types";
import { computeLayout, full, isTerminalId, pixels, type Box } from "../lib/tileTree";
import { TILE_HEADER_H, zoomOf, type Dock } from "./WorkspaceDock";

type Title = (tile: { id: string; panelId?: string }) => string;

const HEADER_H = 52;
const PAD = 16;
const GAP = 16;
const NAME_H = 34;
/** Space between a card's edge and its preview. */
const INSET = 6;
const ASPECT = 16 / 10;
const MAX_PREVIEW_W = 560;

/** A workspace card. `x`, `y` and `k` place the scaled stage inside its preview. */
export interface Slot {
  card: Box;
  preview: Box;
  x: number;
  y: number;
  k: number;
}

/** The dock scales live tiles into these cards, so the grid always fits the stage without scrolling. */
export function overviewSlots(count: number, stageW: number, stageH: number): Slot[] {
  const w = Math.max(1, stageW),
    h = Math.max(1, stageH);
  const chromeW = INSET * 2,
    chromeH = INSET + NAME_H;
  const fit = (c: number) => {
    const rows = Math.ceil(count / c);
    const byWidth = (w - PAD * 2 - GAP * (c - 1)) / c - chromeW;
    const byHeight = ((h - HEADER_H - PAD - GAP * (rows - 1)) / rows - chromeH) * ASPECT;
    return Math.min(byWidth, byHeight, MAX_PREVIEW_W);
  };
  const options = Array.from({ length: count }, (_, i) => i + 1);
  const best = Math.max(0, ...options.map(fit));
  // Workspaces slide sideways, so a wider grid wins unless it costs real preview size.
  const cols = Math.max(1, ...options.filter((c) => fit(c) >= best * 0.92));
  const width = Math.max(best && fit(cols), 40);
  const height = width / ASPECT;
  const cardW = width + chromeW,
    cardH = height + chromeH;
  const rows = Math.ceil(count / cols);
  const left = (w - cols * cardW - (cols - 1) * GAP) / 2;
  const top = HEADER_H + Math.max(0, (h - HEADER_H - PAD - rows * cardH - (rows - 1) * GAP) / 2);
  const k = Math.min(width / w, height / h);
  return Array.from({ length: count }, (_, i) => {
    const card = { x: left + (i % cols) * (cardW + GAP), y: top + Math.floor(i / cols) * (cardH + GAP), w: cardW, h: cardH };
    const preview = { x: card.x + INSET, y: card.y + INSET, w: width, h: height };
    return { card, preview, k, x: preview.x + (width - w * k) / 2, y: preview.y + (height - h * k) / 2 };
  });
}

interface Props {
  dock: Dock;
  session: AgentSession;
  board: SpaceBoard;
  slots: Slot[];
  title: Title;
  /** True when the dock shows the real tile inside this workspace's card. */
  live: (id: string, workspace: SpaceWorkspaceItem) => boolean;
}

export function WorkspaceOverview({ dock, session, board, slots, title, live }: Props) {
  const root = useRef<HTMLDivElement>(null);
  const close = useRef(() => {});
  close.current = () => dock.toggleOverview(false);
  const open = dock.overview;
  useEffect(() => {
    if (!open) return;
    root.current?.focus({ preventScroll: true });
    function keydown(e: KeyboardEvent) {
      // A rename field or an open menu takes the first Escape for itself.
      if (e.key !== "Escape" || e.target instanceof HTMLInputElement || document.querySelector(":popover-open, dialog[open]")) return;
      e.preventDefault();
      e.stopPropagation();
      close.current();
    }
    window.addEventListener("keydown", keydown, true);
    return () => window.removeEventListener("keydown", keydown, true);
  }, [open]);

  return (
    <div
      ref={root}
      tabIndex={-1}
      role="dialog"
      aria-label="오버뷰"
      inert={!open}
      data-open={open}
      className="overview absolute inset-0 z-30 overflow-hidden rounded-[12px] bg-band/95 outline-none!"
      onClick={(e) => {
        if (!(e.target as Element).closest("[data-keep-open]")) close.current();
      }}
    >
      <header className="flex items-center gap-1.5 px-4" style={{ height: HEADER_H }}>
        <h2 className="mr-auto text-[13px] font-medium text-fg">오버뷰</h2>
        <button data-keep-open className="btn" onClick={dock.createWorkspace}>
          <Plus size={13} /> 새 워크스페이스
        </button>
      </header>
      {dock.workspaces.map((w, i) => slots[i] && (
        <Card key={w.id} dock={dock} workspace={w} index={i} slot={slots[i]}>
          <Preview {...{ dock, session, board, title }} workspace={w} slot={slots[i]} live={live} />
        </Card>
      ))}
    </div>
  );
}

function Card({ dock, workspace, index, slot, children }: {
  dock: Dock; workspace: SpaceWorkspaceItem; index: number; slot: Slot; children: React.ReactNode;
}) {
  const [renaming, setRenaming] = useState(false);
  const active = workspace === dock.workspace;
  const { name } = workspace;
  const { card, preview } = slot;
  return (
    <section
      data-keep-open
      aria-label={name}
      className={`group absolute rounded-[12px] ${active ? "bg-tint/[0.06]" : "hover:bg-tint/[0.04]"}`}
      style={{ left: card.x, top: card.y, width: card.w, height: card.h }}
    >
      <button
        className={`absolute block overflow-hidden rounded-[8px] bg-deep/60 outline-[0.5px] ${active ? "outline-accent" : "outline-line-2 group-hover:outline-line-3"}`}
        style={{ left: INSET, top: INSET, width: preview.w, height: preview.h }}
        aria-label={name + " 열기"}
        aria-current={active || undefined}
        onClick={() => dock.activate(workspace.id)}
      >
        {children}
      </button>
      <div className="absolute inset-x-0 bottom-0 flex items-center gap-1 pr-1.5 pl-3 text-[12px]" style={{ height: NAME_H }}>
        {renaming ? (
          <NameInput
            initial={name}
            done={(value) => {
              setRenaming(false);
              dock.renameWorkspace(workspace.id, value);
            }}
          />
        ) : (
          <>
            <span className="min-w-0 truncate font-medium text-fg-soft" title={`${name}\n더블클릭해서 이름 변경`} onDoubleClick={() => setRenaming(true)}>
              {name}
            </span>
            {index < 9 && <span className="ml-1 shrink-0 text-[11px] text-fg-faint tabular-nums">Alt+{index + 1}</span>}
            <span className="ml-auto flex shrink-0 opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100">
              <button className="icon-btn size-[24px]!" title="이름 변경" onClick={() => setRenaming(true)}>
                <Pencil size={12} />
              </button>
              {dock.workspaces.length > 1 && (
                <button className="icon-btn size-[24px]!" title="삭제" onClick={() => dock.deleteWorkspace(workspace.id)}>
                  <Trash2 size={12} />
                </button>
              )}
            </span>
          </>
        )}
      </div>
    </section>
  );
}

/** Stand-ins for tiles that live in another card or are not running, drawn at stage size and scaled down. */
function Preview({ dock, session, board, workspace, slot, title, live }: Omit<Props, "slots"> & { workspace: SpaceWorkspaceItem; slot: Slot }) {
  const { w, h } = dock.stageSize;
  const zoom = zoomOf(workspace);
  const { panes } = computeLayout(workspace.tree, w, h);
  if (!panes.length) return <span className="absolute inset-0 grid place-items-center text-[11px] text-fg-faint">빈 워크스페이스</span>;
  return (
    <span
      aria-hidden
      className="pointer-events-none absolute block origin-top-left"
      style={{ width: w, height: h, left: slot.x - slot.preview.x, top: slot.y - slot.preview.y, transform: `scale(${slot.k})` }}
    >
      {panes.map((pane) => {
        if ((zoom && zoom !== pane.id) || live(pane.id, workspace)) return null;
        const box = pixels(zoom ? full : pane.rect, w, h);
        const body = { x: 0, y: TILE_HEADER_H, w: box.w, h: box.h - TILE_HEADER_H };
        return (
          <span
            key={pane.id}
            data-mini={pane.id}
            className="absolute block overflow-hidden rounded-[12px] border-[0.5px] border-line bg-sheet text-left"
            style={{ left: box.x, top: box.y, width: box.w, height: box.h }}
          >
            {pane.id === "canvas" ? (
              <CanvasMini board={board} body={body} />
            ) : isAgentId(pane.id) ? (
              <AgentMini session={session} id={pane.id} />
            ) : isTerminalId(pane.id) ? (
              <span className="absolute inset-0 grid place-items-center text-fg-faint"><Terminal size={56} /></span>
            ) : (
              <span className="absolute inset-0 grid place-items-center text-fg-faint"><Puzzle size={56} /></span>
            )}
            <span className="absolute inset-x-0 top-0 grid place-items-center text-[12.5px] font-medium text-fg-soft" style={{ height: TILE_HEADER_H }}>
              {title(pane)}
            </span>
          </span>
        );
      })}
    </span>
  );
}

function CanvasMini({ board, body }: { board: SpaceBoard; body: Box }) {
  const bounds = boundsOf([...board.artifacts, ...board.notes]);
  if (!bounds) return <span className="dot-grid absolute inset-0 block" />;
  const pad = 60;
  const z = Math.min((body.w - pad * 2) / Math.max(bounds.w, 1), (body.h - pad * 2) / Math.max(bounds.h, 1), 1.25);
  const at = (item: Box) => ({
    left: body.w / 2 + (item.x - bounds.x - bounds.w / 2) * z,
    top: body.y + body.h / 2 + (item.y - bounds.y - bounds.h / 2) * z,
    width: item.w * z,
    height: item.h * z,
  });
  return (
    <span className="dot-grid absolute inset-0 block" style={{ backgroundSize: "24px 24px" }}>
      {z > 0 && board.artifacts.map((a) => <ArtifactMini key={a.id} a={a} spaceDir={board.spaceDir} style={at(a)} />)}
      {z > 0 && board.notes.map((n) => <span key={n.id} className="absolute block rounded-[8px] border-[0.5px] border-line-2 bg-base" style={at(n)} />)}
    </span>
  );
}

function ArtifactMini({ a, spaceDir, style }: { a: CanvasArtifact; spaceDir: string; style: React.CSSProperties }) {
  const { src, onError } = useArtifactSrc(a, false, spaceDir);
  const className = "absolute rounded-[8px] bg-layer-1 object-cover";
  return a.mediaKind === "video"
    ? <video src={src} muted playsInline preload="metadata" className={className} style={style} />
    : <img src={src} onError={onError} alt="" draggable={false} className={className} style={style} />;
}

function AgentMini({ session, id }: { session: AgentSession; id: string }) {
  const turns = session.get(id)?.turns.slice(-4) ?? [];
  return (
    <span className="absolute inset-0 flex flex-col px-3 pb-3" style={{ paddingTop: TILE_HEADER_H }}>
      <span className="flex min-h-0 flex-1 flex-col justify-end gap-4 overflow-hidden px-1 pb-4">
        {turns.map((turn) =>
          turn.role === "compact" ? <span key={turn.id} className="text-center text-xs text-fg-muted">{turn.text}</span> : turn.role === "user" ? (
            <span key={turn.id} className="user-bubble shrink-0 self-end">{turn.text.slice(0, 300)}</span>
          ) : (
            <span key={turn.id} className="shrink-0 text-[14px] leading-[23px] whitespace-pre-wrap text-fg">
              {turn.items.flatMap((item) => (item.type === "text" ? item.text : [])).join("\n").slice(-600)}
            </span>
          ),
        )}
      </span>
      <span className="composer block h-[96px] shrink-0" />
    </span>
  );
}

function NameInput({ initial, done }: { initial: string; done: (value: string) => void }) {
  const [value, setValue] = useState(initial);
  const finished = useRef(false);
  const finish = (next: string) => {
    if (finished.current) return;
    finished.current = true;
    done(next);
  };
  return (
    <input
      autoFocus
      aria-label="워크스페이스 이름"
      value={value}
      maxLength={60}
      className="field h-[24px] w-full px-1.5! text-[12px]"
      onFocus={(e) => e.currentTarget.select()}
      onChange={(e) => setValue(e.target.value)}
      onBlur={() => finish(value)}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.nativeEvent.isComposing || e.keyCode === 229) return;
        if (e.key === "Enter") finish(value);
        if (e.key === "Escape") finish(initial);
      }}
    />
  );
}
