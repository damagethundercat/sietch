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
/** Card size for media of the given pixel size. Mirrors `card_size` in store.rs, so a pending card never jumps. */
export function cardSize(width: number, height: number): Size {
  const ratio = width / height;
  let w = clamp(330 * Math.sqrt(ratio), 220, 540);
  const h = w / ratio;
  if (h > 480) w = clamp(480 * ratio, 160, 540);
  else if (h < 140) w = clamp(140 * ratio, 220, 540);
  return { w, h: w / ratio };
}

const SLOT_GAP = 24;

/** The wanted place if it is free, else the nearest free one to its right or below. */
export function freeSlot(want: Rect, taken: Rect[]): Rect {
  if (!taken.some((r) => intersects(want, r))) return want;
  const { w, h } = want;
  const distance = (r: Rect) => Math.hypot(r.x - want.x, r.y - want.y);
  const open: Rect[] = [want];
  const seen = new Set<string>();
  while (open.length) {
    const at = open.reduce((best, r, i) => (distance(r) < distance(open[best]) ? i : best), 0);
    const [slot] = open.splice(at, 1);
    // One pixel less than the gap, so a slot next to a card does not count as touching it.
    const m = SLOT_GAP - 1;
    const hit = taken.find((r) => intersects({ x: slot.x - m, y: slot.y - m, w: w + m * 2, h: h + m * 2 }, r));
    if (!hit) return slot;
    const right = { ...slot, x: Math.max(slot.x + 1, Math.ceil(hit.x + hit.w + SLOT_GAP)) };
    const below = { ...slot, y: Math.max(slot.y + 1, Math.ceil(hit.y + hit.h + SLOT_GAP)) };
    for (const next of [right, below]) {
      const key = `${next.x},${next.y}`;
      if (seen.has(key)) continue;
      seen.add(key);
      open.push(next);
    }
  }
  return want;
}

/** The view moved just enough to show a card, or null if it is in view already. Zooms out only for a card that cannot fit. */
export function revealView(view: View, { w, h }: Size, top: number, card: Rect): View | null {
  const now = toScreen(card, view);
  if (now.x >= 0 && now.y >= top && now.x + now.w <= w && now.y + now.h <= h - BOTTOM) return null;
  const roomW = w - SIDE * 2;
  const roomH = h - top - SIDE - BOTTOM;
  if (roomW <= 0 || roomH <= 0) return null;
  const z = Math.max(Math.min(view.z, ZOOM_MIN), Math.min(view.z, roomW / card.w, roomH / card.h));
  // Zoom around the viewport center, then slide the card inside.
  const k = z / view.z;
  const x = w / 2 - (w / 2 - view.x) * k;
  const y = h / 2 - (h / 2 - view.y) * k;
  const slide = (pos: number, start: number, room: number, size: number) => clamp(pos, start, Math.max(start, start + room - size)) - pos;
  return {
    x: x + slide(x + card.x * z, SIDE, roomW, card.w * z),
    y: y + slide(y + card.y * z, top + SIDE, roomH, card.h * z),
    z,
  };
}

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
