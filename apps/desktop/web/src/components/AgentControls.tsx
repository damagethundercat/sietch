import { Check, ChevronDown, Shield } from "lucide-react";
import { useId, useRef, useState, type ReactNode } from "react";
import type { AgentAccessMode, AgentOptions, AgentProvider, AppSettings, SettingsUpdate } from "../types";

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

export function accessOptions(provider: AgentProvider) {
  if (provider === "codex") return access;
  return access.map((option) => {
    if (option.value === "auto") return { ...option, desc: "모든 도구 권한 요청을 한 번씩 자동 승인" };
    if (option.value === "accept-edits") return { ...option, desc: "읽기·검색·편집 요청만 자동 승인" };
    return option;
  });
}

export function agentOptions(s: AppSettings, provider: AgentProvider = "codex"): AgentOptions {
  const key = provider === "antigravity" ? "agy" : "codex";
  const models = s[`${key}Models`];
  const saved = s[`${key}Model`];
  const current = models.find((m) => m.slug === saved) ?? models[0];
  const efforts = current?.reasoningEfforts ?? [];
  const reasoningEffort = [s[`${key}ReasoningEffort`], current?.defaultReasoningEffort]
    .find((v) => v && efforts.includes(v)) ?? efforts[0] ?? (current ? "" : undefined);
  return { provider, model: current?.slug || saved || undefined, reasoningEffort, accessMode: s[`${key}AccessMode`] };
}

export function modelUpdate(settings: AppSettings, provider: AgentProvider, slug: string): SettingsUpdate {
  const key = provider === "antigravity" ? "agy" : "codex";
  const patch = { [`${key}Model`]: slug };
  const { reasoningEffort } = agentOptions({ ...settings, ...patch }, provider);
  return { ...patch, [`${key}ReasoningEffort`]: reasoningEffort };
}

// Native popovers live in the top layer, outside the tile's clipping boundaries.
export function Menu({ title, trigger, children, below = false, onClose }: { onClose?: () => void; title: string; trigger: ReactNode; children: ReactNode; below?: boolean }) {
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
            (el.querySelector("input") ?? el.querySelector<HTMLButtonElement>('button[aria-pressed="true"]') ?? el.querySelector("button"))?.focus();
          } else onClose?.();
        }}
        onKeyDown={(e) => {
          if (e.target instanceof HTMLInputElement && ["Home", "End"].includes(e.key)) return;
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
  const [query, setQuery] = useState("");
  const search = options.length > 10;
  const filtered = search && query ? options.filter(o =>
    [o.label, o.value, o.desc].some(v => v?.toLowerCase().includes(query.trim().toLowerCase()))) : options;
  const selected = options.find((o) => o.value === value);
  return (
    <Menu
      onClose={() => setQuery("")}
      title={selected ? `${title} · ${selected.label}` : title}
      trigger={
        <>
          {shield && <Shield size={13} />}
          <span className={shield ? "access-label" : ""}>{selected?.label ?? "기본값"}</span>
        </>
      }
    >
      <div className="px-2 py-1 text-[12px] text-fg-muted">{title}</div>
      {search && <input aria-label={title + " 검색"} placeholder="검색" value={query}
        onClick={e => e.stopPropagation()} onChange={e => setQuery(e.target.value)}
        className="sticky top-0 z-10 w-full rounded-md bg-sheet px-2 py-1.5 text-xs text-fg outline-none focus:outline-none" />}
      {!filtered.length && <div className="p-2 text-xs text-fg-muted">검색 결과 없음</div>}
      {filtered.map((o) => (
        <button key={o.value} aria-pressed={value === o.value} className="menu-item" onClick={() => { setQuery(""); change(o.value); }}>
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

export function AgentControls({ settings, update, provider = "codex", onProviderChange }: {
  settings: AppSettings;
  update: (u: SettingsUpdate) => void;
  provider?: AgentProvider;
  onProviderChange?: (p: AgentProvider) => void;
}) {
  const key = provider === "antigravity" ? "agy" : "codex";
  const { model, reasoningEffort, accessMode } = agentOptions(settings, provider);
  const models = settings[`${key}Models`];
  const efforts = models.find((m) => m.slug === model)?.reasoningEfforts ?? [];
  return (
    <>
      {onProviderChange && (
        <Picker title="에이전트 제공자" value={provider}
          options={[
            { value: "codex", label: "Codex", desc: settings.codexAvailable ? "CLI 감지됨" : "CLI 미감지" },
            { value: "antigravity", label: "AGY", desc: settings.agyAvailable ? "Antigravity CLI 감지됨" : "Antigravity CLI 미감지" },
          ]}
          change={(value) => onProviderChange(value as AgentProvider)} />
      )}
      <Picker title="모델 선택" value={model}
        options={models.map((m) => ({ value: m.slug, label: m.displayName }))}
        change={(slug) => update(modelUpdate(settings, provider, slug))} />
      {efforts.length > 0 && (
        <Picker title="추론 강도" value={reasoningEffort}
          options={efforts.map((value) => ({ value, label: effortLabels[value] ?? value }))}
          change={(value) => update({ [`${key}ReasoningEffort`]: value })} />
      )}
      <Picker shield title="실행 모드" value={accessMode} options={accessOptions(provider)}
        change={(value) => update({ [`${key}AccessMode`]: value })} />
    </>
  );
}
