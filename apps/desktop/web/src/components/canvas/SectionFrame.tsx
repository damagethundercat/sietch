import { memo, type MouseEvent, type PointerEvent } from "react";
import type { CanvasSection } from "../../types";
import { InlineEditor } from "../Drawers";
import type { ResizeHandle } from "./ArtifactCard";

export const SECTION_MIN = { w: 160, h: 120 };
export const SECTION_SIZE = { w: 680, h: 440 };

/** Invisible grips centered on the border. `--canvas-chrome` keeps them usable while zoomed out. */
const HANDLES: [ResizeHandle, string][] = [
  ["n", "inset-x-0 top-0 h-[calc(8px*var(--canvas-chrome,1))] -translate-y-1/2 cursor-ns-resize"],
  ["s", "inset-x-0 bottom-0 h-[calc(8px*var(--canvas-chrome,1))] translate-y-1/2 cursor-ns-resize"],
  ["w", "inset-y-0 left-0 w-[calc(8px*var(--canvas-chrome,1))] -translate-x-1/2 cursor-ew-resize"],
  ["e", "inset-y-0 right-0 w-[calc(8px*var(--canvas-chrome,1))] translate-x-1/2 cursor-ew-resize"],
  ["nw", "top-0 left-0 size-[calc(14px*var(--canvas-chrome,1))] -translate-1/2 cursor-nwse-resize"],
  ["se", "right-0 bottom-0 size-[calc(14px*var(--canvas-chrome,1))] translate-1/2 cursor-nwse-resize"],
  ["ne", "top-0 right-0 size-[calc(14px*var(--canvas-chrome,1))] translate-x-1/2 -translate-y-1/2 cursor-nesw-resize"],
  ["sw", "bottom-0 left-0 size-[calc(14px*var(--canvas-chrome,1))] -translate-x-1/2 translate-y-1/2 cursor-nesw-resize"],
];

/** Strips just inside the border that drag the section. The rest of its surface behaves as empty canvas. */
const EDGES = [
  "inset-x-0 top-0 h-[calc(12px*var(--canvas-chrome,1))]",
  "inset-x-0 bottom-0 h-[calc(12px*var(--canvas-chrome,1))]",
  "inset-y-0 left-0 w-[calc(12px*var(--canvas-chrome,1))]",
  "inset-y-0 right-0 w-[calc(12px*var(--canvas-chrome,1))]",
];

interface Props {
  section: CanvasSection;
  x: number;
  y: number;
  w: number;
  h: number;
  selected: boolean;
  editing: boolean;
  onPointerDown: (e: PointerEvent<HTMLElement>, id: string) => void;
  onResizeStart: (e: PointerEvent<HTMLElement>, id: string, handle: ResizeHandle) => void;
  onContextMenu: (e: MouseEvent<HTMLElement>, id: string) => void;
  onEditTitle: (id: string) => void;
  /** `null` when editing was cancelled. */
  onTitleDone: (id: string, title: string | null) => void;
}

/** A titled frame behind cards and notes. `isolate` keeps its grips below every card. */
export const SectionFrame = memo(function SectionFrame({
  section: s, x, y, w, h, selected, editing, onPointerDown, onResizeStart, onContextMenu, onEditTitle, onTitleDone,
}: Props) {
  return (
    <div
      data-section={s.id}
      data-selected={selected || undefined}
      // The ring keeps its screen width at any zoom.
      className={`section-frame pointer-events-none absolute isolate rounded-[12px] border-[0.5px] bg-tint/[0.03] ${selected ? "border-accent shadow-[0_0_0_calc(1px*var(--canvas-px,1))_var(--color-accent)]" : "border-line-3"}`}
      style={{ left: x, top: y, width: w, height: h }}
      onContextMenu={(e) => onContextMenu(e, s.id)}
    >
      {EDGES.map((className) => (
        <div key={className} data-item="section" className={`pointer-events-auto absolute touch-none cursor-grab active:cursor-grabbing ${className}`}
          onPointerDown={(e) => onPointerDown(e, s.id)} />
      ))}
      {HANDLES.map(([handle, className]) => (
        <div key={handle} data-item="section" data-handle={handle} className={`pointer-events-auto absolute touch-none ${className}`}
          onPointerDown={(e) => onResizeStart(e, s.id, handle)} />
      ))}
      <div
        data-item="section"
        className="pointer-events-auto absolute -top-[26px] left-0 h-[22px] max-w-[calc(100%/var(--canvas-chrome,1))] origin-[0_26px] scale-(--canvas-chrome)"
      >
        {editing ? (
          <div className="w-[200px] max-w-full" onPointerDown={(e) => e.stopPropagation()} onContextMenu={(e) => e.stopPropagation()}>
            <InlineEditor initial={s.title} placeholder="섹션 이름" className="h-[22px]! text-[12px]!" onDone={(title) => onTitleDone(s.id, title)} />
          </div>
        ) : (
          <div
            data-section-title
            title="드래그해서 이동 · Alt+드래그로 틀만 이동 · 더블클릭해서 이름 변경"
            className={`flex h-full max-w-full cursor-grab touch-none items-center rounded-[6px] border-[0.5px] bg-base px-2 text-[12px] font-medium hover:text-fg active:cursor-grabbing ${selected ? "border-accent text-fg" : "border-line-2 text-fg-soft"}`}
            onPointerDown={(e) => onPointerDown(e, s.id)}
            onDoubleClick={() => onEditTitle(s.id)}
          >
            <span className="truncate">{s.title}</span>
          </div>
        )}
      </div>
    </div>
  );
});
