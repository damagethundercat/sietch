import { useEffect } from "react";
import type { AgentProvider, AppSettings, ProviderAccountUsage } from "../types";
import type { QuotaPosition } from "../lib/prefs";
import { providerKey } from "./AgentControls";
import { fiveHourWindow, pct, refreshUsage, resetClock, resetIn, useUsage } from "../lib/usage";
import { ProviderLogo, providerNames } from "./ProviderLogo";
import { Ring } from "./Ring";

function details(name: string, usage: ProviderAccountUsage | undefined) {
  const windows = usage?.status === "available" ? usage.windows : [];
  if (!windows.length) return `${name} · ${usage?.note || "한도 정보를 확인할 수 없습니다"}`;
  return [
    name,
    ...windows.map((w) => [`${w.label} · 남음 ${pct(w.remainingPct)}`, resetClock(w.resetsAt), resetIn(w.resetsAt)].filter(Boolean).join(" · ")),
  ].join("\n");
}

/** Remaining quota of every connected provider, one ring each: its default account. The others are in the tooltip. */
export function QuotaRings({ settings, position }: { settings: AppSettings | null; position: QuotaPosition }) {
  const { accounts } = useUsage();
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
      className={rail ? "flex flex-col items-center gap-1.5 pb-1" : "quota-center flex items-center gap-1"}
    >
      {providers.map((provider) => {
        const all = usageOf(provider);
        const usage = all.at(0);
        const quota = fiveHourWindow(usage) ?? (usage?.status === "available" ? usage.windows[0] : undefined);
        const left = quota ? Math.round(Math.max(0, Math.min(100, quota.remainingPct))) : null;
        const name = providerNames[provider];
        const title = all.length > 1 ? all.map((u) => details(`${name} · ${u.label}`, u)).join("\n\n") : details(name, usage);
        return (
          <button
            key={provider}
            data-tauri-drag-region="false"
            title={title}
            aria-label={`${providerNames[provider]} 한도 ${left === null ? "확인 불가" : `${left}% 남음`} · 새로고침`}
            className={`quota-ring ${rail ? "flex-col gap-0.5 px-1 py-1" : "gap-1.5 px-1.5"}`}
            onClick={() => void refreshUsage(0)}
          >
            <Ring value={left === null ? null : left / 100} size={rail ? 26 : 22} low={left !== null && left < 15}>
              <ProviderLogo provider={provider} size={rail ? 13 : 11} />
            </Ring>
            {left ?? "–"}
          </button>
        );
      })}
    </div>
  );
}
