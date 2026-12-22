import { type PointerEvent, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { LayoutGrid, Plus, Proportions, SquareDashed, X } from "lucide-react";
import { api, errorText, isTauri, onPanelWindow } from "../api";
import { agentTitle, isAgentId, type AgentSession } from "../agentSession";
import type { AgentProvider, SpaceWorkspaceItem, SpaceWorkspacesState, TileAlign, TilePlacement } from "../types";
import { Menu } from "./AgentControls";
import { WorkspaceOverview } from "./WorkspaceOverview";
import {
  panelSpecs,
  clampRatioAt,
  computeLayout,
  computePlacedBox,
  full,
  GAP,
  insertDwindle,
  insertSpacer,
  isSpacer,
  isSpacerId,
  leaf,
  leafPanelId,
  leaves,
  mirror,
  movePaneDwindle,
  moveTileToTarget,
  neighborInDirection,
  pixels,
  preset,
  removeTile,
  renameLeaf,
  resize,
  spacerLeaf,
  updateLeafPlacement,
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

export const panelTitle = (id: string, provider?: AgentProvider) =>
  id.startsWith("plugin:") ? panelSpecs.get(id)?.title ?? id : id === "canvas" ? "캔버스" : agentTitle(id) + (provider ? provider === "codex" ? " · Codex" : " · AGY" : "");
/** Extra plugin instances carry their number at the end of the tile id. */
export const tileTitle = ({ id, panelId = id }: { id: string; panelId?: string }, provider?: AgentProvider) =>
  panelTitle(panelId, provider) + (id === panelId ? "" : ` (${/-(\d+)$/.exec(id)?.[1] ?? id})`);
const isPluginPanel = (id: unknown): id is string => typeof id === "string" && /^plugin:[a-zA-Z0-9_-]+:[a-zA-Z0-9_-]+$/.test(id);
export const isPanel = (id: unknown): id is string => id === "canvas" || isAgentId(id) || isPluginPanel(id);
export const isInstanceId = (id: unknown): id is string => typeof id === "string" && /^[a-zA-Z0-9_-]+$/.test(id);

// ------------------------------------------------------------------ stored layouts

type Data = SpaceWorkspacesState;
const aligns: TileAlign[] = ["top-left", "top", "top-right", "left", "center", "right", "bottom-left", "bottom", "bottom-right"];

function readPlacement(raw: unknown): TilePlacement | undefined {
  if (!raw || typeof raw !== "object") return;
  const p = raw as Record<string, unknown>;
  if (p.fit !== "contain" && p.fit !== "anchored") return;
  const placement: TilePlacement = { fit: p.fit };
  for (const key of ["aspectRatio", "maxWidth", "maxHeight"] as const) {
    const n = p[key];
    if (typeof n === "number" && Number.isFinite(n) && n > 0) placement[key] = n;
  }
  const align = aligns.find((a) => a === p.align);
  if (align) placement.align = align;
  return placement;
}

/** Keeps every usable leaf of a stored tree and drops the rest. */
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
  if (node.type !== "leaf" || typeof node.id !== "string") return null;
  let item: Leaf;
  if (node.spacer === true || isSpacerId(node.id)) {
    let id = node.id;
    for (let n = 1; !isSpacerId(id) || seen.has(id); n++) id = "spacer:" + n;
    item = spacerLeaf(id);
  } else if (isPanel(node.id)) item = leaf(node.id);
  else if (isInstanceId(node.id) && isPluginPanel(node.panelId)) item = leaf(node.id, { panelId: node.panelId });
  else return null;
  if (seen.has(item.id)) return null;
  seen.add(item.id);
  const placement = isSpacer(item) ? undefined : readPlacement(node.placement);
  return placement ? { ...item, placement } : item;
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
const activeOf = (data: Data) => data.workspaces.find((w) => w.id === data.activeWorkspaceId) ?? data.workspaces[0];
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

// ------------------------------------------------------------------ dock state

interface DockState {
  dir?: string;
  /** Holds the previous Space until `ready`, so the canvas and its pending jobs stay mounted. */
  data: Data | null;
  ready: boolean;
  /** False when workspaces.json could not be read. It must not be overwritten then. */
  savable: boolean;
  /** Workspace ids, most recently used first. */
  recent: string[];
  popped: Popped[];
}
type Save = { dir: string; data: Data; json: string; timer: number };

export function useDock(spaceDir: string | undefined, toast: (msg: string, kind?: "error") => void, session: AgentSession, panelsReady: boolean) {
  const [state, setState] = useState<DockState>({ data: null, ready: false, savable: false, recent: [], popped: [] });
  // Callbacks run between renders (IPC events, awaits), so they read and write through this ref.
  const latest = useRef(state);
  function commit(next: DockState) {
    latest.current = next;
    setState(next);
  }
  const dirRef = useRef(spaceDir);
  dirRef.current = spaceDir;
  const [overview, setOverview] = useState(false);
  const stage = useRef<HTMLDivElement>(null);
  const [stageSize, setStageSize] = useState({ w: 0, h: 0 });
  const error = (e: unknown) => toast(errorText(e), "error");

  // ---------------------------------------------------------------- persistence

  const pending = useRef<Save | null>(null);
  const saved = useRef(new Map<string, string>());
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
      .then(() => api.saveWorkspaces(dir, data))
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
    const { dir, data, ready, savable, popped } = state;
    if (!dir || !data || !ready || !savable) return;
    // Popped-out tiles are saved in their slots. The windows do not survive a restart.
    const settled = popped.reduceRight((next, p) => giveBack(next, p), data);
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
  useEffect(() => {
    const version = ++loadVersion.current;
    flush();
    setOverview(false);
    const s = latest.current;
    commit({ ...s, ready: false, recent: [], popped: s.popped.map((p) => ({ ...p, homes: [] })) });
    if (!spaceDir) return;
    void (async () => {
      let data: Data | null = null;
      let savable = true;
      try {
        await writes.current;
        const raw = await api.getWorkspaces(spaceDir);
        if (raw) data = readWorkspaces(raw);
      } catch (e) {
        savable = false;
        if (version === loadVersion.current)
          toast("워크스페이스를 불러오지 못해 이번 변경은 저장되지 않습니다: " + errorText(e), "error");
      }
      if (version !== loadVersion.current) return;
      if (data) saved.current.set(spaceDir, JSON.stringify(data));
      else {
        saved.current.delete(spaceDir);
        const legacy = savable ? readLegacy() : null;
        if (legacy) legacyOwner.current = spaceDir;
        const id = newWorkspaceId();
        data = { version: 1, activeWorkspaceId: id, workspaces: [{ id, name: "기본", tree: legacy ?? preset() }] };
      }
      // Pop-out windows follow the active Space, so their tiles stay out of the new layout too.
      const popped = latest.current.popped.map((p) => {
        const taken = withdraw(data!, p.id);
        data = taken.data;
        return { ...p, homes: taken.homes };
      });
      commit({ dir: spaceDir, data, ready: true, savable, recent: [data.activeWorkspaceId], popped });
    })();
    return () => {
      loadVersion.current++;
    };
  }, [spaceDir]);

  // ---------------------------------------------------------------- derived view

  const ready = state.ready && !!spaceDir && state.dir === spaceDir;
  const current = ready ? state.data : null;
  const workspaces = state.data?.workspaces ?? [];
  const workspace = state.data ? activeOf(state.data) : null;
  const tree = workspace?.tree ?? null;
  const items = current ? leaves(tree) : [];
  const visible = items.filter((l) => !isSpacer(l)).map((l) => l.id);
  const selected = workspace?.selectedTileId;
  const focused = items.some((l) => l.id === selected) ? selected : visible[0] ?? items[0]?.id;
  // Invariant: a zoom target must be a live tile, or every pane would be hidden.
  const zoom = visible.find((id) => id === workspace?.zoomTileId) ?? null;
  /** Active workspace first, then by recent use. */
  const stack = [...new Set([workspace?.id, ...state.recent, ...workspaces.map((w) => w.id)])].flatMap(
    (id) => workspaces.find((w) => w.id === id) ?? [],
  );
  const popped = state.popped;

  // ---------------------------------------------------------------- edits

  /** Null while a Space is loading, which turns every edit into a no-op. */
  const live = () => {
    const s = latest.current;
    return s.ready && s.dir === dirRef.current ? s.data : null;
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
    if (!spaceDir || !current || !session.hydrated) return;
    if (!reconciled.current.has(spaceDir)) {
      reconciled.current.add(spaceDir);
      const next = reconcileTiles(current, session, new Set(popped.map((p) => p.id)));
      if (next) {
        edit(() => next.data);
        if (session.id !== next.id) void session.select(next.id);
        return;
      }
    }
    const ids = [...current.workspaces.flatMap((w) => leaves(w.tree).map((l) => l.id)), ...popped.map((p) => p.id)];
    for (const id of ids) if (isAgentId(id)) session.ensure(id);
  }, [state, spaceDir, session.ensure, session.hydrated]);
  useEffect(() => {
    if (!panelsReady || !current) return;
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
      const target = id && stage.current?.querySelector<HTMLElement>(`[data-tile="${id}"] > header, [data-spacer="${id}"]`);
      (target || stage.current)?.focus({ preventScroll: true });
    });
  }
  function open(tile: string | Leaf, target = focused) {
    const item = typeof tile === "string" ? leaf(tile) : tile;
    if (isAgentId(item.id)) session.ensure(item.id);
    const { w, h } = area();
    setTree((t) => insertDwindle(t, target, item, w, h));
    select(item.id);
  }
  function activate(id: string) {
    const data = live();
    setOverview(false);
    if (!data?.workspaces.some((w) => w.id === id)) return;
    const s = latest.current;
    if (data.activeWorkspaceId !== id)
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
    const found = locate((l) => l.id === id);
    if (!found) open(id);
    else {
      if (found.workspaceId !== live()!.activeWorkspaceId) activate(found.workspaceId);
      select(id);
    }
    return true;
  }
  /** Brings up any tile of a panel, opening one if needed. Returns its tile id. */
  function reveal(panelId: string) {
    const id =
      locate((l) => leafPanelId(l) === panelId)?.tile.id ?? latest.current.popped.find((p) => p.panelId === panelId)?.id ?? panelId;
    if (!focus(id)) void restore(id);
    return id;
  }
  function hide(id: string) {
    setTree((t) => removeTile(t, id));
    setZoom(null);
  }
  function mark(id: string, panelId: string, away: boolean) {
    const s = latest.current;
    const data = live();
    const entry = s.popped.find((p) => p.id === id);
    if (away) {
      if (entry) return;
      const taken = data ? withdraw(data, id) : { data: s.data, homes: [] };
      commit({ ...s, data: taken.data, popped: [...s.popped, { id, panelId, homes: taken.homes }] });
      return;
    }
    if (!entry) return;
    const { w, h } = area();
    const homes = entry.homes.filter((home) => data?.workspaces.some((x) => x.id === home.workspaceId));
    commit({ ...s, data: data ? giveBack(data, { ...entry, homes }, w, h) : s.data, popped: s.popped.filter((p) => p !== entry) });
    if (data && !homes.length) open(id === panelId ? id : leaf(id, { panelId }));
    else select(id);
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
    return popped.find((p) => p.id === id)?.panelId ?? id;
  };
  async function detach(id: string, position?: { width: number; height: number; x: number; y: number }) {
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
  async function reset() {
    const workspaceId = live()?.activeWorkspaceId;
    if (!workspaceId) return;
    const base = preset();
    try {
      for (const p of latest.current.popped)
        if (has(base, p.id) || p.homes.some((home) => home.workspaceId === workspaceId)) await bringBack(p);
    } catch (e) {
      return error(e);
    }
    edit((d) => patchWorkspace(d, workspaceId, (w) => ({ ...w, tree: base, selectedTileId: "canvas", zoomTileId: null })));
  }
  async function add(target = focused, provider = session.get(target ?? "")?.provider) {
    const id = await session.create(provider);
    if (!id) return toast("대화 기록을 불러오는 중입니다. 잠시 후 다시 시도하세요");
    if (dirRef.current === spaceDir) open(id, target);
  }
  const usedIds = () =>
    new Set([...(live()?.workspaces ?? []).flatMap((w) => leaves(w.tree).map((l) => l.id)), ...latest.current.popped.map((p) => p.id)]);
  function addInstance(panelId: string, target = focused) {
    const used = usedIds();
    if (!used.has(panelId)) return open(panelId, target);
    const base = panelId.slice("plugin:".length).replace(":", "-");
    let n = 2;
    while (used.has(`${base}-${n}`)) n++;
    open(leaf(`${base}-${n}`, { panelId }), target);
  }
  function addSpacer(target = focused) {
    const { w, h } = area();
    setZoom(null);
    setTree((t) => insertSpacer(t, target, w, h));
  }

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
  /** The copy shows the same live tiles, so plugin state is shared instead of started twice. */
  const duplicateWorkspace = (id: string) =>
    edit((d) => ({
      ...d,
      workspaces: d.workspaces.flatMap((w) =>
        w.id === id ? [w, { ...structuredClone(w), id: newWorkspaceId(), name: w.name + " 복사본" }] : w,
      ),
    }));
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

  const addItems = (target?: string) => (
    <>
      {(["codex", "antigravity"] as const).map((provider) => (
        <button key={provider} className="menu-item" onClick={() => void add(target, provider)}>
          <Plus size={14} />새 {provider === "codex" ? "Codex" : "Antigravity"} 타일
        </button>
      ))}
      {panelSpecs.size > 0 && <div className="menu-sep" />}
      {[...panelSpecs.values()].flatMap((p) => {
        const away = popped.some((x) => x.id === p.id);
        const here = visible.includes(p.id);
        const used = away || workspaces.some((w) => has(w.tree, p.id));
        return [
          !here && (
            <button key={p.id} className="menu-item" onClick={() => (away ? void restore(p.id) : open(p.id, target))}>
              {p.title}
              {away && " 복귀"}
            </button>
          ),
          used && (
            <button key={p.id + "+"} className="menu-item" onClick={() => addInstance(p.id, target)}>
              {p.title} · 새 인스턴스
            </button>
          ),
        ];
      })}
    </>
  );
  // Alt+1..9 reaches nine workspaces. Later ones appear here only while active.
  const pills = workspaces.map((w, i) => ({ w, i })).filter(({ w, i }) => i < 9 || w === workspace);
  const menu = ready && (
    <>
      <Menu below title="타일 추가" trigger={<Plus size={16} />}>
        {addItems()}
        <div className="menu-sep" />
        <button className="menu-item" onClick={() => addSpacer()}>
          <SquareDashed size={14} />빈 여백 슬롯 추가
        </button>
      </Menu>
      <div role="group" aria-label="워크스페이스 전환" className="mx-1 flex items-center gap-0.5">
        {pills.map(({ w, i }) => (
          <button
            key={w.id}
            title={w.name + (i < 9 ? ` (Alt+${i + 1})` : "")}
            aria-label={w.name}
            aria-pressed={w === workspace}
            onClick={() => activate(w.id)}
            className={`h-[22px] min-w-[22px] rounded-[6px] border-[0.5px] px-1 text-[11.5px] tabular-nums ${w === workspace ? "border-accent/60 bg-base text-fg" : "border-transparent text-fg-muted hover:bg-hover hover:text-fg"}`}
          >
            {i + 1}
          </button>
        ))}
      </div>
      <button
        className={"icon-btn" + (overview ? " is-active" : "")}
        title="워크스페이스 오버뷰 (Alt+`)"
        aria-pressed={overview}
        onClick={() => toggleOverview()}
      >
        <LayoutGrid size={16} />
      </button>
    </>
  );
  function toggleOverview(next = !overview) {
    setOverview(next);
    if (!next) focusStage();
  }

  return {
    dir: state.dir,
    ready,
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
    menu,
    addItems,
    isTileVisible: (id: string) => visible.includes(id) && (!zoom || zoom === id),
    panelOf,
    select,
    focus,
    reveal,
    open,
    add,
    addSpacer,
    detach,
    hide,
    restore,
    reset,
    flip: () => {
      setZoom(null);
      setTree((t) => t && mirror(t));
    },
    place: (id: string, placement?: TilePlacement) => setTree((t) => t && updateLeafPlacement(t, id, placement)),
    activate,
    createWorkspace,
    renameWorkspace,
    duplicateWorkspace,
    deleteWorkspace,
    focusStage,
  };
}
export type Dock = ReturnType<typeof useDock>;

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
    const swap = <T,>(value: T) => (value === from ? id : value);
    return { ...w, tree: renameLeaf(w.tree, from, id), selectedTileId: w === active ? id : swap(w.selectedTileId), zoomTileId: swap(w.zoomTileId) };
  });
  return { data: { ...data, workspaces }, id };
}

// ------------------------------------------------------------------ placement popover

const fits = [
  ["fill", "채움"],
  ["contain", "비율 맞춤"],
  ["anchored", "여백 배치"],
] as const;
const ratios: [string, number | undefined][] = [["16:9", 16 / 9], ["4:3", 4 / 3], ["1:1", 1], ["9:16", 9 / 16], ["자유", undefined]];
const limits: [string, number | undefined][] = [["제한 없음", undefined], ["480", 480], ["640", 640], ["840", 840], ["1080", 1080]];
const alignLabels: Record<TileAlign, string> = {
  "top-left": "왼쪽 위", top: "위", "top-right": "오른쪽 위", left: "왼쪽", center: "가운데", right: "오른쪽",
  "bottom-left": "왼쪽 아래", bottom: "아래", "bottom-right": "오른쪽 아래",
};
const pillClass = (on: boolean) =>
  `h-[22px] rounded-[6px] border-[0.5px] px-1.5 text-[11.5px] ${on ? "border-accent/60 bg-hover text-fg" : "border-line text-fg-muted hover:bg-hover hover:text-fg"}`;
const near = (a?: number, b?: number) => a === b || (a !== undefined && b !== undefined && Math.abs(a - b) < 0.001);

function PillRow({ label, value, options, change }: {
  label: string; value?: number; options: [string, number | undefined][]; change: (value?: number) => void;
}) {
  return (
    <div role="group" aria-label={label}>
      <div className="mb-1 text-[11px] text-fg-muted">{label}</div>
      <div className="flex flex-wrap gap-1">
        {options.map(([text, n]) => (
          <button key={text} aria-pressed={near(value, n)} className={pillClass(near(value, n))} onClick={() => change(n)}>
            {text}
          </button>
        ))}
      </div>
    </div>
  );
}

function PlacementMenu({ placement, change, split }: {
  placement?: TilePlacement; change: (placement?: TilePlacement) => void; split: () => void;
}) {
  const fit = placement?.fit ?? "fill";
  const align = placement?.align ?? "center";
  const patch = (next: Partial<TilePlacement>) => change({ fit, ...placement, ...next });
  const start: Record<string, TilePlacement | undefined> = {
    contain: { fit: "contain", aspectRatio: 16 / 9 },
    anchored: { fit: "anchored", maxWidth: 640 },
  };
  return (
    <Menu below title="타일 배치" trigger={<Proportions size={14} className={placement ? "text-fg" : "text-fg-muted/70"} />}>
      {/* The menu closes on any click it sees, and these controls are adjusted in place. */}
      <div className="flex flex-col gap-2 p-1.5" onClick={(e) => e.stopPropagation()}>
        <div role="group" aria-label="배치 방식" className="grid grid-cols-3 gap-1">
          {fits.map(([mode, label]) => (
            <button
              key={mode}
              aria-pressed={fit === mode}
              className={pillClass(fit === mode)}
              onClick={() => change(placement && mode !== "fill" ? { ...placement, fit: mode } : start[mode])}
            >
              {label}
            </button>
          ))}
        </div>
        {fit !== "fill" && (
          <>
            <PillRow label="비율" value={placement?.aspectRatio} options={ratios} change={(aspectRatio) => patch({ aspectRatio })} />
            <PillRow label="최대 너비" value={placement?.maxWidth} options={limits} change={(maxWidth) => patch({ maxWidth })} />
            <PillRow label="최대 높이" value={placement?.maxHeight} options={limits} change={(maxHeight) => patch({ maxHeight })} />
            <div role="group" aria-label="정렬">
              <div className="mb-1 text-[11px] text-fg-muted">정렬</div>
              <div className="grid w-[78px] grid-cols-3 gap-0.5 rounded-[6px] border-[0.5px] border-line p-0.5">
                {aligns.map((a) => (
                  <button
                    key={a}
                    title={alignLabels[a]}
                    aria-label={alignLabels[a]}
                    aria-pressed={align === a}
                    className="flex h-[22px] items-center justify-center rounded-[4px] hover:bg-hover"
                    onClick={() => patch({ align: a })}
                  >
                    <span className={`size-[6px] rounded-[2px] ${align === a ? "bg-accent" : "bg-fg-muted/40"}`} />
                  </button>
                ))}
              </div>
            </div>
          </>
        )}
      </div>
      <div className="menu-sep" />
      <button className="menu-item" onClick={split}>여백 슬롯으로 분할</button>
      <button className="menu-item disabled:opacity-40" disabled={!placement} onClick={() => change()}>기본값(채움)</button>
    </Menu>
  );
}

// ------------------------------------------------------------------ stage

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
  plugin: (id: string, visible: boolean) => ReactNode;
  agent: (id: string) => ReactNode;
  session: AgentSession;
  dock: Dock;
  enabled: boolean;
};
type Tile = { pane: Pane; inActive: boolean; full: boolean };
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
  const { w: stageW, h: stageH } = stageSize;
  const { panes, dividers } = computeLayout(liveTree ?? tree, stageW, stageH);

  // One flat list over every workspace. A tile keeps its element when workspaces switch, so iframes never reload.
  const mounted = useRef<{ dir?: string; ids: Set<string> }>({ ids: new Set() });
  const tiles = new Map<string, Tile>();
  let plugins = 0;
  for (const w of dock.stack) {
    const inActive = w === dock.workspace;
    for (const pane of inActive ? panes : computeLayout(w.tree, stageW, stageH).panes) {
      if (pane.spacer || tiles.has(pane.id)) continue;
      // Between Spaces only the canvas stays up. It holds the cards of running generations.
      if (!dock.ready && pane.id !== "canvas") continue;
      if (pane.panelId.startsWith("plugin:")) {
        // Hidden plugin tiles are kept alive, never started. Past the limit the least recent ones unmount.
        const alive = mounted.current.dir === dock.dir && mounted.current.ids.has(pane.id);
        if (!inActive && (!alive || plugins >= MAX_LIVE_PLUGIN_TILES)) continue;
        plugins++;
      }
      tiles.set(pane.id, { pane, inActive, full: (inActive ? zoom : w.zoomTileId) === pane.id });
    }
  }
  useLayoutEffect(() => {
    mounted.current = { dir: dock.dir, ids: new Set(tiles.keys()) };
  });
  function place({ pane, full: whole }: Tile) {
    if (whole) return style(full);
    if (!pane.placement || !(stageW > 0 && stageH > 0)) return style(pane.rect);
    const { x, y, w, h } = computePlacedBox(pixels(pane.rect, stageW, stageH), pane.placement);
    return { left: x, top: y, width: w, height: h };
  }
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
        !dock.ready ||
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
      if (!tree || !focused) return;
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
      <div ref={stage} tabIndex={-1} className="relative isolate h-full outline-none!" data-resizing={!!gutter.current}>
        {!zoom && dock.ready &&
          panes.filter((p) => p.spacer).map(({ id, rect }) => (
            <div
              key={id}
              data-spacer={id}
              tabIndex={-1}
              role="group"
              aria-label="여백 슬롯"
              inert={dock.overview}
              style={style(rect)}
              onPointerDownCapture={() => dock.select(id)}
              onFocusCapture={() => dock.select(id)}
              className={`spacer-slot group absolute flex items-center justify-center overflow-hidden rounded-[12px] border-[0.5px] border-dashed bg-band/40 outline-none! ${focused === id ? "border-line-3" : "border-line/70"}`}
            >
              <div className="flex flex-wrap items-center justify-center gap-1 opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100 has-[:popover-open]:opacity-100">
                <Menu title="타일 추가" trigger={<><Plus size={13} />타일 추가</>}>{dock.addItems(id)}</Menu>
                <button className="agent-picker" onClick={() => dock.hide(id)}>
                  <X size={13} />여백 닫기
                </button>
              </div>
            </div>
          ))}
        {/* Sorted by id: reordering would move elements and reload their iframes. */}
        {[...tiles.values()]
          .sort((a, b) => (a.pane.id < b.pane.id ? -1 : 1))
          .map((tile) => {
            const { id, panelId, placement } = tile.pane;
            const active = drag.current?.moving && drag.current.id === id;
            const hidden = !tile.inActive || (!!zoom && zoom !== id);
            const title = tileTitle({ id, panelId }, session.get(id)?.provider);
            return (
              <section
                key={id}
                data-tile={id}
                data-active={active || undefined}
                style={place(tile)}
                inert={hidden || !dock.ready || dock.overview}
                aria-hidden={hidden || undefined}
                onPointerDownCapture={() => dock.select(id)}
                onFocusCapture={() => dock.select(id)}
                className={`tile absolute flex flex-col overflow-hidden rounded-[12px] border-[0.5px] bg-sheet ${active ? "z-20 border-accent/60 shadow-lg ring-1 ring-accent/20" : focused === id ? "border-tint/[0.14]" : "border-line"} ${hidden ? "pointer-events-none invisible" : ""}`}
              >
                <header
                  tabIndex={-1}
                  className="grid h-[34px] shrink-0 cursor-grab touch-none grid-cols-[1fr_auto_1fr] items-center px-2.5 select-none active:cursor-grabbing"
                  onPointerDown={(e) => {
                    if (!tree || e.button !== 0 || !e.isPrimary || (e.target as Element).closest("button, [popover]")) return;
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
                  <span className="text-[12.5px] font-medium text-fg-soft">{title}</span>
                  <div className="flex min-w-0 justify-end">
                    {isAgentId(id) && (
                      <button className="icon-btn" title="새 에이전트 타일 분할" onClick={() => void dock.add(id)}>
                        <Plus size={15} />
                      </button>
                    )}
                    <PlacementMenu placement={placement} change={(next) => dock.place(id, next)} split={() => dock.addSpacer(id)} />
                    <button
                      className="icon-btn text-fg-muted/70 hover:bg-hover hover:text-fg"
                      title={title + " 닫기"}
                      onClick={() => dock.hide(id)}
                    >
                      <X size={14} />
                    </button>
                  </div>
                </header>
                <div className="relative min-h-0 flex-1">{id === "canvas" ? canvas : isAgentId(id) ? agent(id) : plugin(id, dock.isTileVisible(id))}</div>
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
        {dock.ready && !tree && (
          <div className="absolute inset-0 flex items-center justify-center gap-2 rounded-xl bg-sheet">
            {["canvas", "agent-1"].map((id) => (
              <button key={id} className="btn" onClick={() => void dock.restore(id)}>
                {panelTitle(id)} 열기
              </button>
            ))}
          </div>
        )}
        {dock.ready && dock.overview && <WorkspaceOverview dock={dock} session={session} title={tileTitle} />}
      </div>
    </div>
  );
}
