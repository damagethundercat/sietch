import { useEffect, useCallback, useRef, useState } from "react";
import { api, errorText, isTauri } from "./api";
import type { AgentOptions, AgentEvent, CanvasArtifact, SelectionSnapshot } from "./types";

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

export interface AgentSession {
  turns: Turn[];
  threadId: string | undefined;
  runId: string | null;
  running: boolean;
  send(spaceDir: string, prompt: string, selection: SelectionSnapshot, refs: TurnRef[], options: AgentOptions): Promise<void>;
  cancel(): Promise<void>;
  reset(): void;
  handleEvent(e: AgentEvent): void;
}

let seq = 0;
const nid = () => `t${Date.now().toString(36)}${(seq++).toString(36)}`;

type ChatMessage =
  | { kind: "request" }
  | { kind: "snapshot"; turns: Turn[]; threadId?: string; runId: string | null; running: boolean }
  | { kind: "prompt"; turn: Extract<Turn, { role: "user" }> }
  | { kind: "reset" };

export function useAgentSession(spaceDir?: string, detached = false): AgentSession {
  const channel = useRef<BroadcastChannel | null>(null);
  const [turns, setTurns] = useState<Turn[]>([]);
  const [threadId, setThreadId] = useState<string | undefined>(undefined);
  const [runId, setRunId] = useState<string | null>(null);
  const runIdRef = useRef<string | null>(null);
  const pendingRef = useRef(false);
  const threadRef = useRef<string | undefined>(undefined);
  const [running, setRunning] = useState(false);

  const setThread = (t: string | undefined) => {
    threadRef.current = t;
    setThreadId(t);
  };

  const finishRun = () => {
    runIdRef.current = null;
    pendingRef.current = false;
    setRunId(null);
    setRunning(false);
  };

  /** Applies `fn` to the assistant turn owning `rid` (or the pending turn if run id not yet bound). */
  const patchAssistant = useCallback(
    (rid: string, fn: (items: AssistantItem[], t: Extract<Turn, { role: "assistant" }>) => Partial<Extract<Turn, { role: "assistant" }>>) => {
      setTurns((prev) => {
        let idx = -1;
        for (let i = prev.length - 1; i >= 0; i--) {
          const t = prev[i];
          if (t.role !== "assistant") continue;
          if (t.runId === rid || (t.runId === null && t.status === "running")) {
            idx = i;
            break;
          }
        }
        if (idx < 0) return prev;
        const t = prev[idx] as Extract<Turn, { role: "assistant" }>;
        const items = t.items.slice();
        const patch = fn(items, t);
        const next = prev.slice();
        next[idx] = { ...t, runId: t.runId ?? rid, items, ...patch };
        return next;
      });
    },
    [],
  );

  const handleEvent = useCallback(
    (e: AgentEvent) => {
      // Ignore events from runs we don't know about (e.g. a stale run after reset).
      if (runIdRef.current && e.runId !== runIdRef.current) return;
      if (!runIdRef.current) {
        if (!pendingRef.current) {
          if (e.kind !== "started") return;
          pendingRef.current = true;
          setRunning(true);
          setTurns((prev) => [...prev, { id: nid(), role: "assistant", runId: e.runId, items: [], status: "running" }]);
        }
        runIdRef.current = e.runId;
        setRunId(e.runId);
      }
      switch (e.kind) {
        case "started":
          if (e.threadId) setThread(e.threadId);
          patchAssistant(e.runId, () => ({}));
          break;
        case "thread":
          setThread(e.threadId);
          break;
        case "thinking":
          patchAssistant(e.runId, (items) => {
            const last = items[items.length - 1];
            if (last?.type === "thinking") items[items.length - 1] = { ...last, text: `${last.text}${last.text ? "\n" : ""}${e.text}` };
            else items.push({ type: "thinking", text: e.text });
            return {};
          });
          break;
        case "command_start":
          patchAssistant(e.runId, (items) => {
            items.push({ type: "command", id: e.id, command: e.command, running: true });
            return {};
          });
          break;
        case "command_end":
          patchAssistant(e.runId, (items) => {
            const i = items.findIndex((it) => it.type === "command" && it.id === e.id);
            const item: AssistantItem = { type: "command", id: e.id, command: e.command, running: false, exitCode: e.exitCode, output: e.output };
            if (i >= 0) items[i] = item;
            else items.push(item);
            return {};
          });
          break;
        case "message_delta":
          patchAssistant(e.runId, (items) => {
            const last = items[items.length - 1];
            if (last?.type === "text" && last.streaming) items[items.length - 1] = { ...last, text: last.text + e.text };
            else items.push({ type: "text", text: e.text, streaming: true });
            return {};
          });
          break;
        case "message_done":
          patchAssistant(e.runId, (items) => {
            const last = items[items.length - 1];
            if (last?.type === "text" && last.streaming) items[items.length - 1] = { type: "text", text: e.text || last.text, streaming: false };
            else if (e.text) items.push({ type: "text", text: e.text, streaming: false });
            return {};
          });
          break;
        case "artifact_committed":
          patchAssistant(e.runId, (items) => {
            items.push({ type: "artifact", artifact: e.artifact });
            return {};
          });
          break;
        case "finished":
          if (e.threadId) setThread(e.threadId);
          patchAssistant(e.runId, (items) => {
            for (let i = 0; i < items.length; i++) {
              const it = items[i];
              if (it.type === "text" && it.streaming) items[i] = { ...it, streaming: false };
              if (it.type === "command" && it.running) items[i] = { ...it, running: false };
            }
            return { status: "done" };
          });
          finishRun();
          break;
        case "error":
          patchAssistant(e.runId, (items) => {
            for (let i = 0; i < items.length; i++) {
              const it = items[i];
              if (it.type === "text" && it.streaming) items[i] = { ...it, streaming: false };
              if (it.type === "command" && it.running) items[i] = { ...it, running: false };
            }
            items.push({ type: "error", message: e.message });
            return { status: "error" };
          });
          finishRun();
          break;
      }
    },
    [patchAssistant],
  );

  const send = useCallback(async (spaceDir: string, prompt: string, selection: SelectionSnapshot, refs: TurnRef[], options: AgentOptions) => {
    if (pendingRef.current) return;
    pendingRef.current = true;
    runIdRef.current = null;
    setRunning(true);
    const turn = { id: nid(), role: "user" as const, text: prompt, refs };
    channel.current?.postMessage({ kind: "prompt", turn } satisfies ChatMessage);
    setTurns((prev) => [...prev, turn, { id: nid(), role: "assistant", runId: null, items: [], status: "running" }]);
    try {
      const res = await api.runAgent(spaceDir, prompt, threadRef.current, selection, options);
      if (pendingRef.current && !runIdRef.current) {
        runIdRef.current = res.runId;
        setRunId(res.runId);
        setTurns((prev) => prev.map((t) => (t.role === "assistant" && t.runId === null && t.status === "running" ? { ...t, runId: res.runId } : t)));
      }
    } catch (err) {
      setTurns((prev) =>
        prev.map((t) =>
          t.role === "assistant" && t.status === "running" && (t.runId === null || t.runId === runIdRef.current)
            ? { ...t, status: "error", items: [...t.items, { type: "error", message: errorText(err) }] }
            : t,
        ),
      );
      finishRun();
    }
  }, []);

  const cancel = useCallback(async () => {
    const rid = runIdRef.current;
    if (!rid) return;
    try {
      await api.cancelAgent(rid);
      // Safety net: if the backend never emits finished/error after cancel, unblock the composer.
      window.setTimeout(() => {
        if (runIdRef.current !== rid) return;
        patchAssistant(rid, (items) => {
          items.push({ type: "error", message: "중단했습니다" });
          return { status: "error" };
        });
        finishRun();
      }, 4000);
    } catch (err) {
      patchAssistant(rid, (items) => {
        items.push({ type: "error", message: errorText(err) });
        return {};
      });
    }
  }, [patchAssistant]);

  // IPC streams output but omits prompts and prior turns. Keep those in memory
  // across the two webviews, without persisting chat or duplicating stream events.
  const latest = useRef({ turns, threadId, runId, running });
  latest.current = { turns, threadId, runId, running };
  useEffect(() => {
    if (!isTauri || !spaceDir || typeof BroadcastChannel === "undefined") return;
    const bus = new BroadcastChannel("sietch.agent." + spaceDir);
    channel.current = bus;
    bus.onmessage = ({ data }: MessageEvent<ChatMessage>) => {
      switch (data.kind) {
        case "request":
          if (!detached) bus.postMessage({ kind: "snapshot", ...latest.current } satisfies ChatMessage);
          break;
        case "snapshot":
          if (!detached) return;
          setTurns(data.turns);
          setThread(data.threadId);
          runIdRef.current = data.runId;
          pendingRef.current = data.running;
          setRunId(data.runId);
          setRunning(data.running);
          break;
        case "prompt":
          setTurns((prev) => {
            const last = prev.at(-1);
            // started can arrive before its prompt via the other transport.
            if (last?.role === "assistant" && last.status === "running") return [...prev.slice(0, -1), data.turn, last];
            return [...prev, data.turn];
          });
          break;
        case "reset":
          finishRun();
          setThread(undefined);
          setTurns([]);
      }
    };
    if (detached) bus.postMessage({ kind: "request" } satisfies ChatMessage);
    return () => {
      bus.close();
      channel.current = null;
    };
  }, [spaceDir, detached]);

  const reset = useCallback(() => {
    channel.current?.postMessage({ kind: "reset" } satisfies ChatMessage);
    const rid = runIdRef.current;
    if (rid) void api.cancelAgent(rid).catch(() => {});
    finishRun();
    setThread(undefined);
    setTurns([]);
  }, []);

  return { turns, threadId, runId, running, send, cancel, reset, handleEvent };
}
