import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { decideCompaction, TURN_SETTLE_MS } from "./lib/contextGuard";
import { addQuestions, canSteer, markAnswered, sanitizeQuestionsItem } from "./lib/agentQuestions";
import { compactTokens } from "./lib/usage";
import { isAgentProvider } from "./lib/acp";
import { applyComposerPrefixes } from "./lib/pluginComposer";
import type { ContextGuardConfig } from "./types";
import { apiFor, errorText, type SietchApi } from "./api";
import { LOCAL_HOST_ID, spaceKey } from "./lib/hosts";
import type { AgentOptions, AgentProfile, AgentProvider, AgentEvent, AgentQuestion, PlanStep, PlanStepStatus, CanvasArtifact, MediaKind, RunLogEntry, RunLogUsage, SelectionSnapshot } from "./types";

export interface TurnRef {
  index: number; // 1-based position among the references of this prompt
  /** `@image1`. Missing in chats saved before typed aliases. */
  alias?: string;
  kind: MediaKind | "note";
  artifactId?: string;
  noteId?: string;
  /** An image pasted into the message. It lives in `scratch/`, not on the canvas. */
  filePath?: string;
}

export type AssistantItem =
  | { type: "text"; text: string; streaming: boolean }
  | { type: "plan"; text: string }
  | { type: "thinking"; text: string }
  | { type: "command"; id: string; command: string; running: boolean; exitCode?: number; output?: string }
  | { type: "artifact"; artifact: CanvasArtifact }
  /** A message the user sent into the run while it was working. */
  | { type: "steered"; text: string; refs: TurnRef[] }
  /** Questions the agent asked. `answered` holds one answer per question once the user sent them. */
  | { type: "questions"; id: string; questions: AgentQuestion[]; answered?: string[] }
  /** The user stopped the run. Nothing went wrong. */
  | { type: "cancelled" }
  | { type: "error"; message: string };

/** A worker the lead run started. Its events stay here and never change the lead's own turn. */
export interface SubagentRun {
  runId: string;
  parentRunId: string;
  title: string;
  role?: string;
  provider: AgentProvider;
  model?: string;
  profileId?: string;
  status: "running" | "done" | "error" | "cancelled";
  items: AssistantItem[];
  committedArtifactIds: string[];
  startedAt: string;
  finishedAt?: string;
  error?: string;
}

export type Turn =
  | { id: string; role: "compact"; text: string; at: number; threadId: string; usage?: RunLogUsage }
  | { id: string; role: "user"; text: string; refs: TurnRef[] }
  | {
      id: string; role: "assistant"; plan?: PlanStep[]; runId: string | null; items: AssistantItem[]; status: "running" | "done" | "error"; subagents?: SubagentRun[];
      /** ISO times. Missing in chats saved before turns were timed. */
      startedAt?: string;
      finishedAt?: string;
    };

/** A follow-up written while the agent was working. It lives in memory only. */
export interface QueuedMessage {
  id: string;
  prompt: string;
  selection: SelectionSnapshot;
  refs: TurnRef[];
  options: AgentOptions;
}

export interface Chat {
  plan?: PlanStep[];
  provider: AgentProvider;
  /** The ACP CLI this chat talks to. Its thread means nothing to another one. */
  acpProviderId?: string;
  /** Account the thread belongs to. Missing means the default account. */
  accountId?: string;
  profileId?: string;
  /** Fast Mode chosen by hand for this conversation. It wins over the profile, and goes when the profile changes. */
  fastMode?: boolean;
  blindMode?: boolean;
  creatorMode?: boolean;
  id: string;
  title: string;
  /** The user named this conversation, so an automatic title never replaces it. */
  titleCustomized?: boolean;
  turns: Turn[];
  threadId?: string;
  runId: string | null;
  running: boolean;
  /** ISO time of the last prompt, or of creation. Older sessions get it from the run logs. */
  lastActiveAt?: string;
  /** Latest context usage, restored from a compaction notice or the run logs. */
  usage?: RunLogUsage;
  compacting?: boolean;
  slotOptions?: Pick<AgentOptions, "acpProviderId" | "model" | "reasoningEffort" | "accessMode" | "fastMode">;
  /** Sent one by one as runs finish. Never saved. */
  queued?: QueuedMessage[];
}
/** `loading` until sessions.json is read; `error` if it could not be read (never overwrite it then). */
export type Hydration = "loading" | "ready" | "error";
type ProfileChoice = Pick<AgentProfile, "id" | "provider" | "acpProviderId" | "accountId">;
type State = { sessions: Chat[]; activeSessionId: string; hydration: Hydration };
type Action =
  | { kind: "ensure" | "create"; id: string; provider?: AgentProvider; acpProviderId?: string }
  | { kind: "provider"; id: string; provider: AgentProvider; acpProviderId?: string }
  | { kind: "request" }
  | { kind: "compact"; id: string }
  | { kind: "rename"; id: string; title: string; customized?: boolean }
  | { kind: "select" | "remove" | "cancel"; id: string }
  | { kind: "account"; id: string; accountId?: string }
  | { kind: "profile"; id: string; profile: ProfileChoice | null }
  | { kind: "blind"; id: string; blindMode: boolean }
  | { kind: "creator"; id: string; creatorMode: boolean }
  | { kind: "fast"; id: string; fastMode: boolean }
  | { kind: "unqueue"; id: string; queueId: string }
  /** The first message in line unless `queueId` names one. */
  | { kind: "sendQueued"; id: string; queueId?: string }
  | { kind: "interrupt"; id: string; queueId: string }
  | { kind: "answer"; id: string; questionId: string; answers: string[]; prompt: string; options: AgentOptions }
  | { kind: "fork"; id: string; newId: string; turnId: string }
  | { kind: "send" | "enqueue"; id: string; prompt: string; selection: SelectionSnapshot; refs: TurnRef[]; options: AgentOptions };

type Assistant = Extract<Turn, { role: "assistant" }>;
/** Folds what a run said or did into its items. A lead and its subagents read the same way. */
function applyItems(current: AssistantItem[], e: AgentEvent): AssistantItem[] {
  const items = current.slice();
  const last = items.at(-1);
  /** Anything after a reply closes it, so it never looks unfinished. */
  const closeText = () => {
    for (let i = 0; i < items.length; i++) {
      const it = items[i];
      if (it.type === "text" && it.streaming) items[i] = { ...it, streaming: false };
    }
  };
  switch (e.kind) {
    case "thinking":
      closeText();
      if (last?.type === "thinking") items[items.length - 1] = { ...last, text: `${last.text}${last.text && !e.delta ? "\n" : ""}${e.text}` };
      else items.push({ type: "thinking", text: e.text });
      break;
    case "command_start":
      closeText();
      items.push({ type: "command", id: e.id, command: e.command, running: true });
      break;
    case "command_end": {
      const i = items.findIndex((it) => it.type === "command" && it.id === e.id);
      const item: AssistantItem = {
        type: "command",
        id: e.id,
        command: e.command,
        running: false,
        exitCode: e.exitCode,
        output: capOutput(e.output),
      };
      if (i >= 0) items[i] = item;
      else items.push(item);
      break;
    }
    case "message_delta":
      if (last?.type === "text" && last.streaming) items[items.length - 1] = { ...last, text: last.text + e.text };
      else items.push({ type: "text", text: e.text, streaming: true });
      break;
    case "message_done":
      if (last?.type === "text" && last.streaming) items[items.length - 1] = { type: "text", text: e.text || last.text, streaming: false };
      else if (e.text) items.push({ type: "text", text: e.text, streaming: false });
      break;
    case "artifact_committed":
      items.push({ type: "artifact", artifact: e.artifact });
      break;
    case "user_steered":
      closeText();
      items.push({ type: "steered", text: e.text, refs: [] });
      break;
    case "questions_asked":
      closeText();
      return addQuestions(items, e.id, e.questions);
    case "finished":
    case "error":
      closeText();
      for (let i = 0; i < items.length; i++) {
        const it = items[i];
        if (it.type === "command" && it.running) items[i] = { ...it, running: false };
      }
      break;
  }
  return items;
}

/** `중단했습니다` and `취소되었습니다` are how chats saved before `cancelled` items say the same. */
const CANCELLED = /^(?:사용자가 )?중단했습니다\.?$|^취소되었습니다\.?$/;
const isCancelled = (e: { message: string; errorKind?: string }) =>
  e.errorKind ? e.errorKind === "cancelled" : CANCELLED.test(e.message.trim());

const planLabels: Record<PlanStepStatus, string> = {
  pending: "대기", in_progress: "진행 중", completed: "완료", skipped: "건너뜀", failed: "실패",
};

function sanitizePlan(raw: unknown): PlanStep[] | undefined {
  if (!Array.isArray(raw)) return;
  return raw.filter((step) => typeof step?.title === "string" && step.title.trim()
    && typeof step.status === "string" && Object.hasOwn(planLabels, step.status));
}

/** Events of the lead run. Subagent events go through `applyWorkerEvent` and never reach the chat. */
function applyEvent(chat: Chat, e: AgentEvent) {
  const turn = chat.turns.at(-1);
  if (turn?.role !== "assistant" || turn.runId !== e.runId) return;
  const next: Assistant = { ...turn, items: applyItems(turn.items, e) };
  chat.turns = [...chat.turns.slice(0, -1), next];
  switch (e.kind) {
    case "plan_updated": {
      const previous = [...(turn.plan ?? [])];
      next.plan = chat.plan = e.steps;
      for (const step of e.steps) {
        const index = previous.findIndex((old) => old.title === step.title);
        const old = index < 0 ? undefined : previous.splice(index, 1)[0];
        if (old?.status === step.status) continue;
        const label = old ? planLabels[step.status] : "+ 추가됨";
        next.items.push({ type: "plan", text: label + " " + step.title });
      }
      break;
    }
    case "started":
      next.startedAt ??= new Date().toISOString();
      if (e.accountId) {
        // Another account cannot resume the old thread.
        if (chat.accountId && chat.accountId !== e.accountId) chat.threadId = undefined;
        chat.accountId = e.accountId;
      }
      if (e.threadId) chat.threadId = e.threadId;
      break;
    case "thread":
      chat.threadId = e.threadId;
      if (e.accountId) chat.accountId = e.accountId;
      break;
    case "finished":
      if (e.threadId) chat.threadId = e.threadId;
      if (e.accountId) chat.accountId = e.accountId;
      chat.usage = e.usage;
      next.status = "done";
      chat.lastActiveAt = next.finishedAt = new Date().toISOString();
      chat.running = false;
      chat.runId = null;
      break;
    case "error":
      next.items.push(isCancelled(e) ? { type: "cancelled" } : { type: "error", message: e.message });
      next.status = "error";
      next.finishedAt = new Date().toISOString();
      chat.running = false;
      chat.runId = null;
      break;
  }
}

function applyWorkerEvent(worker: SubagentRun, e: AgentEvent): SubagentRun {
  // Whatever arrives after the end is late: a stopped worker stays stopped.
  if (worker.status !== "running") return worker;
  switch (e.kind) {
    case "thinking":
    case "command_start":
    case "command_end":
    case "message_delta":
    case "message_done":
    case "questions_asked":
      return { ...worker, items: applyItems(worker.items, e) };
    case "artifact_committed":
      return { ...worker, items: applyItems(worker.items, e), committedArtifactIds: [...worker.committedArtifactIds, e.artifact.id] };
    case "finished":
      return { ...worker, items: applyItems(worker.items, e), status: "done", finishedAt: new Date().toISOString() };
    case "error": {
      const cancelled = e.errorKind === "cancelled";
      return {
        ...worker, items: applyItems(worker.items, e), status: cancelled ? "cancelled" : "error",
        finishedAt: new Date().toISOString(), error: cancelled ? undefined : e.message,
      };
    }
    default:
      return worker;
  }
}

/** Subagents worth listing next to a conversation: those of its latest reply, and any still running. */
export function chatSubagents(chat: Pick<Chat, "turns">): SubagentRun[] {
  const replies = chat.turns.filter((t) => t.role === "assistant");
  return replies.flatMap((t, i) => (t.subagents ?? []).filter((w) => i === replies.length - 1 || w.status === "running"));
}

export const agentTitle = (id: string) => id === "agent-1" ? "에이전트" : "에이전트 " + id.slice(6);
/** What a conversation is about: its own title, else its first prompt, else the default title. */
export function chatTitle(chat: Pick<Chat, "id" | "title" | "turns">): string {
  if (chat.title !== agentTitle(chat.id)) return chat.title;
  const first = chat.turns.find((t) => t.role === "user" && t.text.trim());
  return first?.role === "user" ? first.text.trim().replace(/\s+/g, " ").slice(0, 80) : chat.title;
}
/** How a reference reads in chat history. */
export const refLabel = (ref: TurnRef) => ref.filePath ? "붙여넣은 이미지" : ref.alias ?? (ref.kind === "note" ? "메모" : `@${ref.index}`);
/** Most recently active first. Later sessions win ties. */
export const byRecency = (sessions: Chat[]) =>
  [...sessions].reverse().sort((a, b) => (b.lastActiveAt ?? "").localeCompare(a.lastActiveAt ?? ""));
export const isAgentId = (id: unknown): id is string =>
  typeof id === "string" && /^agent-[1-9]\d*$/.test(id) && Number(id.slice(6)) < Number.MAX_SAFE_INTEGER;

const nid = () => crypto.randomUUID();

const MAX_TITLE = 80;
const HANDOFF_TURNS = 6;
const MAX_HANDOFF = 3200;
const FORK_SUFFIX = " (분기)";
const snippet = (text: string, max: number) => {
  const chars = [...text.replace(/\s+/g, " ").trim()];
  return chars.length > max ? chars.slice(0, max - 1).join("").trimEnd() + "…" : chars.join("");
};
/** What each reference of a message stands for, in a form an agent can look up. */
const describeRefs = (refs: TurnRef[]) => refs.map((ref) => ref.filePath
  ? 'pasted=' + ref.filePath
  : (ref.alias ?? (ref.artifactId ? '@' + ref.index : 'note')) + '=' + (ref.artifactId ?? ref.noteId)).join(', ');
/** What a new thread needs to know about the conversation so far. The newest turns win when space runs out. */
function buildHandoff(turns: Turn[]): string | undefined {
  const blocks: string[] = [];
  let size = 0;
  let logs = 0;
  for (const turn of turns.slice(-HANDOFF_TURNS).reverse()) {
    if (turn.role === "compact") continue;
    const lines: string[] = [];
    if (turn.role === "user") {
      if (turn.refs.length) lines.push('[refs: ' + snippet(describeRefs(turn.refs), 320) + ']');
      if (turn.text.trim()) lines.push(`User: ${snippet(turn.text, 320)}`);
    } else {
      if (turn.runId && logs < 2) {
        lines.push('RunLog: runs/' + turn.runId + '.json');
        logs++;
      }
      for (const it of turn.items) if (it.type === "steered") {
        if (it.refs.length) lines.push('[refs: ' + snippet(describeRefs(it.refs), 320) + ']');
        lines.push(`User (mid-run): ${snippet(it.text, 320)}`);
      }
      if (turn.items.some((it) => it.type === "cancelled")) lines.push('Stopped by the user before finishing.');
      const error = turn.items.filter(it => it.type === "error").at(-1);
      if (error) lines.push('Error: ' + snippet(error.message, 320));
      const reply = turn.items.filter((it) => it.type === "text" && it.text.trim()).at(-1);
      if (reply?.type === "text") lines.push(`Assistant: ${snippet(reply.text, 480)}`);
      for (const it of turn.items) if (it.type === "questions")
        lines.push(`Asked the user: ${snippet(it.questions.map((q, i) => `${i + 1}. ${q.question}`).join(" "), 320)}`);
      for (const it of turn.items.filter((it) => it.type === "artifact").slice(-4)) {
        const { id, label, filename } = it.artifact;
        lines.push(`Artifact: id=${id}${label ? ` label="${snippet(label, 60)}"` : ""} file=${snippet(filename, 80)}`);
      }
    }
    if (!lines.length) continue;
    const block = lines.join("\n");
    if (size + block.length + 1 > MAX_HANDOFF) break;
    size += block.length + 1;
    blocks.unshift(block);
  }
  return blocks.length ? blocks.join("\n") : undefined;
}

const DEFAULT_WORKER_TITLE = "서브에이전트";
const INTERRUPTED = "앱 종료로 중단되었습니다";
const MISSED_END = "연결이 끊긴 동안 실행이 종료되었습니다";
/** Max stored command output per item, so huge logs never bloat sessions.json. */
const MAX_COMMAND_OUTPUT = 4096;

function capOutput(output: string | undefined, max = MAX_COMMAND_OUTPUT): string | undefined {
  if (output === undefined || output.length <= max) return output;
  return output.slice(0, max) + `\n… (${output.length - max} chars truncated)`;
}

function sanitizeItem(raw: unknown): AssistantItem | null {
  if (!raw || typeof raw !== "object") return null;
  const it = raw as Record<string, unknown>;
  switch (it.type) {
    case "text":
      return typeof it.text === "string" ? { type: "text", text: it.text, streaming: false } : null;
    case "plan":
      return typeof it.text === "string" ? { type: "plan", text: it.text } : null;
    case "thinking":
      return typeof it.text === "string" ? { type: "thinking", text: it.text } : null;
    case "command":
      return typeof it.id === "string" && typeof it.command === "string"
        ? {
            type: "command",
            id: it.id,
            command: it.command,
            running: false,
            exitCode: typeof it.exitCode === "number" ? it.exitCode : undefined,
            output: typeof it.output === "string" ? capOutput(it.output) : undefined,
          }
        : null;
    case "artifact":
      return it.artifact && typeof it.artifact === "object"
        ? { type: "artifact", artifact: it.artifact as CanvasArtifact }
        : null;
    case "error":
      if (typeof it.message !== "string") return null;
      return isCancelled({ message: it.message }) ? { type: "cancelled" } : { type: "error", message: it.message };
    case "cancelled":
      return { type: "cancelled" };
    case "questions":
      return sanitizeQuestionsItem(it);
    case "steered":
      return typeof it.text === "string" ? { type: "steered", text: it.text, refs: Array.isArray(it.refs) ? (it.refs as TurnRef[]) : [] } : null;
    default:
      return null;
  }
}

function sanitizeSubagent(raw: unknown, active: ReadonlySet<string>): SubagentRun | null {
  if (!raw || typeof raw !== "object") return null;
  const w = raw as Record<string, unknown>;
  const text = (v: unknown) => (typeof v === "string" && v ? v : undefined);
  const runId = text(w.runId);
  const parentRunId = text(w.parentRunId);
  if (!runId || !parentRunId) return null;
  const running = w.status === "running" && active.has(runId);
  const interrupted = w.status === "running" && !running;
  return {
    runId,
    parentRunId,
    title: text(w.title) ?? DEFAULT_WORKER_TITLE,
    role: text(w.role),
    provider: isAgentProvider(w.provider) ? w.provider : "codex",
    model: text(w.model),
    profileId: text(w.profileId),
    status: running ? "running" : w.status === "done" || w.status === "cancelled" ? w.status : "error",
    items: Array.isArray(w.items) ? w.items.map(sanitizeItem).filter((x): x is AssistantItem => x !== null) : [],
    committedArtifactIds: Array.isArray(w.committedArtifactIds) ? w.committedArtifactIds.filter((x): x is string => typeof x === "string") : [],
    startedAt: text(w.startedAt) ?? "",
    finishedAt: text(w.finishedAt),
    error: interrupted ? INTERRUPTED : text(w.error),
  };
}

const isoTime = (v: unknown) => (typeof v === "string" && Number.isFinite(Date.parse(v)) ? v : undefined);

/** Fills in the times a run was saved without, from its log. Returns the same object when there is nothing to add. */
function withLogTimes<T extends { status: string; startedAt?: string; finishedAt?: string }>(run: T, log?: RunLogEntry): T {
  const startedAt = isoTime(run.startedAt) ?? isoTime(log?.startedAt) ?? run.startedAt;
  const finishedAt = isoTime(run.finishedAt) ?? (run.status === "running" ? undefined : isoTime(log?.finishedAt)) ?? run.finishedAt;
  return startedAt === run.startedAt && finishedAt === run.finishedAt ? run : { ...run, startedAt, finishedAt };
}
function timedTurn(turn: Assistant, byRun: Map<string, RunLogEntry>): Assistant {
  const timed = turn.runId ? withLogTimes(turn, byRun.get(turn.runId)) : turn;
  const subagents = turn.subagents?.map((w) => withLogTimes(w, byRun.get(w.runId)));
  return subagents?.some((w, i) => w !== turn.subagents![i]) ? { ...timed, subagents } : timed;
}

function sanitizeTurn(raw: unknown, active: ReadonlySet<string>): Turn | null {
  if (!raw || typeof raw !== "object") return null;
  const t = raw as Record<string, unknown>;
  const id = typeof t.id === "string" && t.id ? t.id : nid();
  if (t.role === "compact" && typeof t.text === "string" && typeof t.at === "number" && typeof t.threadId === "string") {
    return { id, role: "compact", text: t.text, at: t.at, threadId: t.threadId, usage: t.usage as RunLogUsage | undefined };
  }
  if (t.role === "user" && typeof t.text === "string") {
    const refs = Array.isArray(t.refs) ? (t.refs as TurnRef[]) : [];
    return { id, role: "user", text: t.text, refs };
  }
  if (t.role === "assistant" && Array.isArray(t.items)) {
    const items = t.items.map(sanitizeItem).filter((x): x is AssistantItem => x !== null);
    let status: "running" | "done" | "error" = t.status === "error" ? "error" : t.status === "running" ? "running" : "done";
    const startedAt = isoTime(t.startedAt);
    let finishedAt = isoTime(t.finishedAt);
    if (status === "running" && !(typeof t.runId === "string" && active.has(t.runId))) {
      status = "error";
      finishedAt ??= new Date().toISOString();
      if (items.at(-1)?.type !== "error") items.push({ type: "error", message: INTERRUPTED });
    }
    const subagents = Array.isArray(t.subagents) ? t.subagents.map(w => sanitizeSubagent(w, active)).filter((x): x is SubagentRun => x !== null) : [];
    return {
      id, role: "assistant", plan: sanitizePlan(t.plan), runId: typeof t.runId === "string" ? t.runId : null, items, status,
      ...(subagents.length > 0 && { subagents }),
      ...(startedAt && { startedAt, finishedAt }),
    };
  }
  return null;
}

export function sanitizeLoaded(raw: unknown, active: ReadonlySet<string>): State | null {
  if (!raw || typeof raw !== "object") return null;
  const obj = raw as Record<string, unknown>;
  if (!Array.isArray(obj.sessions)) return null;
  const seen = new Set<string>();
  const sessions: Chat[] = [];
  for (const entry of obj.sessions) {
    if (!entry || typeof entry !== "object") continue;
    const s = entry as Record<string, unknown>;
    if (!isAgentId(s.id) || seen.has(s.id)) continue;
    seen.add(s.id);
    const provider: AgentProvider = isAgentProvider(s.provider) ? s.provider : "codex";
    const acpProviderId = provider === "acp" && typeof s.acpProviderId === "string" && s.acpProviderId ? s.acpProviderId : undefined;
    const title = typeof s.title === "string" && s.title ? s.title : agentTitle(s.id);
    const threadId = typeof s.threadId === "string" && s.threadId ? s.threadId : undefined;
    const turns = Array.isArray(s.turns) ? s.turns.map(t => sanitizeTurn(t, active)).filter((x): x is Turn => x !== null) : [];
    const lastActiveAt = typeof s.lastActiveAt === "string" ? s.lastActiveAt : undefined;
    const titleCustomized = s.titleCustomized === true || undefined;
    const accountId = typeof s.accountId === "string" && s.accountId ? s.accountId : undefined;
    const fastMode = typeof s.fastMode === "boolean" ? s.fastMode : undefined;
    const profileId = typeof s.profileId === "string" && s.profileId ? s.profileId : undefined;
    const last = turns.at(-1);
    const plan = last?.role === "assistant" ? last.plan : undefined;
    const runId = last?.role === "assistant" && last.status === "running" ? last.runId : null;
    sessions.push({ id: s.id, slotOptions: s.slotOptions as Chat["slotOptions"], plan, provider, acpProviderId, accountId, profileId, fastMode, blindMode: s.blindMode === true, creatorMode: s.creatorMode === true, title, titleCustomized, threadId, turns, lastActiveAt, runId, running: !!runId });
  }
  if (!sessions.length) return null;
  const activeSessionId =
    typeof obj.activeSessionId === "string" && sessions.some((s) => s.id === obj.activeSessionId)
      ? obj.activeSessionId
      : sessions[0].id;
  return { sessions, activeSessionId, hydration: "ready" };
}

/** Saved turns win; live turns the saved copy does not know about are kept, in order. */
function mergeTurns(saved: Turn[], live: Turn[]): Turn[] {
  const ids = new Set(saved.map((t) => t.id));
  return [...saved, ...live.filter((t) => !ids.has(t.id))];
}

/** `api` is the host of the Space. Saves and queued messages can run after the app has moved on to another host. */
function createSpaceSessions(api: SietchApi, key: string, dir: string, detached: boolean) {
  let count = 1;
  const create = (id: string, provider: AgentProvider = "codex", acpProviderId?: string): Chat => ({
    provider, acpProviderId,
    id, title: agentTitle(id), turns: [], runId: null, running: false,
  });
  const first = create("agent-1");
  let state: State = { sessions: [first], activeSessionId: first.id, hydration: !dir || detached ? "ready" : "loading" };
  let bus: BroadcastChannel | undefined;
  const listeners = new Set<() => void>();
  const early = new Map<string, AgentEvent[]>();
  let pending = 0;
  let hydrating = false;
  const duringHydration: AgentEvent[] = [];
  let dirty = false;
  const ready = () => state.hydration === "ready";
  let saveTimer: number | undefined;
  const find = (id: string) => state.sessions.find((s) => s.id === id);
  /** Messages handed to a run. The event and the answer both report one, in either order: `shown` keeps it single. */
  const steering: { runId: string; sent: string; text: string; refs: TurnRef[]; shown: boolean }[] = [];
  /** By session: the queued message that goes out as soon as the current run has stopped. */
  const urgent = new Map<string, { queueId: string; stopped: boolean }>();
  let defaultProfile: AgentProfile | undefined;
  /** Sessions born here whose provider, account and profile nobody has chosen yet. They follow the default profile. */
  const untouched = new Set([first.id]);

  function withProfile(chat: Chat, profile: ProfileChoice): Chat {
    // A profile without an ACP provider of its own keeps the one in use.
    const acpProviderId = profile.provider === "acp" ? profile.acpProviderId ?? chat.acpProviderId : undefined;
    const sameProvider = chat.provider === profile.provider && chat.acpProviderId === acpProviderId;
    // An automatic profile has no opinion on the account, so the conversation stays on its own.
    const accountId = profile.accountId || (sameProvider ? chat.accountId : undefined);
    const sameThread = sameProvider && accountId === chat.accountId;
    return {
      ...chat, provider: profile.provider, acpProviderId, profileId: profile.id, fastMode: undefined, accountId,
      threadId: sameThread ? chat.threadId : undefined, usage: sameThread ? chat.usage : undefined,
    };
  }
  function followDefault() {
    if (detached || !ready() || !defaultProfile) return;
    const profile = defaultProfile;
    const sessions = state.sessions.map((s) =>
      untouched.has(s.id) && !s.turns.length && !s.running && (s.profileId !== profile.id || s.provider !== profile.provider || (!!profile.acpProviderId && s.acpProviderId !== profile.acpProviderId) || (s.accountId ?? "") !== (profile.accountId ?? ""))
        ? withProfile({ ...s, accountId: undefined }, profile) : s);
    if (sessions.some((s, i) => s !== state.sessions[i])) publish({ ...state, sessions }, "debounce");
  }

  function snapshotPayload() {
    return {
      activeSessionId: state.activeSessionId,
      sessions: state.sessions.map(({ id, provider, acpProviderId, accountId, profileId, fastMode, blindMode, creatorMode, title, titleCustomized, threadId, turns, lastActiveAt, slotOptions }) => ({
        slotOptions,
        id,
        provider,
        acpProviderId,
        accountId,
        profileId,
        fastMode,
        blindMode,
        creatorMode,
        title,
        titleCustomized,
        threadId,
        turns,
        lastActiveAt,
      })),
    };
  }

  function flushSave() {
    if (saveTimer !== undefined) {
      window.clearTimeout(saveTimer);
      saveTimer = undefined;
    }
    if (detached || !dir || !ready()) return;
    save();
  }

  /** Payload with every command output stripped, used as a last-resort retry. */
  function trimmedPayload() {
    const payload = snapshotPayload();
    const trim = (items: AssistantItem[]) => items.map((it) => (it.type === "command" ? { ...it, output: capOutput(it.output, 256) } : it));
    return {
      ...payload,
      sessions: payload.sessions.map((s) => ({
        ...s,
        turns: s.turns.map((t) =>
          t.role === "assistant"
            ? { ...t, items: trim(t.items), subagents: t.subagents?.map((w) => ({ ...w, items: trim(w.items) })) }
            : t,
        ),
      })),
    };
  }

  function save() {
    // Never write before sessions.json was read successfully: that would clobber saved chats.
    if (!ready()) return;
    const target = dir;
    void api.saveSessions(target, snapshotPayload()).catch((err) => {
      const msg = errorText(err);
      console.warn(`[sietch] failed to save agent sessions for ${target}: ${msg}`);
      if (!/too large|size|limit|exceed|payload/i.test(msg)) return;
      void api.saveSessions(target, trimmedPayload()).catch((retryErr) =>
        console.warn(`[sietch] retry with trimmed command output also failed: ${errorText(retryErr)}`),
      );
    });
  }

  function scheduleSave(immediate = false) {
    if (detached || !dir || !ready()) return;
    if (immediate) {
      flushSave();
      return;
    }
    if (saveTimer !== undefined) return;
    saveTimer = window.setTimeout(() => {
      saveTimer = undefined;
      save();
    }, 350);
  }

  function publish(next: State, saveMode: "none" | "debounce" | "immediate" = "none") {
    state = next;
    listeners.forEach((fn) => fn());
    if (!detached) {
      bus?.postMessage({ kind: "snapshot", state });
      if (saveMode === "immediate") scheduleSave(true);
      else if (saveMode === "debounce") scheduleSave(false);
    }
  }
  function update(chat: Chat, saveMode: "none" | "debounce" | "immediate" = "none") {
    publish({ ...state, sessions: state.sessions.map((s) => (s.id === chat.id ? chat : s)) }, saveMode);
  }
  /** Changes the subagents of the first reply that matches. Returns false when there is none. */
  function patchWorkers(match: (turn: Assistant) => boolean, change: (workers: SubagentRun[], chat: Chat) => SubagentRun[], immediate = false) {
    for (const chat of state.sessions) {
      const turn = chat.turns.find((t): t is Assistant => t.role === "assistant" && match(t));
      if (!turn) continue;
      const before = turn.subagents ?? [];
      const subagents = change(before, chat);
      if (subagents.length !== before.length || subagents.some((w, i) => w !== before[i])) {
        dirty = true;
        update({ ...chat, turns: chat.turns.map((t) => (t === turn ? { ...turn, subagents } : t)) }, immediate ? "immediate" : "debounce");
      }
      return true;
    }
    return false;
  }
  /** Takes the events of subagents. False means the event belongs to nobody known here. */
  function handleWorkerEvent(e: AgentEvent): boolean {
    if (e.kind === "started" && e.parentRunId) {
      const { runId, parentRunId, title, role, provider, model, profileId } = e;
      return patchWorkers((t) => t.runId === parentRunId, (workers, chat) =>
        workers.some((w) => w.runId === runId) ? workers : [...workers, {
          runId, parentRunId, title: title || DEFAULT_WORKER_TITLE, role, provider: provider ?? chat.provider, model, profileId,
          status: "running", items: [], committedArtifactIds: [], startedAt: new Date().toISOString(),
        }], true);
    }
    const immediate = e.kind === "finished" || e.kind === "error" || e.kind === "artifact_committed";
    return patchWorkers(
      (t) => !!t.subagents?.some((w) => w.runId === e.runId),
      (workers) => workers.map((w) => (w.runId === e.runId ? applyWorkerEvent(w, e) : w)),
      immediate,
    );
  }
  function handleEvent(e: AgentEvent) {
    if (detached) return;
    if (hydrating) {
      duringHydration.push(e);
      return;
    }
    if (e.kind === "user_steered") {
      const own = steering.filter((s) => s.runId === e.runId);
      const entry = own.find((s) => s.sent.trim() === e.text.trim()) ?? own.find((s) => !s.shown);
      if (entry) {
        steering.splice(steering.indexOf(entry), 1);
        if (!entry.shown) showSteered(entry);
        entry.shown = true;
        return;
      }
    }
    const owner = state.sessions.find((s) => s.runId === e.runId);
    if (owner) {
      const chat = { ...owner };
      applyEvent(chat, e);
      dirty = true;
      const immediate = e.kind === "finished" || e.kind === "error" || e.kind === "thread" || e.kind === "artifact_committed";
      update(chat, immediate ? "immediate" : "debounce");
      if (e.kind === "finished" || e.kind === "error") settle(chat);
    } else if (!handleWorkerEvent(e) && pending) {
      // The IPC event can beat runAgent's response. Never guess which send owns it.
      const queue = early.get(e.runId) ?? [];
      queue.push(e);
      early.set(e.runId, queue);
    }
  }

  let guard: ContextGuardConfig | undefined;
  let connected = false;
  const timers = new Map<string, number>();
  const retryAfter = new Map<string, number>();
  function cancelSettle(id: string) {
    window.clearTimeout(timers.get(id));
    timers.delete(id);
  }

  async function compact(id: string, trigger: "idle" | "hard-cap" | "manual") {
    const chat = find(id);
    if (!connected || !ready() || !chat?.threadId || chat.running || chat.compacting || chat.queued?.length) return;
    const { threadId } = chat;
    let text = "수동 컴팩션 완료";
    if (trigger !== "manual") {
      const now = Date.now();
      if (!guard?.enabled || now < (retryAfter.get(id) ?? 0)) return;
      const activityAt = Date.parse(chat.lastActiveAt ?? "");
      const previous = [...chat.turns].reverse().find((t) => t.role === "compact" && t.threadId === threadId);
      const decision = decideCompaction({ ...chat, queued: false, activityAt }, now, guard, trigger,
        previous?.role === "compact" ? { activityAt: previous.at, compactedAt: previous.at, activitySinceCompaction: activityAt > previous.at } : undefined);
      if (!decision.compact) return;
      const reason = trigger === "idle" ? `유휴 ${decision.idleMinutes}분` : "상한 도달";
      text = `자동 컴팩션 · ${reason} (${compactTokens(decision.tokens)} 토큰)`;
    }
    cancelSettle(id);
    update({ ...chat, compacting: true });
    try {
      const { model, reasoningEffort, accessMode, fastMode } = chat.slotOptions ?? {};
      const result = await api.compactAgentThread(dir, threadId, {
        provider: chat.provider, acpProviderId: chat.acpProviderId, accountId: chat.accountId, blindMode: chat.blindMode, creatorMode: !!chat.creatorMode,
        model, reasoningEffort, accessMode, fastMode: fastMode ?? chat.fastMode,
      });
      if (!result.compacted) throw new Error("Compaction unconfirmed");
      const current = find(id);
      if (current?.threadId !== threadId) return;
      const usage = result.usage ?? undefined;
      const notice: Turn = { role: "compact", id: nid(), text, at: Date.now(), threadId, usage };
      dirty = true;
      update({ ...current, usage, turns: [...current.turns, notice] }, "immediate");
    } catch (err) {
      retryAfter.set(id, Date.now() + (guard?.cooldownMinutes ?? 10) * 60_000);
      console.warn("[sietch] compaction failed", errorText(err));
    } finally {
      const current = find(id);
      if (current) {
        update({ ...current, compacting: false });
        if (current.queued?.length) void dispatch({ kind: "sendQueued", id });
      }
    }
  }

  /** After a run: name the conversation if it went well, then send the message the user could not wait with, or the next in line. */
  function settle(chat: Chat) {
    for (let i = steering.length - 1; i >= 0; i--) if (steering[i].shown && !state.sessions.some((s) => s.runId === steering[i].runId)) steering.splice(i, 1);
    const last = chat.turns.at(-1);
    const done = last?.role === "assistant" && last.status === "done";
    if (done && connected && guard?.enabled) {
      cancelSettle(chat.id);
      timers.set(chat.id, window.setTimeout(() => {
        timers.delete(chat.id);
        void compact(chat.id, "hard-cap");
      }, TURN_SETTLE_MS));
    }
    if (done) void autoTitle(chat);
    if (urgent.has(chat.id)) sendUrgent(chat.id);
    else if (done) void dispatch({ kind: "sendQueued", id: chat.id });
  }

  /** Goes on once the old run is over and its process was told to stop, whichever comes last. */
  function sendUrgent(id: string) {
    const next = urgent.get(id);
    if (!next?.stopped || find(id)?.running) return;
    urgent.delete(id);
    if (find(id)?.queued?.some((q) => q.id === next.queueId)) void dispatch({ kind: "sendQueued", id, queueId: next.queueId });
  }
  async function interrupt(id: string, runId: string) {
    const entry = urgent.get(id);
    const stopped = await stopRun(id, runId);
    if (!entry || urgent.get(id) !== entry) return;
    if (stopped) entry.stopped = true;
    // The run goes on. Its message keeps waiting in line.
    else if (find(id)?.runId === runId) return void urgent.delete(id);
    else entry.stopped = true;
    sendUrgent(id);
  }

  /** Ends a run and its subagents. Returns false, and says why in the chat, when that failed. */
  async function stopRun(id: string, runId: string): Promise<boolean> {
    try {
      await api.cancelAgent(runId);
      window.setTimeout(() => {
        if (find(id)?.runId === runId) handleEvent({ kind: "error", runId, message: "중단했습니다", errorKind: "cancelled" });
        // Stopping the lead stops its subagents. Whatever did not say so by now is closed here.
        patchWorkers((t) => t.runId === runId, (workers) =>
          workers.map((w) => applyWorkerEvent(w, { kind: "error", runId: w.runId, message: "중단했습니다", errorKind: "cancelled" })), true);
      }, 4000);
      return true;
    } catch (err) {
      const chat = find(id);
      const last = chat?.turns.at(-1);
      if (chat?.runId === runId && last?.role === "assistant")
        update({
          ...chat,
          turns: [...chat.turns.slice(0, -1), { ...last, items: [...last.items, { type: "error", message: errorText(err) }] }],
        });
      return false;
    }
  }

  /** Puts a steered message where the run was when it arrived, even if the run has just ended. */
  function showSteered({ runId, text, refs }: { runId: string; text: string; refs: TurnRef[] }) {
    for (const chat of state.sessions) {
      const turn = chat.turns.find((t): t is Assistant => t.role === "assistant" && t.runId === runId);
      if (!turn) continue;
      const items = applyItems(turn.items, { kind: "user_steered", runId, text });
      items[items.length - 1] = { type: "steered", text, refs };
      dirty = true;
      return update({ ...chat, lastActiveAt: new Date().toISOString(), turns: chat.turns.map((t) => (t === turn ? { ...turn, items } : t)) }, "immediate");
    }
  }
  /** Hands a message to the working run, or leaves it in line when the run cannot take it. */
  async function steer(id: string, runId: string, message: Omit<QueuedMessage, "id">) {
    const { prompt, refs, options } = message;
    // A steered message carries text and images only, so canvas references are spelled out.
    const canvas = refs.filter((r) => !r.filePath);
    const body = canvas.length ? `${prompt}\n\n[refs: ${describeRefs(canvas)}]` : prompt;
    const sent = applyComposerPrefixes(body, options.promptPrefixes);
    const entry = { runId, sent, text: prompt, refs, shown: false };
    steering.push(entry);
    let delivered = false;
    try {
      ({ delivered } = await api.steerAgent(runId, sent, options.extraImages));
    } catch (err) {
      console.warn(`[sietch] could not steer ${runId}: ${errorText(err)}`);
    }
    if (delivered || entry.shown) {
      if (!entry.shown) showSteered(entry);
      entry.shown = true;
      return;
    }
    steering.splice(steering.indexOf(entry), 1);
    const chat = find(id);
    if (!chat) return;
    update({ ...chat, queued: [...(chat.queued ?? []), { id: nid(), ...message }] });
    // The run may have ended meanwhile. Then nothing else would send this.
    const last = chat.turns.at(-1);
    if (!chat.running && last?.role === "assistant" && last.status === "done") void dispatch({ kind: "sendQueued", id });
  }

  /** Names a conversation after its first finished reply. Best effort: a failure keeps the default title. */
  async function autoTitle(chat: Chat) {
    const reply = chat.turns.at(-1);
    const done = chat.turns.filter((t) => t.role === "assistant" && t.status === "done");
    if (chat.titleCustomized || reply?.role !== "assistant" || done.length !== 1 || done[0] !== reply) return;
    const prompt = chat.turns.filter((t) => t.role === "user").at(-1)?.text.trim();
    if (!prompt) return;
    const text = reply.items.filter((it) => it.type === "text" && it.text.trim()).at(-1);
    try {
      if ((await api.getBoard(dir)).localOnly) return;
      const title = await api.generateSessionTitle(dir, chat.provider, prompt, text?.type === "text" ? snippet(text.text, 600) : undefined);
      // Meanwhile the user may have renamed the conversation, or deleted it and reused its id.
      const now = find(chat.id);
      if (now && !now.titleCustomized && now.turns.some((t) => t.id === reply.id))
        void dispatch({ kind: "rename", id: chat.id, title, customized: false });
    } catch {
      /* The first prompt keeps standing in for a title. */
    }
  }

  /**
   * Restores each thread's context usage and last activity from its latest run, and the times of replies saved
   * before they were timed. Nothing is saved, and live values win.
   */
  async function hydrateUsage() {
    try {
      const allLogs = await api.listRunLogs(dir);
      const byRun = new Map(allLogs.map((l) => [l.runId, l]));
      const logs = allLogs.filter((l) => l.threadId).sort((a, b) => b.startedAt.localeCompare(a.startedAt));
      const sessions = state.sessions.map((chat) => {
        const turns = chat.turns.map((t) => (t.role === "assistant" ? timedTurn(t, byRun) : t));
        const s = turns.some((t, i) => t !== chat.turns[i]) ? { ...chat, turns } : chat;
        if (!s.threadId || (s.usage && s.lastActiveAt)) return s;
        const own = logs.filter((l) => l.threadId === s.threadId && l.provider === s.provider);
        const last = turns.at(-1);
        const usage = last?.role === "compact" && last.threadId === s.threadId ? last.usage : s.usage ?? own[0]?.usage;
        const lastActiveAt = s.lastActiveAt ?? own[0]?.finishedAt ?? own[0]?.startedAt;
        const latest = own[0];
        const slotOptions = s.slotOptions ?? (latest && {
          acpProviderId: latest.acpProviderId, model: latest.model, reasoningEffort: latest.reasoningEffort, accessMode: latest.accessMode, fastMode: s.fastMode,
        });
        return usage === s.usage && lastActiveAt === s.lastActiveAt && slotOptions === s.slotOptions
          ? s : { ...s, usage, lastActiveAt, slotOptions };
      });
      if (sessions.some((s, i) => s !== state.sessions[i])) publish({ ...state, sessions });
    } catch (err) {
      console.warn(`[sietch] failed to read context usage for ${dir}: ${errorText(err)}`);
    }
  }

  async function hydrate() {
    if (detached || !dir || state.hydration !== "loading" || hydrating) return;
    hydrating = true;
    try {
      const raw = await api.getSessions(dir);
      const active = new Set(raw ? await api.listActiveRuns(dir) : []);
      // A terminal event can race the snapshot. Replay it after restoring its owner.
      for (const event of duringHydration) {
        if (event.kind === "finished" || event.kind === "error") active.add(event.runId);
      }
      const openedAt = new Date().toISOString();
      const loaded = sanitizeLoaded(raw, active);
      // A missing file (`null`) is a fresh Space: ready, and new sessions may save.
      if (!loaded) return publish({ ...state, hydration: "ready" });
      for (const chat of loaded.sessions) count = Math.max(count, Number(chat.id.slice(6)));
      for (const chat of loaded.sessions) untouched.delete(chat.id);
      // A run the last exit cut off was closed just now. Saving that keeps its end from moving at every start.
      const repaired = loaded.sessions.some((s) => s.turns.some((t) => t.role === "assistant" && !!t.finishedAt && t.finishedAt >= openedAt));
      if (!dirty) return publish(loaded, repaired ? "immediate" : "none");
      // Merge persisted sessions with anything live, by turn id, so saved turns are never dropped.
      const byId = new Map(state.sessions.map((s) => [s.id, s]));
      const merged: Chat[] = [];
      for (const saved of loaded.sessions) {
        const live = byId.get(saved.id);
        const { title, titleCustomized } = live?.titleCustomized ? live : saved;
        merged.push(live ? { ...live, title, titleCustomized, blindMode: live.blindMode ?? saved.blindMode, creatorMode: live.creatorMode ?? saved.creatorMode,
          threadId: live.threadId ?? (live.blindMode === undefined && live.creatorMode === undefined ? saved.threadId : undefined),
          accountId: live.threadId ? live.accountId : saved.accountId, profileId: live.profileId ?? saved.profileId, fastMode: live.fastMode ?? saved.fastMode, turns: mergeTurns(saved.turns, live.turns) } : saved);
        byId.delete(saved.id);
      }
      for (const rest of byId.values()) merged.push(rest);
      const activeSessionId = merged.some((s) => s.id === loaded.activeSessionId) ? loaded.activeSessionId : merged[0].id;
      publish({ sessions: merged, activeSessionId, hydration: "ready" }, "immediate");
    } catch (err) {
      console.warn(`[sietch] failed to read agent sessions for ${dir}; saving disabled: ${errorText(err)}`);
      publish({ ...state, hydration: "error" });
    } finally {
      hydrating = false;
      duringHydration.splice(0).forEach(handleEvent);
      if (ready()) {
        followDefault();
        void hydrateUsage();
      }
    }
  }
  /** Closes runs that ended while nobody listened: the app was on another host, or the connection was down. */
  async function resync() {
    if (detached || !dir || !ready()) return;
    const running = state.sessions.flatMap((s) => (s.runId ? [{ id: s.id, runId: s.runId }] : []));
    if (!running.length) return;
    try {
      const active = new Set(await api.listActiveRuns(dir));
      for (const { id, runId } of running) {
        if (active.has(runId)) continue;
        const log = await api.getRunLog(dir, runId).catch(() => null);
        // Its own end may have arrived meanwhile.
        const chat = find(id);
        const last = chat?.turns.at(-1);
        if (chat?.runId !== runId || last?.role !== "assistant") continue;
        const replied = last.items.some((it) => it.type === "text" && !it.streaming && it.text === log?.responseText);
        if (log?.responseText && !replied) handleEvent({ kind: "message_done", runId, text: log.responseText });
        const end: AgentEvent = log?.status === "done"
          ? { kind: "finished", runId, threadId: log.threadId, accountId: log.accountId, usage: log.usage }
          : { kind: "error", runId, message: log?.status === "cancelled" ? "중단했습니다" : MISSED_END, errorKind: log?.status === "cancelled" ? "cancelled" : undefined };
        // A lead ends after its subagents.
        patchWorkers((t) => t.runId === runId, (workers) => workers.map((w) => applyWorkerEvent(w, { ...end, runId: w.runId })));
        handleEvent(end);
      }
    } catch (err) {
      console.warn(`[sietch] failed to resync runs of ${dir}: ${errorText(err)}`);
    }
  }
  async function dispatch(action: Action) {
    if (detached) return bus?.postMessage(action);
    if (action.kind === "request") return publish(state);
    if (!isAgentId(action.id)) return;
    // Nothing may mutate (and later be saved over sessions.json) before it has been read.
    if (state.hydration === "loading" && action.kind !== "cancel") return;
    const current = find(action.id);
    if (action.kind === "create" || action.kind === "ensure") {
      if (current) return;
      count = Math.max(count, Number(action.id.slice(6)));
      const chat = create(action.id, action.provider, action.acpProviderId);
      if (action.kind === "create") chat.lastActiveAt = new Date().toISOString();
      dirty = true;
      untouched.add(chat.id);
      publish(
        { ...state, sessions: [...state.sessions, chat], activeSessionId: action.kind === "create" ? chat.id : state.activeSessionId },
        action.kind === "create" ? "immediate" : "debounce",
      );
      return followDefault();
    }
    if (!current) return;
    const { id, runId } = current;
    if (current.compacting && ["provider", "account", "profile", "blind", "creator", "fast", "sendQueued"].includes(action.kind)) return;
    switch (action.kind) {
      case "compact": return compact(id, "manual");
      case "rename": {
        const title = snippet(action.title, MAX_TITLE);
        if (!title) return;
        dirty = true;
        return update({ ...current, title, titleCustomized: action.customized ?? true }, "immediate");
      }
      case "provider":
        if (current.running || (current.provider === action.provider && current.acpProviderId === action.acpProviderId)) return;
        dirty = true;
        untouched.delete(id);
        return update(
          { ...current, provider: action.provider, acpProviderId: action.acpProviderId, accountId: undefined, profileId: undefined, fastMode: undefined, threadId: undefined, usage: undefined },
          "immediate",
        );
      case "account":
        if (current.running || current.accountId === action.accountId) return;
        dirty = true;
        untouched.delete(id);
        return update({ ...current, accountId: action.accountId, threadId: undefined, usage: undefined }, "immediate");
      case "profile":
        // Letting go of a profile leaves the thread alone, so that is fine at any time.
        if (current.running && action.profile) return;
        dirty = true;
        untouched.delete(id);
        return update(action.profile ? withProfile(current, action.profile) : { ...current, profileId: undefined, fastMode: undefined }, "immediate");
      case "blind":
        if (current.running || !!current.blindMode === action.blindMode) return;
        dirty = true;
        return update({ ...current, blindMode: action.blindMode, threadId: undefined, usage: undefined }, "immediate");
      case "creator":
        if (current.running || !!current.creatorMode === action.creatorMode) return;
        dirty = true;
        // The guide and the resident process belong to a thread, so the mode always starts a new one.
        return update({ ...current, creatorMode: action.creatorMode, threadId: undefined, usage: undefined }, "immediate");
      case "fast":
        if (current.running || current.fastMode === action.fastMode) return;
        dirty = true;
        return update({ ...current, fastMode: action.fastMode }, "immediate");
      case "unqueue":
        return update({ ...current, queued: current.queued?.filter((q) => q.id !== action.queueId) });
      case "sendQueued": {
        const next = action.queueId ? current.queued?.find((q) => q.id === action.queueId) : current.queued?.[0];
        if (!next || current.running) return;
        update({ ...current, queued: current.queued?.filter((q) => q !== next) });
        const { prompt, selection, refs } = next;
        // After an error the conversation may have moved to another provider, where the old model means nothing.
        const options = next.options.provider === current.provider && next.options.acpProviderId === current.acpProviderId ? next.options
          : { references: next.options.references, extraImages: next.options.extraImages, blindMode: next.options.blindMode, creatorMode: next.options.creatorMode, promptPrefixes: next.options.promptPrefixes };
        return dispatch({ kind: "send", id, prompt, selection, refs, options });
      }
      case "interrupt":
        if (!current.queued?.some((q) => q.id === action.queueId)) return;
        if (!current.running) return dispatch({ kind: "sendQueued", id, queueId: action.queueId });
        // A second click only changes which message goes next.
        if (urgent.has(id)) {
          urgent.get(id)!.queueId = action.queueId;
          return;
        }
        urgent.set(id, { queueId: action.queueId, stopped: false });
        // Without a run id yet, the run is stopped as soon as it has one.
        return runId ? interrupt(id, runId) : undefined;
      case "fork": {
        if (find(action.newId) || !isAgentId(action.newId)) return;
        const at = current.turns.findIndex((t) => t.id === action.turnId);
        if (at < 0) return;
        // A prompt brings its reply along.
        const end = current.turns[at].role === "user" && current.turns[at + 1]?.role === "assistant" ? at + 1 : at;
        const last = current.turns[end];
        if (last.role === "assistant" && last.status === "running") return;
        count = Math.max(count, Number(action.newId.slice(6)));
        const now = new Date().toISOString();
        const turns = current.turns.slice(0, end + 1).map((t): Turn => t.role === "assistant" && t.subagents?.some((w) => w.status === "running")
          // Events of a running subagent only reach the original.
          ? { ...t, subagents: t.subagents.map((w) => (w.status === "running" ? { ...w, status: "cancelled", finishedAt: now } : w)) } : t);
        const title = chatTitle(current).replace(/ \(분기\)$/, "");
        const { provider, acpProviderId, accountId, profileId, fastMode } = current;
        // No thread: the next message hands over the copied turns instead.
        const chat: Chat = {
          ...create(action.newId, provider, acpProviderId), plan: last?.role === "assistant" ? last.plan : undefined, accountId, profileId, fastMode, blindMode: current.blindMode, creatorMode: current.creatorMode, turns, lastActiveAt: now,
          title: snippet(title, MAX_TITLE - FORK_SUFFIX.length) + FORK_SUFFIX,
        };
        dirty = true;
        return publish({ ...state, sessions: [...state.sessions, chat], activeSessionId: chat.id }, "immediate");
      }
      case "select":
        return publish({ ...state, activeSessionId: id }, "debounce");
      case "remove": {
        const index = state.sessions.indexOf(current);
        const sessions = state.sessions.filter((s) => s.id !== id);
        untouched.delete(id);
        urgent.delete(id);
        if (!sessions.length) {
          sessions.push(create("agent-1"));
          untouched.add("agent-1");
        }
        dirty = true;
        publish(
          { ...state, sessions, activeSessionId: state.activeSessionId === id ? sessions[Math.max(0, index - 1)].id : state.activeSessionId },
          "immediate",
        );
        followDefault();
        if (runId) void api.cancelAgent(runId).catch(() => {});
        return;
      }
      case "cancel":
        // Stopping by hand means stopping: nothing in line may start right after.
        urgent.delete(id);
        if (current.queued?.length) update({ ...current, queued: undefined });
        if (runId) await stopRun(id, runId);
        return;
      case "answer": {
        const { questionId, answers, prompt, options } = action;
        // `send` would refuse this. The card must stay open then.
        if (options.provider && options.provider !== current.provider) return;
        // The newest card wins, as a provider may use the same id again in a later run.
        for (const turn of [...current.turns].reverse()) {
          const items = turn.role === "assistant" && markAnswered(turn.items, questionId, answers);
          if (!items) continue;
          dirty = true;
          update({ ...current, turns: current.turns.map((t) => (t === turn ? { ...turn, items } : t)) }, "immediate");
          return dispatch({ kind: "send", id, prompt, selection: { artifactIds: [], noteIds: [] }, refs: [], options });
        }
        return;
      }
      case "send":
      case "enqueue": {
        if (action.options.provider && action.options.provider !== current.provider) return;
        // A pop-out can be a moment behind, so whether to send or wait is decided here.
        cancelSettle(id);
        if (current.running || current.compacting) {
          const { prompt, selection, refs, options } = action;
          const message = { prompt, selection, refs, options };
          // A run keeps the modes it started with, so a message that turns one on waits for the next run.
          const turnsMode = (options.blindMode && !current.blindMode) || (options.creatorMode && !current.creatorMode);
          if (canSteer(current.provider) && runId && !urgent.has(id) && !turnsMode) return steer(id, runId, message);
          return update({ ...current, queued: [...(current.queued ?? []), { id: nid(), ...message }] });
        }
        const { prompt, selection, refs, options } = action;
        // Switched together with the message, so it can never reach the old thread.
        if (options.blindMode && !current.blindMode) {
          void dispatch({ kind: "blind", id, blindMode: true });
          return dispatch(action);
        }
        if (options.creatorMode && !current.creatorMode) {
          void dispatch({ kind: "creator", id, creatorMode: true });
          return dispatch(action);
        }
        const user = { id: nid(), role: "user" as const, text: prompt, refs };
        const lastActiveAt = new Date().toISOString();
        const reply: Assistant = { id: nid(), role: "assistant", items: [], status: "running", runId: null, startedAt: lastActiveAt };
        const turns = [...current.turns, user];
        pending++;
        dirty = true;
        untouched.delete(id);
        const { model, reasoningEffort, accessMode, fastMode } = options;
        // From here on the thread belongs to this CLI, whatever the settings change to.
        const acpProviderId = current.provider === "acp" ? current.acpProviderId ?? options.acpProviderId : undefined;
        update({ ...current, acpProviderId, slotOptions: { acpProviderId, model, reasoningEffort, accessMode, fastMode }, plan: undefined, lastActiveAt, running: true, turns: [...turns, reply] }, "immediate");
        try {
          // Without a thread (another provider, or an error before one started) the CLI knows nothing of this chat.
          const handoffContext = current.blindMode ? undefined : options.handoffContext ?? buildHandoff(current.turns);
          const { runId } = await api.runAgent(dir, applyComposerPrefixes(prompt, options.promptPrefixes), current.threadId, selection, {
            ...options, provider: current.provider, acpProviderId, accountId: current.accountId, blindMode: current.blindMode, creatorMode: !!current.creatorMode, handoffContext,
          });
          if (find(id)?.turns.at(-1)?.id !== reply.id) {
            void api.cancelAgent(runId).catch(() => {});
            return;
          }
          // Read again: the conversation may have been renamed while the run was starting.
          const chat: Chat = { ...find(id)!, runId, turns: [...turns, { ...reply, runId }] };
          for (const event of early.get(runId) ?? []) if (chat.running) applyEvent(chat, event);
          early.delete(runId);
          update(chat, "immediate");
          // Subagents may have started before this response too.
          for (const [workerId, events] of early) {
            if (!events.some((x) => x.kind === "started" && x.parentRunId === runId)) continue;
            early.delete(workerId);
            events.forEach(handleWorkerEvent);
          }
          if (!chat.running) settle(find(id)!);
          else if (urgent.has(id)) void interrupt(id, runId);
        } catch (err) {
          if (find(id)?.turns.at(-1)?.id === reply.id) {
            update(
              { ...find(id)!, running: false, turns: [...turns, { ...reply, status: "error", finishedAt: new Date().toISOString(), items: [{ type: "error", message: errorText(err) }] }] },
              "immediate",
            );
            urgent.delete(id);
          }
        } finally {
          pending--;
          if (pending === 0) early.clear();
        }
      }
    }
  }

  return {
    dir,
    handleEvent,
    dispatch,
    resync,
    cancelRun: (runId: string) => api.cancelAgent(runId),
    read: () => state,
    get: find,
    setDefaultProfile(profile: AgentProfile | undefined) {
      defaultProfile = profile;
      followDefault();
    },
    ensure(id: string) {
      if (!find(id)) void dispatch({ kind: "ensure", id });
    },
    async forkAt(id: string, turnId: string): Promise<string | null> {
      if (!ready() || !find(id)) return null;
      const newId = "agent-" + ++count;
      await dispatch({ kind: "fork", id, newId, turnId });
      return newId;
    },
    async create(provider: AgentProvider = "codex", acpProviderId?: string): Promise<string | null> {
      if (state.hydration === "loading") return null;
      const id = "agent-" + ++count;
      await dispatch({ kind: "create", id, provider, acpProviderId });
      return id;
    },
    subscribe(fn: () => void) {
      listeners.add(fn);
      return () => {
        listeners.delete(fn);
      };
    },
    setGuard(config?: ContextGuardConfig) { guard = config; },
    connect() {
      if (!dir) return;
      connected = !detached;
      const interval = detached ? undefined : window.setInterval(() => {
        if (guard?.enabled) for (const chat of state.sessions) {
          if (chat.threadId && chat.usage) void compact(chat.id, "idle");
        }
      }, 60_000);
      if (!detached) void hydrate();
      const onUnload = () => flushSave();
      window.addEventListener("beforeunload", onUnload);
      if (typeof BroadcastChannel !== "undefined") {
        // The main window owns IPC and the pop-out sends actions, avoiding duplicate deltas.
        bus = new BroadcastChannel("sietch.agent." + key);
        bus.onmessage = ({ data }: MessageEvent<Action | { kind: "snapshot"; state: State }>) => {
          if (data.kind === "snapshot") {
            if (detached) {
              for (const chat of data.state.sessions) count = Math.max(count, Number(chat.id.slice(6)));
              publish(data.state);
            }
          } else if (!detached) void dispatch(data);
        };
        if (detached) bus.postMessage({ kind: "request" });
        else publish(state);
      }
      return () => {
        connected = false;
        window.clearInterval(interval);
        timers.forEach((_, id) => cancelSettle(id));
        window.removeEventListener("beforeunload", onUnload);
        flushSave();
        bus?.close();
        bus = undefined;
      };
    },
  };
}

/** New conversations start with `defaultProfile`. */
export function useAgentSession(hostId = LOCAL_HOST_ID, spaceDir = "", detached = false, defaultProfile?: AgentProfile, guard?: ContextGuardConfig) {
  const [spaces] = useState(() => new Map<string, ReturnType<typeof createSpaceSessions> & { hostId: string }>());
  const key = spaceKey(hostId, spaceDir);
  if (!spaces.has(key)) spaces.set(key, { ...createSpaceSessions(apiFor(hostId), key, spaceDir, detached), hostId });
  const store = spaces.get(key)!;
  const [spaceOfRun] = useState(() => (runId: string) => {
    for (const s of spaces.values())
      if (s.read().sessions.some((c) => c.turns.some((t) => t.role === "assistant" && (t.runId === runId || t.subagents?.some((w) => w.runId === runId))))) return s.dir;
  });
  const [handleEvent] = useState(() => (event: AgentEvent) => spaces.forEach((s) => s.handleEvent(event)));
  const resync = useCallback(() => spaces.forEach((s) => s.hostId === hostId && void s.resync()), [spaces, hostId]);
  // Events of a host only arrive while it is active.
  useEffect(resync, [resync]);
  useEffect(() => store.setGuard(guard), [store, guard]);
  useEffect(store.connect, [store]);
  useEffect(() => store.setDefaultProfile(defaultProfile), [store, defaultProfile]);
  const state = useSyncExternalStore(store.subscribe, store.read);
  const active = state.sessions.find((s) => s.id === state.activeSessionId)!;
  return {
    ...state,
    ...active,
    handleEvent,
    /** Catches up on runs whose end was missed. */
    resync,
    /** The Space whose conversation started this run, or the lead of this subagent. */
    spaceOfRun,
    get: store.get,
    ensure: store.ensure,
    create: store.create,
    /** Copies a conversation up to and including one reply into a new one, and selects it. */
    forkAt: store.forkAt,
    /** False while persisted sessions.json is still loading (mutations are blocked). */
    hydrated: state.hydration !== "loading",
    setProvider: (id: string, provider: AgentProvider, acpProviderId?: string) => store.dispatch({ kind: "provider", id, provider, acpProviderId }),
    /** No account means the default one. A thread never moves to another account. */
    setAccount: (id: string, accountId?: string) => store.dispatch({ kind: "account", id, accountId }),
    setBlindMode: (id: string, blindMode: boolean) => store.dispatch({ kind: "blind", id, blindMode }),
    setCreatorMode: (id: string, creatorMode: boolean) => store.dispatch({ kind: "creator", id, creatorMode }),
    /** Overrides the Fast Mode of the current profile, which stays applied. */
    setFastMode: (id: string, fastMode: boolean) => store.dispatch({ kind: "fast", id, fastMode }),
    /** `null` lets go of the current profile. */
    applyProfile: (id: string, profile: AgentProfile | null) =>
      store.dispatch({ kind: "profile", id, profile: profile && { id: profile.id, provider: profile.provider, acpProviderId: profile.acpProviderId, accountId: profile.accountId } }),
    /** Reaches a working run right away. Otherwise it sends once the current run is done, or now when nothing is running. */
    enqueueFor: (id: string, prompt: string, selection: SelectionSnapshot, refs: TurnRef[], options: AgentOptions) =>
      store.dispatch({ kind: "enqueue", id, prompt, selection, refs, options }),
    /** Closes a question card with one answer per question, and sends `prompt` like any other message. */
    answerQuestions: (id: string, questionId: string, answers: string[], prompt: string, options: AgentOptions) =>
      store.dispatch({ kind: "answer", id, questionId, answers, prompt, options }),
    removeQueued: (id: string, queueId: string) => store.dispatch({ kind: "unqueue", id, queueId }),
    /** Resumes a queue that an error left waiting. */
    sendQueued: (id: string) => store.dispatch({ kind: "sendQueued", id }),
    /** Stops the current run and sends this message next. The others keep waiting in line. */
    interruptAndSendQueued: (id: string, queueId: string) => store.dispatch({ kind: "interrupt", id, queueId }),
    /** Stops one subagent. Its lead and the others go on. */
    cancelSubagent: (subRunId: string): Promise<void> => store.cancelRun(subRunId),
    compactFor: (id: string) => store.dispatch({ kind: "compact", id }),
    cancelFor: (id: string) => store.dispatch({ kind: "cancel", id }),
    sendFor: (id: string, prompt: string, selection: SelectionSnapshot, refs: TurnRef[], options: AgentOptions) =>
      store.dispatch({ kind: "send", id, prompt, selection, refs, options }),
    /** `customized: false` marks an automatic title, which may still be replaced. */
    rename: (id: string, title: string, customized = true) => store.dispatch({ kind: "rename", id, title, customized }),
    select: (id: string) => store.dispatch({ kind: "select", id }),
    /** Deletes a conversation for good, cancelling its run. */
    remove: (id: string) => store.dispatch({ kind: "remove", id }),
    cancel: (id = active.id) => store.dispatch({ kind: "cancel", id }),
    send: (prompt: string, selection: SelectionSnapshot, refs: TurnRef[], options: AgentOptions) =>
      store.dispatch({ kind: "send", id: active.id, prompt, selection, refs, options }),
  };
}
export type AgentSession = ReturnType<typeof useAgentSession>;
