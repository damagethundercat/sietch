import { StickyNote } from "lucide-react";
import { memo, useEffect, useRef, type MouseEvent, type PointerEvent } from "react";
import type { CanvasNote } from "../../types";

interface Props {
  note: CanvasNote;
  x: number;
  y: number;
  w: number;
  h: number;
  selected: boolean;
  editing: boolean;
  draft: string;
  onDraft: (text: string) => void;
  onCommit: () => void;
  onStartEdit: (id: string) => void;
  onPointerDown: (e: PointerEvent<HTMLDivElement>, id: string) => void;
  onResizeStart: (e: PointerEvent<HTMLDivElement>, id: string) => void;
  onContextMenu: (e: MouseEvent<HTMLDivElement>, id: string) => void;
  onHover: (id: string | null) => void;
}

export const NoteCard = memo(function NoteCard({
  note,
  x,
  y,
  w,
  h,
  selected,
  editing,
  draft,
  onDraft,
  onCommit,
  onStartEdit,
  onPointerDown,
  onResizeStart,
  onContextMenu,
  onHover,
}: Props) {
  const taRef = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    if (!editing) return;
    const ta = taRef.current;
    if (!ta) return;
    ta.focus();
    ta.setSelectionRange(ta.value.length, ta.value.length);
  }, [editing]);

  return (
    <div
      data-item="note"
      className="group absolute"
      style={{ left: x, top: y, width: w, height: h }}
      onPointerDown={(e) => {
        if (editing) {
          e.stopPropagation();
          return;
        }
        onPointerDown(e, note.id);
      }}
      onDoubleClick={(e) => {
        e.stopPropagation();
        onStartEdit(note.id);
      }}
      onContextMenu={(e) => onContextMenu(e, note.id)}
      onMouseEnter={() => onHover(note.id)}
      onMouseLeave={() => onHover(null)}
    >
      <div
        className={`flex h-full w-full flex-col overflow-hidden rounded-[10px] border bg-base transition-[box-shadow,border-color] duration-100 ${
          selected
            ? "border-accent shadow-[0_0_0_0.5px_#5bb0ff,0_8px_24px_rgba(0,0,0,0.35)]"
            : "border-white/[0.10] shadow-[0_4px_16px_rgba(0,0,0,0.28)] group-hover:border-white/[0.18]"
        }`}
      >
        <div className="flex items-center gap-1.5 px-3 pt-2.5 pb-1 text-[12px] text-fg-muted">
          <StickyNote size={13} /> 메모
        </div>
        {editing ? (
          <textarea
            ref={taRef}
            value={draft}
            aria-label="메모"
            placeholder="메모를 입력하세요"
            onChange={(e) => onDraft(e.target.value)}
            onBlur={onCommit}
            onPointerDown={(e) => e.stopPropagation()}
            onKeyDown={(e) => {
              e.stopPropagation();
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              if (e.key === "Escape" || (e.key === "Enter" && (e.ctrlKey || e.metaKey))) {
                e.preventDefault();
                taRef.current?.blur();
              }
            }}
            className="scroll-thin min-h-0 flex-1 resize-none bg-transparent px-3 pb-3 text-[13.5px] leading-[21px] text-fg outline-none placeholder:text-fg-faint"
          />
        ) : (
          <div className="scroll-thin flex-1 overflow-hidden px-3 pb-3 text-[13.5px] leading-[21px] whitespace-pre-wrap break-words text-fg">
            {note.text || <span className="text-fg-faint">더블클릭해서 메모 작성</span>}
          </div>
        )}
      </div>
      <div
        className="absolute right-0 bottom-0 h-4 w-4 cursor-nwse-resize opacity-0 transition-opacity group-hover:opacity-100"
        onPointerDown={(e) => {
          e.stopPropagation();
          onResizeStart(e, note.id);
        }}
      >
        <svg viewBox="0 0 16 16" className="h-full w-full text-fg-faint">
          <path d="M14 6 L6 14 M14 10 L10 14" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" />
        </svg>
      </div>
    </div>
  );
});
