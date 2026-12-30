import { test } from "node:test";
import assert from "node:assert/strict";
import { collectCardRenderers, matchCardRenderer } from "../src/lib/pluginCardRenderers.ts";
import {
  applyComposerPrefixes, buildComposerPrefixes, collectComposerControls, collectSlashCommands, controlOption, expandSlashPrompt,
  filterSlashCommands, isControlOn, parseSlashInput, pluginPanelId,
} from "../src/lib/pluginComposer.ts";

const plugin = (id, extra = {}) => ({ id, name: id.toUpperCase(), enabled: true, supported: true, ...extra });
const renderer = (pluginId, rendererId, match, extra = {}) =>
  ({ id: `card-renderer:${pluginId}:${rendererId}`, pluginId, rendererId, title: rendererId, entry: "card.html", match, ...extra });
const artifact = (extra = {}) => ({
  id: "a", filename: "cat.png", filePath: "C:\\space\\assets\\a-Cat.PNG", mimeType: "image/png", mediaKind: "image",
  recipe: { pluginId: "comfy", method: "upscale", createdBy: "agent" }, ...extra,
});
/** Whether one renderer with this matcher takes the card. */
const takes = (match, card = artifact()) =>
  matchCardRenderer(card, collectCardRenderers([plugin("p", { cardRenderers: [renderer("p", "r", match)] })])) !== null;

// ---------------------------------------------------------------- card renderers

test("each matcher field is checked against the card", () => {
  assert.ok(takes({ mediaKinds: ["video", "image"] }));
  assert.ok(!takes({ mediaKinds: ["video"] }));
  assert.ok(takes({ recipePluginIds: ["other", "comfy"] }));
  assert.ok(!takes({ recipePluginIds: ["other"] }));
  assert.ok(takes({ recipeMethods: ["upscale"] }));
  assert.ok(!takes({ recipeMethods: ["inpaint"] }));
  assert.ok(!takes({ recipePluginIds: ["comfy"] }, artifact({ recipe: undefined })));
});
test("MIME types match exactly, or by a prefix that ends with a slash", () => {
  assert.ok(takes({ mimeTypes: ["image/png"] }));
  assert.ok(takes({ mimeTypes: ["image/png"] }, artifact({ mimeType: "IMAGE/PNG" })));
  assert.ok(takes({ mimeTypes: ["image/"] }));
  assert.ok(!takes({ mimeTypes: ["image/p"] }));
  assert.ok(!takes({ mimeTypes: ["image"] }));
  assert.ok(!takes({ mimeTypes: ["video/"] }));
});
test("extensions come from the file path or the file name", () => {
  assert.ok(takes({ extensions: ["png"] }));
  assert.ok(takes({ extensions: ["glb"] }, artifact({ filePath: "/assets/1", filename: "scene.v2.GLB" })));
  assert.ok(!takes({ extensions: ["v2"] }, artifact({ filePath: "/assets/1", filename: "scene.v2.glb" })));
  assert.ok(!takes({ extensions: ["d/file"] }, artifact({ filePath: "/a.d/file", filename: "file" })));
});
test("fields are combined with AND and empty ones are ignored", () => {
  assert.ok(takes({ mediaKinds: ["image"], extensions: ["png"], mimeTypes: [] }));
  assert.ok(!takes({ mediaKinds: ["image"], extensions: ["jpg"] }));
});
test("a matcher without conditions takes nothing", () => {
  assert.ok(!takes({}));
  assert.ok(!takes({ mediaKinds: [], mimeTypes: [], extensions: [], recipePluginIds: [], recipeMethods: [] }));
  assert.ok(!takes(undefined));
});
test("the highest priority wins, then the plugin id, then the renderer id", () => {
  const match = { mediaKinds: ["image"] };
  const list = collectCardRenderers([
    plugin("b", { cardRenderers: [renderer("b", "z", match), renderer("b", "a", match), renderer("b", "top", { mediaKinds: ["video"] }, { priority: 9 })] }),
    plugin("a", { cardRenderers: [renderer("a", "m", match), renderer("a", "low", match, { priority: -1 })] }),
  ]);
  assert.deepEqual(list.map((e) => `${e.plugin.id}:${e.renderer.rendererId}`), ["b:top", "a:m", "b:a", "b:z", "a:low"]);
  assert.equal(matchCardRenderer(artifact(), list).renderer.rendererId, "m");
  assert.equal(matchCardRenderer(artifact({ mediaKind: "video" }), list).plugin.id, "b");
});
test("disabled, unsupported and older plugins render nothing", () => {
  const cardRenderers = [renderer("p", "r", { mediaKinds: ["image"] })];
  assert.deepEqual(collectCardRenderers([plugin("p", { cardRenderers, enabled: false }), plugin("q", { cardRenderers, supported: false }), plugin("r")]), []);
});

// ---------------------------------------------------------------- slash commands

const slash = (pluginId, name, extra = {}) =>
  ({ id: `slash:${pluginId}:${name}`, pluginId, commandId: name, name, label: name, mode: "prompt", promptTemplate: "{{args}}", ...extra });

test("a leading slash is read as a query, then as a command with arguments", () => {
  assert.deepEqual(parseSlashInput("/"), { query: "", name: "", args: "" });
  assert.deepEqual(parseSlashInput("/Fi"), { query: "fi", name: "fi", args: "" });
  assert.deepEqual(parseSlashInput("/film "), { query: null, name: "film", args: "" });
  assert.deepEqual(parseSlashInput("/film  warm tone\n/second "), { query: null, name: "film", args: "warm tone\n/second" });
});
test("ordinary text and paths are not commands", () => {
  for (const text of ["", "film", "make /film", "/usr/bin ls", "/ film", "line\n/film"]) assert.equal(parseSlashInput(text), null, text);
});
test("built-in names are reserved and contested names go to the first plugin id", () => {
  const commands = collectSlashCommands([
    plugin("b", { slashCommands: [slash("b", "film"), slash("b", "compact"), slash("b", "Blind")] }),
    plugin("a", { slashCommands: [slash("a", "film"), slash("a", "grade")] }),
    plugin("0", { enabled: false, slashCommands: [slash("0", "film"), slash("0", "off")] }),
  ]);
  assert.deepEqual(commands.map((c) => [c.name, c.plugin?.id]),
    [["blind", undefined], ["creator", undefined], ["compact", undefined], ["film", "a"], ["grade", "a"]]);
});
test("filtering puts name prefixes before other matches in names and labels", () => {
  const commands = collectSlashCommands([plugin("p", { slashCommands: [slash("p", "to-film"), slash("p", "film"), slash("p", "grain", { label: "Film 입자" }), slash("p", "other")] })]);
  assert.deepEqual(filterSlashCommands(commands, "FILM").map((c) => c.name), ["film", "to-film", "grain"]);
  assert.deepEqual(filterSlashCommands(commands, "comp").map((c) => c.name), ["compact"]);
  assert.equal(filterSlashCommands(commands, "").length, commands.length);
  assert.deepEqual(filterSlashCommands(commands, "none"), []);
});
test("templates are filled literally and only once", () => {
  assert.equal(expandSlashPrompt("{{args}} on {{selection}} / {{args}}", "$1 $$ $& $`", ["@image1", "@note1"]), "$1 $$ $& $` on @image1, @note1 / $1 $$ $& $`");
  assert.equal(expandSlashPrompt("{{args}}|{{selection}}", "{{selection}}", ["{{args}}"]), "{{selection}}|{{args}}");
  assert.equal(expandSlashPrompt("[{{selection}}]", "unused", []), "[]");
});
test("panel ids are completed with their plugin", () => {
  assert.equal(pluginPanelId("p", "main"), "plugin:p:main");
  assert.equal(pluginPanelId("p", "plugin:p:main"), "plugin:p:main");
});

// ---------------------------------------------------------------- composer controls

const control = (controlId, kind, extra = {}) => ({ id: `composer-control:p:${controlId}`, pluginId: "p", controlId, label: controlId, kind, ...extra });
const toggle = control("film", "toggle", { promptPrefix: " Film look. " });
const select = control("ratio", "select", {
  defaultValue: "wide", options: [{ value: "wide", label: "Wide", promptPrefix: "Use 16:9." }, { value: "tall", label: "Tall", promptPrefix: "Use 9:16." }, { value: "any", label: "Any" }],
});

test("toggles and selects add their prefix in display order", () => {
  assert.deepEqual(buildComposerPrefixes([toggle, select], {}), ["Use 16:9."]);
  assert.deepEqual(buildComposerPrefixes([toggle, select], { [toggle.id]: true, [select.id]: "tall" }), ["Film look.", "Use 9:16."]);
  assert.deepEqual(buildComposerPrefixes([toggle, select], { [select.id]: "any" }), []);
});
test("defaults apply until the user changes a control", () => {
  const on = { ...toggle, defaultEnabled: true };
  assert.equal(isControlOn(on, {}), true);
  assert.equal(isControlOn(on, { [on.id]: false }), false);
  assert.equal(isControlOn(on, { [on.id]: "broken" }), true);
  assert.equal(controlOption(select, { [select.id]: "removed" }).value, "wide");
  assert.equal(controlOption(select, { [select.id]: "" }), undefined);
  assert.equal(controlOption({ ...select, defaultValue: undefined }, {}), undefined);
});
test("actions and blank prefixes add nothing", () => {
  const list = [control("run", "action", { promptPrefix: "Prefill" }), control("blank", "toggle", { defaultEnabled: true, promptPrefix: "  " }), control("bare", "toggle", { defaultEnabled: true })];
  assert.deepEqual(buildComposerPrefixes(list, {}), []);
});
test("prefixes go before an unchanged prompt", () => {
  assert.equal(applyComposerPrefixes("  Draw $& a cat\n", ["One.", " ", "Two. "]), "One.\nTwo.\n\n  Draw $& a cat\n");
  assert.equal(applyComposerPrefixes("Draw", []), "Draw");
  assert.equal(applyComposerPrefixes("Draw"), "Draw");
});
test("only usable plugins contribute controls, ordered by plugin id", () => {
  const list = collectComposerControls([plugin("b", { composerControls: [toggle] }), plugin("a", { composerControls: [select] }), plugin("0", { enabled: false, composerControls: [toggle] })]);
  assert.deepEqual(list.map((c) => c.controlId), ["ratio", "film"]);
});
