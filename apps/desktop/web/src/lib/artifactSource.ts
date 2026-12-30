import type { CanvasArtifact, MediaKind, SpaceBoard } from "../types";

/** URLs that failed to load this session. */
export interface SourceFailures {
  thumbs: Set<string>;
  files: Set<string>;
}

export interface ArtifactSource {
  src: string;
  /** `src` is the thumbnail, or a video's poster, rather than the original file. */
  thumb: boolean;
  /** Neither the thumbnail nor the original can be loaded. */
  failed: boolean;
}

export type PreviewKind = "image" | "video" | "audio" | "missing";

/** The thumbnail while it is usable, then the original file. */
export function resolveSource(thumbUrl: string | undefined, fileUrl: string, failures: SourceFailures): ArtifactSource {
  if (thumbUrl && !failures.thumbs.has(thumbUrl)) return { src: thumbUrl, thumb: true, failed: false };
  return { src: fileUrl, thumb: false, failed: failures.files.has(fileUrl) };
}

/** Records that `source` did not load. False when that was already known. */
export function recordFailure(source: ArtifactSource, failures: SourceFailures): boolean {
  const known = source.thumb ? failures.thumbs : failures.files;
  if (known.has(source.src)) return false;
  known.add(source.src);
  return true;
}

/** A video counts as an image while its poster is usable. Audio never loads its file for a preview. */
export function previewKind(mediaKind: MediaKind, source: ArtifactSource): PreviewKind {
  if (mediaKind === "audio") return "audio";
  if (source.failed) return "missing";
  return mediaKind === "video" && !source.thumb ? "video" : "image";
}

/** Whether an item is known to be gone from the canvas. Unknown, so false, until the board has loaded. */
export function isArtifactDeleted(id: string, board: Pick<SpaceBoard, "artifacts"> | null | undefined): boolean {
  return !!board && !board.artifacts.some((a: CanvasArtifact) => a.id === id);
}
