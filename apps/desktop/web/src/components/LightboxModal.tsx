import { ModalSurface } from "./ModalSurface";
import { Brush, Check, Copy, X } from "lucide-react";
import { useEffect, useState } from "react";
import { mediaSrc } from "../api";
import type { CanvasArtifact } from "../types";

interface Props {
  artifact: CanvasArtifact;
  onClose: () => void;
  onOpenMask: (id: string) => void;
}

export function LightboxModal({ artifact: a, onClose, onOpenMask }: Props) {
  const [copied, setCopied] = useState(false);
  const [dims, setDims] = useState<{ w: number; h: number }>({ w: a.width, h: a.height });
  const src = mediaSrc(a.filePath);
  const prompt = a.recipe?.prompt;

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" || (e.key === " " && !(e.target as HTMLElement)?.closest?.("video, button"))) {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  const copy = async () => {
    if (!prompt) return;
    try {
      await navigator.clipboard.writeText(prompt);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1400);
    } catch {
      /* clipboard unavailable */
    }
  };

  const provider = a.recipe?.provider?.toLowerCase();
  const agent = provider === "antigravity" || provider === "agy" ? " · AGY" : provider === "codex" ? " · Codex" : "";
  const meta: [string, string | undefined][] = [
    ["주체", a.recipe?.createdBy === "agent" ? "에이전트" + agent : "사용자"],
    ["단계", a.recipe?.stage === "draft" ? "시안" : a.recipe?.stage === "final" ? "최종" : undefined],
    ["방식", a.recipe?.method],
    ["모델", a.recipe?.model],
    ["비율", a.recipe?.aspectRatio],
    ["해상도", [dims.w && dims.h ? `${dims.w} × ${dims.h}` : undefined, a.recipe?.imageSize].filter(Boolean).join(" · ")],
    ["파일", a.filename],
    ["명령", a.recipe?.command],
  ];

  return (
    <ModalSurface aria-label="크게 보기" className="pop-in fixed inset-0 z-[60] flex bg-black/85" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="flex min-w-0 flex-1 items-center justify-center p-8" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
        {a.mediaKind === "video" ? (
          <video
            src={src}
            controls
            autoPlay
            loop
            playsInline
            className="max-h-full max-w-full rounded-[6px] shadow-[0_24px_80px_rgba(0,0,0,0.6)]"
            onLoadedMetadata={(e) => setDims({ w: e.currentTarget.videoWidth, h: e.currentTarget.videoHeight })}
          />
        ) : (
          <img
            src={src}
            alt={a.label || a.recipe?.summary || prompt || a.filename}
            draggable={false}
            className={`max-h-full max-w-full rounded-[6px] object-contain shadow-[0_24px_80px_rgba(0,0,0,0.6)] ${a.mediaKind === "mask" ? "checker" : ""}`}
            onLoad={(e) => setDims({ w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight })}
          />
        )}
      </div>

      <aside className="flex w-[320px] shrink-0 flex-col border-l border-line bg-band">
        <div className="flex h-[44px] shrink-0 items-center justify-between border-b border-line pr-2 pl-4">
          <span className="truncate text-[13px] font-medium text-fg">{a.label || a.recipe?.summary || (a.mediaKind === "video" ? "영상" : a.mediaKind === "mask" ? "마스크" : "이미지")}</span>
          <button className="icon-btn" onClick={onClose} title="닫기 (Esc)">
            <X size={16} />
          </button>
        </div>
        <div className="scroll-thin flex-1 space-y-5 overflow-y-auto p-4">
          {a.recipe?.summary && <section>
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
              .filter(([, v]) => v)
              .map(([k, v]) => (
                <div key={k} className="flex gap-3 text-[13px] tabular-nums">
                  <span className="w-12 shrink-0 text-fg-muted">{k}</span>
                  <span className={`min-w-0 break-all text-fg-soft select-text ${k === "방식" ? "font-medium text-fg" : k === "명령" ? "font-mono text-[12px]" : ""}`}>{v}</span>
                </div>
              ))}
          </section>
        </div>
        <div className="flex gap-2 border-t border-line p-3">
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
