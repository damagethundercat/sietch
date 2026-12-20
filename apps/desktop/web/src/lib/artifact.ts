import { useCallback, useSyncExternalStore } from "react";
import { api, isTauri, mediaSrc } from "../api";
import type { CanvasArtifact } from "../types";

/** Display caption shared by every artifact surface. */
export function artifactCaption(a: CanvasArtifact): string {
  return a.label || a.recipe?.summary || a.recipe?.prompt || a.filename;
}

// Thumbnail URLs that failed to load this session (corrupt or deleted cache file).
const failedThumbs = new Set<string>();
// Repair attempts per thumb path. A completed repair (fresh path or "cannot repair") is final, so
// a still-broken result cannot loop; a transient IPC failure may retry after a cooldown, a few times.
const REPAIR_COOLDOWN_MS = 60_000;
const MAX_REPAIR_TRIES = 3;
const repairs = new Map<string, { at: number; tries: number; done: boolean }>();
// Artifact id -> repaired thumbnail URL, valid while the board still reports `from` as thumbPath.
const repaired = new Map<string, { from: string; url: string }>();
const listeners = new Set<() => void>();
let version = 0;

function bump() {
  version++;
  listeners.forEach((fn) => fn());
}
function subscribe(fn: () => void) {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

function requestRepair(spaceDir: string, a: CanvasArtifact, thumbPath: string, failedUrl: string) {
  const prev = repairs.get(thumbPath);
  if (prev && (prev.done || prev.tries >= MAX_REPAIR_TRIES || Date.now() - prev.at < REPAIR_COOLDOWN_MS)) return;
  const attempt = { at: Date.now(), tries: (prev?.tries ?? 0) + 1, done: false };
  repairs.set(thumbPath, attempt);
  api.repairThumbnail(spaceDir, a.id).then(
    (fresh) => {
      attempt.done = true;
      if (!fresh) return;
      const base = mediaSrc(fresh);
      // Same path rewritten in place: bust the webview cache (asset protocol URLs only).
      const url = fresh === thumbPath && isTauri ? `${base}${base.includes("?") ? "&" : "?"}v=${Date.now()}` : base;
      repaired.set(a.id, { from: thumbPath, url });
      failedThumbs.delete(failedUrl);
      bump();
    },
    () => {
      // Transient failure: after the cooldown, try the thumbnail again; a fresh error re-requests repair.
      if (attempt.tries >= MAX_REPAIR_TRIES) return;
      window.setTimeout(() => {
        failedThumbs.delete(failedUrl);
        bump();
      }, REPAIR_COOLDOWN_MS);
    },
  );
}

/**
 * Media source for preview surfaces: the cached thumbnail when available,
 * falling back to the original `filePath` if the thumbnail fails to load.
 * With `spaceDir`, a failed thumbnail is regenerated in the background once.
 * Videos (and `preferFullRes`) always use the original.
 */
export function useArtifactSrc(a: CanvasArtifact, preferFullRes = false, spaceDir?: string) {
  useSyncExternalStore(subscribe, () => version);
  const thumbPath = a.mediaKind !== "video" && !preferFullRes ? a.thumbPath : undefined;
  const fix = thumbPath ? repaired.get(a.id) : undefined;
  const thumbUrl = thumbPath ? (fix && fix.from === thumbPath ? fix.url : mediaSrc(thumbPath)) : undefined;
  const thumb = thumbUrl && !failedThumbs.has(thumbUrl) ? thumbUrl : undefined;
  const onError = useCallback(() => {
    if (!thumb || !thumbPath) return;
    failedThumbs.add(thumb);
    if (spaceDir) requestRepair(spaceDir, a, thumbPath, thumb);
    bump();
  }, [thumb, thumbPath, spaceDir, a]);
  return { src: thumb ?? mediaSrc(a.filePath), onError: thumb ? onError : undefined };
}
