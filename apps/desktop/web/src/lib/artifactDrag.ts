import { useSyncExternalStore } from "react";

/** Canvas cards being dragged, shared with the plugin panels of this window that can take them. */
export interface ArtifactDrag {
  ids: string[];
  /** The accepting panel under the pointer. */
  over: Element | null;
}

let drag: ArtifactDrag | null = null;
const listeners = new Set<() => void>();
const targets = new Map<Element, (ids: string[]) => void>();

function publish(next: ArtifactDrag | null) {
  drag = next;
  listeners.forEach((fn) => fn());
}

/** The element must carry `data-artifact-drop-target`. */
export function registerDropTarget(el: Element, drop: (ids: string[]) => void): () => void {
  targets.set(el, drop);
  return () => {
    if (targets.get(el) === drop) targets.delete(el);
  };
}

/** Reports the pointer of a running card drag. True while it is over a panel that takes the cards. */
export function moveArtifactDrag(ids: ReadonlySet<string>, clientX: number, clientY: number): boolean {
  const hit = document.elementFromPoint(clientX, clientY)?.closest("[data-artifact-drop-target]");
  const over = hit && targets.has(hit) ? hit : null;
  if (!drag || drag.over !== over) publish({ ids: [...ids], over });
  return !!over;
}

/** Must follow every drag, however it ends. With `drop`, the panel under the pointer receives the cards. */
export function endArtifactDrag(drop = false) {
  const last = drag;
  if (!last) return;
  publish(null);
  if (drop && last.over) targets.get(last.over)?.(last.ids);
}

const subscribe = (fn: () => void) => {
  listeners.add(fn);
  return () => { listeners.delete(fn); };
};
export const useArtifactDrag = () => useSyncExternalStore(subscribe, () => drag);
