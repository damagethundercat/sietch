import { test } from "node:test";
import assert from "node:assert/strict";
import {
  addQuestions, canSteer, draftAnswer, EMPTY_QUESTION_DRAFT, formatAnswers, markAnswered, normalizeQuestions, sanitizeQuestionsItem, toggleCustom, toggleOption,
} from "../src/lib/agentQuestions.ts";

const single = { question: "톤은?", options: ["따뜻하게", "차갑게"] };
const multi = { question: "비율은?", options: ["1:1", "16:9", "9:16"], multiSelect: true };

test("every built-in provider steers", () => {
  for (const provider of ["claude", "codex", "antigravity", "acp"]) assert.ok(canSteer(provider));
  assert.ok(!canSteer("other"));
});
test("malformed questions are dropped or repaired", () => {
  assert.deepEqual(normalizeQuestions([single, null, { question: " " }, { question: "자유", options: [1, "", "a"], multiSelect: "yes" }]),
    [single, { question: "자유", options: ["a"] }]);
  assert.deepEqual(normalizeQuestions("x"), []);
});
test("saved cards keep valid answers only", () => {
  const item = { type: "questions", id: "q", questions: [single, multi], answered: ["a", "b"] };
  assert.deepEqual(sanitizeQuestionsItem(JSON.parse(JSON.stringify(item))), item);
  assert.ok(!("answered" in sanitizeQuestionsItem({ ...item, answered: ["a", 1] })));
  assert.equal(sanitizeQuestionsItem({ ...item, id: 3 }), null);
  assert.equal(sanitizeQuestionsItem({ ...item, questions: [] }), null);
});
test("asking adds one card per id", () => {
  const one = addQuestions([{ type: "text", text: "t" }], "q", [single]);
  assert.deepEqual(one[1], { type: "questions", id: "q", questions: [single] });
  assert.equal(addQuestions(one, "q", [multi]), one);
  assert.equal(addQuestions(one, "r", [multi]).length, 3);
  for (const raw of [[], null, [{ question: "" }]]) assert.equal(addQuestions(one, "s", raw), one);
});
test("a card is answered once", () => {
  const items = [{ type: "text", text: "t" }, { type: "questions", id: "q", questions: [single] }];
  const next = markAnswered(items, "q", ["차갑게"]);
  assert.deepEqual(next[1].answered, ["차갑게"]);
  assert.equal(items[1].answered, undefined);
  assert.equal(markAnswered(next, "q", ["따뜻하게"]), null);
  assert.equal(markAnswered(items, "other", ["x"]), null);
});
test("single choice switches, and typing replaces it", () => {
  let d = toggleOption(toggleOption(EMPTY_QUESTION_DRAFT, 0), 1);
  assert.equal(draftAnswer(single, d), "차갑게");
  d = toggleCustom(d);
  assert.equal(draftAnswer(single, d), "");
  assert.equal(draftAnswer(single, { ...d, custom: " 중간 " }), "중간");
  assert.equal(draftAnswer(single, toggleOption({ ...d, custom: "중간" }, 0)), "따뜻하게");
});
test("multiple choices toggle, keep option order, and add typed text", () => {
  let d = toggleOption(toggleOption(EMPTY_QUESTION_DRAFT, 2, true), 0, true);
  assert.equal(draftAnswer(multi, d), "1:1, 9:16");
  d = { ...toggleCustom(d, true), custom: "4:5" };
  assert.equal(draftAnswer(multi, toggleOption(d, 0, true)), "9:16, 4:5");
});
test("answers read as plain text, numbered when there are several", () => {
  assert.equal(formatAnswers(["a, b"]), "a, b");
  assert.equal(formatAnswers(["a", "b"]), "1. a\n2. b");
});
