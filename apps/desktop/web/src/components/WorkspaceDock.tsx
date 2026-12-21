import { type PointerEvent, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { LayoutGrid, Plus, X } from "lucide-react";
import { api, errorText, isTauri, onPanelWindow } from "../api";
import { agentTitle, isAgentId, type AgentSession } from "../agentSession";
import type { AgentProvider } from "../types";
import { Menu } from "./AgentControls";
import {
  panelSpecs,
  clampRatioAt,
  computeLayout,
  full,
  GAP,
  insertDwindle,
  mirror,
  movePaneDwindle,
  moveTileToTarget,
  neighborInDirection,
  pixels,
  preset,
  removeTile,
  resize,
  type Direction,
  type Len,
  type Rect,
  type TileNode,
  type Tree,
  type Zone,
} from "../lib/tileTree";

const key = "sietch.tileLayout.v2";
export const panelTitle = (id: string, provider?: AgentProvider) =>
  id.startsWith("plugin:") ? panelSpecs.get(id)?.title ?? id : id === "canvas" ? "캔버스" : agentTitle(id) + (provider ? provider === "codex" ? " · Codex" : " · AGY" : "");
export const isPanel = (id: unknown): id is string => id === "canvas" || isAgentId(id) || (typeof id === "string" && /^plugin:[a-zA-Z0-9_-]+:[a-zA-Z0-9_-]+$/.test(id));
function load(): Tree {
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return preset();
    const seen = new Set<string>();
    function valid(node: TileNode): boolean {
      if (node.type === "leaf") {
        if (!isPanel(node.id) || seen.has(node.id)) return false;
        seen.add(node.id);
        return true;
      }
      return (
        node.type === "split" &&
        (node.axis === "x" || node.axis === "y") &&
        Number.isFinite(node.ratio) &&
        node.ratio > 0 &&
        node.ratio < 1 &&
        valid(node.a) &&
        valid(node.b)
      );
    }
    const tree = JSON.parse(raw);
    return tree === null || valid(tree) ? tree : preset();
  } catch {
    return preset();
  }
}
export function useDock(spaceDir: string | undefined, toast: (msg: string, kind?: "error") => void, session: AgentSession, panelsReady: boolean) {
  const [tree, setTree] = useState<Tree>(load);
  const [selected, setSelected] = useState("canvas");
  const [zoom, setZoom] = useState<string | null>(null);
  const stage = useRef<HTMLDivElement>(null);
  const [stageSize, setStageSize] = useState({ w: 0, h: 0 });
  const popped = useRef(new Set<string>());
  const visible = computeLayout(tree).panes.map((p) => p.id);
  useEffect(() => {
    if (!panelsReady || !spaceDir) return;
    const stale = visible.filter(id => id.startsWith("plugin:") && !panelSpecs.has(id));
    if (stale.length) setTree(t => stale.reduce<Tree>((next, id) => removeTile(next, id), t));
  });
  const focused = visible.includes(selected) ? selected : visible[0];
  // Invariant: a zoom target must be a live leaf, or every pane would be hidden.
  const zoomed = zoom && visible.includes(zoom) ? zoom : null;
  useEffect(() => {
    if (zoom && !zoomed) setZoom(null);
  }, [zoom, zoomed]);
  const error = (e: unknown) => toast(errorText(e), "error");
  const reconciled = useRef<string | undefined>(undefined);
  useEffect(() => {
    // Ensuring tiles before sessions.json loads would mint blank sessions that shadow saved chats.
    if (!spaceDir || !session.hydrated) return;
    if (reconciled.current !== spaceDir) {
      reconciled.current = spaceDir;
      const next = reconcileTiles(tree, session, popped.current);
      if (next) {
        setTree(next.tree);
        setZoom((z) => (z === next.from ? next.id : z));
        setSelected(next.id);
        if (session.id !== next.id) void session.select(next.id);
        return;
      }
    }
    for (const id of [...visible, ...popped.current]) if (isAgentId(id)) session.ensure(id);
    if (!popped.current.size)
      try {
        localStorage.setItem(key, JSON.stringify(tree));
      } catch {
        /* Storage disabled */
      }
  }, [tree, spaceDir, session.ensure, session.hydrated]);

  function select(id: string) {
    setSelected(id);
    setZoom((prev) => (prev === id ? prev : null));
    if (isAgentId(id) && session.id !== id) void session.select(id);
  }
  function open(id: string, target = focused) {
    if (isAgentId(id)) session.ensure(id);
    const w = stageSize.w || stage.current?.clientWidth || innerWidth,
      h = stageSize.h || stage.current?.clientHeight || innerHeight;
    setTree((t) => insertDwindle(t, target, id, w, h));
    select(id);
  }
  function focus(id: string) {
    if (popped.current.has(id)) return false;
    open(id);
    return true;
  }
  function hide(id: string) {
    setZoom(null);
    setTree((t) => removeTile(t, id));
  }
  function mark(id: string, away: boolean) {
    if (away) {
      if (!popped.current.has(id)) {
        popped.current.add(id);
        hide(id);
      }
    } else if (popped.current.delete(id)) open(id);
  }
  const markRef = useRef(mark);
  markRef.current = mark;
  useEffect(() => {
    if (!isTauri || !spaceDir) return;
    let alive = true;
    const off = onPanelWindow(({ panelId, open }) => {
      if (alive && isPanel(panelId)) markRef.current(panelId, open);
    });
    return () => {
      alive = false;
      void off.then((f) => f());
    };
  }, [spaceDir]);
  async function detach(panelId: string, position?: { width: number; height: number; x: number; y: number }) {
    if (!isTauri) return toast("별도 창은 데스크톱 앱에서 열 수 있습니다");
    if (!spaceDir) return;
    try {
      await api.openPanelWindow({ panelId, title: panelTitle(panelId), spaceDir, ...position });
      mark(panelId, true);
    } catch (e) {
      error(e);
    }
  }
  async function restore(id: string) {
    try {
      if (!popped.current.has(id)) return open(id);
      await api.closePanelWindow(id);
      mark(id, false);
    } catch (e) {
      error(e);
    }
  }
  async function reset() {
    for (const id of [...popped.current]) await restore(id);
    if (popped.current.size) return;
    setZoom(null);
    setTree(preset());
    select("canvas");
  }
  async function add(target = focused, provider = session.get(target)?.provider) {
    const id = await session.create(provider);
    if (!id) return toast("대화 기록을 불러오는 중입니다. 잠시 후 다시 시도하세요");
    open(id, target);
  }
  const spawn = (["codex", "antigravity"] as const).map((provider) => (
    <button key={provider} className="menu-item" onClick={() => void add(focused, provider)}>
      <Plus size={14} />새 {provider === "codex" ? "Codex" : "Antigravity"} 타일
    </button>
  ));
  const menu = (
    <>
      <Menu below title="타일 추가" trigger={<Plus size={16} />}>
        {spawn}
        {[...panelSpecs.values()].map(p => (
          <button key={p.id} className="menu-item" onClick={() => void restore(p.id)}>{p.title}</button>
        ))}
      </Menu>
      <Menu below title="레이아웃" trigger={<LayoutGrid size={16} />}>
        {spawn}
        {["canvas", ...session.sessions.map((s) => s.id)]
          .filter((id) => !visible.includes(id))
          .map((id) => (
            <button key={id} className="menu-item" onClick={() => void restore(id)}>
              {panelTitle(id)} {popped.current.has(id) ? "복귀" : "열기"}
            </button>
          ))}
        {visible.map((id) => (
          <button key={id} className="menu-item" onClick={() => void detach(id)}>
            {panelTitle(id)} 별도 창으로 분리
          </button>
        ))}
        <div className="menu-sep" />
        <button className="menu-item" onClick={() => void reset()}>
          기본 배치로 초기화
        </button>
        <button
          className="menu-item"
          onClick={() => {
            setZoom(null);
            setTree((t) => t && mirror(t));
          }}
        >
          좌우 반전
        </button>
      </Menu>
    </>
  );
  return { tree, setTree, stage, stageSize, setStageSize, visible, focused, select, focus, add, detach, hide, restore, menu, zoom: zoomed, setZoom };
}

function renameLeaf(node: TileNode, from: string, to: string): TileNode {
  if (node.type === "leaf") return node.id === from ? { ...node, id: to } : node;
  return { ...node, a: renameLeaf(node.a, from, to), b: renameLeaf(node.b, from, to) };
}

/**
 * The saved tile layout and sessions.json are stored separately, so a layout can point at an
 * empty `agent-2` while the conversation lives in `agent-1`. When no visible agent tile shows a
 * conversation, swap the first empty agent tile for the Space's active (or latest) populated chat.
 */
function reconcileTiles(tree: Tree, session: AgentSession, popped: Set<string>): { tree: TileNode; id: string; from: string } | null {
  if (!tree) return null;
  const agents = computeLayout(tree).panes.map((p) => p.id).filter(isAgentId);
  const filled = (id: string) => !!session.get(id)?.turns.length;
  if (!agents.length || agents.some(filled)) return null;
  const candidates = session.sessions.filter((s) => s.turns.length && !popped.has(s.id) && !agents.includes(s.id));
  const target = candidates.find((s) => s.id === session.activeSessionId) ?? candidates.at(-1);
  if (!target) return null;
  return { tree: renameLeaf(tree, agents[0], target.id), id: target.id, from: agents[0] };
}

const isEditable = (t: EventTarget | null) =>
  t instanceof HTMLElement && (t.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(t.tagName));

const css = (v: Len) => `calc(${v.pct}% + ${v.px}px)`;
const style = (r: Rect) => ({ left: css(r.left), top: css(r.top), width: css(r.width), height: css(r.height) });
const directions: Record<string, Direction> = { ArrowLeft: "left", ArrowRight: "right", ArrowUp: "top", ArrowDown: "bottom" };
function outside(x: number, y: number) {
  return x < 0 || y < 0 || x >= innerWidth || y >= innerHeight;
}
function zoneAt(x: number, y: number, w: number, h: number): Zone {
  if (Math.min(x / w, 1 - x / w, y / h, 1 - y / h) > 0.26) return "center";
  const distances = [x, w - x, y, h - y];
  return (["left", "right", "top", "bottom"] as const)[distances.indexOf(Math.min(...distances))];
}
type Props = {
  canvas: ReactNode;
  plugin: (id: string) => ReactNode;
  agent: (id: string) => ReactNode;
  session: AgentSession;
  dock: ReturnType<typeof useDock>;
  enabled: boolean;
};
type Drag = { id: string; x: number; y: number; live: TileNode; moving: boolean; until: number };
export function WorkspaceDock({ dock, session, canvas, agent, plugin, enabled }: Props) {
  const { tree, setTree, stage, focused, zoom, setZoom } = dock;
  const drag = useRef<Drag | null>(null);
  const gutter = useRef<{ start: number; length: number; live: TileNode } | null>(null);
  const [liveTree, setLiveTree] = useState<Tree>(null);
  const [pill, setPill] = useState<{ x: number; y: number } | null>(null);
  const { stageSize, setStageSize } = dock;
  useLayoutEffect(() => {
    const el = stage.current!;
    const measure = () => setStageSize({ w: el.clientWidth, h: el.clientHeight });
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [stage, setStageSize]);
  const { panes, dividers } = computeLayout(liveTree ?? tree, stageSize.w, stageSize.h);
  function cancel() {
    drag.current = null;
    gutter.current = null;
    setLiveTree(null);
    setPill(null);
  }
  useEffect(() => {
    cancel();
  }, [tree]);
  useEffect(() => {
    function keydown(e: KeyboardEvent) {
      if (e.key === "Escape" && (drag.current || gutter.current)) {
        e.preventDefault();
        e.stopPropagation();
        cancel();
        return;
      }
      if (
        !enabled ||
        !tree ||
        !stage.current ||
        !e.altKey ||
        e.metaKey ||
        e.ctrlKey ||
        e.isComposing ||
        drag.current ||
        gutter.current
      )
        return;
      const dir = directions[e.key];
      if (!dir && e.code !== "KeyZ") return;
      // macOS Option+Arrow word jumps / Option+Shift+Arrow selection belong to text fields.
      if (isEditable(e.target)) return;
      e.preventDefault();
      e.stopPropagation();
      if (!dir) {
        if (!e.repeat) setZoom(zoom ? null : focused);
        return;
      }
      const { clientWidth: w, clientHeight: h } = stage.current;
      if (e.shiftKey) {
        setZoom(null);
        setTree(movePaneDwindle(tree, focused, dir, w, h));
      } else {
        const id = neighborInDirection(panes, focused, dir, w, h);
        if (id) {
          dock.select(id);
          requestAnimationFrame(() =>
            stage.current?.querySelector<HTMLElement>(`[data-tile="${id}"] > header`)?.focus({ preventScroll: true }),
          );
        }
      }
    }
    window.addEventListener("keydown", keydown, true);
    return () => window.removeEventListener("keydown", keydown, true);
  });
  function move(e: PointerEvent<HTMLElement>) {
    const s = drag.current,
      host = stage.current?.getBoundingClientRect();
    if (!s || !host || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
    const { clientX: x, clientY: y } = e;
    if (!s.moving && Math.hypot(x - s.x, y - s.y) < 6) return;
    if (!s.moving) {
      s.moving = true;
      setLiveTree(s.live);
    }
    if (outside(x, y)) {
      setPill({ x, y });
      return;
    }
    setPill(null);
    if (zoom || performance.now() < s.until || Math.hypot(x - s.x, y - s.y) < 6) return;
    // Hit-test settled geometry so animated edges cannot chase a stationary cursor.
    for (const pane of computeLayout(s.live, host.width, host.height).panes) {
      const box = pixels(pane.rect, host.width, host.height);
      const u = x - host.left - box.x,
        v = y - host.top - box.y;
      if (u < 0 || v < 0 || u >= box.w || v >= box.h) continue;
      if (pane.id === s.id) return;
      const next = moveTileToTarget(s.live, s.id, pane.id, zoneAt(u, v, box.w, box.h));
      if (next !== s.live) {
        s.live = next;
        s.x = x;
        s.y = y;
        s.until = performance.now() + 220;
        setLiveTree(next);
      }
      return;
    }
  }
  function release(e: PointerEvent<HTMLElement>) {
    const s = drag.current;
    if (!s || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
    move(e);
    cancel();
    if (!s.moving) return;
    if (outside(e.clientX, e.clientY)) {
      const r = e.currentTarget.parentElement!.getBoundingClientRect();
      void dock.detach(s.id, {
        width: Math.round(r.width),
        height: Math.round(r.height),
        x: Math.round(e.screenX),
        y: Math.round(e.screenY),
      });
    } else setTree(s.live);
  }
  return (
    <div className="dock-shell h-full bg-band pr-[8px] pb-[8px]">
      <div ref={stage} className="relative isolate h-full" data-resizing={!!gutter.current}>
        {panes
          .sort((a, b) => a.id.localeCompare(b.id))
          .map(({ id, rect }) => {
            const active = drag.current?.moving && drag.current.id === id;
            const hidden = !!zoom && zoom !== id;
            return (
              <section
                key={id}
                data-tile={id}
                data-active={active || undefined}
                style={style(zoom === id ? full : rect)}
                inert={hidden}
                onPointerDownCapture={() => dock.select(id)}
                onFocusCapture={() => dock.select(id)}
                className={`tile absolute flex flex-col overflow-hidden rounded-[12px] border-[0.5px] bg-sheet ${active ? "z-20 border-accent/60 shadow-lg ring-1 ring-accent/20" : focused === id ? "border-tint/[0.14]" : "border-line"} ${hidden ? "invisible" : ""}`}
              >
                <header
                  tabIndex={-1}
                  className="grid h-[34px] shrink-0 cursor-grab touch-none grid-cols-[1fr_auto_1fr] items-center px-2.5 select-none active:cursor-grabbing"
                  onPointerDown={(e) => {
                    if (!tree || e.button !== 0 || !e.isPrimary || (e.target as Element).closest("button")) return;
                    e.currentTarget.setPointerCapture(e.pointerId);
                    drag.current = { id, x: e.clientX, y: e.clientY, moving: false, live: tree, until: 0 };
                  }}
                  onPointerMove={move}
                  onPointerUp={release}
                  onPointerCancel={cancel}
                  onLostPointerCapture={cancel}
                >
                  <div className="flex items-center gap-1 text-[11px] text-fg-muted">
                    {session.get(id)?.running && <span className="pulse-dot size-1.5 rounded-full bg-fg-muted" />}
                    {zoom && (
                      <button title="확대 해제 (Alt+Z)" onClick={() => setZoom(null)}>
                        확대 해제
                      </button>
                    )}
                  </div>
                  <span className="text-[12.5px] font-medium text-fg-soft">{panelTitle(id, session.get(id)?.provider)}</span>
                  <div className="flex min-w-0 justify-end">
                    {isAgentId(id) && (
                      <button className="icon-btn" title="새 에이전트 타일 분할" onClick={() => void dock.add(id)}>
                        <Plus size={15} />
                      </button>
                    )}
                    <button
                      className="icon-btn text-fg-muted/70 hover:bg-hover hover:text-fg"
                      title={panelTitle(id) + " 닫기"}
                      onClick={() => dock.hide(id)}
                    >
                      <X size={14} />
                    </button>
                  </div>
                </header>
                <div className="relative min-h-0 flex-1">{id === "canvas" ? canvas : isAgentId(id) ? agent(id) : plugin(id)}</div>
              </section>
            );
          })}
        {!zoom &&
          dividers.map(({ path, axis, ratio, host, rect }) => {
            const horizontal = axis === "x";
            return (
              <div
                key={path}
                role="separator"
                aria-orientation={horizontal ? "vertical" : "horizontal"}
                style={style(rect)}
                className={`tile gutter absolute flex touch-none items-center justify-center ${horizontal ? "cursor-col-resize" : "cursor-row-resize"}`}
                onPointerDown={(e) => {
                  if (!tree || !stage.current || e.button !== 0 || !e.isPrimary) return;
                  const box = pixels(host, stage.current.clientWidth, stage.current.clientHeight);
                  const length = (horizontal ? box.w : box.h) - GAP;
                  if (length <= 0) return;
                  e.currentTarget.setPointerCapture(e.pointerId);
                  gutter.current = { start: (horizontal ? e.clientX : e.clientY) - ratio * length, length, live: tree };
                  setLiveTree(tree);
                }}
                onPointerMove={(e) => {
                  const g = gutter.current;
                  if (!tree || !g || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
                  const next = ((horizontal ? e.clientX : e.clientY) - g.start) / g.length;
                  g.live = resize(tree, path, clampRatioAt(tree, path, next, stageSize.w, stageSize.h));
                  setLiveTree(g.live);
                }}
                onPointerUp={() => {
                  if (gutter.current) setTree(gutter.current.live);
                  cancel();
                }}
                onPointerCancel={cancel}
                onLostPointerCapture={cancel}
              >
                <span className={horizontal ? "h-[32px] w-[2px]" : "h-[2px] w-[32px]"} />
              </div>
            );
          })}
        {pill && (
          <div
            className="pointer-events-none fixed z-50 whitespace-nowrap rounded-full border-[0.5px] border-line-2 bg-base px-3 py-1 text-[12px] shadow-lg"
            style={{
              left: Math.max(8, Math.min(innerWidth - 170, pill.x + 12)),
              top: Math.max(8, Math.min(innerHeight - 38, pill.y + 12)),
            }}
          >
            놓으면 별도 창으로 분리
          </div>
        )}
        {!tree && (
          <div className="absolute inset-0 flex items-center justify-center gap-2 rounded-xl bg-sheet">
            {["canvas", "agent-1"].map((id) => (
              <button key={id} className="btn" onClick={() => void dock.restore(id)}>
                {panelTitle(id)} 열기
              </button>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
