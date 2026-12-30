import { test } from "node:test";
import assert from "node:assert/strict";
import {
  alignOf, isTableStart, mathBlock, parseHeading, parseList, rule, splitRow,
  startsBlock, startsItemBlock, tokenizeInline,
} from "../src/lib/markdown.ts";

const text = value => ({ kind: "text", value });
const wrap = (kind, ...children) => ({ kind, children });
function checkLiteral(input, expected = input) {
  const tokens = tokenizeInline(input);
  assert.ok(tokens.every(t => t.kind === "text"));
  assert.equal(tokens.map(t => t.value).join(""), expected);
}

test("all six heading levels interrupt paragraphs and start list item blocks", () => {
  for (let level = 1; level <= 6; level++) {
    const title = "옵션 2. Depth / Color 맵 방식";
    const line = "#".repeat(level) + " " + title;
    assert.deepEqual(parseHeading(line), { tag: "h" + level, text: title });
    assert.ok(startsBlock(line) && startsItemBlock(line));
    assert.equal(parseList(["+ item", line], 0).next, 1);
  }
  assert.equal(parseHeading("####### seven"), null);
  assert.equal(parseHeading("####missing space"), null);
});

test("strike, underscore emphasis and nested formatting", () => {
  for (const [input, kind] of [["~~abc~~", "del"], ["__abc__", "strong"], ["_abc_", "em"]]) {
    assert.deepEqual(tokenizeInline(input), [wrap(kind, text("abc"))]);
  }
  assert.deepEqual(tokenizeInline("***bold italic***"), [wrap("strong", wrap("em", text("bold italic")))]);
  assert.deepEqual(tokenizeInline("**bold with _italic_**"), [wrap("strong", text("bold with "), wrap("em", text("italic")))]);
  assert.deepEqual(tokenizeInline("(_한글_)"), [text("("), wrap("em", text("한글")), text(")")]);
});

test("underscores respect both Unicode word boundaries", () => {
  for (const value of ["moss_image_color_depth_control.safetensors", "a__b__c", "파일_이름_1", "_x_끝", "1_x_", "___abc___"]) checkLiteral(value);
});

test("rules take precedence over bullets, including after list items", () => {
  for (const line of ["***", "___", "---", "* * *", "-  - - -", "_ _ _"]) {
    assert.ok(rule.test(line) && startsBlock(line) && startsItemBlock(line));
    assert.equal(parseList([line], 0), null);
    assert.equal(parseList(["+ item", line], 0).next, 1);
  }
  for (const line of ["--", "* - *", "___x"]) assert.ok(!rule.test(line));
});

test("plus lists nest with ordered and other unordered markers", () => {
  const outer = parseList(["+ first", "  3. inner", "    + deep", "- second", "* third"], 0);
  assert.equal(outer.ordered, false);
  assert.equal(outer.items.length, 3);
  const inner = parseList(outer.items[0], 1);
  assert.equal(inner.ordered, true);
  assert.equal(inner.start, 3);
  assert.deepEqual(parseList(inner.items[0], 1).items, [["deep"]]);
  assert.ok(startsBlock("+ first"));
  assert.ok(!startsBlock("2026. 12. 26"));
});

test("escaped punctuation stays literal", () => {
  for (const ch of ["*", "_", "~", "$", "`", "\\"]) checkLiteral("\\" + ch, ch);
  checkLiteral("\\*x\\* \\_y\\_ \\~\\~z\\~\\~ \\$a\\$", "*x* _y_ ~~z~~ $a$");
  checkLiteral("**unfinished");
});

test("code protects punctuation even inside emphasis", () => {
  const value = "*x* _y_ ~~z~~ $a$";
  assert.deepEqual(tokenizeInline("**`" + value + "`**"), [wrap("strong", { kind: "code", value })]);
});

test("tables preserve escaped pipes and code spans and align columns", () => {
  const lines = ["| a | b | c |", "| :--- | :-: | ---: |"];
  assert.ok(isTableStart(lines, 0));
  assert.deepEqual(splitRow(lines[1]).map(alignOf), ["left", "center", "right"]);
  assert.deepEqual(splitRow("| `a|b` | c\\|d | ``e|f`` |"), ["`a|b`", "c|d", "``e|f``"]);
  assert.ok(!isTableStart(["a | b", "---"], 0));
});

test("KaTeX delimiters protect operators and unfinished blocks remain text", () => {
  for (const [left, right, display] of [["$", "$", false], ["\\(", "\\)", false], ["$$", "$$", true], ["\\[", "\\]", true]]) {
    const expr = "a_b * c_d";
    assert.deepEqual(tokenizeInline(left + expr + right), [{ kind: "math", expr, display }]);
    if (display) {
      assert.deepEqual(mathBlock([left, expr, right], 0), { expr: "\n" + expr + "\n", next: 3 });
      assert.equal(mathBlock([left, expr], 0), null);
    }
  }
  checkLiteral("$10, $5 ~ $20");
});

test("file and web link targets survive tokenization", () => {
  for (const href of ["D:\\assets\\a_b.png", "https://example.org/a_(b)"]) {
    assert.deepEqual(tokenizeInline("[link](" + href + ")"), [{ kind: "link", label: "link", href }]);
  }
});
