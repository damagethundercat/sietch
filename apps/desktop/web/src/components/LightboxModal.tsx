import { ModalSurface } from "./ModalSurface";
import { Brush, Check, ChevronDown, ChevronLeft, ChevronRight, Copy, ExternalLink, Film, FolderOpen, PanelsTopLeft, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api, errorText, mediaSrc } from "../api";
import type { CanvasArtifact, PluginPanelSpec } from "../types";
import { artifactCaption } from "../lib/artifact";
import { fieldLabel, paramRows } from "../lib/recipeParams";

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

const META_LABELS: Record<string, string> = {
  recipe: "레시피",
  sampler: "샘플러",
  scheduler: "스케줄러",
  batchCount: "배치 수",
  outputCount: "출력 수",
  docPath: "문서",
  engine: "엔진",
  samples: "샘플 수",
  negativePrompt: "네거티브",
  upscaleMode: "업스케일",
  upscaleModel: "업스케일러",
  upscaleTargetScale: "업스케일 배율",
};
const UPSCALE_MODES: Record<string, string> = { off: "끔", workflow: "워크플로우", model: "모델" };
/** Bookkeeping that means nothing to a reader. */
const META_HIDDEN = new Set(["promptId", "batchIndex", "pluginId", "panelId", "genWidth", "genHeight"]);

interface FileProps {
  file: import("./AgentPanel").PreviewMediaFile;
  onClose: () => void;
  onAdd?: () => void;
}

function FilePreview({ file, onClose, onAdd }: FileProps) {
  const [view, setView] = useState({ scale: 1, x: 0, y: 0 });
  const [failed, setFailed] = useState(false);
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
      <header className="glass-panel z-10 flex h-12 shrink-0 items-center gap-3 border-b border-line bg-band px-3">
        <span className="min-w-0 flex-1 truncate text-[13px] text-fg" title={file.name}>{file.name}</span>
        {view.scale !== 1 && <button className="pill-btn" onClick={() => setView({ scale: 1, x: 0, y: 0 })}>화면에 맞추기</button>}
        {onAdd && <button className="btn" onClick={onAdd}>캔버스에 추가</button>}
        <button className="icon-btn" aria-label="닫기" onClick={onClose}><X size={16} /></button>
      </header>
      <div className="flex min-h-0 flex-1 items-center justify-center overflow-hidden p-8"
        onPointerDown={e => { if (e.target === e.currentTarget) onClose(); }}
        onWheel={e => {
          if (file.mediaKind !== "image" || failed) return;
          const rect = e.currentTarget.getBoundingClientRect();
          const x = e.clientX - rect.left - rect.width / 2;
          const y = e.clientY - rect.top - rect.height / 2;
          setView(v => {
            const scale = Math.min(12, Math.max(1, v.scale * Math.exp(-e.deltaY / 500)));
            return scale === 1 ? { scale, x: 0, y: 0 } :
              { scale, x: x - (x - v.x) * scale / v.scale, y: y - (y - v.y) * scale / v.scale };
          });
        }}>
        {failed ? <span role="status" className="text-sm text-fg-muted">파일을 미리 볼 수 없습니다</span> :
          file.mediaKind === "video" ?
            <video src={src} controls autoPlay playsInline className="max-h-full max-w-full rounded-md" onError={() => setFailed(true)} /> :
            <img src={src} alt={file.name} draggable={false} onError={() => setFailed(true)}
              className="max-h-full max-w-full touch-none rounded-md"
              style={{ transform: `translate(${view.x}px, ${view.y}px) scale(${view.scale})`, cursor: view.scale > 1 ? "grab" : "default" }}
              onPointerDown={e => { if (e.button === 0 && view.scale > 1) e.currentTarget.setPointerCapture(e.pointerId); }}
              onPointerMove={e => {
                if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
                const { movementX, movementY } = e;
                setView(v => ({ ...v, x: v.x + movementX, y: v.y + movementY }));
              }} />}
      </div>
    </ModalSurface>
  );
}

interface Props {
  artifact: CanvasArtifact;
  spaceDir: string;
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

function ArtifactPreview({ artifact: a, spaceDir, artifacts = [], onSelect, onClose, onOpenMask, onToast, onOpenPanel }: Props) {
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
  const [fileCopied, setFileCopied] = useState<string | null>(null);
  const fileTimer = useRef<number | undefined>(undefined);
  const src = mediaSrc(a.filePath); // always full resolution, never the canvas thumbnail
  const prompt = a.recipe?.prompt;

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
    window.clearTimeout(copiedTimer.current);
  }, [a.id, a.width, a.height]);
  useEffect(() => () => {
    window.clearTimeout(copiedTimer.current);
    window.clearTimeout(fileTimer.current);
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (e.key === "Escape" || (e.key === " " && !target?.closest?.("video, button"))) {
        e.preventDefault();
        e.stopPropagation();
        onClose();
        return;
      }
      if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
      if (e.altKey || e.ctrlKey || e.metaKey) return;
      // Leave native behaviour to text fields and a focused video (seek).
      if (target?.closest?.("input, textarea, select, video, [contenteditable='true']")) return;
      e.preventDefault();
      e.stopPropagation();
      goRef.current(e.key === "ArrowLeft" ? -1 : 1);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);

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

  const provider = a.recipe?.provider?.toLowerCase();
  const agent = provider === "antigravity" || provider === "agy" ? " · AGY" : provider === "codex" ? " · Codex" : provider === "claude" ? " · Claude" : "";
  const { genWidth, genHeight, upscaleMode } = a.recipe?.metadata ?? {};
  const generated = Number(genWidth) > 0 && Number(genHeight) > 0 && (genWidth !== dims.w || genHeight !== dims.h)
    ? `${genWidth} × ${genHeight}` : undefined;
  const meta: [string, string | undefined][] = [
    ["주체", a.recipe?.createdBy === "agent" ? "에이전트" + agent : "사용자"],
    ["방식", a.recipe?.method],
    ["모델", a.recipe?.model],
    ["체크포인트", a.recipe?.checkpoint],
    ["LoRA", a.recipe?.loras?.map(l => l.name + " × " + l.strength).join(", ")],
    ["시드", a.recipe?.seed?.toString()],
    ["스텝", a.recipe?.steps?.toString()],
    ["CFG", a.recipe?.cfg?.toString()],
    ["비율", a.recipe?.aspectRatio],
    ["해상도", [dims.w && dims.h ? `${dims.w} × ${dims.h}` : undefined, a.recipe?.imageSize].filter(Boolean).join(" · ")],
    ["생성 해상도", generated],
    ["파일", a.filename],
    ...Object.entries(a.recipe?.metadata ?? {}).flatMap(([key, value]): [string, string][] => {
      if (META_HIDDEN.has(key)) return [];
      if (!["string", "number", "boolean"].includes(typeof value) || !String(value).trim()) return [];
      if (key === "upscaleMode") return [[META_LABELS[key], UPSCALE_MODES[String(value)] ?? String(value)]];
      // Leftover settings of an upscaler that did not run.
      if (upscaleMode === "off" && (key === "upscaleModel" || key === "upscaleTargetScale")) return [];
      if (key === "upscaleTargetScale") return [[META_LABELS[key], `${value}×`]];
      if (META_LABELS[key]) return [[META_LABELS[key], String(value)]];
      return [[fieldLabel(key), String(value)]];
    }),
  ];
  const params = paramRows(a.recipe, META_HIDDEN);
  const command = a.recipe?.command?.trim();

  return (
    <ModalSurface aria-label="크게 보기" className="pop-in fixed inset-0 z-[60] flex bg-stage" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="relative flex min-w-0 flex-1 items-center justify-center p-8" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
        {a.mediaKind === "video" && unplayable === a.id ? (
          <div role="status" className="glass-panel flex w-[400px] max-w-full flex-col items-center rounded-[12px] border-[0.5px] border-line-2 bg-base px-6 py-7 text-center break-keep">
            <Film size={24} strokeWidth={1.5} className="mb-3 text-fg-muted" />
            <div className="max-w-full truncate text-[12px] text-fg-muted" title={a.filename}>{a.filename}</div>
            <div className="mt-1 text-[14px] font-medium text-fg">이 영상 코덱은 앱 내에서 재생할 수 없습니다</div>
            <div className="mt-1 text-[12px] text-fg-muted">ProRes 등 특수 코덱은 외부 플레이어에서 확인할 수 있습니다.</div>
            <button className="btn mt-4" onClick={openExternal}>
              <ExternalLink size={16} /> 외부 앱으로 열기
            </button>
          </div>
        ) : a.mediaKind === "video" ? (
          <video
            key={a.id}
            src={src}
            controls
            autoPlay
            loop
            playsInline
            className="max-h-full max-w-full rounded-[6px] shadow-[0_24px_80px_rgba(0,0,0,0.6)]"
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
            className={`max-h-full max-w-full rounded-[6px] object-contain shadow-[0_24px_80px_rgba(0,0,0,0.6)] ${a.mediaKind === "mask" ? "checker" : ""}`}
            onLoad={(e) => setMeasured({ id: a.id, w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight })}
          />
        )}
        {canNav && (
          <>
            {navBtn(-1)}
            {navBtn(1)}
            <div className="lightbox-index pointer-events-none absolute bottom-3 left-1/2 -translate-x-1/2" aria-live="polite">
              {index + 1} <span className="text-fg-faint">/</span> {total}
            </div>
          </>
        )}
      </div>

      <aside className="glass-panel flex w-[320px] shrink-0 flex-col border-l border-line bg-band">
        <div className="flex h-[44px] shrink-0 items-center justify-between border-b border-line pr-2 pl-4">
          <span className="min-w-0 flex-1 truncate text-[13px] font-medium text-fg">{artifactCaption(a)}</span>
          <button className="icon-btn" onClick={reveal} title="폴더에서 보기" aria-label="폴더에서 보기">
            <FolderOpen size={15} />
          </button>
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
        <div className="scroll-thin flex-1 space-y-5 overflow-y-auto p-4">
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
          <section className="space-y-1.5">
            {meta
              .filter(([, v]) => v?.trim())
              .map(([k, v]) => (
                <div key={k} className="flex items-baseline gap-3 text-[13px] tabular-nums">
                  <span className="w-[84px] shrink-0 text-fg-muted [overflow-wrap:anywhere]">{k}</span>
                  <span className={`min-w-0 flex-1 break-words [overflow-wrap:anywhere] text-fg-soft select-text ${k === "방식" ? "font-medium text-fg" : ""}`}>{v}</span>
                </div>
              ))}
          </section>
          {params.length > 0 && (
            <section className="space-y-1.5">
              <div className="flex items-center justify-between text-[12px] text-fg-muted">
                파라미터
                <CopyText key={a.id} label="파라미터 복사" value={() => JSON.stringify(a.recipe?.params, null, 2)} onToast={onToast} />
              </div>
              {params.map((p) => (
                <div key={p.key} className="flex items-baseline gap-3 text-[13px] tabular-nums">
                  <span className="w-[84px] shrink-0 text-fg-muted [overflow-wrap:anywhere]" title={p.key}>{p.label}</span>
                  <span className="min-w-0 flex-1 text-fg-soft select-text [overflow-wrap:anywhere]" title={p.title}>{p.value}</span>
                </div>
              ))}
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
