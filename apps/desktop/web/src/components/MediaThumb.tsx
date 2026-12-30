import { Film, ImageOff, Music } from "lucide-react";
import type { CSSProperties } from "react";
import { useArtifactPreview } from "../lib/artifact";
import type { CanvasArtifact } from "../types";

/**
 * Preview of an artifact outside the canvas: its picture, a video's poster, or an icon for audio.
 * A video without a usable poster decodes its first frame, or shows an icon when `still`.
 * A muted icon stands in for media that cannot be loaded, or is known to be `missing`.
 */
export function MediaThumb({ a, spaceDir, className = "", iconSize = 14, still = false, lazy = false, missing = false, style }: {
  a: CanvasArtifact; spaceDir?: string; className?: string; iconSize?: number; still?: boolean; lazy?: boolean; missing?: boolean; style?: CSSProperties;
}) {
  const preview = useArtifactPreview(a, spaceDir);
  const { src, onError } = preview;
  const kind = missing ? "missing" : preview.kind;
  if (kind === "image") return <img src={src} onError={onError} alt="" loading={lazy ? "lazy" : undefined} draggable={false} className={`object-cover ${className}`} style={style} />;
  if (kind === "video" && !still) return <video src={src} onError={onError} muted playsInline preload="metadata" className={`object-cover ${className}`} style={style} />;
  const Icon = a.mediaKind === "audio" ? Music : a.mediaKind === "video" ? Film : ImageOff;
  return <span className={`flex items-center justify-center bg-band ${kind === "missing" ? "text-fg-faint" : "text-fg-muted"} ${className}`} style={style}><Icon size={iconSize} /></span>;
}
