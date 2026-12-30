import { test } from "node:test";
import assert from "node:assert/strict";
import { DEFAULT_HARNESS, delegationMode } from "../src/lib/harness.ts";

test("AI chat titles default to off to match backend HarnessConfig", () => {
  assert.equal(DEFAULT_HARNESS.autoAiTitle, false);
});

test("delegation is off by default and follows legacy settings only when it is missing", () => {
  const profiles = [{ id: "a" }];
  const { delegation, ...legacy } = DEFAULT_HARNESS;
  assert.equal(delegation, "off");
  assert.equal(legacy.includeSwarm, false);
  for (const [harness, agentProfiles, expected] of [
    [undefined, [], "off"],
    [undefined, profiles, "available"],
    [{ ...legacy, includeSwarm: true }, [], "off"],
    [{ ...legacy, includeSwarm: true }, profiles, "available"],
    [{ ...legacy, includeSwarm: false }, profiles, "off"],
    [{ ...legacy, includeSwarm: true, delegation: "off" }, profiles, "off"],
    [{ ...legacy, includeSwarm: false, delegation: "orchestrator" }, [], "orchestrator"],
  ]) assert.equal(delegationMode({ harness, agentProfiles }), expected);
});
