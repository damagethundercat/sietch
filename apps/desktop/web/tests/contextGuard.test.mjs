import { test } from "node:test";
import assert from "node:assert/strict";
import { decideCompaction, DEFAULT_GUARD, effectiveHardCap } from "../src/lib/contextGuard.ts";

const min = 60_000;
const now = 100 * min;
const snapshot = { threadId: "a", provider: "codex", contextUsage: 150_000, activityAt: now - 30 * min };
const idle = (patch, config = DEFAULT_GUARD) => decideCompaction({ ...snapshot, ...patch }, now, config, "idle");
test("idle window includes the lower bound and excludes abandoned threads", () => {
  assert.ok(idle({}).compact);
  assert.equal(idle({ provider: "claude" }).reason, "too-early");
  assert.ok(idle({ provider: "claude", activityAt: now - 45 * min }).compact);
  assert.equal(idle({ activityAt: now - 60 * min }).reason, "too-late");
  assert.ok(idle({ contextUsage: undefined, usage: { inputTokens: 150_000 } }).compact);
  assert.equal(idle({}, { ...DEFAULT_GUARD, enabled: false }).reason, "disabled");
  for (const patch of [{ running: true }, { queued: true }, { inFlight: true }, { threadId: undefined },
    { contextUsage: undefined }, { contextUsage: 149_999 }]) assert.ok(!idle(patch).compact);
});
test("hard cap fits the reported context window", () => {
  for (const [window, cap] of [[272_000, 231_200], [258_400, 219_640], [200_000, 170_000], [1_000_000, 400_000],
    [undefined, 400_000], [0, 400_000], [-1, 400_000], [NaN, 400_000], [Infinity, 400_000]]) {
    assert.equal(effectiveHardCap(400_000, window), cap);
    const check = (contextTokens) => decideCompaction({ ...snapshot, contextUsage: undefined, activityAt: now,
      usage: { inputTokens: 1, contextTokens, contextWindow: window } }, now, DEFAULT_GUARD, "hard-cap");
    assert.ok(check(cap).compact);
    assert.equal(check(cap - 1).reason, "tokens");
  }
  // A lower cap set by the user still wins, and the idle threshold ignores the window.
  assert.equal(effectiveHardCap(160_000, 272_000), 160_000);
  assert.equal(idle({ contextUsage: 149_999, usage: { inputTokens: 1, contextWindow: 100_000 } }).reason, "tokens");
});
test("hard cap requires new activity and a full cooldown", () => {
  const check = (activityAt, state, contextUsage = 400_000) =>
    decideCompaction({ ...snapshot, contextUsage, activityAt }, now, DEFAULT_GUARD, "hard-cap", state);
  const state = { activityAt: now - 20 * min, compactedAt: now - 10 * min, activitySinceCompaction: false };
  assert.ok(check(now).compact);
  assert.equal(check(now, undefined, 399_999).reason, "tokens");
  assert.equal(check(now, state).reason, "no-activity");
  state.activitySinceCompaction = true;
  assert.equal(check(state.activityAt, state).reason, "no-activity");
  assert.ok(check(now, state).compact);
  assert.equal(check(now, { ...state, compactedAt: state.compactedAt + 1 }).reason, "cooldown");
});
