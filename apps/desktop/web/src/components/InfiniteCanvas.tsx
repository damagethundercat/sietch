import { Loader2, Brush, Copy, ExternalLink, FileUp, FolderOpen, Frame, LayoutGrid, Maximize, Maximize2, MessageSquare, Network, Pencil, StickyNote, Trash2 } from "lucide-react";
import {
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type MouseEvent as RMouseEvent,
  type PointerEvent as RPointerEvent,
  type ReactNode,
  type Ref,
} from "react";
import { createPortal, flushSync } from "react-dom";
import { copyText } from "../lib/clipboard";
import { useHostApi } from "../lib/useHostApi";
import { errorText, isTauri, onAgentEvent, onPluginProgress, mediaSrc } from "../api";
import { formatProgressStatus, isCancelError, isCancelling, markJobCancelling, mergeProgress, trackGenerationEnd, trackGenerationStart, useCancellingJobs, useLocalGenerationActive, type ProgressState } from "../lib/activity";
import { endArtifactDrag, moveArtifactDrag } from "../lib/artifactDrag";
import { isAudioPlaying } from "../lib/audio";
import { boundsOf, clamp, gridArrange, intersects, lineageArrange, lineageParents, wirePath, ZOOM_MAX, ZOOM_MIN, type Rect } from "../lib/layout";
import { cardSize, fitView, freeSlot, resizeView, revealView, type Size, type View, type ViewMode } from "../lib/viewport";
import { cardActionItems, matchCardActions, type CardItem } from "../lib/pluginCardActions";
import { collectCardRenderers, matchCardRenderer } from "../lib/pluginCardRenderers";
import type { CanvasArtifact, CanvasNote, CanvasSection, MoveSpec, PluginCardActionSpec, PluginInfo, SelectionSnapshot, SpaceBoard } from "../types";
import { CardActionIcon } from "./canvas/CardActionIcon";
import { ArtifactCard, type ResizeHandle } from "./canvas/ArtifactCard";
import { NoteCard } from "./canvas/NoteCard";
import { MediaThumb } from "./MediaThumb";
import { SECTION_MIN, SECTION_SIZE, SectionFrame } from "./canvas/SectionFrame";
import { QuickPopover, type QuickGenerateRequest } from "./canvas/QuickPopover";

export interface CanvasHandle {
  generate(req: QuickGenerateRequest): Promise<void>;
  screenToWorld(clientX: number, clientY: number): { x: number; y: number };
  viewportCenter(): { x: number; y: number };
  centerOn(id: string): void;
  fit(): void;
}

interface Props {
  ref?: Ref<CanvasHandle>;
  board: SpaceBoard;
  setBoard: (fn: (b: SpaceBoard) => SpaceBoard) => void;
  selection: SelectionSnapshot;
  setSelection: (s: SelectionSnapshot) => void;
  /** The files are on another machine, so there is no folder to show here. */
  isRemote?: boolean;
  /** Height covered by the floating tile header. Overlays and fitting stay below it. */
  topInset?: number;
  shortcutsEnabled: boolean;
  onImport: (world?: { x: number; y: number }) => void;
  onFocusAgent: () => void;
  plugins: PluginInfo[];
  /** Built-in theme that plugin pages on cards branch on. */
  theme: string;
  /** Runs a plugin entry of the context menu. The clicked item comes first. */
  onCardAction: (action: PluginCardActionSpec, items: CardItem[]) => void;
  onOpenMask: (id: string) => void;
  onOpenLightbox: (id: string) => void;
  /** A generation started here finished or failed. Cancelled ones are not reported. */
  onGenerationEnd?: (spaceDir: string, ok: boolean) => void;
  onToast: (msg: string, kind?: "info" | "error") => void;
}

type Drag =
  | { kind: "pending"; id: string; offsetX: number; offsetY: number }
  | { kind: "pan"; sx: number; sy: number; ox: number; oy: number; moved: boolean; clearOnClick: boolean }
  | {
      kind: "move";
      sx: number;
      sy: number;
      aIds: Set<string>;
      nIds: Set<string>;
      moved: boolean;
      clickId: string;
      clickKind: "a" | "n";
      shift: boolean;
      wasSelected: boolean;
      /** Applied on release, so a card dropped on a panel never changes the selection the panel works from. */
      pendingSelection?: SelectionSnapshot;
    }
  | { kind: "marquee"; wx: number; wy: number; base: SelectionSnapshot }
  | { kind: "resize-artifact"; id: string; handle: ResizeHandle; sx: number; sy: number;
      x0: number; y0: number; w0: number; h0: number; aspect: number }
  | { kind: "resize"; id: string; sx: number; sy: number; w0: number; h0: number }
  /** `solo`: Alt was held, so the frame leaves its contents behind. */
  | { kind: "section"; id: string; sx: number; sy: number; contents: Moving; solo: boolean; moved: boolean }
  | { kind: "resize-section"; id: string; handle: ResizeHandle; sx: number; sy: number; from: Rect }
  | { kind: "draw-section"; sx: number; sy: number; wx: number; wy: number };

/** Ids that move together. */
interface Moving {
  aIds: Set<string>;
  nIds: Set<string>;
  sIds: Set<string>;
}
const NONE: ReadonlySet<string> = new Set();
const sectionMoving = (d: Extract<Drag, { kind: "section" }>): Moving =>
  d.solo ? { aIds: new Set(), nIds: new Set(), sIds: new Set([d.id]) } : d.contents;
/** Fully inside, give or take a few pixels. Neighbors that only overlap a section never move with it. */
const INSIDE_SLACK = 4;
const isInside = (item: Rect, frame: Rect) =>
  item.x >= frame.x - INSIDE_SLACK && item.y >= frame.y - INSIDE_SLACK &&
  item.x + item.w <= frame.x + frame.w + INSIDE_SLACK && item.y + item.h <= frame.y + frame.h + INSIDE_SLACK;
/** Space between wrapped items and their section. */
const WRAP_PADDING = 36;
const NO_SECTIONS: CanvasSection[] = [];

/** Free resize. The opposite side stays put. */
function sectionRect({ from, handle, sx, sy }: Extract<Drag, { kind: "resize-section" }>, e: PointerEvent, z: number): Rect {
  const dx = (e.clientX - sx) / z, dy = (e.clientY - sy) / z;
  const west = handle.includes("w"), north = handle.includes("n");
  const w = Math.round(Math.max(SECTION_MIN.w, from.w + (west ? -dx : handle.includes("e") ? dx : 0)));
  const h = Math.round(Math.max(SECTION_MIN.h, from.h + (north ? -dy : handle.includes("s") ? dy : 0)));
  return { x: west ? from.x + from.w - w : from.x, y: north ? from.y + from.h - h : from.y, w, h };
}

/** The dragged area, or `null` while it is still a click. */
function drawnRect(d: Extract<Drag, { kind: "draw-section" }>, e: PointerEvent, to: { x: number; y: number }): Rect | null {
  if (Math.hypot(e.clientX - d.sx, e.clientY - d.sy) < 8) return null;
  const w = Math.max(SECTION_MIN.w, Math.abs(to.x - d.wx)), h = Math.max(SECTION_MIN.h, Math.abs(to.y - d.wy));
  return { x: to.x < d.wx ? d.wx - w : d.wx, y: to.y < d.wy ? d.wy - h : d.wy, w, h };
}

function artifactRect(d: Extract<Drag, { kind: "resize-artifact" }>, e: PointerEvent, z: number) {
  const west = d.handle.includes("w"), north = d.handle.includes("n");
  const across = west || d.handle.includes("e"), down = north || d.handle.includes("s");
  const dx = (e.clientX - d.sx) * (west ? -1 : 1) / z;
  const dy = (e.clientY - d.sy) * (north ? -1 : 1) / z;
  // An edge follows its own axis. A corner projects onto the aspect diagonal so either pointer axis drives it.
  const slope = 1 / d.aspect;
  const grown = !down ? dx : !across ? dy * d.aspect : (dx + dy * slope) / (1 + slope * slope);
  // A card already past a limit keeps its size instead of jumping to the limit.
  const min = Math.min(d.w0, Math.max(120, 80 * d.aspect));
  const max = Math.max(d.w0, Math.min(1600, 1600 * d.aspect));
  const w = clamp(d.w0 + grown, min, max);
  const h = w / d.aspect;
  // The opposite side stays put. The axis an edge does not control grows from its center.
  return {
    id: d.id, w, h,
    x: west ? d.x0 + d.w0 - w : across ? d.x0 : d.x0 + (d.w0 - w) / 2,
    y: north ? d.y0 + d.h0 - h : down ? d.y0 : d.y0 + (d.h0 - h) / 2,
  };
}

/** Below this zoom plugin pages on cards make way for their thumbnails. */
const CARD_PAGE_MIN_ZOOM = 0.25;

const REVEAL_MS = 260;

/** Expected size of a generated card: the requested pixels, else the requested ratio, else a square. */
function expectedSize({ params, aspectRatio }: QuickGenerateRequest): Size {
  const pairs = [[params?.width, params?.height], aspectRatio?.split(":") ?? []];
  for (const pair of pairs) {
    const [w, h] = pair.map(Number);
    if (w > 0 && h > 0 && Number.isFinite(w / h)) return cardSize(w, h);
  }
  return cardSize(1, 1);
}

interface CardProgress extends ProgressState {
  previewPath?: string;
  /** Set when an agent reports a preview: scripts tend to rewrite one file in place. */
  previewRev?: number;
}
function previewSrc({ previewPath, previewRev }: CardProgress) {
  if (!previewPath) return undefined;
  const url = mediaSrc(previewPath);
  // Only asset protocol URLs take a query; browser preview uses data and blob URLs.
  return previewRev && isTauri ? `${url}${url.includes("?") ? "&" : "?"}v=${previewRev}` : url;
}

interface Pending {
  pluginId?: string;
  jobId?: string;
  progress?: CardProgress;
  runId?: string;
  method?: string;
  stage?: string;
  spaceDir: string;
  parentIds: string[];
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
  prompt: string;
}

type Menu =
  | { kind: "empty"; left: number; top: number; wx: number; wy: number }
  | { kind: "artifact"; left: number; top: number; id: string }
  | { kind: "note" | "section"; left: number; top: number; id: string };

const EMPTY_SEL: SelectionSnapshot = { artifactIds: [], noteIds: [] };

function isEditable(t: EventTarget | null) {
  const el = t as HTMLElement | null;
  return !!el && (el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.tagName === "SELECT" || el.isContentEditable);
}

export function InfiniteCanvas({
  ref,
  board,
  isRemote,
  setBoard,
  selection,
  setSelection,
  topInset = 0,
  shortcutsEnabled,
  onImport,
  onFocusAgent,
  plugins,
  theme,
  onCardAction,
  onOpenMask,
  onOpenLightbox,
  onGenerationEnd,
  onToast,
}: Props) {
  const containerRef = useRef<HTMLDivElement>(null);
  const [view, setView] = useState<View>({ x: 0, y: 0, z: 1 });
  const viewRef = useRef(view);
  viewRef.current = view;
  /** The last view that did not come from a resize, and the viewport size it belongs to. */
  const baseRef = useRef<{ view: View; size: Size; mode: ViewMode }>({ view, size: { w: 0, h: 0 }, mode: "fit" });
  /** The viewport size the current view was made for. */
  const sizeRef = useRef<Size>({ w: 0, h: 0 });
  const boardRef = useRef(board);
  boardRef.current = board;
  const selRef = useRef(selection);
  selRef.current = selection;

  const dragRef = useRef<Drag | null>(null);
  const [moveDelta, setMoveDelta] = useState<({ dx: number; dy: number } & Omit<Moving, "sIds"> & { sIds: ReadonlySet<string> }) | null>(null);
  /** Cards held over a plugin panel that takes them. They stay in place on the canvas meanwhile. */
  const [dragPill, setDragPill] = useState<{ x: number; y: number; id: string; count: number } | null>(null);
  useEffect(() => () => {
    if (dragRef.current?.kind === "move") dragRef.current = null;
    endArtifactDrag();
  }, []);
  /** Positions already dropped but not fully saved. The board events in between carry only part of the move. */
  const [settling, setSettling] = useState<ReadonlyMap<string, MoveSpec>>(new Map());
  const [sectionResize, setSectionResize] = useState<(Rect & { id: string }) | null>(null);
  const [sectionDraft, setSectionDraft] = useState<Rect | null>(null);
  const [editingSection, setEditingSection] = useState<string | null>(null);
  /** Either a section or cards and notes are selected, never both. */
  const [selectedSectionId, setSelectedSectionId] = useState<string | null>(null);
  useEffect(() => {
    if (selection.artifactIds.length || selection.noteIds.length) setSelectedSectionId(null);
  }, [selection]);
  /** The card whose plugin page takes the pointer. It lasts as long as the card is selected. */
  const [interactiveCard, setInteractiveCard] = useState<string | null>(null);
  useEffect(() => {
    if (interactiveCard && !selection.artifactIds.includes(interactiveCard)) setInteractiveCard(null);
  }, [selection, interactiveCard]);
  const onInteractive = useCallback((id: string | null) => {
    setInteractiveCard(id);
    if (id) setSelection({ artifactIds: [id], noteIds: [] });
  }, [setSelection]);
  const [marquee, setMarquee] = useState<Rect | null>(null);
  const [artifactResize, setArtifactResize] = useState<ReturnType<typeof artifactRect> | null>(null);
  const [resize, setResize] = useState<{ id: string; w: number; h: number } | null>(null);
  const [hoverId, setHoverId] = useState<string | null>(null);
  const hoverRef = useRef<string | null>(null);
  hoverRef.current = hoverId;
  const [editingNote, setEditingNote] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [editingAnnotationId, setEditingAnnotationId] = useState<string | null>(null);
  const lastPointerRef = useRef<{ x: number; y: number } | null>(null);
  const [placing, setPlacing] = useState<"note" | "section" | null>(null);
  const [pointer, setPointer] = useState({ x: 0, y: 0 });
  const [popover, setPopover] = useState<{
    left: number; top: number; wx: number; wy: number;
  } | null>(null);
  const [menu, setMenu] = useState<Menu | null>(null);
  useEffect(() => {
    if (menu) containerRef.current?.querySelector<HTMLButtonElement>(".menu button")?.focus();
  }, [menu]);
  // Plugins add entries, so the real height is only known once the menu is there.
  useLayoutEffect(() => {
    const canvas = containerRef.current;
    const el = canvas?.querySelector<HTMLElement>(".menu");
    if (!menu || !canvas || !el) return;
    const top = Math.max(topInset + 8, Math.min(menu.top, canvas.clientHeight - el.offsetHeight - 8));
    const left = Math.max(8, Math.min(menu.left, canvas.clientWidth - el.offsetWidth - 8));
    if (top < menu.top || left < menu.left) setMenu({ ...menu, top, left });
  }, [menu, topInset]);
  const pendingPosRef = useRef(new Map<string, { x: number; y: number }>());
  const [jobs, setJobs] = useState<Pending[]>([]);
  const localGenerationActive = useLocalGenerationActive();
  const vramSaver = localGenerationActive || jobs.some((job) => !!job.pluginId);
  const pending = useMemo(() => jobs.filter((p) => p.spaceDir === board.spaceDir), [jobs, board.spaceDir]);
  const [spaceHeld, setSpaceHeld] = useState(false);
  const spaceRef = useRef({ held: false, used: false });
  const [panning, setPanning] = useState(false);

  const api = useHostApi();
  const spaceDir = board.spaceDir;
  const sections = board.sections ?? NO_SECTIONS;

  // ---------------------------------------------------------------- geometry

  const screenToWorld = useCallback((clientX: number, clientY: number) => {
    const r = containerRef.current?.getBoundingClientRect();
    const v = viewRef.current;
    const sx = clientX - (r?.left ?? 0);
    const sy = clientY - (r?.top ?? 0);
    return { x: (sx - v.x) / v.z, y: (sy - v.y) / v.z };
  }, []);

  const viewportCenter = useCallback(() => {
    const r = containerRef.current?.getBoundingClientRect();
    if (!r) return { x: 0, y: 0 };
    return screenToWorld(r.left + r.width / 2, r.top + r.height / 2);
  }, [screenToWorld]);

  const agentJobs = useRef(new Map<string, Pending>());
  const toastRef = useRef(onToast);
  toastRef.current = onToast;

  useEffect(() => {
    const listener = onPluginProgress(e => {
      if (!e.jobId) return;
      setJobs(old => old.map(p => {
        if (p.spaceDir !== e.spaceDir || (p.jobId !== e.jobId && p.id !== e.pendingId && p.id !== e.jobId)) return p;
        return { ...p, pluginId: e.pluginId, jobId: e.jobId, progress: {
          ...e, ...mergeProgress(p.progress, e), previewPath: e.previewPath ?? p.progress?.previewPath,
        } };
      }));
    }).catch(err => toastRef.current(errorText(err), "error"));
    return () => { void listener.then(stop => stop?.()); };
  }, []);

  async function cancelJob(p: Pending) {
    if (!p.pluginId || !p.jobId || cancellingJobs.has(p.jobId)) return;
    markJobCancelling(p.jobId);
    try { await api.cancelPluginJob(p.pluginId, p.jobId); }
    catch (err) { markJobCancelling(p.jobId, false); onToast(errorText(err), "error"); }
  }
  // Shared with the panel and the activity drawer, so a cancel from any of them shows here too.
  const cancelling = useCancellingJobs();
  const cancellingJobs = useMemo(() => new Set(cancelling.split(" ")), [cancelling]);
  const jobsRef = useRef(jobs);
  jobsRef.current = jobs;

  useEffect(() => {
    let active = true;
    const off = onAgentEvent(e => {
      if (!active) return;
      const b = boardRef.current;
      const agents = agentJobs.current;
      const positions = pendingPosRef.current;
      if (e.kind === "artifact_pending") {
        if (e.spaceDir !== b.spaceDir || agents.has(e.pendingId)) return;
        // Mirror store.rs `place()` so the pending card and the committed artifact never jump.
        const parents = b.artifacts.filter(a => e.parentIds.includes(a.id));
        let anchor: { right: number; y: number } | undefined;
        if (parents.length) {
          anchor = {
            right: Math.max(...parents.map(a => a.x + a.w)),
            y: parents.reduce((sum, a) => sum + a.y, 0) / parents.length,
          };
        } else {
          for (const c of [...b.artifacts, ...b.notes]) {
            const right = c.x + c.w;
            if (!anchor || right >= anchor.right) anchor = { right, y: c.y };
          }
        }
        const p: Pending = {
          id: e.pendingId, spaceDir: e.spaceDir, runId: e.runId, parentIds: e.parentIds,
          method: e.method, stage: e.stage, prompt: e.label || "에이전트가 생성 중…",
          w: 330, h: 330, x: anchor ? anchor.right + 64 : 80, y: anchor ? anchor.y : 80,
        };
        const waiting = [...agents.values(), ...jobsRef.current.filter(j => !j.runId)]
          .filter(j => j.spaceDir === b.spaceDir).map(j => ({ ...j, ...positions.get(j.id) }));
        const occupied = [...b.artifacts, ...b.notes, ...waiting];
        let hit;
        while ((hit = occupied.find(a => intersects(p, a)))) p.y = hit.y + hit.h + 32;
        agents.set(p.id, p);
        positions.set(p.id, { x: p.x, y: p.y });
        setJobs(old => [...old, p]);
        return;
      }
      if (e.kind === "artifact_pending_progress") {
        setJobs(old => old.map(p => p.id !== e.pendingId || p.runId !== e.runId ? p : { ...p, progress: {
          ...mergeProgress(p.progress, e),
          previewPath: e.previewPath ?? p.progress?.previewPath,
          previewRev: e.previewPath ? Date.now() : p.progress?.previewRev,
        } }));
        return;
      }
      if (e.kind !== "artifact_committed" && e.kind !== "artifact_pending_done" &&
          e.kind !== "finished" && e.kind !== "error") return;
      for (const [id, p] of agents) {
        if (p.runId !== e.runId) continue;
        if ((e.kind === "artifact_committed" || e.kind === "artifact_pending_done") && e.pendingId !== id) continue;
        const pos = positions.get(id);
        const artifactId = e.kind === "artifact_committed" ? e.artifact.id :
          e.kind === "artifact_pending_done" ? e.artifactId : undefined;
        if (artifactId && pos && (pos.x !== p.x || pos.y !== p.y)) {
          void api.moveArtifacts(p.spaceDir, [{ id: artifactId, ...pos }])
            .catch(err => toastRef.current("위치를 저장하지 못했습니다. " + errorText(err), "error"));
        }
        agents.delete(id);
        positions.delete(id);
        setJobs(old => old.filter(j => j.id !== id));
      }
    });
    return () => { active = false; void off.then(stop => stop()); };
  }, [viewportCenter]);

  const moveView = useCallback((next: View, mode: ViewMode) => {
    const el = containerRef.current;
    viewRef.current = next;
    sizeRef.current = { w: el?.clientWidth ?? 0, h: el?.clientHeight ?? 0 };
    baseRef.current = { view: next, size: sizeRef.current, mode };
    setView(next);
  }, []);

  const fit = useCallback(() => {
    const el = containerRef.current;
    if (!el) return;
    const b = boardRef.current;
    moveView(fitView(boundsOf([...b.artifacts, ...b.notes, ...(b.sections ?? [])]), { w: el.clientWidth, h: el.clientHeight }, topInset), "fit");
  }, [topInset, moveView]);

  const centerOn = useCallback((id: string) => {
    const el = containerRef.current;
    if (!el) return;
    const b = boardRef.current;
    const item: Rect | undefined = b.artifacts.find((a) => a.id === id) ?? b.notes.find((n) => n.id === id);
    if (!item) return;
    const z = Math.max(viewRef.current.z, 0.6);
    moveView({ x: el.clientWidth / 2 - (item.x + item.w / 2) * z, y: (el.clientHeight + topInset) / 2 - (item.y + item.h / 2) * z, z }, "follow");
  }, [topInset, moveView]);

  /** Slides a card that landed out of view into view. Any other movement of the view stops it. */
  const reveal = useCallback((card: Rect) => {
    const el = containerRef.current;
    if (!el?.clientWidth || dragRef.current) return;
    const from = viewRef.current;
    const to = revealView(from, { w: el.clientWidth, h: el.clientHeight }, topInset, card);
    if (!to) return;
    if (document.hidden || matchMedia("(prefers-reduced-motion: reduce)").matches) return moveView(to, "follow");
    const began = performance.now();
    let last = from;
    const step = (now: number) => {
      if (viewRef.current !== last || dragRef.current) return;
      const t = clamp((now - began) / REVEAL_MS, 0, 1);
      const k = 1 - (1 - t) ** 3;
      last = t === 1 ? to : { x: from.x + (to.x - from.x) * k, y: from.y + (to.y - from.y) * k, z: from.z + (to.z - from.z) * k };
      moveView(last, "follow");
      if (t < 1) requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  }, [topInset, moveView]);

  // Fit once per space when it is first shown.
  const fittedFor = useRef<string | null>(null);
  useLayoutEffect(() => {
    if (fittedFor.current === spaceDir) return;
    fittedFor.current = spaceDir;
    setPlacing(null);
    setEditingSection(null);
    setPopover(null);
    setMenu(null);
    setEditingAnnotationId(null);
    setSelectedSectionId(null);
    // Before paint, so the new board never shows through the old viewport.
    fit();
  }, [spaceDir, fit]);
  // A resize starts from the view the user last saw, with the cards and selection they see now.
  const known = useRef<{ dir: string; ids: Set<string> }>({ dir: "", ids: new Set() });
  useLayoutEffect(() => {
    const base = baseRef.current;
    const ids = new Set(board.artifacts.map((a) => a.id));
    const arrived = known.current.dir === spaceDir && board.artifacts.some((a) => !known.current.ids.has(a.id));
    known.current = { dir: spaceDir, ids };
    baseRef.current = { view: viewRef.current, size: sizeRef.current, mode: arrived && base.mode === "manual" ? "follow" : base.mode };
  }, [spaceDir, board.artifacts, board.notes, board.sections, selection]);
  // Tiles resize when they are split, dragged or zoomed. Keep the artwork framed instead of the top-left corner.
  useLayoutEffect(() => {
    const el = containerRef.current!;
    const observer = new ResizeObserver(() => {
      const size = { w: el.clientWidth, h: el.clientHeight };
      const seen = sizeRef.current;
      if (!size.w || !size.h || (size.w === seen.w && size.h === seen.h)) return;
      sizeRef.current = size;
      if (dragRef.current?.kind === "pan") {
        // Keep the drag origin, but refresh culling for the new tile dimensions.
        flushSync(() => setView({ ...viewRef.current }));
        return;
      }
      const { view: from, size: old, mode } = baseRef.current;
      const { artifacts, notes, sections = [] } = boardRef.current;
      const { artifactIds, noteIds } = selRef.current;
      const selected = [...artifacts.filter((a) => artifactIds.includes(a.id)), ...notes.filter((n) => noteIds.includes(n.id))];
      const next = resizeView(from, old, size, topInset, mode, mode === "fit" ? [...artifacts, ...notes, ...sections] : [...artifacts, ...notes], selected);
      viewRef.current = next;
      // Observers run before paint, so the view moves in the same frame as the tile's edge.
      flushSync(() => setView(next));
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [topInset]);

  // ---------------------------------------------------------------- board ops

  const applyMoves = useCallback(
    async (aMoves: MoveSpec[], nMoves: MoveSpec[], sMoves: MoveSpec[] = []) => {
      const saves = [
        ...(sMoves.length ? [() => api.moveSections(spaceDir, sMoves)] : []),
        ...(aMoves.length ? [() => api.moveArtifacts(spaceDir, aMoves)] : []),
        ...(nMoves.length ? [() => api.moveNotes(spaceDir, nMoves)] : []),
      ];
      if (!saves.length) return;
      const am = new Map(aMoves.map((m) => [m.id, m]));
      const nm = new Map(nMoves.map((m) => [m.id, m]));
      setBoard((b) => ({
        ...b,
        artifacts: b.artifacts.map((a) => (am.has(a.id) ? { ...a, ...am.get(a.id)! } : a)),
        notes: b.notes.map((n) => (nm.has(n.id) ? { ...n, ...nm.get(n.id)! } : n)),
        ...(sMoves.length && { sections: b.sections?.map((s) => ({ ...s, ...sMoves.find((m) => m.id === s.id) })) }),
      }));
      const held = saves.length > 1 ? [...aMoves, ...nMoves, ...sMoves] : [];
      if (held.length) setSettling((old) => new Map([...old, ...held.map((m) => [m.id, m] as const)]));
      try {
        let saved: SpaceBoard | undefined;
        for (const save of saves) saved = await save();
        if (saved && held.length) {
          const next = saved;
          setBoard((b) => (b.spaceDir === next.spaceDir && b.seq <= next.seq ? next : b));
        }
      } catch (err) {
        onToast(`위치를 저장하지 못했습니다: ${errorText(err)}`, "error");
        // Part of the group may have been saved.
        if (held.length) await api.getBoard(spaceDir).then((next) => setBoard((b) => (b.spaceDir === next.spaceDir ? next : b)), () => {});
      } finally {
        // A newer drop of the same item owns its entry.
        if (held.length) setSettling((old) => new Map([...old].filter(([, m]) => !held.includes(m))));
      }
    },
    [setBoard, spaceDir, onToast],
  );

  const deleteItems = useCallback(
    async (artifactIds: string[], noteIds: string[]) => {
      if (!artifactIds.length && !noteIds.length) return;
      const as = new Set(artifactIds);
      const ns = new Set(noteIds);
      setBoard((b) => ({ ...b, artifacts: b.artifacts.filter((a) => !as.has(a.id)), notes: b.notes.filter((n) => !ns.has(n.id)) }));
      const s = selRef.current;
      setSelection({ artifactIds: s.artifactIds.filter((id) => !as.has(id)), noteIds: s.noteIds.filter((id) => !ns.has(id)) });
      try {
        if (artifactIds.length) await api.deleteArtifacts(spaceDir, artifactIds);
        if (noteIds.length) await api.deleteNotes(spaceDir, noteIds);
      } catch (err) {
        onToast(`삭제하지 못했습니다: ${errorText(err)}`, "error");
        api.getBoard(spaceDir).then((b) => setBoard(() => b), () => {});
      }
    },
    [setBoard, setSelection, spaceDir, onToast],
  );

  const deleteSelected = useCallback(() => {
    const s = selRef.current;
    void deleteItems(s.artifactIds, s.noteIds);
  }, [deleteItems]);

  const addNoteAt = useCallback(
    async (wx: number, wy: number) => {
      try {
        const note = await api.upsertNote({ spaceDir, text: "", x: Math.round(wx - 120), y: Math.round(wy - 80), w: 240, h: 160 });
        setBoard((b) => (b.notes.some((n) => n.id === note.id) ? b : { ...b, notes: [...b.notes, note] }));
        setSelection({ artifactIds: [], noteIds: [note.id] });
        setDraft(note.text);
        setEditingNote(note.id);
      } catch (err) {
        onToast(`메모를 만들지 못했습니다: ${errorText(err)}`, "error");
      }
    },
    [spaceDir, setBoard, setSelection, onToast],
  );

  const selectSection = useCallback((id: string) => {
    setSelection(EMPTY_SEL);
    setSelectedSectionId(id);
  }, [setSelection]);

  const addSection = useCallback(
    async (rect: Rect) => {
      const count = boardRef.current.sections?.length ?? 0;
      try {
        const section = await api.upsertSection({
          spaceDir, title: `섹션 ${count + 1}`, x: Math.round(rect.x), y: Math.round(rect.y), w: Math.round(rect.w), h: Math.round(rect.h),
        });
        setBoard((b) => (b.spaceDir !== spaceDir || b.sections?.some((s) => s.id === section.id) ? b : { ...b, sections: [...(b.sections ?? []), section] }));
        if (boardRef.current.spaceDir !== spaceDir) return;
        selectSection(section.id);
        setEditingSection(section.id);
      } catch (err) {
        onToast(`섹션을 만들지 못했습니다: ${errorText(err)}`, "error");
      }
    },
    [spaceDir, setBoard, onToast, selectSection],
  );
  /** Frames the selected cards and notes in a new section. */
  const wrapSelection = () => {
    const { artifacts, notes } = boardRef.current;
    const { artifactIds, noteIds } = selRef.current;
    const b = boundsOf([...artifacts.filter((a) => artifactIds.includes(a.id)), ...notes.filter((n) => noteIds.includes(n.id))]);
    if (!b || dragRef.current) return;
    closeOverlays();
    // Cleared first, so a second press cannot wrap the same items again.
    setSelection(EMPTY_SEL);
    void addSection({ x: b.x - WRAP_PADDING, y: b.y - WRAP_PADDING, w: b.w + WRAP_PADDING * 2, h: b.h + WRAP_PADDING * 2 });
  };
  const addSectionAt = (x: number, y: number) => addSection({ x: x - SECTION_SIZE.w / 2, y: y - SECTION_SIZE.h / 2, ...SECTION_SIZE });

  const onSectionTitleDone = useCallback(
    (id: string, value: string | null) => {
      setEditingSection((cur) => (cur === id ? null : cur));
      const s = boardRef.current.sections?.find((item) => item.id === id);
      const title = value?.trim();
      if (!s || !title || title === s.title) return;
      const put = (from: string, to: string) =>
        setBoard((b) => (b.spaceDir !== spaceDir ? b : { ...b, sections: b.sections?.map((item) => (item.id === id && item.title === from ? { ...item, title: to } : item)) }));
      put(s.title, title);
      api.upsertSection({ spaceDir, id, title, x: s.x, y: s.y, w: s.w, h: s.h, color: s.color }).catch((err) => {
        put(title, s.title);
        onToast(`섹션 이름을 저장하지 못했습니다: ${errorText(err)}`, "error");
      });
    },
    [setBoard, spaceDir, onToast],
  );

  /** Removes the frame only. The cards inside stay where they are. */
  const deleteSection = (id: string) => {
    setBoard((b) => ({ ...b, sections: b.sections?.filter((s) => s.id !== id) }));
    api.deleteSections(spaceDir, [id]).catch((err) => {
      onToast(`섹션을 삭제하지 못했습니다: ${errorText(err)}`, "error");
      api.getBoard(spaceDir).then((next) => setBoard((b) => (b.spaceDir === next.spaceDir ? next : b)), () => {});
    });
  };

  const commitNote = useCallback(() => {
    const id = editingNote;
    if (!id) return;
    setEditingNote(null);
    const n = boardRef.current.notes.find((x) => x.id === id);
    if (!n) return;
    const text = draft;
    if (!text.trim() && !n.text.trim()) {
      void deleteItems([], [id]);
      return;
    }
    if (text === n.text) return;
    setBoard((b) => ({ ...b, notes: b.notes.map((x) => (x.id === id ? { ...x, text } : x)) }));
    api.upsertNote({ spaceDir, id, text, x: n.x, y: n.y, w: n.w, h: n.h }).catch((err) => onToast(`메모를 저장하지 못했습니다: ${errorText(err)}`, "error"));
  }, [editingNote, draft, deleteItems, setBoard, spaceDir, onToast]);

  const startEditNote = useCallback((id: string) => {
    const n = boardRef.current.notes.find((x) => x.id === id);
    if (!n) return;
    setDraft(n.text);
    setEditingNote(id);
  }, []);

  const onAnnotationDone = useCallback(
    (id: string, value: string | null) => {
      setEditingAnnotationId((cur) => (cur === id ? null : cur));
      const a = boardRef.current.artifacts.find((x) => x.id === id);
      if (value === null || !a) return;
      const before = a.annotation;
      const annotation = value.trim() || undefined;
      if (annotation === before) return;
      const put = (from: string | undefined, to: string | undefined) =>
        setBoard((b) => (b.spaceDir !== spaceDir ? b : { ...b, artifacts: b.artifacts.map((x) => (x.id === id && x.annotation === from ? { ...x, annotation: to } : x)) }));
      put(before, annotation);
      api.updateArtifactAnnotation(spaceDir, id, annotation ?? null).catch((err) => {
        put(annotation, before);
        onToast(`주석을 저장하지 못했습니다: ${errorText(err)}`, "error");
      });
    },
    [setBoard, spaceDir, onToast],
  );

  /** Runs a file command of the OS on one artifact. */
  const fileAction = (run: Promise<void>, failed: string, done?: string) => {
    setMenu(null);
    run.then(() => done && onToast(done), (err) => onToast(`${failed}: ${errorText(err)}`, "error"));
  };

  const arrangeGrid = useCallback(() => {
    const b = boardRef.current;
    const s = selRef.current;
    const useSel = s.artifactIds.length + s.noteIds.length >= 2;
    const arts = useSel ? (s.artifactIds.map((id) => b.artifacts.find((a) => a.id === id)).filter(Boolean) as CanvasArtifact[]) : b.artifacts;
    const notes = useSel ? (s.noteIds.map((id) => b.notes.find((n) => n.id === id)).filter(Boolean) as CanvasNote[]) : b.notes;
    const sorted = useSel ? arts : [...arts].sort((p, q) => p.y - q.y || p.x - q.x);
    const m = gridArrange(sorted, notes);
    void applyMoves(m.artifacts, m.notes);
  }, [applyMoves]);

  const arrangeLineage = useCallback(() => {
    void applyMoves(lineageArrange(boardRef.current.artifacts), []);
  }, [applyMoves]);

  const generate = useCallback(
    async (req: QuickGenerateRequest, wx: number, wy: number) => {
      const parentIds = req.referenceIds;
      const { w, h } = expectedSize(req);
      const waiting = jobsRef.current.filter((j) => j.spaceDir === spaceDir).map((j) => ({ ...j, ...pendingPosRef.current.get(j.id) }));
      const { x, y } = freeSlot(
        { x: Math.round(wx - w / 2), y: Math.round(wy - h / 2), w, h },
        [...boardRef.current.artifacts, ...boardRef.current.notes, ...waiting],
      );
      const pid = `pending-${req.jobId ?? crypto.randomUUID()}`;
      pendingPosRef.current.set(pid, { x, y });
      const job: Pending = { id: pid, jobId: req.jobId, pluginId: req.pluginId, spaceDir, parentIds, x, y, w, h, prompt: req.prompt };
      // A second request before the next render must see this one.
      jobsRef.current = [...jobsRef.current, job];
      setJobs((p) => [...p, job]);
      const activity = trackGenerationStart({ ...req, spaceDir });
      try {
        const art = await api.generateImage({
          spaceDir,
          modelId: req.modelId,
          params: req.params,
          jobId: req.jobId,
          prompt: req.prompt,
          aspectRatio: req.aspectRatio,
          imageSize: req.imageSize,
          parentIds: parentIds.length ? parentIds : undefined,
          targetX: x,
          targetY: y,
        });
        const snapshot = req.pluginId && req.jobId
          ? await api.getBoard(spaceDir).catch(err => {
              onToast(errorText(err), "error");
              return undefined;
            })
          : undefined;
        const batch = [art, ...(snapshot?.artifacts.filter(a => a.id !== art.id && a.recipe?.jobId === req.jobId) ?? [])];
        const latest = pendingPosRef.current.get(pid) ?? { x, y };
        const moved = latest.x !== x || latest.y !== y;
        const results = batch.map(a => moved ? { ...a, x: a.x + latest.x - x, y: a.y + latest.y - y } : a);
        // Board events can arrive before the response. Preserve unrelated edits.
        setBoard(b => {
          if (b.spaceDir !== spaceDir) return b;
          const missing = new Map(results.map(a => [a.id, a]));
          const artifacts = b.artifacts.map(a => {
            const result = missing.get(a.id);
            missing.delete(a.id);
            return moved && result ? { ...a, x: result.x, y: result.y } : a;
          });
          return { ...b, artifacts: [...artifacts, ...missing.values()] };
        });
        if (boardRef.current.spaceDir === spaceDir) {
          setSelection({ artifactIds: results.map(a => a.id), noteIds: [] });
          reveal(results[0]);
        }
        if (moved) {
          void api.moveArtifacts(spaceDir, results.map(({ id, x, y }) => ({ id, x, y }))).catch((err) =>
            onToast("위치를 저장하지 못했습니다. " + errorText(err), "error"));
        }
        onGenerationEnd?.(spaceDir, true);
      } catch (err) {
        if (isCancelling(activity) || isCancelError(err)) onToast("생성을 취소했습니다.");
        else {
          onToast(`생성 실패: ${errorText(err)}`, "error");
          onGenerationEnd?.(spaceDir, false);
        }
        throw err;
      } finally {
        trackGenerationEnd(activity);
        pendingPosRef.current.delete(pid);
        setJobs((p) => p.filter((x) => x.id !== pid));
      }
    },
    [spaceDir, setBoard, setSelection, onToast, onGenerationEnd, reveal],
  );
  useImperativeHandle(ref, () => ({
    screenToWorld, viewportCenter, centerOn, fit,
    generate(req) {
      const { x, y } = viewportCenter();
      return generate(req, x, y);
    },
  }), [screenToWorld, viewportCenter, centerOn, fit, generate]);

  // ---------------------------------------------------------------- pointer handling

  const handlers = useRef({ move: (_e: PointerEvent) => {}, up: (_e: PointerEvent) => {} });

  const onWinMove = useCallback((e: PointerEvent) => handlers.current.move(e), []);
  const onWinUp = useCallback(
    (e: PointerEvent) => {
      window.removeEventListener("pointermove", onWinMove);
      window.removeEventListener("pointerup", onWinUp);
      window.removeEventListener("pointercancel", onWinUp);
      handlers.current.up(e);
    },
    [onWinMove],
  );

  const beginDrag = (d: Drag) => {
    dragRef.current = d;
    containerRef.current?.toggleAttribute("data-dragging", true);
    window.addEventListener("pointermove", onWinMove);
    window.addEventListener("pointerup", onWinUp);
    window.addEventListener("pointercancel", onWinUp);
  };

  handlers.current.move = (e: PointerEvent) => {
    const d = dragRef.current;
    if (!d) return;
    if (d.kind === "pan") {
      const dx = e.clientX - d.sx;
      const dy = e.clientY - d.sy;
      if (!d.moved && Math.hypot(dx, dy) < 3) return;
      if (!d.moved) setPanning(true);
      d.moved = true;
      if (spaceRef.current.held) spaceRef.current.used = true;
      moveView({ ...viewRef.current, x: d.ox + dx, y: d.oy + dy }, "manual");
    } else if (d.kind === "pending") {
      if (!pendingPosRef.current.has(d.id)) return;
      const world = screenToWorld(e.clientX, e.clientY);
      const next = { x: Math.round(world.x - d.offsetX), y: Math.round(world.y - d.offsetY) };
      pendingPosRef.current.set(d.id, next);
      setJobs((items) => items.map((p) => p.id === d.id ? { ...p, ...next } : p));
    } else if (d.kind === "move") {
      const z = viewRef.current.z;
      const dx = (e.clientX - d.sx) / z;
      const dy = (e.clientY - d.sy) / z;
      if (!d.moved && Math.hypot(e.clientX - d.sx, e.clientY - d.sy) < 3) return;
      d.moved = true;
      const over = d.aIds.size > 0 && moveArtifactDrag(d.aIds, e.clientX, e.clientY);
      setDragPill(over ? { x: e.clientX, y: e.clientY, id: d.clickKind === "a" ? d.clickId : [...d.aIds][0], count: d.aIds.size } : null);
      setMoveDelta(over ? null : { dx, dy, aIds: d.aIds, nIds: d.nIds, sIds: NONE });
    } else if (d.kind === "section") {
      if (!d.moved && Math.hypot(e.clientX - d.sx, e.clientY - d.sy) < 3) return;
      d.moved = true;
      // Kept once pressed: letting go of Alt just before the mouse must not pull the contents along.
      d.solo ||= e.altKey;
      const z = viewRef.current.z;
      setMoveDelta({ dx: (e.clientX - d.sx) / z, dy: (e.clientY - d.sy) / z, ...sectionMoving(d) });
    } else if (d.kind === "resize-section") {
      setSectionResize({ id: d.id, ...sectionRect(d, e, viewRef.current.z) });
    } else if (d.kind === "draw-section") {
      setSectionDraft(drawnRect(d, e, screenToWorld(e.clientX, e.clientY)));
    } else if (d.kind === "marquee") {
      const p = screenToWorld(e.clientX, e.clientY);
      const rect = { x: Math.min(d.wx, p.x), y: Math.min(d.wy, p.y), w: Math.abs(p.x - d.wx), h: Math.abs(p.y - d.wy) };
      setMarquee(rect);
      const b = boardRef.current;
      const hitA = b.artifacts.filter((a) => intersects(rect, a)).map((a) => a.id);
      const hitN = b.notes.filter((n) => intersects(rect, n)).map((n) => n.id);
      setSelection({
        artifactIds: [...d.base.artifactIds, ...hitA.filter((id) => !d.base.artifactIds.includes(id))],
        noteIds: [...d.base.noteIds, ...hitN.filter((id) => !d.base.noteIds.includes(id))],
      });
    } else if (d.kind === "resize-artifact") {
      setArtifactResize(artifactRect(d, e, viewRef.current.z));
    } else if (d.kind === "resize") {
      const z = viewRef.current.z;
      setResize({
        id: d.id,
        w: Math.round(clamp(d.w0 + (e.clientX - d.sx) / z, 160, 900)),
        h: Math.round(clamp(d.h0 + (e.clientY - d.sy) / z, 100, 900)),
      });
    }
  };

  handlers.current.up = (e: PointerEvent) => {
    const d = dragRef.current;
    if (d?.kind === "pending" && e.type === "pointerup") handlers.current.move(e);
    dragRef.current = null;
    containerRef.current?.toggleAttribute("data-dragging", false);
    if (!d) return;
    if (d.kind === "pan") {
      setPanning(false);
      if (!d.moved && d.clearOnClick) {
        setSelection(EMPTY_SEL);
        setSelectedSectionId(null);
      }
    } else if (d.kind === "move") {
      setMoveDelta(null);
      setDragPill(null);
      const over = d.moved && d.aIds.size > 0 && moveArtifactDrag(d.aIds, e.clientX, e.clientY);
      endArtifactDrag(e.type === "pointerup");
      if (over) return;
      if (d.pendingSelection) setSelection(d.pendingSelection);
      if (d.moved) {
        const z = viewRef.current.z;
        const dx = Math.round((e.clientX - d.sx) / z);
        const dy = Math.round((e.clientY - d.sy) / z);
        const b = boardRef.current;
        const aMoves = b.artifacts.filter((a) => d.aIds.has(a.id)).map((a) => ({ id: a.id, x: a.x + dx, y: a.y + dy }));
        const nMoves = b.notes.filter((n) => d.nIds.has(n.id)).map((n) => ({ id: n.id, x: n.x + dx, y: n.y + dy }));
        void applyMoves(aMoves, nMoves);
      } else if (!d.shift && d.wasSelected) {
        // Plain click on an already-selected item collapses selection to it.
        setSelection(d.clickKind === "a" ? { artifactIds: [d.clickId], noteIds: [] } : { artifactIds: [], noteIds: [d.clickId] });
      }
    } else if (d.kind === "section") {
      setMoveDelta(null);
      if (!d.moved || e.type !== "pointerup") return;
      const z = viewRef.current.z;
      const dx = Math.round((e.clientX - d.sx) / z);
      const dy = Math.round((e.clientY - d.sy) / z);
      const b = boardRef.current;
      const moving = sectionMoving(d);
      const shift = (items: (Rect & { id: string })[], ids: Set<string>) =>
        items.filter((it) => ids.has(it.id)).map((it) => ({ id: it.id, x: it.x + dx, y: it.y + dy }));
      void applyMoves(shift(b.artifacts, moving.aIds), shift(b.notes, moving.nIds), shift(b.sections ?? [], moving.sIds));
    } else if (d.kind === "resize-section") {
      setSectionResize(null);
      if (e.type === "pointerup" && (e.clientX !== d.sx || e.clientY !== d.sy))
        void applyMoves([], [], [{ id: d.id, ...sectionRect(d, e, viewRef.current.z) }]);
    } else if (d.kind === "draw-section") {
      setSectionDraft(null);
      if (e.type !== "pointerup") return;
      const rect = drawnRect(d, e, screenToWorld(e.clientX, e.clientY));
      void (rect ? addSection(rect) : addSectionAt(d.wx, d.wy));
    } else if (d.kind === "marquee") {
      setMarquee(null);
    } else if (d.kind === "resize-artifact") {
      setArtifactResize(null);
      if (e.type === "pointerup" && (e.clientX !== d.sx || e.clientY !== d.sy)) {
        const r = artifactRect(d, e, viewRef.current.z);
        void applyMoves([{ id: r.id, x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.w), h: Math.round(r.h) }], []);
      } else if (e.type === "pointerup") {
        // A plain click on the border still selects the card.
        setSelection({ artifactIds: [d.id], noteIds: [] });
      }
    } else if (d.kind === "resize") {
      setResize((r) => {
        if (r) {
          const n = boardRef.current.notes.find((x) => x.id === r.id);
          if (n) void applyMoves([], [{ id: n.id, x: n.x, y: n.y, w: r.w, h: r.h }]);
        }
        return null;
      });
    }
  };

  const startPan = (e: RPointerEvent, clearOnClick: boolean) => {
    const v = viewRef.current;
    beginDrag({ kind: "pan", sx: e.clientX, sy: e.clientY, ox: v.x, oy: v.y, moved: false, clearOnClick });
  };

  const closeOverlays = () => {
    setPopover(null);
    setMenu(null);
  };

  const onCanvasPointerDown = (e: RPointerEvent<HTMLDivElement>) => {
    if ((e.target as HTMLElement).closest("[data-overlay]")) return;
    closeOverlays();
    if (e.button === 1 || (e.button === 0 && spaceRef.current.held)) {
      e.preventDefault();
      startPan(e, false);
      return;
    }
    if (e.button !== 0) return;
    if (e.shiftKey) {
      const p = screenToWorld(e.clientX, e.clientY);
      beginDrag({ kind: "marquee", wx: p.x, wy: p.y, base: selRef.current });
      return;
    }
    startPan(e, true);
  };

  const onItemPointerDown = useCallback(
    (e: RPointerEvent<HTMLDivElement>, id: string, kind: "a" | "n") => {
      e.stopPropagation();
      setPopover(null);
      setMenu(null);
      if (e.button === 1 || (e.button === 0 && spaceRef.current.held)) {
        e.preventDefault();
        const v = viewRef.current;
        beginDrag({ kind: "pan", sx: e.clientX, sy: e.clientY, ox: v.x, oy: v.y, moved: false, clearOnClick: false });
        return;
      }
      if (e.button !== 0) return;
      const s = selRef.current;
      const list = kind === "a" ? s.artifactIds : s.noteIds;
      const wasSelected = list.includes(id);
      let next = s;
      let pendingSelection: SelectionSnapshot | undefined;
      if (e.shiftKey) {
        const toggled = wasSelected ? list.filter((x) => x !== id) : [...list, id];
        next = kind === "a" ? { ...s, artifactIds: toggled } : { ...s, noteIds: toggled };
        setSelection(next);
        if (wasSelected) return;
      } else if (!wasSelected) {
        next = kind === "a" ? { artifactIds: [id], noteIds: [] } : { artifactIds: [], noteIds: [id] };
        if (kind === "a") pendingSelection = next;
        else setSelection(next);
      }
      beginDrag({
        kind: "move",
        sx: e.clientX,
        sy: e.clientY,
        aIds: new Set(next.artifactIds),
        nIds: new Set(next.noteIds),
        moved: false,
        clickId: id,
        clickKind: kind,
        shift: e.shiftKey,
        wasSelected,
        pendingSelection,
      });
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [setSelection],
  );

  const onArtifactPointerDown = useCallback((e: RPointerEvent<HTMLDivElement>, id: string) => onItemPointerDown(e, id, "a"), [onItemPointerDown]);
  const onNotePointerDown = useCallback((e: RPointerEvent<HTMLDivElement>, id: string) => onItemPointerDown(e, id, "n"), [onItemPointerDown]);

  const onDeleteArtifact = useCallback((id: string) => void deleteItems([id], []), [deleteItems]);

  const onArtifactResizeStart = useCallback((e: RPointerEvent<HTMLDivElement>, id: string, handle: ResizeHandle) => {
    const a = boardRef.current.artifacts.find((item) => item.id === id);
    // Panning, shift-selecting and the context menu work on the border as on the rest of the card.
    if (!a || e.button !== 0 || !e.isPrimary || e.shiftKey || spaceRef.current.held) return;
    e.stopPropagation();
    closeOverlays();
    e.currentTarget.setPointerCapture(e.pointerId);
    // Saved sizes are whole pixels. The natural ratio keeps repeated resizes from drifting, unless the card has its own.
    const box = a.w / a.h, natural = a.width / a.height;
    beginDrag({ kind: "resize-artifact", id, handle, sx: e.clientX, sy: e.clientY,
      x0: a.x, y0: a.y, w0: a.w, h0: a.h,
      aspect: Math.abs(natural / box - 1) < 0.01 ? natural : box });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const onNoteResizeStart = useCallback(
    (e: RPointerEvent<HTMLDivElement>, id: string) => {
      const n = boardRef.current.notes.find((x) => x.id === id);
      if (!n || e.button !== 0) return;
      beginDrag({ kind: "resize", id, sx: e.clientX, sy: e.clientY, w0: n.w, h0: n.h });
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [],
  );

  /** Panning works on a section as on the canvas behind it: those presses are left to the canvas. */
  const sectionPress = (e: RPointerEvent<HTMLElement>, id: string) => {
    if (e.button !== 0 || !e.isPrimary || spaceRef.current.held) return undefined;
    e.stopPropagation();
    closeOverlays();
    selectSection(id);
    return boardRef.current.sections?.find((s) => s.id === id);
  };

  const onSectionPointerDown = useCallback((e: RPointerEvent<HTMLElement>, id: string) => {
    const section = sectionPress(e, id);
    if (!section) return;
    const { artifacts, notes, sections = [] } = boardRef.current;
    const inside = (items: (Rect & { id: string })[]) => items.filter((it) => isInside(it, section)).map((it) => it.id);
    const smaller = sections.filter((s) => s.w * s.h < section.w * section.h);
    beginDrag({ kind: "section", id, sx: e.clientX, sy: e.clientY, moved: false, solo: e.altKey,
      contents: { aIds: new Set(inside(artifacts)), nIds: new Set(inside(notes)), sIds: new Set([id, ...inside(smaller)]) } });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const onSectionResizeStart = useCallback((e: RPointerEvent<HTMLElement>, id: string, handle: ResizeHandle) => {
    const s = sectionPress(e, id);
    if (s) beginDrag({ kind: "resize-section", id, handle, sx: e.clientX, sy: e.clientY, from: { x: s.x, y: s.y, w: s.w, h: s.h } });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const localPoint = (clientX: number, clientY: number, w: number, h: number) => {
    const r = containerRef.current!.getBoundingClientRect();
    return {
      left: clamp(clientX - r.left, 8, Math.max(8, r.width - w - 8)),
      top: clamp(clientY - r.top, topInset + 8, Math.max(topInset + 8, r.height - h - 8)),
    };
  };

  const artifactsById = useMemo(() => new Map(board.artifacts.map((a) => [a.id, a])), [board.artifacts]);
  const onCanvasDoubleClick = (e: RMouseEvent<HTMLDivElement>) => {
    if ((e.target as HTMLElement).closest("[data-item],[data-overlay]")) return;
    const w = screenToWorld(e.clientX, e.clientY);
    const pos = localPoint(e.clientX, e.clientY, 216, 120);
    setMenu(null);
    setPopover({ ...pos, wx: w.x, wy: w.y });
  };

  const onCanvasContextMenu = (e: RMouseEvent<HTMLDivElement>) => {
    e.preventDefault();
    if ((e.target as HTMLElement).closest("[data-item],[data-overlay]")) return;
    const w = screenToWorld(e.clientX, e.clientY);
    setPopover(null);
    setMenu({ kind: "empty", ...localPoint(e.clientX, e.clientY, 220, 200), wx: w.x, wy: w.y });
  };

  const onArtifactContextMenu = useCallback((e: RMouseEvent<HTMLDivElement>, id: string) => {
    e.preventDefault();
    e.stopPropagation();
    if (!selRef.current.artifactIds.includes(id)) setSelection({ artifactIds: [id], noteIds: [] });
    setPopover(null);
    setMenu({ kind: "artifact", ...localPoint(e.clientX, e.clientY, 220, 292), id });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [setSelection]);

  const onNoteContextMenu = useCallback((e: RMouseEvent<HTMLDivElement>, id: string) => {
    e.preventDefault();
    e.stopPropagation();
    if (!selRef.current.noteIds.includes(id)) setSelection({ artifactIds: [], noteIds: [id] });
    setPopover(null);
    setMenu({ kind: "note", ...localPoint(e.clientX, e.clientY, 220, 150), id });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [setSelection]);

  const onSectionContextMenu = useCallback((e: RMouseEvent<HTMLElement>, id: string) => {
    e.preventDefault();
    e.stopPropagation();
    selectSection(id);
    setPopover(null);
    setMenu({ kind: "section", ...localPoint(e.clientX, e.clientY, 220, 80), id });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  /** The next press on the canvas puts a note or section there. */
  const startPlacing = (what: "note" | "section") => {
    const el = containerRef.current;
    if (!el || dragRef.current) return;
    closeOverlays();
    setPointer(lastPointerRef.current ?? { x: el.clientWidth / 2, y: el.clientHeight / 2 });
    setPlacing(what);
  };

  // Wheel zoom (non-passive so we can preventDefault).
  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      if ((e.target as HTMLElement).closest("[data-overlay]")) return;
      e.preventDefault();
      const r = el.getBoundingClientRect();
      const mx = e.clientX - r.left;
      const my = e.clientY - r.top;
      const unit = e.deltaMode === 1 ? 16 : 1;
      const factor = Math.exp(-e.deltaY * unit * (e.ctrlKey ? 0.01 : 0.0015));
      const v = viewRef.current;
      const z = clamp(v.z * factor, ZOOM_MIN, ZOOM_MAX);
      const k = z / v.z;
      moveView({ x: mx - (mx - v.x) * k, y: my - (my - v.y) * k, z }, "manual");
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [moveView]);

  // ---------------------------------------------------------------- keyboard

  const keyHandlers = useRef({ down: (_e: KeyboardEvent) => {}, up: (_e: KeyboardEvent) => {} });
  keyHandlers.current.down = (e: KeyboardEvent) => {
    if (!shortcutsEnabled || isEditable(e.target) || !containerRef.current?.getClientRects().length) return;
    if (document.querySelector(".picker-menu:popover-open")) return;
    if (e.target instanceof Element && e.target.closest("button,[role=tab]") && !["t", "f"].includes(e.key.toLowerCase()) && !placing) return;
    if (e.key === " ") {
      e.preventDefault();
      if (!spaceRef.current.held) {
        spaceRef.current = { held: true, used: false };
        setSpaceHeld(true);
      }
      return;
    }
    if (e.ctrlKey || e.metaKey || e.altKey) {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") {
        e.preventDefault();
        const b = boardRef.current;
        setSelection({ artifactIds: b.artifacts.map((a) => a.id), noteIds: b.notes.map((n) => n.id) });
      }
      return;
    }
    // By physical key: Shift changes e.key by keyboard layout.
    if (e.shiftKey && e.code === "Digit1") {
      e.preventDefault();
      fit();
      return;
    }
    switch (e.key) {
      case "f":
      case "F":
        e.preventDefault();
        if (!selRef.current.artifactIds.length && !selRef.current.noteIds.length) startPlacing("section");
        else if (!e.repeat) wrapSelection();
        break;
      case "t":
      case "T":
        e.preventDefault();
        startPlacing("note");
        break;
      case "Delete":
      case "Backspace":
        if (selRef.current.artifactIds.length || selRef.current.noteIds.length) {
          e.preventDefault();
          deleteSelected();
        } else if (selectedSectionId && !dragRef.current && sections.some((s) => s.id === selectedSectionId)) {
          e.preventDefault();
          deleteSection(selectedSectionId);
        }
        break;
      case "Escape":
        if (placing) setPlacing(null);
        else if (popover || menu) closeOverlays();
        else if (interactiveCard) setInteractiveCard(null);
        else {
          setSelection(EMPTY_SEL);
          setSelectedSectionId(null);
        }
        break;
    }
  };
  keyHandlers.current.up = (e: KeyboardEvent) => {
    if (e.key !== " ") return;
    const s = spaceRef.current;
    const wasHeld = s.held;
    spaceRef.current = { held: false, used: false };
    setSpaceHeld(false);
    if (!wasHeld || s.used || !shortcutsEnabled || isEditable(e.target)) return;
    const b = boardRef.current;
    const hov = hoverRef.current;
    const target = (hov && b.artifacts.some((a) => a.id === hov) ? hov : null) ?? (selRef.current.artifactIds.length === 1 ? selRef.current.artifactIds[0] : null);
    if (target) onOpenLightbox(target);
  };
  useEffect(() => {
    const down = (e: KeyboardEvent) => keyHandlers.current.down(e);
    const up = (e: KeyboardEvent) => keyHandlers.current.up(e);
    const blur = () => {
      spaceRef.current = { held: false, used: false };
      setSpaceHeld(false);
    };
    window.addEventListener("keydown", down);
    window.addEventListener("keyup", up);
    window.addEventListener("blur", blur);
    return () => {
      window.removeEventListener("keydown", down);
      window.removeEventListener("keyup", up);
      window.removeEventListener("blur", blur);
    };
  }, []);

  // ---------------------------------------------------------------- derived render data

  const pos = useCallback(
    (kind: "a" | "n" | "s", item: { id: string; x: number; y: number }) => {
      const { x, y } = settling.get(item.id) ?? item;
      if (moveDelta?.[`${kind}Ids`].has(item.id)) return { x: x + moveDelta.dx, y: y + moveDelta.dy };
      return { x, y };
    },
    [moveDelta, settling],
  );

  const selIndex = useMemo(() => new Map(selection.artifactIds.map((id, i) => [id, i])), [selection.artifactIds]);
  const selNotes = useMemo(() => new Set(selection.noteIds), [selection.noteIds]);

  const artifacts = useMemo(() => artifactResize
    ? board.artifacts.map((a) => a.id === artifactResize.id ? { ...a, ...artifactResize } : a)
    : board.artifacts, [board.artifacts, artifactResize]);

  const cardRenderers = useMemo(() => collectCardRenderers(plugins), [plugins]);
  const rendererOf = useMemo(() => new Map(cardRenderers.length
    ? board.artifacts.map((a) => [a.id, matchCardRenderer(a, cardRenderers) ?? undefined]) : []), [board.artifacts, cardRenderers]);

  // Keep all board geometry available to fit, marquee and wires. Only skip card DOM.
  const { w: vw, h: vh } = sizeRef.current;
  const padX = Math.min(1280, Math.max(240, vw * 0.35) / view.z);
  const padY = Math.min(1280, Math.max(240, vh * 0.35) / view.z);
  const visible = vw && vh ? {
    x: -view.x / view.z - padX, y: -view.y / view.z - padY,
    w: vw / view.z + 2 * padX, h: vh / view.z + 2 * padY,
  } : null;
  const menuId = menu?.kind === "artifact" || menu?.kind === "note" ? menu.id : null;

  const wires = useMemo(() => {
    const byId = new Map(artifacts.map((a) => [a.id, a]));
    const out: { key: string; d: string; hot: boolean; mask: boolean; pending?: boolean; x2: number; y2: number }[] = [];
    for (const child of artifacts) {
      for (const pid of lineageParents(child)) {
        const parent = byId.get(pid);
        if (!parent) continue;
        const pp = pos("a", parent);
        const cp = pos("a", child);
        const x1 = pp.x + parent.w;
        const y1 = pp.y + parent.h / 2;
        const x2 = cp.x;
        const y2 = cp.y + child.h / 2;
        const hot = hoverId === pid || hoverId === child.id || selIndex.has(pid) || selIndex.has(child.id);
        out.push({ key: `${pid}->${child.id}`, d: wirePath(x1, y1, x2, y2), hot, mask: child.maskForId === pid, x2, y2 });
      }
    }
    for (const child of pending) {
      for (const id of child.parentIds) {
        const parent = byId.get(id);
        if (!parent) continue;
        const p = pos("a", parent);
        const x2 = child.x;
        const y2 = child.y + child.h / 2;
        out.push({ key: `${id}->${child.id}`, d: wirePath(p.x + parent.w, p.y + parent.h / 2, x2, y2),
          hot: false, mask: false, pending: true, x2, y2 });
      }
    }
    out.sort((a, b) => Number(a.hot) - Number(b.hot));
    return out;
  }, [artifacts, pos, hoverId, selIndex, pending]);

  const selCount = selection.artifactIds.length + selection.noteIds.length;
  const cardItem = (id: string): CardItem | undefined => {
    const a = artifactsById.get(id);
    if (a) return { kind: a.mediaKind, id, label: a.label || a.filename, path: a.filePath };
    const n = board.notes.find((note) => note.id === id);
    if (n) return { kind: "note", id, label: n.text.trim() || "메모" };
    const s = board.sections?.find((section) => section.id === id);
    return s && { kind: "section", id, label: s.title };
  };
  /** Plugin entries of the open menu, with their separator. */
  const pluginItems = () => {
    const primary = menu && menu.kind !== "empty" ? cardItem(menu.id) : undefined;
    if (!primary) return null;
    const actions = matchCardActions(plugins, primary.kind, primary.kind === "section" ? 1 : selCount);
    if (!actions.length) return null;
    const selected = [...selection.artifactIds, ...selection.noteIds].flatMap((id) => cardItem(id) ?? []);
    return (
      <>
        <div className="menu-sep" />
        {actions.map((action) => (
          <MenuItem key={action.id} icon={<CardActionIcon token={action.icon} />} title={plugins.find((p) => p.id === action.pluginId)?.name}
            label={<span className="max-w-[240px] truncate">{action.label}</span>}
            onClick={() => (setMenu(null), onCardAction(action, cardActionItems(action, primary, selected)))} />
        ))}
      </>
    );
  };
  const singleImage =
    selection.artifactIds.length === 1 && selection.noteIds.length === 0
      ? board.artifacts.find((a) => a.id === selection.artifactIds[0] && a.mediaKind === "image")
      : undefined;

  let gridSize = 24 * view.z;
  while (gridSize < 12) gridSize *= 2;

  const pillArtifact = dragPill && board.artifacts.find((a) => a.id === dragPill.id);
  const isEmpty = !board.artifacts.length && !board.notes.length && !sections.length && !pending.length;

  return (
    <div
      ref={containerRef}
      className={`dot-grid relative h-full w-full overflow-hidden ${panning ? "cursor-grabbing" : spaceHeld ? "cursor-grab" : "cursor-default"}`}
      style={{ backgroundSize: `${gridSize}px ${gridSize}px`, backgroundPosition: `${view.x}px ${view.y}px` }}
      onPointerMoveCapture={(e) => {
        const r = e.currentTarget.getBoundingClientRect();
        const point = { x: e.clientX - r.left, y: e.clientY - r.top };
        lastPointerRef.current = point;
        if (placing) setPointer(point);
      }}
      onPointerDown={onCanvasPointerDown}
      onDoubleClick={onCanvasDoubleClick}
      onContextMenu={onCanvasContextMenu}
    >
      {dragPill && pillArtifact && createPortal(
        <DragPill artifact={pillArtifact} spaceDir={spaceDir} count={dragPill.count} x={dragPill.x} y={dragPill.y} />,
        document.body,
      )}
      {/* World layer */}
      <div className="absolute top-0 left-0 origin-top-left" style={{ transform: `translate(${view.x}px, ${view.y}px) scale(${view.z})`, "--canvas-chrome": clamp(1 / view.z, 1, 2), "--canvas-px": 1 / view.z } as CSSProperties}>
        {sections.map((s) => {
          const r = sectionResize?.id === s.id ? sectionResize : { ...pos("s", s), w: s.w, h: s.h };
          return (
            <SectionFrame
              key={s.id}
              section={s}
              x={r.x}
              y={r.y}
              w={r.w}
              h={r.h}
              selected={selectedSectionId === s.id}
              editing={editingSection === s.id}
              onPointerDown={onSectionPointerDown}
              onResizeStart={onSectionResizeStart}
              onContextMenu={onSectionContextMenu}
              onEditTitle={setEditingSection}
              onTitleDone={onSectionTitleDone}
            />
          );
        })}
        {sectionDraft && (
          <div className="pointer-events-none absolute rounded-[12px] border-[0.5px] border-dashed border-line-3 bg-tint/[0.03]"
            style={{ left: sectionDraft.x, top: sectionDraft.y, width: sectionDraft.w, height: sectionDraft.h }} />
        )}

        <svg className="pointer-events-none absolute top-0 left-0 overflow-visible" width={1} height={1}>
          {wires.map((w) => (
            <g key={w.key}>
              <path
                d={w.d}
                fill="none"
                strokeWidth={w.hot ? 2 : 1.5}
                style={{
                  stroke: w.mask ? (w.hot ? "var(--mx-wire-mask-hot)" : "var(--mx-wire-mask)") : w.hot ? "var(--mx-wire-hot)" : "var(--mx-wire)",
                  animation: w.pending ? "pending-wire 1s linear infinite" : undefined,
                }}
                strokeDasharray={w.mask || w.pending ? "5 4" : undefined}
                vectorEffect="non-scaling-stroke"
              />
              <circle cx={w.x2} cy={w.y2} r={2.5} style={{ fill: w.mask ? "var(--mx-wire-mask-hot)" : w.hot ? "var(--mx-wire-hot)" : "var(--mx-wire-dot)" }} />
            </g>
          ))}
        </svg>

        {board.notes.map((n) => {
          const p = pos("n", n);
          const size = resize?.id === n.id ? resize : n;
          if (visible && !selNotes.has(n.id) && hoverId !== n.id && menuId !== n.id &&
              editingNote !== n.id && resize?.id !== n.id && !moveDelta?.nIds.has(n.id) &&
              !intersects(visible, { ...p, w: size.w, h: size.h })) return null;
          return (
            <NoteCard
              key={n.id}
              note={n}
              x={p.x}
              y={p.y}
              w={size.w}
              h={size.h}
              selected={selNotes.has(n.id)}
              editing={editingNote === n.id}
              draft={editingNote === n.id ? draft : n.text}
              onDraft={setDraft}
              onCommit={commitNote}
              onStartEdit={startEditNote}
              onPointerDown={onNotePointerDown}
              onResizeStart={onNoteResizeStart}
              onContextMenu={onNoteContextMenu}
              onHover={setHoverId}
            />
          );
        })}

        {artifacts.map((a) => {
          const p = pos("a", a);
          if (visible && !selIndex.has(a.id) && hoverId !== a.id && menuId !== a.id &&
              editingAnnotationId !== a.id && artifactResize?.id !== a.id && !moveDelta?.aIds.has(a.id) &&
              !(a.mediaKind === "audio" && isAudioPlaying(a.id)) &&
              !intersects(visible, { ...p, w: a.w, h: a.h })) return null;
          const dpr = typeof window !== "undefined" ? window.devicePixelRatio || 1 : 1;
          const staticVideo = a.mediaKind === "video" && (vramSaver || a.w * view.z < 96);
          const preferFullRes = !vramSaver && Math.max(a.w, a.h) * view.z * dpr > 768;
          return (
            <ArtifactCard
              key={a.id}
              artifact={a}
              w={a.w}
              h={a.h}
              preferFullRes={preferFullRes}
              staticVideo={staticVideo}
              spaceDir={board.spaceDir}
              onResizeStart={onArtifactResizeStart}
              x={p.x}
              y={p.y}
              selectionIndex={selIndex.get(a.id) ?? -1}
              hovered={hoverId === a.id}
              onPointerDown={onArtifactPointerDown}
              onContextMenu={onArtifactContextMenu}
              onHover={setHoverId}
              onOpenMask={onOpenMask}
              onOpenLightbox={onOpenLightbox}
              onDelete={onDeleteArtifact}
              editingAnnotation={editingAnnotationId === a.id}
              onEditAnnotation={setEditingAnnotationId}
              onAnnotationDone={onAnnotationDone}
              cardRenderer={staticVideo || view.z < CARD_PAGE_MIN_ZOOM ? undefined : rendererOf.get(a.id)}
              theme={theme}
              toast={onToast}
              interactive={interactiveCard === a.id}
              onInteractive={onInteractive}
            />
          );
        })}

        {pending.map((p) => {
          const stopping = cancellingJobs.has(p.jobId ?? p.id);
          const preview = p.progress && previewSrc(p.progress);
          const percent = p.progress?.percent == null ? undefined : Math.max(0, Math.min(100, p.progress.percent));
          const status = p.progress || stopping ? formatProgressStatus({ ...p.progress, cancelling: stopping }) : undefined;
          return (
          <div key={p.id} data-item="pending"
            className={`absolute cursor-grab touch-none overflow-hidden rounded-[10px] border-[0.5px] border-line-2 active:cursor-grabbing ${preview ? "bg-sheet" : "shimmer"}`}
            style={{ left: p.x, top: p.y, width: p.w, height: p.h }}
            onPointerDown={(e) => {
              if (e.button !== 0 || spaceRef.current.held) return;
              e.stopPropagation();
              e.preventDefault();
              closeOverlays();
              const world = screenToWorld(e.clientX, e.clientY);
              beginDrag({ kind: "pending", id: p.id, offsetX: world.x - p.x, offsetY: world.y - p.y });
            }}
          >
            {preview && <img draggable={false} alt="생성 미리보기" src={preview} className="size-full object-contain" />}
            <div className={`absolute inset-x-0 top-0 flex items-center gap-1.5 px-2.5 py-2 text-xs ${preview ? "bg-gradient-to-b from-black/65 to-transparent text-white" : "text-fg"}`}>
              {p.method && <span className="stage-pill truncate">{p.method}</span>}
              <span className="ml-auto shrink-0 tabular-nums">{percent !== undefined && `${Math.round(percent)}%`}</span>
              {p.pluginId && p.jobId && (
                <button className="shrink-0 cursor-pointer rounded-md border-[0.5px] border-current/30 bg-sheet/50 px-1.5 py-0.5 text-[11px] hover:bg-sheet disabled:opacity-60"
                  disabled={stopping} onPointerDown={e => e.stopPropagation()} onClick={() => cancelJob(p)}>
                  {stopping ? "취소 중…" : "취소"}
                </button>
              )}
            </div>
            {preview ? (
              <div className="pointer-events-none absolute inset-x-0 bottom-0 bg-gradient-to-t from-black/75 via-black/35 to-transparent px-2.5 pb-2 pt-5 text-white">
                {percent !== undefined && (
                  <div className="mb-1 h-[2px] overflow-hidden rounded-full bg-white/25">
                    <div className="h-full bg-white/90" style={{ width: `${percent}%` }} />
                  </div>
                )}
                <div className="truncate text-[11px]">{status}</div>
              </div>
            ) : (
              <div className="absolute inset-x-0 bottom-0 p-2.5">
                {percent !== undefined && <div className="activity-track mb-1.5"><div style={{ width: `${percent}%` }} /></div>}
                <div className="flex items-center gap-1.5 text-[12px] text-fg-soft">
                  <Loader2 size={13} className="shrink-0 animate-spin" />
                  <span className="line-clamp-2">{status ?? (p.runId ? p.prompt : "생성 중…")}</span>
                </div>
                {(status || !p.runId) && <div className="line-clamp-2 text-[12px] text-fg-muted">{p.prompt}</div>}
              </div>
            )}
          </div>
          );
        })}

        {marquee && (
          <div
            className="pointer-events-none absolute rounded-[3px] border border-accent/70 bg-accent/[0.08]"
            style={{ left: marquee.x, top: marquee.y, width: marquee.w, height: marquee.h }}
          />
        )}
      </div>

      {/* Empty state */}
      {isEmpty && !placing && !sectionDraft && (
        <div className="pointer-events-none absolute inset-0 flex items-center justify-center">
          <div className="px-4 text-center text-balance break-keep">
            <div className="mb-1.5 text-[14px] font-medium text-fg-soft">빈 캔버스</div>
            <div className="text-[13px] leading-[21px] text-fg-muted">
              이미지·영상·오디오를 끌어다 놓거나 <span className="text-fg-soft">Ctrl+V</span>로 붙여넣으세요
              <br />
              빈 곳을 <span className="text-fg-soft">더블클릭</span>하면 메모를 추가하거나 파일을 가져올 수 있어요
            </div>
          </div>
        </div>
      )}

      {placing && (
        <div className={`absolute inset-0 z-50 ${panning ? "cursor-grabbing" : spaceHeld ? "cursor-grab" : "cursor-crosshair"}`}
          onPointerDown={(e) => {
            if (e.button !== 0 || spaceRef.current.held) return;
            e.stopPropagation();
            e.preventDefault();
            const world = screenToWorld(e.clientX, e.clientY);
            setPlacing(null);
            if (placing === "note") void addNoteAt(world.x, world.y);
            else beginDrag({ kind: "draw-section", sx: e.clientX, sy: e.clientY, wx: world.x, wy: world.y });
          }}
          onContextMenu={(e) => {
            e.stopPropagation();
            e.preventDefault();
            setPlacing(null);
          }}
        >
          {placing === "note" ? (
            <div className="pointer-events-none absolute grid h-[160px] w-[240px] place-items-center rounded-[10px] border-[0.5px] border-dashed border-tint/30 bg-base/65 text-[13px] text-fg-muted"
              style={{ left: pointer.x - 120, top: pointer.y - 80, transform: `scale(${view.z})` }}>
              클릭해서 메모 놓기
            </div>
          ) : (
            <div className="pointer-events-none absolute grid place-items-center rounded-[12px] border-[0.5px] border-dashed border-tint/30 bg-tint/[0.03] text-[13px] text-fg-muted"
              style={{ left: pointer.x - SECTION_SIZE.w / 2, top: pointer.y - SECTION_SIZE.h / 2, width: SECTION_SIZE.w, height: SECTION_SIZE.h, transform: `scale(${view.z})` }}>
              클릭하거나 드래그해서 섹션 놓기
            </div>
          )}
        </div>
      )}

      {/* Quick popover */}
      {popover && (
        <div data-overlay>
          <QuickPopover
            localOnly={board.localOnly}
            left={popover.left}
            top={popover.top}
            topInset={topInset}
            onClose={() => setPopover(null)}
            onAskAgent={() => {
              setPopover(null);
              onFocusAgent();
            }}
            onAddNote={() => {
              const { wx, wy } = popover;
              setPopover(null);
              void addNoteAt(wx, wy);
            }}
            onAddSection={() => {
              const { wx, wy } = popover;
              setPopover(null);
              void addSectionAt(wx, wy);
            }}
            onImport={() => {
              const { wx, wy } = popover;
              setPopover(null);
              onImport({ x: wx, y: wy });
            }}
          />
        </div>
      )}

      {/* Context menu */}
      {menu && (
        <div
          data-overlay
          className="menu pop-in absolute z-40"
          role="group"
          aria-label="캔버스 메뉴"
          onKeyDown={(e) => {
            if (e.key === "Escape") setMenu(null);
          }}
          style={{ left: menu.left, top: menu.top }}
          onPointerDown={(e) => e.stopPropagation()}
          onContextMenu={(e) => e.preventDefault()}
        >
          {menu.kind === "empty" && (
            <>
              <MenuItem icon={<FileUp size={15} />} label="파일 가져오기..." onClick={() => (setMenu(null), onImport({ x: menu.wx, y: menu.wy }))} />
              <MenuItem icon={<StickyNote size={15} />} label="텍스트 메모 추가" kbd="T" onClick={() => (setMenu(null), void addNoteAt(menu.wx, menu.wy))} />
              <MenuItem icon={<Frame size={15} />} label="섹션 추가" kbd="F" onClick={() => (setMenu(null), void addSectionAt(menu.wx, menu.wy))} />
              <div className="menu-sep" />
              <MenuItem icon={<Maximize size={15} />} label="화면에 맞춤" kbd="⇧1" onClick={() => (setMenu(null), fit())} />
              <MenuItem icon={<LayoutGrid size={15} />} label="그리드 정렬" onClick={() => (setMenu(null), arrangeGrid())} />
              <MenuItem icon={<Network size={15} />} label="계보 정렬" onClick={() => (setMenu(null), arrangeLineage())} />
            </>
          )}
          {menu.kind === "artifact" && (
            <>
              <MenuItem
                icon={<MessageSquare size={15} />}
                label="에이전트에게 보내기"
                onClick={() => {
                  setMenu(null);
                  onFocusAgent();
                }}
              />
              {artifactsById.get(menu.id)?.mediaKind === "image" && (
                <MenuItem icon={<Brush size={15} />} label="브러시 마스크 그리기" onClick={() => (setMenu(null), onOpenMask(menu.id))} />
              )}
              <MenuItem icon={<Maximize2 size={15} />} label="크게 보기" kbd="Space" onClick={() => (setMenu(null), onOpenLightbox(menu.id))} />
              <div className="menu-sep" />
              <MenuItem icon={<Pencil size={15} />} label={artifactsById.get(menu.id)?.annotation ? "주석 편집" : "주석 추가"} onClick={() => (setMenu(null), setEditingAnnotationId(menu.id))} />
              <MenuItem icon={<Frame size={15} />} label="섹션으로 묶기" kbd="F" onClick={wrapSelection} />
              {isRemote ? (
                <MenuItem icon={<Copy size={15} />} label="원격 경로 복사"
                  onClick={() => fileAction(copyText(artifactsById.get(menu.id)?.filePath ?? ""), "경로를 복사하지 못했습니다", "경로를 복사했습니다")} />
              ) : (
                <MenuItem icon={<FolderOpen size={15} />} label="폴더에서 보기"
                  onClick={() => fileAction(api.revealArtifactInFolder(spaceDir, menu.id), "폴더를 열지 못했습니다")} />
              )}
              <MenuItem icon={<Copy size={15} />} label="파일 복사"
                onClick={() => fileAction(api.copyArtifactFileToClipboard(spaceDir, menu.id), "파일을 복사하지 못했습니다", "파일을 클립보드에 복사했습니다")} />
              <MenuItem icon={<ExternalLink size={15} />} label="외부 앱으로 열기"
                onClick={() => fileAction(api.openArtifactExternal(spaceDir, menu.id), "외부 앱으로 열지 못했습니다")} />
              {pluginItems()}
              <div className="menu-sep" />
              <MenuItem icon={<Trash2 size={15} />} label="삭제" kbd="Del" danger onClick={() => (setMenu(null), deleteSelected())} />
            </>
          )}
          {menu.kind === "section" && (
            <>
              <MenuItem icon={<Pencil size={15} />} label="섹션 이름 변경" onClick={() => (setMenu(null), setEditingSection(menu.id))} />
              <MenuItem icon={<Trash2 size={15} />} label="섹션 삭제" kbd="Del" danger onClick={() => (setMenu(null), deleteSection(menu.id))} />
              {pluginItems()}
            </>
          )}
          {menu.kind === "note" && (
            <>
              <MenuItem
                icon={<MessageSquare size={15} />}
                label="에이전트에게 보내기"
                onClick={() => {
                  setMenu(null);
                  onFocusAgent();
                }}
              />
              <MenuItem icon={<StickyNote size={15} />} label="메모 편집" onClick={() => (setMenu(null), startEditNote(menu.id))} />
              <MenuItem icon={<Frame size={15} />} label="섹션으로 묶기" kbd="F" onClick={wrapSelection} />
              {pluginItems()}
              <div className="menu-sep" />
              <MenuItem icon={<Trash2 size={15} />} label="삭제" kbd="Del" danger onClick={() => (setMenu(null), deleteSelected())} />
            </>
          )}
        </div>
      )}

      {/* Zoom and selection share one row, so neither can cover the other. */}
      <div className="canvas-bar">
        <button
          data-overlay
          className="floating-pill px-3 text-fg-muted tabular-nums transition-colors hover:text-fg"
          onPointerDown={(e) => e.stopPropagation()}
          onDoubleClick={(e) => e.stopPropagation()}
          onClick={fit}
          title="화면에 맞춤 (Shift+1)"
        >
          {Math.round(view.z * 100)}%
        </button>
        {selCount > 0 && (
          <div
            data-overlay
            role="toolbar"
            aria-label="선택 항목"
            className="floating-pill selection-bar pop-in gap-0.5 pr-[3px] pl-3"
            onPointerDown={(e) => e.stopPropagation()}
            onDoubleClick={(e) => e.stopPropagation()}
          >
            <span className="mr-1.5 text-[12.5px] text-fg-muted">
              <span className="bar-long">선택 </span><span className="font-medium text-fg tabular-nums">{selCount}</span>개
            </span>
            <BarButton icon={<MessageSquare size={14} />} label="에이전트에서 참조" short="참조" title="에이전트 입력창으로 이동" onClick={onFocusAgent} />
            {selCount >= 2 && <BarButton icon={<LayoutGrid size={14} />} label="그리드 정렬" short="정렬" onClick={arrangeGrid} />}
            <BarButton icon={<Frame size={14} />} label="섹션으로 묶기" short="묶기" title="섹션으로 묶기 (F)" onClick={wrapSelection} />
            {singleImage && <BarButton icon={<Brush size={14} />} label="마스크" onClick={() => onOpenMask(singleImage.id)} />}
            <BarButton icon={<Trash2 size={14} />} label="삭제" className="hover:text-danger!" onClick={deleteSelected} />
          </div>
        )}
      </div>
    </div>
  );
}

/** Follows the pointer while cards are held over a panel that takes them. */
function DragPill({ artifact, spaceDir, count, x, y }: { artifact: CanvasArtifact; spaceDir: string; count: number; x: number; y: number }) {
  return (
    <div data-artifact-drag-pill className="pointer-events-none fixed top-0 left-0 z-[80] flex items-center gap-2 rounded-[10px] border-[0.5px] border-line-2 bg-base p-1 pr-3 text-[12px] whitespace-nowrap text-fg shadow-lg"
      style={{ transform: `translate(${x + 12}px, ${y + 12}px)` }}>
      <MediaThumb a={artifact} spaceDir={spaceDir} className="size-[36px] shrink-0 rounded-[6px]" iconSize={16} />
      {count > 1 ? `${count}장 참조로 놓기` : "참조로 놓기"}
    </div>
  );
}

/** Selection action. Its text shortens, then hides, as the canvas gets narrower. */
function BarButton({ icon, label, short = label, title = label, className = "", onClick }: {
  icon: ReactNode; label: string; short?: string; title?: string; className?: string; onClick: () => void;
}) {
  return (
    <button className={`pill-btn ${className}`} aria-label={label} title={title} onClick={onClick}>
      {icon}
      <span className="bar-long">{label}</span>
      <span className="bar-short">{short}</span>
    </button>
  );
}

function MenuItem({ icon, label, title, kbd, danger, onClick }: { icon: ReactNode; label: ReactNode; title?: string; kbd?: string; danger?: boolean; onClick: () => void }) {
  return (
    <button className={`menu-item ${danger ? "hover:text-danger!" : ""}`} title={title} onClick={onClick}>
      <span className="flex w-4 justify-center text-fg-muted">{icon}</span>
      {label}
      {kbd && <span className="kbd">{kbd}</span>}
    </button>
  );
}
