import { useCallback, useEffect, useLayoutEffect, useRef, useState, type Dispatch, type PointerEvent as ReactPointerEvent, type ReactNode, type SetStateAction } from "react";
import { createPortal } from "react-dom";
import { Check, ChevronRight, Copy, Ellipsis, Folder, FolderMinus, FolderOpen, FolderPlus, Laptop, Loader2, Monitor, Pencil, Pin, PinOff, Plus, RefreshCw, Server, Unplug, X } from "lucide-react";
import { api, apiFor, errorText, isTauri, pickFolder } from "../api";
import { copyText } from "../lib/clipboard";
import { LOCAL_HOST_ID, osLabel } from "../lib/hosts";
import {
  leaveGroup,
  moveGroup,
  moveSpace,
  orderDirs,
  patchGroup,
  PINNED,
  setPinned,
  UNGROUPED,
  updateSpaceGroups,
  useSpaceGroups,
  type SpaceGroup,
  type SpaceSlot,
} from "../lib/prefs";
import type { HostEntry, HostStatus, SpaceSummary } from "../types";
import { InlineEditor } from "./Drawers";

const IS_MAC = /Mac/i.test(navigator.platform || navigator.userAgent);
const DRAG_THRESHOLD = 5;
/** Dragging this close to the list's top or bottom scrolls it. */
const SCROLL_EDGE = 28;

/** Neutral in every theme; the global focus outline is blue in the light one. */
const FOCUS = "outline-none! focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-line-3";

/** The one name being typed in the sidebar. */
export type SidebarEdit =
  /** Without a `hostId` it is about this device. */
  | { kind: "new-space"; groupId?: string; hostId?: string }
  | { kind: "rename-space"; dir: string; hostId?: string }
  | { kind: "rename-host"; hostId: string }
  /** `dir` is the Space that moves into the new group. */
  | { kind: "new-group"; dir?: string }
  | { kind: "rename-group"; id: string };

type DragItem = { kind: "space"; dir: string; section: string; label: string } | { kind: "group"; id: string; label: string };
type DropTarget = ({ kind: "space" } & SpaceSlot) | { kind: "group"; id: string; after: boolean };

/** What a drop at this point would do, or null where it does nothing. */
function targetAt(list: HTMLElement, item: DragItem, x: number, y: number): DropTarget | null {
  const find = (selector: string, dy = 0) => {
    const el = document.elementFromPoint(x, y + dy)?.closest<HTMLElement>(selector);
    return el && list.contains(el) ? el : null;
  };
  // Hairline gaps between rows count as the row next to them.
  const near = (selector: string) => find(selector) ?? find(selector, -2) ?? find(selector, 2);
  const lowerHalf = (el: HTMLElement) => {
    const r = el.getBoundingClientRect();
    return y > r.top + r.height / 2;
  };
  if (item.kind === "group") {
    const group = near("[data-group-id]");
    const id = group?.dataset.groupId;
    return group && id && id !== item.id ? { kind: "group", id, after: lowerHalf(group) } : null;
  }
  const header = find("[data-group-header]");
  const row = header ? null : near("[data-space-dir]");
  if (row) {
    const { spaceDir: dir, section } = row.dataset;
    return dir && section && dir !== item.dir ? { kind: "space", section, dir, after: lowerHalf(row) } : null;
  }
  const section = (header ?? find("[data-group-id]"))?.closest<HTMLElement>("[data-group-id]")?.dataset.groupId;
  if (section) return { kind: "space", section };
  return find("[data-ungrouped]") ? { kind: "space", section: UNGROUPED } : null;
}

/** Pointer-based, because Tauri's native file drop takes over HTML5 drag and drop. */
function useSidebarDrag(onDrop: (item: DragItem, target: DropTarget) => void) {
  const list = useRef<HTMLDivElement>(null);
  const ghost = useRef<HTMLDivElement>(null);
  const pointer = useRef({ x: 0, y: 0 });
  const cancel = useRef<(() => void) | null>(null);
  const dropRef = useRef(onDrop);
  dropRef.current = onDrop;
  const [drag, setDrag] = useState<{ item: DragItem; target: DropTarget | null } | null>(null);

  const placeGhost = useCallback((el: HTMLDivElement | null) => {
    ghost.current = el;
    if (el) el.style.transform = `translate(${pointer.current.x + 12}px, ${pointer.current.y + 10}px)`;
  }, []);

  const start = useCallback((e: ReactPointerEvent<HTMLElement>, item: DragItem) => {
    if (e.button !== 0 || !e.isPrimary || (IS_MAC && e.ctrlKey) || (e.target as Element).closest("[data-no-drag]")) return;
    cancel.current?.();
    const source = e.currentTarget;
    const { pointerId, clientX, clientY } = e;
    const listeners = new AbortController();
    const { signal } = listeners;
    let active = false;
    let target: DropTarget | null = null;
    let frame = 0;

    const track = () => {
      placeGhost(ghost.current);
      const next = list.current && targetAt(list.current, item, pointer.current.x, pointer.current.y);
      if (JSON.stringify(next) === JSON.stringify(target)) return;
      target = next;
      setDrag({ item, target });
    };
    const autoScroll = () => {
      frame = requestAnimationFrame(autoScroll);
      const el = list.current;
      if (!el) return;
      const r = el.getBoundingClientRect();
      const { x, y } = pointer.current;
      if (x < r.left || x > r.right) return;
      const before = el.scrollTop;
      if (y < r.top + SCROLL_EDGE) el.scrollTop -= 6;
      else if (y > r.bottom - SCROLL_EDGE) el.scrollTop += 6;
      if (el.scrollTop !== before) track();
    };
    const begin = () => {
      active = true;
      // Keeps moves coming over plugin iframes and outside the window.
      try {
        source.setPointerCapture(pointerId);
      } catch {
        /* The pointer is already gone. */
      }
      source.style.cursor = "grabbing";
      // The release still clicks the source row, even after Escape.
      const clicks = new AbortController();
      const block = (ev: Event) => {
        ev.preventDefault();
        ev.stopPropagation();
      };
      const opts = { capture: true, signal: clicks.signal };
      const release = () => window.setTimeout(() => clicks.abort());
      window.addEventListener("click", block, opts);
      window.addEventListener("contextmenu", block, opts);
      window.addEventListener("pointerup", release, opts);
      window.addEventListener("pointercancel", release, opts);
      window.addEventListener("pointerdown", () => clicks.abort(), opts);
      setDrag({ item, target });
      frame = requestAnimationFrame(autoScroll);
    };
    const finish = (commit: boolean) => {
      listeners.abort();
      cancel.current = null;
      if (!active) return;
      cancelAnimationFrame(frame);
      source.style.cursor = "";
      if (source.hasPointerCapture(pointerId)) source.releasePointerCapture(pointerId);
      setDrag(null);
      if (commit && target) dropRef.current(item, target);
    };
    cancel.current = () => finish(false);

    window.addEventListener("pointermove", (ev) => {
      if (ev.pointerId !== pointerId) return;
      if (!(ev.buttons & 1)) return finish(false);
      pointer.current = { x: ev.clientX, y: ev.clientY };
      if (!active) {
        if (Math.hypot(ev.clientX - clientX, ev.clientY - clientY) < DRAG_THRESHOLD) return;
        begin();
      }
      track();
    }, { signal });
    window.addEventListener("pointerup", (ev) => {
      if (ev.pointerId !== pointerId) return;
      pointer.current = { x: ev.clientX, y: ev.clientY };
      if (active) track();
      finish(true);
    }, { signal });
    window.addEventListener("pointercancel", (ev) => ev.pointerId === pointerId && finish(false), { signal });
    window.addEventListener("blur", () => finish(false), { signal });
    window.addEventListener("keydown", (ev) => {
      if (ev.key !== "Escape" || !active) return;
      ev.preventDefault();
      ev.stopImmediatePropagation();
      finish(false);
    }, { capture: true, signal });
  }, [placeGhost]);

  useEffect(() => () => cancel.current?.(), []);
  return { list, placeGhost, start, drag };
}

const DropLine = ({ after }: { after?: boolean }) => (
  <span data-drop-line={after ? "after" : "before"} className={`pointer-events-none absolute inset-x-1 z-10 h-[2px] rounded-full bg-accent ${after ? "-bottom-px" : "-top-px"}`} />
);
const DROP_INTO = "ring-1 ring-inset ring-accent/70 bg-tint/[0.07]";

export function SpaceSidebar({ hosts, hostSpaces, activeHostId, activeDir: shownDir, edit, setEdit, onOpen: openOn, onCreate: createOn, onRename: renameOn, onHosts, onPair, onToast }: {
  /** This device and every paired remote host. */
  hosts: HostEntry[];
  /** By host id. Missing until a host has answered. */
  hostSpaces: Record<string, SpaceSummary[]>;
  activeHostId: string;
  /** The open Space of the active host. */
  activeDir?: string;
  edit: SidebarEdit | null;
  setEdit: Dispatch<SetStateAction<SidebarEdit | null>>;
  onOpen: (hostId: string, dir: string) => void;
  onCreate: (hostId: string, title: string, groupId?: string) => void;
  onRename: (hostId: string, dir: string, title: string) => void;
  onHosts: (hosts: HostEntry[]) => void;
  onPair: () => void;
  onToast: (msg: string, kind?: "info" | "error") => void;
}) {
  // Pins, groups and the manual order belong to the Spaces of this device.
  const spaces = hostSpaces[LOCAL_HOST_ID] ?? [];
  const activeDir = activeHostId === LOCAL_HOST_ID ? shownDir : undefined;
  const onOpen = (dir: string) => openOn(LOCAL_HOST_ID, dir);
  const onCreate = (title: string, groupId?: string) => createOn(LOCAL_HOST_ID, title, groupId);
  const onRename = (dir: string, title: string) => renameOn(LOCAL_HOST_ID, dir, title);
  const local = hosts.find((h) => h.isLocal);
  const remotes = hosts.filter((h) => !h.isLocal);
  const stored = useSpaceGroups();
  const { groups } = stored;
  const [menu, setMenu] = useState<{ dir: string; x: number; y: number } | null>(null);

  const byDir = new Map(spaces.map((s) => [s.spaceDir, s]));
  const pinnedDirs = new Set(stored.pinned);
  const grouped = new Set(groups.flatMap((g) => g.spaceDirs));
  const rows = (dirs: Iterable<string>) => [...dirs].flatMap((d) => byDir.get(d) ?? []);
  const unpinnedRows = (dirs: string[]) => rows(dirs.filter((d) => !pinnedDirs.has(d)));
  const pinned = rows(pinnedDirs);
  const ungroupedDirs = orderDirs(stored.ungroupedOrder, spaces.filter((s) => !grouped.has(s.spaceDir)).map((s) => s.spaceDir));

  const { list, placeGhost, start, drag } = useSidebarDrag((item, target) => {
    if (item.kind === "group") {
      if (target.kind === "group") updateSpaceGroups((v) => moveGroup(v, item.id, target.id, target.after));
    } else if (target.kind === "space") {
      updateSpaceGroups((v) => moveSpace(v, item.dir, target, ungroupedDirs));
    }
  });
  const target = drag?.target;
  const into = (section: string) => target?.kind === "space" && !target.dir && target.section === section;

  const addGroup = (name: string, dir?: string) =>
    updateSpaceGroups((v) => {
      const id = crypto.randomUUID();
      const next = { ...v, groups: [...v.groups, { id, name, spaceDirs: [] }] };
      return dir ? moveSpace(next, dir, { section: id }) : next;
    });

  /** Closes only its own editor, so a late blur can't close the next one. */
  const editor = (initial: string, placeholder: string | undefined, onDone: (value: string) => void) => (
    <div className="flex h-8 shrink-0 items-center px-1">
      <InlineEditor
        initial={initial}
        placeholder={placeholder}
        className="h-[26px]! w-full text-[13px]!"
        onDone={(value) => {
          setEdit((cur) => (cur === edit ? null : cur));
          if (value?.trim()) onDone(value.trim());
        }}
      />
    </div>
  );
  const newSpace = (groupId?: string) => editor("", "새 Space 이름", (title) => onCreate(title, groupId));

  const spaceRow = (s: SpaceSummary, section: string) => {
    const dir = s.spaceDir;
    if (edit?.kind === "rename-space" && !edit.hostId && edit.dir === dir) {
      return <div key={dir}>{editor(s.title, undefined, (title) => onRename(dir, title))}</div>;
    }
    const active = dir === activeDir;
    const rename = () => setEdit({ kind: "rename-space", dir });
    const dragged = drag?.item.kind === "space" && drag.item.dir === dir;
    return (
      <div
        key={dir}
        data-space-dir={dir}
        data-section={section}
        className={`session-row group relative ${active ? "is-active" : ""} ${dragged ? "opacity-40" : ""}`}
        onPointerDown={(e) => start(e, { kind: "space", dir, section, label: s.title })}
        onContextMenu={(e) => {
          e.preventDefault();
          setMenu({ dir, x: e.clientX, y: e.clientY });
        }}
      >
        {target?.kind === "space" && target.dir === dir && target.section === section && <DropLine after={target.after} />}
        {section === PINNED && <Pin size={12} className="shrink-0 text-fg-muted" aria-label="고정됨" />}
        <button
          className={`h-full min-w-0 flex-1 truncate rounded-[4px] text-left ${FOCUS}`}
          aria-current={active ? "page" : undefined}
          title={dir}
          onClick={() => {
            if (!active) onOpen(dir);
          }}
        >
          {s.title}
        </button>
        <button
          data-no-drag
          className={`absolute right-1 flex size-[24px] items-center justify-center rounded-[4px] text-fg-muted opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 hover:bg-hover hover:text-fg ${FOCUS}`}
          title="이름 변경"
          onClick={rename}
        >
          <Pencil size={12} />
        </button>
        <span className="min-w-[24px] shrink-0 text-center text-[12px] text-fg-muted tabular-nums group-hover:opacity-0 group-focus-within:opacity-0">{s.artifactCount}</span>
      </div>
    );
  };

  const groupSection = (group: SpaceGroup, index: number) => {
    const members = unpinnedRows(group.spaceDirs);
    const holdsActive = group.collapsed && members.some((s) => s.spaceDir === activeDir);
    const creating = edit?.kind === "new-space" && edit.groupId === group.id;
    const dragged = drag?.item.kind === "group" && drag.item.id === group.id;
    return (
      <section key={group.id} data-group={group.name} data-group-id={group.id} aria-label={group.name} className={`relative shrink-0 ${index ? "mt-1.5" : ""} ${dragged ? "opacity-40" : ""}`}>
        {target?.kind === "group" && target.id === group.id && <DropLine after={target.after} />}
        {edit?.kind === "rename-group" && edit.id === group.id ? (
          editor(group.name, "그룹 이름", (name) => updateSpaceGroups((v) => patchGroup(v, group.id, { name })))
        ) : (
          <div
            data-group-header
            className={`group relative rounded-md ${into(group.id) ? DROP_INTO : ""}`}
            onPointerDown={(e) => start(e, { kind: "group", id: group.id, label: group.name })}
          >
            <button
              className={`session-row h-[30px]! gap-1! pl-1! text-[13px]! font-semibold group-hover:pr-[76px]! group-focus-within:pr-[76px]! ${FOCUS} ${holdsActive ? "text-fg!" : "text-fg-soft!"}`}
              aria-expanded={!group.collapsed}
              onClick={() => updateSpaceGroups((v) => patchGroup(v, group.id, { collapsed: !group.collapsed }))}
            >
              <ChevronRight size={14} className={`shrink-0 transition-transform ${group.collapsed ? "" : "rotate-90"}`} />
              <span className="min-w-0 flex-1 truncate">{group.name}</span>
              <span className="min-w-[24px] shrink-0 text-center text-[12px] font-normal text-fg-muted tabular-nums group-hover:hidden group-focus-within:hidden">{members.length}</span>
            </button>
            <div data-no-drag className="absolute inset-y-0 right-1 flex items-center gap-0.5 opacity-0 group-hover:opacity-100 group-focus-within:opacity-100">
              <button
                className={`icon-btn size-[22px]! ${FOCUS}`}
                title="이 그룹에 Space 추가"
                aria-label={`${group.name}에 Space 추가`}
                onClick={() => {
                  updateSpaceGroups((v) => patchGroup(v, group.id, { collapsed: false }));
                  setEdit({ kind: "new-space", groupId: group.id });
                }}
              >
                <Plus size={13} />
              </button>
              <button
                className={`icon-btn size-[22px]! ${FOCUS}`}
                title="이름 변경"
                aria-label={`${group.name} 이름 변경`}
                onClick={() => setEdit({ kind: "rename-group", id: group.id })}
              >
                <Pencil size={12} />
              </button>
              <button
                className={`icon-btn size-[22px]! ${FOCUS}`}
                title="그룹 풀기 (Space는 유지)"
                aria-label={`${group.name} 그룹 풀기`}
                onClick={() => updateSpaceGroups((v) => ({ ...v, groups: v.groups.filter((g) => g.id !== group.id) }))}
              >
                <X size={13} />
              </button>
            </div>
          </div>
        )}
        {!group.collapsed && (members.length > 0 || creating) && (
          <div className="space-y-px pb-1 pl-[12px]">
            {members.map((s) => spaceRow(s, group.id))}
            {creating && newSpace(group.id)}
          </div>
        )}
      </section>
    );
  };

  const canUngroup = drag?.item.kind === "space" && drag.item.section !== UNGROUPED;
  return (
    <>
      <div className="drawer-heading mx-2">
        <span className="text-[13px] font-medium">Space 목록</span>
        <div className="ml-auto flex items-center gap-0.5">
          <button className={`icon-btn h-[26px]! w-[26px]! ${FOCUS}`} title="새 그룹" onClick={() => setEdit({ kind: "new-group" })}>
            <FolderPlus size={15} />
          </button>
          <button
            className={`icon-btn h-[26px]! w-[26px]! ${FOCUS}`}
            title={isTauri ? "폴더 열기" : "데스크톱 앱에서 사용 가능"}
            disabled={!isTauri}
            onClick={async () => {
              const dir = await pickFolder("Space 폴더 열기");
              if (dir) onOpen(dir);
            }}
          >
            <FolderOpen size={15} />
          </button>
        </div>
      </div>
      <div ref={list} className="scroll-thin flex min-h-0 flex-1 flex-col gap-px overflow-y-auto px-2 pt-1.5 pb-2">
        <div className="flex h-[30px] shrink-0 items-center gap-1.5 pr-1 pl-1.5">
          {local && <HostIcon platform={local.platform} />}
          <span className="min-w-0 truncate text-[12.5px] font-medium text-fg-soft" title={local?.hostname || undefined}>이 기기</span>
          {local && <span className="shrink-0 text-[11px] text-fg-faint">{osLabel(local.platform)}</span>}
          <StatusDot status={local?.status ?? "online"} />
          {local?.gpuBusy && <GpuPill />}
          <button className={`icon-btn ml-auto size-[24px]! ${FOCUS}`} title="새 Space" aria-label="이 기기에 새 Space" onClick={() => setEdit({ kind: "new-space" })}>
            <Plus size={14} />
          </button>
        </div>
        {pinned.length > 0 && (
          <section aria-label="고정된 Space" className="mb-1 shrink-0 space-y-px border-b-[0.5px] border-line-2 pb-1">
            {pinned.map((s) => spaceRow(s, PINNED))}
          </section>
        )}
        {edit?.kind === "new-group" && editor("", "새 그룹 이름", (name) => addGroup(name, edit.dir))}
        {groups.map(groupSection)}
        <section
          data-ungrouped
          aria-label="그룹 없는 Space"
          className={`shrink-0 space-y-px rounded-md ${remotes.length ? "" : "flex-1"} ${into(UNGROUPED) ? DROP_INTO : canUngroup ? "ring-1 ring-inset ring-line" : ""}`}
        >
          {unpinnedRows(ungroupedDirs).map((s) => spaceRow(s, UNGROUPED))}
          {edit?.kind === "new-space" && !edit.groupId && !edit.hostId ? (
            newSpace()
          ) : (
            <button className={`session-row text-fg-muted! ${FOCUS}`} onClick={() => setEdit({ kind: "new-space" })}>
              <Plus size={15} className="shrink-0" /> 새 Space
            </button>
          )}
        </section>
        {remotes.map((host) => (
          <RemoteHostSection key={host.id} host={host} spaces={hostSpaces[host.id]} activeDir={host.id === activeHostId ? shownDir : undefined}
            edit={edit} setEdit={setEdit} editor={editor} onHosts={onHosts} onToast={onToast}
            onOpen={(dir) => openOn(host.id, dir)} onCreate={(title) => createOn(host.id, title)} onRename={(dir, title) => renameOn(host.id, dir, title)} />
        ))}
      </div>
      <div className="shrink-0 border-t-[0.5px] border-line px-2 py-1.5">
        <button className={`session-row text-fg-muted! ${FOCUS}`} onClick={onPair}>
          <Plus size={15} className="shrink-0" /> 원격 호스트 연결
        </button>
      </div>

      {/* Glass sidebars are containing blocks for fixed children, so these live on the body. */}
      {drag && createPortal(
        <div ref={placeGhost} data-drag-ghost className="floating-pill pointer-events-none fixed! top-0 left-0 z-[80] h-[28px]! max-w-[200px] gap-1.5! px-3! text-[12.5px] text-fg">
          {drag.item.kind === "group" && <Folder size={13} className="shrink-0 text-fg-muted" />}
          <span className="truncate">{drag.item.label}</span>
        </div>,
        document.body,
      )}
      {menu && createPortal(
        <SpaceMenu
          {...menu}
          groups={groups}
          pinned={pinnedDirs.has(menu.dir)}
          onClose={() => setMenu(null)}
          onPin={(on) => updateSpaceGroups((v) => setPinned(v, menu.dir, on))}
          onCopyPath={() =>
            void copyText(menu.dir).then(
              () => onToast("경로를 복사했습니다"),
              (err) => onToast(`경로를 복사하지 못했습니다: ${errorText(err)}`, "error"),
            )
          }
          onOpenFolder={() => void apiFor(LOCAL_HOST_ID).openSpaceFolder(menu.dir).catch((err) => onToast(`폴더를 열지 못했습니다: ${errorText(err)}`, "error"))}
          onRename={() => setEdit({ kind: "rename-space", dir: menu.dir })}
          onAssign={(id) => updateSpaceGroups((v) => (id ? moveSpace(v, menu.dir, { section: id }) : leaveGroup(v, menu.dir)))}
          onNewGroup={() => setEdit({ kind: "new-group", dir: menu.dir })}
        />,
        document.body,
      )}
    </>
  );
}

const MENU_ITEM = `menu-item ${FOCUS}`;
const MENU_ICON = { size: 14, className: "shrink-0 text-fg-muted" };

/** A menu at a point of the window. Any click inside closes it unless the item stops it. */
function PopMenu({ x, y, label, onClose, children }: { x: number; y: number; label: string; onClose: () => void; children: ReactNode }) {
  const menu = useRef<HTMLDivElement>(null);
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  useLayoutEffect(() => {
    const el = menu.current!;
    el.style.left = Math.max(8, Math.min(x, innerWidth - el.offsetWidth - 8)) + "px";
    el.style.top = Math.max(8, Math.min(y, innerHeight - el.offsetHeight - 8)) + "px";
    el.querySelector("button")?.focus({ preventScroll: true });
  }, [x, y]);
  useEffect(() => {
    const outside = (e: PointerEvent) => {
      if (!menu.current?.contains(e.target as Node)) closeRef.current();
    };
    const close = () => closeRef.current();
    document.addEventListener("pointerdown", outside, true);
    window.addEventListener("blur", close);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("blur", close);
    };
  }, []);
  return (
    <div
      ref={menu}
      role="group"
      aria-label={label}
      className="menu pop-in scroll-thin fixed z-[60] max-h-[calc(100vh-16px)] w-[200px] overflow-y-auto"
      onClick={onClose}
      onContextMenu={(e) => e.preventDefault()}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onClose();
        }
        if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
        e.preventDefault();
        e.stopPropagation();
        const items = [...e.currentTarget.querySelectorAll("button")];
        const i = items.indexOf(document.activeElement as HTMLButtonElement);
        items[(i + (e.key === "ArrowDown" ? 1 : -1) + items.length) % items.length].focus();
      }}
    >
      {children}
    </div>
  );
}

/** Right-click menu of a Space row. It never moves or changes folders on disk. */
function SpaceMenu({ dir, x, y, groups, pinned, onClose, onPin, onCopyPath, onOpenFolder, onRename, onAssign, onNewGroup }: {
  dir: string;
  x: number;
  y: number;
  groups: SpaceGroup[];
  pinned: boolean;
  onClose: () => void;
  onPin: (on: boolean) => void;
  onCopyPath: () => void;
  onOpenFolder: () => void;
  onRename: () => void;
  /** Without a group the Space leaves its current one. */
  onAssign: (groupId?: string) => void;
  onNewGroup: () => void;
}) {
  const current = groups.find((g) => g.spaceDirs.includes(dir));
  const PinIcon = pinned ? PinOff : Pin;
  return (
    <PopMenu x={x} y={y} label="Space 메뉴" onClose={onClose}>
      <button className={MENU_ITEM} onClick={() => onPin(!pinned)}><PinIcon {...MENU_ICON} />{pinned ? "고정 해제" : "상단 고정"}</button>
      <button className={MENU_ITEM} onClick={onCopyPath}><Copy {...MENU_ICON} />경로 복사</button>
      <button className={MENU_ITEM} onClick={onOpenFolder}><FolderOpen {...MENU_ICON} />{IS_MAC ? "Finder에서 열기" : "탐색기에서 열기"}</button>
      <div className="menu-sep" />
      <button className={MENU_ITEM} onClick={onRename}><Pencil {...MENU_ICON} />이름 변경</button>
      <div className="menu-sep" />
      <div className="px-2 pt-1 pb-1.5 text-[11.5px] text-fg-muted">그룹으로 이동</div>
      {groups.map((g) => (
        <button key={g.id} className={MENU_ITEM} onClick={() => onAssign(g.id)}>
          <span className="min-w-0 flex-1 truncate">{g.name}</span>
          {g === current && <Check {...MENU_ICON} />}
        </button>
      ))}
      <button className={MENU_ITEM} onClick={onNewGroup}><FolderPlus {...MENU_ICON} />새 그룹</button>
      {current && <button className={MENU_ITEM} onClick={() => onAssign()}><FolderMinus {...MENU_ICON} />그룹 해제</button>}
    </PopMenu>
  );
}

// ------------------------------------------------------------------ hosts

const HOST_ICONS: Record<string, typeof Monitor> = { windows: Monitor, macos: Laptop };
function HostIcon({ platform }: { platform: string }) {
  const Icon = HOST_ICONS[platform.toLowerCase()] ?? Server;
  return <Icon size={14} className="shrink-0 text-fg-muted" aria-hidden />;
}

const STATUS: Record<HostStatus, { label: string; dot: string }> = {
  online: { label: "온라인", dot: "bg-emerald-400" },
  connecting: { label: "연결 중", dot: "pulse-dot bg-fg-muted" },
  offline: { label: "오프라인", dot: "bg-fg-faint" },
  error: { label: "연결 오류", dot: "bg-danger" },
};
const StatusDot = ({ status }: { status: HostStatus }) => (
  <span role="img" aria-label={STATUS[status].label} title={STATUS[status].label} className={`size-[6px] shrink-0 rounded-full ${STATUS[status].dot}`} />
);
const HOST_BADGE = "shrink-0 rounded-[4px] border-[0.5px] border-line-2 px-1 text-[10.5px] leading-[15px] font-normal text-fg-muted";
const GpuPill = () => (
  <span className={`${HOST_BADGE} flex items-center gap-1 text-fg-soft!`} title="GPU 사용 중">
    <span className="pulse-dot size-1 rounded-full bg-fg" />GPU
  </span>
);

const COLLAPSED_KEY = "sietch.collapsedHosts";
function readCollapsed(): string[] {
  try {
    const raw = JSON.parse(localStorage.getItem(COLLAPSED_KEY) ?? "[]");
    return Array.isArray(raw) ? raw.filter((id) => typeof id === "string") : [];
  } catch {
    return [];
  }
}

/** One paired host and its Spaces, in the order the host gives them. */
function RemoteHostSection({ host, spaces, activeDir, edit, setEdit, editor, onOpen, onCreate, onRename, onHosts, onToast }: {
  host: HostEntry;
  spaces?: SpaceSummary[];
  activeDir?: string;
  edit: SidebarEdit | null;
  setEdit: Dispatch<SetStateAction<SidebarEdit | null>>;
  editor: (initial: string, placeholder: string | undefined, onDone: (value: string) => void) => ReactNode;
  onOpen: (dir: string) => void;
  onCreate: (title: string) => void;
  onRename: (dir: string, title: string) => void;
  onHosts: (hosts: HostEntry[]) => void;
  onToast: (msg: string, kind?: "info" | "error") => void;
}) {
  const [collapsed, setCollapsed] = useState(() => readCollapsed().includes(host.id));
  const [menu, setMenu] = useState<{ x: number; y: number; space?: SpaceSummary } | null>(null);
  const [leaving, setLeaving] = useState(false);
  const [busy, setBusy] = useState(false);
  const online = host.status === "online";
  const connecting = host.status === "connecting" || busy;
  const creating = edit?.kind === "new-space" && edit.hostId === host.id;

  const collapse = (next: boolean) => {
    setCollapsed(next);
    const rest = readCollapsed().filter((id) => id !== host.id);
    localStorage.setItem(COLLAPSED_KEY, JSON.stringify(next ? [...rest, host.id] : rest));
  };
  const act = async (failure: string, task: () => Promise<unknown>) => {
    setBusy(true);
    try {
      await task();
    } catch (err) {
      onToast(`${failure}: ${errorText(err)}`, "error");
    } finally {
      setBusy(false);
      api.listHosts().then(onHosts, () => {});
    }
  };
  const reconnect = () => void act(`${host.name}에 다시 연결하지 못했습니다`, () => api.reconnectRemoteHost(host.id));
  const openMenu = (x: number, y: number, space?: SpaceSummary) => {
    setLeaving(false);
    setMenu({ x, y, space });
  };
  const newSpace = () => {
    collapse(false);
    setEdit({ kind: "new-space", hostId: host.id });
  };
  const detail = [host.hostname, osLabel(host.platform), host.version && `v${host.version}`, STATUS[host.status].label].filter(Boolean).join(" · ");

  return (
    <section aria-label={host.name} data-host-id={host.id} className="relative mt-2 shrink-0 border-t-[0.5px] border-line pt-1.5">
      {edit?.kind === "rename-host" && edit.hostId === host.id ? (
        editor(host.name, host.hostname || "호스트 이름", (name) => void act("이름을 바꾸지 못했습니다", () => api.renameRemoteHost(host.id, name)))
      ) : (
        <div className="group relative rounded-md" onContextMenu={(e) => {
          e.preventDefault();
          openMenu(e.clientX, e.clientY);
        }}>
          <button
            className={`session-row h-[30px]! gap-1.5! pl-1! text-[12.5px]! font-medium ${online ? "group-hover:pr-[54px]! group-focus-within:pr-[54px]!" : "group-hover:pr-[30px]! group-focus-within:pr-[30px]!"} ${FOCUS} ${collapsed && activeDir ? "text-fg!" : "text-fg-soft!"}`}
            aria-expanded={!collapsed}
            title={detail}
            onClick={() => collapse(!collapsed)}
          >
            <ChevronRight size={14} className={`shrink-0 transition-transform ${collapsed ? "" : "rotate-90"}`} />
            <HostIcon platform={host.platform} />
            <span className="min-w-0 truncate">{host.name}</span>
            <StatusDot status={busy ? "connecting" : host.status} />
            <span className="ml-auto flex shrink-0 items-center gap-1 group-hover:hidden group-focus-within:hidden">
              {host.gpuBusy && <GpuPill />}
              {online && host.transport !== "local" && <span className={HOST_BADGE}>{host.transport === "relay" ? "Relay" : "Direct"}</span>}
            </span>
          </button>
          <div className="absolute inset-y-0 right-1 flex items-center gap-0.5 opacity-0 group-hover:opacity-100 group-focus-within:opacity-100">
            {online && (
              <button className={`icon-btn size-[22px]! ${FOCUS}`} title="새 Space" aria-label={`${host.name}에 새 Space`} onClick={newSpace}>
                <Plus size={13} />
              </button>
            )}
            <button className={`icon-btn size-[22px]! ${FOCUS}`} title="호스트 메뉴" aria-label={`${host.name} 메뉴`} onClick={(e) => {
              const r = e.currentTarget.getBoundingClientRect();
              openMenu(r.left, r.bottom + 4);
            }}>
              <Ellipsis size={14} />
            </button>
          </div>
        </div>
      )}
      {!collapsed && (online ? (
        <div className="space-y-px pb-1 pl-[12px]">
          {!spaces && <p className="flex h-8 items-center gap-1.5 px-2 text-[12px] text-fg-muted"><Loader2 size={12} className="animate-spin" />Space를 불러오는 중…</p>}
          {spaces?.map((s) => {
            const active = s.spaceDir === activeDir;
            if (edit?.kind === "rename-space" && edit.hostId === host.id && edit.dir === s.spaceDir)
              return <div key={s.spaceDir}>{editor(s.title, undefined, (title) => onRename(s.spaceDir, title))}</div>;
            return (
              <div key={s.spaceDir} className={`session-row ${active ? "is-active" : ""}`} onContextMenu={(e) => {
                e.preventDefault();
                openMenu(e.clientX, e.clientY, s);
              }}>
                <button className={`h-full min-w-0 flex-1 truncate rounded-[4px] text-left ${FOCUS}`} aria-current={active ? "page" : undefined}
                  title={s.spaceDir} onClick={() => { if (!active) onOpen(s.spaceDir); }}>{s.title}</button>
                <span className="min-w-[24px] shrink-0 text-center text-[12px] text-fg-muted tabular-nums">{s.artifactCount}</span>
              </div>
            );
          })}
          {spaces && !spaces.length && !creating && <p className="px-2 py-1.5 text-[12px] text-fg-muted">아직 Space가 없습니다</p>}
          {creating && editor("", "새 Space 이름", onCreate)}
        </div>
      ) : (
        <div className="flex items-center gap-2 pt-0.5 pr-1 pb-1.5 pl-[26px] text-[12px] leading-[17px] text-fg-muted">
          <span role="status" className="line-clamp-3 min-w-0 flex-1 [overflow-wrap:anywhere]" title={host.error}>
            {connecting ? "연결하는 중…" : host.status === "error" ? "연결하지 못했습니다" : "오프라인 상태입니다"}
            {!connecting && host.error && <span className="block text-[11px] text-fg-faint">{host.error}</span>}
          </span>
          {!connecting && <button className={`pill-btn h-[24px]! shrink-0 ${FOCUS}`} onClick={reconnect}><RefreshCw size={12} />재연결</button>}
        </div>
      ))}
      {menu && createPortal(
        <PopMenu x={menu.x} y={menu.y} label={menu.space ? "Space 메뉴" : "호스트 메뉴"} onClose={() => setMenu(null)}>
          {menu.space ? (
            <>
              <button className={MENU_ITEM} onClick={() => void copyText(menu.space!.spaceDir).then(
                () => onToast("경로를 복사했습니다"),
                (err) => onToast(`경로를 복사하지 못했습니다: ${errorText(err)}`, "error"),
              )}><Copy {...MENU_ICON} />경로 복사</button>
              <button className={MENU_ITEM} onClick={() => setEdit({ kind: "rename-space", dir: menu.space!.spaceDir, hostId: host.id })}><Pencil {...MENU_ICON} />이름 변경</button>
            </>
          ) : (
            <>
              <button className={MENU_ITEM} disabled={connecting} onClick={reconnect}><RefreshCw {...MENU_ICON} />재연결</button>
              <button className={MENU_ITEM} onClick={() => setEdit({ kind: "rename-host", hostId: host.id })}><Pencil {...MENU_ICON} />이름 변경</button>
              <div className="menu-sep" />
              {/* Coming back takes a new pairing code, so this asks once. */}
              <button className={`${MENU_ITEM} text-danger!`} onClick={(e) => {
                if (leaving) return void act("연결을 해제하지 못했습니다", () => api.removeRemoteHost(host.id));
                e.stopPropagation();
                setLeaving(true);
              }}><Unplug size={14} className="shrink-0" />{leaving ? "한 번 더 눌러 해제" : "호스트 연결 해제"}</button>
            </>
          )}
        </PopMenu>,
        document.body,
      )}
    </section>
  );
}
