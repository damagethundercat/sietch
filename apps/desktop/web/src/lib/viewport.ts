import { boundsOf, clamp, intersects, ZOOM_MAX, ZOOM_MIN, type Rect } from "./layout";

export interface View {
  x: number;
  y: number;
  z: number;
}
export interface Size {
  w: number;
  h: number;
}
/**
 * How the current view came about.
 * `fit`: framed by the app, so a resize frames it again.
 * `follow`: not touched since a card arrived or was focused, so what was in view stays in view.
 * `manual`: the user panned or zoomed, so the zoom never changes.
 */
export type ViewMode = "fit" | "follow" | "manual";

/** Space kept free around artwork: the bottom holds the zoom and selection pills. */
const SIDE = 16;
const BOTTOM = 52;
/** Screen pixels of the anchor item that stay inside a shrunk viewport. */
const MIN_VISIBLE = 120;

export function fitView(bounds: Rect | null, { w, h }: Size, top: number): View {
  const ch = h - top;
  if (!bounds) return { x: w / 2, y: top + ch / 2, z: 1 };
  const padX = clamp(w * 0.1, 24, 80);
  const padY = clamp(ch * 0.15, 40, 80);
  const z = clamp(Math.min((w - padX * 2) / Math.max(bounds.w, 1), (ch - padY * 2) / Math.max(bounds.h, 1), 1.25), ZOOM_MIN, ZOOM_MAX);
  return { x: w / 2 - (bounds.x + bounds.w / 2) * z, y: top + ch / 2 - (bounds.y + bounds.h / 2) * z, z };
}

const toScreen = (r: Rect, v: View): Rect => ({ x: v.x + r.x * v.z, y: v.y + r.y * v.z, w: r.w * v.z, h: r.h * v.z });
/** Length shared by two spans given as start and size. */
const overlap = (a: number, aw: number, b: number, bw: number) => Math.min(a + aw, b + bw) - Math.max(a, b);

/**
 * The view for a resized viewport, always derived from the view and size before the resize,
 * so dragging a divider back and forth ends where it started.
 */
export function resizeView(base: View, from: Size, to: Size, top: number, mode: ViewMode, items: Rect[], selected: Rect[]): View {
  if (mode === "fit") return fitView(boundsOf(items), to, top);
  const view = { x: base.x + (to.w - from.w) / 2, y: base.y + (to.h - from.h) / 2, z: base.z };
  const window = { x: 0, y: top, w: from.w, h: from.h - top };
  const inView = (r: Rect) => intersects(toScreen(r, base), window);
  const visible = selected.some(inView) ? selected.filter(inView) : items.filter(inView);
  if (!visible.length) return view;

  if (mode === "follow") {
    const bounds = boundsOf(visible)!;
    const was = toScreen(bounds, base);
    // Margins never exceed what the content had before, so the first pixel of a resize cannot jump.
    const left = Math.min(SIDE, was.x);
    const above = Math.min(SIDE, was.y - top);
    const right = Math.min(SIDE, from.w - was.x - was.w);
    const below = Math.min(BOTTOM, from.h - was.y - was.h);
    if (Math.min(left, above, right, below) >= 0) {
      const w = to.w - left - right;
      const h = to.h - top - above - below;
      const z = Math.max(Math.min(base.z, ZOOM_MIN), Math.min(base.z, w / bounds.w, h / bounds.h));
      // Zoom around the viewport center, then slide the content back inside.
      const k = z / view.z;
      const x = to.w / 2 - (to.w / 2 - view.x) * k;
      const y = to.h / 2 - (to.h / 2 - view.y) * k;
      const slide = (v: number, start: number, room: number, size: number) => clamp(v, start, Math.max(start, start + room - size));
      return {
        x: slide(x + bounds.x * z, left, w, bounds.w * z) - bounds.x * z,
        y: slide(y + bounds.y * z, top + above, h, bounds.h * z) - bounds.y * z,
        z,
      };
    }
  }

  // The most visible item must not leave a shrinking viewport.
  const share = (r: Rect) => {
    const s = toScreen(r, base);
    return overlap(s.x, s.w, 0, from.w) * overlap(s.y, s.h, top, from.h - top);
  };
  const anchor = visible.reduce((best, r) => (share(r) > share(best) ? r : best));
  const was = toScreen(anchor, base);
  const now = toScreen(anchor, view);
  const keep = (pos: number, size: number, start: number, room: number, before: number) => {
    const need = Math.min(MIN_VISIBLE, before, room);
    return clamp(pos, start + need - size, start + room - need) - pos;
  };
  return {
    x: view.x + keep(now.x, now.w, 0, to.w, overlap(was.x, was.w, 0, from.w)),
    y: view.y + keep(now.y, now.h, top, Math.max(1, to.h - top), overlap(was.y, was.h, top, from.h - top)),
    z: view.z,
  };
}
