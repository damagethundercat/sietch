import { useCallback, useState } from "react";
import { mediaSrc } from "../api";
import type { CanvasArtifact } from "../types";

/** Display caption shared by every artifact surface. */
export function artifactCaption(a: CanvasArtifact): string {
  return a.label || a.recipe?.summary || a.recipe?.prompt || a.filename;
}

// Thumbnail paths that failed to load this session (corrupt or deleted cache file).
const failedThumbs = new Set<string>();

/**
 * Media source for preview surfaces: the cached thumbnail when available,
 * falling back to the original `filePath` if the thumbnail fails to load.
 * Videos (and `preferFullRes`) always use the original.
 */
export function useArtifactSrc(a: CanvasArtifact, preferFullRes = false) {
  const [, rerender] = useState(0);
  const thumb =
    a.mediaKind !== "video" && !preferFullRes && a.thumbPath && !failedThumbs.has(a.thumbPath) ? a.thumbPath : undefined;
  const onError = useCallback(() => {
    if (!thumb) return;
    failedThumbs.add(thumb);
    rerender((n) => n + 1);
  }, [thumb]);
  return { src: mediaSrc(thumb ?? a.filePath), onError: thumb ? onError : undefined };
}
