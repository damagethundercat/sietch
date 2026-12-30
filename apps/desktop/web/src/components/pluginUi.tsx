import { useEffect, useState, type ReactNode, type Ref } from "react";
import { Check, Copy, Search } from "lucide-react";
import { api, errorText } from "../api";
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
export const heading = "text-[12px] font-medium text-fg-muted";
export const linkButton = "flex items-center gap-1.5 rounded-[6px] py-1 text-[12px] text-fg-muted transition-colors hover:text-fg " + quiet;
/** Covers a clickable list row. Other controls sit above it as `relative` siblings, since buttons cannot nest. */
export const rowButton = "absolute inset-0 transition-colors hover:bg-tint/[0.035] outline-none! focus-visible:ring-1 focus-visible:ring-line-3 focus-visible:ring-inset";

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

/** A small group of exclusive choices. */
export function Segmented<T extends string>({ label, options, value, change, disabled, ref }: {
  label: string; options: readonly (readonly [id: T, name: string])[]; value: T; change: (value: T) => void; disabled?: boolean; ref?: Ref<HTMLDivElement>;
}) {
  return <div ref={ref} role="group" aria-label={label} className="flex w-fit shrink-0 gap-0.5 rounded-[9px] border-[0.5px] border-line bg-band p-0.5">
    {options.map(([id, name]) =>
      <button key={id} type="button" aria-pressed={value === id} disabled={disabled} onClick={() => change(id)}
        className={"h-7 rounded-[7px] px-3 text-[12px] text-fg-muted transition-colors hover:text-fg disabled:pointer-events-none disabled:opacity-50 aria-pressed:bg-tint/[0.09] aria-pressed:font-medium aria-pressed:text-fg " + quiet}>{name}</button>)}
  </div>;
}

export function SearchField({ label, value, change }: { label: string; value: string; change: (value: string) => void }) {
  return <div className="relative min-w-0 flex-[1_1_200px]">
    <Search size={13} className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-fg-faint" />
    <input className={field + " w-full pl-8!"} aria-label={label} placeholder={label} value={value} onChange={e => change(e.target.value)} />
  </div>;
}

export function InfoRow({ label, children }: { label: string; children: ReactNode }) {
  return <div className="flex items-start gap-4 px-4 py-3">
    <span className="w-20 shrink-0 leading-[20px] text-fg">{label}</span>
    {children}
  </div>;
}

export function CopyButton({ label, value, onToast }: { label: string; value: string; onToast: Toast }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1400);
    return () => window.clearTimeout(timer);
  }, [copied]);
  return <button className={iconButton + " h-6! w-6!"} title={copied ? "복사됨" : label} aria-label={copied ? "복사됨" : label}
    onClick={() => navigator.clipboard.writeText(value).then(() => setCopied(true), err => onToast(`복사하지 못했습니다: ${errorText(err)}`, "error"))}>
    {copied ? <Check size={12} /> : <Copy size={12} />}
  </button>;
}
