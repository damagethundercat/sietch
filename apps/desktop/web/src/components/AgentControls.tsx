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
const access = [
  { value: "read-only", label: "읽기 전용", desc: "파일을 읽고 분석만 합니다." },
  { value: "workspace-write", label: "워크스페이스", desc: "작업 폴더 안에서 파일을 수정합니다." },
  { value: "full-access", label: "전체 허용", desc: "작업 폴더 밖에서도 파일을 수정할 수 있습니다." },
];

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
        className="menu picker-menu scroll-thin"
        onClick={(e) => e.currentTarget.hidePopover()}
        onBeforeToggle={(e) => {
          if (!button.current) return;
          const r = button.current.getBoundingClientRect();
          Object.assign(e.currentTarget.style, {
            left: Math.max(6, Math.min(innerWidth - Math.min(250, innerWidth * .95) - 6, r.left)) + "px",
            top: below ? r.bottom + 3 + "px" : "auto",
            bottom: below ? "auto" : innerHeight - r.top + 5 + "px",
            maxHeight: Math.max(60, (below ? innerHeight - r.bottom : r.top) - 12) + "px",
          });
        }}
      >
        {children}
      </div>
    </>
  );
}

function Picker({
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
        title="접근 권한"
        value={accessMode}
        options={access}
        change={(value) => update({ codexAccessMode: value as AgentAccessMode })}
      />
    </>
  );
}
