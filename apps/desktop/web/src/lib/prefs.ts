import { useSyncExternalStore } from "react";

export type QuotaPosition = "rail" | "topbar";

const KEY = "sietch.quotaPosition";
const listeners = new Set<() => void>();
const subscribe = (fn: () => void) => {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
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

/** Sidebar grouping only. Space folders on disk never move. */
export interface SpaceGroup {
  id: string;
  name: string;
  collapsed?: boolean;
  spaceDirs: string[];
}
export interface SpaceGroups {
  groups: SpaceGroup[];
}

const GROUPS_KEY = "sietch.spaceGroups";
let groupsCache: { raw: string | null; value: SpaceGroups } = { raw: null, value: { groups: [] } };

function parseGroups(raw: string | null): SpaceGroups {
  try {
    const list: unknown = JSON.parse(raw ?? "{}")?.groups;
    if (!Array.isArray(list)) return { groups: [] };
    return {
      groups: list
        .filter((g) => g && typeof g.id === "string" && typeof g.name === "string" && Array.isArray(g.spaceDirs))
        .map((g) => ({ id: g.id, name: g.name, collapsed: !!g.collapsed, spaceDirs: g.spaceDirs.filter((d: unknown) => typeof d === "string") })),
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
