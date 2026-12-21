import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, errorText, onPluginProgress } from "../api";
import type { PluginInfo, PluginPanelSpec, SelectionSnapshot, SpaceBoard } from "../types";
import type { QuickGenerateRequest } from "./canvas/QuickPopover";

interface Props {
  panel: PluginPanelSpec;
  plugin: PluginInfo;
  board: SpaceBoard;
  selection: SelectionSnapshot;
  theme: string;
  generate: (req: QuickGenerateRequest) => Promise<void>;
  focusArtifact: (id: string) => void;
  toast: (message: string, kind: "info" | "error") => void;
}

function themeVariables() {
  const style = getComputedStyle(document.documentElement);
  const vars: Record<string, string> = {};
  for (const key of Array.from(style)) {
    if (!key.startsWith("--color-")) continue;
    const name = key.slice("--color-".length);
    const prefix = name.startsWith("fg") ? "text-" : name.startsWith("line") ? "border-" :
      /^(band|sheet|base|layer-|hover|pressed|composer|deep|stage)/.test(name) ? "bg-" : "";
    vars[key] = vars["--" + prefix + name] = style.getPropertyValue(key).trim();
  }
  return vars;
}

export function PluginPanelFrame({ panel, plugin, board, selection, theme, generate, focusArtifact, toast }: Props) {
  const frame = useRef<HTMLIFrameElement>(null);
  const [url, setUrl] = useState("");
  const [ready, setReady] = useState(0);
  const [error, setError] = useState("");
  const origin = url && new URL(url).origin;

  useEffect(() => {
    let live = true;
    void api.getPluginPanelUrl(plugin.id, panel.panelId).then(src => {
      if (live) setUrl(src);
    }).catch(e => { if (live) setError(errorText(e)); });
    return () => { live = false; };
  }, [plugin.id, panel.panelId]);

  useEffect(() => {
    if (!url || ready) return;
    const timer = setTimeout(() => setError("패널에서 응답이 없습니다."), 15000);
    return () => clearTimeout(timer);
  }, [url, ready]);

  useEffect(() => {
    if (!ready) return;
    const selected = selection.artifactIds.flatMap(id => {
      const a = board.artifacts.find(item => item.id === id);
      if (!a) return [];
      const r = a.recipe;
      return [{
        id, label: a.label, mediaKind: a.mediaKind, width: a.width, height: a.height, maskForId: a.maskForId,
        recipe: r ? {
          prompt: r.prompt, seed: r.seed, steps: r.steps, cfg: r.cfg,
          checkpoint: r.checkpoint, loras: r.loras, method: r.method, metadata: r.metadata,
        } : undefined,
      }];
    });
    frame.current?.contentWindow?.postMessage({
      type: "sietch:context", spaceDir: board.spaceDir, spaceTitle: board.title,
      localOnly: !!board.localOnly, theme, cssVars: themeVariables(), plugin, selection: selected,
    }, origin);
  }, [ready, board, theme, plugin, selection, origin]);

  useEffect(() => {
    if (!origin) return;
    const off = onPluginProgress(event => {
      if (event.pluginId === plugin.id) frame.current?.contentWindow?.postMessage({ type: "sietch:progress", event }, origin);
    });
    return () => { void off.then(stop => stop()); };
  }, [origin, plugin.id]);

  useLayoutEffect(() => {
    if (!origin) return;
    async function receive(event: MessageEvent) {
      const source = frame.current?.contentWindow;
      if (!source || event.source !== source || event.origin !== origin) return;
      const msg = event.data;
      if (!msg || typeof msg !== "object") return;
      if (msg.type === "sietch:ready") { setReady(n => n + 1); setError(""); return; }
      if (msg.type === "sietch:focusArtifact" && typeof msg.artifactId === "string") return focusArtifact(msg.artifactId);
      if (msg.type === "sietch:toast" && typeof msg.message === "string") return toast(msg.message, msg.kind === "error" ? "error" : "info");
      const response = { type: "sietch:response", requestId: msg.requestId };
      try {
        let result: unknown;
        if (msg.type === "sietch:action") {
          if (typeof msg.action !== "string") throw new Error("잘못된 액션입니다.");
          result = await api.invokePluginAction(plugin.id, msg.action, msg.params ?? {}, board.spaceDir);
        } else if (msg.type === "sietch:cancel") {
          if (typeof msg.jobId !== "string" || !msg.jobId.trim()) throw new Error("작업 ID를 확인하세요.");
          await api.cancelPluginJob(plugin.id, msg.jobId);
          result = { cancelled: true };
        } else if (msg.type === "sietch:generate") {
          if (typeof msg.prompt !== "string" || !plugin.generators.some(g => g.generatorId === msg.generatorId))
            throw new Error("생성 요청을 확인하세요.");
          const jobId = crypto.randomUUID();
          source.postMessage({
            type: "sietch:progress",
            event: { pluginId: plugin.id, jobId, stage: "queued", message: "생성 요청됨" },
          }, origin);
          try {
            await generate({ jobId, modelId: plugin.id + ":" + msg.generatorId, pluginId: plugin.id,
              prompt: msg.prompt, params: msg.params, referenceIds: msg.referenceIds ?? [] });
          } catch (e) {
            return source.postMessage({ ...response, ok: false, error: errorText(e), toasted: true }, origin);
          }
          result = { jobId };
        } else return;
        source.postMessage({ ...response, ok: true, result }, origin);
      } catch (e) {
        source.postMessage({ ...response, ok: false, error: errorText(e) }, origin);
      }
    }
    window.addEventListener("message", receive);
    return () => window.removeEventListener("message", receive);
  }, [origin, plugin, board.spaceDir, generate, focusArtifact, toast]);

  return <div className="relative h-full bg-sheet">
    {url && <iframe ref={frame} title={panel.title} src={url} sandbox="allow-scripts allow-forms allow-same-origin"
      className="block size-full border-0 outline-none focus:outline-none" />}
    {!ready && <div role="status" className="absolute inset-0 grid place-items-center bg-sheet text-xs text-fg-muted">
      {error || "패널 준비 중…"}
    </div>}
  </div>;
}
