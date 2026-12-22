import type { PluginPanelSpec, SpaceWorkspaceLeaf, SpaceWorkspaceNode, SpaceWorkspaceSplit, TilePlacement } from "../types";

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
export type Pane = { id: TileId; panelId: string; spacer: boolean; placement?: TilePlacement; rect: Rect };
export type Divider = { path: string; axis: Axis; ratio: number; host: Rect; rect: Rect };
export const GAP = 8;
export const leaf = (id: string, opts?: Omit<Leaf, "type" | "id">): Leaf => ({ type: "leaf", id, ...opts });
export const isSpacerId = (id: string) => /^spacer:\d+$/.test(id);
export const spacerLeaf = (id = "spacer:1"): Leaf => leaf(id, { spacer: true });
export const isSpacer = (node: Pick<Leaf, "id" | "spacer">) => !!node.spacer || isSpacerId(node.id);
/** The canonical panel shown by a tile. Extra plugin instances have their own tile id. */
export const leafPanelId = (node: Pick<Leaf, "id" | "panelId">) => node.panelId ?? node.id;
export const preset = (): TileNode => ({ type: "split", axis: "x", ratio: 0.68, a: leaf("canvas"), b: leaf("agent-1") });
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
const MIN_AGENT_H = 200, MIN_CANVAS_H = 180, MIN_SPACER = 120;

export function minExtent(node: TileNode, axis: Axis): number {
  if (node.type === "leaf") {
    if (isSpacer(node)) return MIN_SPACER;
    const panelId = leafPanelId(node);
    if (panelId.startsWith("plugin:")) {
      const panel = panelSpecs.get(panelId);
      return axis === "x" ? panel?.minWidth ?? 340 : panel?.minHeight ?? 240;
    }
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
      panes.push({ id: node.id, panelId: leafPanelId(node), spacer: isSpacer(node), placement: node.placement, rect: host });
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
export function mirror(node: TileNode): TileNode {
  if (node.type === "leaf") return node;
  const a = mirror(node.a),
    b = mirror(node.b);
  return node.axis === "x" ? { ...node, a: b, b: a, ratio: 1 - node.ratio } : { ...node, a, b };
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
export function updateLeafPlacement(tree: TileNode, id: string, placement: TilePlacement | undefined): TileNode {
  return rewrite(tree, (item) => {
    if (item.id !== id) return item;
    const { placement: _old, ...rest } = item;
    return placement && placement.fit !== "fill" ? { ...rest, placement } : rest;
  })!;
}
function beside(tree: TileNode, item: Leaf, target: string, axis: Axis, before: boolean): TileNode {
  return rewrite(tree, (host) =>
    host.id !== target ? host : { type: "split", axis, ratio: 0.5, a: before ? item : host, b: before ? host : item },
  )!;
}
function splitTile(tree: TileNode, focused: string | undefined, item: Leaf, w: number, h: number): TileNode {
  const { panes } = computeLayout(tree, w, h);
  const pane = panes.find((p) => p.id === focused) ?? panes[0];
  const target = leaves(tree).find((l) => l.id === pane.id)!;
  const box = pixels(pane.rect, w, h);
  const fits = (axis: Axis, size: number) => size >= minExtent(target, axis) + GAP + minExtent(item, axis);
  const horizontal = box.w >= box.h && (fits("x", box.w) || !fits("y", box.h));
  return beside(tree, item, target.id, horizontal ? "x" : "y", false);
}
/** Adds a tile. An empty spacer slot is filled before any pane is split. */
export function insertDwindle(tree: Tree, focused: string | undefined, tile: string | Leaf, w: number, h: number): TileNode {
  const item = typeof tile === "string" ? leaf(tile) : tile;
  if (!tree) return item;
  const all = leaves(tree);
  if (all.some((l) => l.id === item.id)) return tree;
  const spacers = isSpacer(item) ? [] : all.filter(isSpacer);
  const slot = spacers.find((l) => l.id === focused) ?? spacers[0];
  if (!slot) return splitTile(tree, focused, item, w, h);
  const { placement: _placement, ...filled } = item;
  return rewrite(tree, (l) => (l.id === slot.id ? filled : l))!;
}
/** Splits the focused pane and leaves the new half empty. */
export function insertSpacer(tree: Tree, focused: string | undefined, w: number, h: number): TileNode {
  const used = new Set(leaves(tree).map((l) => l.id));
  let n = 1;
  while (used.has("spacer:" + n)) n++;
  const item = spacerLeaf("spacer:" + n);
  return tree ? splitTile(tree, focused, item, w, h) : item;
}
const positive = (n: number | undefined) => (n !== undefined && Number.isFinite(n) && n > 0 ? n : undefined);
/** The visible rectangle of a tile inside its slot. Never leaves the slot. */
export function computePlacedBox(slot: Box, placement?: TilePlacement): Box {
  if (!placement || placement.fit === "fill" || !(slot.w > 0 && slot.h > 0)) return slot;
  const floorW = Math.min(slot.w, 120),
    floorH = Math.min(slot.h, 100);
  const maxW = Math.max(floorW, Math.min(slot.w, positive(placement.maxWidth) ?? slot.w)),
    maxH = Math.max(floorH, Math.min(slot.h, positive(placement.maxHeight) ?? slot.h));
  const ratio = positive(placement.aspectRatio) ?? (placement.fit === "contain" ? slot.w / slot.h : undefined);
  // The floor wins over an extreme ratio so a tile always stays usable.
  const w = ratio ? Math.max(floorW, Math.min(maxW, maxH * ratio)) : maxW,
    h = ratio ? Math.max(floorH, Math.min(maxH, maxW / ratio)) : maxH;
  const align = placement.align ?? "center";
  const kx = align.includes("left") ? 0 : align.includes("right") ? 1 : 0.5,
    ky = align.includes("top") ? 0 : align.includes("bottom") ? 1 : 0.5;
  return { x: slot.x + (slot.w - w) * kx, y: slot.y + (slot.h - h) * ky, w, h };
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
  // A spacer is a slot, so a tile always trades places with it instead of splitting it.
  const swap = zone === "center" || isSpacer(host);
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
