import { FileUp, Frame, MessageSquare, StickyNote } from "lucide-react";
import { useEffect, useLayoutEffect, useRef } from "react";
import type { ImageModelId, ImageSize } from "../../types";

export interface QuickGenerateRequest {
  modelId: ImageModelId;
  prompt: string;
  referenceIds: string[];
  aspectRatio?: string;
  imageSize?: ImageSize;
  params?: Record<string, unknown>;
  jobId?: string;
  pluginId?: string;
}

interface Props {
  left: number;
  top: number;
  /** Height covered by the floating tile header. */
  topInset?: number;
  localOnly?: boolean;
  onAskAgent: () => void;
  onAddNote: () => void;
  onAddSection: () => void;
  onImport: () => void;
  onClose: () => void;
}

export function QuickPopover({ localOnly, left, top, topInset = 0, onAskAgent, onAddNote, onAddSection, onImport, onClose }: Props) {
  const panel = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const outside = (event: PointerEvent) => {
      if (!panel.current?.contains(event.target as Node)) onClose();
    };
    document.addEventListener("pointerdown", outside, true);
    return () => document.removeEventListener("pointerdown", outside, true);
  }, [onClose]);

  useLayoutEffect(() => {
    const el = panel.current!;
    const canvas = el.closest<HTMLElement>(".dot-grid");
    if (!canvas) return;
    const place = () => {
      el.style.top = Math.max(topInset + 8, Math.min(top, canvas.clientHeight - el.offsetHeight - 8)) + "px";
      el.style.left = Math.max(8, Math.min(left, canvas.clientWidth - el.offsetWidth - 8)) + "px";
    };
    const observer = new ResizeObserver(place);
    observer.observe(canvas);
    observer.observe(el);
    place();
    el.querySelector("button")?.focus({ preventScroll: true });
    return () => observer.disconnect();
  }, [left, top, topInset]);

  return (
    <div
      ref={panel}
      role="group"
      aria-label="캔버스 작업"
      className="menu pop-in absolute z-40 w-[216px] max-w-[calc(100%-16px)] overflow-y-auto scroll-thin"
      style={{ maxHeight: `calc(100% - ${topInset + 16}px)` }}
      onPointerDown={e => e.stopPropagation()}
      onDoubleClick={e => e.stopPropagation()}
      onContextMenu={e => e.stopPropagation()}
      onKeyDown={e => {
        e.stopPropagation();
        if (e.key === "Escape") onClose();
        if (e.altKey || e.metaKey || e.ctrlKey || e.shiftKey) return;
        if (e.key.toLowerCase() === "t") onAddNote();
        if (e.key.toLowerCase() === "f") {
          e.preventDefault(); // The new title input takes focus and would receive this key.
          onAddSection();
        }
      }}
    >
      {!localOnly && <button className="menu-item" onClick={onAskAgent}>
        <MessageSquare size={15} className="text-fg-muted" /> 에이전트에게 지시하기
      </button>}
      <button className="menu-item" onClick={onAddNote}>
        <StickyNote size={15} className="text-fg-muted" /> 메모 추가 <span className="kbd">T</span>
      </button>
      <button className="menu-item" onClick={onAddSection}>
        <Frame size={15} className="text-fg-muted" /> 섹션 추가 <span className="kbd">F</span>
      </button>
      <button className="menu-item" onClick={onImport}>
        <FileUp size={15} className="text-fg-muted" /> 파일 가져오기
      </button>
    </div>
  );
}
