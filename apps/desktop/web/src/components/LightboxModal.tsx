import { AudioStage } from "./AudioPlayer";
import { ModalSurface } from "./ModalSurface";
import { Brush, Check, ChevronDown, ChevronLeft, ChevronRight, Copy, ExternalLink, Film, FolderOpen, Link2, Minus, PanelsTopLeft, Plus, X } from "lucide-react";
import { useEffect, useRef, useState, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent } from "react";
import { api, errorText, mediaSrc } from "../api";
import type { CanvasArtifact, PluginPanelSpec } from "../types";
import { artifactCaption, formatDuration } from "../lib/artifact";
import { copyText } from "../lib/clipboard";
import { recipeSheet, type ParamRow } from "../lib/recipeParams";

/** Prefer the recorded panel, then the producer's own panels, then declared peers. */
export function recipePanel(artifact: CanvasArtifact, panels: ReadonlyMap<string, PluginPanelSpec>): { tileId: string; docPath?: string } | null {
  const { metadata, pluginId: owner } = artifact.recipe ?? {};
  const panelId = metadata?.panelId;
  const pluginId = typeof metadata?.pluginId === "string" ? metadata.pluginId : owner;
  const recorded = typeof panelId === "string"
    ? panels.get(panelId.startsWith("plugin:") ? panelId : `plugin:${pluginId}:${panelId}`)
    : undefined;
  const available = [...panels.values()];
  const own = available.filter(panel => panel.pluginId === owner);
  const candidates = own.length ? own : available.filter(panel => owner && panel.peerPlugins?.includes(owner));
  const preferred = typeof panelId === "string" ? panelId.split(":").pop() : undefined;
  const target = recorded ?? candidates.find(panel => panel.panelId === preferred) ?? candidates[0];
  if (!target) return null;
  const tileId = target.id;
  const docPath = metadata?.docPath;
  return { tileId, docPath: typeof docPath === "string" && docPath ? docPath : undefined };
}

const FIT = { scale: 1, x: 0, y: 0 };
const MAX_SCALE = 12;
const KEY_STEP = 1.25;
/** Pointer travel that turns a press into a pan. */
const DRAG_SLOP = 4;
/** Height of the native video control strip, in unscaled pixels. */
const VIDEO_CONTROLS = 80;

/**
 * Zoom and pan for the media on a lightbox stage. The view belongs to `id`, so another item always starts fitted.
 * Offsets are measured from the stage centre, where the media sits.
 */
function useZoomPan(id: string, enabled: boolean, onClose: () => void) {
  const stageRef = useRef<HTMLDivElement>(null);
  const [state, setState] = useState({ ...FIT, id, eased: false });
  const [panning, setPanning] = useState(false);
  const press = useRef<{ pointer: number; x: number; y: number; backdrop: boolean } | null>(null);
  const moved = useRef(false);
  const view = enabled && state.id === id ? state : { ...FIT, id, eased: false };
  const zoomed = view.scale > 1;

  const update = (next: (view: typeof FIT) => typeof FIT, eased = false) => setState((prev) => {
    const v = next(prev.id === id ? prev : FIT);
    const stage = stageRef.current;
    const media = stage?.querySelector<HTMLElement>(".lightbox-media");
    if (v.scale === 1 || !stage || !media) return { ...FIT, id, eased };
    // Always leave a corner within reach.
    const limit = (offset: number, size: number, room: number) => {
      const max = Math.max(0, (size * v.scale + room) / 2 - 64);
      return Math.min(max, Math.max(-max, offset));
    };
    return { id, eased, scale: v.scale, x: limit(v.x, media.offsetWidth, stage.clientWidth), y: limit(v.y, media.offsetHeight, stage.clientHeight) };
  });
  /** Zooms by a factor, keeping the given client point (or the stage centre) in place. */
  const zoomBy = (factor: number, at?: { clientX: number; clientY: number }, eased = false) => {
    const rect = stageRef.current?.getBoundingClientRect();
    if (!rect) return;
    const px = at ? at.clientX - rect.left - rect.width / 2 : 0;
    const py = at ? at.clientY - rect.top - rect.height / 2 : 0;
    update((v) => {
      const scale = Math.min(MAX_SCALE, v.scale * factor);
      // Snap only on the way out, or slow trackpad scrolling could never leave 100%.
      if (scale <= 1 || (factor < 1 && scale <= 1.01)) return FIT;
      const k = scale / v.scale;
      return { scale, x: px - (px - v.x) * k, y: py - (py - v.y) * k };
    }, eased);
  };
  const reset = () => update(() => FIT, true);

  const actions = useRef({ zoomBy, reset });
  actions.current = { zoomBy, reset };
  useEffect(() => {
    press.current = null;
    setPanning(false);
    const stage = stageRef.current;
    if (!enabled || !stage) return;
    // React's wheel listener is passive, which would let a trackpad pinch zoom the whole window.
    const onWheel = (e: WheelEvent) => {
      if (document.fullscreenElement) return;
      e.preventDefault();
      if (e.deltaY) actions.current.zoomBy(Math.exp(-e.deltaY / 500), e);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.altKey || e.ctrlKey || e.metaKey || document.fullscreenElement) return;
      if ((e.target as HTMLElement | null)?.closest?.("input, textarea, select, [contenteditable='true']")) return;
      if (e.key === "+" || e.key === "=") actions.current.zoomBy(KEY_STEP, undefined, true);
      else if (e.key === "-") actions.current.zoomBy(1 / KEY_STEP, undefined, true);
      else if (e.key === "0") actions.current.reset();
      else return;
      e.preventDefault();
      e.stopPropagation();
    };
    stage.addEventListener("wheel", onWheel, { passive: false });
    window.addEventListener("keydown", onKey, true);
    return () => {
      stage.removeEventListener("wheel", onWheel);
      window.removeEventListener("keydown", onKey, true);
    };
  }, [id, enabled]);

  const release = () => {
    press.current = null;
    setPanning(false);
  };
  const stageProps = {
    ref: stageRef,
    "data-zoomed": zoomed || undefined,
    "data-panning": panning || undefined,
    onPointerDownCapture: () => { moved.current = false; },
    onPointerDown: (e: ReactPointerEvent<HTMLDivElement>) => {
      const backdrop = e.target === e.currentTarget;
      if (!zoomed) {
        if (backdrop) onClose();
        return;
      }
      const media = e.target as HTMLElement;
      if (e.button !== 0 || !(backdrop || media.classList.contains("lightbox-media"))) return;
      if (media instanceof HTMLVideoElement && (media.getBoundingClientRect().bottom - e.clientY) / view.scale < VIDEO_CONTROLS) return;
      press.current = { pointer: e.pointerId, x: e.clientX, y: e.clientY, backdrop };
    },
    onPointerMove: (e: ReactPointerEvent<HTMLDivElement>) => {
      const p = press.current;
      if (p?.pointer !== e.pointerId) return;
      if (!e.buttons) return release();
      const dx = e.clientX - p.x;
      const dy = e.clientY - p.y;
      if (!moved.current) {
        if (Math.hypot(dx, dy) < DRAG_SLOP) return;
        // Captured only now, so a plain click still reaches the video. After it, the release clicks the stage instead.
        moved.current = true;
        e.currentTarget.setPointerCapture(e.pointerId);
        setPanning(true);
      }
      p.x = e.clientX;
      p.y = e.clientY;
      update((v) => ({ ...v, x: v.x + dx, y: v.y + dy }));
    },
    onPointerUp: () => {
      const backdrop = press.current?.backdrop;
      release();
      // Kept for the click that follows.
      if (backdrop) press.current = { pointer: -1, x: 0, y: 0, backdrop };
    },
    onPointerCancel: release,
    onClickCapture: (e: ReactMouseEvent<HTMLDivElement>) => {
      if (!moved.current) return;
      moved.current = false;
      press.current = null;
      e.preventDefault();
      e.stopPropagation();
    },
    onClick: (e: ReactMouseEvent<HTMLDivElement>) => {
      const backdrop = press.current?.backdrop;
      press.current = null;
      if (backdrop && e.target === e.currentTarget) onClose();
    },
    onDoubleClick: (e: ReactMouseEvent<HTMLDivElement>) => {
      // A video keeps its native double-click.
      if (!enabled || !(e.target instanceof HTMLImageElement)) return;
      if (zoomed) reset();
      else zoomBy(2.5, e, true);
    },
  };
  const mediaStyle = zoomed || view.eased ? { transform: `translate(${view.x}px, ${view.y}px) scale(${view.scale})` } : undefined;
  return { scale: view.scale, stageProps, mediaStyle, mediaClass: `lightbox-media ${view.eased ? "is-eased" : ""}`, zoomBy, reset };
}

function ZoomPill({ scale, zoomBy, reset }: Pick<ReturnType<typeof useZoomPan>, "scale" | "zoomBy" | "reset">) {
  const zoomed = scale > 1;
  const button = { type: "button", tabIndex: -1, onMouseDown: (e: ReactMouseEvent) => e.preventDefault() } as const;
  return (
    <div role="group" aria-label="확대/축소" className="lightbox-index lightbox-zoom" onPointerDown={(e) => e.stopPropagation()}>
      <button {...button} aria-label="축소" title="축소 (-)" aria-disabled={!zoomed} onClick={() => zoomBy(1 / KEY_STEP, undefined, true)}><Minus size={12} /></button>
      <button {...button} className="w-[46px]" aria-label="화면에 맞추기" title={zoomed ? "화면에 맞추기 (0)" : undefined} aria-disabled={!zoomed} onClick={reset}>{Math.round(scale * 100)}%</button>
      <button {...button} aria-label="확대" title="확대 (+)" aria-disabled={scale >= MAX_SCALE} onClick={() => zoomBy(KEY_STEP, undefined, true)}><Plus size={12} /></button>
    </div>
  );
}

interface FileProps {
  file: import("./AgentPanel").PreviewMediaFile;
  onClose: () => void;
  onAdd?: () => void;
}

function FilePreview({ file, onClose, onAdd }: FileProps) {
  const [failed, setFailed] = useState(false);
  const audio = file.mediaKind === "audio";
  const zoom = useZoomPan(file.filePath, !failed && !audio, onClose);
  const src = mediaSrc(file.filePath);
  useEffect(() => {
    const close = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      onClose();
    };
    window.addEventListener("keydown", close, true);
    return () => window.removeEventListener("keydown", close, true);
  }, [onClose]);

  return (
    <ModalSurface aria-label="파일 미리보기" className="pop-in fixed inset-0 z-[60] flex flex-col bg-stage">
      <header className="modal-titlebar glass-panel z-10 flex h-12 shrink-0 items-center gap-3 border-b border-line bg-band px-3">
        <span className="min-w-0 flex-1 truncate text-[13px] text-fg" title={file.name}>{file.name}</span>
        {onAdd && <button className="btn" onClick={onAdd}>캔버스에 추가</button>}
        <button className="icon-btn" aria-label="닫기" onClick={onClose}><X size={16} /></button>
      </header>
      <div {...zoom.stageProps} className="lightbox-stage relative flex min-h-0 flex-1 items-center justify-center overflow-hidden p-8">
        {failed ? <span role="status" className="text-sm text-fg-muted">파일을 미리 볼 수 없습니다</span> :
          audio ? <AudioStage id={file.filePath} filePath={file.filePath} title={file.name} filename={file.name} durationSecs={file.durationSecs} /> :
          file.mediaKind === "video" ?
            <video src={src} controls autoPlay playsInline style={zoom.mediaStyle}
              className={`max-h-full max-w-full rounded-md ${zoom.mediaClass}`} onError={() => setFailed(true)} /> :
            <img src={src} alt={file.name} draggable={false} style={zoom.mediaStyle}
              className={`max-h-full max-w-full rounded-md ${zoom.mediaClass}`} onError={() => setFailed(true)} />}
        {!failed && !audio && <div className="lightbox-bar"><ZoomPill {...zoom} /></div>}
      </div>
    </ModalSurface>
  );
}

interface Props {
  artifact: CanvasArtifact;
  spaceDir: string;
  /** The file is on another machine, so there is no folder to show here. */
  isRemote?: boolean;
  /** Ordered browse list (canvas reading order). Arrow navigation is enabled when it holds more than one item. */
  artifacts?: CanvasArtifact[];
  onSelect?: (id: string) => void;
  onClose: () => void;
  onOpenMask: (id: string) => void;
  onToast: (msg: string, kind?: "info" | "error") => void;
  /** Present when the panel that produced this artifact can be opened. */
  onOpenPanel?: () => void;
}

export function LightboxModal(props: Props | FileProps) {
  return "file" in props ? <FilePreview key={props.file.filePath} {...props} /> : <ArtifactPreview {...props} />;
}

const QUIET = "outline-none! focus-visible:ring-1 focus-visible:ring-line-3";

/** A small copy button that says so for a moment. */
function CopyText({ label, value, onToast }: { label: string; value: () => string; onToast: Props["onToast"] }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1400);
    return () => window.clearTimeout(timer);
  }, [copied]);
  return (
    <button className={`flex items-center gap-1 rounded-[4px] px-1.5 py-0.5 text-[12px] text-fg-muted hover:bg-hover hover:text-fg ${QUIET}`} aria-label={label}
      onClick={() => navigator.clipboard.writeText(value()).then(() => setCopied(true), (err) => onToast(`복사하지 못했습니다: ${errorText(err)}`, "error"))}>
      {copied ? <Check size={12} /> : <Copy size={12} />} {copied ? "복사됨" : "복사"}
    </button>
  );
}

function DetailRow({ row }: { row: ParamRow }) {
  if (row.rows || row.block) {
    return (
      <div className="space-y-1 pt-1">
        <div className="text-[12px] text-fg-muted" title={row.key}>{row.label}</div>
        {row.rows
          ? <div className="space-y-1 border-l-[0.5px] border-line-2 pl-2.5">{row.rows.map((r) => <DetailRow key={r.key} row={r} />)}</div>
          : <pre className="scroll-thin max-h-[180px] overflow-y-auto rounded-[6px] border-[0.5px] border-line-2 bg-base p-2 font-mono text-[11.5px] leading-[17px] whitespace-pre-wrap text-fg-soft select-text [overflow-wrap:anywhere]">{row.value}</pre>}
      </div>
    );
  }
  return (
    <div className="flex items-baseline gap-3 text-[12.5px] leading-[18px] tabular-nums">
      <span className="w-[76px] shrink-0 text-fg-muted [overflow-wrap:anywhere]" title={row.key}>{row.label}</span>
      <span className="min-w-0 flex-1 whitespace-pre-wrap text-fg-soft select-text [overflow-wrap:anywhere]" title={row.title}>{row.value}</span>
    </div>
  );
}

function ArtifactPreview({ artifact: a, spaceDir, isRemote, artifacts = [], onSelect, onClose, onOpenMask, onToast, onOpenPanel }: Props) {
  const [copied, setCopied] = useState(false);
  const copiedTimer = useRef<number | undefined>(undefined);
  // Measured natural size is keyed by artifact id so a stale measurement never leaks into the next item.
  const [measured, setMeasured] = useState<{ id: string; w: number; h: number } | null>(null);
  const dims = measured?.id === a.id ? measured : { w: a.width, h: a.height };
  // Also keyed by artifact id: a video this webview cannot decode, and a failed hand-off to the OS.
  const [unplayable, setUnplayable] = useState<string | null>(null);
  const [openError, setOpenError] = useState<{ id: string; message: string } | null>(null);
  /** The artifact whose raw command is unfolded. */
  const [commandOpen, setCommandOpen] = useState<string | null>(null);
  /** The artifact whose secondary parameters are unfolded. */
  const [detailsOpen, setDetailsOpen] = useState<string | null>(null);
  const [negativeOpen, setNegativeOpen] = useState<string | null>(null);
  const [fileCopied, setFileCopied] = useState<string | null>(null);
  const fileTimer = useRef<number | undefined>(undefined);
  const src = mediaSrc(a.filePath); // always full resolution, never the canvas thumbnail
  const prompt = a.recipe?.prompt;
  const playable = a.mediaKind !== "video" || unplayable !== a.id;
  const audio = a.mediaKind === "audio";
  const zoomable = playable && !audio;
  const zoom = useZoomPan(a.id, zoomable, onClose);

  const index = artifacts.findIndex((x) => x.id === a.id);
  const total = artifacts.length;
  const canNav = !!onSelect && index >= 0 && total > 1;
  const go = (delta: number) => {
    if (!canNav) return;
    onSelect!(artifacts[(index + delta + total) % total].id);
  };
  const goRef = useRef(go);
  goRef.current = go;

  useEffect(() => {
    setMeasured(null);
    setCopied(false);
    setUnplayable(null);
    setOpenError(null);
    setCommandOpen(null);
    setDetailsOpen(null);
    setNegativeOpen(null);
    window.clearTimeout(copiedTimer.current);
  }, [a.id, a.width, a.height]);
  useEffect(() => () => {
    window.clearTimeout(copiedTimer.current);
    window.clearTimeout(fileTimer.current);
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      // Space plays and pauses audio, which its player handles.
      if (e.key === "Escape" || (e.key === " " && !audio && !target?.closest?.("video, button"))) {
        e.preventDefault();
        e.stopPropagation();
        onClose();
        return;
      }
      if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
      if (e.altKey || e.ctrlKey || e.metaKey) return;
      // Leave native behaviour to text fields and a focused video or audio track (seek).
      if (target?.closest?.("input, textarea, select, video, [role=slider], [contenteditable='true']")) return;
      e.preventDefault();
      e.stopPropagation();
      goRef.current(e.key === "ArrowLeft" ? -1 : 1);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose, audio]);

  const copy = async () => {
    if (!prompt) return;
    try {
      await navigator.clipboard.writeText(prompt);
      setCopied(true);
      window.clearTimeout(copiedTimer.current);
      copiedTimer.current = window.setTimeout(() => setCopied(false), 1400);
    } catch {
      /* clipboard unavailable */
    }
  };

  const openExternal = () => {
    setOpenError(null);
    api.openArtifactExternal(spaceDir, a.id).catch((err) => setOpenError({ id: a.id, message: errorText(err) }));
  };

  const reveal = () => {
    api.revealArtifactInFolder(spaceDir, a.id).catch((err) => onToast(`폴더를 열지 못했습니다: ${errorText(err)}`, "error"));
  };

  const copyPath = () => {
    copyText(a.filePath).then(() => onToast("경로를 복사했습니다"), (err) => onToast(`경로를 복사하지 못했습니다: ${errorText(err)}`, "error"));
  };

  const copyFile = async () => {
    try {
      await api.copyArtifactFileToClipboard(spaceDir, a.id);
      setFileCopied(a.id);
      window.clearTimeout(fileTimer.current);
      fileTimer.current = window.setTimeout(() => setFileCopied(null), 1400);
    } catch (err) {
      onToast(`파일을 복사하지 못했습니다: ${errorText(err)}`, "error");
    }
  };

  const navBtn = (dir: -1 | 1) => (
    <button
      type="button"
      tabIndex={-1}
      aria-label={dir < 0 ? "이전 미디어" : "다음 미디어"}
      title={dir < 0 ? "이전 (←)" : "다음 (→)"}
      className={`lightbox-nav absolute top-1/2 ${dir < 0 ? "left-3" : "right-3"}`}
      onMouseDown={(e) => e.preventDefault()}
      onPointerDown={(e) => e.stopPropagation()}
      onClick={(e) => {
        e.stopPropagation();
        go(dir);
      }}
    >
      {dir < 0 ? <ChevronLeft size={18} strokeWidth={1.75} /> : <ChevronRight size={18} strokeWidth={1.75} />}
    </button>
  );

  // The stored size of audio is only its card.
  const { negative, specs, details } = recipeSheet(a, audio ? { w: 0, h: 0 } : dims);
  const length = audio && formatDuration(a.durationSecs);
  if (length) specs.push({ key: "durationSecs", label: "길이", value: length });
  const hasParams = Object.keys(a.recipe?.params ?? {}).length > 0;
  const longNegative = !!negative && (negative.length > 110 || negative.includes("\n"));
  const command = a.recipe?.command?.trim();

  return (
    <ModalSurface aria-label="크게 보기" className="pop-in fixed inset-0 z-[60] flex bg-stage" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <div {...zoom.stageProps} className="lightbox-stage relative flex min-w-0 flex-1 items-center justify-center overflow-hidden p-8">
        {!playable ? (
          <div role="status" className="glass-panel flex w-[400px] max-w-full flex-col items-center rounded-[12px] border-[0.5px] border-line-2 bg-base px-6 py-7 text-center break-keep">
            <Film size={24} strokeWidth={1.5} className="mb-3 text-fg-muted" />
            <div className="max-w-full truncate text-[12px] text-fg-muted" title={a.filename}>{a.filename}</div>
            <div className="mt-1 text-[14px] font-medium text-fg">이 영상 코덱은 앱 내에서 재생할 수 없습니다</div>
            <div className="mt-1 text-[12px] text-fg-muted">ProRes 등 특수 코덱은 외부 플레이어에서 확인할 수 있습니다.</div>
            <button className="btn mt-4" onClick={openExternal}>
              <ExternalLink size={16} /> 외부 앱으로 열기
            </button>
          </div>
        ) : audio ? (
          <AudioStage key={a.id} id={a.id} filePath={a.filePath} title={artifactCaption(a)} filename={a.filename}
            mimeType={a.mimeType} durationSecs={a.durationSecs} onOpenExternal={openExternal} />
        ) : a.mediaKind === "video" ? (
          <video
            key={a.id}
            src={src}
            controls
            autoPlay
            loop
            playsInline
            style={zoom.mediaStyle}
            className={`max-h-full max-w-full rounded-[6px] shadow-[0_24px_80px_rgba(0,0,0,0.6)] ${zoom.mediaClass}`}
            onError={() => setUnplayable(a.id)}
            onLoadedMetadata={(e) => {
              const { videoWidth: w, videoHeight: h } = e.currentTarget;
              // Only the audio track was decodable: no error fires, the picture just stays black.
              if (!w || !h) setUnplayable(a.id);
              else setMeasured({ id: a.id, w, h });
            }}
          />
        ) : (
          <img
            key={a.id}
            src={src}
            alt={artifactCaption(a)}
            draggable={false}
            style={zoom.mediaStyle}
            className={`max-h-full max-w-full rounded-[6px] object-contain shadow-[0_24px_80px_rgba(0,0,0,0.6)] ${zoom.mediaClass} ${a.mediaKind === "mask" ? "checker" : ""}`}
            onLoad={(e) => setMeasured({ id: a.id, w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight })}
          />
        )}
        {canNav && (
          <>
            {navBtn(-1)}
            {navBtn(1)}
          </>
        )}
        {(canNav || zoomable) && (
          <div className="lightbox-bar">
            {canNav && (
              <div className="lightbox-index" aria-live="polite">
                {index + 1} <span className="text-fg-faint">/</span> {total}
              </div>
            )}
            {zoomable && <ZoomPill {...zoom} />}
          </div>
        )}
      </div>

      <aside className="glass-panel flex w-[320px] shrink-0 flex-col border-l border-line bg-band">
        <div className="flex h-[44px] shrink-0 items-center justify-between border-b border-line pr-2 pl-4">
          <span className="min-w-0 flex-1 truncate text-[13px] font-medium text-fg">{artifactCaption(a)}</span>
          {isRemote ? (
            <button className="icon-btn" onClick={copyPath} title={`원격 경로 복사\n${a.filePath}`} aria-label="원격 경로 복사">
              <Link2 size={15} />
            </button>
          ) : (
            <button className="icon-btn" onClick={reveal} title="폴더에서 보기" aria-label="폴더에서 보기">
              <FolderOpen size={15} />
            </button>
          )}
          <button className="icon-btn" onClick={() => void copyFile()} title={fileCopied === a.id ? "복사됨" : "파일 복사"} aria-label="파일 복사">
            {fileCopied === a.id ? <Check size={15} /> : <Copy size={15} />}
          </button>
          <button className="icon-btn" onClick={openExternal} title="외부 앱으로 열기" aria-label="외부 앱으로 열기">
            <ExternalLink size={15} />
          </button>
          <button className="icon-btn" onClick={onClose} title="닫기 (Esc)">
            <X size={16} />
          </button>
        </div>
        {openError?.id === a.id && (
          <div role="alert" className="border-b border-line bg-danger-bg px-4 py-2 text-[12px] text-fg [overflow-wrap:anywhere]">
            외부 앱으로 열지 못했습니다. {openError.message}
          </div>
        )}
        <div className="scroll-thin flex-1 space-y-4 overflow-y-auto p-4">
          {a.recipe?.summary?.trim() && <section>
            <div className="mb-1.5 text-xs text-fg-muted">작업 요약</div>
            <p className="whitespace-pre-wrap text-sm [overflow-wrap:anywhere] select-text">{a.recipe.summary}</p>
          </section>}
          {prompt && (
            <section>
              <div className="mb-1.5 text-[12px] text-fg-muted">프롬프트</div>
              <p className="text-[13.5px] leading-[21px] whitespace-pre-wrap [overflow-wrap:anywhere] text-fg select-text">{prompt}</p>
            </section>
          )}
          {negative && (
            <section className={prompt ? "-mt-1.5" : ""}>
              <div className="mb-1 flex items-center justify-between text-[12px] text-fg-muted">
                네거티브
                {longNegative && (
                  <button className={`rounded-[4px] px-1.5 py-0.5 hover:bg-hover hover:text-fg ${QUIET}`} aria-expanded={negativeOpen === a.id}
                    onClick={() => setNegativeOpen(negativeOpen === a.id ? null : a.id)}>{negativeOpen === a.id ? "접기" : "더 보기"}</button>
                )}
              </div>
              <p className={`text-[12.5px] leading-[18px] whitespace-pre-wrap [overflow-wrap:anywhere] text-fg-soft select-text ${longNegative && negativeOpen !== a.id ? "line-clamp-2" : ""}`}>{negative}</p>
            </section>
          )}
          {specs.length > 0 && (
            <section className="space-y-1">
              {specs.map((row) => (
                <div key={row.key} className="flex items-baseline gap-3 text-[13px] leading-[20px] tabular-nums">
                  <span className="w-[76px] shrink-0 text-fg-muted">{row.label}</span>
                  <span className="min-w-0 flex-1 text-fg select-text [overflow-wrap:anywhere]" title={row.title}>{row.value}</span>
                </div>
              ))}
            </section>
          )}
          {details.length > 0 && (
            <section>
              <div className="flex items-center justify-between text-[12px] text-fg-muted">
                <button className={`-ml-1 flex items-center gap-1 rounded-[4px] py-0.5 pr-1.5 pl-0.5 hover:bg-hover hover:text-fg ${QUIET}`}
                  aria-expanded={detailsOpen === a.id} onClick={() => setDetailsOpen(detailsOpen === a.id ? null : a.id)}>
                  {detailsOpen === a.id ? <ChevronDown size={13} /> : <ChevronRight size={13} />} 상세 파라미터
                </button>
                {hasParams && <CopyText key={a.id} label="파라미터 복사" value={() => JSON.stringify(a.recipe?.params, null, 2)} onToast={onToast} />}
              </div>
              {detailsOpen === a.id && <div className="mt-1.5 space-y-1">{details.map((row) => <DetailRow key={row.key} row={row} />)}</div>}
            </section>
          )}
          {command && (
            <section>
              <div className="flex items-center justify-between text-[12px] text-fg-muted">
                <button className={`-ml-1 flex items-center gap-1 rounded-[4px] py-0.5 pr-1.5 pl-0.5 hover:bg-hover hover:text-fg ${QUIET}`}
                  aria-expanded={commandOpen === a.id} onClick={() => setCommandOpen(commandOpen === a.id ? null : a.id)}>
                  {commandOpen === a.id ? <ChevronDown size={13} /> : <ChevronRight size={13} />} 원본 명령
                </button>
                {commandOpen === a.id && <CopyText key={a.id} label="원본 명령 복사" value={() => command} onToast={onToast} />}
              </div>
              {commandOpen === a.id && (
                <pre className="scroll-thin mt-1.5 max-h-[220px] overflow-y-auto rounded-[6px] border-[0.5px] border-line-2 bg-base p-2.5 font-mono text-[11.5px] leading-[17px] whitespace-pre-wrap text-fg-soft select-text [overflow-wrap:anywhere]">{command}</pre>
              )}
            </section>
          )}
        </div>
        <div className="flex flex-wrap gap-2 border-t border-line p-3">
          {onOpenPanel && (
            <button className="btn w-full justify-center" onClick={onOpenPanel}>
              <PanelsTopLeft size={16} /> 패널에서 열기
            </button>
          )}
          <button className="btn flex-1 justify-center" onClick={copy} disabled={!prompt}>
            {copied ? <Check size={16} /> : <Copy size={16} />} {copied ? "복사됨" : "프롬프트 복사"}
          </button>
          {a.mediaKind === "image" && (
            <button className="btn flex-1 justify-center" onClick={() => onOpenMask(a.id)}>
              <Brush size={16} /> 브러시 마스크
            </button>
          )}
        </div>
      </aside>
    </ModalSurface>
  );
}
