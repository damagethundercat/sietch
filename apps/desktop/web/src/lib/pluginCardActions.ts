import type { MediaKind, PluginCardActionSpec, PluginInfo } from "../types";

/** Pure matching for plugin entries in the canvas context menu. */

export type CardKind = MediaKind | "note" | "section";
export interface CardItem {
  kind: CardKind;
  id: string;
  label: string;
  /** Absolute path of a media file. */
  path?: string;
}

const accepts = (action: PluginCardActionSpec, kind: CardKind) => action.targets.includes(kind) || action.targets.includes("any");

/** Actions for the clicked item. With several items selected, only those that take more than one. */
export function matchCardActions(plugins: readonly PluginInfo[], kind: CardKind, selCount = 1): PluginCardActionSpec[] {
  return plugins.flatMap((plugin) => (plugin.enabled && plugin.supported ? plugin.cardActions ?? [] : []))
    .filter((action) => accepts(action, kind) && (selCount <= 1 || action.multiSelect === true));
}

/** What an action runs on: the clicked item first, then the other selected ones it accepts. */
export function cardActionItems(action: PluginCardActionSpec, primary: CardItem, selected: readonly CardItem[]): CardItem[] {
  if (!action.multiSelect) return [primary];
  return [primary, ...selected.filter((item) => item.id !== primary.id && accepts(action, item.kind))];
}

/** Parameters of the backend action. The selection wins over a manifest parameter of the same name. */
export function cardActionParams(action: PluginCardActionSpec, items: readonly CardItem[], spaceDir: string): Record<string, unknown> {
  const { params } = action;
  return {
    ...(params && typeof params === "object" && !Array.isArray(params) ? params : {}),
    artifactIds: items.filter((i) => i.kind !== "note" && i.kind !== "section").map((i) => i.id),
    noteIds: items.filter((i) => i.kind === "note").map((i) => i.id),
    sectionIds: items.filter((i) => i.kind === "section").map((i) => i.id),
    primaryId: items[0]?.id,
    paths: items.flatMap((i) => i.path ?? []),
    spaceDir,
  };
}

export function fillPrompt(template: string, items: readonly CardItem[]): string {
  const values: Record<string, string> = {
    label: (items[0]?.label ?? "").replace(/\s+/g, " ").trim().slice(0, 80),
    count: String(items.length),
  };
  return template.replace(/\{\{\s*(label|count)\s*\}\}/g, (_, key: string) => values[key]);
}

/** Full dock id of the panel an action opens. A manifest may give the short or the full id. */
export const cardActionPanel = ({ pluginId, panelId }: PluginCardActionSpec) =>
  !panelId ? undefined : panelId.startsWith("plugin:") ? panelId : `plugin:${pluginId}:${panelId}`;

export const CARD_ICONS = ["sparkles", "wand", "send", "layers", "sliders", "eye", "palette", "scissors", "play", "wrench", "puzzle"] as const;
export type CardIcon = (typeof CARD_ICONS)[number];
export const cardIcon = (token?: string): CardIcon => CARD_ICONS.find((name) => name === token?.trim().toLowerCase()) ?? "puzzle";
