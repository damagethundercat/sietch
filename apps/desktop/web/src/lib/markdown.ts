/**
 * A display formula that starts line `i`, and the line after it. Null without a closing mark, as while a reply
 * still streams, or when text follows on the same line.
 */
export function mathBlock(lines: string[], i: number): { expr: string; next: number } | null {
  const first = lines[i].trim();
  const close = first.startsWith("$$") ? "$$" : first.startsWith("\\[") ? "\\]" : null;
  if (!close) return null;
  const body: string[] = [];
  for (let j = i; j < lines.length; j++) {
    const line = j === i ? first.slice(2) : lines[j].trim();
    if (line.startsWith("```")) return null;
    const end = line.indexOf(close);
    if (end < 0) {
      body.push(line);
      continue;
    }
    if (line.slice(end + 2).trim()) return null;
    const expr = [...body, line.slice(0, end)].join("\n");
    return expr.trim() ? { expr, next: j + 1 } : null;
  }
  return null;
}

const INLINE = new RegExp([
  /`([^`\n]+)`/,
  /\\([*_~`\\$])/,
  /\$\$((?:\\[^]|[^$\\])+)\$\$/,
  /\\\[([^]+?)\\\]/,
  /\\\(([^]+?)\\\)/,
  /\$(?![\s$])((?:\\.|[^$\\\n])*?(?:\\.|[^$\\\s]))\$(?![\w$])/,
  /\[([^\]\n]+)\]\(((?:[^()\n]|\([^()\n]*\))+)\)/,
  /(\*{1,3}|_{1,2}|~~)/,
].map((r) => r.source).join("|"), "g");

export type InlineToken =
  | { kind: "text" | "code"; value: string }
  | { kind: "math"; expr: string; display: boolean }
  | { kind: "link"; label: string; href: string }
  | { kind: "strong" | "em" | "del"; children: InlineToken[] };

// Match delimiters only outside code, math, links and escaped punctuation.
// Keep unmatched markers literal while a response is still streaming.
export function tokenizeInline(line: string): InlineToken[] {
  const tokens: InlineToken[] = [];
  const stack: { marker: string; index: number }[] = [];
  const literal = (value: string) => {
    if (value) tokens.push({ kind: "text", value });
  };
  let end = 0;
  for (const m of line.matchAll(INLINE)) {
    const [raw, code, escaped, display, bracket, paren, math, label, href, marker] = m;
    const start = m.index!;
    const gap = line.slice(end, start);
    literal(gap);
    end = start + raw.length;
    if (gap.includes("\n") || raw.includes("\n")) stack.length = 0;
    if (code) tokens.push({ kind: "code", value: code });
    else if (escaped) literal(escaped);
    else if (href) tokens.push({ kind: "link", label, href });
    else if (!marker) tokens.push({ kind: "math", expr: display ?? bracket ?? paren ?? math, display: !!(display ?? bracket) });
    else {
      const before = line.slice(0, start);
      const after = line.slice(end);
      const underscore = marker.startsWith("_");
      const open = /^\S/.test(after) && !(underscore && /[\p{L}\p{N}_]$/u.test(before));
      const close = /\S$/.test(before) && !(underscore && /^[\p{L}\p{N}_]/u.test(after));
      let match = close ? stack.length - 1 : -1;
      while (match >= 0 && stack[match].marker !== marker) match--;
      if (match >= 0) {
        const { index } = stack[match];
        stack.length = match;
        const children = tokens.splice(index + 1);
        tokens.pop();
        if (marker === "***") tokens.push({ kind: "strong", children: [{ kind: "em", children }] });
        else tokens.push({ kind: marker === "~~" ? "del" : marker.length === 2 ? "strong" : "em", children });
      } else {
        if (open && stack.length < 16) stack.push({ marker, index: tokens.length });
        literal(marker);
      }
    }
  }
  literal(line.slice(end));
  return tokens;
}

const headings = ["h1", "h2", "h3", "h4", "h5", "h6"] as const;
export function parseHeading(line: string) {
  const match = /^(#{1,6}) (.*)/.exec(line);
  return match && { tag: headings[match[1].length - 1], text: match[2] };
}

export const rule = /^(?:(?:-\s*){3,}|(?:\*\s*){3,}|(?:_\s*){3,})$/;
export function startsItemBlock(line: string) {
  return !!parseHeading(line) || rule.test(line) || /^(>|```)/.test(line);
}
export function startsBlock(line: string) {
  return startsItemBlock(line) || listItem.test(line);
}
/** Indent, marker, number, content. Up to three digits, so a date such as `2026. 12. 26` stays text. */
const listItem = /^([ \t]*)([-*+]|(\d{1,3})\.) (.*)$/;
/** An item indented this much more than its list belongs to the item above it. */
const NEST = 2;
const TAB = 4;
const indentOf = (line: string) => [.../^[ \t]*/.exec(line)![0]].reduce((n, c) => n + (c === "\t" ? TAB : 1), 0);
function dedented(line: string, columns: number) {
  let i = 0;
  for (; columns > 0 && (line[i] === " " || line[i] === "\t"); i++) columns -= line[i] === "\t" ? TAB : 1;
  return line.slice(i);
}

interface ListBlock {
  ordered: boolean;
  start: number;
  /** Blank lines separate the items. */
  loose: boolean;
  /** The lines of each item, without its marker and indentation. */
  items: string[][];
  next: number;
}

/** The list that starts at line `i`. Nested blocks stay as lines of their item, to be parsed on their own. */
export function parseList(lines: string[], i: number): ListBlock | null {
  const first = lines[i].match(listItem);
  if (!first || rule.test(lines[i].trim())) return null;
  const base = indentOf(lines[i]);
  const ordered = first[3] !== undefined;
  const sibling = (line = "") => {
    const m = line.match(listItem);
    return m && !rule.test(line.trim()) && indentOf(line) < base + NEST && (m[3] !== undefined) === ordered ? m : null;
  };
  const items: string[][] = [];
  let loose = false;
  for (let m = sibling(lines[i]); m; m = sibling(lines[i])) {
    const body = [m[4]];
    let dedent = Infinity;
    let fenced = m[4].startsWith("```");
    // Whether unindented text may still continue this item's paragraph.
    let open = !fenced;
    for (i++; i < lines.length; i++) {
      const line = lines[i];
      const text = line.trim();
      const nested = indentOf(line) >= base + NEST;
      if (fenced) {
        body.push(line);
        if (text === "```") fenced = open = false;
      } else if (!text) {
        let j = i + 1;
        while (j < lines.length && !lines[j].trim()) j++;
        if (j < lines.length && indentOf(lines[j]) >= base + NEST) body.push("");
        else {
          if (sibling(lines[j])) {
            loose = true;
            i = j;
          }
          break;
        }
      } else if (nested) {
        dedent = Math.min(dedent, indentOf(line));
        body.push(line);
        fenced = text.startsWith("```");
        open = !fenced;
      } else if (open && !startsBlock(text) && !isTableStart(lines, i) && !mathBlock(lines, i)) body.push(text);
      else break;
    }
    items.push(body.map((l, n) => (n ? dedented(l, dedent) : l)));
  }
  return { ordered, start: Number(first[3] ?? 1), loose, items, next: i };
}
const tableRule = /^\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?$/;
type Align = "left" | "center" | "right" | undefined;

/**
 * Split a GFM pipe-table row on unescaped pipes. Pipes inside a code span (matched by its
 * opening backtick-run length) stay in the cell; `\|` is an escaped pipe, `\\|` is an escaped
 * backslash followed by a delimiter.
 */
export function splitRow(row: string): string[] {
  const line = row.trim().replace(/^\|/, "");
  const out: string[] = [];
  let cur = "";
  let fence = 0;
  let trailing = false;
  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    trailing = false;
    if (ch === "\\") {
      const next = line[i + 1];
      if (next === "|") cur += "|";
      else cur += next === undefined ? ch : ch + next;
      i++;
    } else if (ch === "`") {
      let run = 1;
      while (line[i + run] === "`") run++;
      if (!fence) fence = run;
      else if (run === fence) fence = 0;
      cur += line.slice(i, i + run);
      i += run - 1;
    } else if (ch === "|" && !fence) {
      out.push(cur.trim());
      cur = "";
      trailing = true;
    } else cur += ch;
  }
  // A closing delimiter pipe ends the row without opening an extra empty cell.
  if (!trailing || !out.length) out.push(cur.trim());
  return out;
}

export function isTableStart(lines: string[], i: number) {
  const head = lines[i]?.trim() ?? "";
  const rule = lines[i + 1]?.trim() ?? "";
  return head.includes("|") && rule.includes("-") && tableRule.test(rule) && splitRow(head).length === splitRow(rule).length;
}

export function alignOf(spec: string): Align {
  const l = spec.startsWith(":"), r = spec.endsWith(":");
  return l && r ? "center" : r ? "right" : l ? "left" : undefined;
}
