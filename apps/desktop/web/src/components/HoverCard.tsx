import { useEffect, useId, useLayoutEffect, useRef, useState, type FocusEvent, type MouseEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";

export type HoverSide = "top" | "bottom" | "right";
const GAP = 6;
const MARGIN = 8;

/** Opens on hover and on keyboard focus. Spread `trigger` on the anchor and render `HoverCard` with the rest. */
export function useHoverCard() {
  const id = useId();
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  useEffect(() => {
    if (!anchor) return;
    const close = () => setAnchor(null);
    window.addEventListener("blur", close);
    window.addEventListener("resize", close);
    return () => {
      window.removeEventListener("blur", close);
      window.removeEventListener("resize", close);
    };
  }, [anchor]);
  return {
    card: { id, anchor },
    trigger: {
      "aria-describedby": anchor ? id : undefined,
      onMouseEnter: (e: MouseEvent<HTMLElement>) => setAnchor(e.currentTarget),
      onMouseLeave: () => setAnchor(null),
      // A mouse click focuses too, which must not keep the card open.
      onFocus: (e: FocusEvent<HTMLElement>) => e.currentTarget.matches(":focus-visible") && setAnchor(e.currentTarget),
      onBlur: () => setAnchor(null),
    },
  };
}

/** A floating card beside its anchor, outside every clipping parent and kept inside the window. */
export function HoverCard({ id, anchor, side, className = "", children }: {
  id: string; anchor: HTMLElement | null; side: HoverSide; className?: string; children: ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  // Every render: the content may have grown.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el || !anchor) return;
    const r = anchor.getBoundingClientRect();
    const { offsetWidth: w, offsetHeight: h } = el;
    const left = side === "right" ? r.right + GAP : r.left + (r.width - w) / 2;
    const top = side === "right" ? r.top + (r.height - h) / 2 : side === "top" ? r.top - h - GAP : r.bottom + GAP;
    el.style.left = `${Math.max(MARGIN, Math.min(innerWidth - w - MARGIN, left))}px`;
    el.style.top = `${Math.max(MARGIN, Math.min(innerHeight - h - MARGIN, top))}px`;
  });
  if (!anchor) return null;
  return createPortal(
    <div ref={ref} id={id} role="tooltip" data-hover-card
      className={`menu pop-in pointer-events-none fixed z-[80] min-w-0! rounded-[10px]! p-3! text-[12px] leading-[16px] text-fg-muted tabular-nums ${className}`}>
      {children}
    </div>,
    document.body,
  );
}

/** A 3px meter, 0 to 100. */
export function SlimBar({ value, low = false }: { value: number; low?: boolean }) {
  return (
    <div className="usage-track h-[3px]!">
      <div className="usage-fill" data-level={low ? "low" : undefined} style={{ width: `${Math.max(0, Math.min(100, value))}%` }} />
    </div>
  );
}
