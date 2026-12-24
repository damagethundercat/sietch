import type { CanvasArtifact, CanvasNote, MoveSpec } from "../types";

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export const ZOOM_MIN = 0.05;
export const ZOOM_MAX = 3;

export const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));

export function boundsOf(rects: Rect[]): Rect | null {
  if (!rects.length) return null;
  let x0 = Infinity,
    y0 = Infinity,
    x1 = -Infinity,
    y1 = -Infinity;
  for (const r of rects) {
    x0 = Math.min(x0, r.x);
    y0 = Math.min(y0, r.y);
    x1 = Math.max(x1, r.x + r.w);
    y1 = Math.max(y1, r.y + r.h);
  }
  return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}

export function intersects(a: Rect, b: Rect) {
  return a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y;
}

/** Lineage parents of an artifact (parentIds + maskForId), de-duplicated. */
export function lineageParents(a: CanvasArtifact): string[] {
  const ids = [...a.parentIds];
  if (a.maskForId && !ids.includes(a.maskForId)) ids.push(a.maskForId);
  return ids;
}

/** Cubic Bézier from parent right-center to child left-center. */
export function wirePath(x1: number, y1: number, x2: number, y2: number) {
  const dx = Math.max(48, Math.abs(x2 - x1) * 0.5);
  return `M ${x1} ${y1} C ${x1 + dx} ${y1}, ${x2 - dx} ${y2}, ${x2} ${y2}`;
}

const GAP = 40;

/** Pack items into a near-square grid starting at their current top-left. */
export function gridArrange(artifacts: CanvasArtifact[], notes: CanvasNote[]): { artifacts: MoveSpec[]; notes: MoveSpec[] } {
  const items: { kind: "a" | "n"; id: string; w: number; h: number; x: number; y: number }[] = [
    ...artifacts.map((a) => ({ kind: "a" as const, id: a.id, w: a.w, h: a.h, x: a.x, y: a.y })),
    ...notes.map((n) => ({ kind: "n" as const, id: n.id, w: n.w, h: n.h, x: n.x, y: n.y })),
  ];
  const out = { artifacts: [] as MoveSpec[], notes: [] as MoveSpec[] };
  if (!items.length) return out;
  const b = boundsOf(items)!;
  const cols = Math.max(1, Math.ceil(Math.sqrt(items.length)));
  const colW = Math.max(...items.map((i) => i.w));
  let y = b.y;
  for (let r = 0; r * cols < items.length; r++) {
    const row = items.slice(r * cols, r * cols + cols);
    const rowH = Math.max(...row.map((i) => i.h));
    row.forEach((it, c) => {
      const m = { id: it.id, x: Math.round(b.x + c * (colW + GAP)), y: Math.round(y) };
      (it.kind === "a" ? out.artifacts : out.notes).push(m);
    });
    y += rowH + GAP;
  }
  return out;
}

/** Arrange all artifacts into columns by lineage depth (roots left, descendants to the right). */
export function lineageArrange(artifacts: CanvasArtifact[]): MoveSpec[] {
  if (!artifacts.length) return [];
  const byId = new Map(artifacts.map((a) => [a.id, a]));
  const depth = new Map<string, number>();
  const visiting = new Set<string>();
  const depthOf = (a: CanvasArtifact): number => {
    const known = depth.get(a.id);
    if (known !== undefined) return known;
    if (visiting.has(a.id)) return 0;
    visiting.add(a.id);
    const ps = lineageParents(a)
      .map((id) => byId.get(id))
      .filter(Boolean) as CanvasArtifact[];
    const d = ps.length ? 1 + Math.max(...ps.map(depthOf)) : 0;
    visiting.delete(a.id);
    depth.set(a.id, d);
    return d;
  };
  artifacts.forEach(depthOf);

  // Pull parentless auxiliary roots (e.g. standalone textures/references) next to their earliest child column.
  const childrenOf = new Map<string, string[]>();
  for (const a of artifacts) {
    for (const pid of lineageParents(a)) {
      if (!byId.has(pid)) continue;
      const list = childrenOf.get(pid);
      if (list) list.push(a.id);
      else childrenOf.set(pid, [a.id]);
    }
  }
  for (const a of artifacts) {
    const hasParent = lineageParents(a).some((pid) => byId.has(pid));
    if (hasParent) continue;
    const kids = childrenOf.get(a.id);
    if (!kids?.length) continue;
    const minChildDepth = Math.min(...kids.map((id) => depth.get(id) ?? 0));
    if (minChildDepth > 1) depth.set(a.id, minChildDepth - 1);
  }

  const b = boundsOf(artifacts)!;
  const cols = new Map<number, CanvasArtifact[]>();
  for (const a of artifacts) {
    const d = depth.get(a.id) ?? 0;
    if (!cols.has(d)) cols.set(d, []);
    cols.get(d)!.push(a);
  }
  const placedY = new Map<string, number>();
  const moves: MoveSpec[] = [];
  let x = b.x;
  const maxDepth = Math.max(...cols.keys());
  for (let d = 0; d <= maxDepth; d++) {
    const col = cols.get(d) ?? [];
    const parentY = (a: CanvasArtifact) => {
      const ys = lineageParents(a)
        .map((id) => placedY.get(id))
        .filter((v): v is number => v !== undefined);
      return ys.length ? ys.reduce((s, v) => s + v, 0) / ys.length : undefined;
    };
    col.sort((p, q) => (parentY(p) ?? p.y) - (parentY(q) ?? q.y) || p.y - q.y);
    let y = b.y;
    for (const a of col) {
      const py = parentY(a);
      const target = Math.max(y, py !== undefined ? Math.round(py) : y);
      moves.push({ id: a.id, x: Math.round(x), y: Math.round(target) });
      placedY.set(a.id, target);
      y = target + a.h + GAP;
    }
    const colW = col.length ? Math.max(...col.map((a) => a.w)) : 280;
    x += colW + 120;
  }
  return moves;
}
