import { useSyncExternalStore } from "react";
import { localMediaSrc } from "../api";
import type { AppTheme, BuiltinTheme, PluginThemeSpec } from "../types";
import { isPluginThemeId, replaceTokens, resolvePluginTheme, sameTheme, sanitizePluginTheme } from "./pluginThemes";
import glassWallpaper from "../assets/wallpaper-glass.webp";
import liquidWallpaper from "../assets/wallpaper-liquid.webp";

export interface ThemeState {
  theme: AppTheme;
  /** A copy of the selected plugin theme, so first paint and other windows need no plugin list. */
  pluginTheme?: PluginThemeSpec;
  /** Absolute local image path; empty uses the bundled wallpaper for glass themes. */
  customWallpaper: string;
  glassOpacity: number;
  glassBlur: number;
  /** Monotonic revision, bumped on every local update, so cross-window sync stays ordered. */
  rev: number;
}

export const THEMES: { id: BuiltinTheme; label: string; hint: string }[] = [
  { id: "dark", label: "다크", hint: "Mixdog 그라파이트" },
  { id: "light", label: "라이트", hint: "Studio Paper" },
  { id: "glass-anime", label: "Hyprland Glass", hint: "글래스모피즘 · 아틀리에" },
  { id: "liquid-glass", label: "Liquid Glass", hint: "리퀴드 글래스 · 하늘" },
];

export const GLASS_OPACITY = { min: 0.35, max: 0.88, default: 0.62 } as const;
export const GLASS_BLUR = { min: 8, max: 40, default: 22 } as const;

const KEY = "sietch.theme.v1";
const CHANNEL = "sietch.theme";
const DEFAULTS: ThemeState = { theme: "dark", customWallpaper: "", glassOpacity: GLASS_OPACITY.default, glassBlur: GLASS_BLUR.default, rev: 0 };

const clamp = (v: unknown, lo: number, hi: number, fallback: number) =>
  typeof v === "number" && Number.isFinite(v) ? Math.min(hi, Math.max(lo, v)) : fallback;

function sanitize(raw: unknown): ThemeState {
  if (!raw || typeof raw !== "object") return DEFAULTS;
  const r = raw as Record<string, unknown>;
  const saved = isPluginThemeId(r.theme) ? sanitizePluginTheme(r.pluginTheme) : null;
  return {
    // A plugin theme is kept even before its plugin is known. `setPluginThemes` settles it.
    theme: isPluginThemeId(r.theme) || THEMES.some((t) => t.id === r.theme) ? (r.theme as AppTheme) : DEFAULTS.theme,
    ...(saved && saved.id === r.theme ? { pluginTheme: saved } : {}),
    customWallpaper: typeof r.customWallpaper === "string" ? r.customWallpaper : "",
    glassOpacity: clamp(r.glassOpacity, GLASS_OPACITY.min, GLASS_OPACITY.max, GLASS_OPACITY.default),
    glassBlur: clamp(r.glassBlur, GLASS_BLUR.min, GLASS_BLUR.max, GLASS_BLUR.default),
    rev: typeof r.rev === "number" && Number.isSafeInteger(r.rev) && r.rev >= 0 ? r.rev : 0,
  };
}

function read(): ThemeState {
  try {
    const raw = localStorage.getItem(KEY);
    return raw ? sanitize(JSON.parse(raw)) : DEFAULTS;
  } catch {
    return DEFAULTS;
  }
}

/** CSS `url("…")` for any path or URL: escapes `\\`, `"` and control characters (incl. newlines). */
export function toCssUrl(src: string): string {
  const escaped = src
    .replace(/\\/g, "\\\\")
    .replace(/"/g, '\\"')
    .replace(/[\u0000-\u001f\u007f]/g, (c) => `\\${c.charCodeAt(0).toString(16)} `);
  return `url("${escaped}")`;
}

export const isGlassTheme = (t: AppTheme) => t === "glass-anime" || t === "liquid-glass";
/** The built-in look a theme builds on. Terminals and plugin frames only know these. */
export const baseTheme = ({ theme, pluginTheme }: ThemeState): BuiltinTheme => (isPluginThemeId(theme) ? pluginTheme?.base ?? "dark" : theme);
export const bundledWallpaper = (t: AppTheme) => (t === "liquid-glass" ? liquidWallpaper : glassWallpaper);

let state = read();
let pluginThemes: readonly PluginThemeSpec[] = [];
/** Variables set by the applied plugin theme. */
let appliedTokens: string[] = [];
const listeners = new Set<() => void>();
let bus: BroadcastChannel | undefined;
// A custom wallpaper that failed to load (missing file, unsupported format) falls back to the bundled art.
let brokenWallpaper = "";
let probe = 0;

function wallpaperUrl(s: ThemeState) {
  return s.customWallpaper && s.customWallpaper !== brokenWallpaper ? localMediaSrc(s.customWallpaper) : bundledWallpaper(s.theme);
}

function apply(s: ThemeState) {
  if (typeof document === "undefined") return;
  const root = document.documentElement;
  const base = baseTheme(s);
  appliedTokens = replaceTokens(root.style, appliedTokens, s.pluginTheme);
  root.dataset.theme = base;
  if (s.pluginTheme) root.dataset.pluginTheme = s.pluginTheme.id;
  else delete root.dataset.pluginTheme;
  root.style.colorScheme = base === "light" ? "light" : "dark";
  root.style.setProperty("--glass-opacity", String(s.glassOpacity));
  root.style.setProperty("--glass-blur", `${s.glassBlur}px`);
  if (!isGlassTheme(s.theme)) {
    root.style.removeProperty("--sietch-wallpaper");
    return;
  }
  const url = wallpaperUrl(s);
  root.style.setProperty("--sietch-wallpaper", toCssUrl(url));
  if (s.customWallpaper && s.customWallpaper !== brokenWallpaper) {
    const id = ++probe;
    const img = new Image();
    img.onerror = () => {
      if (id !== probe || state.customWallpaper !== s.customWallpaper) return;
      brokenWallpaper = s.customWallpaper;
      apply(state);
    };
    img.src = url;
  }
}

function set(next: ThemeState, broadcast: boolean) {
  state = next;
  apply(state);
  listeners.forEach((fn) => fn());
  if (!broadcast) return;
  try {
    localStorage.setItem(KEY, JSON.stringify(state));
  } catch {
    /* Storage disabled */
  }
  bus?.postMessage(state);
}

/** Apply the persisted theme once, before React renders, and keep every window in sync. */
export function initTheme() {
  apply(state);
  if (typeof window === "undefined") return;
  window.addEventListener("storage", (e) => {
    if (e.key !== KEY) return;
    const stored = read();
    if (stored.rev >= state.rev) set(stored, false);
  });
  if (typeof BroadcastChannel !== "undefined") {
    bus = new BroadcastChannel(CHANNEL);
    bus.onmessage = (e: MessageEvent<unknown>) => {
      const incoming = sanitize(e.data);
      if (incoming.rev < state.rev) return; // stale, out-of-order update
      if (incoming.rev > state.rev) return set(incoming, false);
      // Same revision from two windows at once: localStorage (last write) breaks the tie.
      const stored = read();
      if (stored.rev >= state.rev) set(stored, false);
    };
  }
}

export function updateTheme(patch: Partial<Omit<ThemeState, "rev">>) {
  // An explicit wallpaper choice (even the same path after fixing the file) gets a fresh load attempt.
  if ("customWallpaper" in patch) brokenWallpaper = "";
  const next = { ...state, ...patch };
  if (patch.theme) next.pluginTheme = pluginThemes.find((t) => t.id === patch.theme) ?? (patch.theme === state.theme ? state.pluginTheme : undefined);
  set(sanitize({ ...next, rev: Math.max(state.rev, read().rev) + 1 }), true);
}

/** Themes of the current plugin list. Once `pluginsLoaded`, a selected theme that is missing from it falls back to dark. */
export function setPluginThemes(themes: PluginThemeSpec[], pluginsLoaded: boolean) {
  const changed = JSON.stringify(themes) !== JSON.stringify(pluginThemes);
  if (changed) pluginThemes = themes;
  const next = resolvePluginTheme(state.theme, state.pluginTheme, pluginThemes, pluginsLoaded);
  if (next.theme !== state.theme || !sameTheme(next.pluginTheme, state.pluginTheme)) updateTheme({ theme: next.theme });
  else if (changed) listeners.forEach((fn) => fn());
}

export function cycleTheme() {
  updateTheme({ theme: themeCycle(state.theme, pluginThemes).next.id });
}

/** The current theme and the one after it: built-in themes first, then those of plugins. */
export function themeCycle(theme: AppTheme, fromPlugins: readonly PluginThemeSpec[]) {
  const all = [...THEMES, ...fromPlugins] as { id: AppTheme; label: string }[];
  const i = all.findIndex((t) => t.id === theme);
  // A plugin theme that is still loading has no entry yet.
  return { current: all[i] ?? { id: theme, label: "플러그인 테마" }, next: all[(i + 1) % all.length] };
}

const subscribe = (fn: () => void) => {
  listeners.add(fn);
  return () => listeners.delete(fn);
};
export const useTheme = (): ThemeState => useSyncExternalStore(subscribe, () => state);
export const usePluginThemes = () => useSyncExternalStore(subscribe, () => pluginThemes);
