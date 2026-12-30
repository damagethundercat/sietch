import { test } from "node:test";
import assert from "node:assert/strict";
import { canSteer } from "../src/lib/agentQuestions.ts";
import {
  acpCommandLine, defaultAcpProviderId, EMPTY_ACP_DRAFT, isAgentProvider, mergeAcpProviders, parseAcpDraft, providerLabel, shortVersion, splitAcpArgs, withAcpProvider,
} from "../src/lib/acp.ts";

const status = (id, name, available = true, builtin = true) => ({ spec: { id, name, command: id, args: [], builtin }, available });
const statuses = [status("opencode", "OpenCode", false), status("pi", "Pi")];
const custom = { id: "mine", name: "Mine", command: "mine", args: ["acp"], env: { KEY: "v" } };
const draft = (patch) => parseAcpDraft({ ...EMPTY_ACP_DRAFT, id: "mine", name: "Mine", command: "mine", ...patch }, ["pi", "taken"]);

test("ACP is a provider of its own and steers", () => {
  assert.equal(canSteer("acp"), true);
  assert.ok(isAgentProvider("acp") && isAgentProvider("claude"));
  for (const other of ["opencode", "toString", undefined, 1]) assert.ok(!isAgentProvider(other));
});
test("labels name the actual ACP provider", () => {
  assert.equal(providerLabel("acp", "opencode", statuses), "OpenCode");
  assert.equal(providerLabel("acp", "pi", statuses), "Pi");
  assert.equal(providerLabel("acp", "gone", statuses), "gone");
  assert.equal(providerLabel("acp"), "ACP");
  assert.equal(providerLabel("codex", "pi", statuses), "Codex");
});
test("arguments split on whitespace, except inside quotes", () => {
  assert.deepEqual(splitAcpArgs("  acp   --stdio\t-v "), ["acp", "--stdio", "-v"]);
  assert.deepEqual(splitAcpArgs(`--dir "C:\\My Files" --x='a b' ""`), ["--dir", "C:\\My Files", "--x=a b", ""]);
  assert.deepEqual(splitAcpArgs(" "), []);
  assert.equal(splitAcpArgs('"open'), null);
  assert.equal(acpCommandLine({ command: "opencode", args: ["acp", "a b"] }), 'opencode acp "a b"');
});
test("a custom provider needs a free slug, a name and a bare command", () => {
  assert.deepEqual(draft({ id: " mine ", args: "acp --stdio", defaultModel: " small " }),
    { spec: { id: "mine", name: "Mine", command: "mine", args: ["acp", "--stdio"], defaultModel: "small" }, errors: {} });
  assert.ok(!("defaultModel" in draft({}).spec));
  assert.ok(draft({ id: "a_b-1" }).spec && draft({ id: "x".repeat(48) }).spec);
  for (const id of ["", "Mine", "-a", "_a", "a b", "../a", "한글", "x".repeat(49), "taken", "pi", "opencode", "gemini-cli"]) {
    const { spec, errors } = draft({ id });
    assert.ok(!spec && errors.id, id);
  }
  assert.ok(draft({ name: " " }).errors.name && draft({ name: "x".repeat(61) }).errors.name);
  for (const command of ["", "mine acp", '"mine"', "a\nb"]) assert.ok(draft({ command }).errors.command, command);
  assert.ok(draft({ command: "C:\\Program Files\\mine.exe" }).spec);
  assert.ok(draft({ args: "'open" }).errors.args);
});
test("custom providers merge with what was detected", () => {
  const merged = mergeAcpProviders(statuses, [custom]);
  assert.deepEqual(merged.map((p) => p.spec.id), ["opencode", "pi", "mine"]);
  assert.deepEqual(merged[2], { spec: custom, available: false });
  // A probed one keeps its status, and a deleted one goes away.
  const probed = [...statuses, { spec: custom, available: true, version: "1.0" }];
  assert.equal(mergeAcpProviders(probed, [custom])[2].version, "1.0");
  assert.equal(mergeAcpProviders(probed, []).length, 2);
  assert.equal(mergeAcpProviders(probed).length, 3);
  assert.deepEqual(mergeAcpProviders(), []);
});
test("the default provider is the saved one, else an installed one", () => {
  assert.equal(defaultAcpProviderId({ acpProviderId: "opencode", acpProviders: statuses }), "opencode");
  assert.equal(defaultAcpProviderId({ acpProviders: statuses }), "pi");
  assert.equal(defaultAcpProviderId({}), "opencode");
});
test("the saved model never leaks to a chat on another ACP provider", () => {
  const settings = { acpProviderId: "pi", acpModel: "pi-model", acpProviders: statuses };
  assert.equal(withAcpProvider(settings, "pi", "old").acpModel, "pi-model");
  assert.deepEqual(withAcpProvider(settings, "opencode", "last"), { ...settings, acpProviderId: "opencode", acpModel: "last" });
  assert.equal(withAcpProvider(settings, "opencode").acpModel, "");
});
test("version pills show the number", () => {
  assert.equal(shortVersion("2.1.355 (Claude Code)"), "2.1.355");
  assert.equal(shortVersion("codex-cli 0.150.0-beta.1"), "0.150.0-beta.1");
  assert.equal(shortVersion("nightly"), "nightly");
  assert.equal(shortVersion(null), "");
});
