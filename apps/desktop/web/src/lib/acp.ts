import type { AcpProviderSpec, AcpProviderStatus, AgentProvider, AppSettings } from "../types";

export const providerNames: Record<AgentProvider, string> = { codex: "Codex", antigravity: "Antigravity", claude: "Claude", acp: "ACP" };

/** Used until the user picks one, when no other registered CLI is installed. */
export const DEFAULT_ACP_PROVIDER = "opencode";
/** Ids the backend registers itself, so a custom provider cannot take them. */
export const BUILTIN_ACP_PROVIDERS = [DEFAULT_ACP_PROVIDER, "pi", "gemini-cli"];

export const isAgentProvider = (value: unknown): value is AgentProvider => typeof value === "string" && Object.hasOwn(providerNames, value);

type AcpSettings = Pick<AppSettings, "acpProviders" | "customAcpProviders" | "acpProviderId">;

/** Detected providers, plus custom ones not probed yet. A custom one the user has deleted is left out. */
export function mergeAcpProviders(statuses: AcpProviderStatus[] = [], custom?: AcpProviderSpec[]): AcpProviderStatus[] {
  const known = new Set(statuses.map((s) => s.spec.id));
  return [
    ...statuses.filter(({ spec }) => spec.builtin || !custom || BUILTIN_ACP_PROVIDERS.includes(spec.id) || custom.some((c) => c.id === spec.id)),
    ...(custom ?? []).filter((c) => !known.has(c.id)).map((spec) => ({ spec, available: false })),
  ];
}
export const acpProvidersOf = (s: AcpSettings) => mergeAcpProviders(s.acpProviders, s.customAcpProviders);

export const findAcpProvider = (s: AcpSettings, id?: string) => acpProvidersOf(s).find((p) => p.spec.id === id);

/** The ACP provider to use when nothing more specific is set. */
export function defaultAcpProviderId(s: AcpSettings): string {
  return s.acpProviderId || acpProvidersOf(s).find((p) => p.available)?.spec.id || DEFAULT_ACP_PROVIDER;
}

/** `OpenCode` rather than `ACP` once the actual provider is known. */
export function providerLabel(provider: AgentProvider, acpProviderId?: string, acpProviders?: AcpProviderStatus[]): string {
  if (provider !== "acp" || !acpProviderId) return providerNames[provider];
  return acpProviders?.find((p) => p.spec.id === acpProviderId)?.spec.name || acpProviderId;
}

/** `2.1.355 (Claude Code)` and `codex-cli 0.150.0` → the number alone. */
export const shortVersion = (version?: string | null) => version?.match(/\d+(?:\.\d+)+[\w.+-]*/)?.[0] ?? version?.trim() ?? "";

/** Splits on whitespace. Quotes keep an argument together. Null when a quote is left open. */
export function splitAcpArgs(text: string): string[] | null {
  const args: string[] = [];
  let current: string | undefined;
  let quote = "";
  for (const char of text) {
    if (quote) {
      if (char === quote) quote = "";
      else current += char;
    } else if (char === '"' || char === "'") {
      quote = char;
      current ??= "";
    } else if (/\s/.test(char)) {
      if (current !== undefined) args.push(current);
      current = undefined;
    } else current = (current ?? "") + char;
  }
  if (quote) return null;
  return current === undefined ? args : [...args, current];
}

export const acpCommandLine = ({ command, args }: Pick<AcpProviderSpec, "command" | "args">) =>
  [command, ...args].map((part) => (!part || /\s/.test(part) ? `"${part}"` : part)).join(" ");

export interface AcpDraft { id: string; name: string; command: string; args: string; defaultModel: string }
export const EMPTY_ACP_DRAFT: AcpDraft = { id: "", name: "", command: "", args: "", defaultModel: "" };

/** The provider a filled-in form describes, or what is wrong with each field. */
export function parseAcpDraft(draft: AcpDraft, taken: string[]): { spec?: AcpProviderSpec; errors: Partial<Record<keyof AcpDraft, string>> } {
  const id = draft.id.trim();
  const name = draft.name.trim();
  const command = draft.command.trim();
  const defaultModel = draft.defaultModel.trim();
  const args = splitAcpArgs(draft.args);
  const errors: Partial<Record<keyof AcpDraft, string>> = {};
  if (!/^[a-z0-9][a-z0-9_-]{0,47}$/.test(id)) errors.id = "ID는 영문 소문자·숫자로 시작하고 하이픈·밑줄을 포함해 48자 이내로 입력하세요";
  else if (taken.includes(id) || BUILTIN_ACP_PROVIDERS.includes(id)) errors.id = "이미 사용 중인 ID입니다";
  if (!name) errors.name = "이름을 입력하세요";
  else if ([...name].length > 60) errors.name = "이름은 60자 이내로 입력하세요";
  if (!command) errors.command = "실행 명령을 입력하세요";
  else if (/["'\p{Cc}]/u.test(command)) errors.command = "실행 명령에는 따옴표나 제어 문자를 쓸 수 없습니다";
  // A path may contain spaces, but a bare command name never does.
  else if (/\s/.test(command) && !/[\\/]/.test(command)) errors.command = "인자는 인자 칸에 따로 입력하세요";
  if (!args) errors.args = "닫히지 않은 따옴표가 있습니다";
  if (!args || Object.keys(errors).length) return { errors };
  return { spec: { id, name, command, args, ...(defaultModel && { defaultModel }) }, errors };
}

type AcpModelSettings = AcpSettings & Pick<AppSettings, "acpModel">;

/**
 * Settings as a chat on this ACP provider sees them. The saved model belongs to the saved provider,
 * so a chat on another one goes by the model it last used.
 */
export function withAcpProvider<T extends AcpModelSettings>(settings: T, id = defaultAcpProviderId(settings), lastModel = ""): T {
  return { ...settings, acpProviderId: id, acpModel: defaultAcpProviderId(settings) === id ? settings.acpModel : lastModel };
}
