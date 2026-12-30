import { Brush, Film, Maximize2, MousePointerClick, Play, Trash2 } from "lucide-react";
import { memo, useCallback, useEffect, useRef, useState, type MouseEvent, type PointerEvent, type SyntheticEvent } from "react";
import { artifactCaption, useArtifactSrc } from "../../lib/artifact";
import type { CardRendererEntry } from "../../lib/pluginCardRenderers";
import type { CanvasArtifact } from "../../types";
import { AudioCardFace } from "../AudioPlayer";
import { PluginCardFrame } from "./PluginCardFrame";

export type ResizeHandle = "n" | "s" | "e" | "w" | "nw" | "ne" | "sw" | "se";

/**
 * Invisible grips on the card's border. Corners sit above the edges.
 * `--canvas-chrome` keeps them, and the annotation, usable while the canvas is zoomed out.
 */
const HANDLES: [ResizeHandle, string][] = [
  ["n", "inset-x-[7px] top-0 z-10 h-[calc(8px*var(--canvas-chrome,1))] -translate-y-1/2 cursor-ns-resize"],
  ["s", "inset-x-[7px] bottom-0 z-10 h-[calc(8px*var(--canvas-chrome,1))] translate-y-1/2 cursor-ns-resize"],
  ["w", "inset-y-[7px] left-0 z-10 w-[calc(8px*var(--canvas-chrome,1))] -translate-x-1/2 cursor-ew-resize"],
  ["e", "inset-y-[7px] right-0 z-10 w-[calc(8px*var(--canvas-chrome,1))] translate-x-1/2 cursor-ew-resize"],
  ["nw", "top-0 left-0 z-20 size-[calc(14px*var(--canvas-chrome,1))] -translate-1/2 cursor-nwse-resize"],
  ["se", "right-0 bottom-0 z-20 size-[calc(14px*var(--canvas-chrome,1))] translate-1/2 cursor-nwse-resize"],
  ["ne", "top-0 right-0 z-20 size-[calc(14px*var(--canvas-chrome,1))] translate-x-1/2 -translate-y-1/2 cursor-nesw-resize"],
  ["sw", "bottom-0 left-0 z-20 size-[calc(14px*var(--canvas-chrome,1))] -translate-x-1/2 translate-y-1/2 cursor-nesw-resize"],
];

/** Pointer rest before a poster starts playing, so sweeping over cards creates no decoders. */
const PLAY_DWELL_MS = 120;

interface Props {
  w?: number;
  h?: number;
  preferFullRes?: boolean;
  staticVideo?: boolean;
  /** Enables background repair of corrupt cached thumbnails. */
  spaceDir?: string;
  onResizeStart?: (e: PointerEvent<HTMLDivElement>, id: string, handle: ResizeHandle) => void;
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
  editingAnnotation: boolean;
  onEditAnnotation: (id: string) => void;
  /** `null` when editing was cancelled. */
  onAnnotationDone: (id: string, value: string | null) => void;
  /** Plugin page that draws this card. Left out while the canvas has to stay light. */
  cardRenderer?: CardRendererEntry;
  theme: string;
  toast: (message: string, kind?: "info" | "error") => void;
  /** The plugin page takes the pointer instead of the canvas. */
  interactive: boolean;
  /** `null` gives the pointer back to the canvas. */
  onInteractive: (id: string | null) => void;
}

export const ArtifactCard = memo(function ArtifactCard({
  artifact: a,
  w = a.w,
  h = a.h,
  preferFullRes = false,
  staticVideo = false,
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
  editingAnnotation,
  onEditAnnotation,
  onAnnotationDone,
  cardRenderer,
  theme,
  toast,
  interactive,
  onInteractive,
}: Props) {
  const selected = selectionIndex >= 0;
  const isMask = a.mediaKind === "mask";
  const isVideo = a.mediaKind === "video";
  const isAudio = a.mediaKind === "audio";
  const { src, onError } = useArtifactSrc(a, preferFullRes, spaceDir);
  // Keyed by source, so a replaced file gets another try.
  const [failedSrc, setFailedSrc] = useState<string | null>(null);
  const unplayable = isVideo && !staticVideo && failedSrc === src;
  // Posters share the image thumbnails' failure tracking and repair, which the hook skips for
  // videos. `thumb` is only true while the poster is usable; `src` is the video file otherwise.
  const posterSrc = useArtifactSrc(isVideo ? { ...a, mediaKind: "image" } : a, false, spaceDir);
  const poster = isVideo && posterSrc.thumb ? posterSrc.src : undefined;

  const canPlay = hovered && !!poster && !staticVideo && !unplayable;
  const [playVideo, setPlayVideo] = useState(false);
  useEffect(() => {
    if (!canPlay) return;
    const timer = window.setTimeout(() => setPlayVideo(true), PLAY_DWELL_MS);
    return () => {
      window.clearTimeout(timer);
      setPlayVideo(false);
    };
  }, [canPlay]);

  const stop = (e: PointerEvent | MouseEvent) => e.stopPropagation();
  const exitInteractive = useCallback(() => onInteractive(null), [onInteractive]);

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
            : hovered
              ? "border-tint/[0.18] shadow-[0_8px_24px_rgba(0,0,0,0.35)]"
              : "border-line shadow-[0_4px_16px_rgba(0,0,0,0.28)]"
        }`}
      >
        {poster && (
          <img key={poster} src={poster} alt={artifactCaption(a)} draggable={false} onError={posterSrc.onError}
            className="pointer-events-none h-full w-full object-contain" />
        )}
        {staticVideo ? (
          !poster && (
            <div className="pointer-events-none flex h-full w-full items-center justify-center bg-band">
              <Film size={18} className="text-fg-faint" />
            </div>
          )
        ) : unplayable ? (
          <div className="absolute inset-0 flex items-center justify-center p-2">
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
        ) : poster ? (
          canPlay && playVideo && <HoverVideo key={src} src={src} onUnplayable={() => setFailedSrc(src)} />
        ) : isVideo ? (
          <video
            src={src}
            className="pointer-events-none h-full w-full object-contain"
            autoPlay={hovered}
            muted
            loop
            playsInline
            preload="metadata"
            onError={() => setFailedSrc(src)}
            // Audio-only decoding raises no error but has no picture either.
            onLoadedMetadata={(e) => !e.currentTarget.videoWidth && setFailedSrc(src)}
          />
        ) : isAudio ? (
          <AudioCardFace a={a} w={w} h={h} />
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

        {cardRenderer && spaceDir && (
          <PluginCardFrame {...cardRenderer} artifact={a} spaceDir={spaceDir} theme={theme} selected={selected} hovered={hovered}
            interactive={interactive} onExitInteractive={exitInteractive} onOpenLightbox={onOpenLightbox} toast={toast} />
        )}

        {/* Kind badges */}
        <div className="pointer-events-none absolute right-2 bottom-1 z-10 flex gap-1">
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

        {/* Hover caption. An audio card shows its own, and has its controls here. */}
        {!isAudio && !interactive && <div className="pointer-events-none absolute inset-x-0 bottom-0 bg-black/75 px-2.5 py-1.5 opacity-0 transition-opacity duration-150 group-hover:opacity-100 group-focus-within:opacity-100">
          <div className="truncate pr-16 text-[12px] text-white">{artifactCaption(a)}</div>
          {(a.recipe?.method || a.recipe?.model) && <div className="truncate pr-16 text-[11px] text-white/70">{a.recipe.method || a.recipe.model}</div>}
        </div>}

        {/* Hover micro-actions */}
        <div
          className="absolute top-1.5 right-1.5 flex gap-0.5 rounded-[8px] border-[0.5px] border-line-2 bg-base p-0.5 opacity-0 shadow-[0_4px_12px_rgba(0,0,0,0.3)] transition-opacity duration-100 group-hover:opacity-100 group-focus-within:opacity-100"
          onPointerDown={stop}
          onDoubleClick={stop}
        >
          {cardRenderer?.renderer.interactive && (
            <button title="카드 조작 모드" aria-label="카드 조작 모드" aria-pressed={interactive}
              className={`icon-btn h-[24px]! w-[24px]! ${interactive ? "bg-hover text-accent!" : ""}`}
              onClick={(e) => {
                // Canvas shortcuts such as Escape pause while a button has the focus.
                e.currentTarget.blur();
                onInteractive(interactive ? null : a.id);
              }}>
              <MousePointerClick size={15} />
            </button>
          )}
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

      {onResizeStart && HANDLES.map(([handle, className]) => (
        <div
          key={handle}
          data-handle={handle}
          className={`absolute touch-none ${className}`}
          onDoubleClick={stop}
          onPointerDown={(e) => onResizeStart(e, a.id, handle)}
        />
      ))}

      {/* Selection order and annotation share one row above the card, so they never overlap.
          The label written by agents and imports only shows in the hover caption and the lightbox. */}
      {(selected || editingAnnotation || a.annotation) && (
        <div
          className={`absolute bottom-full left-0 mb-[3px] flex h-[20px] max-w-[calc(100%/var(--canvas-chrome,1))] min-w-0 origin-bottom-left scale-(--canvas-chrome) items-center gap-1.5 ${editingAnnotation ? "w-full" : ""} ${a.annotation ? "" : "pointer-events-none"}`}
          // On the whole row: the first click selects the card, which puts the badge under the pointer.
          onDoubleClick={(e) => {
            e.stopPropagation();
            onEditAnnotation(a.id);
          }}
        >
          {selected && (
            <span className="flex h-[18px] min-w-[18px] shrink-0 items-center justify-center rounded-full bg-accent px-1 text-[11px] font-semibold text-on-accent tabular-nums [text-shadow:none]">
              {selectionIndex + 1}
            </span>
          )}
          {editingAnnotation ? (
            <AnnotationInput initial={a.annotation ?? ""} onDone={(value) => onAnnotationDone(a.id, value)} />
          ) : a.annotation ? (
            <span data-annotation title={a.annotation} className="min-w-0 truncate text-[11px] leading-[16px] text-fg-muted">{a.annotation}</span>
          ) : null}
        </div>
      )}
    </div>
  );
});

/** Plays over the poster, which stays visible until the first frame is ready. */
function HoverVideo({ src, onUnplayable }: { src: string; onUnplayable: () => void }) {
  const ref = useRef<HTMLVideoElement>(null);
  const [ready, setReady] = useState(false);
  // A detached element keeps its decoder until collected, so the source is released explicitly.
  // Setting it here as well lets the effect run twice under StrictMode.
  useEffect(() => {
    const video = ref.current;
    if (!video) return;
    video.src = src;
    return () => {
      video.pause();
      video.removeAttribute("src");
      video.load();
    };
  }, [src]);
  return (
    <video
      ref={ref}
      className={`pointer-events-none absolute inset-0 h-full w-full object-contain ${ready ? "" : "opacity-0"}`}
      autoPlay
      muted
      loop
      playsInline
      preload="auto"
      onLoadedData={() => setReady(true)}
      onError={onUnplayable}
      // Audio-only decoding raises no error but has no picture either.
      onLoadedMetadata={(e) => !e.currentTarget.videoWidth && onUnplayable()}
    />
  );
}

function AnnotationInput({ initial, onDone }: { initial: string; onDone: (value: string | null) => void }) {
  const [value, setValue] = useState(initial);
  // Closing the input also blurs it, which must not save a second time or undo a cancel.
  const done = useRef(false);
  const finish = (next: string | null) => {
    if (done.current) return;
    done.current = true;
    onDone(next);
  };
  const stop = (e: SyntheticEvent) => e.stopPropagation();
  return (
    <input
      autoFocus
      value={value}
      aria-label="주석"
      placeholder="주석"
      spellCheck={false}
      className="pointer-events-auto h-[20px] w-full max-w-[240px] min-w-0 rounded-[5px] border-[0.5px] border-accent/60 bg-base px-1.5 text-[11px] leading-[16px] text-fg outline-none placeholder:text-fg-faint"
      onFocus={(e) => e.currentTarget.select()}
      onChange={(e) => setValue(e.target.value)}
      onBlur={() => finish(value)}
      onPointerDown={stop}
      onDoubleClick={stop}
      onContextMenu={stop}
      onKeyUp={stop}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.nativeEvent.isComposing || e.keyCode === 229) return;
        if (e.key === "Enter") finish(value);
        if (e.key === "Escape") finish(null);
      }}
    />
  );
}
