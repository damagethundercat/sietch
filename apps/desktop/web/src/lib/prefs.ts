import { useSyncExternalStore } from "react";
import type { ComposerControlState } from "./pluginComposer";

export type QuotaPosition = "rail" | "topbar";

const KEY = "sietch.quotaPosition";
const listeners = new Set<() => void>();
const subscribe = (fn: () => void) => {
  listeners.add(fn);
  window.addEventListener("storage", fn);
  return () => {
    listeners.delete(fn);
    window.removeEventListener("storage", fn);
  };
};
const read = (): QuotaPosition => (localStorage.getItem(KEY) === "topbar" ? "topbar" : "rail");

export function setQuotaPosition(position: QuotaPosition) {
  localStorage.setItem(KEY, position);
  listeners.forEach((fn) => fn());
}

export function useQuotaPosition(): QuotaPosition {
  return useSyncExternalStore(subscribe, read);
}

export const UI_SCALES = [0.85, 0.9, 0.95, 1, 1.05, 1.1] as const;
export type UiScale = typeof UI_SCALES[number];
export type QuotaWindow = "five_hour" | "weekly";

function preference<T extends string | number>(key: string, values: readonly T[], fallback: T) {
  const read = () => {
    const raw = localStorage.getItem(key);
    return values.find((value) => String(value) === raw) ?? fallback;
  };
  function set(value: T) {
    localStorage.setItem(key, String(value));
    listeners.forEach((fn) => fn());
  }
  function useValue() {
    return useSyncExternalStore(subscribe, read);
  }
  return { read, set, useValue };
}

export const { read: readUiScale, set: setUiScale, useValue: useUiScale } =
  preference<UiScale>("sietch.uiScale", UI_SCALES, 1);
export const { set: setQuotaWindow, useValue: useQuotaWindow } =
  preference<QuotaWindow>("sietch.quotaWindow", ["five_hour", "weekly"], "five_hour");

/** On unless turned off. */
export type TogglePref = "notifyOnComplete" | "notifySound";

export const readToggle = (key: TogglePref) => localStorage.getItem("sietch." + key) !== "0";

export function setToggle(key: TogglePref, on: boolean) {
  localStorage.setItem("sietch." + key, on ? "1" : "0");
  listeners.forEach((fn) => fn());
}

export function useToggle(key: TogglePref): boolean {
  return useSyncExternalStore(subscribe, () => readToggle(key));
}

const HIDDEN_WIDGETS_KEY = "sietch.hiddenWidgets";
let hiddenWidgetsCache: { raw: string | null; value: ReadonlySet<string> } = { raw: null, value: new Set() };

/** Top-bar widgets the user switched off, by widget id. Returns the same object until the stored value changes. */
function readHiddenWidgets(): ReadonlySet<string> {
  const raw = localStorage.getItem(HIDDEN_WIDGETS_KEY);
  if (raw !== hiddenWidgetsCache.raw) {
    let ids: string[] | undefined;
    try {
      ids = strings(JSON.parse(raw ?? "[]"));
    } catch {
      /* Damaged value: show everything. */
    }
    hiddenWidgetsCache = { raw, value: new Set(ids) };
  }
  return hiddenWidgetsCache.value;
}

export const isWidgetHidden = (id: string) => readHiddenWidgets().has(id);

export function setWidgetHidden(id: string, hidden: boolean) {
  const ids = new Set(readHiddenWidgets());
  if (hidden) ids.add(id);
  else ids.delete(id);
  localStorage.setItem(HIDDEN_WIDGETS_KEY, JSON.stringify([...ids]));
  listeners.forEach((fn) => fn());
}

export function useHiddenWidgets(): ReadonlySet<string> {
  return useSyncExternalStore(subscribe, readHiddenWidgets);
}

const COMPOSER_CONTROLS_KEY = "sietch.composerControls";
const composerControlsKey = (spaceDir?: string) => (spaceDir ? `${COMPOSER_CONTROLS_KEY}.${spaceDir}` : COMPOSER_CONTROLS_KEY);
const NO_CONTROLS: ComposerControlState = {};
/** The last value read of each key, so an unchanged one stays the same object. */
const composerControlsCache = new Map<string, { raw: string; value: ComposerControlState }>();

/** Plugin presets of a Space. A Space without its own starts from the ones saved outside any Space. */
export function readComposerControls(spaceDir?: string): ComposerControlState {
  let key = composerControlsKey(spaceDir);
  let raw = localStorage.getItem(key);
  if (raw === null) raw = localStorage.getItem((key = COMPOSER_CONTROLS_KEY));
  if (raw === null) return NO_CONTROLS;
  const cached = composerControlsCache.get(key);
  if (cached?.raw === raw) return cached.value;
  let value = NO_CONTROLS;
  try {
    const saved: unknown = JSON.parse(raw);
    if (saved && typeof saved === "object" && !Array.isArray(saved))
      value = Object.fromEntries(Object.entries(saved).filter(([, v]) => typeof v === "string" || typeof v === "boolean"));
  } catch {
    /* Damaged value: every control keeps its default. */
  }
  composerControlsCache.set(key, { raw, value });
  return value;
}

export function setComposerControl(spaceDir: string | undefined, id: string, value: string | boolean) {
  localStorage.setItem(composerControlsKey(spaceDir), JSON.stringify({ ...readComposerControls(spaceDir), [id]: value }));
  listeners.forEach((fn) => fn());
}

export const useComposerControls = (spaceDir?: string): ComposerControlState =>
  useSyncExternalStore(subscribe, () => readComposerControls(spaceDir));

/** Sidebar grouping only. Space folders on disk never move. */
export interface SpaceGroup {
  id: string;
  name: string;
  collapsed?: boolean;
  spaceDirs: string[];
}
export interface SpaceGroups {
  groups: SpaceGroup[];
  /** Shown above the groups, in this order. A pinned Space keeps its group for when it is unpinned. */
  pinned?: string[];
  /** Manual order of Spaces without a group. Spaces missing from it follow in their usual order. */
  ungroupedOrder?: string[];
}

const GROUPS_KEY = "sietch.spaceGroups";
let groupsCache: { raw: string | null; value: SpaceGroups } = { raw: null, value: { groups: [] } };

const strings = (value: unknown): string[] | undefined =>
  Array.isArray(value) ? value.filter((d): d is string => typeof d === "string") : undefined;

function parseGroups(raw: string | null): SpaceGroups {
  try {
    const stored = JSON.parse(raw ?? "{}");
    const list: unknown[] = Array.isArray(stored?.groups) ? stored.groups : [];
    return {
      groups: (list as SpaceGroup[])
        .filter((g) => g && typeof g.id === "string" && typeof g.name === "string" && Array.isArray(g.spaceDirs))
        .map((g) => ({ id: g.id, name: g.name, collapsed: !!g.collapsed, spaceDirs: strings(g.spaceDirs)! })),
      pinned: strings(stored?.pinned),
      ungroupedOrder: strings(stored?.ungroupedOrder),
    };
  } catch {
    return { groups: [] };
  }
}

/** Returns the same object until the stored value changes. */
export function readSpaceGroups(): SpaceGroups {
  const raw = localStorage.getItem(GROUPS_KEY);
  if (raw !== groupsCache.raw) groupsCache = { raw, value: parseGroups(raw) };
  return groupsCache.value;
}

export function saveSpaceGroups(value: SpaceGroups) {
  localStorage.setItem(GROUPS_KEY, JSON.stringify(value));
  listeners.forEach((fn) => fn());
}

export function useSpaceGroups(): SpaceGroups {
  return useSyncExternalStore(subscribe, readSpaceGroups);
}

/** Every change starts from the stored value, so no writer drops another's fields. */
export function updateSpaceGroups(change: (value: SpaceGroups) => SpaceGroups) {
  saveSpaceGroups(change(readSpaceGroups()));
}

/** A sidebar section: these two, or a group id. */
export const PINNED = "pinned";
export const UNGROUPED = "ungrouped";

/** Where a Space lands. Without `dir` it joins the end of the section. */
export interface SpaceSlot {
  section: string;
  dir?: string;
  after?: boolean;
}

const without = (list: string[], dir: string) => list.filter((d) => d !== dir);

function insert(list: string[], dir: string, { dir: anchor, after }: SpaceSlot): string[] {
  const next = without(list, dir);
  const i = anchor === undefined ? -1 : next.indexOf(anchor);
  next.splice(i < 0 ? next.length : i + (after ? 1 : 0), 0, dir);
  return next;
}

/** `dirs` in manual order. Those without a place yet keep their own order at the end. */
export function orderDirs(order: string[] | undefined, dirs: string[]): string[] {
  const known = new Set(dirs);
  const placed = new Set(order);
  return [...[...placed].filter((d) => known.has(d)), ...dirs.filter((d) => !placed.has(d))];
}

export function setPinned(state: SpaceGroups, dir: string, on: boolean): SpaceGroups {
  const pinned = without(state.pinned ?? [], dir);
  return { ...state, pinned: on ? [...pinned, dir] : pinned };
}

/**
 * Moves a Space to a slot. Pinning keeps its group; any other section replaces both pin and group.
 * `ungrouped` lists the Spaces without a group as shown, so a first manual move keeps the rest in place.
 */
export function moveSpace(state: SpaceGroups, dir: string, slot: SpaceSlot, ungrouped: string[] = []): SpaceGroups {
  if (slot.section === PINNED) return { ...state, pinned: insert(state.pinned ?? [], dir, slot) };
  if (slot.section !== UNGROUPED && !state.groups.some((g) => g.id === slot.section)) return state;
  const order = state.ungroupedOrder ?? [];
  return {
    pinned: without(state.pinned ?? [], dir),
    groups: state.groups.map((g) => {
      if (g.id !== slot.section) return g.spaceDirs.includes(dir) ? { ...g, spaceDirs: without(g.spaceDirs, dir) } : g;
      // Dropped on its own group's header: keep its place.
      const stays = slot.dir === undefined && g.spaceDirs.includes(dir);
      return { ...g, collapsed: false, spaceDirs: stays ? g.spaceDirs : insert(g.spaceDirs, dir, slot) };
    }),
    ungroupedOrder:
      slot.section === UNGROUPED
        ? insert([...order, ...ungrouped.filter((d) => !order.includes(d))], dir, slot)
        : state.ungroupedOrder && without(order, dir),
  };
}

/** Drops a Space's group. A pin stays. */
export function leaveGroup(state: SpaceGroups, dir: string): SpaceGroups {
  return { ...state, groups: state.groups.map((g) => ({ ...g, spaceDirs: without(g.spaceDirs, dir) })) };
}

export function patchGroup(state: SpaceGroups, id: string, patch: Partial<SpaceGroup>): SpaceGroups {
  return { ...state, groups: state.groups.map((g) => (g.id === id ? { ...g, ...patch } : g)) };
}

export function moveGroup(state: SpaceGroups, id: string, target: string, after: boolean): SpaceGroups {
  const group = state.groups.find((g) => g.id === id);
  const groups = state.groups.filter((g) => g.id !== id);
  const i = groups.findIndex((g) => g.id === target);
  if (!group || i < 0) return state;
  groups.splice(i + (after ? 1 : 0), 0, group);
  return { ...state, groups };
}
