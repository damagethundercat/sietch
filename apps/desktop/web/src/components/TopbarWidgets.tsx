import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { createPortal } from "react-dom";
import { errorText } from "../api";
import { useHostApi } from "../lib/useHostApi";
import { useHiddenWidgets } from "../lib/prefs";
import { useTheme } from "../lib/theme";
import type { PluginInfo, PluginWidgetSlot, PluginWidgetSpec, SpaceBoard } from "../types";
import { forwardShortcut, publicPlugin, reloadUrl, themeVariables, useGpuBusy } from "./PluginPanelFrame";

interface Shared {
  board: SpaceBoard | null;
  theme: string;
  toast: (message: string, kind: "info" | "error") => void;
}

const GAP = 6;
const MARGIN = 8;
const clampWidth = (width: number) => Math.min(360, Math.max(28, width));

/** Plugin widgets of one side of the top bar. Nothing at all without widgets. */
export function TopbarWidgets({ slot, plugins, ...shared }: Shared & { slot: PluginWidgetSlot; plugins: PluginInfo[] }) {
  const hidden = useHiddenWidgets();
  const shown = plugins.flatMap(plugin => plugin.enabled && plugin.supported
    ? (plugin.widgets ?? []).filter(w => w.slot === slot && !hidden.has(w.id)).map(widget => ({ plugin, widget })) : []);
  if (!shown.length) return null;
  // Widgets that do not fit wrap onto a second line, which is clipped, so none is ever cut in half.
  return <div className={"flex h-[24px] min-w-0 flex-wrap gap-x-1 gap-y-2 overflow-clip " +
    (slot === "topbar-right" ? "mr-1 justify-end" : "ml-2 max-w-[55%]")}>
    {shown.map(item => <Widget key={item.widget.id} {...item} {...shared} />)}
  </div>;
}

function Widget({ widget, plugin, ...shared }: Shared & { widget: PluginWidgetSpec; plugin: PluginInfo }) {
  const initialWidth = clampWidth(widget.width ?? 120);
  const [width, setWidth] = useState(initialWidth);
  useEffect(() => setWidth(initialWidth), [initialWidth]);
  const [open, setOpen] = useState(false);
  const { popover } = widget;
  useEffect(() => { if (!popover) setOpen(false); }, [popover]);
  const box = useRef<HTMLDivElement>(null);
  const close = useCallback(() => setOpen(false), []);
  const toggle = (next?: boolean) => { if (popover) setOpen(now => next ?? !now); };
  return <div ref={box} data-tauri-drag-region="false" style={{ width }}
    className="h-[24px] shrink-0 overflow-hidden rounded-full transition-[width] duration-150 motion-reduce:transition-none">
    <WidgetFrame {...shared} widget={widget} plugin={plugin} onResize={setWidth} onToggle={toggle} />
    {open && popover && <WidgetPopover anchor={box} title={widget.title} width={popover.width ?? 280} height={popover.height ?? 320}
      alignRight={widget.slot === "topbar-right"} onClose={close}>
      <WidgetFrame {...shared} popover widget={widget} plugin={plugin} onToggle={next => toggle(next ?? false)} />
    </WidgetPopover>}
  </div>;
}

/** Hosts a widget page or its popover page, and answers its messages. */
function WidgetFrame({ widget, plugin, popover = false, board, theme, toast, onResize, onToggle }: Shared & {
  widget: PluginWidgetSpec;
  plugin: PluginInfo;
  popover?: boolean;
  onResize?: (width: number) => void;
  onToggle: (open?: boolean) => void;
}) {
  const api = useHostApi();
  const themeSettings = useTheme();
  const gpuBusy = useGpuBusy();
  const frame = useRef<HTMLIFrameElement>(null);
  const [url, setUrl] = useState("");
  const [ready, setReady] = useState(0);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState("");
  const origin = url && new URL(url).origin;
  const reloadSeq = plugin.reloadSeq ?? 0;

  // Runs again after a plugin reload, and the same iframe loads the new page.
  useEffect(() => {
    let live = true;
    api.getPluginWidgetUrl(plugin.id, widget.widgetId, popover).then(src => {
      if (!live) return;
      setUrl(reloadUrl(src, reloadSeq));
      setReady(0);
      setLoaded(false);
      setError("");
    }).catch(e => { if (live) setError(errorText(e)); });
    return () => { live = false; };
  }, [plugin.id, widget.widgetId, popover, reloadSeq]);

  useEffect(() => {
    if (!ready) return;
    frame.current?.contentWindow?.postMessage({
      type: "sietch:context", sdkVersion: 2, spaceDir: board?.spaceDir, spaceTitle: board?.title, theme,
      // Nothing floats over a widget, and the SDK stylesheet would paint the sheet color over the bar.
      cssVars: { ...themeVariables(theme), "--host-header-inset": "0px", ...(popover ? {} : { "--bg-sheet": "transparent" }) },
      plugin: publicPlugin(plugin), gpuBusy,
    }, origin);
  }, [ready, origin, board?.spaceDir, board?.title, theme, themeSettings, plugin, gpuBusy, popover]);

  useLayoutEffect(() => {
    if (!origin) return;
    async function receive(event: MessageEvent) {
      const source = frame.current?.contentWindow;
      if (!source || event.source !== source || event.origin !== origin) return;
      const msg = event.data;
      if (!msg || typeof msg !== "object") return;
      switch (msg.type) {
        case "sietch:ready": return setReady(n => n + 1);
        case "sietch:widgetResize":
          if (Number.isFinite(msg.width)) onResize?.(clampWidth(msg.width));
          return;
        case "sietch:widgetTogglePopover": return onToggle(typeof msg.open === "boolean" ? msg.open : undefined);
        case "sietch:toast":
          if (typeof msg.message === "string") toast(msg.message, msg.kind === "error" ? "error" : "info");
          return;
        case "sietch:keydown":
          if (msg.key === "Escape") return onToggle(false);
          return forwardShortcut(frame.current, msg);
      }
      const page = frame.current?.src;
      const reply = (ok: boolean, value: unknown) => {
        // A reloaded page counts its requests from the start again, so an answer to the old page must not reach it.
        if (frame.current?.src !== page) return;
        // The panel SDK numbers requests with `requestId`. Bare widget messages use `id`.
        if (msg.requestId !== undefined) source.postMessage({ type: "sietch:response", requestId: msg.requestId, ok, [ok ? "result" : "error"]: value }, origin);
        if (msg.id !== undefined) source.postMessage({ type: "sietch:actionResult", id: msg.id, ok, [ok ? "data" : "error"]: value }, origin);
      };
      if (msg.type !== "sietch:action") {
        if (msg.requestId !== undefined) reply(false, "위젯에서 지원하지 않는 요청입니다.");
        return;
      }
      try {
        if (typeof msg.action !== "string") throw new Error("잘못된 액션입니다.");
        reply(true, await api.runPluginAction(plugin.id, msg.action, msg.params ?? {}, board?.spaceDir));
      } catch (e) {
        reply(false, errorText(e));
      }
    }
    window.addEventListener("message", receive);
    return () => window.removeEventListener("message", receive);
  }, [origin, plugin.id, board?.spaceDir, toast, onResize, onToggle]);

  if (error) return <div title={error} className="grid size-full place-items-center px-2 text-[11px] text-fg-muted">
    <span className="max-w-full truncate">불러오지 못함</span>
  </div>;
  // A page stays transparent only while its color scheme matches the frame's. The SDK stylesheet follows the app theme.
  return url ? <iframe ref={frame} src={url} title={widget.title} sandbox="allow-scripts allow-same-origin" referrerPolicy="origin"
    style={{ colorScheme: theme === "light" ? "light" : "dark" }} onLoad={() => setLoaded(true)}
    className={"block size-full border-0 bg-transparent outline-none " + (ready || loaded ? "" : "opacity-0")} /> : null;
}

function WidgetPopover({ anchor, title, width, height, alignRight, onClose, children }: {
  anchor: RefObject<HTMLDivElement | null>; title: string; width: number; height: number; alignRight: boolean;
  onClose: () => void; children: ReactNode;
}) {
  const root = useRef<HTMLDivElement>(null);
  const [place, setPlace] = useState({ left: 0, top: 0, width, height });
  useLayoutEffect(() => {
    const update = () => {
      const r = anchor.current!.getBoundingClientRect();
      const w = Math.min(width, innerWidth - 2 * MARGIN);
      const top = r.bottom + GAP;
      const left = alignRight ? r.right - w : r.left;
      setPlace({ left: Math.max(MARGIN, Math.min(innerWidth - w - MARGIN, left)), top, width: w, height: Math.max(0, Math.min(height, innerHeight - top - MARGIN)) });
    };
    update();
    window.addEventListener("resize", update);
    return () => window.removeEventListener("resize", update);
  }, [anchor, width, height, alignRight]);
  useEffect(() => {
    // A click on the widget left the focus inside its iframe, where Escape would be out of reach.
    if (anchor.current?.contains(document.activeElement)) root.current?.focus({ preventScroll: true });
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.isComposing) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      onClose();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [anchor, onClose]);
  return createPortal(<>
    {/* Plugin tiles are iframes and keep their pointer events to themselves, so a sheet over the window catches outside presses. */}
    <div className="fixed inset-0 z-[79]" onPointerDown={onClose} />
    <div ref={root} role="dialog" aria-label={title} tabIndex={-1} style={place}
      className="glass-panel pop-in fixed z-[80] overflow-hidden rounded-[12px] border-[0.5px] border-line-2 bg-band shadow-2xl outline-none!">
      {children}
    </div>
  </>, document.body);
}
