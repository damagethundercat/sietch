import { useEffect, useState, useSyncExternalStore } from "react";
import { api, errorText } from "./api";
import type { AgentOptions, AgentProvider, AgentEvent, CanvasArtifact, SelectionSnapshot } from "./types";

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
}
type State = { sessions: Chat[]; activeSessionId: string };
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
          output: e.output,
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
function createSpaceSessions(dir: string, detached: boolean) {
  let count = 1;
  const create = (id: string, provider: AgentProvider = "codex"): Chat => ({
    provider,
    id, title: agentTitle(id), turns: [], runId: null, running: false,
  });
  const first = create("agent-1");
  let state: State = { sessions: [first], activeSessionId: first.id };
  let bus: BroadcastChannel | undefined;
  const listeners = new Set<() => void>();
  const early = new Map<string, AgentEvent[]>();
  let pending = 0;
  const find = (id: string) => state.sessions.find((s) => s.id === id);
  function publish(next: State) {
    state = next;
    listeners.forEach((fn) => fn());
    if (!detached) bus?.postMessage({ kind: "snapshot", state });
  }
  function update(chat: Chat) {
    publish({ ...state, sessions: state.sessions.map((s) => (s.id === chat.id ? chat : s)) });
  }
  function handleEvent(e: AgentEvent) {
    if (detached) return;
    const owner = state.sessions.find((s) => s.runId === e.runId);
    if (owner) {
      const chat = { ...owner };
      applyEvent(chat, e);
      update(chat);
    } else if (pending) {
      // The IPC event can beat runAgent's response. Never guess which send owns it.
      const queue = early.get(e.runId) ?? [];
      queue.push(e);
      early.set(e.runId, queue);
    }
  }
  async function dispatch(action: Action) {
    if (detached) return bus?.postMessage(action);
    if (action.kind === "request") return publish(state);
    if (!isAgentId(action.id)) return;
    const current = find(action.id);
    if (action.kind === "create" || action.kind === "ensure") {
      if (current) return;
      count = Math.max(count, Number(action.id.slice(6)));
      const chat = create(action.id, action.provider);
      return publish({ sessions: [...state.sessions, chat], activeSessionId: action.kind === "create" ? chat.id : state.activeSessionId });
    }
    if (!current) return;
    const { id, runId } = current;
    switch (action.kind) {
      case "provider":
        if (current.running || current.provider === action.provider) return;
        return update({ ...current, provider: action.provider, threadId: undefined });
      case "select":
        return publish({ ...state, activeSessionId: id });
      case "close": {

        const index = state.sessions.indexOf(current);
        const sessions = state.sessions.filter((s) => s.id !== id);
        if (!sessions.length) sessions.push(create("agent-1"));
        publish({ sessions, activeSessionId: state.activeSessionId === id ? sessions[Math.max(0, index - 1)].id : state.activeSessionId });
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
        update({ ...current, running: true, turns: [...turns, reply] });
        try {
          const { runId } = await api.runAgent(dir, prompt, current.threadId, selection, { ...options, provider: current.provider });
          if (find(id)?.turns.at(-1)?.id !== reply.id) {
            void api.cancelAgent(runId).catch(() => {});
            return;
          }
          const chat: Chat = { ...current, running: true, runId, turns: [...turns, { ...reply, runId }] };
          for (const event of early.get(runId) ?? []) if (chat.running) applyEvent(chat, event);
          early.delete(runId);
          update(chat);
        } catch (err) {
          if (find(id)?.turns.at(-1)?.id === reply.id)
            update({ ...current, turns: [...turns, { ...reply, status: "error", items: [{ type: "error", message: errorText(err) }] }] });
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
    async create(provider: AgentProvider = "codex"): Promise<string> {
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
      if (!dir || typeof BroadcastChannel === "undefined") return;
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
      return () => {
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
