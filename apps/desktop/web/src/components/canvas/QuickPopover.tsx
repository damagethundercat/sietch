import { ArrowUp, FileUp, MessageSquare, StickyNote, Wand2 } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { ASPECT_RATIOS, IMAGE_MODELS, type AppSettings, type ImageModelId, type ImageSize } from "../../types";

export interface QuickGenerateRequest {
  modelId: ImageModelId;
  prompt: string;
  aspectRatio?: string;
  imageSize?: ImageSize;
}

interface Props {
  left: number;
  top: number;
  settings: AppSettings | null;
  referenceCount: number;
  onGenerate: (req: QuickGenerateRequest) => void;
  onAskAgent: () => void;
  onAddNote: () => void;
  onImport: () => void;
  onClose: () => void;
}

const LS_MODEL = "sietch.quick.model";
const LS_RATIO = "sietch.quick.ratio";
const LS_SIZE = "sietch.quick.size";

export function QuickPopover({ left, top, settings, referenceCount, onGenerate, onAskAgent, onAddNote, onImport, onClose }: Props) {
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

  useEffect(() => {
    taRef.current?.focus();
  }, []);

  const canGenerate = available.length > 0;

  const submit = () => {
    const p = prompt.trim();
    if (!p || !canGenerate) return;
    localStorage.setItem(LS_MODEL, modelId);
    localStorage.setItem(LS_RATIO, ratio);
    localStorage.setItem(LS_SIZE, size);
    onGenerate({ modelId, prompt: p, aspectRatio: ratio === "auto" ? undefined : ratio, imageSize: size });
  };

  return (
    <div
      role="group"
      aria-label="캔버스 작업"
      className="menu pop-in absolute z-40 w-[320px] p-2!"
      style={{ left, top }}
      onPointerDown={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (e.key === "Escape") onClose();
      }}
    >
      {canGenerate ? (
        <div className="mb-1 rounded-[8px] border-[0.5px] border-line-2 bg-band p-2">
          <div className="mb-1.5 flex items-center gap-1.5 text-[12px] text-fg-muted">
            <Wand2 size={14} /> 바로 생성
            {referenceCount > 0 && <span className="ml-auto text-[12px] text-fg-muted">선택 {referenceCount}개 참조</span>}
          </div>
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
            rows={3}
            placeholder="무엇을 만들까요?"
            className="scroll-thin w-full resize-none bg-transparent text-[13.5px] leading-[21px] text-fg outline-none placeholder:text-fg-faint"
          />
          <div className="mt-1.5 flex items-center gap-1">
            <select aria-label="이미지 모델" value={modelId} onChange={(e) => setModelId(e.target.value as ImageModelId)} className="field h-[26px]! min-w-0 flex-1 px-1.5! text-[12px]!">
              {available.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.label}
                </option>
              ))}
            </select>
            <select aria-label="화면 비율" value={ratio} onChange={(e) => setRatio(e.target.value)} className="field h-[26px]! w-[64px]! px-1.5! text-[12px]!">
              {ASPECT_RATIOS.map((r) => (
                <option key={r} value={r}>
                  {r === "auto" ? "Auto" : r}
                </option>
              ))}
            </select>
            <select aria-label="이미지 크기" value={size} onChange={(e) => setSize(e.target.value as ImageSize)} className="field h-[26px]! w-[52px]! px-1.5! text-[12px]!">
              {(["1K", "2K", "4K"] as const).map((s) => (
                <option key={s}>{s}</option>
              ))}
            </select>
            <button className="btn btn-primary h-[26px]! px-2!" disabled={!prompt.trim()} onClick={submit} title="생성 (Enter)">
              <ArrowUp size={15} />
            </button>
          </div>
        </div>
      ) : null}
      <button autoFocus={!canGenerate} className="menu-item" onClick={onAskAgent}>
        <MessageSquare size={15} className="text-fg-muted" /> 에이전트에게 지시하기
      </button>
      <button className="menu-item" onClick={onAddNote}>
        <StickyNote size={15} className="text-fg-muted" /> 메모 추가 <span className="kbd">T</span>
      </button>
      <button className="menu-item" onClick={onImport}>
        <FileUp size={15} className="text-fg-muted" /> 파일 가져오기
      </button>
      {!canGenerate && <div className="px-2.5 pt-1.5 pb-1 text-[12px] leading-[18px] text-fg-muted">설정에서 이미지 API 키를 등록하면 여기서 바로 생성할 수 있어요.</div>}
    </div>
  );
}
