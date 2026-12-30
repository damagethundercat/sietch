import { ActivityDrawer, Files, InlineEditor } from "./components/Drawers";
import { CommandPalette } from "./components/CommandPalette";
import { WorkspaceDock, useDock, isInstanceId, isPanel, panelTitle, TILE_HEADER_H, tileTitle } from "./components/WorkspaceDock";
import { onSelectionChanged, onSpaceChanged, onFocusArtifact } from "./api";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Layers, Loader2, Activity, PanelLeft, FolderKanban, ArrowDownLeft, Plus, Settings, Moon, Sun, Sparkles, Droplets, Palette } from "lucide-react";
import { isCancelError, isCancelling, trackGenerationEnd, trackGenerationStart, useActivityRunning } from "./lib/activity";
import { baseTheme, cycleTheme, setPluginThemes, themeCycle, usePluginThemes, useTheme } from "./lib/theme";
import { collectPluginThemes, isPluginThemeId } from "./lib/pluginThemes";
import { cardActionPanel, cardActionParams, fillPrompt, type CardItem } from "./lib/pluginCardActions";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { TopbarWidgets } from "./components/TopbarWidgets";
import { PluginPanelFrame, type OpenDocRequest } from "./components/PluginPanelFrame";
import { isTerminalId, panelSpecs } from "./lib/tileTree";
import { isAgentId, useAgentSession } from "./agentSession";
import { api, AUDIO_ACCEPT, blobToBase64, errorText, isMediaMime, isTauri, mediaKindForMime, mediaMime, onAgentEvent, onBoardChanged, onOpenPanelRequest, onPluginsChanged, pickMediaFiles } from "./api";
import { AgentPanel, type PreviewMediaFile, type AgentPanelHandle } from "./components/AgentPanel";
import { InfiniteCanvas, type CanvasHandle } from "./components/InfiniteCanvas";
import { LightboxModal, recipePanel } from "./components/LightboxModal";
import { MaskEditorModal } from "./components/MaskEditorModal";
import { QuotaRings } from "./components/QuotaRings";
import { refreshUsage } from "./lib/usage";
import { notifyTaskDone, type DoneKind } from "./lib/notify";
import { moveSpace, updateSpaceGroups, useQuotaPosition, UI_SCALES, readUiScale, setUiScale, useUiScale } from "./lib/prefs";
import { SpaceSidebar, type SidebarEdit } from "./components/SpaceSidebar";
import { TerminalPanel } from "./components/TerminalPanel";
import { SettingsModal, type Category } from "./components/SettingsModal";
import type { PluginCardActionSpec, PluginInfo, SettingsUpdate, AppSettings, CanvasArtifact, SelectionSnapshot, SpaceBoard, SpaceSummary } from "./types";

const LS_LAST_SPACE = "sietch.lastSpaceDir";
const query = new URLSearchParams(window.location.search);
const requested = query.get("popout");
const popout = requested === "agent" ? "agent-1" : isPanel(requested) ? requested : null;
const requestedInstance = query.get("instance");
const popoutInstance = popout && isInstanceId(requestedInstance) ? requestedInstance : undefined;
const agentPopout = isAgentId(popout) ? popout : null;
const drawers = [
  ["Space 목록", Layers],
  ["작업실", FolderKanban],
  ["생성 활동", Activity],
] as const;
const LS_SIDEBAR_OPEN = "sietch.sidebarOpen";
const RAIL_W = 48;
const SIDEBAR_W = 228;
const IS_MAC = typeof navigator !== "undefined" && /Mac/i.test(navigator.platform || navigator.userAgent);
/** The macOS window has no caption bar of its own: the traffic lights float over the topbar. */
const MAC_TITLEBAR = IS_MAC && isTauri;
// Before the first render, so the bar never paints at the default height.
if (MAC_TITLEBAR) document.documentElement.dataset.macTitlebar = "true";
const DEFAULT_SPACE_TITLE = "첫 번째 Sietch";
const EMPTY_SEL: SelectionSnapshot = { artifactIds: [], noteIds: [] };
const THEME_ICONS = { dark: Moon, light: Sun, "glass-anime": Sparkles, "liquid-glass": Droplets } as const;

interface Prefill {
  spaceDir: string;
  text: string;
  /** Canvas items to attach. */
  itemIds: string[];
}

interface Toast {
  id: number;
  msg: string;
  kind: "info" | "error";
}

function sameSel(a: SelectionSnapshot, b: SelectionSnapshot) {
  return a.artifactIds.join() === b.artifactIds.join() && a.noteIds.join() === b.noteIds.join();
}

export default function App() {
  const scale = useUiScale();
  useEffect(() => {
    if (isTauri) {
      // The zoom leaves the native traffic lights alone, so the macOS titlebar has to cancel it out.
      if (MAC_TITLEBAR) document.documentElement.style.setProperty("--ui-zoom", String(scale));
      void getCurrentWebview().setZoom(scale).catch((err) => console.error("WebView zoom failed", err));
    } else {
      // Keep preview pointer coordinates in CSS pixels, including fixed portals.
      document.documentElement.style.setProperty("--preview-scale", String(scale));
    }
  }, [scale]);

  useEffect(() => {
    function onScaleKey(e: KeyboardEvent) {
      if (!(e.ctrlKey || e.metaKey) || e.altKey || e.isComposing) return;
      const step = e.key === "-" ? -1 : e.key === "=" || e.key === "+" ? 1 : 0;
      if (!step && e.key !== "0") return;
      e.preventDefault();
      e.stopPropagation();
      const next = UI_SCALES.indexOf(readUiScale()) + step;
      if (!step) setUiScale(1);
      else if (UI_SCALES[next]) setUiScale(UI_SCALES[next]);
    }
    window.addEventListener("keydown", onScaleKey, true);
    return () => window.removeEventListener("keydown", onScaleKey, true);
  }, []);

  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [spaces, setSpaces] = useState<SpaceSummary[]>([]);
  const [board, setBoardState] = useState<SpaceBoard | null>(null);
  const boardRef = useRef<SpaceBoard | null>(null);
  boardRef.current = board;
  const [selection, setSelectionState] = useState<SelectionSnapshot>(EMPTY_SEL);
  const [booting, setBooting] = useState(true);
  const [bootError, setBootError] = useState<string | null>(null);

  const [drawer, setDrawer] = useState(0);
  const remote = useRef(EMPTY_SEL);
  const loadVersion = useRef(0);
  const [settingsOpen, setSettingsOpen] = useState<{ category?: Category; skill?: string } | null>(null);
  const openSettings = () => setSettingsOpen({});
  const openSkills = (skill?: string) => setSettingsOpen({ category: "스킬", skill });
  const [maskFor, setMaskFor] = useState<string | null>(null);
  const [previewFile, setPreviewFile] = useState<PreviewMediaFile | null>(null);
  const [lightboxFor, setLightboxFor] = useState<string | null>(null);
  const [sidebarOpen, setSidebarOpen] = useState(() => localStorage.getItem(LS_SIDEBAR_OPEN) !== "0");
  /** The name being typed in the Space list. Canvas and tile shortcuts pause meanwhile. */
  const [sidebarEdit, setSidebarEdit] = useState<SidebarEdit | null>(null);
  const [titleEditing, setTitleEditing] = useState(false);
  const [dropActive, setDropActive] = useState(false);
  const [toasts, setToasts] = useState<Toast[]>([]);

  const canvasRef = useRef<CanvasHandle>(null);
  const agentRefs = useRef(new Map<string, AgentPanelHandle>());
  const fileInputRef = useRef<HTMLInputElement>(null);
  const importAtRef = useRef<{ x: number; y: number } | undefined>(undefined);
  const session = useAgentSession(popout && !agentPopout ? undefined : board?.spaceDir, !!agentPopout,
    settings?.agentProfiles.find((p) => p.id === settings.defaultProfileId), settings?.contextGuard);

  // ------------------------------------------------------------------ helpers

  const toast = useCallback((msg: string, kind: "info" | "error" = "info") => {
    const id = Date.now() + Math.random();
    setToasts((t) => [...t.slice(-3), { id, msg, kind }]);
    window.setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), kind === "error" ? 6000 : 2800);
  }, []);

  const [plugins, setPluginList] = useState<PluginInfo[]>([]);
  const [panelsReady, setPanelsReady] = useState(false);
  const latestPlugins = useRef<PluginInfo[]>([]);
  /** Lists announced while plugins still start may be partial. They never retire the selected theme. */
  const pluginsLoaded = useRef(false);
  const setPlugins = useCallback((list: PluginInfo[]) => {
    panelSpecs.clear();
    for (const plugin of list) if (plugin.enabled && plugin.supported) {
      for (const panel of plugin.panels) panelSpecs.set(panel.id, panel);
    }
    latestPlugins.current = list;
    setPluginThemes(collectPluginThemes(list), pluginsLoaded.current);
    setPluginList(list);
  }, []);
  useEffect(() => {
    let live = true;
    let revision = 0;
    const listener = onPluginsChanged(list => {
      revision++;
      if (live) setPlugins(list);
    }).catch(err => { if (live) toast(errorText(err), "error"); });
    void listener.then(async () => {
      const before = revision;
      const list = await api.listPlugins();
      if (!live) return;
      pluginsLoaded.current = true;
      setPlugins(before === revision ? list : latestPlugins.current);
      setPanelsReady(true);
    }).catch(err => { if (live) toast(errorText(err), "error"); });
    return () => { live = false; void listener.then(stop => stop?.()); };
  }, [toast, setPlugins]);

  const dock = useDock(popout ? undefined : board?.spaceDir, toast, session, panelsReady);
  useEffect(() => {
    if (agentPopout && board && session.hydrated) session.ensure(agentPopout);
  }, [board?.spaceDir, session.ensure, session.hydrated]);
  const writes = useRef(Promise.resolve());
  const revision = useRef(0);
  function update(update: SettingsUpdate) {
    const version = ++revision.current;
    setSettings((s) => (s ? { ...s, ...update } : s));
    writes.current = writes.current.then(async () => {
      try {
        const saved = await api.updateSettings(update);
        if (version === revision.current) setSettings(saved);
      } catch (e) {
        toast(errorText(e), "error");
        const saved = await api.getSettings().catch(() => null);
        if (saved && version === revision.current) setSettings(saved);
      }
    });
  }
  useEffect(() => {
    const refresh = () => void writes.current.then(() => api.getSettings()).then(setSettings, () => {});
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, []);
  const setBoard = useCallback((fn: (b: SpaceBoard) => SpaceBoard) => {
    setBoardState((b) => (b ? fn(b) : b));
  }, []);

  const setSelection = useCallback((s: SelectionSnapshot) => {
    setSelectionState((prev) => (sameSel(prev, s) ? prev : s));
  }, []);

  const refreshSpaces = useCallback(() => {
    api.listSpaces().then(setSpaces, () => {});
  }, []);

  // The active Space's count is derived from the live board, so a late listSpaces() can't revert it.
  const liveDir = board?.spaceDir;
  const liveCount = board?.artifacts.length;
  const shownSpaces = useMemo(
    () => (liveDir === undefined ? spaces : spaces.map((s) => (s.spaceDir === liveDir && s.artifactCount !== liveCount ? { ...s, artifactCount: liveCount! } : s))),
    [spaces, liveDir, liveCount],
  );

  const activate = useCallback(
    (b: SpaceBoard) => {
      boardRef.current = b;
      setBoardState(b);
      setMaskFor(null);
      setLightboxFor(null);
      setPreviewFile(null);
      remote.current = EMPTY_SEL;
      setSelectionState(EMPTY_SEL);
      const version = ++loadVersion.current;
      void api.getSelection(b.spaceDir).then(
        (sel) => {
          if (version !== loadVersion.current) return;
          remote.current = sel;
          setSelectionState(sel);
        },
        () => {},
      );
      if (!popout) {
        localStorage.setItem(LS_LAST_SPACE, b.spaceDir);
        refreshSpaces();
        void api.broadcastActiveSpace(b.spaceDir).catch((e) => toast(errorText(e), "error"));
      }
    },
    [refreshSpaces, toast],
  );

  const openSpace = useCallback(
    async (spaceDir: string) => {
      try {
        activate(await api.openSpace(spaceDir));
      } catch (err) {
        toast(`Space를 열지 못했습니다: ${errorText(err)}`, "error");
      }
    },
    [activate, toast],
  );

  const createSpace = useCallback(
    async (title: string, targetGroupId?: string) => {
      try {
        const b = await api.createSpace(title);
        if (targetGroupId) updateSpaceGroups((v) => moveSpace(v, b.spaceDir, { section: targetGroupId }));
        activate(b);
      } catch (err) {
        toast(`Space를 만들지 못했습니다: ${errorText(err)}`, "error");
      }
    },
    [activate, toast],
  );

  const renameSpace = useCallback(
    async (dir: string, title: string) => {
      const t = title.trim();
      const cur = spaces.find((s) => s.spaceDir === dir)?.title ?? (boardRef.current?.spaceDir === dir ? boardRef.current.title : undefined);
      if (!t || t === cur) return;
      const isActive = boardRef.current?.spaceDir === dir;
      setSpaces((list) => list.map((s) => (s.spaceDir === dir ? { ...s, title: t } : s)));
      if (isActive) setBoardState((b) => (b && b.spaceDir === dir ? { ...b, title: t } : b));
      try {
        const nb = await api.renameSpace(dir, t);
        if (isActive) setBoardState((b) => (b && b.spaceDir === dir ? { ...b, title: nb.title } : b));
      } catch (err) {
        toast(`이름을 바꾸지 못했습니다: ${errorText(err)}`, "error");
      } finally {
        refreshSpaces();
      }
    },
    [spaces, refreshSpaces, toast],
  );

  // ------------------------------------------------------------------ boot

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const dir = query.get("space");
        if (popout && dir) {
          const [s, b] = await Promise.all([api.getSettings(), api.getBoard(dir).catch(() => api.openSpace(dir))]);
          if (!cancelled) {
            setSettings(s);
            if (!boardRef.current) activate(b);
          }
          return;
        }
        const [s, list] = await Promise.all([api.getSettings(), api.listSpaces()]);
        if (cancelled) return;
        setSettings(s);
        setSpaces(list);
        const last = localStorage.getItem(LS_LAST_SPACE);
        const target = list.find((x) => x.spaceDir === last) ?? list[0];
        let b: SpaceBoard;
        if (target) {
          try {
            b = await api.openSpace(target.spaceDir);
          } catch {
            b = list.length > 1 ? await api.openSpace(list.find((x) => x !== target)!.spaceDir) : await api.createSpace(DEFAULT_SPACE_TITLE);
          }
        } else {
          b = await api.createSpace(DEFAULT_SPACE_TITLE);
        }
        if (cancelled) return;
        activate(b);
      } catch (err) {
        if (!cancelled) setBootError(errorText(err));
      } finally {
        if (!cancelled) setBooting(false);
      }
    })();
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // ------------------------------------------------------------------ live events

  const spacesRef = useRef(spaces);
  spacesRef.current = spaces;
  const notifyDone = useCallback((dir: string | undefined, body: string, kind: DoneKind) => {
    const b = boardRef.current;
    const title = !dir || dir === b?.spaceDir ? b?.title : spacesRef.current.find((s) => s.spaceDir === dir)?.title;
    notifyTaskDone(title ?? "Sietch", body, kind);
  }, []);
  const onGenerationEnd = useCallback(
    (dir: string, ok: boolean) => notifyDone(dir, ok ? "생성 완료" : "생성 실패", ok ? "done" : "error"),
    [notifyDone],
  );

  useEffect(() => {
    let un1: (() => void) | undefined;
    let un2: (() => void) | undefined;
    let disposed = false;
    onBoardChanged((b) => {
      const cur = boardRef.current;
      if (!cur || b.spaceDir !== cur.spaceDir) {
        refreshSpaces();
        return;
      }
      setBoardState(b);
      setSelectionState((s) => {
        const a = new Set(b.artifacts.map((x) => x.id));
        const n = new Set(b.notes.map((x) => x.id));
        const next = { artifactIds: s.artifactIds.filter((id) => a.has(id)), noteIds: s.noteIds.filter((id) => n.has(id)) };
        return sameSel(s, next) ? s : next;
      });
    }).then((u) => (disposed ? u() : (un1 = u)));
    const subagents = new Set<string>();
    onAgentEvent((e) => {
      session.handleEvent(e);
      if (e.kind === "started" && e.parentRunId) subagents.add(e.runId);
      // Pop-outs receive the same events, so only the main window reports them.
      if (popout) return;
      if (e.kind === "finished" || e.kind === "error") {
        void refreshUsage(15_000);
        if (subagents.delete(e.runId)) return;
      }
      if (e.kind === "finished") notifyDone(session.spaceOfRun(e.runId), "에이전트 작업 완료", "done");
      else if (e.kind === "error" && e.errorKind !== "cancelled" && !isCancelError(e.message) && !/중단했습니다\.?$/.test(e.message.trim()))
        notifyDone(session.spaceOfRun(e.runId), "에이전트 오류", "error");
    }).then((u) => (disposed ? u() : (un2 = u)));
    return () => {
      disposed = true;
      un1?.();
      un2?.();
    };
  }, [refreshSpaces, session.handleEvent]); // eslint-disable-line react-hooks/exhaustive-deps

  const spaceDir = board?.spaceDir;
  useEffect(() => {
    if (!spaceDir || spaceDir !== boardRef.current?.spaceDir || sameSel(remote.current, selection)) return;
    loadVersion.current++;
    remote.current = selection;
    void api.syncSelection(spaceDir, selection).catch((e) => toast(errorText(e), "error"));
  }, [spaceDir, selection, toast]);

  useEffect(() => {
    let live = true;
    let version = 0;
    const listeners = [
      onSelectionChanged((e) => {
        if (!live || e.spaceDir !== boardRef.current?.spaceDir) return;
        loadVersion.current++;
        remote.current = e.selection;
        setSelection(e.selection);
      }),
      onSpaceChanged(async (e) => {
        if (!live || !popout) return;
        const current = ++version;
        if (e.spaceDir === boardRef.current?.spaceDir) return;
        try {
          const b = await api.getBoard(e.spaceDir).catch(() => api.openSpace(e.spaceDir));
          if (live && version === current) {
            activate(b);
          }
        } catch (err) {
          if (live) toast(errorText(err), "error");
        }
      }),
    ];
    return () => {
      live = false;
      listeners.forEach((p) => void p.then((f) => f()));
    };
  }, [activate, setSelection, toast]);

  // ------------------------------------------------------------------ import (dialog / drop / paste)

  const importBlobs = useCallback(
    async (files: { blob: Blob; name: string }[], at?: { x: number; y: number }) => {
      const b = boardRef.current;
      if (!b || !files.length) return;
      const imported: CanvasArtifact[] = [];
      for (let i = 0; i < files.length; i++) {
        const { blob, name } = files[i];
        const mime = mediaMime(name, blob.type);
        if (!isMediaMime(mime)) continue;
        try {
          const a = await api.importBytes({
            spaceDir: b.spaceDir,
            filename: name,
            mimeType: mime,
            bytesBase64: await blobToBase64(blob),
            mediaKind: mediaKindForMime(mime),
            x: at ? Math.round(at.x - 140 + i * 310) : undefined,
            y: at ? Math.round(at.y - 140) : undefined,
          });
          imported.push(a);
        } catch (err) {
          toast(`${name} 가져오기 실패: ${errorText(err)}`, "error");
        }
      }
      if (imported.length && b.spaceDir === boardRef.current?.spaceDir) {
        setBoard((cur) => ({ ...cur, artifacts: [...cur.artifacts, ...imported.filter((a) => !cur.artifacts.some((x) => x.id === a.id))] }));
        setSelection({ artifactIds: imported.map((a) => a.id), noteIds: [] });
      }
    },
    [setBoard, setSelection, toast],
  );

  const importPaths = useCallback(
    async (paths: string[], at?: { x: number; y: number }) => {
      const b = boardRef.current;
      if (!b || !paths.length) return;
      try {
        const arts = await api.importFiles(b.spaceDir, paths, at ? Math.round(at.x - 140) : undefined, at ? Math.round(at.y - 140) : undefined);
        if (b.spaceDir !== boardRef.current?.spaceDir) return;
        setBoard((cur) => ({ ...cur, artifacts: [...cur.artifacts, ...arts.filter((a) => !cur.artifacts.some((x) => x.id === a.id))] }));
        if (arts.length) setSelection({ artifactIds: arts.map((a) => a.id), noteIds: [] });
      } catch (err) {
        toast(`가져오기 실패: ${errorText(err)}`, "error");
      }
    },
    [setBoard, setSelection, toast],
  );

  const importViaPicker = useCallback(
    async (at?: { x: number; y: number }) => {
      const where = at ?? canvasRef.current?.viewportCenter();
      if (isTauri) {
        try {
          const paths = await pickMediaFiles();
          if (paths?.length) await importPaths(paths, where);
        } catch (err) {
          toast(errorText(err), "error");
        }
        return;
      }
      importAtRef.current = where;
      fileInputRef.current?.click();
    },
    [importPaths, toast],
  );

  // Native Tauri drag & drop (gives absolute paths).
  useEffect(() => {
    if (!isTauri || !!agentPopout) return;
    let un: (() => void) | undefined;
    let disposed = false;
    getCurrentWebview()
      .onDragDropEvent((ev) => {
        const p = ev.payload;
        if (p.type === "enter" || p.type === "over") setDropActive(true);
        else if (p.type === "leave") setDropActive(false);
        else if (p.type === "drop") {
          setDropActive(false);
          const dpr = window.devicePixelRatio || 1;
          const at = canvasRef.current?.screenToWorld(p.position.x / dpr, p.position.y / dpr);
          void importPaths(p.paths, at);
        }
      })
      .then(
        (u) => (disposed ? u() : (un = u)),
        () => {},
      );
    return () => {
      disposed = true;
      un?.();
    };
  }, [importPaths]);

  // Clipboard image paste.
  useEffect(() => {
    const onPaste = (e: ClipboardEvent) => {
      if (!!agentPopout) return;
      const t = e.target as HTMLElement | null;
      if (t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.isContentEditable)) return;
      const files = Array.from(e.clipboardData?.files ?? []).filter((f) => isMediaMime(mediaMime(f.name, f.type)));
      if (!files.length) return;
      e.preventDefault();
      const ext = (m: string) => m.replace("audio/mpeg", "audio/mp3").split("/")[1]?.replace("x-", "").replace("jpeg", "jpg").replace(/\+.*/, "") || "png";
      void importBlobs(
        files.map((f, i) => ({ blob: f, name: f.name && f.name !== "image.png" ? f.name : `paste-${Date.now()}-${i}.${ext(f.type)}` })),
        canvasRef.current?.viewportCenter(),
      );
    };
    window.addEventListener("paste", onPaste);
    return () => window.removeEventListener("paste", onPaste);
  }, [importBlobs]);

  // ------------------------------------------------------------------ agent / canvas bridges

  /** Text waiting for a chat tile that is still opening, by tile. */
  const prefills = useRef(new Map<string, Prefill>());
  const flushPrefill = (id: string) => {
    const waiting = prefills.current.get(id);
    const handle = agentRefs.current.get(id);
    if (!waiting || !handle) return;
    prefills.current.delete(id);
    if (waiting.spaceDir === boardRef.current?.spaceDir) handle.prefill(waiting.text, waiting.itemIds);
  };
  /** `prefill` goes into the composer and is never sent on its own. */
  const focusAgent = (target?: string, prefill?: Prefill) => {
    if (popout === "canvas") {
      if (!isTauri || typeof BroadcastChannel === "undefined") return;
      const bus = new BroadcastChannel("sietch.focus-agent");
      bus.postMessage({ spaceDir, prefill });
      bus.close();
      return;
    }
    const id = target ?? (dock.visible.includes(session.id) ? session.id : dock.visible.find(isAgentId) ?? session.id);
    if (!dock.focus(id)) {
      if (spaceDir) void api.openPanelWindow({ panelId: id, title: panelTitle(id), spaceDir }).catch((e) => toast(errorText(e), "error"));
      if (prefill && typeof BroadcastChannel !== "undefined") {
        const bus = new BroadcastChannel("sietch.prefill-agent");
        bus.postMessage({ id, prefill });
        bus.close();
      }
      return;
    }
    if (prefill) prefills.current.set(id, prefill);
    requestAnimationFrame(() => (prefill ? flushPrefill(id) : agentRefs.current.get(id)?.focus()));
  };
  const focusRef = useRef(focusAgent);
  focusRef.current = focusAgent;
  useEffect(() => {
    if (popout || !isTauri || typeof BroadcastChannel === "undefined") return;
    const bus = new BroadcastChannel("sietch.focus-agent");
    bus.onmessage = (e) => {
      if (e.data?.spaceDir === boardRef.current?.spaceDir) focusRef.current(undefined, e.data.prefill);
    };
    return () => bus.close();
  }, []);
  // A chat in its own window has its own composer.
  const flushRef = useRef(flushPrefill);
  flushRef.current = flushPrefill;
  useEffect(() => {
    if (!agentPopout || typeof BroadcastChannel === "undefined") return;
    const bus = new BroadcastChannel("sietch.prefill-agent");
    bus.onmessage = (e: MessageEvent<{ id: string; prefill: Prefill }>) => {
      if (e.data.id !== agentPopout) return;
      prefills.current.set(agentPopout, e.data.prefill);
      flushRef.current(agentPopout);
    };
    return () => bus.close();
  }, []);
  const showArtifact = (id: string) => {
    if ((popout && popout !== "canvas") || (!popout && !dock.focus("canvas"))) return false;
    setSelection({ artifactIds: [id], noteIds: [] });
    requestAnimationFrame(() => requestAnimationFrame(() => canvasRef.current?.centerOn(id)));
    return true;
  };
  const focusArtifact = (id: string) => {
    if (!showArtifact(id) && spaceDir) void api.broadcastFocusArtifact(spaceDir, id).catch((e) => toast(errorText(e), "error"));
  };
  const showRef = useRef(showArtifact);
  showRef.current = showArtifact;
  useEffect(() => {
    const off = onFocusArtifact((e) => {
      if (e.spaceDir === boardRef.current?.spaceDir) showRef.current(e.artifactId);
    });
    return () => {
      void off.then((f) => f());
    };
  }, []);

  /** Shows a plugin panel on the active workspace, like opening it from `+` but never a second copy. */
  const openRequestedPanel = (panelId: string) => {
    if (!panelSpecs.has(panelId)) return;
    if (dock.overview) dock.toggleOverview(false);
    if (dock.scratchpad.items.some((i) => i.panelId === panelId)) return void dock.reveal(panelId);
    if (dock.scratchpad.open) dock.toggleScratchpad(false);
    const shown = dock.visible.includes(panelId) ? panelId : dock.visible.find((id) => dock.panelOf(id) === panelId);
    const popped = dock.popped.find((p) => p.panelId === panelId);
    if (shown) dock.select(shown);
    else if (popped) void dock.restore(popped.id);
    else dock.open(panelId);
  };
  const openPanelRef = useRef(openRequestedPanel);
  openPanelRef.current = openRequestedPanel;
  useEffect(() => {
    if (popout) return;
    const off = onOpenPanelRequest((e) => {
      if (e.spaceDir === boardRef.current?.spaceDir) openPanelRef.current(`plugin:${e.pluginId}:${e.panelId}`);
    });
    return () => {
      void off.then((f) => f());
    };
  }, []);

  const openPluginPanel = (panelId: string, label: string) => {
    const panel = panelSpecs.get(panelId);
    if (!panel) return toast(`${label}: 패널을 찾지 못했습니다`, "error");
    if (!popout) return openRequestedPanel(panel.id);
    // Only the main window owns a dock.
    if (spaceDir) void api.openPanelWindow({ panelId: panel.id, title: panel.title, spaceDir }).catch((e) => toast(errorText(e), "error"));
  };

  const runCardAction = async (action: PluginCardActionSpec, items: CardItem[]) => {
    if (!spaceDir) return;
    if (action.mode === "prompt") {
      const text = fillPrompt(action.promptTemplate ?? action.label, items);
      return focusAgent(undefined, { spaceDir, text, itemIds: items.map((i) => i.id) });
    }
    if (action.mode === "panel") return openPluginPanel(cardActionPanel(action) ?? "", action.label);
    try {
      toast(`${action.label} 실행 중…`);
      await api.runPluginAction(action.pluginId, action.backendAction ?? action.actionId, cardActionParams(action, items, spaceDir), spaceDir);
      toast(`${action.label} 완료`);
    } catch (err) {
      toast(`${action.label} 실패: ${errorText(err)}`, "error");
    }
  };

  const [openDoc, setOpenDoc] = useState<{ tileId: string; spaceDir: string; request: OpenDocRequest } | null>(null);
  const clearOpenDoc = useCallback((request: OpenDocRequest) => setOpenDoc(cur => (cur?.request === request ? null : cur)), []);
  const openFromRecipe = (artifactId: string) => {
    const artifact = board?.artifacts.find(a => a.id === artifactId);
    const target = artifact && recipePanel(artifact, panelSpecs);
    if (!board || !target) return;
    setLightboxFor(null);
    setSelection({ artifactIds: [artifactId], noteIds: [] });
    if (popout) {
      // Only the main window owns a dock.
      if (!isTauri || typeof BroadcastChannel === "undefined") return;
      const bus = new BroadcastChannel("sietch.open-recipe");
      bus.postMessage({ spaceDir: board.spaceDir, artifactId });
      bus.close();
      return;
    }
    const tileId = dock.reveal(target.tileId);
    setOpenDoc({ tileId, spaceDir: board.spaceDir, request: { path: target.docPath, artifactId } });
  };
  const openRecipeRef = useRef(openFromRecipe);
  openRecipeRef.current = openFromRecipe;
  useEffect(() => {
    if (popout || !isTauri || typeof BroadcastChannel === "undefined") return;
    const bus = new BroadcastChannel("sietch.open-recipe");
    bus.onmessage = (e) => {
      if (e.data?.spaceDir === boardRef.current?.spaceDir) openRecipeRef.current(e.data.artifactId);
    };
    return () => bus.close();
  }, []);

  const onMaskSaved = useCallback(
    (mask: CanvasArtifact) => {
      const baseId = mask.maskForId ?? maskFor;
      setMaskFor(null);
      setBoard((cur) => (cur.artifacts.some((a) => a.id === mask.id) ? cur : { ...cur, artifacts: [...cur.artifacts, mask] }));
      setSelection({ artifactIds: baseId ? [baseId, mask.id] : [mask.id], noteIds: [] });
      toast("마스크를 추가했습니다. 입력창에서 @로 참조하세요");
      focusAgent();
    },
    [maskFor, setBoard, setSelection, toast, focusAgent],
  );

  useEffect(() => localStorage.setItem(LS_SIDEBAR_OPEN, sidebarOpen ? "1" : "0"), [sidebarOpen]);

  // Native window state (frameless Tauri window).
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    if (!isTauri) return;
    const win = getCurrentWindow();
    let alive = true;
    const sync = () => {
      win.isMaximized().then(
        (m) => alive && setMaximized(m),
        () => {},
      );
    };
    sync();
    window.addEventListener("resize", sync);
    return () => {
      alive = false;
      window.removeEventListener("resize", sync);
    };
  }, []);
  const winAction = (fn: "minimize" | "toggleMaximize" | "close") => {
    if (!isTauri) return;
    void getCurrentWindow()
      [fn]()
      .catch(() => {});
  };

  const maskArtifact = maskFor ? board?.artifacts.find((a) => a.id === maskFor) : undefined;
  const lightboxArtifact = lightboxFor ? board?.artifacts.find((a) => a.id === lightboxFor) : undefined;
  // Lightbox browse order mirrors how lineage reads on the canvas: left→right, then top→bottom, then oldest first.
  const lightboxArtifacts = lightboxArtifact && board
    ? [...board.artifacts].sort((p, q) => p.x - q.x || p.y - q.y || p.createdAt.localeCompare(q.createdAt) || p.id.localeCompare(q.id))
    : [];
  const modalOpen = !!previewFile || !!settingsOpen || !!maskArtifact || !!lightboxArtifact || dock.palette;
  const naming = !!sidebarEdit || titleEditing;
  // Ctrl+K works everywhere in the main window, also in text fields and terminals. By physical key, for any layout or IME.
  useEffect(() => {
    if (popout) return;
    function keydown(e: KeyboardEvent) {
      if (!(e.ctrlKey || e.metaKey) || e.altKey || e.code !== "KeyK" || (modalOpen && !dock.palette)) return;
      e.preventDefault();
      e.stopPropagation();
      if (!e.repeat) dock.setPalette(!dock.palette);
    }
    window.addEventListener("keydown", keydown, true);
    return () => window.removeEventListener("keydown", keydown, true);
  });
  const toggleDrawer = (i: number) => {
    setDrawer(i);
    setSidebarOpen(!sidebarOpen || i !== drawer);
  };
  const showCaption = isTauri && !IS_MAC;
  const themeState = useTheme();
  const { current: currentTheme, next: nextTheme } = themeCycle(themeState.theme, usePluginThemes());
  const ThemeIcon = isPluginThemeId(themeState.theme) ? Palette : THEME_ICONS[themeState.theme];
  /** Terminals, panels and widgets branch on built-in themes only. Plugin colors reach them as variables. */
  const theme = baseTheme(themeState);
  const quotaPosition = useQuotaPosition();
  const generating = useActivityRunning();
  const quota = <QuotaRings settings={settings} position={quotaPosition} />;
  /** Boards saved as local-only by older versions can still be unlocked from the composer. */
  const clearLocalOnly = () => {
    if (!board) return;
    void api.setSpaceLocalOnly(board.spaceDir, false)
      .then(next => setBoard(b => b.spaceDir === next.spaceDir && b.seq <= next.seq ? { ...b, localOnly: next.localOnly } : b))
      .catch(err => toast(errorText(err), "error"));
  };

  const pluginTile = (id: string, visible: boolean) => {
    const panel = panelSpecs.get(popout ?? dock.panelOf(id));
    const plugin = plugins.find(p => p.id === panel?.pluginId);
    if (!board || !panel || !plugin) return <div className="p-4 text-xs text-fg-muted">{panelsReady ? "사용할 수 없는 패널입니다." : "패널 준비 중…"}</div>;
    return <PluginPanelFrame key={JSON.stringify([board.spaceDir, id, panel.entry])}
      {...{ panel, plugin, plugins, board, selection, theme, toast, focusArtifact }}
      visible={visible}
      openDoc={openDoc?.tileId === id && openDoc.spaceDir === board.spaceDir ? openDoc.request : undefined}
      onDocOpened={clearOpenDoc}
      generate={async req => {
        if (canvasRef.current) {
          await canvasRef.current.generate(req);
          // The canvas reports completion only. Resolve the artifact by its job.
          const latest = await api.getBoard(board.spaceDir).catch(() => null);
          return latest?.artifacts.find(a => a.recipe?.jobId === req.jobId);
        }
        const activity = trackGenerationStart({ ...req, spaceDir: board.spaceDir });
        try {
          const artifact = await api.generateImage({ spaceDir: board.spaceDir, modelId: req.modelId, prompt: req.prompt,
            jobId: req.jobId, params: req.params, parentIds: req.referenceIds });
          onGenerationEnd(board.spaceDir, true);
          return artifact;
        } catch (err) {
          if (isCancelling(activity) || isCancelError(err)) toast("생성을 취소했습니다.");
          else {
            toast(`생성 실패: ${errorText(err)}`, "error");
            onGenerationEnd(board.spaceDir, false);
          }
          throw err;
        } finally {
          trackGenerationEnd(activity);
        }
      }} />;
  };
  const canvas = board && (
    <InfiniteCanvas
      ref={canvasRef}
      board={board}
      setBoard={setBoard}
      selection={selection}
      setSelection={setSelection}
      topInset={popout ? 0 : TILE_HEADER_H}
      shortcutsEnabled={(!!popout || (dock.isTileVisible("canvas") && !dock.overview && (!dock.scratchpad.open || dock.scratchpad.activeId === "canvas"))) && !modalOpen && !naming}
      onImport={(at) => void importViaPicker(at)}
      onFocusAgent={() => focusAgent()}
      plugins={plugins}
      theme={theme}
      onCardAction={(action, items) => void runCardAction(action, items)}
      onOpenMask={(id) => {
        setLightboxFor(null);
        setMaskFor(id);
      }}
      onOpenLightbox={setLightboxFor}
      onGenerationEnd={onGenerationEnd}
      onToast={toast}
    />
  );
  const openSubagent = (runId: string) => {
    const id = `subagent:${runId}`;
    if (dock.scratchpad.items.some((i) => i.id === id)) return dock.selectScratchpadItem(id);
    if (dock.scratchpad.open) dock.toggleScratchpad(false);
    if (dock.visible.includes(id)) dock.select(id);
    else dock.open(id);
    dock.focusStage();
  };
  const agent = (id: string, onPreviewFile: (file: PreviewMediaFile) => void = setPreviewFile, onOpenSubagent = openSubagent) => (
    <AgentPanel
      key={spaceDir}
      panelButtons={[...panelSpecs.values()].map(p => (
        <button key={p.id} className="pill-btn mt-1 mr-1" onClick={() => {
          if (popout && spaceDir) void api.openPanelWindow({ panelId: p.id, title: p.title, spaceDir }).catch(e => toast(errorText(e), "error"));
          else dock.reveal(p.id);
        }}>{p.title} 타일 열기</button>
      ))}
      onClearLocalOnly={clearLocalOnly}
      onPreviewFile={onPreviewFile}
      onOpenSubagent={onOpenSubagent}
      onForked={(next) => {
        if (!popout) dock.switchSession(id, next);
      }}
      sessionId={id}
      ref={(handle) => {
        if (handle) {
          agentRefs.current.set(id, handle);
          if (prefills.current.has(id)) requestAnimationFrame(() => flushPrefill(id));
        } else agentRefs.current.delete(id);
      }}
      session={session}
      settings={settings}
      update={update}
      board={board}
      selection={selection}
      plugins={plugins}
      toast={toast}
      onOpenPluginPanel={openPluginPanel}
      onOpenSettings={openSettings}
      onFocusArtifact={focusArtifact}
      onAttach={() => void importViaPicker()}
    />
  );
  const terminal = (id: string) => board && (
    <TerminalPanel key={board.spaceDir} tileId={id} spaceDir={board.spaceDir} theme={theme} topInset={popout ? 0 : TILE_HEADER_H}
      onClose={() => (popout ? returnPanel() : dock.hide(id))} />
  );
  const returnPanel = () => {
    if (!popout) return;
    if (!isTauri) {
      window.location.assign(window.location.pathname);
      return;
    }
    void api.closePanelWindow(popout, popoutInstance).catch(() => winAction("close"));
  };

  return (
    <div
      className="app-shell flex h-full flex-col bg-band"
      onDragOver={(e) => {
        if (!!agentPopout || isTauri || !e.dataTransfer.types.includes("Files")) return;
        e.preventDefault();
        setDropActive(true);
      }}
      onDragLeave={(e) => {
        if (!isTauri && e.currentTarget === e.target) setDropActive(false);
      }}
      onDrop={(e) => {
        if (isTauri || !!agentPopout || !e.dataTransfer.types.includes("Files")) return;
        e.preventDefault();
        setDropActive(false);
        const files = Array.from(e.dataTransfer.files);
        void importBlobs(
          files.map((f) => ({ blob: f, name: f.name })),
          canvasRef.current?.screenToWorld(e.clientX, e.clientY),
        );
      }}
    >
      {/* Unified native titlebar. Tauri's drag script handles drag + double-click maximize;
          buttons/inputs inside are excluded automatically. */}
      <header className="topbar relative z-50" data-tauri-drag-region="deep">
        {popout ? (
          <div
            className="truncate px-3 text-fg-soft"
            style={{ paddingLeft: MAC_TITLEBAR ? "var(--titlebar-inset)" : undefined }}
          >
            {board?.title ?? "Space"} · {tileTitle({ id: popoutInstance ?? popout, panelId: popout })}
          </div>
        ) : (
          <div
            className="flex h-full min-w-0 items-center"
            style={{ paddingLeft: MAC_TITLEBAR ? "var(--titlebar-inset)" : undefined }}
          >
            {/* As wide as the rail, so the toggle sits above its icons and the title above the drawer heading. */}
            <span className="flex shrink-0 justify-center" style={{ width: MAC_TITLEBAR ? undefined : RAIL_W }}>
              <button className="icon-btn" title={sidebarOpen ? "사이드바 숨기기" : "사이드바 보이기"} onClick={() => setSidebarOpen((o) => !o)}>
                <PanelLeft size={16} />
              </button>
            </span>
            {board &&
              (titleEditing ? (
                <InlineEditor
                  initial={board.title}
                  className="ml-[3px] h-[24px] min-w-0 w-[168px] text-[13px] font-medium"
                  onDone={(t) => {
                    setTitleEditing(false);
                    if (t !== null) void renameSpace(board.spaceDir, t);
                  }}
                />
              ) : (
                <span
                  data-tauri-drag-region="false"
                  className="ml-[calc(0.125rem+4px)] flex min-w-0 shrink-[99] rounded-[6px] px-1.5 py-[3px] text-[13px] font-medium text-fg-soft hover:bg-hover"
                  title="더블클릭해서 이름 변경"
                  onDoubleClick={() => setTitleEditing(true)}
                >
                  <span className="truncate">{board.title}</span>
                </span>
              ))}
            {quotaPosition === "topbar" && quota}
            <TopbarWidgets slot="topbar-left" {...{ plugins, board, theme, toast }} />
          </div>
        )}
        <div className="flex justify-center">{!popout && dock.switcher}</div>
        <div className="flex h-full min-w-0 items-center justify-end">
          {!popout && <TopbarWidgets slot="topbar-right" {...{ plugins, board, theme, toast }} />}
          <div className="flex h-full shrink-0 items-center gap-0.5 pr-1.5">
            {popout ? (
              <>
                <button className="agent-picker" onClick={returnPanel}>
                  <ArrowDownLeft size={15} />
                  메인 창으로 복귀
                </button>
              </>
            ) : (
              dock.menu
            )}
          </div>
          {showCaption && (
            <div className="flex h-full shrink-0 items-stretch">
              <button className="caption-btn" title="최소화" onClick={() => winAction("minimize")}>
                <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden>
                  <path d="M0 5.5h10" stroke="currentColor" strokeWidth="1" />
                </svg>
              </button>
              <button className="caption-btn" title={maximized ? "이전 크기로 복원" : "최대화"} onClick={() => winAction("toggleMaximize")}>
                {maximized ? (
                  <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden fill="none" stroke="currentColor" strokeWidth="1">
                    <rect x="0.5" y="2.5" width="7" height="7" />
                    <path d="M2.5 2.5V0.5h7v7h-2" />
                  </svg>
                ) : (
                  <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden fill="none" stroke="currentColor" strokeWidth="1">
                    <rect x="0.5" y="0.5" width="9" height="9" />
                  </svg>
                )}
              </button>
              <button className="caption-btn close" title="닫기" onClick={() => winAction("close")}>
                <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden stroke="currentColor" strokeWidth="1">
                  <path d="M0.5 0.5l9 9M9.5 0.5l-9 9" />
                </svg>
              </button>
            </div>
          )}
        </div>
      </header>

      {/* Desktop body */}
      <div className="app-body flex min-h-0 flex-1 bg-band">
        {!popout && (
          <>
            <nav className="app-rail flex shrink-0 flex-col items-center gap-1.5 py-[8px]" style={{ width: RAIL_W }}>
              {drawers.map(([label, Icon], i) => (
                <button
                  key={label}
                  title={label}
                  aria-pressed={sidebarOpen && drawer === i}
                  className={"rail-btn " + (sidebarOpen && drawer === i ? "is-active" : "")}
                  onClick={() => toggleDrawer(i)}
                >
                  <Icon size={20} />
                  {i === 2 && generating && <span className="pulse-dot absolute top-1 right-1 size-1.5 rounded-full bg-fg" />}
                </button>
              ))}
              <div className="mt-auto" />
              {quotaPosition === "rail" && quota}
              <button
                className="rail-btn theme-btn"
                title={`테마: ${currentTheme.label} · 클릭하면 ${nextTheme.label}`}
                aria-label={`테마 전환 (현재 ${currentTheme.label}, 다음 ${nextTheme.label})`}
                onClick={cycleTheme}
              >
                <ThemeIcon key={themeState.theme} size={18} className="pop-in" />
              </button>
              <button className="rail-btn" title="설정" onClick={openSettings}>
                <Settings size={20} />
              </button>
            </nav>

            {/* Spaces sidebar */}
            {sidebarOpen && (
              <aside className="app-sidebar flex shrink-0 flex-col pr-[8px]" style={{ width: SIDEBAR_W }}>
                {drawer === 1 ? (
                  board && (
                    <Files
                      key={board.spaceDir}
                      board={board}
                      onPreviewFile={setPreviewFile}
                      onOpenSkill={openSkills}
                      promote={(paths) =>
                        importPaths(paths, !board.artifacts.length && !board.notes.length ? canvasRef.current?.viewportCenter() : undefined)
                      }
                    />
                  )
                ) : drawer === 2 ? (
                  board && <ActivityDrawer board={board} plugins={plugins} onFocusArtifact={focusArtifact} onError={(msg) => toast(msg, "error")} />
                ) : (
                  <>
                    <SpaceSidebar
                      spaces={shownSpaces}
                      activeDir={board?.spaceDir}
                      edit={sidebarEdit}
                      setEdit={setSidebarEdit}
                      onOpen={(dir) => void openSpace(dir)}
                      onCreate={(title, groupId) => void createSpace(title, groupId)}
                      onRename={(dir, title) => void renameSpace(dir, title)}
                      onToast={toast}
                    />
                  </>
                )}
              </aside>
            )}
          </>
        )}
        <main className="app-main relative min-w-0 flex-1 overflow-hidden bg-band">
          {board ? (
            agentPopout ? (
              agent(agentPopout)
            ) : popout === "canvas" ? (
              canvas
            ) : popout && isTerminalId(popout) ? (
              terminal(popout)
            ) : (
              popout ? pluginTile(popoutInstance ?? popout, true) :
              <WorkspaceDock onFocusArtifact={focusArtifact} onPreviewFile={setPreviewFile} onOpenSubagent={openSubagent} plugin={pluginTile} enabled={!modalOpen && !naming} dock={dock} board={board} canvas={canvas} agent={agent} terminal={terminal} session={session} />
            )
          ) : (
            <div className="flex h-full items-center justify-center text-[13px] text-fg-muted">
              {booting ? (
                <span className="flex items-center gap-2">
                  <Loader2 size={15} className="animate-spin" /> Space를 여는 중…
                </span>
              ) : (
                <div className="text-center">
                  <div className="mb-3 text-danger">{bootError ?? "열린 Space가 없습니다"}</div>
                  <button
                    className="btn btn-primary"
                    onClick={() => {
                      setDrawer(0);
                      setSidebarOpen(true);
                      setSidebarEdit({ kind: "new-space" });
                    }}
                  >
                    <Plus size={14} /> 새 Space 만들기
                  </button>
                </div>
              )}
            </div>
          )}

          {dropActive && (
            <div className="pointer-events-none absolute inset-3 z-40 flex items-center justify-center rounded-[12px] border border-dashed border-line-3 bg-tint/[0.02]">
              <div className="floating-pill px-4">여기에 놓아 캔버스에 추가</div>
            </div>
          )}

          {/* Toasts sit below the tile headers: composers, canvas tools and panel actions all live along the bottom edge. */}
          <div className="toasts pointer-events-none absolute left-1/2 z-50 flex w-max max-w-[min(420px,calc(100%_-_2rem))] -translate-x-1/2 flex-col items-center gap-2">
            {toasts.map((t) => (
              <div
                key={t.id}
                className={`glass-panel pop-in scroll-thin pointer-events-auto max-h-[160px] max-w-full overflow-y-auto rounded-[10px] px-3.5 py-2 text-[13px] whitespace-pre-wrap [overflow-wrap:anywhere] shadow-[0_12px_28px_rgba(0,0,0,0.38)] ${
                  t.kind === "error" ? "border border-danger/30 bg-danger-bg text-fg" : "border-[0.5px] border-line-2 bg-base text-fg"
                }`}
              >
                {t.msg}
              </div>
            ))}
          </div>
        </main>
      </div>

      {/* Hidden browser file input (preview mode) */}
      <input
        ref={fileInputRef}
        type="file"
        accept={`image/*,video/*,audio/*,${AUDIO_ACCEPT}`}
        multiple
        className="hidden"
        onChange={(e) => {
          const files = Array.from(e.target.files ?? []);
          e.target.value = "";
          void importBlobs(
            files.map((f) => ({ blob: f, name: f.name })),
            importAtRef.current,
          );
        }}
      />

      {/* Modals */}
      {maskArtifact && board && (
        <MaskEditorModal
          key={maskArtifact.id}
          artifact={maskArtifact}
          spaceDir={board.spaceDir}
          onClose={() => setMaskFor(null)}
          onSaved={onMaskSaved}
          onToast={toast}
        />
      )}
      {previewFile && (
        <LightboxModal file={previewFile} onClose={() => setPreviewFile(null)}
          onAdd={board && !board.artifacts.some(a => a.filePath === previewFile.filePath) ? () => {
            void importPaths([previewFile.filePath], canvasRef.current?.viewportCenter());
            setPreviewFile(null);
          } : undefined} />
      )}
      {lightboxArtifact && (
        <LightboxModal
          artifact={lightboxArtifact}
          spaceDir={board!.spaceDir}
          artifacts={lightboxArtifacts}
          onSelect={setLightboxFor}
          onClose={() => setLightboxFor(null)}
          onOpenMask={(id) => {
            setLightboxFor(null);
            setMaskFor(id);
          }}
          onToast={toast}
          onOpenPanel={recipePanel(lightboxArtifact, panelSpecs) ? () => openFromRecipe(lightboxArtifact.id) : undefined}
        />
      )}
      {dock.palette && !popout && (
        <CommandPalette dock={dock} onOpenSettings={(category) => setSettingsOpen({ category })} onToggleDrawer={() => toggleDrawer(1)} />
      )}
      {settingsOpen && <SettingsModal plugins={plugins} spaceDir={board?.spaceDir} initialCategory={settingsOpen.category} initialSkill={settingsOpen.skill}
        settings={settings} onChange={setSettings} onClose={() => setSettingsOpen(null)} onToast={toast} />}
    </div>
  );
}
