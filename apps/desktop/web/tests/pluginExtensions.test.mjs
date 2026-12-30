import { readFile } from "node:fs/promises";
import { test } from "node:test";
import assert from "node:assert/strict";
import { cardActionItems, cardActionPanel, cardActionParams, cardIcon, fillPrompt, matchCardActions } from "../src/lib/pluginCardActions.ts";
import {
  collectPluginThemes, isPluginThemeId, isSafeToken, replaceTokens, resolvePluginTheme, safeTokens, sanitizePluginTheme, themeSwatch, themeTokens,
} from "../src/lib/pluginThemes.ts";

const action = (actionId, targets, extra = {}) =>
  ({ id: `card-action:p:${actionId}`, pluginId: "p", actionId, label: actionId, targets, mode: "action", ...extra });
const plugin = (extra) => ({ id: "p", enabled: true, supported: true, ...extra });
const ids = (list) => list.map((a) => a.actionId);
const theme = (extra = {}) =>
  ({ id: "plugin:p:slate", pluginId: "p", themeId: "slate", label: "Slate", base: "dark", tokens: { "--color-band": "#171b20" }, ...extra });
const DARK = { bg: "#18181b", tile: "#111113", rim: "rim", ink: "ink" };

// ---------------------------------------------------------------- card actions

test("each target matches its own kind only, and any matches all", () => {
  const kinds = ["image", "video", "audio", "mask", "note", "section"];
  const plugins = [plugin({ cardActions: [...kinds.map((k) => action(k, [k])), action("any", ["any"])] })];
  for (const kind of kinds) assert.deepEqual(ids(matchCardActions(plugins, kind)), [kind, "any"]);
});
test("a multiple selection keeps only the actions that take one", () => {
  const plugins = [plugin({ cardActions: [action("one", ["image"]), action("many", ["image"], { multiSelect: true })] })];
  assert.deepEqual(ids(matchCardActions(plugins, "image", 1)), ["one", "many"]);
  assert.deepEqual(ids(matchCardActions(plugins, "image", 3)), ["many"]);
});
test("disabled, unsupported and older plugins add nothing", () => {
  const cardActions = [action("a", ["any"])];
  assert.deepEqual(matchCardActions([plugin({ cardActions, enabled: false }), plugin({ cardActions, supported: false }), plugin({})], "image"), []);
});
test("an action gets the clicked item first and only items it accepts", () => {
  const a = { kind: "image", id: "a", label: "A", path: "C:/a.png" };
  const b = { kind: "image", id: "b", label: "B", path: "C:/b.png" };
  const n = { kind: "note", id: "n", label: "N" };
  const many = action("many", ["image"], { multiSelect: true, params: { strength: 2, primaryId: "spoofed" } });
  const items = cardActionItems(many, b, [a, b, n]);
  assert.deepEqual(items, [b, a]);
  assert.deepEqual(cardActionParams(many, items, "C:/space"), {
    strength: 2, artifactIds: ["b", "a"], noteIds: [], sectionIds: [], primaryId: "b", paths: ["C:/b.png", "C:/a.png"], spaceDir: "C:/space",
  });
  assert.deepEqual(cardActionItems(action("one", ["any"]), b, [a, b, n]), [b]);
  const section = { kind: "section", id: "s", label: "S" };
  const params = cardActionParams(action("s", ["section"]), [section], "C:/space");
  assert.deepEqual([params.sectionIds, params.artifactIds, params.paths], [["s"], [], []]);
});
test("prompt placeholders are filled literally", () => {
  const items = [{ kind: "note", id: "n", label: "$& cost\n{{count}}" }, { kind: "note", id: "m", label: "" }];
  assert.equal(fillPrompt("{{label}} / {{ count }} / {{other}}", items), "$& cost {{count}} / 2 / {{other}}");
});
test("panel ids and icons are normalized", () => {
  assert.equal(cardActionPanel(action("a", [], { panelId: "main" })), "plugin:p:main");
  assert.equal(cardActionPanel(action("a", [], { panelId: "plugin:p:main" })), "plugin:p:main");
  assert.equal(cardActionPanel(action("a", [])), undefined);
  assert.equal(cardIcon("Wand"), "wand");
  assert.equal(cardIcon("unknown"), "puzzle");
  assert.equal(cardIcon(), "puzzle");
});

// ---------------------------------------------------------------- themes

test("ordinary CSS values pass", () => {
  for (const value of ["#fff", "rgba(0, 0, 0, 0.5)", "0 12px 28px rgb(0 0 0 / 38%)", "var(--mx-text)", "color-mix(in srgb, red 20%, blue)", '"Inter", sans-serif'])
    assert.ok(isSafeToken("--color-band", value), value);
});
test("values that escape the declaration or load something are rejected", () => {
  for (const value of ["red; color: blue", "red}", "{", "url(https://x.test/a)", "URL (x)", "u\\72l(x)", 'image-set("a.png" 1x)', "red/**/", "a\nb", "", "  ", 1, null, "x".repeat(600)])
    assert.ok(!isSafeToken("--color-band", value), String(value));
  for (const key of ["color", "-color", "--", "--a b", "--a;b", "--a:b", "--glass-opacity", "--ui-zoom"]) assert.ok(!isSafeToken(key, "red"), key);
  assert.deepEqual(safeTokens({ "--color-band": " #fff ", "--bad": "url(x)", color: "red" }), { "--color-band": "#fff" });
  assert.deepEqual(safeTokens(null), {});
});
test("a theme needs a matching id and a known base", () => {
  assert.ok(isPluginThemeId("plugin:p:slate"));
  for (const id of ["dark", "plugin:p", "plugin::x", "plugin:a:b:c", null]) assert.ok(!isPluginThemeId(id));
  assert.equal(sanitizePluginTheme(theme({ id: "plugin:q:slate" })), null);
  assert.equal(sanitizePluginTheme(theme({ base: "glass-anime" })), null);
  assert.equal(sanitizePluginTheme(theme({ preview: { ...DARK, bg: "url(x)" } })).preview, undefined);
});
test("only enabled and supported plugins offer their own themes", () => {
  const themes = [theme()];
  assert.deepEqual(collectPluginThemes([plugin({ themes })]), themes);
  assert.deepEqual(collectPluginThemes([plugin({ themes, enabled: false }), plugin({ themes, supported: false }), plugin({ id: "q", themes }), plugin({})]), []);
});
test("a saved plugin theme waits for the plugin list, then falls back to dark", () => {
  const saved = theme();
  const { id } = saved;
  assert.deepEqual(resolvePluginTheme(id, undefined, [], false), { theme: id });
  assert.deepEqual(resolvePluginTheme(id, saved, [], false), { theme: id, pluginTheme: saved });
  assert.deepEqual(resolvePluginTheme(id, saved, [], true), { theme: "dark" });
  const updated = theme({ tokens: { "--color-band": "#000000" } });
  assert.deepEqual(resolvePluginTheme(id, saved, [updated], true), { theme: id, pluginTheme: updated });
  assert.deepEqual(resolvePluginTheme("light", saved, [], true), { theme: "light" });
});
test("switching themes removes every variable of the previous one", () => {
  const vars = new Map([["--glass-blur", "22px"]]);
  const style = { setProperty: (k, v) => vars.set(k, v), removeProperty: (k) => vars.delete(k) };
  const first = replaceTokens(style, [], theme({ tokens: { "--color-band": "#111111", "--custom": "1px", "--glass-blur": "0px" } }));
  assert.equal(vars.get("--mx-window-band"), "#111111");
  assert.equal(vars.get("--glass-blur"), "22px");
  const second = replaceTokens(style, first, theme({ tokens: { "--color-sheet": "#222222" } }));
  assert.ok(!vars.has("--color-band") && !vars.has("--mx-window-band") && !vars.has("--custom"));
  assert.deepEqual(replaceTokens(style, second), []);
  assert.deepEqual([...vars], [["--glass-blur", "22px"]]);
});
test("mirrored variables never replace the theme's own and never form a cycle", () => {
  assert.equal(themeTokens(theme({ tokens: { "--color-band": "red", "--mx-window-band": "blue" } }))["--mx-window-band"], "blue");
  assert.deepEqual(themeTokens(theme({ tokens: { "--color-band": "var(--mx-window-band)" } })), { "--color-band": "var(--mx-window-band)" });
});
test("every contract token reaches variables the app reads", async () => {
  const css = (await readFile(new URL("../src/index.css", import.meta.url), "utf8"));
  const used = (key) => css.includes(`var(${key})`) || css.includes(`var(${key},`) || new RegExp(`^\\s*${key}:`, "m").test(css) && key.startsWith("--color-");
  const colors = ["deep", "band", "sheet", "base", "layer-1", "layer-2", "layer-3", "composer", "fg", "fg-soft", "fg-muted", "fg-faint", "accent", "line", "line-2", "line-3"];
  const chrome = ["canvas-bg", "canvas-dot", "hover", "active", "border", "border-strong", "rail-rim", "shadow", "accent", "accent-soft"];
  for (const key of [...colors.map((k) => `--color-${k}`), ...chrome.map((k) => `--mx-${k}`)])
    assert.ok(Object.keys(themeTokens(theme({ tokens: { [key]: "#123456" } }))).some(used), key);
  const tokens = themeTokens(theme({ tokens: { "--mx-hover": "red", "--mx-border": "blue", "--color-line-2": "green", "--mx-shadow": "black" } }));
  assert.deepEqual([tokens["--color-hover"], tokens["--color-line-2"], tokens["--mx-popup-shadow"]], ["red", "green", "0 12px 28px black"]);
});
test("non-object manifest parameters are ignored", () => {
  const item = { kind: "note", id: "n", label: "N" };
  for (const params of [["a"], "abc", null]) assert.ok(!("0" in cardActionParams(action("a", ["any"], { params }), [item], "C:/s")));
});
test("a swatch uses the preview, then tokens, then its base", () => {
  const preview = { bg: "a", tile: "b", rim: "c", ink: "d" };
  assert.deepEqual(themeSwatch(theme({ preview }), DARK), preview);
  assert.deepEqual(themeSwatch(theme({ tokens: { "--color-band": "#171b20", "--color-line": "red", "--color-sheet": "var(--x)" } }), DARK),
    { bg: "#171b20", tile: "#111113", rim: "red", ink: "ink" });
  assert.deepEqual(themeSwatch(theme({ tokens: {} }), DARK), DARK);
});
