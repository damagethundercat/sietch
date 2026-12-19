import { type CSSProperties, type PointerEvent, useEffect, useRef, useState, type ReactNode } from "react";
import { LayoutGrid, Plus, X } from "lucide-react";
import { api, errorText, isTauri, onPanelWindow } from "../api";
import type { AgentSession } from "../agentSession";
import { Menu } from "./AgentControls";

const key = "sietch.tileLayout.v1";
export const titles = { canvas: "캔버스", agent: "에이전트" };
export type Panel = keyof typeof titles;
export function isPanel(id: unknown): id is Panel {
  return id === "canvas" || id === "agent";
}
const ids: Panel[] = ["canvas", "agent"];
// With two unique panels a normalized tree has at most one split.
type Tile = { tabs: Panel[]; active: Panel };
type Split = { axis: "x" | "y"; first: Tile; second: Tile; ratio: number };
type Tree = Tile | Split | null;
type Zone = "left" | "right" | "top" | "bottom" | "center";
const tile = (active: Panel): Tile => ({ tabs: [active], active });
function preset(reverse = false): Split {
  return {
    axis: "x",
    first: tile(reverse ? "agent" : "canvas"),
    second: tile(reverse ? "canvas" : "agent"),
    ratio: reverse ? 0.3 : 0.7,
  };
}
function leaves(tree: Tree) {
  return !tree ? [] : "axis" in tree ? [tree.first, tree.second] : [tree];
}
function load(): Tree {
  try {
    const raw = localStorage.getItem(key);
    if (raw === null) return preset();
    const tree: Tree = JSON.parse(raw);
    if (tree === null) return null;
    const panels = leaves(tree).flatMap((t) => t.tabs);
    if (
      !panels.every(isPanel) ||
      new Set(panels).size !== panels.length ||
      !leaves(tree).every((t) => Array.isArray(t.tabs) && t.tabs.includes(t.active))
    )
      return preset();
    if ("axis" in tree && (!["x", "y"].includes(tree.axis) || !Number.isFinite(tree.ratio) || tree.ratio < 0.2 || tree.ratio > 0.8))
      return preset();
    return tree;
  } catch {
    return preset();
  }
}
function remove(tree: Tree, id: Panel): Tree {
  const other = leaves(tree)
    .flatMap((t) => t.tabs)
    .find((p) => p !== id);
  return other ? tile(other) : null;
}
function activate(tree: Tree, id: Panel): Tree {
  if (!tree) return tile(id);
  if ("axis" in tree) return tree;
  if (!tree.tabs.includes(id)) return preset();
  return { ...tree, active: id };
}
function drop(tree: Tree, id: Panel, target: Tile, zone: Zone): Tree {
  const other = target.tabs.find((p) => p !== id);
  if (!other) return null;
  if (zone === "center") return target.tabs.includes(id) ? null : { tabs: [other, id], active: id };
  const axis = zone === "left" || zone === "right" ? "x" : "y";
  const before = zone === "left" || zone === "top";
  const first = before ? id : other;
  // Ratios and focus don't change the topology.
  if (tree && "axis" in tree && tree.axis === axis && tree.first.active === first) return null;
  return { axis, first: tile(first), second: tile(before ? other : id), ratio: 0.5 };
}

export function useDock(spaceDir: string | undefined, toast: (msg: string, kind?: "error") => void) {
  const [tree, setTree] = useState<Tree>(load);
  const [focused, setFocused] = useState<Panel>("canvas");
  const popped = useRef(new Set<Panel>());
  const visible = leaves(tree).flatMap((t) => t.tabs);
  const error = (e: unknown) => toast(errorText(e), "error");
  useEffect(() => {
    if (!spaceDir || popped.current.size) return;
    try {
      localStorage.setItem(key, JSON.stringify(tree));
    } catch {
      /* storage disabled */
    }
  }, [tree, spaceDir]);
  function mark(id: Panel, open: boolean) {
    if (open) {
      popped.current.add(id);
      setTree((t) => remove(t, id));
    } else if (popped.current.delete(id)) {
      setTree((t) => activate(t, id));
      setFocused(id);
    }
  }
  useEffect(() => {
    if (!isTauri || !spaceDir) return;
    let alive = true;
    const off = onPanelWindow(({ panelId, open }) => {
      if (alive && isPanel(panelId)) mark(panelId, open);
    });
    return () => {
      alive = false;
      void off.then((f) => f());
    };
  }, [spaceDir]);
  async function detach(panelId: Panel, position?: { width: number; height: number; x: number; y: number }) {
    if (!isTauri) return toast("별도 창 분리는 데스크톱 앱에서 지원됩니다");
    if (!spaceDir) return;
    try {
      await api.openPanelWindow({ panelId, title: titles[panelId], spaceDir, ...position });
      mark(panelId, true);
    } catch (e) {
      error(e);
    }
  }
  async function restore(id: Panel) {
    try {
      if (popped.current.has(id)) await api.closePanelWindow(id);
      popped.current.delete(id);
      setTree((t) => activate(t, id));
      setFocused(id);
    } catch (e) {
      error(e);
    }
  }
  async function reset(reverse = false) {
    try {
      for (const id of [...popped.current]) {
        await api.closePanelWindow(id);
        mark(id, false);
      }
      setTree(preset(reverse));
      setFocused("canvas");
    } catch (e) {
      error(e);
    }
  }
  function focus(id: Panel) {
    if (popped.current.has(id)) return false;
    setTree((t) => activate(t, id));
    setFocused(id);
    return true;
  }
  const missing = ids.filter((id) => !visible.includes(id));
  const menu = (
    <Menu below title="레이아웃" trigger={<LayoutGrid size={16} />}>
      {missing.map((id) => (
        <button key={id} className="menu-item" onClick={() => void restore(id)}>
          {titles[id]} 패널 {popped.current.has(id) ? "복귀" : "열기"}
        </button>
      ))}
      {visible.map((id) => (
        <button key={id} className="menu-item" onClick={() => void detach(id)}>
          {titles[id]} 별도 창으로 분리
        </button>
      ))}
      <div className="menu-sep" />
      <button className="menu-item" onClick={() => void reset()}>
        기본 배치로 초기화
      </button>
      <button className="menu-item" onClick={() => void reset(true)}>
        좌우 반전 (에이전트 좌측)
      </button>
    </Menu>
  );
  return { tree, setTree, focused, setFocused, detach, restore, reset, focus, menu, empty: !visible.length };
}

type Props = { canvas: ReactNode; agent: ReactNode; session: AgentSession; dock: ReturnType<typeof useDock> };
type Drag = { id: Panel; x: number; y: number; outside: boolean; preview?: CSSProperties };
function destination(tree: Tree, id: Panel, x: number, y: number) {
  const hit = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-tile]");
  const target = leaves(tree).find((t) => t.active === hit?.dataset.tile);
  if (!hit || !target) return;
  const r = hit.getBoundingClientRect();
  const u = (x - r.left) / r.width,
    v = (y - r.top) / r.height;
  const edge = Math.min(u, v, 1 - u, 1 - v);
  const zone = edge > 0.26 ? "center" : edge === u ? "left" : edge === 1 - u ? "right" : edge === v ? "top" : "bottom";
  const next = drop(tree, id, target, zone);
  if (!next) return;
  return { next, preview: layout(next).rects.get(id) };
}

// Share CSS lengths with the actual stage so fractional pixels, minimum sizes
// and the gutter resolve identically even if the window resizes mid-drag.
function layout(tree: Tree, ratio?: number | null) {
  const split = tree && "axis" in tree ? tree : null;
  const horizontal = split?.axis === "x";
  const min = (id?: Panel) => (horizontal ? (id === "agent" ? 320 : 180) : 190);
  const a = min(split?.first.active),
    b = min(split?.second.active);
  const size = `clamp(min(${a}px, (100% - 8px) * ${a / (a + b)}), (100% - 8px) * ${ratio ?? split?.ratio ?? 0.5}, max(100% - ${b + 8}px, (100% - 8px) * ${a / (a + b)}))`;

  const rects = new Map<Panel, CSSProperties>();
  const full = { left: 0, top: 0, width: "100%", height: "100%" };
  for (const t of leaves(tree)) {
    const first = t === split?.first;
    const near = first ? 0 : `calc(${size} + 8px)`;
    const length = first ? size : `calc(100% - ${size} - 8px)`;
    const rect = !split ? full : horizontal ? { ...full, left: near, width: length } : { ...full, top: near, height: length };
    for (const panel of t.tabs) rects.set(panel, rect);
  }
  return { rects, size, a, b };
}

function outside(x: number, y: number) {
  return x < -24 || y < -24 || x > window.innerWidth + 24 || y > window.innerHeight + 24;
}

function Tab({
  panel,
  chatId,
  active,
  title,
  running,
  select,
  close,
}: {
  panel: Panel;
  chatId?: string;
  active: boolean;
  title: string;
  running?: boolean;
  select: () => void;
  close: () => void;
}) {
  const ref = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (active) ref.current?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [active]);
  return (
    <div
      className={`group/tab relative flex h-[24px] shrink-0 items-center rounded-[7px] text-[12px] ${active ? "bg-white/[0.09] font-medium text-fg" : "text-fg-muted hover:bg-white/[0.05] hover:text-fg-soft"}`}
    >
      <button
        ref={ref}
        data-panel={panel}
        data-chat={chatId}
        aria-pressed={active}
        className="flex h-full cursor-grab items-center gap-1.5 rounded-[7px] px-2.5 pr-6 active:cursor-grabbing"
        onClick={(e) => {
          if (!e.detail) select();
        }}
      >
        {running && <span className="pulse-dot size-1.5 rounded-full bg-accent" />}
        {title}
      </button>
      <button
        title={title + " 닫기"}
        className="absolute right-1 grid size-4 place-items-center rounded text-fg-muted opacity-0 group-hover/tab:opacity-100 hover:bg-white/10 focus-visible:opacity-100"
        onClick={close}
      >
        <X size={12} />
      </button>
    </div>
  );
}

export function SessionTabs({ session, focus, visible = true }: { session: AgentSession; focus?: () => void; visible?: boolean }) {
  if (session.sessions.length < 2) return null;
  return (
    <div
      data-tauri-drag-region="false"
      className="flex min-w-0 max-w-[45vw] gap-1 overflow-x-auto [scrollbar-width:none]"
      onClick={(e) => {
        if (!focus && e.detail) {
          const id = (e.target as Element).closest<HTMLElement>("[data-chat]")?.dataset.chat;
          if (id) void session.select(id);
        }
      }}
    >
      {session.sessions.map((chat) => (
        <Tab
          key={chat.id}
          panel="agent"
          chatId={chat.id}
          title={chat.title}
          running={chat.running}
          active={visible && session.id === chat.id}
          select={() => {
            void session.select(chat.id);
            focus?.();
          }}
          close={() => void session.close(chat.id)}
        />
      ))}
    </div>
  );
}

export function WorkspaceDock(props: Props) {
  const { dock, session } = props;
  const { tree, setTree, setFocused } = dock;
  const split = tree && "axis" in tree ? tree : null;
  const horizontal = split?.axis === "x";
  const [drag, setDrag] = useState<Drag | null>(null);
  const [ratio, setRatio] = useState<number | null>(null);
  const start = useRef<{ x: number; y: number; id: Panel; chat?: string; moving: boolean } | null>(null);
  const offset = useRef(0);
  const tiles = leaves(tree);
  const focused = tiles.some((t) => t.active === dock.focused) ? dock.focused : tiles[0]?.active;
  const { rects, size, a, b } = layout(tree, ratio);
  function move(e: PointerEvent<HTMLElement>) {
    const s = start.current;
    if (!s || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
    const { clientX: x, clientY: y } = e;
    if (!s.moving && Math.hypot(x - s.x, y - s.y) < 6) return;
    s.moving = true;
    const out = outside(x, y);
    setDrag({ id: s.id, x, y, outside: out, preview: out ? undefined : destination(tree, s.id, x, y)?.preview });
  }
  function release(e: PointerEvent<HTMLElement>) {
    const s = start.current;
    if (!s || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
    cancel();
    if (!s.moving) {
      if (s.chat) void session.select(s.chat);
      dock.focus(s.id);
    } else if (outside(e.clientX, e.clientY)) {
      const r = e.currentTarget.closest("[data-tile]")!.getBoundingClientRect();
      void dock.detach(s.id, {
        width: Math.round(r.width),
        height: Math.round(r.height),
        x: Math.round(e.screenX - 240),
        y: Math.round(e.screenY - 24),
      });
    } else {
      const result = destination(tree, s.id, e.clientX, e.clientY);
      if (result) {
        setTree(result.next);
        setFocused(s.id);
      }
    }
  }
  function cancel() {
    start.current = null;
    setDrag(null);
  }
  return (
    <div className="h-full bg-band pr-[8px] pb-[8px]">
      <div className="relative isolate h-full" data-resizing={ratio !== null}>
        {/* Stable panel roots keep drafts and canvas transforms alive across merges. */}
        {ids.map((id) => {
          const t = tiles.find((t) => t.tabs.includes(id));
          if (!t) return null;
          return (
            <section
              key={id}
              data-tile={id}
              style={rects.get(id)}
              onPointerDownCapture={() => setFocused(id)}
              onFocusCapture={() => setFocused(id)}
              className={`tile absolute flex flex-col overflow-hidden rounded-[12px] border-[0.5px] bg-sheet ${focused === id ? "border-white/[0.14]" : "border-line"} ${t.active !== id ? "invisible pointer-events-none" : ""}`}
              inert={t.active !== id}
            >
              <header
                className="group/header flex h-[34px] shrink-0 cursor-grab touch-none items-center gap-1 px-2 select-none active:cursor-grabbing"
                onPointerDown={(e) => {
                  if (e.button !== 0 || !e.isPrimary) return;
                  const button = (e.target as Element).closest("button");
                  const panel = button?.dataset.panel;
                  if (button && !isPanel(panel)) return;
                  e.currentTarget.setPointerCapture(e.pointerId);
                  start.current = { id: isPanel(panel) ? panel : id, chat: button?.dataset.chat, x: e.clientX, y: e.clientY, moving: false };
                }}
                onPointerMove={move}
                onPointerUp={release}
                onLostPointerCapture={cancel}
                onPointerCancel={cancel}
              >
                {t.tabs.map((p) =>
                  p === "agent" && session.sessions.length > 1 ? (
                    <SessionTabs key={p} visible={id === p} session={session} focus={() => dock.focus(p)} />
                  ) : t.tabs.length === 1 ? (
                    <span key={p} className="pl-1 text-[12.5px] font-medium text-fg-soft select-none">
                      {titles[p]}
                    </span>
                  ) : (
                    <Tab
                      key={p}
                      panel={p}
                      title={titles[p]}
                      active={p === id}
                      select={() => dock.focus(p)}
                      close={() => setTree(remove(tree, p))}
                    />
                  ),
                )}
                <div className="flex-1" />
                {t.tabs.includes("agent") && (
                  <button
                    className="icon-btn"
                    title="새 대화"
                    onClick={() => {
                      void session.create();
                      dock.focus("agent");
                    }}
                  >
                    <Plus size={15} />
                  </button>
                )}
                {(t.tabs.length === 1 || (id === "agent" && session.sessions.length > 1)) && (
                  <button
                    className="icon-btn opacity-0 transition-opacity group-hover/header:opacity-100 focus-visible:opacity-100"
                    title={titles[id] + " 닫기"}
                    onClick={() => setTree(remove(tree, id))}
                  >
                    <X size={14} />
                  </button>
                )}
              </header>
              <div className="relative min-h-0 flex-1">{props[id]}</div>
            </section>
          );
        })}
        {split && (
          <div
            role="separator"
            aria-orientation={horizontal ? "vertical" : "horizontal"}
            className={`tile gutter absolute flex touch-none items-center justify-center ${horizontal ? "inset-y-0 w-[8px] cursor-col-resize" : "inset-x-0 h-[8px] cursor-row-resize"}`}
            style={horizontal ? { left: size } : { top: size }}
            onPointerDown={(e) => {
              if (e.button !== 0 || !e.isPrimary) return;
              const rect = e.currentTarget.getBoundingClientRect();
              offset.current = horizontal ? e.clientX - rect.left : e.clientY - rect.top;
              e.currentTarget.setPointerCapture(e.pointerId);
              setRatio(split.ratio);
            }}
            onPointerMove={(e) => {
              if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
              const r = e.currentTarget.parentElement!.getBoundingClientRect();
              const length = (horizontal ? r.width : r.height) - 8;
              if (length < a + b) return;
              const pos = (horizontal ? e.clientX - r.left : e.clientY - r.top) - offset.current;
              setRatio(Math.max(0.2, Math.min(0.8, Math.max(a, Math.min(length - b, pos)) / length)));
            }}
            onPointerUp={() => {
              if (ratio !== null) setTree({ ...split, ratio });
              setRatio(null);
            }}
            onLostPointerCapture={() => setRatio(null)}
          >
            <span className={horizontal ? "h-[32px] w-[2px]" : "h-[2px] w-[32px]"} />
          </div>
        )}
        {drag?.preview && (
          <div
            data-preview
            className="pointer-events-none absolute z-50 rounded-[12px] border border-accent/65 bg-accent/14 transition-[left,top,width,height,opacity] duration-200 ease-[cubic-bezier(0.22,1,0.36,1)]"
            style={drag.preview}
          />
        )}
        {drag && (
          <div
            className={`pointer-events-none fixed z-50 whitespace-nowrap rounded-full border bg-base/95 px-3 py-1 text-[12px] shadow-lg ${drag.outside ? "border-accent/65 text-accent" : "border-line-2"}`}
            style={{
              left: Math.max(8, Math.min(innerWidth - (drag.outside ? 168 : 86), drag.x + 12)),
              top: Math.max(8, Math.min(innerHeight - 38, drag.y + 12)),
            }}
          >
            {drag.outside ? "놓으면 별도 창으로 분리" : titles[drag.id]}
          </div>
        )}
        {dock.empty && (
          <div className="absolute inset-0 flex flex-wrap items-center justify-center gap-2 rounded-xl bg-sheet">
            {ids.map((id) => (
              <button key={id} className="btn" onClick={() => void dock.restore(id)}>
                {titles[id]} 열기
              </button>
            ))}
            <button className="btn btn-ghost" onClick={() => void dock.reset()}>
              레이아웃 초기화
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
