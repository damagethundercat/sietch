import { useState, type ReactNode } from "react";
import { artifactCaption, useArtifactSrc } from "../lib/artifact";
import type { CanvasArtifact, SpaceBoard } from "../types";

interface Context {
  board: SpaceBoard | null;
  onFocusArtifact: (id: string) => void;
}

export function AssetChip({ a, onFocusArtifact }: Pick<Context, "onFocusArtifact"> & { a: CanvasArtifact }) {
  const Media = a.mediaKind === "video" ? "video" : "img";
  const { src, onError } = useArtifactSrc(a);
  return <button className="asset-chip" onClick={() => onFocusArtifact(a.id)} title="캔버스에서 보기">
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
  if (/^https:\/\//i.test(href)) return <a href={href} target="_blank" rel="noreferrer">{label}</a>;
  if (!/^(file:\/\/|[a-z]:[\\/]|[\\/])/i.test(href)) return <>{label}</>;
  const path = normalize(href);
  const filename = path.split("/").at(-1);
  const a = board?.artifacts.find(a => normalize(a.filePath) === path)
    ?? board?.artifacts.find(a => a.filename === filename || (/^[a-z]:/i.test(path) && a.filename.toLowerCase() === filename));
  return a ? <AssetChip a={a} onFocusArtifact={onFocusArtifact} /> : <span className="asset-chip">{filename || "파일"}</span>;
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

const block = /^(#{1,3} |[-*] |\d+\. |> ?|---$|```)/;

export function MarkdownView({ text, ...ctx }: Context & { text: string }) {
  function inline(line: string, depth = 0): ReactNode[] {
    if (depth > 3) return [line];
    const nodes: ReactNode[] = [];
    let end = 0;
    for (const m of line.matchAll(/`([^`\n]+)`|\[([^\]\n]+)\]\(((?:[^()\n]|\([^()\n]*\))+)\)|\*\*([^*\n]+)\*\*|\*([^*\n]+)\*/g)) {
      const [token, code, label, href, bold, italic] = m;
      const k = m.index!;
      nodes.push(line.slice(end, k), code ? <code key={k}>{code}</code>
        : href ? <Link key={k} {...ctx} label={label} href={href} />
        : bold ? <strong key={k}>{inline(bold, depth + 1)}</strong> : <em key={k}>{inline(italic, depth + 1)}</em>);
      end = k + token.length;
    }
    return [...nodes, line.slice(end)];
  }

  const lines = text.replaceAll("\r", "").split("\n");
  const blocks: ReactNode[] = [];
  let i = 0;
  while (i < lines.length) {
    const key = i;
    const line = lines[i++].trim();
    if (!line) continue;
    const heading = line.match(/^(#{1,3}) (.*)/);
    if (line.startsWith("```")) {
      const start = i;
      while (i < lines.length && lines[i].trim() !== "```") i++;
      blocks.push(<Code key={key} lang={line.slice(3)} value={lines.slice(start, i++).join("\n")} />);
    } else if (heading) {
      const H = (["h1", "h2", "h3"] as const)[heading[1].length - 1];
      blocks.push(<H key={key}>{inline(heading[2])}</H>);
    } else if (line === "---") {
      blocks.push(<hr key={key} />);
    } else if (/^([-*]|\d+\.) /.test(line)) {
      const List = /^\d/.test(line) ? "ol" : "ul";
      const marker = List === "ol" ? /^\d+\. / : /^[-*] /;
      while (i < lines.length && marker.test(lines[i].trim())) i++;
      blocks.push(<List key={key}>{lines.slice(key, i).map((l, j) =>
        <li key={j}>{inline(l.trim().replace(marker, ""))}</li>)}</List>);
    } else {
      const Tag = line.startsWith(">") ? "blockquote" : "p";
      while (i < lines.length && lines[i].trim() && (Tag === "blockquote"
        ? lines[i].trim().startsWith(">") : !block.test(lines[i].trim()))) i++;
      blocks.push(<Tag key={key}>{inline(lines.slice(key, i).join("\n").replace(/^ *> ?/gm, ""))}</Tag>);
    }
  }
  return <div className="answer select-text">{blocks}</div>;
}
