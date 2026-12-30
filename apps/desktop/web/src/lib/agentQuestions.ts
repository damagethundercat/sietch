import type { AgentProvider, AgentQuestion } from "../types";

/** Every provider here takes a message while it works. Any other one waits for the run to end. */
export const canSteer = (provider: AgentProvider) =>
  provider === "claude" || provider === "codex" || provider === "antigravity" || provider === "acp";

export interface QuestionsItem {
  type: "questions";
  id: string;
  questions: AgentQuestion[];
  /** One answer per question, in order. */
  answered?: string[];
}

/** Keeps what can be shown. Agents and saved chats are both free to send something else. */
export function normalizeQuestions(raw: unknown): AgentQuestion[] {
  if (!Array.isArray(raw)) return [];
  return raw.flatMap((q): AgentQuestion[] => {
    if (typeof q?.question !== "string" || !q.question.trim()) return [];
    const options = Array.isArray(q.options) ? q.options.filter((o: unknown): o is string => typeof o === "string" && !!o.trim()) : [];
    return [{ question: q.question, options, ...(q.multiSelect === true && { multiSelect: true }) }];
  });
}

export function sanitizeQuestionsItem(raw: Record<string, unknown>): QuestionsItem | null {
  const questions = normalizeQuestions(raw.questions);
  if (typeof raw.id !== "string" || !raw.id || !questions.length) return null;
  const { answered } = raw;
  const valid = Array.isArray(answered) && answered.length > 0 && answered.every((a) => typeof a === "string");
  return { type: "questions", id: raw.id, questions, ...(valid && { answered: answered as string[] }) };
}

/** Adds a card for what an agent asked. The same id again, or nothing to ask, adds none. */
export function addQuestions<T extends { type: string }>(items: T[], id: string, raw: unknown): (T | QuestionsItem)[] {
  const questions = normalizeQuestions(raw);
  const known = items.some((it) => it.type === "questions" && (it as unknown as QuestionsItem).id === id);
  return known || !questions.length ? items : [...items, { type: "questions", id, questions }];
}

/** Marks the open card with this id as answered. Null when there is none, so an answer never goes out twice. */
export function markAnswered<T extends { type: string }>(items: T[], id: string, answers: string[]): T[] | null {
  const at = items.findIndex((it) => {
    const card = it as unknown as QuestionsItem;
    return it.type === "questions" && card.id === id && !card.answered;
  });
  return at < 0 ? null : items.map((it, i) => (i === at ? { ...it, answered: answers } : it));
}

/** What the user has chosen so far for one question. `custom` is null until they choose to type. */
export interface QuestionDraft {
  picked: number[];
  custom: string | null;
}
export const EMPTY_QUESTION_DRAFT: QuestionDraft = { picked: [], custom: null };

/** A single choice replaces the last one. Several choices toggle. */
export function toggleOption(draft: QuestionDraft, index: number, multiSelect?: boolean): QuestionDraft {
  if (!multiSelect) return { picked: [index], custom: null };
  const on = draft.picked.includes(index);
  return { ...draft, picked: on ? draft.picked.filter((i) => i !== index) : [...draft.picked, index] };
}
export const toggleCustom = (draft: QuestionDraft, multiSelect?: boolean): QuestionDraft =>
  ({ picked: multiSelect ? draft.picked : [], custom: draft.custom === null ? "" : null });

/** Empty while the question has no answer. */
export function draftAnswer(question: AgentQuestion, draft: QuestionDraft): string {
  const picked = question.options.filter((_, i) => draft.picked.includes(i));
  return [...picked, draft.custom ?? ""].map((s) => s.trim()).filter(Boolean).join(", ");
}

export const formatAnswers = (answers: string[]) =>
  answers.length === 1 ? answers[0] : answers.map((a, i) => `${i + 1}. ${a}`).join("\n");
