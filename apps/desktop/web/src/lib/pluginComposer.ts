import type { PluginComposerControlSpec, PluginInfo, PluginSlashCommandSpec } from "../types";

/** Pure logic of plugin slash commands and composer controls. */

const order = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);
const usable = (plugins: readonly PluginInfo[]) =>
  plugins.filter((plugin) => plugin.enabled && plugin.supported).sort((a, b) => order(a.id, b.id));

// ---------------------------------------------------------------- slash commands

export interface SlashCommand {
  /** Trigger without the `/`. */
  name: string;
  label: string;
  description?: string;
  argumentHint?: string;
  /** Missing on built-in commands. */
  plugin?: { id: string; name: string };
  spec?: PluginSlashCommandSpec;
}

/** Commands of the app itself. No plugin can take their names. */
export const BUILTIN_COMMANDS: readonly SlashCommand[] = [
  { name: "blind", label: "블라인드 모드 켜기/끄기" },
  { name: "creator", label: "플러그인 제작·수정 (Creator Mode)" },
  { name: "compact", label: "현재 대화의 컨텍스트 압축" },
];

/** Built-in commands, then those of usable plugins. The first plugin id in order keeps a contested name. */
export function collectSlashCommands(plugins: readonly PluginInfo[]): SlashCommand[] {
  const commands = new Map(BUILTIN_COMMANDS.map((command) => [command.name, command]));
  for (const plugin of usable(plugins)) {
    for (const spec of plugin.slashCommands ?? []) {
      const name = spec.name.toLowerCase();
      if (!name || commands.has(name)) continue;
      const { label, description, argumentHint } = spec;
      commands.set(name, { name, label, description, argumentHint, plugin: { id: plugin.id, name: plugin.name }, spec });
    }
  }
  return [...commands.values()];
}

export interface SlashInput {
  /** The part being typed, for suggestions. Null once a space ends the name. */
  query: string | null;
  name: string;
  args: string;
}

/** Reads a message that starts with `/name`. Paths such as `/usr/bin` are ordinary text. */
export function parseSlashInput(text: string): SlashInput | null {
  const m = /^\s*\/([^\s/]*)(?:(\s)([\s\S]*))?$/.exec(text);
  if (!m) return null;
  const name = m[1].toLowerCase();
  // `/ text` names nothing.
  if (!name && m[2]) return null;
  return { query: m[2] ? null : name, name, args: (m[3] ?? "").trim() };
}

/** Names starting with the query first, then names and labels containing it. */
export function filterSlashCommands(commands: readonly SlashCommand[], query: string): SlashCommand[] {
  const q = query.trim().toLowerCase();
  const first = commands.filter(({ name }) => name.startsWith(q));
  return [...first, ...commands.filter((c) => !first.includes(c) && (c.name.includes(q) || c.label.toLowerCase().includes(q)))];
}

/** Fills in `{{args}}` and `{{selection}}` literally. Inserted text is never expanded again. */
export function expandSlashPrompt(template: string, args: string, selectionLabels: readonly string[]): string {
  const selection = selectionLabels.join(", ");
  return template.split("{{args}}").map((part) => part.split("{{selection}}").join(selection)).join(args);
}

/** Full dock id of a panel. A manifest may give the short or the full id. */
export const pluginPanelId = (pluginId: string, panelId: string) =>
  panelId.startsWith("plugin:") ? panelId : `plugin:${pluginId}:${panelId}`;

// ---------------------------------------------------------------- composer controls

/** Changed values by control id: on or off for a toggle, the chosen option for a select. */
export type ComposerControlState = Readonly<Record<string, string | boolean>>;

export function collectComposerControls(plugins: readonly PluginInfo[]): PluginComposerControlSpec[] {
  return usable(plugins).flatMap((plugin) => plugin.composerControls ?? []);
}

export function isControlOn(control: PluginComposerControlSpec, state: ComposerControlState): boolean {
  const saved = state[control.id];
  return typeof saved === "boolean" ? saved : control.defaultEnabled === true;
}

/** The chosen option. One the plugin no longer offers falls back to the default, and `""` means none on purpose. */
export function controlOption(control: PluginComposerControlSpec, state: ComposerControlState) {
  const find = (value: unknown) => control.options?.find((option) => option.value === value);
  const saved = state[control.id];
  return saved === "" ? undefined : find(saved) ?? find(control.defaultValue);
}

/** What the current controls put before a message, in the order they are shown. */
export function buildComposerPrefixes(controls: readonly PluginComposerControlSpec[], state: ComposerControlState): string[] {
  return controls.flatMap((control) => {
    const prefix = control.kind === "toggle" ? isControlOn(control, state) && control.promptPrefix
      : control.kind === "select" && controlOption(control, state)?.promptPrefix;
    return (prefix && prefix.trim()) || [];
  });
}

export function applyComposerPrefixes(prompt: string, prefixes: readonly string[] = []): string {
  const lines = prefixes.map((prefix) => prefix.trim()).filter(Boolean);
  return lines.length ? `${lines.join("\n")}\n\n${prompt}` : prompt;
}
