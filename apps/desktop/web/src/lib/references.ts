import type { CanvasArtifact, CanvasNote, RunReference, SelectionSnapshot, SpaceBoard } from "../types";
import { artifactCaption } from "./artifact";

export interface CanvasReference {
  /** Artifact or note id. */
  id: string;
  /** Lowercase, with the `@`: `@image1`. */
  alias: string;
  kind: RunReference["kind"];
  label: string;
  selected: boolean;
  artifact?: CanvasArtifact;
  note?: CanvasNote;
}

/**
 * Alias -> item id for the references a draft already uses. Aliases follow the selection order,
 * so without this a changed selection would silently point `@image1` at another card.
 */
export type AliasPins = Record<string, string>;

/** Every canvas item with its alias: the selection first, in order, then the rest of the board. */
export function canvasReferences(board: SpaceBoard, selection: SelectionSnapshot, pins: AliasPins = {}): CanvasReference[] {
  const pinned = new Map(Object.entries(pins).map(([alias, id]) => [id, alias]));
  const counts = { image: 0, video: 0, mask: 0, audio: 0, note: 0 };
  const alias = (id: string, kind: RunReference["kind"]) => {
    const kept = pinned.get(id);
    if (kept) return kept;
    // A pin keeps its alias even after its item is deleted, so the text never means something else.
    let next: string;
    do next = `@${kind}${++counts[kind]}`;
    while (next in pins);
    return next;
  };
  const pick = <T extends { id: string }>(items: T[], ids: string[]) => {
    const byId = new Map(items.map((item) => [item.id, item]));
    const chosen = new Set(ids);
    return [ids.flatMap((id) => byId.get(id) ?? []), items.filter((item) => !chosen.has(item.id))] as const;
  };
  const [artifacts, otherArtifacts] = pick(board.artifacts, selection.artifactIds);
  const [notes, otherNotes] = pick(board.notes, selection.noteIds);
  const ofArtifact = (artifact: CanvasArtifact, selected: boolean): CanvasReference => ({
    id: artifact.id, alias: alias(artifact.id, artifact.mediaKind), kind: artifact.mediaKind, label: artifactCaption(artifact), selected, artifact,
  });
  const ofNote = (note: CanvasNote, selected: boolean): CanvasReference => ({
    id: note.id, alias: alias(note.id, "note"), kind: "note", label: note.text.trim() || "메모", selected, note,
  });
  return [
    ...artifacts.map((a) => ofArtifact(a, true)),
    ...notes.map((n) => ofNote(n, true)),
    ...otherArtifacts.map((a) => ofArtifact(a, false)),
    ...otherNotes.map((n) => ofNote(n, false)),
  ];
}

/** A Korean particle may follow directly (`@image1의`). A longer word or number is another token. */
const MENTION = /(^|[^\w@])(@(?:image|video|mask|audio|note)\d+)(?![a-z0-9_])/gi;

/** Aliases mentioned in a prompt, lowercase, in order and without repeats. */
export function mentionedAliases(text: string): string[] {
  return [...new Set(Array.from(text.matchAll(MENTION), (m) => m[2].toLowerCase()))];
}

/** A prompt cut at its mentions, in order. `alias` is lowercase and only set on a mention. */
export function splitMentions(text: string): { text: string; alias?: string }[] {
  const parts: { text: string; alias?: string }[] = [];
  let end = 0;
  for (const m of text.matchAll(MENTION)) {
    const start = m.index + m[1].length;
    if (start > end) parts.push({ text: text.slice(end, start) });
    parts.push({ text: m[2], alias: m[2].toLowerCase() });
    end = start + m[2].length;
  }
  if (end < text.length) parts.push({ text: text.slice(end) });
  return parts;
}

/** The prompt without any mention of one alias. */
export function removeMention(text: string, alias: string): string {
  return text.replace(MENTION, (all, before: string, found: string) => (found.toLowerCase() === alias ? `${before}\0` : all)).replace(/\0 ?/g, "");
}

/** References that will be sent: the mentioned ones in reading order, then those attached without a mention. */
export function activeReferences(refs: CanvasReference[], text: string, attached: string[]): CanvasReference[] {
  const byAlias = new Map(refs.map((r) => [r.alias, r]));
  const byId = new Map(refs.map((r) => [r.id, r]));
  return [...new Set([...mentionedAliases(text).map((a) => byAlias.get(a)), ...attached.map((id) => byId.get(id))])].filter((r) => r !== undefined);
}

export interface AliasQuery {
  /** Index of the `@`. */
  start: number;
  text: string;
}

/** The `@…` token being typed right before the caret. */
export function aliasQuery(text: string, caret: number): AliasQuery | null {
  const m = /(?:^|[^\w@])@([\p{L}\p{N}_-]*)$/u.exec(text.slice(0, caret));
  return m && { start: caret - m[1].length - 1, text: m[1].toLowerCase() };
}

/** Matches the alias from its start, or any part of the label. A finished alias needs no more suggestions. */
export function matchReferences(refs: CanvasReference[], query: string): CanvasReference[] {
  const found = refs.filter((r) => r.alias.startsWith(`@${query}`) || r.label.toLowerCase().includes(query));
  return found.length === 1 && found[0].alias === `@${query}` ? [] : found;
}

export const toRunReference = ({ id, alias, kind }: CanvasReference): RunReference =>
  kind === "note" ? { alias, kind, noteId: id, explicit: true } : { alias, kind, artifactId: id, explicit: true };
