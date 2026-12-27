import type { QuotaWindow } from "./prefs";
import { useSyncExternalStore } from "react";
import { api, errorText, onActiveHostChanged } from "../api";
import type { AgentProfile, AgentProvider, ProviderAccountUsage, ProviderUsage, RunLogUsage, UsageWindow } from "../types";

interface UsageState {
  /** Usage of every configured account. Null until the first answer. */
  accounts: ProviderAccountUsage[] | null;
  loading: boolean;
  error: string | null;
  fetchedAt: number;
}

// One shared store: Settings and every agent tile read the same snapshot, so N tiles
// finishing at once still cost a single backend call.
let state: UsageState = { accounts: null, loading: false, error: null, fetchedAt: 0 };
let inflight: Promise<void> | null = null;
const listeners = new Set<() => void>();

function set(patch: Partial<UsageState>) {
  state = { ...state, ...patch };
  listeners.forEach((fn) => fn());
}

// The accounts live on the host. An answer still under way from the previous one is dropped.
onActiveHostChanged(() => {
  inflight = null;
  set({ accounts: null, loading: false, error: null, fetchedAt: 0 });
  if (listeners.size) void refreshUsage(0);
});

const allWindows = () => state.accounts?.flatMap((a) => a.windows) ?? [];

/** A cached window whose reset time passed after the fetch shows stale numbers. */
function resetElapsed(now = Date.now()) {
  return allWindows().some((w) => {
    const t = w.resetsAt ? new Date(w.resetsAt).getTime() : NaN;
    return Number.isFinite(t) && t > state.fetchedAt && t <= now;
  });
}

/** How soon to ask again when a window is past its reset and the refetch failed. */
const EXPIRED_RETRY_MS = 5 * 60_000;
let resetTimer: number | undefined;
/** While someone is listening, refetch shortly after the earliest upcoming reset, or retry past one when that failed. */
function scheduleResetRefresh() {
  if (resetTimer !== undefined) window.clearTimeout(resetTimer);
  resetTimer = undefined;
  if (!listeners.size || typeof window === "undefined") return;
  const now = Date.now();
  const wait = Math.min(
    ...allWindows()
      .map((w) => (w.resetsAt ? new Date(w.resetsAt).getTime() : NaN))
      .filter(Number.isFinite)
      .map((t) => (t > now ? t - now + 5_000 : state.error ? EXPIRED_RETRY_MS : Infinity)),
  );
  if (!Number.isFinite(wait)) return;
  resetTimer = window.setTimeout(() => void refreshUsage(0), Math.min(wait, 2_147_000_000));
}

/** Fetch provider usage unless a fresh snapshot (younger than `maxAgeMs`) already exists. */
export function refreshUsage(maxAgeMs = 60_000): Promise<void> {
  if (inflight) return inflight;
  if (state.accounts && Date.now() - state.fetchedAt < maxAgeMs && !resetElapsed()) return Promise.resolve();
  set({ loading: true });
  const request: Promise<void> = api
    .getAccountsUsage()
    .then(
      (accounts) => { if (inflight === request) set({ accounts, error: null, fetchedAt: Date.now() }); },
      (err) => { if (inflight === request) set({ error: errorText(err), fetchedAt: Date.now() }); },
    )
    .finally(() => {
      if (inflight !== request) return;
      inflight = null;
      set({ loading: false });
      scheduleResetRefresh();
    });
  return (inflight = request);
}

function onVisible() {
  if (document.visibilityState === "visible") void refreshUsage(60_000);
}

/** Kept outside the hook: a new function per render would resubscribe, and restart the timer, every time. */
function subscribe(fn: () => void) {
  listeners.add(fn);
  if (listeners.size === 1) {
    document.addEventListener("visibilitychange", onVisible);
    scheduleResetRefresh();
  }
  return () => {
    listeners.delete(fn);
    if (!listeners.size) {
      document.removeEventListener("visibilitychange", onVisible);
      scheduleResetRefresh();
    }
  };
}

export function useUsage(): UsageState {
  return useSyncExternalStore(subscribe, () => state);
}

const FIVE_HOURS = /(?:^|[^\d])5\s*(?:h|시간)/i;

/**
 * The rolling 5-hour window: structured `windowMinutes` first, then an anchored label match
 * (so `15시간` never counts), then Codex `primary` only when its length is unknown.
 */
export function fiveHourWindow(usage: ProviderUsage | undefined): UsageWindow | undefined {
  if (!usage || usage.status !== "available") return undefined;
  return (
    usage.windows.find((w) => w.windowMinutes != null && w.windowMinutes >= 240 && w.windowMinutes <= 360) ??
    usage.windows.find((w) => w.windowMinutes == null && FIVE_HOURS.test(w.label)) ??
    usage.windows.find((w) => w.id === "primary" && w.windowMinutes == null)
  );
}

export function selectedQuotaWindow(usage: ProviderUsage | undefined, period: QuotaWindow) {
  if (usage?.status !== "available") return undefined;
  if (period === "weekly") {
    const weekly = usage.windows.find((w) => w.windowMinutes === 10080 ||
      ["weekly", "seven_day", "gemini-weekly"].includes(w.id));
    if (weekly) return weekly;
  }
  return fiveHourWindow(usage) ?? usage.windows[0];
}

const pad = (n: number) => String(n).padStart(2, "0");
const WEEKDAYS = ["일", "월", "화", "수", "목", "금", "토"];

/** `16:58 리셋`, `내일 09:00 리셋`, `12월 24일 (화) 09:00 리셋`. Null once it has passed. */
export function resetClock(iso?: string, now = new Date()): string | null {
  if (!iso) return null;
  const d = new Date(iso);
  if (Number.isNaN(d.getTime()) || d <= now) return null;
  const clock = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  const day = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diffDays = Math.round((day(d) - day(now)) / 86_400_000);
  if (diffDays <= 0) return `${clock} 리셋`;
  if (diffDays === 1) return `내일 ${clock} 리셋`;
  return `${d.getMonth() + 1}월 ${d.getDate()}일 (${WEEKDAYS[d.getDay()]}) ${clock} 리셋`;
}

/** `2시간 24분 후`, `18분 후`, `3일 후`. */
export function resetIn(iso?: string, now = Date.now()): string | null {
  if (!iso) return null;
  const ms = new Date(iso).getTime() - now;
  if (!Number.isFinite(ms)) return null;
  // An expired reset means the snapshot is stale, not that a reset is imminent.
  if (ms <= 0) return "갱신 대기";
  if (ms <= 60_000) return "곧";
  const mins = Math.round(ms / 60_000);
  if (mins < 60) return `${mins}분 후`;
  const hours = Math.floor(mins / 60);
  if (hours < 48) return `${hours}시간${mins % 60 ? ` ${mins % 60}분` : ""} 후`;
  return `${Math.round(hours / 24)}일 후`;
}

/** `4h 34m 뒤 초기화`, `2d 10h 뒤 초기화`. Null without a reset time. */
export function resetCountdown(iso?: string, now = Date.now()): string | null {
  if (!iso) return null;
  const ms = new Date(iso).getTime() - now;
  if (!Number.isFinite(ms)) return null;
  if (ms <= 0) return "갱신 대기";
  const mins = Math.floor(ms / 60_000);
  if (mins < 1) return "곧 초기화";
  const [d, h, m] = [Math.floor(mins / 1440), Math.floor(mins / 60) % 24, mins % 60];
  const parts = d ? [`${d}d`, h && `${h}h`] : [h && `${h}h`, m && `${m}m`];
  return `${parts.filter(Boolean).join(" ")} 뒤 초기화`;
}

export const pct = (v: number) => `${Math.round(Math.max(0, Math.min(100, v)))}%`;

/** `83.5K`, `1.2M`, `695`. */
export function compactTokens(n: number): string {
  if (!Number.isFinite(n)) return "0";
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(n >= 10_000_000 ? 0 : 1).replace(/\.0$/, "")}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(n >= 100_000 ? 0 : 1).replace(/\.0$/, "")}K`;
  return String(Math.round(n));
}

/** Used only when a run did not report its window. */
function fallbackWindow(provider: AgentProvider, model = ""): number {
  const name = model.toLowerCase();
  // The Claude CLI takes bare aliases such as "opus"; Antigravity uses full "claude-*" slugs.
  if (provider === "claude") return !name || name.includes("opus") ? 1_000_000 : 200_000;
  if (name.includes("claude")) return 200_000;
  if (name.includes("gemini") || provider === "antigravity") return 1_000_000;
  return name.includes("gpt-6") ? 400_000 : 272_000;
}

/** Limits that hold in practice, below the window the model reports: Neon compacts around 400–500K of its 1M. */
const EFFECTIVE_WINDOWS: Record<string, number> = { "gemini-4-neon": 400_000 };
export const defaultContextWindow = (model?: string): number | undefined => EFFECTIVE_WINDOWS[model ?? ""];

/**
 * How full the model's context is after the latest turn: `컨텍스트 114K / 272K (42%)`.
 * The limit is the profile's own, else the one saved for the model, else the built-in one, else what the run reported.
 */
export function contextUsage(usage: RunLogUsage | undefined, { provider, model, profile, overrides }: {
  provider: AgentProvider; model?: string; profile?: Pick<AgentProfile, "contextWindow">; overrides?: Record<string, number>;
}) {
  if (!usage) return { value: 0, label: "컨텍스트 0%", used: 0, size: 0, notes: [] };
  const used = usage.contextTokens ?? usage.inputTokens + usage.outputTokens;
  const raw = usage.contextWindow || fallbackWindow(provider, model);
  const custom = [profile?.contextWindow, model ? overrides?.[model] : undefined].find((n) => n && n > 0);
  // The built-in limit only ever lowers what the run reported.
  const size = custom ?? Math.min(defaultContextWindow(model) ?? raw, raw);
  const value = Math.max(0, Math.min(1, used / size));
  const notes = [custom ? "사용자 설정" : size !== raw && "권장 한도", size !== raw && `모델 전체 ${compactTokens(raw)}`].filter((n) => typeof n === "string");
  return { value, used, size, notes, label: `컨텍스트 ${compactTokens(used)} / ${compactTokens(size)} (${[pct(value * 100), ...notes].join(" · ")})` };
}
