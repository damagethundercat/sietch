import { Check, ChevronUp, Circle, CircleDot, CircleMinus, CircleX, ListChecks } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import type { PlanStep } from "../types";

const indicators = {
  pending: [Circle, "대기"],
  in_progress: [CircleDot, "진행 중"],
  completed: [Check, "완료"],
  skipped: [CircleMinus, "건너뜀"],
  failed: [CircleX, "실패"],
} as const;

export function AgentPlanPill({ steps }: { steps: PlanStep[] }) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const id = useId();
  const done = steps.filter((step) => step.status === "completed").length;
  const active = steps.some((step) => step.status === "in_progress");
  const complete = done === steps.length;
  const Icon = complete ? Check : active ? CircleDot : ListChecks;

  useEffect(() => {
    if (complete) setOpen(false);
  }, [complete]);

  useEffect(() => {
    if (!open) return;
    const outside = (e: PointerEvent) => {
      if (!root.current?.contains(e.target as Node)) setOpen(false);
    };
    const escape = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      setOpen(false);
    };
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("keydown", escape, true);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("keydown", escape, true);
    };
  }, [open]);

  return (
    <div className="@container mx-auto mb-1.5 w-full max-w-[760px]">
      <div ref={root} className="relative w-fit">
        <button type="button" aria-expanded={open} aria-controls={open ? id : undefined} onClick={() => setOpen(!open)}
          className="flex h-7 items-center gap-1.5 rounded-full border-[0.5px] border-line bg-band px-2.5 text-[12px] text-fg-muted tabular-nums hover:bg-hover hover:text-fg focus-visible:outline-1 focus-visible:outline-fg-muted">
          <Icon size={14} className={active ? "text-accent" : ""} />
          작업 {done}/{steps.length}개
          <ChevronUp size={12} className={open ? "rotate-180" : ""} />
        </button>
        {open && (
          <ul id={id} aria-label="작업 목록"
            className="glass-panel scroll-thin pop-in absolute bottom-full left-0 z-20 mb-1.5 max-h-[min(320px,40vh)] w-[min(360px,100cqw)] overflow-y-auto rounded-xl border-[0.5px] border-line-2 bg-band p-1.5 shadow-xl">
            {steps.map(({ title, status }, index) => {
              const [Mark, label] = indicators[status];
              const current = status === "in_progress";
              return (
                <li key={index} className={`flex items-start gap-2 rounded-lg px-2 py-1.5 text-[13px] leading-5 ${current ? "bg-base font-medium text-fg" : status === "completed" ? "text-fg-faint" : "text-fg-muted"}`}>
                  <Mark size={14} className={`mt-[3px] shrink-0 ${current ? "text-accent" : ""}`} />
                  <span className="sr-only">{label}</span>
                  <span className="[overflow-wrap:anywhere]">{title}</span>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </div>
  );
}
