import type { AppTheme, PluginInfo, PluginThemePreview, PluginThemeSpec } from "../types";

/** Pure plugin theme logic, kept free of React, the DOM and assets so `node --test` can load it. */

export const isPluginThemeId = (id: unknown): id is `plugin:${string}:${string}` =>
  typeof id === "string" && /^plugin:[^:\s]+:[^:\s]+$/.test(id);

/** Set by the host on the same element. A theme never overrides them, so clearing a theme never drops them. */
const HOST_KEYS = new Set(["--glass-opacity", "--glass-blur", "--sietch-wallpaper", "--ui-zoom", "--preview-scale"]);
const MAX_VALUE = 512;

/** The backend validates manifests as well. This is the last check before a value reaches the page. */
export function isSafeCssValue(value: unknown): value is string {
  return typeof value === "string" && !!value.trim() && value.length <= MAX_VALUE &&
    // No way out of the declaration. A backslash could spell a blocked function with escapes.
    !/[;{}\\\u0000-\u001f\u007f]|\/\*/.test(value) &&
    // Nothing that loads a resource.
    !/(?:url|image-set|image|src|expression)\s*\(|@import|javascript:/i.test(value);
}

export const isSafeToken = (key: string, value: unknown): value is string =>
  /^--[a-z0-9][a-z0-9_-]*$/i.test(key) && !HOST_KEYS.has(key) && isSafeCssValue(value);

export function safeTokens(raw: unknown): Record<string, string> {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
  return Object.fromEntries(Object.entries(raw).flatMap(([key, value]) => (isSafeToken(key, value) ? [[key, value.trim()]] : [])));
}

function safePreview(raw: unknown): PluginThemePreview | undefined {
  const p = raw as PluginThemePreview | null | undefined;
  if (!p || ![p.bg, p.tile, p.rim, p.ink].every(isSafeCssValue)) return undefined;
  return { bg: p.bg, tile: p.tile, rim: p.rim, ink: p.ink };
}

/** A clean copy of a theme from a manifest, storage or another window. `null` when it cannot be used. */
export function sanitizePluginTheme(raw: unknown): PluginThemeSpec | null {
  if (!raw || typeof raw !== "object") return null;
  const t = raw as Partial<PluginThemeSpec>;
  if (!isPluginThemeId(t.id) || t.id !== `plugin:${t.pluginId}:${t.themeId}` || (t.base !== "dark" && t.base !== "light")) return null;
  const preview = safePreview(t.preview);
  return {
    id: t.id, pluginId: t.pluginId!, themeId: t.themeId!,
    label: typeof t.label === "string" && t.label.trim() ? t.label : t.themeId!,
    ...(typeof t.hint === "string" && t.hint ? { hint: t.hint } : {}),
    base: t.base, tokens: safeTokens(t.tokens),
    ...(preview ? { preview } : {}),
  };
}

/** Themes of every enabled and supported plugin. */
export function collectPluginThemes(plugins: readonly PluginInfo[]): PluginThemeSpec[] {
  const found = new Map<string, PluginThemeSpec>();
  for (const plugin of plugins) {
    if (!plugin.enabled || !plugin.supported) continue;
    for (const raw of plugin.themes ?? []) {
      const theme = sanitizePluginTheme(raw);
      if (theme && theme.pluginId === plugin.id && !found.has(theme.id)) found.set(theme.id, theme);
    }
  }
  return [...found.values()];
}

export const sameTheme = (a: PluginThemeSpec | undefined, b: PluginThemeSpec | undefined) => JSON.stringify(a) === JSON.stringify(b);

/**
 * The theme to use after the plugin list changed. Until the list has loaded, a plugin theme stays selected, with the
 * saved copy if there is one. Afterwards a theme whose plugin is gone or disabled falls back to dark.
 */
export function resolvePluginTheme(
  theme: AppTheme, saved: PluginThemeSpec | undefined, available: readonly PluginThemeSpec[], pluginsLoaded: boolean,
): { theme: AppTheme; pluginTheme?: PluginThemeSpec } {
  if (!isPluginThemeId(theme)) return { theme };
  const pluginTheme = available.find((t) => t.id === theme) ?? (!pluginsLoaded && saved?.id === theme ? saved : undefined);
  if (pluginTheme) return { theme, pluginTheme };
  return pluginsLoaded ? { theme: "dark" } : { theme };
}

/** The chrome reads `--mx-*` while utilities read `--color-*`. A theme that sets one side still colors both. */
const MIRRORS: Record<string, string[]> = {
  "--color-deep": ["--mx-bg-deep"],
  "--color-band": ["--mx-window-band"],
  "--color-sheet": ["--mx-workspace-sheet"],
  "--color-base": ["--mx-bg-base", "--mx-popup-bg"],
  "--color-layer-1": ["--mx-bg-layer-1"],
  "--color-layer-2": ["--mx-bg-layer-2"],
  "--color-layer-3": ["--mx-bg-layer-3"],
  "--color-composer": ["--mx-composer-surface"],
  "--color-fg": ["--mx-text"],
  "--color-fg-soft": ["--mx-text-soft"],
  "--color-fg-muted": ["--mx-text-muted"],
  "--color-line": ["--mx-border-muted"],
  "--color-line-2": ["--mx-border"],
  "--color-line-3": ["--mx-border-strong"],
  "--color-hover": ["--mx-hover"],
  "--color-pressed": ["--mx-pressed"],
  "--color-accent": ["--mx-accent", "--mx-wire-hot"],
  "--color-accent-bg": ["--mx-accent-bg"],
  "--color-danger": ["--mx-danger"],
  "--color-danger-bg": ["--mx-danger-bg"],
  "--color-warning": ["--mx-warning"],
  "--color-success": ["--mx-success"],
  "--color-scrim": ["--mx-scrim"],
  // Names from the plugin contract, and the way back to utilities.
  "--mx-canvas-dot": ["--mx-dot"],
  "--mx-hover": ["--color-hover"],
  "--mx-active": ["--mx-pressed", "--color-pressed"],
  "--mx-border": ["--color-line-2"],
  "--mx-border-strong": ["--color-line-3"],
  "--mx-accent": ["--color-accent", "--mx-wire-hot"],
  "--mx-accent-soft": ["--mx-selection"],
};

/** Validated tokens plus their `--mx-*` counterparts. What the theme sets itself always wins. */
export function themeTokens(theme: PluginThemeSpec): Record<string, string> {
  const own = safeTokens(theme.tokens);
  const all = { ...own };
  for (const [key, targets] of Object.entries(MIRRORS)) {
    const value = own[key];
    // A `var()` may point at the counterpart itself, and a cycle would void both.
    if (!value || /var\s*\(/i.test(value)) continue;
    for (const target of targets) if (!(target in own)) all[target] = value;
  }
  const shadow = own["--mx-shadow"];
  // Either a whole shadow or just its color.
  if (shadow && !("--mx-popup-shadow" in own)) all["--mx-popup-shadow"] = /\dpx/.test(shadow) ? shadow : `0 12px 28px ${shadow}`;
  return all;
}

/** Replaces the variables of the previous theme and returns the names now set, for the next call. */
export function replaceTokens(style: Pick<CSSStyleDeclaration, "setProperty" | "removeProperty">, previous: readonly string[], theme?: PluginThemeSpec): string[] {
  for (const key of previous) style.removeProperty(key);
  const tokens = theme ? themeTokens(theme) : {};
  for (const [key, value] of Object.entries(tokens)) style.setProperty(key, value);
  return Object.keys(tokens);
}

/** Colors of the settings card: the theme's own preview, else its tokens, else the swatch of its base. */
export function themeSwatch(theme: PluginThemeSpec, base: PluginThemePreview): PluginThemePreview {
  const preview = safePreview(theme.preview);
  if (preview) return preview;
  const tokens = safeTokens(theme.tokens);
  // A swatch renders under whatever theme is active, so a `var()` would resolve to the wrong colors.
  const pick = (key: string, fallback: string) => (tokens[key] && !/var\s*\(/i.test(tokens[key]) ? tokens[key] : fallback);
  return {
    bg: pick("--color-band", base.bg), tile: pick("--color-sheet", base.tile),
    rim: pick("--color-line", base.rim), ink: pick("--color-fg-muted", base.ink),
  };
}
