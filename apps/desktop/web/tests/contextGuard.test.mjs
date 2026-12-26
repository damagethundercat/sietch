import { test } from "node:test";
import assert from "node:assert/strict";
import { decideCompaction, DEFAULT_GUARD } from "../src/lib/contextGuard.ts";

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
