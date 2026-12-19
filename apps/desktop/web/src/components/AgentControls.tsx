import { Check, ChevronDown, Shield } from "lucide-react";
import { useId, useRef, type ReactNode } from "react";
import type { AgentAccessMode, AppSettings, SettingsUpdate } from "../types";

const effortLabels: Record<string, string> = {
  minimal: "최소",
  none: "없음",
  low: "낮음",
  medium: "보통",
  high: "높음",
  xhigh: "매우 높음",
  max: "최대",
  ultra: "최상",
};
export const access = [
  { value: "default", label: "Default", desc: "파일 읽기 및 기본 응답 중심" },
  { value: "plan", label: "Plan", desc: "수정 없이 분석과 계획만 제안" },
  { value: "accept-edits", label: "Accept edits", desc: "작업 공간 내 파일 편집 자동 허용" },
  { value: "auto", label: "Auto", desc: "작업 공간 안에서 자율 실행" },
  { value: "full-access", label: "Full Access", desc: "작업 공간 밖 파일·명령까지 전체 허용" },
] satisfies { value: AgentAccessMode; label: string; desc: string }[];

export function agentOptions(s: AppSettings) {
  const current = s.codexModels.find((m) => m.slug === s.codexModel) ?? s.codexModels[0];
  const efforts = current?.reasoningEfforts ?? [];
  const reasoningEffort = [s.codexReasoningEffort, current?.defaultReasoningEffort].find((v) => v && efforts.includes(v)) ?? efforts[0];
  return { model: current?.slug || s.codexModel || undefined, reasoningEffort, accessMode: s.codexAccessMode };
}

// Native popovers live in the top layer, outside the tile's clipping boundaries.
export function Menu({ title, trigger, children, below = false }: { title: string; trigger: ReactNode; children: ReactNode; below?: boolean }) {
  const id = useId();
  const button = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button ref={button} title={title} aria-label={title} popoverTarget={id} className={below ? "icon-btn" : "agent-picker"}>
        {trigger}
        {!below && <ChevronDown size={11} />}
      </button>
      <div
        popover="auto"
        role="group"
        aria-label={title}
        onToggle={(e) => {
          if (e.newState === "open") {
            const el = e.currentTarget;
            (el.querySelector<HTMLButtonElement>('button[aria-pressed="true"]') ?? el.querySelector("button"))?.focus();
          }
        }}
        onKeyDown={(e) => {
          if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) return;
          const items = Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>("button:enabled"));
          if (!items.length) return;
          e.preventDefault();
          e.stopPropagation();
          const i = items.indexOf(document.activeElement as HTMLButtonElement);
          const next = e.key === "Home" ? 0 : e.key === "End" ? items.length - 1 : i + (e.key === "ArrowDown" ? 1 : -1);
          items[(next + items.length) % items.length].focus();
        }}
        id={id}
        className="menu picker-menu scroll-thin rounded-[10px]!"
        onClick={(e) => e.currentTarget.hidePopover()}
        onBeforeToggle={(e) => {
          if (!button.current) return;
          const r = button.current.getBoundingClientRect();
          const down = below ? innerHeight - r.bottom >= 180 || r.top < innerHeight - r.bottom : r.top < 250 && r.top < innerHeight - r.bottom;
          Object.assign(e.currentTarget.style, {
            left: Math.max(6, Math.min(innerWidth - Math.min(250, innerWidth * .95) - 6, r.left)) + "px",
            top: down ? r.bottom + 3 + "px" : "auto",
            bottom: down ? "auto" : innerHeight - r.top + 5 + "px",
            maxHeight: Math.max(60, (down ? innerHeight - r.bottom : r.top) - 12) + "px",
          });
        }}
      >
        {children}
      </div>
    </>
  );
}

export function Picker({
  title,
  value,
  options,
  change,
  shield = false,
}: {
  title: string;
  value?: string;
  options: { label: string; value: string; desc?: string }[];
  change: (value: string) => void;
  shield?: boolean;
}) {
  const selected = options.find((o) => o.value === value);
  return (
    <Menu
      title={selected ? `${title} · ${selected.label}` : title}
      trigger={
        <>
          {shield && <Shield size={13} />}
          <span className={shield ? "access-label" : ""}>{selected?.label ?? "기본값"}</span>
        </>
      }
    >
      <div className="px-2 py-1 text-[12px] text-fg-muted">{title}</div>
      {options.map((o) => (
        <button key={o.value} aria-pressed={value === o.value} className="menu-item" onClick={() => change(o.value)}>
          <span>
            {o.label}
            {o.desc && <small className="block text-fg-muted">{o.desc}</small>}
          </span>
          {value === o.value && <Check className="ml-auto shrink-0 text-accent" size={14} />}
        </button>
      ))}
    </Menu>
  );
}

export function AgentControls({ settings, update }: { settings: AppSettings; update: (u: SettingsUpdate) => void }) {
  const { model, reasoningEffort, accessMode } = agentOptions(settings);
  const current = settings.codexModels.find((m) => m.slug === model);
  return (
    <>
      <Picker
        title="모델 선택"
        value={model}
        options={settings.codexModels.map((m) => ({ value: m.slug, label: m.displayName }))}
        change={(codexModel) => update({ codexModel, codexReasoningEffort: agentOptions({ ...settings, codexModel }).reasoningEffort })}
      />
      <Picker
        title="추론 강도"
        value={reasoningEffort}
        options={(current?.reasoningEfforts ?? []).map((value) => ({ value, label: effortLabels[value] ?? value }))}
        change={(codexReasoningEffort) => update({ codexReasoningEffort })}
      />
      <Picker
        shield
        title="실행 모드"
        value={accessMode}
        options={access}
        change={(value) => update({ codexAccessMode: value as AgentAccessMode })}
      />
    </>
  );
}
