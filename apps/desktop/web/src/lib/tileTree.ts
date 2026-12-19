export type TileId = string;
export type Axis = "x" | "y";
export type TileNode = { type: "leaf"; id: TileId } | { type: "split"; axis: Axis; ratio: number; a: TileNode; b: TileNode };
export type Tree = TileNode | null;
export type Direction = "left" | "right" | "top" | "bottom";
export type Zone = Direction | "center";
export type Len = { pct: number; px: number };
export type Rect = { left: Len; top: Len; width: Len; height: Len };
export type Pane = { id: TileId; rect: Rect };
export type Divider = { path: string; axis: Axis; ratio: number; host: Rect; rect: Rect };
export const GAP = 8;
export const leaf = (id: string): TileNode => ({ type: "leaf", id });
export const preset = (): TileNode => ({ type: "split", axis: "x", ratio: 0.68, a: leaf("canvas"), b: leaf("agent-1") });
const len = (pct: number, px = 0) => ({ pct, px });
const add = (a: Len, b: Len) => len(a.pct + b.pct, a.px + b.px);
const scale = (a: Len, k: number) => len(a.pct * k, a.px * k);
export const full: Rect = { left: len(0), top: len(0), width: len(100), height: len(100) };
export function pixels(rect: Rect, w: number, h: number) {
  const value = (l: Len, size: number) => (l.pct * size) / 100 + l.px;
  return { x: value(rect.left, w), y: value(rect.top, h), w: value(rect.width, w), h: value(rect.height, h) };
}
export function computeLayout(tree: Tree) {
  const panes: Pane[] = [],
    dividers: Divider[] = [];
  function visit(node: TileNode, host: Rect, path: string) {
    if (node.type === "leaf") {
      panes.push({ id: node.id, rect: host });
      return;
    }
    const { axis, ratio } = node;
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
function rewrite(node: TileNode, fn: (id: string) => Tree): Tree {
  if (node.type === "leaf") return fn(node.id);
  const a = rewrite(node.a, fn),
    b = rewrite(node.b, fn);
  return !a ? b : !b ? a : { ...node, a, b };
}
export function removeTile(tree: Tree, id: string) {
  return tree && rewrite(tree, (key) => (key === id ? null : leaf(key)));
}
function beside(tree: TileNode, id: string, target: string, axis: Axis, before: boolean) {
  return rewrite(tree, (key) =>
    key !== target ? leaf(key) : { type: "split", axis, ratio: 0.5, a: leaf(before ? id : key), b: leaf(before ? key : id) },
  )!;
}
export function insertDwindle(tree: Tree, focused: string, id: string, w: number, h: number): TileNode {
  if (!tree) return leaf(id);
  const { panes } = computeLayout(tree);
  if (panes.some((p) => p.id === id)) return tree;
  const target = panes.find((p) => p.id === focused) ?? panes[0];
  const box = pixels(target.rect, w, h);
  return beside(tree, id, target.id, box.w >= box.h ? "x" : "y", false);
}
function siblings(tree: TileNode, id: string, target: string): Extract<TileNode, { type: "split" }> | undefined {
  if (tree.type === "leaf") return;
  const { a, b } = tree;
  if (a.type === "leaf" && b.type === "leaf" && ((a.id === id && b.id === target) || (a.id === target && b.id === id)))
    return tree;
  return siblings(a, id, target) ?? siblings(b, id, target);
}
export function moveTileToTarget(tree: TileNode, id: string, target: string, zone: Zone): TileNode {
  const ids = computeLayout(tree).panes.map((p) => p.id);
  if (id === target || !ids.includes(id) || !ids.includes(target)) return tree;
  const axis = zone === "left" || zone === "right" ? "x" : "y",
    before = zone === "left" || zone === "top";
  const pair = siblings(tree, id, target);
  if (zone !== "center" && pair?.axis === axis && pair.a.type === "leaf" && (pair.a.id === id) === before) return tree;
  if (zone === "center" || pair?.axis === axis)
    return rewrite(tree, (key) => leaf(key === id ? target : key === target ? id : key))!;
  return beside(removeTile(tree, id)!, id, target, axis, before);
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
  const target = neighborInDirection(computeLayout(tree).panes, id, dir, w, h);
  return target ? moveTileToTarget(tree, id, target, siblings(tree, id, target) ? "center" : dir) : tree;
}
