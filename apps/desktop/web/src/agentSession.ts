import { useEffect, useState, useSyncExternalStore } from "react";
import { api, errorText } from "./api";
import type { AgentOptions, AgentProvider, AgentEvent, CanvasArtifact, RunLogEntry, RunLogUsage, SelectionSnapshot, SpaceBoard } from "./types";

export interface TurnRef {
  index: number; // 1-based display index for artifacts, 0 for notes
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
  turns: Turn[];
  threadId?: string;
  runId: string | null;
  running: boolean;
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
  | { kind: "select" | "close" | "cancel"; id: string }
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
        if (last?.type === "thinking") items[items.length - 1] = { ...last, text: `${last.text}${last.text ? "\n" : ""}${e.text}` };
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
export const isAgentId = (id: unknown): id is string =>
  typeof id === "string" && /^agent-[1-9]\d*$/.test(id) && Number(id.slice(6)) < Number.MAX_SAFE_INTEGER;

const nid = () => crypto.randomUUID();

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
    const provider: AgentProvider = s.provider === "antigravity" ? "antigravity" : "codex";
    const title = typeof s.title === "string" && s.title ? s.title : agentTitle(s.id);
    const threadId = typeof s.threadId === "string" && s.threadId ? s.threadId : undefined;
    const turns = Array.isArray(s.turns) ? s.turns.map(sanitizeTurn).filter((x): x is Turn => x !== null) : [];
    sessions.push({ id: s.id, provider, title, threadId, turns, runId: null, running: false });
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

/**
 * Insert runs missing from `turns` in `startedAt` order, never after a live in-progress turn
 * (events are applied to the last turn).
 */
function mergeRuns(turns: Turn[], runs: RunLogEntry[], board: SpaceBoard, running: boolean): Turn[] {
  const have = new Set(turns.flatMap((t) => (t.role === "assistant" && t.runId ? [t.runId] : [])));
  const missing = runs.filter((r) => !have.has(r.runId));
  if (!missing.length) return turns;
  const startOf = new Map(runs.map((r) => [r.runId, r.startedAt]));
  const out = [...turns];
  for (const run of missing) {
    let at = out.length;
    for (let i = 0; i < out.length; i++) {
      const t = out[i];
      const started = t.role === "assistant" && t.runId ? startOf.get(t.runId) : undefined;
      if (started && started > run.startedAt) {
        at = i > 0 && out[i - 1].role === "user" ? i - 1 : i;
        break;
      }
    }
    if (running && out.length >= 2) at = Math.min(at, out.length - 2);
    out.splice(at, 0, ...turnsFromLog(run, board));
  }
  return out;
}

function turnsFromLog(log: RunLogEntry, board: SpaceBoard): Turn[] {
  const refs: TurnRef[] = [];
  log.selectedArtifactIds.forEach((aid, idx) => {
    const a = board.artifacts.find((x) => x.id === aid);
    refs.push({ index: idx + 1, kind: a?.mediaKind ?? "image", artifactId: aid });
  });
  log.selectedNoteIds.forEach((nidVal) => refs.push({ index: 0, kind: "note", noteId: nidVal }));
  const items: AssistantItem[] = [];
  for (const text of log.thinking) if (text) items.push({ type: "thinking", text });
  for (const c of log.commands) items.push({ type: "command", id: c.id, command: c.command, running: false, exitCode: c.exitCode, output: capOutput(c.output) });
  for (const aid of log.committedArtifactIds) {
    const artifact = board.artifacts.find((x) => x.id === aid);
    if (artifact) items.push({ type: "artifact", artifact });
  }
  if (log.responseText) items.push({ type: "text", text: log.responseText, streaming: false });
  if (log.error) items.push({ type: "error", message: log.error });
  const status: "done" | "error" = log.status === "done" ? "done" : "error";
  return [
    { id: nid(), role: "user", text: log.prompt, refs },
    { id: nid(), role: "assistant", runId: log.runId, items, status },
  ];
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
      sessions: state.sessions.map(({ id, provider, title, threadId, turns }) => ({
        id,
        provider,
        title,
        threadId,
        turns,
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
    } else if (pending) {
      // The IPC event can beat runAgent's response. Never guess which send owns it.
      const queue = early.get(e.runId) ?? [];
      queue.push(e);
      early.set(e.runId, queue);
    }
  }

  /** Restores each thread's context usage from its latest run. Nothing is saved, and live values win. */
  async function hydrateUsage() {
    try {
      const logs = (await api.listRunLogs(dir)).filter((l) => l.usage && l.threadId).sort((a, b) => b.startedAt.localeCompare(a.startedAt));
      const sessions = state.sessions.map((s) => {
        const log = s.usage || !s.threadId ? undefined : logs.find((l) => l.threadId === s.threadId && l.provider === s.provider);
        return log ? { ...s, usage: log.usage } : s;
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
        merged.push(live ? { ...live, threadId: live.threadId ?? saved.threadId, turns: mergeTurns(saved.turns, live.turns) } : saved);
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
      dirty = true;
      return publish(
        { ...state, sessions: [...state.sessions, chat], activeSessionId: action.kind === "create" ? chat.id : state.activeSessionId },
        action.kind === "create" ? "immediate" : "debounce",
      );
    }
    if (!current) return;
    const { id, runId } = current;
    switch (action.kind) {
      case "provider":
        if (current.running || current.provider === action.provider) return;
        dirty = true;
        return update({ ...current, provider: action.provider, threadId: undefined, usage: undefined }, "immediate");
      case "select":
        return publish({ ...state, activeSessionId: id }, "debounce");
      case "close": {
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
        pending++;
        dirty = true;
        update({ ...current, running: true, turns: [...turns, reply] }, "immediate");
        try {
          const { runId } = await api.runAgent(dir, prompt, current.threadId, selection, { ...options, provider: current.provider });
          if (find(id)?.turns.at(-1)?.id !== reply.id) {
            void api.cancelAgent(runId).catch(() => {});
            return;
          }
          const chat: Chat = { ...current, running: true, runId, turns: [...turns, { ...reply, runId }] };
          for (const event of early.get(runId) ?? []) if (chat.running) applyEvent(chat, event);
          early.delete(runId);
          update(chat, "immediate");
        } catch (err) {
          if (find(id)?.turns.at(-1)?.id === reply.id)
            update(
              { ...current, turns: [...turns, { ...reply, status: "error", items: [{ type: "error", message: errorText(err) }] }] },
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
    /**
     * Restore a run (and, when it belongs to a thread, every run of that thread) as a chat.
     * An existing session for the thread gets its missing runs merged in. Null while loading.
     */
    openFromLog(log: RunLogEntry, board: SpaceBoard, allLogs: RunLogEntry[] = []): string | null {
      if (state.hydration === "loading") return null;
      const runs = new Map<string, RunLogEntry>();
      for (const entry of log.threadId ? [...allLogs.filter((l) => l.threadId === log.threadId), log] : [log])
        if (!runs.has(entry.runId)) runs.set(entry.runId, entry);
      const thread = [...runs.values()].sort((a, b) => a.startedAt.localeCompare(b.startedAt) || a.runId.localeCompare(b.runId));
      const existing =
        (log.threadId ? state.sessions.find((s) => s.threadId === log.threadId) : undefined) ??
        state.sessions.find((s) => s.turns.some((t) => t.role === "assistant" && t.runId === log.runId));
      if (existing) {
        const turns = mergeRuns(existing.turns, thread, board, existing.running);
        if (turns === existing.turns) {
          publish({ ...state, activeSessionId: existing.id }, "debounce");
        } else {
          dirty = true;
          publish(
            { ...state, activeSessionId: existing.id, sessions: state.sessions.map((s) => (s.id === existing.id ? { ...s, turns } : s)) },
            "immediate",
          );
        }
        return existing.id;
      }
      const id = "agent-" + ++count;
      const chat: Chat = {
        id,
        provider: thread.at(-1)?.provider ?? log.provider,
        title: agentTitle(id),
        threadId: log.threadId,
        turns: thread.flatMap((entry) => turnsFromLog(entry, board)),
        usage: thread.at(-1)?.usage,
        runId: null,
        running: false,
      };
      dirty = true;
      publish({ ...state, sessions: [...state.sessions, chat], activeSessionId: id }, "immediate");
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
  const [handleEvent] = useState(() => (event: AgentEvent) => spaces.forEach((s) => s.handleEvent(event)));
  useEffect(store.connect, [store]);
  const state = useSyncExternalStore(store.subscribe, store.read);
  const active = state.sessions.find((s) => s.id === state.activeSessionId)!;
  return {
    ...state,
    ...active,
    handleEvent,
    get: store.get,
    ensure: store.ensure,
    create: store.create,
    openFromLog: store.openFromLog,
    /** False while persisted sessions.json is still loading (mutations are blocked). */
    hydrated: state.hydration !== "loading",
    setProvider: (id: string, provider: AgentProvider) => store.dispatch({ kind: "provider", id, provider }),
    cancelFor: (id: string) => store.dispatch({ kind: "cancel", id }),
    sendFor: (id: string, prompt: string, selection: SelectionSnapshot, refs: TurnRef[], options: AgentOptions) =>
      store.dispatch({ kind: "send", id, prompt, selection, refs, options }),
    select: (id: string) => store.dispatch({ kind: "select", id }),
    close: (id: string) => store.dispatch({ kind: "close", id }),
    cancel: (id = active.id) => store.dispatch({ kind: "cancel", id }),
    send: (prompt: string, selection: SelectionSnapshot, refs: TurnRef[], options: AgentOptions) =>
      store.dispatch({ kind: "send", id: active.id, prompt, selection, refs, options }),
  };
}
export type AgentSession = ReturnType<typeof useAgentSession>;
