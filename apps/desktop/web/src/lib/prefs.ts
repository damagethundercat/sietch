import { useSyncExternalStore } from "react";

export type QuotaPosition = "rail" | "topbar";

const KEY = "sietch.quotaPosition";
const listeners = new Set<() => void>();
const read = (): QuotaPosition => (localStorage.getItem(KEY) === "topbar" ? "topbar" : "rail");

export function setQuotaPosition(position: QuotaPosition) {
  localStorage.setItem(KEY, position);
  listeners.forEach((fn) => fn());
}

export function useQuotaPosition(): QuotaPosition {
  return useSyncExternalStore((fn) => {
    listeners.add(fn);
    return () => listeners.delete(fn);
  }, read);
}
