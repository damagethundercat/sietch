import { api } from "../api";
import type { PluginInfo, PluginStatus } from "../types";

export type Run = (task: () => Promise<unknown>) => Promise<void>;
export type Toast = (msg: string, kind?: "info" | "error") => void;

/** Same quiet focus as the rest of Settings: the global outline is blue on the light theme. */
export const quiet = "outline-none! focus-visible:ring-1 focus-visible:ring-line-3";
export const field = "h-8 min-w-0 rounded-[8px] border-[0.5px] border-line-2 bg-sheet px-2.5 text-[12px] text-fg outline-none! hover:border-line-3 focus:border-line-3";
export const button = "btn h-8 shrink-0 rounded-[8px] text-[12px] " + quiet;
export const iconButton = "icon-btn " + quiet;
export const list = "rounded-[12px] border-[0.5px] border-line bg-band/65 text-[12px] text-fg-soft";
export const rows = list + " divide-y-[0.5px] divide-line";
export const pill = "shrink-0 rounded-full bg-tint/[0.07] px-1.5 text-[11px] leading-[18px] text-fg-muted";
export const alert = "rounded-[10px] border-[0.5px] border-line-2 bg-band/65 px-3.5 py-2.5 text-[12px] leading-[18px] text-fg select-text [overflow-wrap:anywhere]";

export const statuses: Record<PluginStatus, string> = {
  idle: "대기 중", running: "실행 중", disabled: "비활성", unsupported: "미지원 OS", error: "오류", stopped: "중지",
};

/** What needs attention, or nothing. Checks of a plugin that is switched off are stale. */
export function pluginIssue(p: PluginInfo): string | undefined {
  if (p.error) return p.error;
  const failing = p.enabled ? p.doctor.filter(d => !d.ok) : [];
  return failing.length ? "확인 필요 · " + failing.map(d => d.name).join(", ") : undefined;
}

export function Switch({ on, label, title, disabled, onClick }: {
  on: boolean; label: string; title?: string; disabled?: boolean; onClick: () => void;
}) {
  return <button type="button" role="switch" aria-label={label} aria-checked={on} title={title} disabled={disabled} onClick={onClick}
    className={"group/switch h-[18px] w-8 shrink-0 rounded-full bg-layer-3 p-0.5 transition-colors aria-checked:bg-accent disabled:opacity-40 " + quiet}>
    <span className="block size-3.5 rounded-full bg-white transition-transform group-aria-checked/switch:translate-x-3.5" />
  </button>;
}

export function EnabledSwitch({ plugin: p, busy, run }: { plugin: PluginInfo; busy: boolean; run: Run }) {
  return <Switch on={p.enabled} label={p.name + " 사용"} title={p.enabled ? "끄기" : "켜기"}
    disabled={busy || (!p.supported && !p.enabled)} onClick={() => void run(() => api.setPluginEnabled(p.id, !p.enabled))} />;
}

/** "Shader Lab" → SL, "ComfyUI 스튜디오" → C, "로컬 추론 엔진" → 로. */
function initials(name: string) {
  const words = name.trim().split(/\s+/);
  const latin = words.slice(0, 2).filter(w => /^[a-z0-9]/i.test(w));
  return (latin.length === 2 ? latin[0][0] + latin[1][0] : [...words[0]][0] ?? "?").toUpperCase();
}

export function PluginAvatar({ name, large = false }: { name: string; large?: boolean }) {
  return <span aria-hidden className={"flex shrink-0 items-center justify-center border-[0.5px] border-line-2 bg-base font-medium text-fg-soft "
    + (large ? "size-[40px] rounded-[10px] text-[15px]" : "size-[32px] rounded-[8px] text-[12.5px]")}>{initials(name)}</span>;
}
