import type { ReactNode } from "react";

/** Circular meter. `value` runs 0..1 clockwise from the top; null draws the track only. */
export function Ring({ value, size, stroke = 2, low = false, children }: {
  value: number | null; size: number; stroke?: number; low?: boolean; children?: ReactNode;
}) {
  const r = (size - stroke) / 2;
  const length = 2 * Math.PI * r;
  return (
    <span className="relative grid shrink-0 place-items-center" style={{ width: size, height: size }}>
      <svg className="absolute inset-0 -rotate-90" width={size} height={size} fill="none" strokeWidth={stroke} aria-hidden>
        <circle className="ring-track" cx={size / 2} cy={size / 2} r={r} />
        {!!value && (
          <circle className="ring-value" data-low={low || undefined} cx={size / 2} cy={size / 2} r={r} strokeLinecap="round"
            strokeDasharray={length} strokeDashoffset={length * (1 - Math.min(1, value))} />
        )}
      </svg>
      {children}
    </span>
  );
}
