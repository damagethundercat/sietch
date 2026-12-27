import { useEffect, useSyncExternalStore } from "react";
import { api, errorText, getActiveHostId, onActiveHostChanged, onAgentEvent, onBoardChanged, onGpuBusy, onPluginProgress } from "../api";
import { IMAGE_MODELS, type CanvasArtifact, type PluginInfo } from "../types";

/** Live generation jobs of this app: plugin jobs, cloud requests and generations run by agents. */

export type ActivitySource = "local" | "cloud";

export interface ActivityJob {
  id: string;
  spaceDir: string;
  source: ActivitySource;
  /** Display name when known. Plugin jobs fall back to their plugin's name. */
  modelLabel?: string;
  /** Recipe a plugin job runs, shown after the engine's name. */
  recipe?: string;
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
bus?.addEventListener("message", ({ data }: MessageEvent<{ start?: ActivityJob; hostId?: string; end?: string }>) => {
  if (data.start && data.hostId === getActiveHostId()) start(data.start);
  if (data.end) end(data.end);
});
if (typeof window !== "undefined") window.addEventListener("pagehide", () => own.forEach((id) => bus?.postMessage({ end: id })));

export function trackGenerationStart(req: {
  spaceDir: string; modelId: string; prompt: string; pluginId?: string; jobId?: string; params?: Record<string, unknown>;
}): string {
  const pluginId = req.pluginId ?? (req.modelId.includes(":") ? req.modelId.split(":")[0] : undefined);
  const recipe = req.params?.recipe;
  const job: ActivityJob = {
    id: req.jobId ?? crypto.randomUUID(),
    spaceDir: req.spaceDir,
    source: pluginId ? "local" : "cloud",
    modelLabel: pluginId ? undefined : cloudLabel(req.modelId),
    recipe: typeof recipe === "string" && recipe.trim() ? recipe.trim() : undefined,
    prompt: req.prompt,
    pluginId,
    jobId: req.jobId,
    startedAt: Date.now(),
    owner: "caller",
  };
  own.add(job.id);
  start(job);
  bus?.postMessage({ start: job, hostId: getActiveHostId() });
  return job.id;
}

export function trackGenerationEnd(id: string) {
  own.delete(id);
  end(id);
  bus?.postMessage({ end: id });
}

export const isCancelling = (id: string) => !!state.jobs.find((j) => j.id === id)?.cancelling;

/** Marks a job as being cancelled, or takes the mark back when the request to cancel failed. */
export function markJobCancelling(jobId: string, cancelling = true) {
  const job = state.jobs.find((j) => j.jobId === jobId || j.id === jobId);
  if (job && !!job.cancelling !== cancelling) patch(job.id, { cancelling });
}

/** True for the errors a cancelled job rejects with, not for a cancel request that failed. */
export function isCancelError(err: unknown) {
  const text = errorText(err).trim();
  return /^(?:.*:\s*)?(?:(?:job|run) )?cancell?ed\.?$/i.test(text) || /취소(?:했습니다|되었습니다|됐습니다|됨)?\.?$/.test(text);
}

const isPluginJob = (job: ActivityJob) => !!job.pluginId && !!job.jobId;
/** Work an agent does itself has no job to stop, so cancelling it stops the agent's run. */
export const cancelsRun = (job: ActivityJob) => !isPluginJob(job) && job.owner === "run" && !!job.runId;
export const canCancel = (job: ActivityJob) => isPluginJob(job) || cancelsRun(job);

async function cancelRun(runId: string) {
  const mark = (cancelling: boolean) =>
    publish({ jobs: state.jobs.map((j) => (j.owner === "run" && j.runId === runId ? { ...j, cancelling } : j)) });
  mark(true);
  try {
    await api.cancelAgent(runId);
    endRun(runId);
  } catch (err) {
    mark(false);
    throw err;
  }
}

export async function cancelActivity(job: ActivityJob) {
  const { id, pluginId, jobId, owner } = job;
  if (isCancelling(id)) return;
  if (cancelsRun(job)) return cancelRun(job.runId!);
  if (!pluginId || !jobId) return;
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

// Jobs of the previous host go on, but nothing here would hear them end.
onActiveHostChanged(() => {
  timers.forEach((timer) => clearTimeout(timer));
  timers.clear();
  publish({ jobs: [], gpu: { busy: false } });
});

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
    ...mergeProgress(job, e),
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

function endRun(runId: string) {
  for (const j of state.jobs) if (j.owner === "run" && j.runId === runId) end(j.id);
}

void onAgentEvent((e) => {
  switch (e.kind) {
    case "artifact_pending": {
      if (ended.has(e.pendingId)) return;
      const named = { prompt: e.label, modelLabel: cleanMethod(e.method) };
      // `/generate` reports a plugin's job here and as plugin progress. Both carry the pending id, so they
      // share a row whichever comes first. A run id alone is no match: one run can have several jobs going.
      if (state.jobs.some((j) => j.id === e.pendingId)) return patch(e.pendingId, named);
      return start({
        id: e.pendingId, spaceDir: e.spaceDir, runId: e.runId, startedAt: Date.now(), owner: "run",
        source: isCloudName(e.method) ? "cloud" : "local", ...named,
      });
    }
    case "artifact_pending_progress": {
      const job = state.jobs.find((j) => j.id === e.pendingId);
      // A plugin reports its own progress.
      if (job && !job.pluginId) patch(job.id, mergeProgress(job, e));
      return;
    }
    case "artifact_pending_done":
      return end(e.pendingId);
    case "artifact_committed":
      if (e.pendingId) end(e.pendingId);
      return settle([e.artifact]);
    case "finished":
    case "error":
      endRun(e.runId);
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

/** Across all Spaces, including agent jobs before their first plugin progress event. */
export const useLocalGenerationActive = () =>
  useSyncExternalStore(subscribe, () => state.gpu.busy || state.jobs.some((job) => job.source === "local"));

/** Ids of jobs being cancelled (pending ids for an agent's own work), joined with spaces so the value only changes when the set does. */
export const useCancellingJobs = () =>
  useSyncExternalStore(subscribe, () => state.jobs.flatMap((j) => (j.cancelling ? [j.jobId ?? j.id] : [])).join(" "));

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

// ------------------------------------------------------------------ progress wording

export interface ProgressState {
  stage?: string;
  message?: string;
  percent?: number;
}

/** Applies a progress event. A message describes its own stage only, so it never outlives it. */
export function mergeProgress(prev: ProgressState | undefined, e: ProgressState): ProgressState {
  const { stage, message, percent } = prev ?? {};
  // Reports the seed that was used, not a phase of the work.
  if (e.stage === "seed") return { stage, message, percent };
  // Preview frames also arrive while upscaling, so they only name the phase when none that draws is known.
  if (e.stage === "preview" && /^(sampling|upscaling|decoding)$/.test(stage ?? "")) return { stage, message, percent: e.percent ?? percent };
  const next = e.stage || stage;
  // Bare numbers (a node id, a counter) say nothing on their own.
  const said = e.message && !/^[\d.\s]+$/.test(e.message) ? e.message : undefined;
  return { stage: next, message: said ?? (next === stage ? message : undefined), percent: e.percent ?? percent };
}

const STAGE_LABELS: Record<string, string> = {
  preparing: "엔진 준비 중…",
  prepare: "준비 중…",
  starting: "엔진 준비 중…",
  queued: "대기 중…",
  loading: "모델 불러오는 중…",
  encoding: "프롬프트 처리 중…",
  sampling: "샘플링 중…",
  preview: "샘플링 중…",
  upscaling: "업스케일 중…",
  decoding: "디코딩 중…",
  saving: "저장 중…",
  executing: "생성 중…",
  render: "렌더링 중…",
  encode: "영상 인코딩 중…",
  done: "마무리 중…",
};
const HANGUL = /[가-힣]/;

/** What a running job is doing, in Korean. Raw stage ids, node ids and engine output never show. */
export function formatProgressStatus({ stage, message, cancelling }: ProgressState & { cancelling?: boolean }): string {
  if (cancelling) return "취소 중…";
  if (message && HANGUL.test(message)) return message.replace(/^[a-z_-]+\s*·\s*/, "");
  // Video exporters report "encoding" too, and name their encoder.
  const key = stage === "encoding" && /ffmpeg|mp4/i.test(message ?? "") ? "encode" : stage ?? "";
  const label = (Object.hasOwn(STAGE_LABELS, key) && STAGE_LABELS[key]) || (HANGUL.test(key) ? key : "생성 중…");
  // Batches prefix their messages with "[2/4]".
  const batch = message?.match(/^\[\d+\/\d+\]/)?.[0];
  return batch ? `${batch} ${label}` : label;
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

/** `ComfyUI · ANIMA`. With a recipe to show, the engine goes without a generic suffix. */
export function jobName(job: ActivityJob, plugins: PluginInfo[]) {
  const name = job.modelLabel ?? pluginName(job.pluginId, plugins);
  if (!job.recipe || !name) return name ?? job.recipe ?? "생성 작업";
  return `${name.replace(/\s+(?:헤드리스|스튜디오|엔진)$/, "")} · ${job.recipe}`;
}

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
