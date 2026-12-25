import type { SkillEntry } from "../types";

export interface SkillQuery {
  /** Index of the `/`. */
  start: number;
  text: string;
}

/** The `/...` token being typed right before the caret. Slashes inside URLs and paths never start one. */
export function skillQuery(text: string, caret: number): SkillQuery | null {
  const m = /(?:^|\s)\/([^\s/]*)$/.exec(text.slice(0, caret));
  return m && { start: caret - m[1].length - 1, text: m[1] };
}

/** Usable skills matching a query, the closest slugs first. A Space skill hides the global one it overrides. */
export function matchSkills(skills: SkillEntry[], query: string): SkillEntry[] {
  const q = query.toLowerCase();
  const own = new Set(skills.filter((s) => s.scope === "space" && s.hasSkillMd).map((s) => s.slug));
  const rank = ({ slug, name, description, tags }: SkillEntry) => {
    const id = slug.toLowerCase();
    if (id === q) return 0;
    if (id.startsWith(q)) return 1;
    if (id.includes(q) || name.toLowerCase().includes(q)) return 2;
    return [description ?? "", ...(tags ?? [])].some((s) => s.toLowerCase().includes(q)) ? 3 : -1;
  };
  return skills
    .filter((s) => s.hasSkillMd && s.enabled && !(s.scope === "global" && own.has(s.slug)))
    .map((skill) => ({ skill, rank: rank(skill) }))
    .filter((x) => x.rank >= 0)
    .sort((a, b) => a.rank - b.rank)
    .map((x) => x.skill);
}
