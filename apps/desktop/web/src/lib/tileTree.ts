import type { PluginPanelSpec, SpaceWorkspaceLeaf, SpaceWorkspaceNode, SpaceWorkspaceSplit } from "../types";
import { isAgentId } from "../agentSession";

// Each WebView owns one dock and receives its own plugin snapshots.
export const panelSpecs = new Map<string, PluginPanelSpec>();
export type TileId = string;
export type Axis = "x" | "y";
export type Leaf = SpaceWorkspaceLeaf;
export type TileNode = SpaceWorkspaceNode;
export type Tree = TileNode | null;
export type Direction = "left" | "right" | "top" | "bottom";
export type Zone = Direction | "center";
export type Len = { pct: number; px: number };
export type Rect = { left: Len; top: Len; width: Len; height: Len };
export type Box = { x: number; y: number; w: number; h: number };
export type Pane = { id: TileId; panelId: string; rect: Rect };
export type Divider = { path: string; axis: Axis; ratio: number; host: Rect; rect: Rect };
export const GAP = 8;
export const leaf = (id: string, opts?: Omit<Leaf, "type" | "id">): Leaf => ({ type: "leaf", id, ...opts });
export const isSubagentPanel = (id: unknown): id is `subagent:${string}` =>
  typeof id === "string" && /^subagent:[a-zA-Z0-9_.:-]+$/.test(id);
const TERMINAL_ID = /^terminal-[1-9]\d*$/;
export const isTerminalId = (id: unknown): boolean => typeof id === "string" && TERMINAL_ID.test(id);
export const terminalTitle = (id: string) => (id === "terminal-1" ? "터미널" : "터미널 " + id.slice("terminal-".length));
/** Empty slots of older layouts. They are dropped when a stored layout is read. */
export const isSpacer = (node: { id?: unknown; spacer?: unknown }) =>
  node.spacer === true || (typeof node.id === "string" && /^spacer:\d+$/.test(node.id));
/** The canonical panel shown by a tile. Extra plugin instances have their own tile id. */
export const leafPanelId = (node: Pick<Leaf, "id" | "panelId">) => node.panelId ?? node.id;
/** Share kept by the work surface when an agent opens on its right. */
const MAIN_RATIO = 0.68;
export const preset = (): TileNode => ({ type: "split", axis: "x", ratio: MAIN_RATIO, a: leaf("canvas"), b: leaf("agent-1") });
const len = (pct: number, px = 0) => ({ pct, px });
const add = (a: Len, b: Len) => len(a.pct + b.pct, a.px + b.px);
const scale = (a: Len, k: number) => len(a.pct * k, a.px * k);
export const full: Rect = { left: len(0), top: len(0), width: len(100), height: len(100) };
export function pixels(rect: Rect, w: number, h: number) {
  const value = (l: Len, size: number) => (l.pct * size) / 100 + l.px;
  return { x: value(rect.left, w), y: value(rect.top, h), w: value(rect.width, w), h: value(rect.height, h) };
}
export const MIN_AGENT_W = 320;
export const MIN_CANVAS_W = 240;
const MIN_AGENT_H = 200, MIN_CANVAS_H = 180;
const MIN_TERMINAL = { x: 320, y: 200 };

export function minExtent(node: TileNode, axis: Axis): number {
  if (node.type === "leaf") {
    const panelId = leafPanelId(node);
    if (isSubagentPanel(panelId)) return axis === "x" ? 340 : 240;
    if (panelId.startsWith("plugin:")) {
      const panel = panelSpecs.get(panelId);
      return axis === "x" ? panel?.minWidth ?? 340 : panel?.minHeight ?? 240;
    }
    if (isTerminalId(panelId)) return MIN_TERMINAL[axis];
    const agent = panelId.startsWith("agent");
    return axis === "x" ? (agent ? MIN_AGENT_W : MIN_CANVAS_W) : (agent ? MIN_AGENT_H : MIN_CANVAS_H);
  }
  const a = minExtent(node.a, axis), b = minExtent(node.b, axis);
  return node.axis === axis ? a + GAP + b : Math.max(a, b);
}

export function clampSplitRatio(node: SpaceWorkspaceSplit, hostPx: number): number {
  const avail = Math.max(1, hostPx - GAP);
  const a = minExtent(node.a, node.axis), b = minExtent(node.b, node.axis);
  return a + b > avail ? a / (a + b) : Math.max(a / avail, Math.min(node.ratio, 1 - b / avail));
}

export function clampRatioAt(tree: TileNode, path: string, rawRatio: number, stageW: number, stageH: number) {
  let node = tree, w = stageW, h = stageH;
  for (const key of path) {
    if (node.type === "leaf") return rawRatio;
    const horizontal = node.axis === "x";
    const size = horizontal ? w : h;
    const ratio = clampSplitRatio(node, size);
    const childSize = (size - GAP) * (key === "a" ? ratio : 1 - ratio);
    if (horizontal) w = childSize;
    else h = childSize;
    node = key === "a" ? node.a : node.b;
  }
  return node.type === "leaf" ? rawRatio : clampSplitRatio({ ...node, ratio: rawRatio }, node.axis === "x" ? w : h);
}

export function computeLayout(tree: Tree, stageW = 0, stageH = 0) {
  const panes: Pane[] = [],
    dividers: Divider[] = [];
  function visit(node: TileNode, host: Rect, path: string) {
    if (node.type === "leaf") {
      panes.push({ id: node.id, panelId: leafPanelId(node), rect: host });
      return;
    }
    const { axis } = node;
    const box = pixels(host, stageW, stageH);
    const ratio = stageW > 0 && stageH > 0 ? clampSplitRatio(node, axis === "x" ? box.w : box.h) : node.ratio;
    const start = axis === "x" ? "left" : "top",
      size = axis === "x" ? "width" : "height";
    const available = add(host[size], len(0, -GAP));
    const first = scale(available, ratio),
      edge = add(host[start], first);
    dividers.push({ path, axis, ratio, host, rect: { ...host, [start]: edge, [size]: len(0, GAP) } });
    visit(node.a, { ...host, [size]: first }, path + "a");
    visit(node.b, { ...host, [start]: add(edge, len(0, GAP)), [size]: scale(available, 1 - ratio) }, path + "b");
  }
  if (tree) visit(tree, full, "");
  return { panes, dividers };
}
export function resize(node: TileNode, path: string, ratio: number): TileNode {
  if (node.type === "leaf") return node;
  if (!path) return { ...node, ratio };
  const key = path[0] === "a" ? "a" : "b";
  return { ...node, [key]: resize(node[key], path.slice(1), ratio) };
}
/** Rebuilds the tree leaf by leaf. Callers get the whole leaf so its metadata survives. */
function rewrite(node: TileNode, fn: (item: Leaf) => Tree): Tree {
  if (node.type === "leaf") return fn(node);
  const a = rewrite(node.a, fn),
    b = rewrite(node.b, fn);
  return !a ? b : !b ? a : { ...node, a, b };
}
export function leaves(tree: Tree): Leaf[] {
  return !tree ? [] : tree.type === "leaf" ? [tree] : [...leaves(tree.a), ...leaves(tree.b)];
}
export function removeTile(tree: Tree, id: string): Tree {
  return tree && rewrite(tree, (item) => (item.id === id ? null : item));
}
export function renameLeaf(tree: TileNode, from: string, to: string): TileNode {
  return rewrite(tree, (item) => (item.id === from ? { ...item, id: to } : item))!;
}
function beside(tree: TileNode, item: Leaf, target: string, axis: Axis, before: boolean, ratio = 0.5): TileNode {
  return rewrite(tree, (host) =>
    host.id !== target ? host : { type: "split", axis, ratio, a: before ? item : host, b: before ? host : item },
  )!;
}
function splitTile(tree: TileNode, focused: string | undefined, item: Leaf, w: number, h: number): TileNode {
  const { panes } = computeLayout(tree, w, h);
  const pane = panes.find((p) => p.id === focused) ?? panes[0];
  const target = leaves(tree).find((l) => l.id === pane.id)!;
  const box = pixels(pane.rect, w, h);
  const fits = (axis: Axis, size: number) => size >= minExtent(target, axis) + GAP + minExtent(item, axis);
  const horizontal = box.w >= box.h && (fits("x", box.w) || !fits("y", box.h));
  return beside(tree, item, target.id, horizontal ? "x" : "y", false, horizontal && isAgentId(item.id) ? MAIN_RATIO : 0.5);
}
/** Adds a tile by splitting the focused pane. */
export function insertDwindle(tree: Tree, focused: string | undefined, tile: string | Leaf, w: number, h: number): TileNode {
  const item = typeof tile === "string" ? leaf(tile) : tile;
  if (!tree) return item;
  return leaves(tree).some((l) => l.id === item.id) ? tree : splitTile(tree, focused, item, w, h);
}
/** Adds a tile on one side of `target`, or moves it there when the tree already holds it. */
export function insertBeside(tree: Tree, item: Leaf, target: string, side: Direction): TileNode {
  if (!tree) return item;
  if (leaves(tree).some((l) => l.id === item.id)) return moveTileToTarget(tree, item.id, target, side);
  return beside(tree, item, target, side === "left" || side === "right" ? "x" : "y", side === "left" || side === "top");
}
function siblings(tree: TileNode, id: string, target: string): SpaceWorkspaceSplit | undefined {
  if (tree.type === "leaf") return;
  const { a, b } = tree;
  if (a.type === "leaf" && b.type === "leaf" && ((a.id === id && b.id === target) || (a.id === target && b.id === id)))
    return tree;
  return siblings(a, id, target) ?? siblings(b, id, target);
}
export function moveTileToTarget(tree: TileNode, id: string, target: string, zone: Zone): TileNode {
  const all = leaves(tree);
  const item = all.find((l) => l.id === id),
    host = all.find((l) => l.id === target);
  if (id === target || !item || !host) return tree;
  const axis = zone === "left" || zone === "right" ? "x" : "y",
    before = zone === "left" || zone === "top";
  const swap = zone === "center";
  const pair = siblings(tree, id, target);
  if (!swap && pair?.axis === axis && pair.a.type === "leaf" && (pair.a.id === id) === before) return tree;
  if (swap || pair?.axis === axis) return rewrite(tree, (l) => (l.id === id ? host : l.id === target ? item : l))!;
  return beside(removeTile(tree, id)!, item, target, axis, before);
}
export function neighborInDirection(panes: Pane[], focused: string, dir: Direction, w: number, h: number) {
  const horizontal = dir === "left" || dir === "right",
    sign = dir === "left" || dir === "top" ? -1 : 1;
  const boxes = panes.map(({ id, rect }) => {
    const r = pixels(rect, w, h);
    const [x, y, width, height] = horizontal ? [r.x, r.y, r.w, r.h] : [r.y, r.x, r.h, r.w];
    return { id, near: sign === 1 ? x : -x - width, far: sign === 1 ? x + width : -x, y, end: y + height };
  });
  const cur = boxes.find((b) => b.id === focused);
  if (!cur) return;
  return boxes
    .filter((b) => b.id !== focused && b.near >= cur.far - 0.001)
    .map((b) => ({
      id: b.id,
      gap: Math.round((b.near - cur.far) * 1000),
      overlap: Math.max(0, Math.min(cur.end, b.end) - Math.max(cur.y, b.y)),
      dist: Math.hypot(b.near + b.far - cur.near - cur.far, b.y + b.end - cur.y - cur.end),
    }))
    .sort((a, b) => a.gap - b.gap || b.overlap - a.overlap || a.dist - b.dist)[0]?.id;
}
export function movePaneDwindle(tree: TileNode, id: string, dir: Direction, w: number, h: number) {
  const target = neighborInDirection(computeLayout(tree, w, h).panes, id, dir, w, h);
  return target ? moveTileToTarget(tree, id, target, siblings(tree, id, target) ? "center" : dir) : tree;
}
