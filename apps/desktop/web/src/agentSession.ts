import { useEffect, useState, useSyncExternalStore } from "react";
import { api, errorText } from "./api";
import type { AgentOptions, AgentProvider, AgentEvent, CanvasArtifact, RunLogUsage, SelectionSnapshot } from "./types";

export interface TurnRef {
  index: number; // 1-based position among the references of this prompt
  /** `@image1`. Missing in chats saved before typed aliases. */
  alias?: string;
  kind: "image" | "video" | "mask" | "note";
  artifactId?: string;
  noteId?: string;
}

export type AssistantItem =
  | { type: "text"; text: string; streaming: boolean }
  | { type: "thinking"; text: string }
  | { type: "command"; id: string; command: string; running: boolean; exitCode?: number; output?: string }
  | { type: "artifact"; artifact: CanvasArtifact }
  | { type: "error"; message: string };

export type Turn =
  | { id: string; role: "user"; text: string; refs: TurnRef[] }
  | { id: string; role: "assistant"; runId: string | null; items: AssistantItem[]; status: "running" | "done" | "error" };

export interface Chat {
  provider: AgentProvider;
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
  /** Token usage of the latest finished run of this thread. Restored from the run logs, never saved. */
  usage?: RunLogUsage;
}
/** `loading` until sessions.json is read; `error` if it could not be read (never overwrite it then). */
export type Hydration = "loading" | "ready" | "error";
type State = { sessions: Chat[]; activeSessionId: string; hydration: Hydration };
type Action =
  | { kind: "ensure" | "create"; id: string; provider?: AgentProvider }
  | { kind: "provider"; id: string; provider: AgentProvider }
  | { kind: "request" }
  | { kind: "rename"; id: string; title: string; customized?: boolean }
  | { kind: "select" | "remove" | "cancel"; id: string }
  | { kind: "send"; id: string; prompt: string; selection: SelectionSnapshot; refs: TurnRef[]; options: AgentOptions };

type Assistant = Extract<Turn, { role: "assistant" }>;
function applyEvent(chat: Chat, e: AgentEvent) {
  const turn = chat.turns.at(-1);
  if (turn?.role !== "assistant" || turn.runId !== e.runId) return;
  const patch = (fn: (items: AssistantItem[]) => Partial<Assistant>) => {
    const items = turn.items.slice();
    chat.turns = [...chat.turns.slice(0, -1), { ...turn, items, ...fn(items) }];
  };
  switch (e.kind) {
    case "started":
      if (e.threadId) chat.threadId = e.threadId;
      patch(() => ({}));
      break;
    case "thread":
      chat.threadId = e.threadId;
      break;
    case "thinking":
      patch((items) => {
        const last = items[items.length - 1];
        if (last?.type === "thinking") items[items.length - 1] = { ...last, text: `${last.text}${last.text && !e.delta ? "\n" : ""}${e.text}` };
        else items.push({ type: "thinking", text: e.text });
        return {};
      });
      break;
    case "command_start":
      patch((items) => {
        items.push({ type: "command", id: e.id, command: e.command, running: true });
        return {};
      });
      break;
    case "command_end":
      patch((items) => {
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
        return {};
      });
      break;
    case "message_delta":
      patch((items) => {
        const last = items[items.length - 1];
        if (last?.type === "text" && last.streaming) items[items.length - 1] = { ...last, text: last.text + e.text };
        else items.push({ type: "text", text: e.text, streaming: true });
        return {};
      });
      break;
    case "message_done":
      patch((items) => {
        const last = items[items.length - 1];
        if (last?.type === "text" && last.streaming)
          items[items.length - 1] = { type: "text", text: e.text || last.text, streaming: false };
        else if (e.text) items.push({ type: "text", text: e.text, streaming: false });
        return {};
      });
      break;
    case "artifact_committed":
      patch((items) => {
        items.push({ type: "artifact", artifact: e.artifact });
        return {};
      });
      break;
    case "finished":
      if (e.threadId) chat.threadId = e.threadId;
      if (e.usage) chat.usage = e.usage;
      patch((items) => {
        for (let i = 0; i < items.length; i++) {
          const it = items[i];
          if (it.type === "text" && it.streaming) items[i] = { ...it, streaming: false };
          if (it.type === "command" && it.running) items[i] = { ...it, running: false };
        }
        return { status: "done" };
      });
      chat.running = false;
      chat.runId = null;
      break;
    case "error":
      patch((items) => {
        for (let i = 0; i < items.length; i++) {
          const it = items[i];
          if (it.type === "text" && it.streaming) items[i] = { ...it, streaming: false };
          if (it.type === "command" && it.running) items[i] = { ...it, running: false };
        }
        items.push({ type: "error", message: e.message });
        return { status: "error" };
      });
      chat.running = false;
      chat.runId = null;
      break;
  }
}

export const agentTitle = (id: string) => id === "agent-1" ? "에이전트" : "에이전트 " + id.slice(6);
/** What a conversation is about: its own title, else its first prompt, else the default title. */
export function chatTitle(chat: Pick<Chat, "id" | "title" | "turns">): string {
  if (chat.title !== agentTitle(chat.id)) return chat.title;
  const first = chat.turns.find((t) => t.role === "user" && t.text.trim());
  return first?.role === "user" ? first.text.trim().replace(/\s+/g, " ").slice(0, 80) : chat.title;
}
/** How a reference reads in chat history. */
export const refLabel = (ref: TurnRef) => ref.alias ?? (ref.kind === "note" ? "메모" : `@${ref.index}`);
/** Most recently active first. Later sessions win ties. */
export const byRecency = (sessions: Chat[]) =>
  [...sessions].reverse().sort((a, b) => (b.lastActiveAt ?? "").localeCompare(a.lastActiveAt ?? ""));
export const isAgentId = (id: unknown): id is string =>
  typeof id === "string" && /^agent-[1-9]\d*$/.test(id) && Number(id.slice(6)) < Number.MAX_SAFE_INTEGER;

const nid = () => crypto.randomUUID();

const MAX_TITLE = 80;
const HANDOFF_TURNS = 6;
const MAX_HANDOFF = 3200;
const snippet = (text: string, max: number) => {
  const chars = [...text.replace(/\s+/g, " ").trim()];
  return chars.length > max ? chars.slice(0, max - 1).join("").trimEnd() + "…" : chars.join("");
};
/** What a new thread needs to know about the conversation so far. The newest turns win when space runs out. */
function buildHandoff(turns: Turn[]): string | undefined {
  const blocks: string[] = [];
  let size = 0;
  let logs = 0;
  for (const turn of turns.slice(-HANDOFF_TURNS).reverse()) {
    const lines: string[] = [];
    if (turn.role === "user") {
      if (turn.refs.length) {
        const refs = turn.refs.map(ref => (ref.alias ?? (ref.artifactId ? '@' + ref.index : 'note')) + '=' + (ref.artifactId ?? ref.noteId));
        lines.push('[refs: ' + snippet(refs.join(', '), 320) + ']');
      }
      if (turn.text.trim()) lines.push(`User: ${snippet(turn.text, 320)}`);
    } else {
      if (turn.runId && logs < 2) {
        lines.push('RunLog: runs/' + turn.runId + '.json');
        logs++;
      }
      const error = turn.items.filter(it => it.type === "error").at(-1);
      if (error) lines.push('Error: ' + snippet(error.message, 320));
      const reply = turn.items.filter((it) => it.type === "text" && it.text.trim()).at(-1);
      if (reply?.type === "text") lines.push(`Assistant: ${snippet(reply.text, 480)}`);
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
      return typeof it.message === "string" ? { type: "error", message: it.message } : null;
    default:
      return null;
  }
}

function sanitizeTurn(raw: unknown): Turn | null {
  if (!raw || typeof raw !== "object") return null;
  const t = raw as Record<string, unknown>;
  const id = typeof t.id === "string" && t.id ? t.id : nid();
  if (t.role === "user" && typeof t.text === "string") {
    const refs = Array.isArray(t.refs) ? (t.refs as TurnRef[]) : [];
    return { id, role: "user", text: t.text, refs };
  }
  if (t.role === "assistant" && Array.isArray(t.items)) {
    const items = t.items.map(sanitizeItem).filter((x): x is AssistantItem => x !== null);
    let status: "running" | "done" | "error" = t.status === "error" ? "error" : t.status === "running" ? "running" : "done";
    if (status === "running") {
      status = "error";
      if (items.at(-1)?.type !== "error") items.push({ type: "error", message: "앱 종료로 중단되었습니다" });
    }
    return { id, role: "assistant", runId: typeof t.runId === "string" ? t.runId : null, items, status };
  }
  return null;
}

function sanitizeLoaded(raw: unknown): State | null {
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
    const provider: AgentProvider = s.provider === "antigravity" || s.provider === "claude" ? s.provider : "codex";
    const title = typeof s.title === "string" && s.title ? s.title : agentTitle(s.id);
    const threadId = typeof s.threadId === "string" && s.threadId ? s.threadId : undefined;
    const turns = Array.isArray(s.turns) ? s.turns.map(sanitizeTurn).filter((x): x is Turn => x !== null) : [];
    const lastActiveAt = typeof s.lastActiveAt === "string" ? s.lastActiveAt : undefined;
    const titleCustomized = s.titleCustomized === true || undefined;
    sessions.push({ id: s.id, provider, title, titleCustomized, threadId, turns, lastActiveAt, runId: null, running: false });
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

function createSpaceSessions(dir: string, detached: boolean) {
  let count = 1;
  const create = (id: string, provider: AgentProvider = "codex"): Chat => ({
    provider,
    id, title: agentTitle(id), turns: [], runId: null, running: false,
  });
  const first = create("agent-1");
  let state: State = { sessions: [first], activeSessionId: first.id, hydration: !dir || detached ? "ready" : "loading" };
  let bus: BroadcastChannel | undefined;
  const listeners = new Set<() => void>();
  const early = new Map<string, AgentEvent[]>();
  let pending = 0;
  let hydrating = false;
  let dirty = false;
  const ready = () => state.hydration === "ready";
  let saveTimer: number | undefined;
  const find = (id: string) => state.sessions.find((s) => s.id === id);

  function snapshotPayload() {
    return {
      activeSessionId: state.activeSessionId,
      sessions: state.sessions.map(({ id, provider, title, titleCustomized, threadId, turns, lastActiveAt }) => ({
        id,
        provider,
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
    return {
      ...payload,
      sessions: payload.sessions.map((s) => ({
        ...s,
        turns: s.turns.map((t) =>
          t.role === "assistant"
            ? { ...t, items: t.items.map((it) => (it.type === "command" ? { ...it, output: capOutput(it.output, 256) } : it)) }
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
  function handleEvent(e: AgentEvent) {
    if (detached) return;
    const owner = state.sessions.find((s) => s.runId === e.runId);
    if (owner) {
      const chat = { ...owner };
      applyEvent(chat, e);
      dirty = true;
      const immediate = e.kind === "finished" || e.kind === "error" || e.kind === "thread" || e.kind === "artifact_committed";
      update(chat, immediate ? "immediate" : "debounce");
      if (e.kind === "finished") void autoTitle(chat);
    } else if (pending) {
      // The IPC event can beat runAgent's response. Never guess which send owns it.
      const queue = early.get(e.runId) ?? [];
      queue.push(e);
      early.set(e.runId, queue);
    }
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

  /** Restores each thread's context usage and last activity from its latest run. Nothing is saved, and live values win. */
  async function hydrateUsage() {
    try {
      const logs = (await api.listRunLogs(dir)).filter((l) => l.threadId).sort((a, b) => b.startedAt.localeCompare(a.startedAt));
      const sessions = state.sessions.map((s) => {
        if (!s.threadId || (s.usage && s.lastActiveAt)) return s;
        const own = logs.filter((l) => l.threadId === s.threadId && l.provider === s.provider);
        const usage = s.usage ?? own.find((l) => l.usage)?.usage;
        const lastActiveAt = s.lastActiveAt ?? own[0]?.startedAt;
        return usage === s.usage && lastActiveAt === s.lastActiveAt ? s : { ...s, usage, lastActiveAt };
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
      const loaded = sanitizeLoaded(raw);
      // A missing file (`null`) is a fresh Space: ready, and new sessions may save.
      if (!loaded) return publish({ ...state, hydration: "ready" });
      for (const chat of loaded.sessions) count = Math.max(count, Number(chat.id.slice(6)));
      if (!dirty) return publish(loaded, "none");
      // Merge persisted sessions with anything live, by turn id, so saved turns are never dropped.
      const byId = new Map(state.sessions.map((s) => [s.id, s]));
      const merged: Chat[] = [];
      for (const saved of loaded.sessions) {
        const live = byId.get(saved.id);
        const { title, titleCustomized } = live?.titleCustomized ? live : saved;
        merged.push(live ? { ...live, title, titleCustomized, threadId: live.threadId ?? saved.threadId, turns: mergeTurns(saved.turns, live.turns) } : saved);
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
      if (ready()) void hydrateUsage();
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
      const chat = create(action.id, action.provider);
      if (action.kind === "create") chat.lastActiveAt = new Date().toISOString();
      dirty = true;
      return publish(
        { ...state, sessions: [...state.sessions, chat], activeSessionId: action.kind === "create" ? chat.id : state.activeSessionId },
        action.kind === "create" ? "immediate" : "debounce",
      );
    }
    if (!current) return;
    const { id, runId } = current;
    switch (action.kind) {
      case "rename": {
        const title = snippet(action.title, MAX_TITLE);
        if (!title) return;
        dirty = true;
        return update({ ...current, title, titleCustomized: action.customized ?? true }, "immediate");
      }
      case "provider":
        if (current.running || current.provider === action.provider) return;
        dirty = true;
        return update({ ...current, provider: action.provider, threadId: undefined, usage: undefined }, "immediate");
      case "select":
        return publish({ ...state, activeSessionId: id }, "debounce");
      case "remove": {
        const index = state.sessions.indexOf(current);
        const sessions = state.sessions.filter((s) => s.id !== id);
        if (!sessions.length) sessions.push(create("agent-1"));
        dirty = true;
        publish(
          { ...state, sessions, activeSessionId: state.activeSessionId === id ? sessions[Math.max(0, index - 1)].id : state.activeSessionId },
          "immediate",
        );
        if (runId) void api.cancelAgent(runId).catch(() => {});
        return;
      }
      case "cancel":
        if (!runId) return;
        try {
          await api.cancelAgent(runId);
          window.setTimeout(() => {
            if (find(id)?.runId === runId) handleEvent({ kind: "error", runId, message: "중단했습니다" });
          }, 4000);
        } catch (err) {
          const chat = find(id);
          const last = chat?.turns.at(-1);
          if (chat?.runId === runId && last?.role === "assistant")
            update({
              ...chat,
              turns: [...chat.turns.slice(0, -1), { ...last, items: [...last.items, { type: "error", message: errorText(err) }] }],
            });
        }
        return;
      case "send": {
        if (current.running || (action.options.provider && action.options.provider !== current.provider)) return;
        const { prompt, selection, refs, options } = action;
        const user = { id: nid(), role: "user" as const, text: prompt, refs };
        const reply: Assistant = { id: nid(), role: "assistant", items: [], status: "running", runId: null };
        const turns = [...current.turns, user];
        const lastActiveAt = new Date().toISOString();
        pending++;
        dirty = true;
        update({ ...current, lastActiveAt, running: true, turns: [...turns, reply] }, "immediate");
        try {
          // Without a thread (another provider, or an error before one started) the CLI knows nothing of this chat.
          const handoffContext = options.handoffContext ?? buildHandoff(current.turns);
          const { runId } = await api.runAgent(dir, prompt, current.threadId, selection, { ...options, provider: current.provider, handoffContext });
          if (find(id)?.turns.at(-1)?.id !== reply.id) {
            void api.cancelAgent(runId).catch(() => {});
            return;
          }
          // Read again: the conversation may have been renamed while the run was starting.
          const chat: Chat = { ...find(id)!, runId, turns: [...turns, { ...reply, runId }] };
          for (const event of early.get(runId) ?? []) if (chat.running) applyEvent(chat, event);
          early.delete(runId);
          update(chat, "immediate");
          if (!chat.running) void autoTitle(chat);
        } catch (err) {
          if (find(id)?.turns.at(-1)?.id === reply.id)
            update(
              { ...find(id)!, running: false, turns: [...turns, { ...reply, status: "error", items: [{ type: "error", message: errorText(err) }] }] },
              "immediate",
            );
        } finally {
          pending--;
          if (pending === 0) early.clear();
        }
      }
    }
  }

  return {
    handleEvent,
    dispatch,
    read: () => state,
    get: find,
    ensure(id: string) {
      if (!find(id)) void dispatch({ kind: "ensure", id });
    },
    async create(provider: AgentProvider = "codex"): Promise<string | null> {
      if (state.hydration === "loading") return null;
      const id = "agent-" + ++count;
      await dispatch({ kind: "create", id, provider });
      return id;
    },
    subscribe(fn: () => void) {
      listeners.add(fn);
      return () => {
        listeners.delete(fn);
      };
    },
    connect() {
      if (!dir) return;
      if (!detached) void hydrate();
      const onUnload = () => flushSave();
      window.addEventListener("beforeunload", onUnload);
      if (typeof BroadcastChannel !== "undefined") {
        // The main window owns IPC and the pop-out sends actions, avoiding duplicate deltas.
        bus = new BroadcastChannel("sietch.agent." + dir);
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
        window.removeEventListener("beforeunload", onUnload);
        flushSave();
        bus?.close();
        bus = undefined;
      };
    },
  };
}

export function useAgentSession(spaceDir = "", detached = false) {
  const [spaces] = useState(() => new Map<string, ReturnType<typeof createSpaceSessions>>());
  if (!spaces.has(spaceDir)) spaces.set(spaceDir, createSpaceSessions(spaceDir, detached));
  const store = spaces.get(spaceDir)!;
  const [spaceOfRun] = useState(() => (runId: string) => {
    for (const [dir, s] of spaces)
      if (s.read().sessions.some((c) => c.turns.some((t) => t.role === "assistant" && t.runId === runId))) return dir;
  });
  const [handleEvent] = useState(() => (event: AgentEvent) => spaces.forEach((s) => s.handleEvent(event)));
  useEffect(store.connect, [store]);
  const state = useSyncExternalStore(store.subscribe, store.read);
  const active = state.sessions.find((s) => s.id === state.activeSessionId)!;
  return {
    ...state,
    ...active,
    handleEvent,
    /** The Space whose conversation started this run. */
    spaceOfRun,
    get: store.get,
    ensure: store.ensure,
    create: store.create,
    /** False while persisted sessions.json is still loading (mutations are blocked). */
    hydrated: state.hydration !== "loading",
    setProvider: (id: string, provider: AgentProvider) => store.dispatch({ kind: "provider", id, provider }),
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
