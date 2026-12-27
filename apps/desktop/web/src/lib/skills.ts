import { useSyncExternalStore } from "react";
import { onActiveHostChanged } from "../api";
import type { SkillEntry } from "../types";

let version = 0;
const listeners = new Set<() => void>();
/** Chat tiles popped out into their own window keep their own list of skills. */
const bus = typeof BroadcastChannel === "undefined" ? undefined : new BroadcastChannel("sietch.skills");
function changed() {
  version++;
  listeners.forEach((fn) => fn());
}
if (bus) bus.onmessage = changed;
// Another host has skills of its own.
onActiveHostChanged(changed);

/** Call after creating, editing, importing, deleting or toggling a skill, so every list of skills loads again. */
export function notifySkillsChanged() {
  changed();
  bus?.postMessage(null);
}
export function subscribeSkillsChanged(fn: () => void): () => void {
  listeners.add(fn);
  return () => { listeners.delete(fn); };
}
/** Goes up with every change. */
export const useSkillsVersion = () => useSyncExternalStore(subscribeSkillsChanged, () => version);

/** The backend's rule. Windows drops a trailing dot, so it is never allowed. */
export const validSkillSlug = (slug: string) => /^[a-zA-Z0-9._-]{1,64}$/.test(slug) && !/^\.|\.\.|\.$/.test(slug);

/** Quotes a value only when YAML would read it as something other than this text. */
function yamlText(value: string) {
  const text = value.trim().replace(/\s+/g, " ");
  return /^\p{L}[\p{L}\p{N} ,.()·/_-]*$/u.test(text) && !/^(true|false|null|yes|no|on|off|y|n)$/i.test(text) ? text : JSON.stringify(text);
}

export function skillTemplate(name: string, description: string) {
  const title = name.trim().replace(/\s+/g, " ");
  return `---
name: ${yamlText(title)}
description: ${yamlText(description)}
tags: []
---

# ${title}

## 사용 시점

- 이 스킬이 필요한 상황을 적습니다.

## 절차

1. 따라야 할 단계를 순서대로 적습니다.

## 주의 사항

- 지켜야 할 규칙이나 피해야 할 실수를 적습니다.
`;
}

/** SKILL.md without its YAML header. */
export const skillBody = (content: string) => content.replace(/^\uFEFF?---[ \t]*\r?\n(?:[\s\S]*?\n)?---[ \t]*(?:\r?\n|$)/, "");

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
