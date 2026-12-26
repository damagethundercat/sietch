import { Film, Music } from "lucide-react";
import type { CSSProperties } from "react";
import { useArtifactPreview } from "../lib/artifact";
import type { CanvasArtifact } from "../types";

/**
 * Preview of an artifact outside the canvas: its picture, a video's poster, or an icon for audio.
 * A video without a usable poster decodes its first frame, or shows an icon when `still`.
 */
export function MediaThumb({ a, spaceDir, className = "", iconSize = 14, still = false, lazy = false, style }: {
  a: CanvasArtifact; spaceDir?: string; className?: string; iconSize?: number; still?: boolean; lazy?: boolean; style?: CSSProperties;
}) {
  const { kind, src, onError } = useArtifactPreview(a, spaceDir);
  if (kind === "image") return <img src={src} onError={onError} alt="" loading={lazy ? "lazy" : undefined} draggable={false} className={`object-cover ${className}`} style={style} />;
  if (kind === "video" && !still) return <video src={src} muted playsInline preload="metadata" className={`object-cover ${className}`} style={style} />;
  const Icon = kind === "audio" ? Music : Film;
  return <span className={`flex items-center justify-center bg-band text-fg-muted ${className}`} style={style}><Icon size={iconSize} /></span>;
}
