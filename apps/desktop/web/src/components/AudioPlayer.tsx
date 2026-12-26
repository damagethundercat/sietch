import { ExternalLink, Music, Pause, Play, Volume2, VolumeX } from "lucide-react";
import { useEffect, useRef, type KeyboardEvent, type MouseEvent, type PointerEvent } from "react";
import { mediaSrc } from "../api";
import { artifactCaption, audioFormat, formatDuration } from "../lib/artifact";
import { useAudioPlayer } from "../lib/audio";
import type { CanvasArtifact } from "../types";

const SEEK_STEP = 5;
const stop = (e: MouseEvent | PointerEvent) => e.stopPropagation();
/** Other buttons still reach the canvas, which pans or opens its menu. */
const stopPrimary = (e: PointerEvent) => e.button === 0 && e.stopPropagation();
/** Keeps focus where it was, so canvas shortcuts still work after a click. */
const keepFocus = (e: MouseEvent) => e.preventDefault();

type Player = ReturnType<typeof useAudioPlayer>;

function PlayButton({ player, size, className = "", onMouseDown, focusOnMount = false }: {
  player: Player; size: number; className?: string; onMouseDown?: (e: MouseEvent) => void; focusOnMount?: boolean;
}) {
  const ref = useRef<HTMLButtonElement>(null);
  // `autoFocus` would lose to `showModal()`, which picks its own target right after mounting.
  useEffect(() => {
    if (focusOnMount) ref.current?.focus();
  }, [focusOnMount]);
  const label = player.playing ? "일시정지" : "재생";
  return (
    <button ref={ref} type="button" aria-label={label} title={label}
      className={`flex shrink-0 items-center justify-center rounded-full bg-tint/[0.1] text-fg transition-colors hover:bg-tint/[0.17] ${className}`}
      onPointerDown={stopPrimary} onDoubleClick={stop} onMouseDown={onMouseDown}
      onClick={(e) => {
        e.stopPropagation();
        player.toggle();
      }}>
      {player.playing ? <Pause size={size} fill="currentColor" strokeWidth={0} /> : <Play size={size} fill="currentColor" strokeWidth={0} className="translate-x-[0.5px]" />}
    </button>
  );
}

/** Thin track with a taller hit area. Positions are ratios of the box on screen, so a zoomed canvas needs no correction. */
function ScrubBar({ player, onMouseDown }: { player: Player; onMouseDown?: (e: MouseEvent) => void }) {
  const { time, duration = 0, seek } = player;
  const ratio = duration ? Math.min(1, time / duration) : 0;
  const seekTo = (e: PointerEvent<HTMLDivElement>) => {
    const box = e.currentTarget.getBoundingClientRect();
    if (box.width) seek(((e.clientX - box.left) / box.width) * duration);
  };
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    if (e.key === "ArrowLeft") seek(time - SEEK_STEP);
    else if (e.key === "ArrowRight") seek(time + SEEK_STEP);
    else if (e.key === "Home") seek(0);
    else if (e.key === "End") seek(duration);
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
  return (
    <div role="slider" tabIndex={0} aria-label="재생 위치" aria-valuemin={0} aria-valuemax={Math.round(duration)} aria-valuenow={Math.round(time)}
      aria-valuetext={`${formatDuration(time)} / ${formatDuration(duration)}`} aria-disabled={!duration || undefined}
      className="group/scrub relative flex h-[20px] min-w-0 flex-1 cursor-pointer touch-none items-center rounded-[4px]"
      onKeyDown={onKeyDown} onMouseDown={onMouseDown} onDoubleClick={stop} onClick={stop}
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.stopPropagation();
        e.currentTarget.setPointerCapture(e.pointerId);
        seekTo(e);
      }}
      onPointerMove={(e) => e.currentTarget.hasPointerCapture(e.pointerId) && seekTo(e)}>
      <span className="h-[3px] w-full overflow-hidden rounded-full bg-tint/[0.14]">
        <span className="block h-full rounded-full bg-accent" style={{ width: `${ratio * 100}%` }} />
      </span>
      <span className="pointer-events-none absolute size-[9px] -translate-x-1/2 rounded-full bg-accent opacity-0 transition-opacity group-hover/scrub:opacity-100 group-focus-visible/scrub:opacity-100"
        style={{ left: `${ratio * 100}%` }} />
    </div>
  );
}

function Times({ player, className }: { player: Player; className: string }) {
  return (
    <span className={`shrink-0 text-fg-muted tabular-nums ${className}`}>
      {formatDuration(player.time)}{player.duration ? <span className="text-fg-faint"> / {formatDuration(player.duration)}</span> : null}
    </span>
  );
}

/** Width the card face is drawn at. Cards resize in proportion, so the face scales like a picture. */
const FACE_W = 320;

/** Face of an audio card on the canvas. Only its controls keep the pointer; the rest drags, selects and opens. */
export function AudioCardFace({ a, w, h }: { a: CanvasArtifact; w: number; h: number }) {
  const player = useAudioPlayer({ id: a.id, src: mediaSrc(a.filePath), durationSecs: a.durationSecs });
  const scale = w / FACE_W;
  const caption = artifactCaption(a);
  const format = audioFormat(a.filename, a.mimeType);
  return (
    <div data-audio-face className="absolute top-0 left-0 flex origin-top-left flex-col justify-center gap-2.5 px-3 select-none"
      style={{ width: FACE_W, height: h / scale, transform: scale === 1 ? undefined : `scale(${scale})` }}>
      <audio ref={player.ref} {...player.events} />
      <div className="flex items-center gap-2.5">
        <span className="flex size-[40px] shrink-0 items-center justify-center rounded-[8px] border-[0.5px] border-line bg-base text-fg-muted">
          <Music size={18} strokeWidth={1.75} />
        </span>
        <span className="min-w-0 flex-1">
          <span className="block truncate text-[13px] leading-[18px] font-medium text-fg" title={caption}>{caption}</span>
          <span className="block truncate text-[11.5px] leading-[16px] text-fg-muted">{["오디오", a.recipe?.method || a.recipe?.model].filter(Boolean).join(" · ")}</span>
        </span>
        {/* The hover actions take this corner. */}
        <span className="flex min-w-[46px] shrink-0 justify-end transition-opacity duration-100 group-focus-within:opacity-0 group-hover:opacity-0">
          {format && <span className="rounded-[4px] border-[0.5px] border-line-2 px-1.5 text-[10.5px] leading-[16px] text-fg-muted">{format}</span>}
        </span>
      </div>
      {player.failed ? (
        <div className="flex h-[28px] items-center text-[12px] text-fg-muted">앱에서 재생할 수 없는 파일입니다</div>
      ) : (
        <div className="flex h-[28px] items-center gap-2.5">
          <PlayButton player={player} size={12} className="size-[28px]" onMouseDown={keepFocus} />
          <ScrubBar player={player} onMouseDown={keepFocus} />
          <Times player={player} className="text-[11.5px]" />
        </div>
      )}
    </div>
  );
}

/** Player on a lightbox stage. Space plays and pauses, wherever the focus is except on another button. */
export function AudioStage({ id, filePath, title, filename, mimeType, durationSecs, onOpenExternal }: {
  id: string; filePath: string; title: string; filename: string; mimeType?: string; durationSecs?: number; onOpenExternal?: () => void;
}) {
  const player = useAudioPlayer({ id, src: mediaSrc(filePath), durationSecs, autoPlay: true });
  const toggle = useRef(player.toggle);
  toggle.current = player.toggle;
  useEffect(() => {
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key !== " " || (e.target as HTMLElement | null)?.closest?.("button, input, textarea")) return;
      e.preventDefault();
      e.stopPropagation();
      if (!e.repeat) toggle.current();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);
  const details = [audioFormat(filename, mimeType), formatDuration(player.duration)].filter(Boolean).join(" · ");
  const muteLabel = player.muted ? "음소거 해제" : "음소거";
  return (
    <div data-audio-stage className="glass-panel flex w-[440px] max-w-full flex-col items-center rounded-[12px] border-[0.5px] border-line-2 bg-base px-6 pt-8 pb-5 shadow-[0_24px_80px_rgba(0,0,0,0.35)]">
      <audio ref={player.ref} {...player.events} />
      <span className="flex size-[96px] items-center justify-center rounded-[20px] border-[0.5px] border-line bg-band text-fg-muted">
        <Music size={38} strokeWidth={1.25} />
      </span>
      <div className="mt-5 line-clamp-2 max-w-full text-center text-[15px] leading-[21px] font-medium text-fg [overflow-wrap:anywhere]" title={title}>{title}</div>
      {title !== filename && <div className="mt-1 max-w-full truncate text-[12px] text-fg-muted" title={filename}>{filename}</div>}
      <div className="mt-1 min-h-[18px] text-[12px] leading-[18px] text-fg-muted tabular-nums">{details}</div>
      {player.failed ? (
        <div role="status" className="mt-4 flex flex-col items-center gap-3 text-[13px] text-fg-muted">
          앱에서 재생할 수 없는 파일입니다
          {onOpenExternal && <button className="btn" onClick={onOpenExternal}><ExternalLink size={16} /> 외부 앱으로 열기</button>}
        </div>
      ) : (
        <div className="mt-4 flex w-full items-center gap-3">
          <PlayButton player={player} size={15} className="size-[38px]" focusOnMount />
          <ScrubBar player={player} />
          <Times player={player} className="text-[12px]" />
          <button type="button" className="icon-btn" aria-label={muteLabel} title={muteLabel} aria-pressed={player.muted} onClick={player.toggleMuted}>
            {player.muted ? <VolumeX size={16} /> : <Volume2 size={16} />}
          </button>
        </div>
      )}
    </div>
  );
}
