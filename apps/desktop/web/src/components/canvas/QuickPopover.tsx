import { useArtifactSrc } from "../../lib/artifact";
import { Picker } from "../AgentControls";
import { ArrowUp, FileUp, MessageSquare, StickyNote, X } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ASPECT_RATIOS, IMAGE_MODELS, type AppSettings, type CanvasArtifact, type ImageModelId, type ImageSize } from "../../types";

export interface QuickGenerateRequest {
  modelId: ImageModelId;
  prompt: string;
  referenceIds: string[];
  aspectRatio?: string;
  imageSize?: ImageSize;
}

interface Props {
  left: number;
  top: number;
  settings: AppSettings | null;
  references: CanvasArtifact[];
  spaceDir?: string;
  generateOnly?: boolean;
  onGenerate: (req: QuickGenerateRequest) => void;
  onAskAgent: () => void;
  onAddNote: () => void;
  onImport: () => void;
  onClose: () => void;
}

const LS_MODEL = "sietch.quick.model";
const LS_RATIO = "sietch.quick.ratio";
const LS_SIZE = "sietch.quick.size";

export function QuickPopover({ left, top, settings, references, spaceDir, generateOnly, onGenerate, onAskAgent, onAddNote, onImport, onClose }: Props) {
  const available = useMemo(
    () =>
      IMAGE_MODELS.filter((m) => (m.provider === "gemini" ? settings?.geminiApiKeyConfigured : settings?.openaiApiKeyConfigured)),
    [settings],
  );
  const [modelId, setModelId] = useState<ImageModelId>(() => {
    const saved = localStorage.getItem(LS_MODEL) as ImageModelId | null;
    return saved && available.some((m) => m.id === saved) ? saved : (available[0]?.id ?? "gemini-nano-banana-3");
  });
  const [ratio, setRatio] = useState<string>(() => localStorage.getItem(LS_RATIO) ?? "auto");
  const [size, setSize] = useState<ImageSize>(() => (localStorage.getItem(LS_SIZE) as ImageSize | null) ?? "1K");
  const [prompt, setPrompt] = useState("");
  const taRef = useRef<HTMLTextAreaElement>(null);

  const [refs, setRefs] = useState(references);
  const panel = useRef<HTMLDivElement>(null);

  useEffect(() => {
    (taRef.current ?? panel.current)?.focus({ preventScroll: true });
  }, [left, top]);

  useLayoutEffect(() => {
    const el = panel.current!;
    const canvas = el.closest<HTMLElement>(".dot-grid");
    if (!canvas) return;
    const place = () => {
      el.style.top = Math.max(8, Math.min(top, canvas.clientHeight - el.offsetHeight - 8)) + "px";
      el.style.left = Math.max(8, Math.min(left, canvas.clientWidth - el.offsetWidth - 8)) + "px";
    };
    const observer = new ResizeObserver(place);
    observer.observe(canvas);
    observer.observe(el);
    place();
    return () => observer.disconnect();
  }, [left, top]);

  useLayoutEffect(() => {
    const el = taRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = Math.min(200, el.scrollHeight) + "px";
  }, [prompt, available.length]);

  function insertRef(index: number) {
    const el = taRef.current;
    if (!el) return;
    el.focus();
    el.setRangeText(`@${index + 1} `, el.selectionStart, el.selectionEnd, "end");
    setPrompt(el.value);
  }

  function removeRef(index: number) {
    setRefs(refs.filter((_, i) => i !== index));
    setPrompt(prompt.replace(/@(\d+)\b/g, (token, digits) => {
      const n = Number(digits);
      if (n === index + 1) return "";
      return n > index + 1 && n <= refs.length ? `@${n - 1}` : token;
    }));
  }

  const canGenerate = available.length > 0;

  const submit = () => {
    const p = prompt.trim();
    if (!p || !canGenerate) return;
    localStorage.setItem(LS_MODEL, modelId);
    localStorage.setItem(LS_RATIO, ratio);
    localStorage.setItem(LS_SIZE, size);
    onGenerate({ referenceIds: refs.map((a) => a.id), modelId, prompt: p, aspectRatio: ratio === "auto" ? undefined : ratio, imageSize: size });
  };

  return (
    <div
      ref={panel}
      tabIndex={-1}
      role="group"
      aria-label="캔버스 작업"
      className="menu pop-in absolute z-40 w-[360px] rounded-[10px]! bg-sheet! p-2! outline-none!"
      onPointerDown={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Escape" && !e.currentTarget.querySelector(":popover-open") && !e.nativeEvent.isComposing) onClose();
      }}
    >
      {canGenerate ? (
        <div className="rounded-[10px] border-[0.5px] border-tint/10 bg-band transition-colors focus-within:border-tint/[0.18]">
          {refs.length > 0 && (
            <div className="scroll-thin flex gap-1.5 overflow-x-auto px-2 pt-2">
              {refs.map((a, i) => (
                <div key={a.id} className="flex shrink-0 items-center rounded-[8px] border-[0.5px] border-tint/10 bg-base p-1">
                  <button className="flex items-center gap-1.5 text-[12px] text-fg-soft hover:text-fg" title={`@${i + 1} 삽입`}
                    onMouseDown={(e) => e.preventDefault()} onClick={() => insertRef(i)}>
                    <RefThumb a={a} spaceDir={spaceDir} />
                    @{i + 1}
                  </button>
                  <button className="icon-btn size-5!" title={`@${i + 1} 제외`} onClick={() => removeRef(i)}><X size={12} /></button>
                </div>
              ))}
            </div>
          )}
          <textarea
            ref={taRef}
            aria-label="이미지 생성 프롬프트"
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              if (e.key === "Enter" && !e.shiftKey) {
                e.preventDefault();
                submit();
              }
            }}
            rows={2}
            placeholder="무엇을 만들까요?"
            className="scroll-thin block max-h-[200px] w-full resize-none bg-transparent px-3 pt-2.5 pb-2 text-[13.5px] leading-[22px] text-fg outline-none focus:outline-none focus-visible:outline-none! placeholder:text-fg-faint"
          />
          <div className="flex items-center gap-0.5 px-2 pb-2 [&>.agent-picker]:px-2! [&>.agent-picker:first-child]:min-w-0 [&>.agent-picker:not(:first-child)]:shrink-0">
            <Picker title="이미지 모델" value={modelId} change={(v) => setModelId(v as ImageModelId)}
              options={available.map((m) => ({ value: m.id, label: m.label }))} />
            <Picker title="화면 비율" value={ratio} change={setRatio}
              options={ASPECT_RATIOS.map((value) => ({ value, label: value === "auto" ? "Auto" : value }))} />
            <Picker title="이미지 크기" value={size} change={(v) => setSize(v as ImageSize)}
              options={["1K", "2K", "4K"].map((value) => ({ value, label: value }))} />
            <button className="send-btn ml-auto rounded-full" disabled={!prompt.trim()} onClick={submit} title="생성 (Enter)">
              <ArrowUp size={15} />
            </button>
          </div>
        </div>
      ) : null}
      {!generateOnly && (
        <div className={canGenerate ? "mt-1.5" : ""}>
          <button autoFocus={!canGenerate} className="menu-item" onClick={onAskAgent}>
            <MessageSquare size={15} className="text-fg-muted" /> 에이전트에게 지시하기
          </button>
          <button className="menu-item" onClick={onAddNote}>
            <StickyNote size={15} className="text-fg-muted" /> 메모 추가 <span className="kbd">T</span>
          </button>
          <button className="menu-item" onClick={onImport}>
            <FileUp size={15} className="text-fg-muted" /> 파일 가져오기
          </button>
        </div>
      )}
      {!canGenerate && <div className="px-2.5 pt-1.5 pb-1 text-[12px] leading-[18px] text-fg-muted">설정에서 이미지 API 키를 등록하면 여기서 바로 생성할 수 있어요.</div>}
    </div>
  );
}

function RefThumb({ a, spaceDir }: { a: CanvasArtifact; spaceDir?: string }) {
  const { src, onError } = useArtifactSrc(a, false, spaceDir);
  return <img src={src} onError={onError} alt="" draggable={false} className="size-7 rounded-[5px] object-cover" />;
}
