import type { AppSettings, DelegationMode, HarnessConfig } from "../types";

export const DEFAULT_HARNESS: HarnessConfig = {
  isolateCli: true, includeBridgeGuide: true, includePlugins: true, includeSkills: true, includeSwarm: false,
  delegation: "off", corePromptOverride: "", autoAiTitle: false,
};

/** The saved mode. Settings from before it existed keep Swarm only if it was on and had profiles to use. */
export function delegationMode({ harness, agentProfiles }: Pick<AppSettings, "harness" | "agentProfiles">): DelegationMode {
  if (harness?.delegation) return harness.delegation;
  return harness?.includeSwarm === false || !agentProfiles.length ? "off" : "available";
}
