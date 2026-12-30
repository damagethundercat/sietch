import type { AgentProvider, ContextGuardConfig, RunLogUsage } from "../types";

export const TURN_SETTLE_MS = 2_000;
export const DEFAULT_GUARD: ContextGuardConfig = {
  enabled: true, idleMinutes: 30, claudeIdleMinutes: 45, maxIdleMinutes: 60,
  minIdleTokens: 150_000, hardCapTokens: 400_000, cooldownMinutes: 10,
};

export interface CompactionState {
  activityAt: number;
  compactedAt: number;
  activitySinceCompaction: boolean;
}

/** Share of the model's context window that the hard cap never exceeds. */
const WINDOW_RATIO = 0.85;

/** The configured cap, lowered to fit the window when the run reported one. */
export function effectiveHardCap(hardCapTokens: number, contextWindow?: number): number {
  return contextWindow && Number.isFinite(contextWindow) && contextWindow > 0
    ? Math.min(hardCapTokens, Math.floor(contextWindow * WINDOW_RATIO)) : hardCapTokens;
}

interface Snapshot {
  provider: AgentProvider;
  threadId?: string;
  running?: boolean;
  queued?: boolean;
  inFlight?: boolean;
  usage?: RunLogUsage;
  contextUsage?: number;
  activityAt: number;
}

export function decideCompaction(s: Snapshot, now: number, config: ContextGuardConfig,
  trigger: "idle" | "hard-cap", state?: CompactionState) {
  if (!config.enabled) return { reason: "disabled" };
  if (!s.threadId || s.running || s.queued || s.inFlight) return { reason: "unavailable" };
  const tokens = s.contextUsage ?? s.usage?.contextTokens ?? s.usage?.inputTokens;
  const threshold = trigger === "idle" ? config.minIdleTokens : effectiveHardCap(config.hardCapTokens, s.usage?.contextWindow);
  if (tokens == null || !Number.isFinite(tokens) || tokens < threshold) return { reason: "tokens" };
  const idleMs = now - s.activityAt;
  if (!Number.isFinite(idleMs) || idleMs < 0) return { reason: "invalid-activity" };
  if (trigger === "idle") {
    const minutes = s.provider === "claude" ? config.claudeIdleMinutes : config.idleMinutes;
    if (idleMs >= config.maxIdleMinutes * 60_000) return { reason: "too-late" };
    if (idleMs < minutes * 60_000) return { reason: "too-early" };
  }
  if (state && (!state.activitySinceCompaction || s.activityAt <= state.activityAt)) return { reason: "no-activity" };
  if (state && now - state.compactedAt < config.cooldownMinutes * 60_000) return { reason: "cooldown" };
  return { compact: true, tokens, idleMinutes: Math.floor(idleMs / 60_000) } as const;
}
