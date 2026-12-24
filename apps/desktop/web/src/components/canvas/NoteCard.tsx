import { memo, useEffect, useRef, type MouseEvent, type PointerEvent } from "react";
import { MarkdownView } from "../MarkdownView";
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
  const bodyRef = useRef<HTMLDivElement>(null);
  // Canvas zoom is native, so intercept the wheel before React's delegated events.
  useEffect(() => {
    const body = bodyRef.current!;
    const wheel = (e: WheelEvent) => {
      const el = body.firstElementChild;
      if (el && !e.ctrlKey && !e.metaKey && el.scrollHeight > el.clientHeight + 1) e.stopPropagation();
    };
    body.addEventListener("wheel", wheel, { passive: true });
    return () => body.removeEventListener("wheel", wheel);
  }, []);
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
        if (editing || (e.target as Element).closest("a")) {
          e.stopPropagation();
          return;
        }
        onPointerDown(e, note.id);
      }}
      onDoubleClick={(e) => {
        e.stopPropagation();
        if (!editing && !(e.target as Element).closest("a")) onStartEdit(note.id);
      }}
      onContextMenu={(e) => onContextMenu(e, note.id)}
      onMouseEnter={() => onHover(note.id)}
      onMouseLeave={() => onHover(null)}
    >
      <div
        ref={bodyRef}
        className={`flex h-full w-full flex-col overflow-hidden rounded-[10px] border bg-base transition-[box-shadow,border-color] duration-100 ${
          editing ? "border-tint/[0.24]" : selected ? "border-accent" : "border-tint/[0.10] group-hover:border-tint/[0.18]"
        }`}
      >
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
            className="scroll-thin min-h-0 flex-1 resize-none bg-transparent p-3 text-[13.5px] leading-[22px] text-fg outline-none focus:outline-none focus-visible:outline-none! placeholder:text-fg-faint"
          />
        ) : (
          <div className="scroll-thin min-h-0 flex-1 overflow-y-auto p-3 text-[13.5px] leading-[22px] break-words text-fg">
            {note.text.trim() ? <MarkdownView text={note.text} compact /> : <span className="text-fg-faint">더블클릭해서 메모 작성</span>}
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
