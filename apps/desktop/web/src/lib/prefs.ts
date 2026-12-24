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
