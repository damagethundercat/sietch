import { Brush, Maximize2, Play, Trash2 } from "lucide-react";
import { memo, type MouseEvent, type PointerEvent } from "react";
import { mediaSrc } from "../../api";
import type { CanvasArtifact } from "../../types";

interface Props {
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

function caption(a: CanvasArtifact) {
  return a.label || a.recipe?.prompt || a.filename;
}

export const ArtifactCard = memo(function ArtifactCard({
  artifact: a,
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
  const src = mediaSrc(a.filePath);
  const isMask = a.mediaKind === "mask";
  const isVideo = a.mediaKind === "video";

  const stop = (e: PointerEvent | MouseEvent) => e.stopPropagation();

  return (
    <div
      data-item="artifact"
      className="group absolute"
      style={{ left: x, top: y, width: a.w, height: a.h }}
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
        className={`relative h-full w-full overflow-hidden rounded-[10px] border transition-[box-shadow,border-color] duration-150 ${
          isMask ? "checker" : "bg-slate"
        } ${
          selected
            ? "border-sand shadow-[0_0_0_1px_#d99b52,0_12px_40px_rgba(217,155,82,0.16)]"
            : hovered
              ? "border-hairline-2 shadow-[0_10px_32px_rgba(0,0,0,0.45)]"
              : "border-hairline shadow-[0_6px_22px_rgba(0,0,0,0.35)]"
        }`}
      >
        {isVideo ? (
          <video src={src} className="pointer-events-none h-full w-full object-contain" muted loop playsInline preload="metadata" />
        ) : (
          <img
            src={src}
            alt={caption(a)}
            draggable={false}
            className={`pointer-events-none h-full w-full object-contain ${isMask ? "opacity-80 mix-blend-screen" : ""}`}
          />
        )}
        {isMask && <div className="pointer-events-none absolute inset-0 bg-crimson/25 mix-blend-multiply" />}

        {/* Kind badges */}
        <div className="pointer-events-none absolute right-2 bottom-2 flex gap-1">
          {isVideo && (
            <span className="flex items-center gap-1 rounded-[5px] bg-black/65 px-1.5 py-0.5 text-[10px] font-semibold tracking-wider text-ink/90 backdrop-blur">
              <Play size={9} fill="currentColor" /> VIDEO
            </span>
          )}
          {isMask && (
            <span className="rounded-[5px] border border-crimson/50 bg-crimson/20 px-1.5 py-0.5 text-[10px] font-semibold tracking-wider text-[#ffb4ae] backdrop-blur">
              MASK
            </span>
          )}
        </div>

        {/* Hover caption */}
        <div className="pointer-events-none absolute inset-x-0 bottom-0 bg-gradient-to-t from-black/80 via-black/35 to-transparent px-2.5 pt-6 pb-2 opacity-0 transition-opacity duration-150 group-hover:opacity-100">
          <div className="truncate pr-16 text-[11.5px] text-ink/90">{caption(a)}</div>
        </div>

        {/* Hover micro-actions */}
        <div
          className="absolute top-1.5 right-1.5 flex gap-0.5 rounded-[8px] border border-white/5 bg-black/55 p-0.5 opacity-0 backdrop-blur transition-opacity duration-150 group-hover:opacity-100"
          onPointerDown={stop}
          onDoubleClick={stop}
        >
          {a.mediaKind === "image" && (
            <button title="브러시 마스크" className="icon-btn h-6! w-6!" onClick={() => onOpenMask(a.id)}>
              <Brush size={13} />
            </button>
          )}
          <button title="크게 보기" className="icon-btn h-6! w-6!" onClick={() => onOpenLightbox(a.id)}>
            <Maximize2 size={13} />
          </button>
          <button title="삭제" className="icon-btn h-6! w-6! hover:text-crimson!" onClick={() => onDelete(a.id)}>
            <Trash2 size={13} />
          </button>
        </div>
      </div>

      {/* Ordered selection badge */}
      {selected && (
        <div className="pointer-events-none absolute -top-2.5 -left-2.5 flex h-[22px] min-w-[22px] items-center justify-center rounded-full bg-sand px-1.5 text-[11.5px] font-bold text-[#17120b] shadow-[0_2px_10px_rgba(217,155,82,0.45)]">
          {selectionIndex + 1}
        </div>
      )}
    </div>
  );
});
