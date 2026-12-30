import type { CanvasArtifact, PluginCardRendererMatch, PluginCardRendererSpec, PluginInfo } from "../types";

/** Pure matching of canvas cards to the plugin pages that draw them. */

export interface CardRendererEntry {
  plugin: PluginInfo;
  renderer: PluginCardRendererSpec;
}

const order = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);

/** Renderers of usable plugins, the strongest first. */
export function collectCardRenderers(plugins: readonly PluginInfo[]): CardRendererEntry[] {
  return plugins
    .flatMap((plugin) => (plugin.enabled && plugin.supported ? plugin.cardRenderers ?? [] : []).map((renderer) => ({ plugin, renderer })))
    .sort((a, b) => (b.renderer.priority ?? 0) - (a.renderer.priority ?? 0)
      || order(a.plugin.id, b.plugin.id) || order(a.renderer.rendererId, b.renderer.rendererId));
}

/** Lowercase, without the dot. Empty when the file name has none. */
function extensionOf(path = ""): string {
  const name = path.split(/[\\/]/).pop()!;
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

function matches(artifact: CanvasArtifact, match: PluginCardRendererMatch): boolean {
  const mime = (artifact.mimeType ?? "").toLowerCase();
  const extensions = [extensionOf(artifact.filePath), extensionOf(artifact.filename)].filter(Boolean);
  const { pluginId, method } = artifact.recipe ?? {};
  // One entry per matcher field: what it lists, and whether any of it fits.
  const checks: [readonly string[] | undefined, (value: string) => boolean][] = [
    [match.mediaKinds, (kind) => kind === artifact.mediaKind],
    [match.mimeTypes, (type) => (type.endsWith("/") ? mime.startsWith(type) : mime === type)],
    [match.extensions, (extension) => extensions.includes(extension)],
    [match.recipePluginIds, (id) => id === pluginId],
    [match.recipeMethods, (name) => name === method],
  ];
  const used = checks.filter(([values]) => values?.length);
  // A matcher without any condition would take over every card.
  return used.length > 0 && used.every(([values, fits]) => values!.some(fits));
}

/** The first match wins, so `renderers` has to come from `collectCardRenderers`. */
export function matchCardRenderer(artifact: CanvasArtifact, renderers: readonly CardRendererEntry[]): CardRendererEntry | null {
  return renderers.find(({ renderer }) => matches(artifact, renderer.match ?? {})) ?? null;
}
