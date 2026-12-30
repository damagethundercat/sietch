import { type CSSProperties, type PointerEvent, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Bot, ChevronDown, Images, LayoutGrid, PictureInPicture2, Pencil, Plus, Puzzle, Search, Terminal, Trash2, X } from "lucide-react";
import { api, apiFor, errorText, isTauri, onPanelDockHover, onPanelRedock, onPanelWindow } from "../api";
import { LOCAL_HOST_ID, spaceKey } from "../lib/hosts";
import { agentTitle, byRecency, chatSubagents, chatTitle, isAgentId, type AgentSession, type Chat } from "../agentSession";
import type { PanelDockEvent, SpaceBoard, SpaceWorkspaceItem, SpaceWorkspacesState } from "../types";
import { Menu } from "./AgentControls";
import { findWorker, SubagentViewerPanel } from "./SubagentViewerPanel";
import { type PreviewMediaFile, QUIET_FOCUS, SubagentStatus, WORKER_PILL } from "./AgentPanel";
import { InlineEditor } from "./Drawers";
import { ProviderLogo } from "./ProviderLogo";
import { SCRATCHPAD_BODY, ScratchpadOverlay } from "./ScratchpadOverlay";
import { overviewSlots, WorkspaceOverview } from "./WorkspaceOverview";
import {
  panelSpecs,
  clampRatioAt,
  computeLayout,
  full,
  GAP,
  insertBeside,
  insertDwindle,
  isSpacer,
  isSubagentPanel,
  isTerminalId,
  leaf,
  leafPanelId,
  leaves,
  movePaneDwindle,
  moveTileToTarget,
  neighborInDirection,
  pixels,
  preset,
  removeTile,
  renameLeaf,
  resize,
  terminalTitle,
  type Box,
  type Direction,
  type Leaf,
  type Len,
  type Pane,
  type Rect,
  type TileNode,
  type Tree,
  type Zone,
} from "../lib/tileTree";

const LEGACY_KEY = "sietch.tileLayout.v2";
const SAVE_DELAY = 250;
/** Plugin tiles own WebGL contexts and iframes, so only this many stay alive across workspaces. */
const MAX_LIVE_PLUGIN_TILES = 4;
/** Matches the tile transition in index.css, plus a frame. */
const MOTION_MS = 240;
/** How far outside the window a dragged tile tears off. */
const TEAR_OFF_PX = 24;
export const TILE_HEADER_H = 34;

export const panelTitle = (id: string) =>
  isSubagentPanel(id) ? "서브에이전트" : id.startsWith("plugin:") ? panelSpecs.get(id)?.title ?? id : id === "canvas" ? "캔버스" : isTerminalId(id) ? terminalTitle(id) : agentTitle(id);
/** Extra plugin instances carry their number at the end of the tile id. */
export const tileTitle = ({ id, panelId = id }: { id: string; panelId?: string }) =>
  panelTitle(panelId) + (id === panelId ? "" : ` (${/-(\d+)$/.exec(id)?.[1] ?? id})`);
const isPluginPanel = (id: unknown): id is string => typeof id === "string" && /^plugin:[a-zA-Z0-9_-]+:[a-zA-Z0-9_-]+$/.test(id);
export const isPanel = (id: unknown): id is string => id === "canvas" || isAgentId(id) || isTerminalId(id) || isPluginPanel(id);
export const isInstanceId = (id: unknown): id is string => typeof id === "string" && /^[a-zA-Z0-9_-]+$/.test(id);

// ------------------------------------------------------------------ stored layouts

type Data = SpaceWorkspacesState;
/** Keeps every usable leaf of a stored tree and drops the rest, including the empty slots of older layouts. */
function readTree(raw: unknown, seen = new Set<string>()): Tree {
  if (!raw || typeof raw !== "object") return null;
  const node = raw as Record<string, unknown>;
  if (node.type === "split") {
    const a = readTree(node.a, seen),
      b = readTree(node.b, seen);
    if (!a || !b) return a ?? b;
    const ratio = typeof node.ratio === "number" && node.ratio > 0 && node.ratio < 1 ? node.ratio : 0.5;
    return { type: "split", axis: node.axis === "y" ? "y" : "x", ratio, a, b };
  }
  if (node.type !== "leaf" || typeof node.id !== "string" || isSpacer(node) || seen.has(node.id)) return null;
  seen.add(node.id);
  if (isSubagentPanel(node.id) || isPanel(node.id)) return leaf(node.id);
  return isInstanceId(node.id) && isPluginPanel(node.panelId) ? leaf(node.id, { panelId: node.panelId }) : null;
}

function readWorkspaces(raw: unknown): Data {
  const obj = raw as Record<string, unknown> | null;
  const list = obj && obj.version === 1 && Array.isArray(obj.workspaces) ? obj.workspaces : [];
  const seen = new Set<string>();
  const workspaces: SpaceWorkspaceItem[] = [];
  for (const entry of list) {
    if (!entry || typeof entry !== "object" || typeof entry.id !== "string" || !entry.id || seen.has(entry.id)) continue;
    seen.add(entry.id);
    const item: SpaceWorkspaceItem = {
      id: entry.id,
      name: typeof entry.name === "string" && entry.name.trim() ? entry.name : `워크스페이스 ${workspaces.length + 1}`,
      tree: readTree(entry.tree),
    };
    if (typeof entry.selectedTileId === "string") item.selectedTileId = entry.selectedTileId;
    if (typeof entry.zoomTileId === "string") item.zoomTileId = entry.zoomTileId;
    workspaces.push(item);
  }
  if (!workspaces.length) throw new Error("알 수 없는 형식입니다");
  const active = workspaces.find((w) => w.id === obj!.activeWorkspaceId) ?? workspaces[0];
  return { version: 1, activeWorkspaceId: active.id, workspaces };
}

function readLegacy(): Tree {
  try {
    const raw = localStorage.getItem(LEGACY_KEY);
    return raw ? readTree(JSON.parse(raw)) : null;
  } catch {
    return null;
  }
}

const newWorkspaceId = () => "ws-" + crypto.randomUUID().slice(0, 8);
/** False for the names Sietch gives on its own. */
const isNamed = (w: SpaceWorkspaceItem) => !/^(기본|워크스페이스 \d+)$/.test(w.name);
const activeOf = (data: Data) => data.workspaces.find((w) => w.id === data.activeWorkspaceId) ?? data.workspaces[0];
/** A zoom target must be a live tile, or every pane would be hidden. */
export const zoomOf = (w: SpaceWorkspaceItem | null) => (w?.zoomTileId && has(w.tree, w.zoomTileId) ? w.zoomTileId : null);
const has = (tree: Tree, id: string) => leaves(tree).some((l) => l.id === id);
const patchWorkspace = (data: Data, id: string, fn: (w: SpaceWorkspaceItem) => SpaceWorkspaceItem): Data => {
  let changed = false;
  const workspaces = data.workspaces.map((w) => {
    if (w.id !== id) return w;
    const next = fn(w);
    changed ||= next !== w;
    return next;
  });
  return changed ? { ...data, workspaces } : data;
};

// ------------------------------------------------------------------ popped-out tiles

/** Where a popped-out tile came from. While `after` is still the tree, `before` restores it exactly. */
type Home = { workspaceId: string; leaf: Leaf; before: Tree; after: Tree };
type Popped = { id: string; panelId: string; homes: Home[] };

function withdraw(data: Data, id: string): { data: Data; homes: Home[] } {
  const homes: Home[] = [];
  const workspaces = data.workspaces.map((w) => {
    const item = leaves(w.tree).find((l) => l.id === id);
    if (!item) return w;
    const after = removeTile(w.tree, id);
    homes.push({ workspaceId: w.id, leaf: item, before: w.tree, after });
    return { ...w, tree: after, zoomTileId: null };
  });
  return { data: homes.length ? { ...data, workspaces } : data, homes };
}
const giveBack = (data: Data, { homes }: Popped, w = 1600, h = 1000) =>
  homes.reduce(
    (next, home) =>
      patchWorkspace(next, home.workspaceId, (ws) => ({
        ...ws,
        tree: ws.tree === home.after ? home.before : insertDwindle(ws.tree, undefined, home.leaf, w, h),
      })),
    data,
  );

// ------------------------------------------------------------------ scratchpad

export type ScratchpadItem = { id: string; panelId: string };
/** Tiles parked over the layout. A tile is either in a workspace, in its own window, or here. */
export type Scratchpad = { open: boolean; items: ScratchpadItem[]; activeId: string | null };
const scratchpadKey = (dir: string) => "sietch:scratchpad:" + dir;

/** `taken` tiles already live elsewhere. The scratchpad always starts closed. */
function readScratchpad(dir: string, taken: Set<string>): Scratchpad {
  const items: ScratchpadItem[] = [];
  let activeId: string | null = null;
  try {
    const raw = JSON.parse(localStorage.getItem(scratchpadKey(dir)) ?? "null");
    for (const entry of Array.isArray(raw?.items) ? raw.items : []) {
      const { id, panelId } = entry ?? {};
      const valid = id === panelId ? isPanel(id) || isSubagentPanel(id) : isInstanceId(id) && isPluginPanel(panelId);
      if (valid && !taken.has(id) && !items.some((i) => i.id === id)) items.push({ id, panelId });
    }
    activeId = items.find((i) => i.id === raw?.activeId)?.id ?? null;
  } catch {
    // Unreadable entries only lose their parking spot.
  }
  return { open: false, items, activeId: activeId ?? items[0]?.id ?? null };
}
function saveScratchpad(dir: string, { items, activeId }: Scratchpad) {
  try {
    if (items.length) localStorage.setItem(scratchpadKey(dir), JSON.stringify({ items, activeId }));
    else localStorage.removeItem(scratchpadKey(dir));
  } catch {
    // Storage is full or blocked. The scratchpad still works until the window closes.
  }
}
/** Drops an item. Its neighbour becomes active. */
function unpark(pad: Scratchpad, id: string): Scratchpad {
  const at = pad.items.findIndex((i) => i.id === id);
  if (at < 0) return pad;
  const items = pad.items.filter((i) => i.id !== id);
  return { ...pad, items, activeId: pad.activeId === id ? (items[at] ?? items[at - 1])?.id ?? null : pad.activeId };
}

// ------------------------------------------------------------------ dock state

interface DockState {
  dir?: string;
  /** Stays on the previous Space until the next one's layout is read, then swaps in one step. */
  data: Data | null;
  /** False when workspaces.json could not be read. It must not be overwritten then. */
  savable: boolean;
  /** Workspace ids, most recently used first. */
  recent: string[];
  popped: Popped[];
  scratchpad: Scratchpad;
}
type Save = { dir: string; data: Data; json: string; timer: number };

export function useDock(hostId: string, spaceDir: string | undefined, toast: (msg: string, kind?: "error") => void, session: AgentSession, panelsReady: boolean) {
  const [state, setState] = useState<DockState>({ data: null, savable: false, recent: [], popped: [], scratchpad: { open: false, items: [], activeId: null } });
  // Callbacks run between renders (IPC events, awaits), so they read and write through this ref.
  const latest = useRef(state);
  function commit(next: DockState) {
    const { dir, scratchpad } = latest.current;
    if (next.dir && next.dir === dir && next.scratchpad !== scratchpad) saveScratchpad(next.dir, next.scratchpad);
    latest.current = next;
    setState(next);
  }
  const hostApi = apiFor(hostId);
  /** Every layout in here is filed under this. Only backend calls take the bare path. */
  const key = spaceDir && spaceKey(hostId, spaceDir);
  const dirRef = useRef(key);
  dirRef.current = key;
  /** How to save a layout, also after the app moved to another host. */
  const savers = useRef(new Map<string, (data: Data) => Promise<void>>());
  const [overview, setOverview] = useState(false);
  const [palette, setPalette] = useState(false);
  /** The last workspace switch: tiles slide in from this side (-1 left, 1 right). */
  const slide = useRef({ side: 0, at: -Infinity });
  const stage = useRef<HTMLDivElement>(null);
  const [stageSize, setStageSize] = useState({ w: 0, h: 0 });
  const error = (e: unknown) => toast(errorText(e), "error");

  // ---------------------------------------------------------------- persistence

  const pending = useRef<Save | null>(null);
  const saved = useRef(new Map<string, string>());
  /** Layouts of the Spaces visited so far, so returning to one never waits for the disk. */
  const cache = useRef(new Map<string, Data>());
  const writes = useRef<Promise<void>>(Promise.resolve());
  const legacyOwner = useRef<string | undefined>(undefined);
  function flush() {
    const job = pending.current;
    if (!job) return;
    clearTimeout(job.timer);
    pending.current = null;
    const { dir, data, json } = job;
    if (saved.current.get(dir) === json) return;
    saved.current.set(dir, json);
    writes.current = writes.current
      .then(() => savers.current.get(dir)?.(data))
      .then(() => {
        if (legacyOwner.current === dir) localStorage.removeItem(LEGACY_KEY);
      })
      .catch((e) => {
        if (saved.current.get(dir) === json) saved.current.delete(dir);
        toast("워크스페이스를 저장하지 못했습니다: " + errorText(e), "error");
      });
  }
  // Declared before the loader, so a change made just before switching Spaces is queued for the old Space.
  useEffect(() => {
    const { dir, data, savable, popped } = state;
    if (!dir || !data || !savable) return;
    // Popped-out tiles are saved in their slots. The windows do not survive a restart.
    const settled = popped.reduceRight((next, p) => giveBack(next, p), data);
    cache.current.set(dir, settled);
    const json = JSON.stringify(settled);
    if (pending.current && pending.current.dir !== dir) flush();
    if (json === (pending.current?.json ?? saved.current.get(dir))) return;
    clearTimeout(pending.current?.timer);
    pending.current = { dir, data: settled, json, timer: window.setTimeout(flush, SAVE_DELAY) };
  }, [state]);
  useEffect(() => {
    window.addEventListener("beforeunload", flush);
    return () => {
      window.removeEventListener("beforeunload", flush);
      flush();
    };
  }, []);

  const loadVersion = useRef(0);
  // A layout effect, so a visited Space swaps in before the browser paints.
  useLayoutEffect(() => {
    const version = ++loadVersion.current;
    flush();
    setOverview(false);
    if (!spaceDir || !key) return;
    savers.current.set(key, (data) => hostApi.saveWorkspaces(spaceDir, data));
    function swap(dir: string, data: Data, savable: boolean) {
      // Pop-out windows follow the active Space, so their tiles stay out of the new layout too.
      const popped = latest.current.popped.map((p) => {
        const taken = withdraw(data, p.id);
        data = taken.data;
        return { ...p, homes: taken.homes };
      });
      const taken = new Set([...data.workspaces.flatMap((w) => leaves(w.tree).map((l) => l.id)), ...popped.map((p) => p.id)]);
      commit({ dir, data, savable, recent: [data.activeWorkspaceId], popped, scratchpad: readScratchpad(dir, taken) });
    }
    const known = cache.current.get(key);
    if (known) swap(key, known, true);
    else
      void (async () => {
        let data: Data | null = null;
        let savable = true;
        try {
          await writes.current;
          const raw = await hostApi.getWorkspaces(spaceDir);
          if (raw) data = readWorkspaces(raw);
        } catch (e) {
          savable = false;
          if (version === loadVersion.current)
            toast("워크스페이스를 불러오지 못해 이번 변경은 저장되지 않습니다: " + errorText(e), "error");
        }
        if (version !== loadVersion.current) return;
        if (data) saved.current.set(key, JSON.stringify(data));
        else {
          saved.current.delete(key);
          const legacy = savable && hostId === LOCAL_HOST_ID ? readLegacy() : null;
          if (legacy) legacyOwner.current = key;
          const id = newWorkspaceId();
          data = { version: 1, activeWorkspaceId: id, workspaces: [{ id, name: "기본", tree: legacy ?? preset() }] };
        }
        swap(key, data, savable);
      })();
    return () => {
      loadVersion.current++;
    };
  }, [key]);

  // ---------------------------------------------------------------- derived view

  /** False while the shown layout still belongs to the previous Space. It is displayed but not editable then. */
  const ready = !!state.data && !!key && state.dir === key;
  const current = ready ? state.data : null;
  const workspaces = state.data?.workspaces ?? [];
  const workspace = state.data ? activeOf(state.data) : null;
  const tree = workspace?.tree ?? null;
  const visible = leaves(tree).map((l) => l.id);
  const selected = workspace?.selectedTileId;
  const focused = selected && visible.includes(selected) ? selected : visible[0];
  const zoom = zoomOf(workspace);
  /** Active workspace first, then by recent use. */
  const stack = [...new Set([workspace?.id, ...state.recent, ...workspaces.map((w) => w.id)])].flatMap(
    (id) => workspaces.find((w) => w.id === id) ?? [],
  );
  const popped = state.popped;
  const scratchpad = state.scratchpad;

  // ---------------------------------------------------------------- edits

  /** Null while a Space is loading, which turns every edit into a no-op. */
  const live = () => {
    const s = latest.current;
    return s.dir === dirRef.current ? s.data : null;
  };
  function edit(fn: (data: Data) => Data) {
    const data = live();
    const next = data && fn(data);
    if (next && next !== data) commit({ ...latest.current, data: next });
  }
  const editActive = (fn: (w: SpaceWorkspaceItem) => SpaceWorkspaceItem) => edit((d) => patchWorkspace(d, d.activeWorkspaceId, fn));
  const setTree = (next: Tree | ((tree: Tree) => Tree)) =>
    editActive((w) => {
      const value = typeof next === "function" ? next(w.tree) : next;
      return value === w.tree ? w : { ...w, tree: value };
    });
  const setZoom = (id: string | null) => editActive((w) => ((w.zoomTileId ?? null) === id ? w : { ...w, zoomTileId: id }));
  const area = () => ({
    w: stageSize.w || stage.current?.clientWidth || innerWidth,
    h: stageSize.h || stage.current?.clientHeight || innerHeight,
  });

  const reconciled = useRef(new Set<string>());
  useEffect(() => {
    // Ensuring tiles before sessions.json loads would mint blank sessions that shadow saved chats.
    if (!key || !current || !session.hydrated) return;
    if (!reconciled.current.has(key)) {
      reconciled.current.add(key);
      const next = reconcileTiles(current, session, new Set([...popped, ...scratchpad.items].map((p) => p.id)));
      if (next) {
        edit(() => next.data);
        if (session.id !== next.id) void session.select(next.id);
        return;
      }
    }
    const ids = [...current.workspaces.flatMap((w) => leaves(w.tree).map((l) => l.id)), ...[...popped, ...scratchpad.items].map((p) => p.id)];
    for (const id of ids) if (isAgentId(id)) session.ensure(id);
  }, [state, key, session.ensure, session.hydrated]);
  useEffect(() => {
    if (!panelsReady || !current) return;
    for (const { id, panelId } of scratchpad.items)
      if (isPluginPanel(panelId) && !panelSpecs.has(panelId)) setScratchpad((pad) => unpark(pad, id));
    const stale = (l: Leaf) => leafPanelId(l).startsWith("plugin:") && !panelSpecs.has(leafPanelId(l));
    if (!current.workspaces.some((w) => leaves(w.tree).some(stale))) return;
    edit((d) => ({
      ...d,
      workspaces: d.workspaces.map((w) => {
        const gone = leaves(w.tree).filter(stale);
        return gone.length ? { ...w, tree: gone.reduce<Tree>((t, l) => removeTile(t, l.id), w.tree) } : w;
      }),
    }));
  });

  function select(id: string) {
    if (!live()) return;
    editActive((w) => {
      if (!has(w.tree, id)) return w;
      const zoomTileId = w.zoomTileId === id ? id : null;
      return w.selectedTileId === id && (w.zoomTileId ?? null) === zoomTileId ? w : { ...w, selectedTileId: id, zoomTileId };
    });
    if (isAgentId(id) && session.id !== id) void session.select(id);
  }
  /** Moves keyboard focus to the selected tile, also after its workspace was switched in. */
  function focusStage() {
    requestAnimationFrame(() => {
      const data = live();
      if (!data) return;
      const w = activeOf(data);
      const id = w.selectedTileId && has(w.tree, w.selectedTileId) ? w.selectedTileId : leaves(w.tree)[0]?.id;
      const target = id && stage.current?.querySelector<HTMLElement>(`[data-tile="${id}"] ${isTerminalId(id) ? "textarea" : "> header"}`);
      (target || stage.current)?.focus({ preventScroll: true });
    });
  }
  function open(tile: string | Leaf, target = focused) {
    const item = typeof tile === "string" ? leaf(tile) : tile;
    if (isAgentId(item.id)) session.ensure(item.id);
    const { w, h } = area();
    // A parked tile moves back into the layout.
    setScratchpad((pad) => unpark(pad, item.id));
    lowerScratchpad();
    setTree((t) => insertDwindle(t, target, item, w, h));
    select(item.id);
  }
  function activate(id: string) {
    const data = live();
    setOverview(false);
    lowerScratchpad();
    if (!data?.workspaces.some((w) => w.id === id)) return;
    const s = latest.current;
    if (data.activeWorkspaceId === id) return focusStage();
    const at = (target: string) => data.workspaces.findIndex((w) => w.id === target);
    // The overview zooms into the target instead of sliding.
    slide.current = overview ? { side: 0, at: -Infinity } : { side: Math.sign(at(id) - at(data.activeWorkspaceId)), at: performance.now() };
    commit({ ...s, data: { ...data, activeWorkspaceId: id }, recent: [id, ...s.recent.filter((r) => r !== id)] });
    focusStage();
  }
  /** Finds a tile on the active workspace first, then on the most recently used one. */
  function locate(match: (l: Leaf) => boolean) {
    const data = live();
    if (!data) return;
    const order = [data.activeWorkspaceId, ...latest.current.recent, ...data.workspaces.map((w) => w.id)];
    for (const id of order) {
      const w = data.workspaces.find((x) => x.id === id);
      const found = leaves(w?.tree ?? null).filter(match);
      if (w && found.length) return { workspaceId: w.id, tile: found.find((l) => l.id === w.selectedTileId) ?? found[0] };
    }
  }
  /** Shows a tile wherever it lives. False when it is in its own window. */
  function focus(id: string) {
    if (latest.current.popped.some((p) => p.id === id)) return false;
    if (isParked(id)) {
      selectScratchpadItem(id);
      return true;
    }
    const found = locate((l) => l.id === id);
    if (!found) open(id);
    else {
      lowerScratchpad();
      if (found.workspaceId !== live()!.activeWorkspaceId) activate(found.workspaceId);
      select(id);
    }
    return true;
  }
  /** Brings up any tile of a panel, opening one if needed. Returns its tile id. */
  function reveal(panelId: string) {
    const id =
      locate((l) => leafPanelId(l) === panelId)?.tile.id ??
      [...latest.current.scratchpad.items, ...latest.current.popped].find((p) => p.panelId === panelId)?.id ??
      panelId;
    if (!focus(id)) void restore(id);
    return id;
  }
  function hide(id: string) {
    if (isParked(id)) return closeScratchpadItem(id);
    setTree((t) => removeTile(t, id));
    setZoom(null);
  }
  function mark(id: string, panelId: string, away: boolean) {
    const s = latest.current;
    // Between Spaces this still edits the layout on screen, which keeps the previous Space's slots intact.
    const data = s.data;
    const entry = s.popped.find((p) => p.id === id);
    if (away) {
      if (entry) return;
      const taken = data ? withdraw(data, id) : { data, homes: [] };
      commit({ ...s, data: taken.data, popped: [...s.popped, { id, panelId, homes: taken.homes }], scratchpad: unpark(s.scratchpad, id) });
      return;
    }
    if (!entry) return;
    const { w, h } = area();
    const homes = entry.homes.filter((home) => data?.workspaces.some((x) => x.id === home.workspaceId));
    commit({ ...s, data: data ? giveBack(data, { ...entry, homes }, w, h) : s.data, popped: s.popped.filter((p) => p !== entry) });
    if (data && !homes.length) open(id === panelId ? id : leaf(id, { panelId }));
    else select(id);
  }
  /** Puts a popped-out tile where it was dropped. `target` is null on an empty workspace. */
  function redock(id: string, panelId: string, target: string | null, side: Direction) {
    const s = latest.current;
    const data = live();
    const entry = s.popped.find((p) => p.id === id);
    if (!data) return mark(id, panelId, false);
    const { w, h } = area();
    const elsewhere = entry?.homes.filter((home) => home.workspaceId !== data.activeWorkspaceId) ?? [];
    const item = id === panelId ? leaf(id) : leaf(id, { panelId });
    commit({
      ...s,
      popped: s.popped.filter((p) => p !== entry),
      data: patchWorkspace(giveBack(data, { id, panelId, homes: elsewhere }, w, h), data.activeWorkspaceId, (ws) => ({
        ...ws,
        zoomTileId: null,
        tree: target && has(ws.tree, target) ? insertBeside(ws.tree, item, target, side) : insertDwindle(ws.tree, undefined, item, w, h),
      })),
    });
    if (isAgentId(id)) session.ensure(id);
    select(id);
  }
  const markRef = useRef(mark);
  markRef.current = mark;
  useEffect(() => {
    if (!isTauri || !spaceDir) return;
    let alive = true;
    const off = onPanelWindow(({ panelId, instanceId, open }) => {
      if (alive && isPanel(panelId)) markRef.current(instanceId ?? panelId, panelId, open);
    });
    return () => {
      alive = false;
      void off.then((f) => f());
    };
  }, [spaceDir]);
  const instanceOf = (id: string, panelId: string) => (id === panelId ? undefined : id);
  const panelOf = (id: string) => {
    for (const w of workspaces) for (const l of leaves(w.tree)) if (l.id === id) return leafPanelId(l);
    return [...popped, ...scratchpad.items].find((p) => p.id === id)?.panelId ?? id;
  };
  async function detach(id: string, position: { width: number; height: number; x: number; y: number }) {
    if (!isTauri) return toast("별도 창은 데스크톱 앱에서 열 수 있습니다");
    if (!spaceDir) return;
    const panelId = panelOf(id);
    try {
      await api.openPanelWindow({ panelId, instanceId: instanceOf(id, panelId), title: tileTitle({ id, panelId }), spaceDir, ...position });
      mark(id, panelId, true);
    } catch (e) {
      error(e);
    }
  }
  /** Closes the tile's window and puts it back in its slot. */
  async function bringBack(entry: Popped) {
    await api.closePanelWindow(entry.panelId, instanceOf(entry.id, entry.panelId));
    markRef.current(entry.id, entry.panelId, false);
  }
  async function restore(id: string) {
    const entry = latest.current.popped.find((p) => p.id === id);
    if (!entry) return open(id);
    try {
      await bringBack(entry);
      focus(id);
    } catch (e) {
      error(e);
    }
  }
  /** The latest conversation that is neither on the active workspace, in its own window, nor parked. */
  function closedSession(except?: string) {
    const data = live();
    if (!data) return;
    const { popped, scratchpad } = latest.current;
    const shown = new Set([...leaves(activeOf(data).tree), ...popped, ...scratchpad.items].map((p) => p.id));
    return byRecency(session.sessions).find((s) => s.id !== except && !shown.has(s.id))?.id;
  }
  async function createSession(from?: string) {
    const { provider, acpProviderId } = session.get(from ?? "") ?? session;
    const id = await session.create(provider, acpProviderId);
    if (!id) toast("대화 기록을 불러오는 중입니다. 잠시 후 다시 시도하세요");
    return id && dirRef.current === key ? id : null;
  }
  /** Opens an agent tile: the latest closed conversation, or a new one when all are on screen. */
  async function add(target = focused) {
    const id = (session.hydrated && closedSession()) || (await createSession(target));
    if (id) open(id, target);
  }
  /** Shows another conversation in this agent tile. One already on screen is focused instead. */
  function switchSession(tileId: string, id: string) {
    const data = live();
    if (!data || tileId === id) return;
    if (latest.current.popped.some((p) => p.id === id)) {
      if (spaceDir) void api.openPanelWindow({ panelId: id, title: panelTitle(id), spaceDir }).catch(error);
      return;
    }
    if (isParked(id)) return selectScratchpadItem(id);
    if (isParked(tileId)) {
      edit((d) => withdraw(d, id).data);
      setScratchpad((pad) => ({
        ...pad,
        items: pad.items.map((i) => (i.id === tileId ? { id, panelId: id } : i)),
        activeId: pad.activeId === tileId ? id : pad.activeId,
      }));
    } else if (!has(activeOf(data).tree, id)) editActive((w) => rebind(w, tileId, id));
    select(id);
  }
  async function newSession(tileId: string) {
    const id = await createSession(tileId);
    if (id) switchSession(tileId, id);
  }
  /** Deletes a conversation for good. The tile showing it moves on to another one, other tiles of it close. */
  async function removeSession(tileId: string, id: string) {
    const entry = latest.current.popped.find((p) => p.id === id);
    try {
      if (entry) await bringBack(entry);
    } catch (e) {
      return error(e);
    }
    const next = id === tileId ? closedSession(id) ?? (await createSession(tileId)) : null;
    if ((id === tileId && !next) || dirRef.current !== key) return;
    // Layouts first: a tile left behind would bring the session back as an empty one.
    if (next) switchSession(tileId, next);
    edit((d) => ({
      ...d,
      workspaces: d.workspaces.map((w) => (has(w.tree, id) ? { ...w, tree: removeTile(w.tree, id) } : w)),
    }));
    setScratchpad((pad) => unpark(pad, id));
    void session.remove(id);
  }
  const usedIds = () =>
    new Set(
      [...(live()?.workspaces ?? []).flatMap((w) => leaves(w.tree)), ...latest.current.popped, ...latest.current.scratchpad.items].map((p) => p.id),
    );
  /** An unused tile id for a plugin panel. */
  function freeInstance(panelId: string): Leaf {
    const used = usedIds();
    if (!used.has(panelId)) return leaf(panelId);
    const base = panelId.slice("plugin:".length).replace(":", "-");
    let n = 2;
    while (used.has(`${base}-${n}`)) n++;
    return leaf(`${base}-${n}`, { panelId });
  }
  function freeTerminal() {
    const used = usedIds();
    let n = 1;
    while (used.has(`terminal-${n}`)) n++;
    return `terminal-${n}`;
  }
  function addTerminal(target = focused) {
    open(freeTerminal(), target);
    focusStage();
  }

  // ---------------------------------------------------------------- scratchpad

  function setScratchpad(fn: (pad: Scratchpad) => Scratchpad) {
    if (!live()) return;
    const s = latest.current;
    const next = fn(s.scratchpad);
    if (next !== s.scratchpad) commit({ ...s, scratchpad: next });
  }
  const isParked = (id: string) => latest.current.scratchpad.items.some((i) => i.id === id);
  /** Hides the scratchpad to show something below it. Focus goes there, not back. */
  const lowerScratchpad = () => setScratchpad((pad) => (pad.open ? { ...pad, open: false } : pad));
  /** What had keyboard focus in the layout before the scratchpad covered it. */
  const returnFocus = useRef<Element | null>(null);
  function raise() {
    if (!latest.current.scratchpad.open) returnFocus.current = document.activeElement;
    setOverview(false);
  }
  function toggleScratchpad(next = !latest.current.scratchpad.open) {
    if (!live() || next === latest.current.scratchpad.open) return;
    if (next) raise();
    setScratchpad((pad) => ({ ...pad, open: next }));
    if (next) return;
    const el = returnFocus.current;
    requestAnimationFrame(() => {
      if (latest.current.scratchpad.open) return;
      if (el instanceof HTMLElement && stage.current?.contains(el) && !el.closest("[data-scratchpad]")) {
        el.focus({ preventScroll: true });
        if (document.activeElement === el) return;
      }
      focusStage();
    });
  }
  function selectScratchpadItem(id: string) {
    if (!live() || !isParked(id)) return;
    raise();
    setScratchpad((pad) => (pad.open && pad.activeId === id ? pad : { ...pad, open: true, activeId: id }));
    if (isAgentId(id) && session.id !== id) void session.select(id);
  }
  /** Takes a tile out of every workspace and shows it in the scratchpad. */
  function park(item: ScratchpadItem) {
    const data = live();
    if (!data) return;
    const s = latest.current;
    raise();
    if (isAgentId(item.id)) session.ensure(item.id);
    // One step, so the tile keeps its element and nothing inside it restarts.
    commit({ ...s, data: withdraw(data, item.id).data, scratchpad: { ...s.scratchpad, items: [...s.scratchpad.items.filter((i) => i.id !== item.id), item] } });
    selectScratchpadItem(item.id);
  }
  /** `panelId` is a panel, "terminal" or "agent". Shows a parked one if there is any, unless `fresh`. */
  async function openInScratchpad(panelId: string, fresh = false) {
    if (!live()) return;
    const matches = ({ id, panelId: shown }: ScratchpadItem) =>
      panelId === "terminal" ? isTerminalId(id) : panelId === "agent" ? isAgentId(id) : shown === panelId;
    const { items, activeId } = latest.current.scratchpad;
    const parked = items.find((i) => i.id === activeId && matches(i)) ?? items.find(matches);
    if (parked && !fresh) return selectScratchpadItem(parked.id);
    if (panelId === "agent") {
      const used = usedIds();
      const closed = session.hydrated && byRecency(session.sessions).find((s) => !used.has(s.id))?.id;
      const id = closed || (await createSession(focused));
      if (id) park({ id, panelId: id });
    } else if (panelId === "terminal") {
      const id = freeTerminal();
      park({ id, panelId: id });
    } else if (panelId === "canvas") {
      const entry = latest.current.popped.find((p) => p.id === panelId);
      try {
        if (entry) await bringBack(entry);
        park({ id: panelId, panelId });
      } catch (e) {
        error(e);
      }
    } else if (panelSpecs.has(panelId)) park({ id: freeInstance(panelId).id, panelId });
  }
  /** Parks a tile of the active workspace. The canvas stays when it is the only one. */
  function sendToScratchpad(tileId = focused) {
    const data = live();
    const tiles = data ? leaves(activeOf(data).tree) : [];
    const tile = tiles.find((l) => l.id === tileId);
    if (!tile) return;
    if (tile.id === "canvas" && tiles.length < 2) return toast("캔버스만 남았을 때는 스크래치패드로 보낼 수 없습니다");
    park({ id: tile.id, panelId: leafPanelId(tile) });
  }
  function dockFromScratchpad(id: string) {
    const item = latest.current.scratchpad.items.find((i) => i.id === id);
    if (!item || !live()) return;
    open(item.id === item.panelId ? item.id : leaf(item.id, { panelId: item.panelId }));
    focusStage();
  }
  const closeScratchpadItem = (id: string) => setScratchpad((pad) => unpark(pad, id));

  // ---------------------------------------------------------------- workspaces

  function freeName(taken: string[]) {
    let n = taken.length + 1;
    while (taken.includes(`워크스페이스 ${n}`)) n++;
    return `워크스페이스 ${n}`;
  }
  function createWorkspace() {
    const id = newWorkspaceId();
    edit((d) => ({ ...d, workspaces: [...d.workspaces, { id, name: freeName(d.workspaces.map((w) => w.name)), tree: null }] }));
    activate(id);
  }
  const renameWorkspace = (id: string, name: string) =>
    edit((d) => patchWorkspace(d, id, (w) => (name.trim() && name.trim() !== w.name ? { ...w, name: name.trim() } : w)));
  function deleteWorkspace(id: string) {
    const data = live();
    if (!data || data.workspaces.length < 2) return;
    const s = latest.current;
    const rest = data.workspaces.filter((w) => w.id !== id);
    if (rest.length === data.workspaces.length) return;
    const recent = s.recent.filter((r) => r !== id);
    const at = data.workspaces.findIndex((w) => w.id === id);
    const activeWorkspaceId = data.activeWorkspaceId !== id ? data.activeWorkspaceId : recent[0] ?? rest[Math.max(0, at - 1)].id;
    commit({ ...s, recent: [activeWorkspaceId, ...recent.filter((r) => r !== activeWorkspaceId)], data: { ...data, activeWorkspaceId, workspaces: rest } });
  }

  // ---------------------------------------------------------------- top bar

  function openPanel(panelId: string) {
    if (popped.some((p) => p.id === panelId)) void restore(panelId);
    else if (visible.includes(panelId) || isParked(panelId)) open(freeInstance(panelId));
    else open(panelId);
  }
  // Alt+1..9 reaches nine workspaces. Later ones appear here only while active.
  const pills = workspaces.map((w, i) => ({ w, i })).filter(({ w, i }) => i < 9 || w === workspace);
  const switcher = state.data && (
    <div role="group" aria-label="워크스페이스 전환" data-tauri-drag-region="false"
      className="workspace-switcher flex items-center gap-0.5 rounded-full border-[0.5px] border-line-2 bg-base/80 p-[2px]">
      {pills.map(({ w, i }) => (
        <button
          key={w.id}
          data-tauri-drag-region="false"
          title={w.name + (i < 9 ? ` (Alt+${i + 1})` : "")}
          aria-label={w.name}
          aria-pressed={w === workspace}
          onClick={() => activate(w.id)}
          className={`workspace-pill inline-flex h-[22px] min-w-[22px] items-center justify-center rounded-full border-[0.5px] px-1 text-[11.5px] tabular-nums ${w === workspace ? "border-accent/60 bg-hover text-fg" : "border-transparent text-fg-muted hover:bg-hover hover:text-fg"}`}
        >
          {i + 1}
          {w === workspace && isNamed(w) && <span className="ml-1 max-w-[120px] truncate max-lg:hidden">· {w.name}</span>}
        </button>
      ))}
    </div>
  );
  const menu = state.data && (
    <>
      <AddTileMenu
        base={[
          ...(visible.includes("canvas") ? [] : [{ title: "캔버스", icon: Images, add: () => void restore("canvas") }]),
          { title: "에이전트", icon: Bot, add: () => void add() },
          { title: "터미널", icon: Terminal, add: () => addTerminal() },
        ]}
        openPanel={openPanel}
      />
      <button className="icon-btn" title="커맨드 팔레트 (Ctrl+K)" aria-haspopup="dialog" onClick={() => setPalette(true)}>
        <Search size={15} />
      </button>
      <button
        className={"icon-btn" + (overview ? " is-active" : "")}
        title="오버뷰 (Alt+`)"
        aria-pressed={overview}
        onClick={() => toggleOverview()}
      >
        <LayoutGrid size={16} />
      </button>
      <button
        className={"icon-btn relative" + (scratchpad.open ? " is-active" : "")}
        title="스크래치패드 (Alt+S)"
        aria-label={"스크래치패드" + (scratchpad.items.length ? `, 패널 ${scratchpad.items.length}개` : "")}
        aria-pressed={scratchpad.open}
        onClick={() => toggleScratchpad()}
      >
        <PictureInPicture2 size={16} />
        {scratchpad.items.length > 0 && (
          <span aria-hidden className="absolute top-[1px] right-[1px] grid h-[12px] min-w-[12px] place-items-center rounded-full bg-layer-3 px-[3px] text-[9px] leading-none text-fg tabular-nums">
            {scratchpad.items.length}
          </span>
        )}
      </button>
    </>
  );
  function toggleOverview(next = !overview) {
    if (next) lowerScratchpad();
    setOverview(next);
    if (!next) focusStage();
  }

  return {
    dir: state.dir,
    ready,
    /** False only until the first layout of this window is read. */
    shown: !!state.data,
    slide,
    workspaces,
    workspace,
    stack,
    tree,
    setTree,
    stage,
    stageSize,
    setStageSize,
    visible,
    focused,
    zoom,
    setZoom,
    popped,
    overview,
    toggleOverview,
    switcher,
    menu,
    isTileVisible: (id: string) =>
      scratchpad.items.some((i) => i.id === id) ? scratchpad.open && scratchpad.activeId === id : visible.includes(id) && (!zoom || zoom === id),
    palette,
    setPalette,
    scratchpad,
    toggleScratchpad,
    openInScratchpad,
    sendToScratchpad,
    dockFromScratchpad,
    closeScratchpadItem,
    selectScratchpadItem,
    openPanel,
    addTerminal,
    panelOf,
    select,
    focus,
    reveal,
    open,
    add,
    switchSession,
    newSession,
    removeSession,
    redock,
    detach,
    hide,
    restore,
    activate,
    createWorkspace,
    renameWorkspace,
    deleteWorkspace,
    focusStage,
  };
}
export type Dock = ReturnType<typeof useDock>;

/** Points a tile at another session, keeping its place, selection and zoom. */
function rebind(w: SpaceWorkspaceItem, from: string, to: string): SpaceWorkspaceItem {
  if (!w.tree || !has(w.tree, from)) return w;
  const swap = <T,>(value: T) => (value === from ? to : value);
  return { ...w, tree: renameLeaf(w.tree, from, to), selectedTileId: swap(w.selectedTileId), zoomTileId: swap(w.zoomTileId) };
}

/**
 * The saved tile layout and sessions.json are stored separately, so a layout can point at an
 * empty `agent-2` while the conversation lives in `agent-1`. When no agent tile of the Space shows a
 * conversation, swap the first empty one here for the Space's active (or latest) populated chat.
 */
function reconcileTiles(data: Data, session: AgentSession, popped: Set<string>): { data: Data; id: string } | null {
  const agents = data.workspaces.flatMap((w) => leaves(w.tree).map((l) => l.id)).filter(isAgentId);
  if (agents.some((id) => session.get(id)?.turns.length)) return null;
  const active = activeOf(data);
  const from = leaves(active.tree).find((l) => isAgentId(l.id))?.id;
  const candidates = session.sessions.filter((s) => s.turns.length && !popped.has(s.id));
  const id = (candidates.find((s) => s.id === session.activeSessionId) ?? candidates.at(-1))?.id;
  if (!from || !id) return null;
  const workspaces = data.workspaces.map((w) => {
    if (!w.tree || !has(w.tree, from)) return w;
    const next = rebind(w, from, id);
    return w === active ? { ...next, selectedTileId: id } : next;
  });
  return { data: { ...data, workspaces }, id };
}

// ------------------------------------------------------------------ stage

/** xterm reads keys through a hidden textarea. The tiling shortcuts still apply there. */
const isEditable = (t: EventTarget | null) =>
  t instanceof HTMLElement && !t.closest(".xterm") && (t.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(t.tagName));

/** From this many plugin panels on, the add menu gets a search field. */
const PANEL_SEARCH_MIN = 3;

function AddTileMenu({ base, openPanel }: { base: { title: string; icon: typeof Bot; add: () => void }[]; openPanel: (panelId: string) => void }) {
  const [query, setQuery] = useState("");
  const q = query.trim().toLowerCase();
  const matches = (...names: string[]) => names.some((name) => name.toLowerCase().includes(q));
  const panels = [...panelSpecs.values()];
  const groups = [
    { label: "기본 타일", items: base.filter((t) => matches(t.title)).map((t) => ({ key: t.title, ...t })) },
    {
      label: "플러그인 패널",
      items: panels.filter((p) => matches(p.title, p.pluginId)).map((p) => ({ key: p.id, title: p.title, icon: Puzzle, add: () => openPanel(p.id) })),
    },
  ].filter((g) => g.items.length);
  return (
    <Menu below title="타일 추가" trigger={<Plus size={16} />} popoverClassName="picker-split" onClose={() => setQuery("")}>
      {panels.length >= PANEL_SEARCH_MIN && (
        <input
          aria-label="패널 검색"
          placeholder="패널 검색…"
          spellCheck={false}
          value={query}
          className="field mb-1 h-[28px]! shrink-0 border-[0.5px]! px-2! text-[12.5px]!"
          onClick={(e) => e.stopPropagation()}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            // Enter opens the first match. The click also closes the menu.
            if (e.key !== "Enter" || e.nativeEvent.isComposing || !q) return;
            e.preventDefault();
            e.currentTarget.parentElement?.querySelector<HTMLButtonElement>(".menu-item")?.click();
          }}
        />
      )}
      <div className="scroll-thin max-h-[340px] min-h-0 overflow-y-auto">
        {!groups.length && <p className="px-2.5 py-2 text-[12px] text-fg-muted">검색 결과 없음</p>}
        {groups.map((g, i) => (
          <div key={g.label} role="group" aria-label={g.label}>
            {i > 0 && <div className="menu-sep" />}
            <div className="px-2.5 pt-1.5 pb-1 text-[11.5px] text-fg-faint">{g.label}</div>
            {g.items.map(({ key, title, icon: Icon, add }) => (
              <button key={key} className="menu-item" onClick={add}>
                <Icon size={14} className="shrink-0" /><span className="min-w-0 truncate">{title}</span>
              </button>
            ))}
          </div>
        ))}
      </div>
    </Menu>
  );
}

const css = (v: Len) => `calc(${v.pct}% + ${v.px}px)`;
const style = (r: Rect) => ({ left: css(r.left), top: css(r.top), width: css(r.width), height: css(r.height) });
const directions: Record<string, Direction> = { ArrowLeft: "left", ArrowRight: "right", ArrowUp: "top", ArrowDown: "bottom" };
/** How far a point is outside the window. */
const outside = (x: number, y: number) => Math.max(-x, -y, x - innerWidth, y - innerHeight);
function zoneAt(x: number, y: number, w: number, h: number): Zone {
  if (Math.min(x / w, 1 - x / w, y / h, 1 - y / h) > 0.26) return "center";
  const distances = [x, w - x, y, h - y];
  return (["left", "right", "top", "bottom"] as const)[distances.indexOf(Math.min(...distances))];
}
type Drop = { target: string | null; side: Direction; box: Box };
/** The slot a dropped window would take, for a point relative to the stage. */
function dropAt(panes: Pane[], x: number, y: number, w: number, h: number): Drop {
  let best: Drop = { target: null, side: "right", box: { x: 0, y: 0, w, h } };
  let nearest = Infinity;
  for (const pane of panes) {
    const box = pixels(pane.rect, w, h);
    const u = Math.max(0, Math.min(box.w, x - box.x)),
      v = Math.max(0, Math.min(box.h, y - box.y));
    const distance = Math.hypot(x - box.x - u, y - box.y - v);
    if (distance >= nearest) continue;
    nearest = distance;
    const gaps = [u / box.w, 1 - u / box.w, v / box.h, 1 - v / box.h];
    const side = (["left", "right", "top", "bottom"] as const)[gaps.indexOf(Math.min(...gaps))];
    const half = side === "left" || side === "right" ? { w: (box.w - GAP) / 2, h: box.h } : { w: box.w, h: (box.h - GAP) / 2 };
    best = {
      target: pane.id,
      side,
      box: { x: side === "right" ? box.x + box.w - half.w : box.x, y: side === "bottom" ? box.y + box.h - half.h : box.y, ...half },
    };
  }
  return best;
}
type Props = {
  board: SpaceBoard;
  canvas: ReactNode;
  plugin: (id: string, visible: boolean) => ReactNode;
  onPreviewFile: (file: PreviewMediaFile) => void;
  onOpenSubagent: (runId: string) => void;
  onFocusArtifact: (id: string) => void;
  agent: (id: string, preview: Props["onPreviewFile"], open: Props["onOpenSubagent"]) => ReactNode;
  terminal: (id: string) => ReactNode;
  session: AgentSession;
  dock: Dock;
  enabled: boolean;
};
/** The title of an agent tile. Opens the list of this Space's conversations. A double click renames it. */
function SessionMenu({ id, session, dock }: { id: string; session: AgentSession; dock: Dock }) {
  const current = session.get(id);
  const [renaming, setRenaming] = useState<{ id: string; inList: boolean } | null>(null);
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set());
  const toggle = (chatId: string) =>
    setExpanded((prev) => {
      const next = new Set(prev);
      if (!next.delete(chatId)) next.add(chatId);
      return next;
    });
  const editor = (chat: Chat, className: string) => (
    <InlineEditor
      initial={chatTitle(chat)}
      placeholder="대화 이름"
      className={className}
      onDone={(title) => {
        setRenaming(null);
        if (title?.trim()) void session.rename(chat.id, title);
      }}
    />
  );
  if (current && renaming && !renaming.inList && renaming.id === id) return editor(current, "h-[24px]! w-[200px]! max-w-full text-[12.5px]!");
  return (
    <Menu
      below
      chevron
      title="대화 전환 · 더블클릭해서 이름 변경"
      onClose={() => setRenaming((r) => (r?.inList ? null : r))}
      className="agent-picker min-w-0 max-w-full px-2! text-[12.5px]! font-medium"
      trigger={<>
        {current?.running && <span aria-hidden className="pulse-dot size-1.5 shrink-0 rounded-full bg-fg-muted" />}
        <span className="truncate" onDoubleClick={() => setRenaming({ id, inList: false })}>{current ? chatTitle(current) : agentTitle(id)}</span>
      </>}
    >
      <button className={`menu-item focus-visible:ring-inset ${QUIET_FOCUS}`} onClick={() => void dock.newSession(id)}>
        <Plus size={14} className="shrink-0" />새 대화
      </button>
      <div className="menu-sep" />
      {byRecency(session.sessions).map((chat) => {
        const title = chatTitle(chat);
        const turns = chat.turns.filter((t) => t.role === "user").length;
        if (renaming?.inList && renaming.id === chat.id)
          return (
            <div key={chat.id} data-session={chat.id} className="p-0.5" onClick={(e) => e.stopPropagation()}>
              {editor(chat, "h-[26px]!")}
            </div>
          );
        const workers = chatSubagents(chat);
        const open = workers.length > 0 && expanded.has(chat.id);
        const row = (
          <div className="group relative min-w-0 flex-1">
            <button className={`menu-item focus-visible:ring-inset group-focus-within:pr-[50px]! group-hover:pr-[50px]! ${QUIET_FOCUS}`} aria-pressed={chat.id === id} title={title} onClick={() => dock.switchSession(id, chat.id)}>
              {chat.running && <span className="pulse-dot size-1.5 shrink-0 rounded-full bg-fg" />}
              <span className="min-w-0 flex-1 truncate">{title}</span>
              {turns > 0 && <small className="shrink-0 text-fg-muted tabular-nums group-focus-within:opacity-0 group-hover:opacity-0">{turns}턴</small>}
            </button>
            <button
              className={`icon-btn absolute top-1/2 right-[25px] size-[22px]! -translate-y-1/2 opacity-0 group-hover:opacity-100 focus-visible:opacity-100 ${QUIET_FOCUS}`}
              title="이름 변경"
              aria-label={`${title} 이름 변경`}
              onClick={(e) => {
                e.stopPropagation(); // Keeps the list open.
                setRenaming({ id: chat.id, inList: true });
              }}
            >
              <Pencil size={12} />
            </button>
            <button
              className={`icon-btn absolute top-1/2 right-1 size-[22px]! -translate-y-1/2 opacity-0 group-hover:opacity-100 focus-visible:opacity-100 ${QUIET_FOCUS}`}
              title="대화 삭제"
              aria-label={`${title} 삭제`}
              onClick={(e) => {
                e.stopPropagation(); // Keeps the list open.
                void dock.removeSession(id, chat.id);
              }}
            >
              <Trash2 size={13} />
            </button>
          </div>
        );
        return (
          <div key={chat.id} data-session={chat.id}>
            <div className="flex items-center gap-1">
              {row}
              {workers.length > 0 && (
                <button
                  className={`${WORKER_PILL} mr-1 hover:bg-hover hover:text-fg ${QUIET_FOCUS}`}
                  title={`서브에이전트 ${workers.length}`}
                  aria-label={`${title} 서브에이전트 ${workers.length}`}
                  aria-expanded={open}
                  onClick={(e) => {
                    e.stopPropagation(); // Keeps the list open.
                    toggle(chat.id);
                  }}
                >
                  {workers.length}
                  <ChevronDown size={11} className={`transition-transform ${open ? "" : "-rotate-90"}`} />
                </button>
              )}
            </div>
            {open && (
              <div className="my-0.5 ml-[14px] border-l-[0.5px] border-line-2 pl-1.5">
                {workers.map((w) => (
                  <button
                    key={w.runId}
                    className={`flex h-[26px] w-full items-center gap-2 rounded-[4px] px-1.5 text-left text-[12.5px] text-fg-muted hover:bg-hover hover:text-fg focus-visible:ring-inset ${QUIET_FOCUS}`}
                    title={w.title}
                    onClick={() => dock.switchSession(id, chat.id)}
                  >
                    <ProviderLogo provider={w.provider} size={12} />
                    <span className="min-w-0 flex-1 truncate">{w.title}</span>
                    <SubagentStatus status={w.status} />
                  </button>
                ))}
              </div>
            )}
          </div>
        );
      })}
    </Menu>
  );
}

type Tile = { pane: Pane; owner: SpaceWorkspaceItem; inActive: boolean; zoom: string | null };
type Drag = { id: string; x: number; y: number; live: TileNode; moving: boolean; until: number };
export function WorkspaceDock({ onPreviewFile, onOpenSubagent, onFocusArtifact, dock, session, board, canvas, agent, terminal, plugin, enabled }: Props) {
  const { tree, setTree, stage, focused, zoom, setZoom } = dock;
  const drag = useRef<Drag | null>(null);
  const gutter = useRef<{ start: number; length: number; live: TileNode } | null>(null);
  const [liveTree, setLiveTree] = useState<Tree>(null);
  const [drop, setDrop] = useState<Drop | null>(null);
  // The overview outlives its flag for one transition, so tiles zoom back over it.
  const [leaving, setLeaving] = useState(false);
  const [wasOverview, setWasOverview] = useState(dock.overview);
  if (wasOverview !== dock.overview) {
    setWasOverview(dock.overview);
    setLeaving(!dock.overview);
  }
  useEffect(() => {
    if (!leaving) return;
    const timer = setTimeout(() => setLeaving(false), MOTION_MS);
    return () => clearTimeout(timer);
  }, [leaving]);
  const { stageSize, setStageSize } = dock;
  useLayoutEffect(() => {
    const el = stage.current!;
    const measure = () => setStageSize({ w: el.clientWidth, h: el.clientHeight });
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [stage, setStageSize]);
  // Another Space's tiles take over in one frame. Nothing should fly between two unrelated layouts.
  useLayoutEffect(() => {
    const el = stage.current!;
    el.dataset.instant = "";
    let frame = requestAnimationFrame(() => (frame = requestAnimationFrame(() => delete el.dataset.instant)));
    return () => cancelAnimationFrame(frame);
  }, [stage, dock.dir]);
  const { w: stageW, h: stageH } = stageSize;
  const { panes, dividers } = computeLayout(liveTree ?? tree, stageW, stageH);

  // One flat list over every workspace. A tile keeps its element when workspaces switch, so iframes never reload.
  const mounted = useRef<{ dir?: string; ids: Set<string> }>({ ids: new Set() });
  const wasMounted = (id: string) => mounted.current.dir === dock.dir && mounted.current.ids.has(id);
  const { scratchpad } = dock;
  // Parked tiles stay alive while hidden and do not count toward the plugin limit. Those of a past session start once shown.
  const parked = scratchpad.items.filter((i) => (scratchpad.open && scratchpad.activeId === i.id) || wasMounted(i.id));
  const tiles = new Map<string, Tile>();
  let plugins = 0;
  for (const w of dock.stack) {
    const inActive = w === dock.workspace;
    for (const pane of inActive ? panes : computeLayout(w.tree, stageW, stageH).panes) {
      if (tiles.has(pane.id)) continue;
      if (pane.panelId.startsWith("plugin:")) {
        // Hidden plugin tiles are kept alive, never started. Past the limit the least recent ones unmount.
        if (!inActive && (!wasMounted(pane.id) || plugins >= MAX_LIVE_PLUGIN_TILES)) continue;
        plugins++;
      }
      tiles.set(pane.id, { pane, owner: w, inActive, zoom: zoomOf(w) });
    }
  }
  useLayoutEffect(() => {
    mounted.current = { dir: dock.dir, ids: new Set([...tiles.keys(), ...parked.map((i) => i.id)]) };
  });
  const slots = overviewSlots(dock.workspaces.length, stageW, stageH);
  const activeIndex = dock.workspaces.findIndex((w) => w === dock.workspace);
  function place({ pane, owner, inActive, zoom }: Tile): CSSProperties {
    const rect = zoom === pane.id ? full : pane.rect;
    const index = dock.workspaces.indexOf(owner);
    let transform: string | undefined;
    if (dock.overview) {
      // The live tile itself shrinks into its workspace card.
      const { x, y, k } = slots[index];
      const box = pixels(rect, stageW, stageH);
      transform = `translate(${x + box.x * (k - 1)}px, ${y + box.y * (k - 1)}px) scale(${k})`;
    } else if (!inActive) {
      // Other workspaces wait next to the stage, so a switch slides them in from their side.
      transform = `translateX(${Math.sign(index - activeIndex) * (stageW + GAP)}px)`;
    }
    return { ...style(rect), transform };
  }
  const sliding = performance.now() - dock.slide.current.at < 100 ? dock.slide.current.side : 0;
  function cancel() {
    drag.current = null;
    gutter.current = null;
    setLiveTree(null);
  }
  useEffect(() => {
    cancel();
  }, [tree]);

  // ---------------------------------------------------------------- windows dragged back in

  function resolve(e: PanelDockEvent) {
    const r = stage.current!.getBoundingClientRect();
    return dropAt(zoom ? [] : panes, e.relX * innerWidth - r.left, e.relY * innerHeight - r.top, r.width, r.height);
  }
  const docking = useRef({ hover: (_e: PanelDockEvent) => {}, drop: (_e: PanelDockEvent) => {} });
  docking.current = {
    hover: (e) => setDrop(e.over && dock.ready && !dock.overview && isPanel(e.panelId) ? resolve(e) : null),
    drop: (e) => {
      setDrop(null);
      if (!isPanel(e.panelId)) return;
      const { target, side } = resolve(e);
      dock.redock(e.instanceId ?? e.panelId, e.panelId, target, side);
    },
  };
  useEffect(() => {
    const listeners = [onPanelDockHover((e) => docking.current.hover(e)), onPanelRedock((e) => docking.current.drop(e))];
    return () => listeners.forEach((off) => void off.then((f) => f()));
  }, []);
  useEffect(() => setDrop(null), [dock.popped]);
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
        !dock.ready ||
        !stage.current ||
        !e.altKey ||
        e.metaKey ||
        e.ctrlKey ||
        (e.isComposing && e.code !== "KeyS") ||
        drag.current ||
        gutter.current
      )
        return;
      // Works from text fields too, so the scratchpad opens and closes while typing.
      if (e.code === "KeyS") {
        e.preventDefault();
        e.stopPropagation();
        if (e.repeat) return;
        if (!e.shiftKey) dock.toggleScratchpad();
        else if (!dock.overview) dock.sendToScratchpad();
        return;
      }
      const dir = directions[e.key];
      // Option changes e.key on macOS, so these go by physical key.
      const digit = !e.shiftKey && /^Digit[1-9]$/.test(e.code) ? Number(e.code[5]) : 0;
      const toggle = !e.shiftKey && e.code === "Backquote";
      const tileKey = !!dir || e.code === "KeyZ";
      if (!digit && !toggle && (!tileKey || !tree || dock.overview)) return;
      // macOS Option+Arrow word jumps / Option+Shift+Arrow selection belong to text fields.
      if (isEditable(e.target)) return;
      e.preventDefault();
      e.stopPropagation();
      if (toggle || digit) {
        if (e.repeat) return;
        if (toggle) return dock.toggleOverview();
        const target = dock.workspaces[digit - 1];
        if (target) dock.activate(target.id);
        return;
      }
      if (!tree || !focused || scratchpad.open) return;
      if (!dir) {
        if (!e.repeat && (zoom || dock.visible.includes(focused))) setZoom(zoom ? null : focused);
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
          dock.focusStage();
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
    if (outside(x, y) > 0) {
      if (isSubagentPanel(s.id) || outside(x, y) <= TEAR_OFF_PX) return;
      // Ends the drag first: more moves arrive before the window opens.
      const r = e.currentTarget.parentElement!.getBoundingClientRect();
      cancel();
      e.currentTarget.releasePointerCapture(e.pointerId);
      void dock.detach(s.id, {
        width: Math.round(r.width),
        height: Math.round(r.height),
        x: Math.round(e.screenX - r.width / 2),
        y: Math.round(e.screenY - 24),
      });
      return;
    }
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
    if (!drag.current) return;
    cancel();
    if (s.moving) setTree(s.live);
  }
  const titleOf = (id: string, panelId: string) =>
    (isSubagentPanel(panelId) && findWorker(session, panelId.slice("subagent:".length))?.title) || tileTitle({ id, panelId });
  const shown: { id: string; panelId: string; tile?: Tile }[] = [
    ...[...tiles.values()].map((tile) => ({ id: tile.pane.id, panelId: tile.pane.panelId, tile })),
    ...parked,
  ];
  return (
    <div className="dock-shell h-full bg-band pr-[8px] pb-[8px]">
      <div ref={stage} tabIndex={-1} className="relative isolate h-full outline-none!" data-resizing={!!gutter.current}
        style={{ "--slide-from": `${sliding * (stageW + GAP)}px`, "--tile-ms": sliding ? "200ms" : undefined } as CSSProperties}>
        {/* Sorted by id: reordering would move elements and reload their iframes.
            Parked tiles share the list, so moving one in or out of the scratchpad keeps its element too. */}
        {shown
          .sort((a, b) => (a.id < b.id ? -1 : 1))
          .map(({ id, panelId, tile }) => {
            const active = drag.current?.moving && drag.current.id === id;
            const hidden = tile ? (!tile.inActive && !dock.overview) || (!!tile.zoom && tile.zoom !== id) : !dock.isTileVisible(id);
            const runId = isSubagentPanel(panelId) ? panelId.slice("subagent:".length) : null;
            const title = titleOf(id, panelId);
            const floating = id === "canvas" || isTerminalId(id) || (panelId ?? id).startsWith("plugin:");
            return (
              <section
                key={id}
                data-tile={id}
                data-active={active || undefined}
                data-scratchpad={tile ? undefined : !hidden ? "shown" : scratchpad.open ? "behind" : "closed"}
                style={tile ? place(tile) : SCRATCHPAD_BODY}
                inert={hidden || !dock.ready || dock.overview || (!!tile && scratchpad.open)}
                aria-hidden={hidden || undefined}
                onDoubleClick={isAgentId(id) ? e => {
                  const row = (e.target as Element).closest("[data-worker] > div > button[aria-expanded]");
                  const runId = row?.closest<HTMLElement>("[data-worker]")?.dataset.worker;
                  if (runId) onOpenSubagent(runId);
                } : undefined}
                onPointerDownCapture={() => dock.select(id)}
                onFocusCapture={() => dock.select(id)}
                className={!tile ? "scratchpad-tile absolute z-[36] flex flex-col overflow-hidden rounded-[14px] border-[0.5px] border-t-0 border-line-2" : `tile absolute flex flex-col overflow-hidden rounded-[12px] border-[0.5px] bg-sheet ${dock.overview || leaving ? "z-[31]" : tile.zoom === id ? "z-10" : ""} ${active ? "z-20 border-accent/60 shadow-lg ring-1 ring-accent/20" : focused === id ? "border-tint/[0.14]" : "border-line"} ${hidden ? "pointer-events-none invisible" : ""}`}
              >
                {/* The scratchpad has its own bar. Floating headers leave their space inside the panel, the others need it here. */}
                {!tile ? !floating && <div className="h-[34px] shrink-0" /> : <header
                  tabIndex={-1}
                  className={`grid h-[34px] shrink-0 cursor-grab touch-none grid-cols-[minmax(56px,1fr)_minmax(0,auto)_minmax(56px,1fr)] items-center px-2.5 select-none active:cursor-grabbing ${floating ? "floating-header absolute inset-x-0 top-0 z-20" : ""}`}
                  onPointerDown={(e) => {
                    if (!tree || e.button !== 0 || !e.isPrimary || (e.target as Element).closest("button, input, [popover]")) return;
                    e.currentTarget.setPointerCapture(e.pointerId);
                    drag.current = { id, x: e.clientX, y: e.clientY, moving: false, live: tree, until: 0 };
                  }}
                  onPointerMove={move}
                  onPointerUp={release}
                  onPointerCancel={cancel}
                  onLostPointerCapture={cancel}
                >
                  <div className="flex items-center gap-1 text-[11px] text-fg-muted">
                    {zoom && (
                      <button title="확대 해제 (Alt+Z)" onClick={() => setZoom(null)}>
                        확대 해제
                      </button>
                    )}
                  </div>
                  {isAgentId(id) && session.hydrated ? (
                    <SessionMenu id={id} session={session} dock={dock} />
                  ) : (
                    <span className="truncate text-[12.5px] font-medium text-fg-soft">{title}</span>
                  )}
                  <div className="flex min-w-0 justify-end">
                    {isAgentId(id) && (
                      <button className="icon-btn" title="에이전트 타일 분할" onClick={() => void dock.add(id)}>
                        <Plus size={15} />
                      </button>
                    )}
                    <button
                      className="icon-btn text-fg-muted/70 hover:bg-hover hover:text-fg"
                      title={title + " 닫기"}
                      onClick={() => dock.hide(id)}
                    >
                      <X size={14} />
                    </button>
                  </div>
                </header>}
                <div className="relative min-h-0 flex-1">
                  {id === "canvas" ? canvas : isAgentId(id) ? agent(id, onPreviewFile, onOpenSubagent) :
                    runId ? <SubagentViewerPanel runId={runId} session={session} board={board}
                      onFocusArtifact={onFocusArtifact} onPreviewFile={onPreviewFile} /> :
                    isTerminalId(id) ? dock.ready && terminal(id) : dock.ready && plugin(id, tile && dock.overview ? !hidden : dock.isTileVisible(id))}
                </div>
              </section>
            );
          })}
        {!zoom && dock.ready &&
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
        {drop && (
          <div
            data-drop-preview
            className="drop-preview pointer-events-none absolute z-40 rounded-[12px] border-[0.5px] border-accent bg-accent/15"
            style={{ left: drop.box.x, top: drop.box.y, width: drop.box.w, height: drop.box.h }}
          />
        )}
        {dock.ready && !tree && (
          <div key={dock.workspace?.id} className="slide-in absolute inset-0 flex items-center justify-center gap-2 rounded-xl bg-sheet">
            {["canvas", "agent-1"].map((id) => (
              <button key={id} className="btn" onClick={() => void (id === "canvas" ? dock.restore(id) : dock.add())}>
                {panelTitle(id)} 열기
              </button>
            ))}
          </div>
        )}
        <ScratchpadOverlay dock={dock} session={session} enabled={enabled} title={titleOf} />
        {(dock.overview || leaving) && (
          <WorkspaceOverview
            dock={dock}
            session={session}
            board={board}
            slots={slots}
            title={tileTitle}
            live={(id, workspace) => tiles.get(id)?.owner === workspace}
          />
        )}
      </div>
    </div>
  );
}
