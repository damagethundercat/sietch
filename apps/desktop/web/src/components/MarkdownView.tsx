import katex from "katex";
import "katex/dist/katex.min.css";
import { memo, useState, type ReactNode } from "react";
import { api, errorText } from "../api";
import { artifactCaption, useArtifactSrc } from "../lib/artifact";
import type { CanvasArtifact, SpaceBoard } from "../types";

interface Context {
  board?: SpaceBoard | null;
  onFocusArtifact?: (id: string) => void;
  compact?: boolean;
}

export function AssetChip({ a, onFocusArtifact, spaceDir }: { a: CanvasArtifact; onFocusArtifact?: (id: string) => void; spaceDir?: string }) {
  const Media = a.mediaKind === "video" ? "video" : "img";
  const { src, onError } = useArtifactSrc(a, false, spaceDir);
  return <button className="asset-chip" onClick={() => onFocusArtifact?.(a.id)} title="캔버스에서 보기">
    <Media className="size-4 shrink-0 rounded object-cover" src={src} onError={onError} />
    <span className="truncate">{artifactCaption(a)}</span>
  </button>;
}

function normalize(value: string) {
  try { value = decodeURIComponent(value); } catch { /* Literal percent in a filename */ }
  const path = value.replace(/^file:\/\//i, "").replaceAll("\\", "/").replace(/^\/+([a-z]:)/i, "$1");
  return /^[a-z]:/i.test(path) ? path.toLowerCase() : path;
}

function Link({ href, label, board, onFocusArtifact }: Context & { href: string; label: string }) {
  // The webview blocks new windows, so web links go through the host. `href` stays for hover and "copy link".
  if (/^https?:\/\//i.test(href)) return <a href={href} title={href} target="_blank" rel="noreferrer" onClick={(e) => {
    e.preventDefault();
    void api.openExternalUrl(href).catch((err) => console.warn("[sietch] could not open link:", errorText(err)));
  }}>{label}</a>;
  if (!/^(file:\/\/|[a-z]:[\\/]|[\\/])/i.test(href)) return <>{label}</>;
  const path = normalize(href);
  const filename = path.split("/").at(-1);
  const a = board?.artifacts.find(a => normalize(a.filePath) === path)
    ?? board?.artifacts.find(a => a.filename === filename || (/^[a-z]:/i.test(path) && a.filename.toLowerCase() === filename));
  return a ? <AssetChip a={a} onFocusArtifact={onFocusArtifact} spaceDir={board?.spaceDir} /> : <span className="asset-chip">{filename || "파일"}</span>;
}

function Code({ lang, value }: { lang: string; value: string }) {
  const [label, setLabel] = useState("복사");
  async function copy() {
    try { await navigator.clipboard.writeText(value); setLabel("복사됨"); }
    catch { setLabel("복사 실패"); }
    setTimeout(() => setLabel("복사"), 1500);
  }
  return <div className="shell-output">
    <div className="flex justify-between bg-base px-3 py-1 text-xs text-fg-muted">
      {lang || "코드"}<button onClick={copy}>{label}</button>
    </div>
    <pre className="scroll-thin overflow-auto p-3 text-xs">{value}</pre>
  </div>;
}

/** LaTeX. Whatever KaTeX cannot read stays on screen as it was written. */
const MathView = memo(function MathView({ expr, display = false }: { expr: string; display?: boolean }) {
  let html: string;
  try {
    html = katex.renderToString(expr.trim(), { displayMode: display, throwOnError: false, strict: false, output: "html", errorColor: "currentColor", maxSize: 40 });
  } catch {
    return <code>{expr}</code>;
  }
  return <span role="math" aria-label={expr.trim()} className={display ? "md-math block" : "md-math"} dangerouslySetInnerHTML={{ __html: html }} />;
});

/**
 * A display formula that starts line `i`, and the line after it. Null without a closing mark, as while a reply
 * still streams, or when text follows on the same line.
 */
function mathBlock(lines: string[], i: number): { expr: string; next: number } | null {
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

/**
 * Code, then math, links, bold and italic. Code comes first, so nothing inside it is read as math.
 * `$…$` hugs its content and no letter or digit follows it, which keeps `$10`, `$5 ~ $20` and `$HOME/$USER` as text.
 */
const INLINE = new RegExp([
  /`([^`\n]+)`/,
  /(\\\$)/,
  /\$\$((?:\\[^]|[^$\\])+)\$\$/,
  /\\\[([^]+?)\\\]/,
  /\\\(([^]+?)\\\)/,
  /\$(?![\s$])((?:\\.|[^$\\\n])*?(?:\\.|[^$\\\s]))\$(?![\w$])/,
  /\[([^\]\n]+)\]\(((?:[^()\n]|\([^()\n]*\))+)\)/,
  /\*\*([^*\n]+)\*\*/,
  /\*([^*\n]+)\*/,
].map((r) => r.source).join("|"), "g");

const block = /^(#{1,3} |[-*] |\d{1,3}\. |> ?|---$|```)/;
/** Indent, marker, number, content. Up to three digits, so a date such as `2026. 12. 26` stays text. */
const listItem = /^([ \t]*)([-*]|(\d{1,3})\.) (.*)$/;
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
function parseList(lines: string[], i: number): ListBlock | null {
  const first = lines[i].match(listItem);
  if (!first) return null;
  const base = indentOf(lines[i]);
  const ordered = first[3] !== undefined;
  const sibling = (line = "") => {
    const m = line.match(listItem);
    return m && indentOf(line) < base + NEST && (m[3] !== undefined) === ordered ? m : null;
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
      } else if (open && !block.test(text) && !isTableStart(lines, i) && !mathBlock(lines, i)) body.push(text);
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
function splitRow(row: string): string[] {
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

function isTableStart(lines: string[], i: number) {
  const head = lines[i]?.trim() ?? "";
  const rule = lines[i + 1]?.trim() ?? "";
  return head.includes("|") && rule.includes("-") && tableRule.test(rule) && splitRow(head).length === splitRow(rule).length;
}

function alignOf(spec: string): Align {
  const l = spec.startsWith(":"), r = spec.endsWith(":");
  return l && r ? "center" : r ? "right" : l ? "left" : undefined;
}

export function MarkdownView({ text, compact, ...ctx }: Context & { text: string }) {
  function inline(line: string, depth = 0): ReactNode[] {
    if (depth > 3) return [line];
    const nodes: ReactNode[] = [];
    let end = 0;
    for (const m of line.matchAll(INLINE)) {
      const [token, code, dollar, display, bracket, paren, math, label, href, bold, italic] = m;
      const k = m.index!;
      const formula = display ?? bracket;
      nodes.push(line.slice(end, k), code ? <code key={k}>{code}</code>
        : dollar ? "$"
        : formula ? <MathView key={k} expr={formula} display />
        : paren || math ? <MathView key={k} expr={paren ?? math} />
        : href ? <Link key={k} {...ctx} label={label} href={href} />
        : bold ? <strong key={k}>{inline(bold, depth + 1)}</strong> : <em key={k}>{inline(italic, depth + 1)}</em>);
      end = k + token.length;
    }
    return [...nodes, line.slice(end)];
  }

  /** An item's own text sits next to its marker. Whatever follows it is rendered as blocks. */
  function item(lines: string[]): ReactNode {
    if (/^(#{1,3} |> ?|```)/.test(lines[0]) || isTableStart(lines, 0) || mathBlock(lines, 0)) return render(lines);
    let i = 1;
    while (i < lines.length && lines[i].trim() && !block.test(lines[i].trim()) && !isTableStart(lines, i) && !mathBlock(lines, i)) i++;
    return <><span>{inline(lines.slice(0, i).map((l) => l.trim()).join("\n"))}</span>{render(lines.slice(i))}</>;
  }

  function render(lines: string[]): ReactNode[] {
    const blocks: ReactNode[] = [];
    let i = 0;
    while (i < lines.length) {
      const key = i;
      const line = lines[i++].trim();
      if (!line) continue;
      const heading = line.match(/^(#{1,3}) (.*)/);
      const math = mathBlock(lines, key);
      const list = parseList(lines, key);
      if (math) {
        i = math.next;
        blocks.push(<MathView key={key} expr={math.expr} display />);
        continue;
      }
      if (isTableStart(lines, key)) {
        const head = splitRow(line);
        const aligns = splitRow(lines[i++].trim()).map(alignOf);
        const body: string[][] = [];
        while (i < lines.length && lines[i].trim().includes("|") && !block.test(lines[i].trim())) body.push(splitRow(lines[i++]));
        const pad = (row: string[]) => head.map((_, c) => row[c] ?? "");
        blocks.push(<div key={key} className="md-table scroll-thin">
          <table>
            <thead><tr>{head.map((h, c) => <th key={c} style={{ textAlign: aligns[c] }}>{inline(h)}</th>)}</tr></thead>
            <tbody>{body.map((row, r) => <tr key={r}>{pad(row).map((v, c) =>
              <td key={c} style={{ textAlign: aligns[c] }}>{inline(v)}</td>)}</tr>)}</tbody>
          </table>
        </div>);
      } else if (line.startsWith("```")) {
        const start = i;
        while (i < lines.length && lines[i].trim() !== "```") i++;
        blocks.push(<Code key={key} lang={line.slice(3)} value={lines.slice(start, i++).join("\n")} />);
      } else if (heading) {
        const H = (["h1", "h2", "h3"] as const)[heading[1].length - 1];
        blocks.push(<H key={key}>{inline(heading[2])}</H>);
      } else if (line === "---") {
        blocks.push(<hr key={key} />);
      } else if (list) {
        i = list.next;
        const List = list.ordered ? "ol" : "ul";
        const digits = String(list.start + list.items.length - 1).length;
        blocks.push(<List key={key} data-loose={list.loose || undefined}
          start={list.ordered && list.start !== 1 ? list.start : undefined}
          // Room for the longest number, which hangs left of the text.
          style={list.ordered && digits > 1 ? { paddingLeft: `${digits * 0.6 + 0.9}em` } : undefined}>
          {list.items.map((lines, j) => <li key={j}>{item(lines)}</li>)}
        </List>);
      } else {
        const Tag = line.startsWith(">") ? "blockquote" : "p";
        while (i < lines.length && lines[i].trim() && !isTableStart(lines, i) && !mathBlock(lines, i) && (Tag === "blockquote"
          ? lines[i].trim().startsWith(">") : !block.test(lines[i].trim()))) i++;
        blocks.push(<Tag key={key}>{inline(lines.slice(key, i).join("\n").replace(/^ *> ?/gm, ""))}</Tag>);
      }
    }
    return blocks;
  }

  return <div className={`answer select-text ${compact ? "is-compact" : ""}`}>{render(text.replaceAll("\r", "").split("\n"))}</div>;
}
