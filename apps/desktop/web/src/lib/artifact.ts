import { useCallback, useSyncExternalStore } from "react";
import { api, isTauri, mediaSrc } from "../api";
import type { CanvasArtifact } from "../types";
import { previewKind, recordFailure, resolveSource, type PreviewKind, type SourceFailures } from "./artifactSource";

/** Display caption shared by every artifact surface. */
export function artifactCaption(a: CanvasArtifact): string {
  return a.label || a.recipe?.summary || a.recipe?.prompt || a.filename;
}

/** `0:08`, `1:40`, `1:02:05`. Empty when the length is unknown. */
export function formatDuration(secs?: number): string {
  if (typeof secs !== "number" || !Number.isFinite(secs) || secs < 0) return "";
  const total = Math.floor(secs);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const pad = (n: number) => String(n).padStart(2, "0");
  return hours ? `${hours}:${pad(minutes)}:${pad(total % 60)}` : `${minutes}:${pad(total % 60)}`;
}

/** Short format name such as `MP3`, from the extension or else the MIME type. */
export function audioFormat(filename: string, mimeType = ""): string {
  const ext = /\.([a-z0-9]{2,5})$/i.exec(filename)?.[1] ?? mimeType.split("/")[1]?.replace(/^x-/, "") ?? "";
  return ext.toUpperCase();
}

// Thumbnail URLs (corrupt or deleted cache file) and original file URLs that failed to load this session.
const failedThumbs = new Set<string>();
const failedSources = new Set<string>();
const failures: SourceFailures = { thumbs: failedThumbs, files: failedSources };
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
 * `thumb` tells which one `src` is, and `failed` that neither loads.
 * With `spaceDir`, a failed thumbnail is regenerated in the background once.
 * Videos, audio (and `preferFullRes`) always use the original.
 */
export function useArtifactSrc(a: CanvasArtifact, preferFullRes = false, spaceDir?: string) {
  useSyncExternalStore(subscribe, () => version);
  const thumbPath = a.mediaKind !== "video" && a.mediaKind !== "audio" && !preferFullRes ? a.thumbPath : undefined;
  const fix = thumbPath ? repaired.get(a.id) : undefined;
  const thumbUrl = thumbPath ? (fix && fix.from === thumbPath ? fix.url : mediaSrc(thumbPath)) : undefined;
  const { src, thumb, failed } = resolveSource(thumbUrl, mediaSrc(a.filePath), failures);
  const onError = useCallback(() => {
    const fresh = recordFailure({ src, thumb, failed }, failures);
    if (thumb && thumbPath && spaceDir) requestRepair(spaceDir, a, thumbPath, src);
    if (fresh) bump();
  }, [src, thumb, failed, thumbPath, spaceDir, a]);
  return { src, thumb, failed, onError };
}

/** What to draw for an artifact outside the canvas. A video counts as an image while its poster is usable. */
export function useArtifactPreview(a: CanvasArtifact, spaceDir?: string): { kind: PreviewKind; src: string; onError: () => void } {
  // Posters share the image thumbnails' failure tracking and repair, which the hook skips for videos.
  const { onError, ...source } = useArtifactSrc(a.mediaKind === "video" ? { ...a, mediaKind: "image" } : a, false, spaceDir);
  return { kind: previewKind(a.mediaKind, source), src: source.src, onError };
}
