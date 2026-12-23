import { Brush, Film, Maximize2, Play, Trash2 } from "lucide-react";
import { memo, useState, type MouseEvent, type PointerEvent } from "react";
import { artifactCaption, useArtifactSrc } from "../../lib/artifact";
import type { CanvasArtifact } from "../../types";

export type ResizeCorner = "nw" | "ne" | "sw" | "se";

interface Props {
  w?: number;
  h?: number;
  preferFullRes?: boolean;
  /** Enables background repair of corrupt cached thumbnails. */
  spaceDir?: string;
  onResizeStart?: (e: PointerEvent<HTMLDivElement>, id: string, corner: ResizeCorner) => void;
  artifact: CanvasArtifact;
  x: number;
  y: number;
  selectionIndex: number; // -1 when not selected
  hovered: boolean;
  onPointerDown: (e: PointerEvent<HTMLDivElement>, id: string) => void;
  onContextMenu: (e: MouseEvent<HTMLDivElement>, id: string) => void;
  onHover: (id: string | null) => void;
  onOpenMask: (id: string) => void;
  onOpenLightbox: (id: string) => void;
  onDelete: (id: string) => void;
}

export const ArtifactCard = memo(function ArtifactCard({
  artifact: a,
  w = a.w,
  h = a.h,
  preferFullRes = false,
  spaceDir,
  onResizeStart,
  x,
  y,
  selectionIndex,
  hovered,
  onPointerDown,
  onContextMenu,
  onHover,
  onOpenMask,
  onOpenLightbox,
  onDelete,
}: Props) {
  const selected = selectionIndex >= 0;
  const isMask = a.mediaKind === "mask";
  const isVideo = a.mediaKind === "video";
  const { src, onError } = useArtifactSrc(a, preferFullRes, spaceDir);
  // Keyed by source, so a replaced file gets another try.
  const [failedSrc, setFailedSrc] = useState<string | null>(null);
  const unplayable = isVideo && failedSrc === src;

  const stop = (e: PointerEvent | MouseEvent) => e.stopPropagation();

  return (
    <div
      data-item="artifact"
      className="group absolute"
      style={{ left: x, top: y, width: w, height: h }}
      onPointerDown={(e) => onPointerDown(e, a.id)}
      onContextMenu={(e) => onContextMenu(e, a.id)}
      onDoubleClick={(e) => {
        e.stopPropagation();
        onOpenLightbox(a.id);
      }}
      onMouseEnter={(e) => {
        onHover(a.id);
        if (isVideo) void e.currentTarget.querySelector("video")?.play().catch(() => {});
      }}
      onMouseLeave={(e) => {
        onHover(null);
        if (isVideo) e.currentTarget.querySelector("video")?.pause();
      }}
    >
      <div
        className={`relative h-full w-full overflow-hidden rounded-[10px] border-[0.5px] transition-[box-shadow,border-color] duration-100 ${
          isMask ? "checker" : "bg-band"
        } ${
          selected
            ? "border-accent shadow-[0_0_0_0.5px_var(--color-accent),0_8px_24px_rgba(0,0,0,0.35)]"
            : a.recipe?.stage === "draft"
              ? "border-dashed border-tint/[0.18]"
            : hovered
              ? "border-tint/[0.18] shadow-[0_8px_24px_rgba(0,0,0,0.35)]"
              : "border-line shadow-[0_4px_16px_rgba(0,0,0,0.28)]"
        }`}
      >
        {unplayable ? (
          <div className="flex h-full w-full items-center justify-center p-2">
            <button
              title="크게 보기"
              className="flex max-w-full items-center gap-1.5 rounded-[6px] border-[0.5px] border-line-2 bg-base px-2 py-1 text-[12px] text-fg-muted hover:text-fg"
              onPointerDown={stop}
              onDoubleClick={stop}
              onClick={() => onOpenLightbox(a.id)}
            >
              <Film size={13} className="shrink-0" />
              <span className="truncate">영상 · 외부 앱에서 재생</span>
            </button>
          </div>
        ) : isVideo ? (
          <video
            src={src}
            className="pointer-events-none h-full w-full object-contain"
            muted
            loop
            playsInline
            preload="metadata"
            onError={() => setFailedSrc(src)}
            // Audio-only decoding raises no error but has no picture either.
            onLoadedMetadata={(e) => !e.currentTarget.videoWidth && setFailedSrc(src)}
          />
        ) : (
          <img
            src={src}
            alt={artifactCaption(a)}
            onError={onError}
            draggable={false}
            className={`pointer-events-none h-full w-full object-contain ${isMask ? "opacity-80 mix-blend-screen" : ""}`}
          />
        )}
        {isMask && <div className="pointer-events-none absolute inset-0 bg-danger/25 mix-blend-multiply" />}

        {/* Kind badges */}
        <div className="pointer-events-none absolute right-2 bottom-1 z-10 flex gap-1">
          {a.recipe?.stage === "draft" && <span className="stage-pill">시안</span>}
          {isVideo && !unplayable && (
            <span className="flex h-[20px] items-center gap-1 rounded-[4px] bg-black/60 px-1.5 text-[12px] text-white">
              <Play size={10} fill="currentColor" /> 영상
            </span>
          )}
          {isMask && (
            <span className="flex h-[20px] items-center rounded-[4px] bg-black/60 px-1.5 text-[12px] text-white">
              마스크
            </span>
          )}
        </div>

        {/* Hover caption */}
        <div className="pointer-events-none absolute inset-x-0 bottom-0 bg-black/75 px-2.5 py-1.5 opacity-0 transition-opacity duration-150 group-hover:opacity-100 group-focus-within:opacity-100">
          <div className="truncate pr-16 text-[12px] text-white">{artifactCaption(a)}</div>
          {(a.recipe?.method || a.recipe?.model) && <div className="truncate pr-16 text-[11px] text-white/70">{a.recipe.method || a.recipe.model}</div>}
        </div>

        {/* Hover micro-actions */}
        <div
          className="absolute top-1.5 right-1.5 flex gap-0.5 rounded-[8px] border-[0.5px] border-line-2 bg-base p-0.5 opacity-0 shadow-[0_4px_12px_rgba(0,0,0,0.3)] transition-opacity duration-100 group-hover:opacity-100 group-focus-within:opacity-100"
          onPointerDown={stop}
          onDoubleClick={stop}
        >
          {a.mediaKind === "image" && (
            <button title="브러시 마스크" className="icon-btn h-[24px]! w-[24px]!" onClick={() => onOpenMask(a.id)}>
              <Brush size={15} />
            </button>
          )}
          <button title="크게 보기" className="icon-btn h-[24px]! w-[24px]!" onClick={() => onOpenLightbox(a.id)}>
            <Maximize2 size={15} />
          </button>
          <button title="삭제" className="icon-btn h-[24px]! w-[24px]! hover:text-danger!" onClick={() => onDelete(a.id)}>
            <Trash2 size={15} />
          </button>
        </div>
      </div>

      {onResizeStart && (["nw", "ne", "sw", "se"] as const).map((corner) => (
        <div
          key={corner}
          data-corner={corner}
          className="absolute z-20 grid size-[14px] touch-none place-items-center"
          style={{
            [corner.includes("n") ? "top" : "bottom"]: -7,
            [corner.includes("w") ? "left" : "right"]: -7,
            cursor: corner === "nw" || corner === "se" ? "nwse-resize" : "nesw-resize",
          }}
          onDoubleClick={stop}
          onPointerDown={(e) => {
            e.stopPropagation();
            onResizeStart(e, a.id, corner);
          }}
        >
          <span className={`size-[7px] rounded-full border border-base bg-fg-soft shadow-sm ${selected ? "" : "opacity-0 group-hover:opacity-100"}`} />
        </div>
      ))}

      {/* Ordered selection badge */}
      {selected && (
        <div className="pointer-events-none absolute -top-2 left-3 flex h-[20px] min-w-[20px] items-center justify-center rounded-full bg-accent px-1.5 text-[12px] font-semibold text-on-accent tabular-nums shadow-[0_2px_6px_rgba(0,0,0,0.4)]">
          {selectionIndex + 1}
        </div>
      )}
    </div>
  );
});
