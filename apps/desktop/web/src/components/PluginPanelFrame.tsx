import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { errorText, onGpuBusy, onPanelSnapshotRequest, onPluginDocChanged, onPluginProgress } from "../api";
import type { ArtifactRecipe, CanvasArtifact, PluginDocSnapshot, PluginInfo, PluginPanelSessionInfo, PluginPanelSpec, SelectionSnapshot, SpaceBoard } from "../types";
import type { QuickGenerateRequest } from "./canvas/QuickPopover";
import { markJobCancelling } from "../lib/activity";
import { registerDropTarget, useArtifactDrag } from "../lib/artifactDrag";
import { useTheme } from "../lib/theme";
import { useHostApi } from "../lib/useHostApi";

/** A request to reopen a source document, or the settings a card was made with. Each request object is delivered once. */
export interface OpenDocRequest {
  path?: string;
  artifactId?: string;
}

interface Props {
  /** False while the tile is covered by a zoomed neighbour. */
  visible?: boolean;
  openDoc?: OpenDocRequest;
  onDocOpened?: (request: OpenDocRequest) => void;
  panel: PluginPanelSpec;
  plugin: PluginInfo;
  plugins: PluginInfo[];
  board: SpaceBoard;
  selection: SelectionSnapshot;
  theme: string;
  generate: (req: QuickGenerateRequest) => Promise<CanvasArtifact | void>;
  focusArtifact: (id: string) => void;
  toast: (message: string, kind: "info" | "error") => void;
}

// Tracked for the lifetime of the window so a panel opened mid-generation starts throttled.
let gpuBusyNow = false;
void onGpuBusy(event => { gpuBusyNow = event.busy; }).catch(() => {});

export function useGpuBusy() {
  const [busy, setBusy] = useState(gpuBusyNow);
  useEffect(() => {
    let live = true;
    const off = onGpuBusy(event => { if (live) setBusy(event.busy); });
    setBusy(gpuBusyNow);
    return () => {
      live = false;
      void off.then(stop => stop());
    };
  }, []);
  return busy;
}

/** The address of a plugin page after `seq` reloads. A blob URL takes no query and is new every time anyway. */
export function reloadUrl(src: string, seq = 0) {
  if (!seq || src.startsWith("blob:")) return src;
  const url = new URL(src);
  url.searchParams.set("rev", String(seq));
  return url.href;
}

/** Repeats an app shortcut that was pressed inside a plugin page. */
export function forwardShortcut(frame: HTMLIFrameElement | null, msg: Record<string, unknown>) {
  const palette = (msg.ctrlKey || msg.metaKey) && msg.code === "KeyK";
  if ((msg.altKey !== true && !palette) || typeof msg.key !== "string") return;
  const { key } = msg;
  // Focus inside an iframe is invisible to the dock. Mark this tile focused before the shortcut runs.
  frame?.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
  setTimeout(() => window.dispatchEvent(new KeyboardEvent("keydown", {
    key, code: String(msg.code ?? ""), altKey: !!msg.altKey, shiftKey: !!msg.shiftKey, ctrlKey: !!msg.ctrlKey,
    metaKey: !!msg.metaKey, bubbles: true, cancelable: true,
  })));
}

function text(value: unknown, message: string): string {
  if (typeof value !== "string" || !value.trim()) throw new Error(message);
  return value;
}

// Configuration can hold credentials and local paths.
export function publicPlugin({ config, path, settingsSchema, ...info }: PluginInfo) {
  return info;
}

function storageScope(value: unknown) {
  if (value === undefined || value === "space" || value === "global") return value;
  throw new Error("저장소 범위를 확인하세요.");
}

/** How a card was made, as far as plugin pages may know. */
export function publicRecipe(r?: ArtifactRecipe) {
  return r && {
    pluginId: r.pluginId, model: r.model, prompt: r.prompt, seed: r.seed, steps: r.steps, cfg: r.cfg,
    checkpoint: r.checkpoint, loras: r.loras, method: r.method, metadata: r.metadata, params: r.params,
  };
}

/** Canvas items as panels see them, in the given order. Ids no longer on the board are skipped. */
function panelArtifacts(ids: string[], board: SpaceBoard, session: PluginPanelSessionInfo | null) {
  return ids.flatMap(id => {
    const a = board.artifacts.find(item => item.id === id);
    if (!a) return [];
    return [{
      id, label: a.label, mediaKind: a.mediaKind, width: a.width, height: a.height, maskForId: a.maskForId,
      mimeType: a.mimeType,
      mediaUrl: session ? `${session.mediaBaseUrl}/${encodeURIComponent(id)}?space=${encodeURIComponent(board.spaceDir)}` : undefined,
      recipe: publicRecipe(a.recipe),
    }];
  });
}

/** A docked tile floats its titlebar over the frame. A pop-out window has its own bar above it. */
const HEADER_INSET = new URLSearchParams(window.location.search).has("popout") ? "0px" : "34px";

export function themeVariables(theme: string) {
  const style = getComputedStyle(document.documentElement);
  const vars: Record<string, string> = {};
  for (const key of Array.from(style)) {
    if (key.startsWith("--mx-radius-") || key.startsWith("--radius-")) {
      vars[key] = style.getPropertyValue(key).trim();
    }
    if (!key.startsWith("--color-")) continue;
    const name = key.slice("--color-".length);
    const prefix = name.startsWith("fg") ? "text-" : name.startsWith("line") ? "border-" :
      /^(band|sheet|base|layer-|hover|pressed|composer|deep|stage)/.test(name) ? "bg-" : "";
    vars[key] = vars["--" + prefix + name] = style.getPropertyValue(key).trim();
  }
  vars["--font-sans"] = style.fontFamily;
  vars["--font-mono"] = style.getPropertyValue("--font-mono").trim() ||
    "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace";
  vars["--bg-panel-glass"] = style.getPropertyValue("--bg-panel-glass").trim() ||
    vars["--color-sheet"] || vars["--color-band"];
  vars["--host-header-inset"] = HEADER_INSET;
  // Both glass themes use dark surfaces and light ink in index.css.
  vars["--is-light"] = theme === "light" ? "1" : "0";
  return vars;
}

export function PluginPanelFrame({ panel, plugin, plugins, board, selection, theme, generate, focusArtifact, toast, visible = true, openDoc, onDocOpened }: Props) {
  const api = useHostApi();
  const themeSettings = useTheme();
  const peerMap = useMemo(() => new Map(plugins
    .filter(p => p.enabled && p.id !== plugin.id && panel.peerPlugins?.includes(p.id))
    .map(p => [p.id, p])), [plugins, plugin.id, panel.peerPlugins]);
  const frame = useRef<HTMLIFrameElement>(null);
  const [url, setUrl] = useState("");
  const [session, setSession] = useState<PluginPanelSessionInfo | null>(null);
  const gpuBusy = useGpuBusy();
  const [shown, setShown] = useState(!document.hidden);
  const [docPath, setDocPath] = useState<string>();
  const activeDocPath = openDoc?.path ?? docPath;
  const [ready, setReady] = useState(0);
  const [error, setError] = useState("");
  const root = useRef<HTMLDivElement>(null);
  /** Set by the panel itself with `sietch:dropSupport`. */
  const [takesArtifacts, setTakesArtifacts] = useState(false);
  const droppable = takesArtifacts && ready > 0 && visible;
  const artifactDrag = useArtifactDrag();
  const origin = url && new URL(url).origin;

  const reloadSeq = plugin.reloadSeq ?? 0;
  // Runs again after a plugin reload. The same iframe then loads the new page, so the tile stays as it is.
  useEffect(() => {
    let live = true;
    void api.getPluginPanelSession(plugin.id, panel.panelId).catch(() => null).then(async info => {
      const src = info?.panelUrl ?? await api.getPluginPanelUrl(plugin.id, panel.panelId);
      if (!live) return;
      setSession(info);
      setUrl(reloadUrl(src, reloadSeq));
      setReady(0);
      setTakesArtifacts(false);
      setError("");
    }).catch(e => { if (live) setError(errorText(e)); });
    return () => { live = false; };
  }, [plugin.id, panel.panelId, reloadSeq]);

  useEffect(() => {
    void api.watchSpaceDocs(board.spaceDir).catch(e => console.warn("Document watcher unavailable:", errorText(e)));
  }, [board.spaceDir]);

  useEffect(() => {
    const sync = () => setShown(!document.hidden);
    sync();
    document.addEventListener("visibilitychange", sync);
    return () => document.removeEventListener("visibilitychange", sync);
  }, []);

  useEffect(() => {
    if (!url || ready) return;
    const timer = setTimeout(() => setError("패널에서 응답이 없습니다."), 15000);
    return () => clearTimeout(timer);
  }, [url, ready]);

  useEffect(() => {
    if (!ready) return;
    frame.current?.contentWindow?.postMessage({
      type: "sietch:context", sdkVersion: 2, spaceDir: board.spaceDir, spaceTitle: board.title,
      localOnly: !!board.localOnly, theme, cssVars: themeVariables(theme),
      plugin: publicPlugin(plugin), peers: Array.from(peerMap.values(), publicPlugin), selection: panelArtifacts(selection.artifactIds, board, session),
      urls: session ? { mediaBaseUrl: session.mediaBaseUrl, commitUrl: session.commitUrl, snapshotUrl: session.snapshotUrl } : undefined,
      activeDocPath, gpuBusy,
    }, origin);
  }, [ready, board, theme, themeSettings, plugin, peerMap, selection, origin, session, activeDocPath, gpuBusy]);

  useEffect(() => {
    if (!droppable || !root.current) return;
    return registerDropTarget(root.current, ids => {
      const artifacts = panelArtifacts(ids, board, session);
      if (artifacts.length) frame.current?.contentWindow?.postMessage({ type: "sietch:dropArtifacts", artifacts }, origin);
    });
  }, [droppable, board, session, origin]);

  // Declared after the context effect so a freshly opened panel receives its context first.
  useEffect(() => {
    if (!ready || !openDoc) return;
    if (openDoc.path || openDoc.artifactId)
      frame.current?.contentWindow?.postMessage({ type: "sietch:openDoc", path: openDoc.path, artifactId: openDoc.artifactId }, origin);
    if (openDoc.path) setDocPath(openDoc.path);
    onDocOpened?.(openDoc);
  }, [ready, openDoc, origin]);

  useEffect(() => {
    if (!ready) return;
    frame.current?.contentWindow?.postMessage({ type: "sietch:lifecycle", visible: shown && visible, gpuBusy }, origin);
  }, [ready, origin, shown, visible, gpuBusy]);

  useEffect(() => {
    if (!origin) return;
    const post = (message: unknown) => frame.current?.contentWindow?.postMessage(message, origin);
    const listeners = [
      onPluginDocChanged(event => {
        if (event.spaceDir !== board.spaceDir || event.pluginId !== plugin.id) return;
        const doc: PluginDocSnapshot = {
          pluginId: event.pluginId, path: event.path, content: event.content, revision: event.revision,
          modifiedAt: new Date().toISOString(),
        };
        post({ type: "sietch:docChanged", doc });
      }),
      onPanelSnapshotRequest(event => {
        if (event.spaceDir === board.spaceDir && event.pluginId === plugin.id && event.panelId === panel.panelId)
          post({ type: "sietch:snapshotRequest", requestId: event.requestId });
      }),
    ];
    return () => listeners.forEach(off => void off.then(stop => stop()));
  }, [origin, plugin.id, panel.panelId, board.spaceDir]);

  useEffect(() => {
    if (!origin) return;
    const off = onPluginProgress(event => {
      if ((event.pluginId === plugin.id || peerMap.has(event.pluginId)) && (!event.spaceDir || event.spaceDir === board.spaceDir))
        frame.current?.contentWindow?.postMessage({ type: "sietch:progress", event }, origin);
    });
    return () => { void off.then(stop => stop()); };
  }, [origin, plugin.id, peerMap, board.spaceDir]);

  useLayoutEffect(() => {
    if (!origin) return;
    function resolveTargetPlugin(requestedId?: unknown): PluginInfo {
      if (requestedId == null || requestedId === "" || requestedId === plugin.id) return plugin;
      const target = typeof requestedId === "string" && peerMap.get(requestedId);
      if (!target) throw new Error("허용되지 않은 플러그인 요청입니다.");
      return target;
    }
    async function receive(event: MessageEvent) {
      const source = frame.current?.contentWindow;
      if (!source || event.source !== source || event.origin !== origin) return;
      const msg = event.data;
      if (!msg || typeof msg !== "object") return;
      if (msg.type === "sietch:ready") { setReady(n => n + 1); setTakesArtifacts(false); setError(""); return; }
      if (msg.type === "sietch:dropSupport") return setTakesArtifacts(msg.artifacts === true);
      if (msg.type === "sietch:focusArtifact" && typeof msg.artifactId === "string") return focusArtifact(msg.artifactId);
      if (msg.type === "sietch:toast" && typeof msg.message === "string") return toast(msg.message, msg.kind === "error" ? "error" : "info");
      if (msg.type === "sietch:diagnostics") {
        void api.reportPanelDiagnostics({
          spaceDir: board.spaceDir, pluginId: plugin.id, panelId: panel.panelId, ok: msg.ok === true,
          docPath: typeof msg.docPath === "string" ? msg.docPath : undefined,
          errors: Array.isArray(msg.errors) ? msg.errors.map(String) : [],
          fps: Number.isFinite(msg.fps) ? msg.fps : undefined,
          uniforms: msg.uniforms && typeof msg.uniforms === "object" ? msg.uniforms : undefined,
        }).catch(e => console.warn("Panel diagnostics failed:", errorText(e)));
        return;
      }
      if (msg.type === "sietch:keydown") return forwardShortcut(frame.current, msg);
      const page = frame.current?.src;
      // A reloaded page counts its requests from the start again, so an answer to the old page must not reach it.
      const reply = (answer: object) => {
        if (frame.current?.src === page) source.postMessage({ type: "sietch:response", requestId: msg.requestId, ...answer }, origin);
      };
      try {
        let result: unknown;
        if (msg.type === "sietch:action") {
          const target = resolveTargetPlugin(msg.pluginId);
          if (typeof msg.action !== "string") throw new Error("잘못된 액션입니다.");
          result = await api.invokePluginAction(target.id, msg.action, msg.params ?? {}, board.spaceDir);
        } else if (msg.type === "sietch:cancel") {
          const target = resolveTargetPlugin(msg.pluginId);
          if (typeof msg.jobId !== "string" || !msg.jobId.trim()) throw new Error("작업 ID를 확인하세요.");
          // Marked first: the generation can reject before this call returns.
          markJobCancelling(msg.jobId);
          try {
            await api.cancelPluginJob(target.id, msg.jobId);
          } catch (e) {
            markJobCancelling(msg.jobId, false);
            throw e;
          }
          result = { cancelled: true };
        } else if (msg.type === "sietch:generate") {
          const target = resolveTargetPlugin(msg.pluginId);
          if (typeof msg.prompt !== "string" || !target.generators.some(g => g.generatorId === msg.generatorId))
            throw new Error("생성 요청을 확인하세요.");
          const jobId = crypto.randomUUID();
          source.postMessage({
            type: "sietch:progress",
            event: { pluginId: target.id, jobId, stage: "queued", message: "생성 요청됨" },
          }, origin);
          let artifact: CanvasArtifact | void;
          try {
            artifact = await generate({ jobId, modelId: target.id + ":" + msg.generatorId, pluginId: target.id,
              prompt: msg.prompt, params: msg.params, referenceIds: msg.referenceIds ?? [] });
          } catch (e) {
            return reply({ ok: false, error: errorText(e), toasted: true });
          }
          result = { jobId, artifactId: artifact?.id };
        } else if (msg.type === "sietch:storageGet") {
          const values = await api.getPanelStorage(board.spaceDir, plugin.id, storageScope(msg.scope));
          result = msg.key === undefined ? values : values[text(msg.key, "저장소 키를 확인하세요.")] ?? null;
        } else if (msg.type === "sietch:storageSet") {
          await api.setPanelStorage(board.spaceDir, plugin.id, text(msg.key, "저장소 키를 확인하세요."), msg.value ?? null, storageScope(msg.scope));
          result = { ok: true };
        } else if (msg.type === "sietch:docList") {
          result = await api.listPluginDocs(board.spaceDir, plugin.id);
        } else if (msg.type === "sietch:docRead") {
          result = await api.readPluginDoc(board.spaceDir, plugin.id, text(msg.path, "문서 경로를 확인하세요."));
        } else if (msg.type === "sietch:docWrite") {
          if (typeof msg.content !== "string") throw new Error("문서 내용을 확인하세요.");
          result = await api.writePluginDoc(board.spaceDir, plugin.id, text(msg.path, "문서 경로를 확인하세요."), msg.content,
            typeof msg.expectedRevision === "string" ? msg.expectedRevision : undefined);
        } else return;
        reply({ ok: true, result });
      } catch (e) {
        reply({ ok: false, error: errorText(e) });
      }
    }
    window.addEventListener("message", receive);
    return () => window.removeEventListener("message", receive);
  }, [origin, plugin, peerMap, panel.panelId, board.spaceDir, generate, focusArtifact, toast]);

  return <div ref={root} data-artifact-drop-target={droppable ? "" : undefined} className="plugin-frame relative h-full bg-sheet">
    {url && <iframe ref={frame} title={panel.title} src={url} referrerPolicy="origin" allow="microphone; fullscreen" allowFullScreen sandbox="allow-scripts allow-forms allow-same-origin allow-popups allow-popups-to-escape-sandbox"
      className={`block size-full border-0 bg-transparent outline-none focus:outline-none ${ready ? "" : "opacity-0"} ${
        // The frame would swallow the pointer events the canvas drag depends on.
        artifactDrag ? "pointer-events-none" : ""}`} />}
    {droppable && artifactDrag?.over === root.current && <div className="pointer-events-none absolute inset-0 z-10 grid place-items-center bg-scrim">
      <div className="absolute inset-2 rounded-[8px] border border-dashed border-accent" />
      <span className="floating-pill px-3 text-[12px]">여기에 놓아 참조 이미지 추가</span>
    </div>}
    {!ready && <div role="status" className="absolute inset-0 grid place-items-center text-xs text-fg-muted">
      {error || "패널 준비 중…"}
    </div>}
  </div>;
}
