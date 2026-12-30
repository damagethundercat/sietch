import katex from "katex";
import "katex/dist/katex.min.css";
import { memo, useState, type ReactNode } from "react";
import { api, errorText } from "../api";
import { artifactCaption } from "../lib/artifact";
import type { CanvasArtifact, SpaceBoard } from "../types";
import {
  alignOf, isTableStart, mathBlock, parseHeading, parseList, rule, splitRow,
  startsBlock, startsItemBlock, tokenizeInline, type InlineToken,
} from "../lib/markdown";
import { MediaThumb } from "./MediaThumb";

interface Context {
  board?: SpaceBoard | null;
  onFocusArtifact?: (id: string) => void;
  compact?: boolean;
}

export function AssetChip({ a, onFocusArtifact, spaceDir }: { a: CanvasArtifact; onFocusArtifact?: (id: string) => void; spaceDir?: string }) {
  return <button className="asset-chip" onClick={() => onFocusArtifact?.(a.id)} title="캔버스에서 보기">
    <MediaThumb a={a} spaceDir={spaceDir} className="size-4 shrink-0 rounded" iconSize={11} />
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

export function MarkdownView({ text, compact, ...ctx }: Context & { text: string }) {
  function renderToken(token: InlineToken, key: number): ReactNode {
    switch (token.kind) {
      case "text": return token.value;
      case "code": return <code key={key}>{token.value}</code>;
      case "math": return <MathView key={key} expr={token.expr} display={token.display} />;
      case "link": return <Link key={key} {...ctx} label={token.label} href={token.href} />;
      default: {
        const Tag = token.kind;
        return <Tag key={key}>{token.children.map(renderToken)}</Tag>;
      }
    }
  }

  function inline(line: string) {
    return tokenizeInline(line).map(renderToken);
  }

  /** An item's own text sits next to its marker. Whatever follows it is rendered as blocks. */
  function item(lines: string[]): ReactNode {
    if (startsItemBlock(lines[0]) || isTableStart(lines, 0) || mathBlock(lines, 0)) return render(lines);
    let i = 1;
    while (i < lines.length && lines[i].trim() && !startsBlock(lines[i].trim()) && !isTableStart(lines, i) && !mathBlock(lines, i)) i++;
    return <><span>{inline(lines.slice(0, i).map((l) => l.trim()).join("\n"))}</span>{render(lines.slice(i))}</>;
  }

  function render(lines: string[]): ReactNode[] {
    const blocks: ReactNode[] = [];
    let i = 0;
    while (i < lines.length) {
      const key = i;
      const line = lines[i++].trim();
      if (!line) continue;
      const heading = parseHeading(line);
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
        while (i < lines.length && lines[i].trim().includes("|") && !startsBlock(lines[i].trim())) body.push(splitRow(lines[i++]));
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
        const H = heading.tag;
        blocks.push(<H key={key}>{inline(heading.text)}</H>);
      } else if (rule.test(line)) {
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
          ? lines[i].trim().startsWith(">") : !startsBlock(lines[i].trim()))) i++;
        blocks.push(<Tag key={key}>{inline(lines.slice(key, i).join("\n").replace(/^ *> ?/gm, ""))}</Tag>);
      }
    }
    return blocks;
  }

  return <div className={`answer select-text ${compact ? "is-compact" : ""}`}>{render(text.replaceAll("\r", "").split("\n"))}</div>;
}
