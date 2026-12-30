import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { apiFor, errorText, getActiveHostId } from "../../api";
import type { CardRendererEntry } from "../../lib/pluginCardRenderers";
import { useTheme } from "../../lib/theme";
import type { CanvasArtifact, PluginCardRendererSessionInfo } from "../../types";
import { forwardShortcut, publicPlugin, publicRecipe, reloadUrl, themeVariables } from "../PluginPanelFrame";

/** Without an answer by then the card stays a plain thumbnail. */
const READY_TIMEOUT_MS = 15_000;

/** One session per renderer, shared by every card it draws. A reload of the plugin replaces it. */
const sessions = new Map<string, { seq: number; session: Promise<PluginCardRendererSessionInfo> }>();
function rendererSession(hostId: string, pluginId: string, rendererId: string, seq: number) {
  const key = JSON.stringify([hostId, pluginId, rendererId]);
  const known = sessions.get(key);
  if (known?.seq === seq) return known.session;
  const entry = { seq, session: apiFor(hostId).getPluginCardRendererSession(pluginId, rendererId).then((info) => {
    // Checked here, so a bad address leaves the thumbnail instead of breaking the canvas.
    new URL(info.rendererUrl);
    return info;
  }) };
  sessions.set(key, entry);
  // A failure is not kept, so the next card asks again.
  entry.session.catch(() => { if (sessions.get(key) === entry) sessions.delete(key); });
  return entry.session;
}

interface Props extends CardRendererEntry {
  artifact: CanvasArtifact;
  spaceDir: string;
  theme: string;
  selected: boolean;
  hovered: boolean;
  /** The page takes the pointer. Otherwise every press belongs to the canvas. */
  interactive: boolean;
  onExitInteractive: () => void;
  onOpenLightbox: (id: string) => void;
  toast: (message: string, kind?: "info" | "error") => void;
}

/** A plugin page over the thumbnail of a card. Invisible until it is ready, and gone when it fails. */
export function PluginCardFrame(props: Props) {
  // A reloaded plugin starts over from the thumbnail.
  const hostId = getActiveHostId();
  return <Frame key={`${hostId}:${props.renderer.id}@${props.plugin.reloadSeq ?? 0}`} hostId={hostId} {...props} />;
}

function Frame({ hostId, plugin, renderer, artifact: a, spaceDir, theme, selected, hovered, interactive, onExitInteractive, onOpenLightbox, toast }: Props & { hostId: string }) {
  const themeSettings = useTheme();
  const frame = useRef<HTMLIFrameElement>(null);
  const [session, setSession] = useState<PluginCardRendererSessionInfo | null>(null);
  const [ready, setReady] = useState(0);
  const [failed, setFailed] = useState(false);
  const reloadSeq = plugin.reloadSeq ?? 0;
  const url = session ? reloadUrl(session.rendererUrl, reloadSeq) : "";
  const origin = url && new URL(url).origin;

  useEffect(() => {
    let live = true;
    rendererSession(hostId, plugin.id, renderer.rendererId, reloadSeq).then((info) => live && setSession(info), (e) => {
      if (!live) return;
      console.warn(`[sietch] card renderer ${renderer.id}: ${errorText(e)}`);
      setFailed(true);
    });
    return () => { live = false; };
  }, [hostId, plugin.id, renderer.id, renderer.rendererId, reloadSeq]);

  useEffect(() => {
    if (!url || ready) return;
    const timer = window.setTimeout(() => setFailed(true), READY_TIMEOUT_MS);
    return () => window.clearTimeout(timer);
  }, [url, ready]);

  // By field: moving or resizing a card makes a new object without changing anything the page sees.
  const { id, label, annotation, mediaKind, width, height, mimeType, filename, recipe } = a;
  const shown = useMemo(() => session && {
    id, label, annotation, mediaKind, width, height, mimeType, fileName: filename,
    mediaUrl: `${session.mediaBaseUrl}/${encodeURIComponent(id)}?space=${encodeURIComponent(spaceDir)}`,
    recipe: publicRecipe(recipe),
  }, [session, spaceDir, id, label, annotation, mediaKind, width, height, mimeType, filename, recipe]);

  useEffect(() => {
    if (!ready) return;
    frame.current?.contentWindow?.postMessage({
      type: "sietch:context", sdkVersion: 2, mode: "card-renderer", spaceDir, theme,
      // The thumbnail stays below, and nothing floats over the page.
      cssVars: { ...themeVariables(theme), "--host-header-inset": "0px", "--bg-sheet": "transparent" },
      plugin: publicPlugin(plugin), artifact: shown, selected, hovered,
    }, origin);
  }, [ready, origin, spaceDir, theme, themeSettings, plugin, shown, selected, hovered]);

  // Focus left inside the page would keep the canvas shortcuts out of reach.
  useEffect(() => {
    if (!interactive) return;
    const el = frame.current;
    return () => el?.blur();
  }, [interactive]);

  useLayoutEffect(() => {
    if (!origin) return;
    async function receive(event: MessageEvent) {
      const source = frame.current?.contentWindow;
      if (!source || event.source !== source || event.origin !== origin) return;
      const msg = event.data;
      if (!msg || typeof msg !== "object") return;
      switch (msg.type) {
        case "sietch:ready": return setReady((n) => n + 1);
        case "sietch:toast":
          if (typeof msg.message === "string") toast(msg.message, msg.kind === "error" ? "error" : "info");
          return;
        case "sietch:openLightbox": return onOpenLightbox(id);
        case "sietch:keydown":
          if (msg.key === "Escape") return onExitInteractive();
          return forwardShortcut(frame.current, msg);
      }
      const reply = (ok: boolean, value: unknown) => {
        // The card may be gone, or drawn by a newer page, by the time an action ends.
        if (frame.current?.contentWindow !== source) return;
        // The panel SDK numbers requests with `requestId`. Bare messages use `id`.
        if (msg.requestId !== undefined) source.postMessage({ type: "sietch:response", requestId: msg.requestId, ok, [ok ? "result" : "error"]: value }, origin);
        if (msg.id !== undefined) source.postMessage({ type: "sietch:actionResult", id: msg.id, ok, [ok ? "data" : "error"]: value }, origin);
      };
      if (msg.type !== "sietch:action") {
        if (msg.requestId !== undefined) reply(false, "카드에서 지원하지 않는 요청입니다.");
        return;
      }
      try {
        if (typeof msg.action !== "string") throw new Error("잘못된 액션입니다.");
        reply(true, await apiFor(hostId).runPluginAction(plugin.id, msg.action, msg.params ?? {}, spaceDir));
      } catch (e) {
        reply(false, errorText(e));
      }
    }
    window.addEventListener("message", receive);
    return () => window.removeEventListener("message", receive);
  }, [hostId, origin, plugin.id, spaceDir, id, toast, onOpenLightbox, onExitInteractive]);

  if (!url || failed) return null;
  // A page stays transparent only while its color scheme matches the frame's.
  return <iframe ref={frame} src={url} title={renderer.title} sandbox="allow-scripts allow-same-origin" referrerPolicy="origin"
    data-card-renderer={renderer.id} tabIndex={interactive ? 0 : -1} style={{ colorScheme: theme === "light" ? "light" : "dark" }}
    className={`absolute inset-0 block size-full border-0 bg-transparent outline-none ${ready ? "" : "opacity-0"} ${
      // Mid-drag the page would swallow the pointer events the canvas depends on.
      interactive && ready ? "in-data-dragging:pointer-events-none" : "pointer-events-none"}`} />;
}
