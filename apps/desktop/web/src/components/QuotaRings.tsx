import { useEffect } from "react";
import type { AgentProvider, AppSettings, ProviderAccountUsage } from "../types";
import { type QuotaPosition, useQuotaWindow, setQuotaWindow } from "../lib/prefs";
import { providerKey } from "./AgentControls";
import { selectedQuotaWindow, pct, refreshUsage, resetClock, resetIn, useUsage } from "../lib/usage";
import { HoverCard, SlimBar, useHoverCard } from "./HoverCard";
import { ProviderLogo, providerNames } from "./ProviderLogo";
import { Ring } from "./Ring";

export function QuotaWindowToggle() {
  const selected = useQuotaWindow();
  return (
    <div role="group" aria-label="한도 표시 기간" className="flex shrink-0 rounded-full border-[0.5px] border-line-2 bg-base/80 p-[2px]">
      {([["five_hour", "5시간"], ["weekly", "주간"]] as const).map(([value, label]) => (
        <button key={value} aria-pressed={selected === value} onClick={() => setQuotaWindow(value)}
          className="rounded-full px-2 py-0.5 text-[11.5px] text-fg-muted hover:text-fg aria-pressed:bg-hover aria-pressed:text-fg">
          {label}
        </button>
      ))}
    </div>
  );
}

/** Every quota window of one account, or why there is none. */
function AccountQuota({ usage, label }: { usage?: ProviderAccountUsage; label?: string }) {
  const windows = usage?.status === "available" ? usage.windows : [];
  return (
    <div className="space-y-2">
      {label && <div className="truncate text-[11.5px] text-fg-soft">{label}</div>}
      {!windows.length && <p className="[overflow-wrap:anywhere]">{usage?.note || "한도 정보를 확인할 수 없습니다"}</p>}
      {windows.map((w) => {
        const low = Math.round(w.remainingPct) < 15;
        const reset = [resetClock(w.resetsAt), resetIn(w.resetsAt)].filter(Boolean).join(" · ");
        return (
          <div key={w.id}>
            <div className="mb-1 flex items-baseline gap-2">
              <span className="min-w-0 flex-1 truncate">{w.label}</span>
              <span className={`shrink-0 font-medium ${low ? "text-danger" : "text-fg"}`}>{pct(w.remainingPct)} 남음</span>
            </div>
            <SlimBar value={w.remainingPct} low={low} />
            {reset && <div className="mt-1 text-[11px] text-fg-faint">{reset}</div>}
          </div>
        );
      })}
    </div>
  );
}

function QuotaRing({ provider, accounts, rail, loading }: { provider: AgentProvider; accounts: ProviderAccountUsage[]; rail: boolean; loading: boolean }) {
  const { card, trigger } = useHoverCard(true);
  const usage = accounts.at(0);
  const quota = selectedQuotaWindow(usage, useQuotaWindow());
  const left = quota ? Math.round(Math.max(0, Math.min(100, quota.remainingPct))) : null;
  const name = providerNames[provider];
  return (
    <>
      <button
        {...trigger}
        data-tauri-drag-region="false"
        aria-label={`${name} ${quota?.label || "한도"} ${left === null ? "확인 불가" : `${left}% 남음`} · 새로고침`}
        className={`quota-ring ${rail ? "flex-col gap-0.5 px-1 py-1" : "gap-1.5 px-1.5"}`}
        onClick={() => void refreshUsage(0)}
      >
        <Ring value={left === null ? null : left / 100} size={rail ? 26 : 22} low={left !== null && left < 15}>
          <ProviderLogo provider={provider} size={rail ? 13 : 11} />
        </Ring>
        {left ?? "–"}
      </button>
      <HoverCard {...card} side={rail ? "right" : "bottom"} className="w-[248px]">
        <div className="flex items-center gap-2 text-[13px] font-medium text-fg">
          <ProviderLogo provider={provider} size={14} />
          <span className="min-w-0 flex-1 truncate">{name}</span>
          <QuotaWindowToggle />
        </div>
        <div className="mt-2.5 space-y-3">
          {accounts.length > 1
            ? accounts.map((u) => <AccountQuota key={u.accountId} usage={u} label={u.label} />)
            : <AccountQuota usage={usage} />}
        </div>
        <div className="mt-2.5 border-t-[0.5px] border-line pt-2 text-[11px] text-fg-faint">{loading ? "새로고침 중…" : "클릭하여 새로고침"}</div>
      </HoverCard>
    </>
  );
}

/** Remaining quota of every connected provider, one ring each: its default account. The others are in its hover card. */
export function QuotaRings({ settings, position }: { settings: AppSettings | null; position: QuotaPosition }) {
  const { accounts, loading } = useUsage();
  useEffect(() => {
    void refreshUsage(5 * 60_000);
  }, []);
  /** Usage of a provider's accounts, the default one first. */
  const usageOf = (p: AgentProvider) => {
    const main = settings?.accounts.find((a) => a.provider === p && a.isDefault)?.id;
    return (accounts ?? []).filter((u) => u.provider === p).sort((a, b) => Number(b.accountId === main) - Number(a.accountId === main));
  };
  const providers = (["codex", "antigravity", "claude"] as AgentProvider[]).filter(
    (p) => settings?.[`${providerKey(p)}Available`] || usageOf(p).some((u) => u.status === "available"),
  );
  if (!providers.length) return null;
  const rail = position === "rail";
  return (
    <div
      role="group"
      aria-label="에이전트 한도"
      data-tauri-drag-region="false"
      className={rail ? "flex flex-col items-center gap-1.5 pb-1" : "topbar-quota flex items-center gap-1"}
    >
      {providers.map((p) => <QuotaRing key={p} provider={p} accounts={usageOf(p)} rail={rail} loading={loading} />)}
    </div>
  );
}
