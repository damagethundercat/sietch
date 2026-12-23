import { useEffect, useSyncExternalStore } from "react";
import { api, errorText, onAgentEvent, onBoardChanged, onGpuBusy, onPluginProgress } from "../api";
import { IMAGE_MODELS, type CanvasArtifact, type PluginInfo } from "../types";

/** Live generation jobs of this app: plugin jobs, cloud requests and generations run by agents. */

export type ActivitySource = "local" | "cloud";

export interface ActivityJob {
  id: string;
  spaceDir: string;
  source: ActivitySource;
  /** Display name when known. Plugin jobs fall back to their plugin's name. */
  modelLabel?: string;
  prompt?: string;
  pluginId?: string;
  jobId?: string;
  runId?: string;
  stage?: string;
  message?: string;
  percent?: number;
  startedAt: number;
  cancelling?: boolean;
  /** Who reports the end: the caller, an agent run, or nobody (then it is inferred from other events). */
  owner: "caller" | "run" | "none";
}

export interface ActivityState {
  jobs: ActivityJob[];
  gpu: { busy: boolean; pluginId?: string };
}

/** Grace period between a plugin's last word and the artifact landing on the board. */
const SETTLE_MS = 4000;
/** A job nobody owns is dropped after this long without news. */
const STALE_MS = 10 * 60_000;
const MAX_ENDED = 200;

let state: ActivityState = { jobs: [], gpu: { busy: false } };
const listeners = new Set<() => void>();
const timers = new Map<string, number>();
/** Ids of finished jobs, so a late progress event cannot bring one back. */
const ended = new Set<string>();

function publish(next: Partial<ActivityState>) {
  state = { ...state, ...next };
  listeners.forEach((fn) => fn());
}
const patch = (id: string, change: Partial<ActivityJob>) =>
  publish({ jobs: state.jobs.map((j) => (j.id === id ? { ...j, ...change } : j)) });

function remember(id: string) {
  ended.add(id);
  if (ended.size > MAX_ENDED) ended.delete(ended.values().next().value!);
}
function expire(id: string, ms: number) {
  clearTimeout(timers.get(id));
  timers.set(id, window.setTimeout(() => end(id), ms));
}
function start(job: ActivityJob) {
  if (state.jobs.some((j) => j.id === job.id)) return;
  publish({ jobs: [...state.jobs, job] });
}
function end(id: string) {
  clearTimeout(timers.get(id));
  timers.delete(id);
  remember(id);
  const job = state.jobs.find((j) => j.id === id);
  if (!job) return;
  if (job.jobId) remember(job.jobId);
  publish({ jobs: state.jobs.filter((j) => j !== job) });
}

// ------------------------------------------------------------------ generations started in this app

/** Other windows (a popped-out canvas) run their own requests, so starts and ends are shared. */
const bus = typeof BroadcastChannel === "undefined" ? undefined : new BroadcastChannel("sietch.activity");
const own = new Set<string>();
bus?.addEventListener("message", ({ data }: MessageEvent<{ start?: ActivityJob; end?: string }>) => {
  if (data.start) start(data.start);
  if (data.end) end(data.end);
});
if (typeof window !== "undefined") window.addEventListener("pagehide", () => own.forEach((id) => bus?.postMessage({ end: id })));

export function trackGenerationStart(req: { spaceDir: string; modelId: string; prompt: string; pluginId?: string; jobId?: string }): string {
  const pluginId = req.pluginId ?? (req.modelId.includes(":") ? req.modelId.split(":")[0] : undefined);
  const job: ActivityJob = {
    id: req.jobId ?? crypto.randomUUID(),
    spaceDir: req.spaceDir,
    source: pluginId ? "local" : "cloud",
    modelLabel: pluginId ? undefined : cloudLabel(req.modelId),
    prompt: req.prompt,
    pluginId,
    jobId: req.jobId,
    startedAt: Date.now(),
    owner: "caller",
  };
  own.add(job.id);
  start(job);
  bus?.postMessage({ start: job });
  return job.id;
}

export function trackGenerationEnd(id: string) {
  own.delete(id);
  end(id);
  bus?.postMessage({ end: id });
}

export const isCancelling = (id: string) => !!state.jobs.find((j) => j.id === id)?.cancelling;

export async function cancelActivity({ id, pluginId, jobId, owner }: ActivityJob) {
  if (!pluginId || !jobId || isCancelling(id)) return;
  patch(id, { cancelling: true });
  try {
    await api.cancelPluginJob(pluginId, jobId);
    if (owner === "none") end(id);
  } catch (err) {
    patch(id, { cancelling: false });
    throw err;
  }
}

// ------------------------------------------------------------------ host events

const warn = (err: unknown) => console.warn("[sietch] activity listener failed:", errorText(err));

void onPluginProgress((e) => {
  // Plugin-wide notices such as "recipes_changed" carry no job.
  if (!e.jobId) return;
  let job = state.jobs.find((j) => j.jobId === e.jobId || j.id === e.jobId || (!!e.pendingId && j.id === e.pendingId));
  if (!job) {
    if (ended.has(e.jobId) || (e.pendingId && ended.has(e.pendingId))) return;
    job = {
      id: e.pendingId ?? e.jobId, spaceDir: e.spaceDir, source: "local", runId: e.runId,
      startedAt: Date.now(), owner: e.pendingId && e.runId ? "run" : "none",
    };
    start(job);
  }
  patch(job.id, {
    source: "local",
    pluginId: e.pluginId,
    jobId: e.jobId,
    stage: e.stage ?? job.stage,
    // Bare numbers (a seed, a counter) say nothing on their own.
    message: e.message && !/^[\d.\s]+$/.test(e.message) ? e.message : job.message,
    percent: e.percent ?? job.percent,
  });
  if (e.stage === "error" || e.stage === "cancelled") {
    if (job.owner === "none") end(job.id);
  } else if (job.owner === "none") expire(job.id, e.stage === "done" ? SETTLE_MS : STALE_MS);
}).catch(warn);

void onGpuBusy((e) => {
  const previous = state.gpu;
  publish({ gpu: { busy: e.busy, pluginId: e.busy ? e.ownerPluginId : undefined } });
  if (e.busy || !previous.pluginId) return;
  // The plugin let go of the GPU: jobs nobody reports on are over, even when they failed silently.
  for (const j of state.jobs) if (j.owner === "none" && j.pluginId === previous.pluginId) expire(j.id, SETTLE_MS);
}).catch(warn);

void onAgentEvent((e) => {
  switch (e.kind) {
    case "artifact_pending":
      if (ended.has(e.pendingId)) return;
      return start({
        id: e.pendingId, spaceDir: e.spaceDir, runId: e.runId, prompt: e.label, startedAt: Date.now(), owner: "run",
        source: isCloudName(e.method) ? "cloud" : "local", modelLabel: cleanMethod(e.method),
      });
    case "artifact_pending_done":
      return end(e.pendingId);
    case "artifact_committed":
      if (e.pendingId) end(e.pendingId);
      return settle([e.artifact]);
    case "finished":
    case "error":
      for (const j of state.jobs) if (j.owner === "run" && j.runId === e.runId) end(j.id);
  }
}).catch(warn);

void onBoardChanged((b) => settle(b.artifacts)).catch(warn);

function settle(artifacts: CanvasArtifact[]) {
  for (const j of state.jobs)
    if (j.owner === "none" && j.jobId && artifacts.some((a) => a.recipe?.jobId === j.jobId)) end(j.id);
}

// ------------------------------------------------------------------ hooks

function subscribe(fn: () => void) {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}
export const useActivity = () => useSyncExternalStore(subscribe, () => state);
/** Rerenders only when the first job starts or the last one ends. */
export const useActivityRunning = () => useSyncExternalStore(subscribe, () => state.jobs.length > 0);

/** Current time, refreshed every half minute for relative labels. */
let now = Date.now();
export function useNow() {
  const value = useSyncExternalStore(subscribe, () => now);
  useEffect(() => {
    const tick = () => {
      now = Date.now();
      listeners.forEach((fn) => fn());
    };
    tick();
    const timer = setInterval(tick, 30_000);
    return () => clearInterval(timer);
  }, []);
  return value;
}

// ------------------------------------------------------------------ naming

const isCloudName = (name?: string) => !!name && /^API\b|nano banana|gpt[ -]image|gemini|^AGY\b/i.test(name);
const cloudLabel = (modelId: string) => IMAGE_MODELS.find((m) => m.id === modelId)?.label ?? modelId;
/** `API · Nano Banana 3` → `Nano Banana 3`. Raw ids such as `blender-stage:still` are not names. */
function cleanMethod(method?: string) {
  const name = method?.replace(/^(API|Local|로컬|클라우드)\s*·\s*/i, "").trim();
  return name && !/^[\w-]+:[\w-]+$/.test(name) ? name : undefined;
}
export const pluginName = (id: string | undefined, plugins: PluginInfo[]) => plugins.find((p) => p.id === id)?.name ?? id;

export interface Generation {
  id: string;
  artifact: CanvasArtifact;
  count: number;
  source: ActivitySource;
  name: string;
  prompt: string;
  createdAt: string;
}

/** Generated media of a board, newest first. Outputs of one job share a row; edits made from them do not. */
export function recentGenerations(artifacts: CanvasArtifact[], plugins: PluginInfo[]): Generation[] {
  const jobOf = new Map(artifacts.map((a) => [a.id, a.recipe?.jobId]));
  const groups = new Map<string, CanvasArtifact[]>();
  for (const a of artifacts) {
    const r = a.recipe;
    // Imports carry an empty recipe.
    if (!r || a.mediaKind === "mask" || !(r.createdBy === "agent" || r.model || r.method || r.pluginId || r.jobId)) continue;
    // Files derived from an output inherit its job id.
    const key = r.jobId && !a.parentIds.some((id) => jobOf.get(id) === r.jobId) ? `job:${r.jobId}` : a.id;
    const group = groups.get(key);
    if (group) group.push(a);
    else groups.set(key, [a]);
  }
  return [...groups]
    .map(([id, group]) => {
      const index = (a: CanvasArtifact) => Number(a.recipe?.metadata?.batchIndex ?? 0);
      const artifact = group.reduce((first, a) => (index(a) < index(first) ? a : first));
      const r = artifact.recipe!;
      const cloud = !r.pluginId && !r.provider?.startsWith("plugin:") && (isCloudName(r.method) || isCloudName(r.model));
      const source: ActivitySource = cloud ? "cloud" : "local";
      const engine = cleanMethod(r.method) ?? pluginName(r.pluginId, plugins) ?? (r.model ? cloudLabel(r.model) : "에이전트 작업");
      const recipe = r.metadata?.recipe;
      const name = typeof recipe === "string" && recipe && !engine.includes(recipe) ? `${engine} · ${recipe}` : engine;
      const createdAt = group.reduce((latest, a) => (a.createdAt > latest ? a.createdAt : latest), artifact.createdAt);
      return { id, artifact, count: group.length, source, name, createdAt, prompt: r.prompt || r.summary || artifact.label || artifact.filename };
    })
    .sort((a, b) => b.createdAt.localeCompare(a.createdAt));
}
