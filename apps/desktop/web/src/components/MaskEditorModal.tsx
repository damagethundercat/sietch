import { ModalSurface } from "./ModalSurface";
import { Brush, Eraser, Loader2, Trash, Undo2, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type PointerEvent } from "react";
import { useHostApi } from "../lib/useHostApi";
import { blobToBase64, errorText, mediaSrc } from "../api";
import type { CanvasArtifact } from "../types";
import { artifactCaption } from "../lib/artifact";

interface Props {
  artifact: CanvasArtifact;
  spaceDir: string;
  onClose: () => void;
  onSaved: (mask: CanvasArtifact) => void;
  onToast: (msg: string, kind?: "info" | "error") => void;
}

interface Stroke {
  erase: boolean;
  size: number; // natural-resolution px
  points: { x: number; y: number }[];
}

const PREVIEW_COLOR = "#ff6e69";

function drawStroke(ctx: CanvasRenderingContext2D, s: Stroke, color: string, eraseMode: "cut" | "paint-black") {
  if (!s.points.length) return;
  ctx.save();
  if (s.erase && eraseMode === "cut") ctx.globalCompositeOperation = "destination-out";
  else ctx.globalCompositeOperation = "source-over";
  const c = s.erase && eraseMode === "paint-black" ? "#000000" : color;
  ctx.strokeStyle = c;
  ctx.fillStyle = c;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.lineWidth = s.size;
  if (s.points.length === 1) {
    const p = s.points[0];
    ctx.beginPath();
    ctx.arc(p.x, p.y, s.size / 2, 0, Math.PI * 2);
    ctx.fill();
  } else {
    ctx.beginPath();
    ctx.moveTo(s.points[0].x, s.points[0].y);
    for (let i = 1; i < s.points.length; i++) ctx.lineTo(s.points[i].x, s.points[i].y);
    ctx.stroke();
  }
  ctx.restore();
}

export function MaskEditorModal({ artifact, spaceDir, onClose, onSaved, onToast }: Props) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const [natural, setNatural] = useState<{ w: number; h: number } | null>(null);
  const [display, setDisplay] = useState<{ w: number; h: number }>({ w: 0, h: 0 });
  const [erase, setErase] = useState(false);
  const [brush, setBrush] = useState(36);
  const [strokes, setStrokes] = useState<Stroke[]>([]);
  const current = useRef<Stroke | null>(null);
  const [cursor, setCursor] = useState<{ x: number; y: number } | null>(null);
  const [saving, setSaving] = useState(false);
  const api = useHostApi();
  const src = mediaSrc(artifact.filePath);

  // Fit the natural-size stage into the available viewport.
  useEffect(() => {
    if (!natural) return;
    const compute = () => {
      const maxW = window.innerWidth - 96;
      const maxH = window.innerHeight - 190;
      const s = Math.min(maxW / natural.w, maxH / natural.h, 1);
      setDisplay({ w: Math.round(natural.w * s), h: Math.round(natural.h * s) });
    };
    compute();
    window.addEventListener("resize", compute);
    return () => window.removeEventListener("resize", compute);
  }, [natural]);

  const redraw = useCallback(() => {
    const c = canvasRef.current;
    if (!c) return;
    const ctx = c.getContext("2d");
    if (!ctx) return;
    ctx.clearRect(0, 0, c.width, c.height);
    for (const s of strokes) drawStroke(ctx, s, PREVIEW_COLOR, "cut");
    if (current.current) drawStroke(ctx, current.current, PREVIEW_COLOR, "cut");
  }, [strokes]);

  useEffect(() => {
    redraw();
  }, [redraw, natural]);

  const undo = useCallback(() => setStrokes((s) => s.slice(0, -1)), []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        onClose();
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") {
        e.preventDefault();
        undo();
      } else if (e.key === "b" || e.key === "B") setErase(false);
      else if (e.key === "e" || e.key === "E") setErase(true);
      else if (e.key === "[") setBrush((b) => Math.max(8, b - 4));
      else if (e.key === "]") setBrush((b) => Math.min(96, b + 4));
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose, undo]);

  const scale = natural && display.w ? natural.w / display.w : 1;

  const toNatural = (e: PointerEvent) => {
    const r = canvasRef.current!.getBoundingClientRect();
    return { x: (e.clientX - r.left) * scale, y: (e.clientY - r.top) * scale };
  };

  const onDown = (e: PointerEvent<HTMLCanvasElement>) => {
    if (e.button !== 0 || !natural) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    current.current = { erase, size: brush * scale, points: [toNatural(e)] };
    redraw();
  };
  const onMove = (e: PointerEvent<HTMLCanvasElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    setCursor({ x: e.clientX - r.left, y: e.clientY - r.top });
    if (!current.current) return;
    current.current.points.push(toNatural(e));
    redraw();
  };
  const onUp = () => {
    const s = current.current;
    current.current = null;
    if (s) setStrokes((prev) => [...prev, s]);
  };

  const save = async () => {
    if (!natural || !strokes.some((s) => !s.erase)) {
      onToast("먼저 마스크 영역을 칠해 주세요");
      return;
    }
    setSaving(true);
    try {
      const out = document.createElement("canvas");
      out.width = natural.w;
      out.height = natural.h;
      const ctx = out.getContext("2d")!;
      ctx.fillStyle = "#000000";
      ctx.fillRect(0, 0, out.width, out.height);
      ctx.imageSmoothingEnabled = false;
      for (const s of strokes) drawStroke(ctx, s, "#ffffff", "paint-black");
      const blob = await new Promise<Blob>((resolve, reject) => out.toBlob((b) => (b ? resolve(b) : reject(new Error("PNG 변환 실패"))), "image/png"));
      const bytesBase64 = await blobToBase64(blob);
      const base = artifact.filename.replace(/\.[^.]+$/, "");
      const mask = await api.importBytes({
        spaceDir,
        filename: `${base}-mask.png`,
        mimeType: "image/png",
        bytesBase64,
        mediaKind: "mask",
        maskForId: artifact.id,
        parentIds: [artifact.id],
        label: "마스크",
      });
      onSaved(mask);
    } catch (err) {
      onToast(`마스크를 저장하지 못했습니다: ${errorText(err)}`, "error");
      setSaving(false);
    }
  };

  return (
    <ModalSurface aria-label="브러시 마스크" className="pop-in fixed inset-0 z-[60] flex flex-col bg-stage">
      {/* Toolbar */}
      <div className="modal-titlebar glass-panel flex h-[48px] shrink-0 whitespace-nowrap items-center gap-3 border-b border-line bg-band px-4">
        <div className="flex items-center gap-2 text-[13px] font-medium text-fg">
          <Brush size={16} className="text-fg-muted" /> 브러시 마스크
        </div>
        <span className="min-w-0 max-w-[260px] truncate text-[12px] text-fg-faint">{artifactCaption(artifact)}</span>

        <div className="mx-auto flex items-center gap-2">
          <div className="flex rounded-[8px] border-[0.5px] border-line-2 bg-sheet p-0.5">
            <button
              className={`flex items-center gap-1.5 h-[26px] rounded-[6px] px-3 text-[13px] ${!erase ? "bg-pressed text-fg" : "text-fg-muted hover:text-fg"}`}
              onClick={() => setErase(false)}
              aria-pressed={!erase}
              title="브러시 (B)"
            >
              <Brush size={15} /> 브러시
            </button>
            <button
              className={`flex items-center gap-1.5 h-[26px] rounded-[6px] px-3 text-[13px] ${erase ? "bg-pressed text-fg" : "text-fg-muted hover:text-fg"}`}
              onClick={() => setErase(true)}
              aria-pressed={erase}
              title="지우개 (E)"
            >
              <Eraser size={15} /> 지우개
            </button>
          </div>
          <div className="flex h-[30px] items-center gap-2 rounded-[8px] border-[0.5px] border-line-2 bg-sheet px-3">
            <span className="text-[12px] text-fg-muted">크기</span>
            <input type="range" aria-label="브러시 크기" min={8} max={96} value={brush} onChange={(e) => setBrush(Number(e.target.value))} className="w-28 accent-accent" />
            <span className="w-6 text-right font-mono text-[12px] text-fg">{brush}</span>
          </div>
          <button className="btn" onClick={undo} disabled={!strokes.length} title="실행 취소 (Ctrl+Z)">
            <Undo2 size={15} /> 되돌리기
          </button>
          <button className="btn" onClick={() => setStrokes([])} disabled={!strokes.length}>
            <Trash size={15} /> 지우기
          </button>
        </div>

        <button className="btn btn-primary" onClick={save} disabled={saving || !natural}>
          {saving ? <Loader2 size={13} className="animate-spin" /> : null} 마스크 저장 (캔버스에 추가)
        </button>
        <button className="icon-btn" onClick={onClose} title="닫기 (Esc)">
          <X size={16} />
        </button>
      </div>

      {/* Stage */}
      <div ref={stageRef} className="flex flex-1 items-center justify-center overflow-hidden p-6">
        <div className="relative overflow-hidden rounded-[6px] shadow-[0_24px_80px_rgba(0,0,0,0.6)]" style={natural ? { width: display.w, height: display.h } : undefined}>
          <img
            src={src}
            alt=""
            draggable={false}
            className="pointer-events-none block h-full w-full select-none"
            onLoad={(e) => setNatural({ w: e.currentTarget.naturalWidth || artifact.width, h: e.currentTarget.naturalHeight || artifact.height })}
            style={natural ? undefined : { maxWidth: "60vw", maxHeight: "60vh", opacity: 0 }}
          />
          {natural && (
            <canvas
              ref={canvasRef}
              width={natural.w}
              height={natural.h}
              className="absolute inset-0 h-full w-full touch-none opacity-55"
              style={{ cursor: "none" }}
              onPointerDown={onDown}
              onPointerMove={onMove}
              onPointerUp={onUp}
              onPointerCancel={onUp}
              onPointerLeave={() => setCursor(null)}
            />
          )}
          {cursor && (
            <div
              className={`pointer-events-none absolute rounded-full border ${erase ? "border-white/80 border-dashed" : "border-white"}`}
              style={{ left: cursor.x - brush / 2, top: cursor.y - brush / 2, width: brush, height: brush, boxShadow: "0 0 0 1px rgba(0,0,0,0.5)" }}
            />
          )}
        </div>
        {!natural && <Loader2 className="absolute animate-spin text-fg-muted" size={22} />}
      </div>
      <div className="pb-4 text-center text-[12px] text-fg-muted">칠한 영역이 흰색, 나머지는 검은색인 원본 해상도 PNG로 저장됩니다 · [ ] 크기 · B/E 전환 · Ctrl+Z</div>
    </ModalSurface>
  );
}
