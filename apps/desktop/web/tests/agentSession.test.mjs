import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "vite";

test("hydration keeps live turns cancellable and marks only missing runs interrupted", async () => {
  const vite = await createServer({ configFile: false, server: { middlewareMode: true, hmr: false }, optimizeDeps: { noDiscovery: true } });
  try {
    const { sanitizeLoaded } = await vite.ssrLoadModule("/src/agentSession.ts");
    const sessions = ["live", "gone"].map((runId, i) => ({
      id: "agent-" + (i + 1),
      turns: [{ id: "reply", role: "assistant", status: "running", items: [], runId,
        subagents: [{ runId: "worker", parentRunId: runId, status: "running" }] }],
    }));
    const [live, gone] = sanitizeLoaded({ sessions }, new Set(["live", "worker"])).sessions;
    assert.equal(live.runId, "live");
    assert.equal(live.running, true);
    assert.equal(live.turns[0].status, "running");
    assert.equal(live.turns[0].subagents[0].status, "running");
    assert.equal(gone.running, false);
    assert.equal(gone.runId, null);
    assert.equal(gone.turns[0].status, "error");
    assert.equal(gone.turns[0].items[0].type, "error");
  } finally {
    await vite.close();
  }
});
