#!/usr/bin/env node
// Compares agent harness overhead: stock CLI and Sietch (each with and without isolation) vs Paseo.
// Every (provider, env) cell runs the same three prompts in a fresh copy of one fixture.
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import readline from 'node:readline';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';
import zlib from 'node:zlib';

const WIN = process.platform === 'win32';
const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const TURN_TIMEOUT_MS = 180_000;
const CLI_TIMEOUT_MS = 60_000;
const THINKING = 'medium';
const DELEGATION = 'available';
const ENVS = ['stock', 'stock-isolated', 'sietch-isolated', 'sietch-unisolated', 'paseo'];
export const PROVIDERS = {
  codex: { title: 'Codex', model: 'gpt-6.3-astra', mode: 'auto', paseoMode: 'auto-review' },
  claude: { title: 'Claude', model: 'claude-opus-5-6', mode: 'auto', paseoMode: 'auto' },
  antigravity: { title: 'Antigravity', model: 'gemini-4-neon', mode: 'auto', paseoMode: 'full-access' },
};
export const PROMPTS = [
  'List the files in scratch/ and report the exact line count of scratch/notes.txt in one short sentence.',
  "Write and run a tiny Python script in scratch/calc.py that sums the 'value' column in scratch/metrics.csv and prints the total and row count. Reply with only the two numbers.",
  'Update scratch/calc.py to also print the average rounded to 2 decimal places, run it, and reply with only the average.',
];
const HELP = `Benchmark agent harness overhead: stock CLI vs Sietch vs Paseo.

Usage: node scripts/bench-harness.mjs [options]

  --providers <list>  Comma-separated: ${Object.keys(PROVIDERS).join(',')} (default: all)
  --envs <list>       Comma-separated: ${ENVS.join(',')} (default: all)
  --out <dir>         Output directory (default: a new directory under the OS temp dir)
  --bench-bin <path>  harness_bench executable (default: target/{release,debug}/examples)
  --dry-run           Create fixtures, print the matrix and commands, probe CLI versions; no LLM calls
  --help              Show this help

Requires Node 22.2 or later. Without --dry-run this makes live, billable provider calls (3 turns per cell).
stock-isolated is the stock CLI with the isolation Sietch applies, so sietch-isolated minus
stock-isolated is Sietch's own overhead.
Writes <out>/results.json, <out>/report.md and <out>/raw/. Fixtures always live under the
OS temp dir so CLIs do not discover this repository's AGENTS.md or git state.`;

// ---------------------------------------------------------------- fixture

const LINES = Array.from({ length: 20 }, (_, i) => `Line ${String(i + 1).padStart(2, '0')}`);
// 10..97. The offsets keep the average from ending in 0, which Python's round() would drop.
const VALUES = Array.from({ length: 30 }, (_, i) => 10 + 3 * i + (i > 0 && i < 29 ? ((i * 7) % 5) - 2 : 0));
const SUM = VALUES.reduce((a, b) => a + b, 0);
export const EXPECTED = { lines: String(LINES.length), sum: String(SUM), rows: String(VALUES.length), average: (SUM / VALUES.length).toFixed(2) };
if (EXPECTED.average.endsWith('0')) throw new Error('Fixture average must not end in 0');

function png(size) {
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type), data]);
    const out = Buffer.alloc(body.length + 8);
    out.writeUInt32BE(data.length, 0);
    body.copy(out, 4);
    out.writeUInt32BE(zlib.crc32(body), body.length + 4);
    return out;
  };
  const header = Buffer.alloc(13);
  header.writeUInt32BE(size, 0);
  header.writeUInt32BE(size, 4);
  header.set([8, 2], 8); // 8-bit RGB
  const row = Buffer.concat([Buffer.from([0]), Buffer.alloc(size * 3, 0x80)]);
  const pixels = zlib.deflateSync(Buffer.concat(Array(size).fill(row)));
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk('IHDR', header), chunk('IDAT', pixels), chunk('IEND', Buffer.alloc(0)),
  ]);
}

export function createFixture(work, provider, env) {
  const dir = path.join(work, `${provider}-${env}`);
  const space = path.join(dir, 'space');
  const [assets, scratch] = ['assets', 'scratch'].map((n) => path.join(space, n));
  for (const d of [assets, scratch, path.join(space, 'runs')]) fs.mkdirSync(d, { recursive: true });
  const createdAt = '2026-01-01T00:00:00Z';
  const image = path.join(assets, 'sample.png');
  fs.writeFileSync(image, png(8));
  fs.writeFileSync(path.join(scratch, 'notes.txt'), LINES.join('\n') + '\n');
  fs.writeFileSync(
    path.join(scratch, 'metrics.csv'),
    ['item,value', ...VALUES.map((v, i) => `item_${String(i + 1).padStart(2, '0')},${v}`)].join('\n') + '\n',
  );
  fs.writeFileSync(path.join(space, 'board.json'), JSON.stringify({
    sections: [], localOnly: false, id: 'bench-space', title: 'Harness benchmark',
    spaceDir: space, scratchDir: scratch, assetsDir: assets, seq: 2,
    artifacts: [{
      id: 'bench-sample', filename: 'sample.png', filePath: image, mimeType: 'image/png', mediaKind: 'image',
      width: 8, height: 8, x: 0, y: 0, w: 330, h: 330, parentIds: [], label: 'Sample', createdAt,
    }],
    notes: [{ id: 'bench-note', text: 'Benchmark fixture', x: 360, y: 0, w: 200, h: 100, createdAt }],
  }, null, 2));
  const prompts = path.join(dir, 'prompts.json');
  fs.writeFileSync(prompts, JSON.stringify(PROMPTS));
  // `send` reads prompts from files, which avoids quoting them on a command line.
  PROMPTS.forEach((p, i) => fs.writeFileSync(path.join(dir, `prompt-${i + 1}.txt`), p));
  return { dir, space, prompts, temp: path.join(work, `tmp-${provider}-${env}`) };
}

export function checkAnswer(turn, answer) {
  const text = String(answer ?? '').replace(/(\d),(?=\d{3}\b)/g, '$1');
  const has = (n) => new RegExp(`(?<![\\d.])${n.replace('.', '\\.')}${n.includes('.') ? '' : '(?:\\.0+)?'}(?!\\.?\\d)`).test(text);
  return [[EXPECTED.lines], [EXPECTED.sum, EXPECTED.rows], [EXPECTED.average]][turn - 1].every(has);
}

// ---------------------------------------------------------------- processes

const active = new Set();
let aborted = false;
let sampler = null;
const checkAborted = () => { if (aborted) throw new Error('Interrupted'); };

/** Drops the caller's agent session, which would otherwise redirect nested CLIs and Paseo. */
export function cleanEnv(extra = {}, prepend = null) {
  const keep = new Set(['CLAUDE_CONFIG_DIR', 'CLAUDE_CODE_OAUTH_TOKEN', 'CLAUDE_CODE_GIT_BASH_PATH']);
  const env = {};
  for (const [k, v] of Object.entries(process.env)) {
    const key = k.toUpperCase();
    if ((/^CLAUDE/.test(key) && !keep.has(key)) || /^(PASEO_(AGENT|WORKSPACE)|SIETCH_)/.test(key)) continue;
    env[k] = v;
  }
  if (prepend) {
    const key = Object.keys(env).find((k) => k.toUpperCase() === 'PATH') ?? 'PATH';
    env[key] = [prepend, env[key]].filter(Boolean).join(path.delimiter);
  }
  return { ...env, ...extra };
}

function killTree(child) {
  if (!child.pid || child.exitCode !== null || child.signalCode !== null) return;
  try {
    if (WIN) execFileSync('taskkill', ['/PID', String(child.pid), '/T', '/F'], { stdio: 'ignore', windowsHide: true });
    else process.kill(-child.pid, 'SIGKILL');
  } catch { child.kill('SIGKILL'); }
}

function start(cmd, { cwd, env, sample = false } = {}) {
  const child = spawn(cmd.file, cmd.args, {
    cwd, env: { ...(env ?? cleanEnv()), ...cmd.env }, windowsHide: true, detached: !WIN, stdio: ['pipe', 'pipe', 'pipe'],
  });
  active.add(child);
  child.stdin.on('error', () => {}); // A child that exits early reports its own failure.
  const untrack = sample ? sampler?.track(child.pid) : null;
  child.once('close', () => { active.delete(child); untrack?.(); });
  return child;
}

export function run(cmd, { input = '', timeoutMs = CLI_TIMEOUT_MS, ...options } = {}) {
  return new Promise((resolve, reject) => {
    const began = Date.now();
    const child = start(cmd, options);
    const out = [], err = [];
    let timedOut = false;
    const timer = setTimeout(() => { timedOut = true; killTree(child); }, timeoutMs);
    child.stdout.on('data', (d) => out.push(d));
    child.stderr.on('data', (d) => err.push(d));
    child.once('error', (e) => { clearTimeout(timer); active.delete(child); reject(e); });
    child.once('close', (code) => {
      clearTimeout(timer);
      resolve({
        code, timedOut, began, wallMs: Date.now() - began,
        stdout: Buffer.concat(out).toString('utf8').replace(/^\uFEFF/, ''),
        stderr: Buffer.concat(err).toString('utf8').replace(/^\uFEFF/, ''),
      });
    });
    child.stdin.end(input);
  });
}

function failure(r) {
  if (r.timedOut) return `Timed out after ${Math.round(r.wallMs / 1000)}s`;
  return r.code === 0 ? null : `Exit ${r.code}: ${(r.stderr || r.stdout).trim().slice(-600)}`;
}

/** Polls the process table from one long-lived helper and tracks peak RSS of process trees. */
export class RssSampler {
  constructor() {
    this.roots = new Map();
    const loop = WIN
      ? ['powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', `$ErrorActionPreference='Stop'
while($true){
$rows=foreach($p in Get-CimInstance Win32_Process -Property ProcessId,ParentProcessId,WorkingSetSize,CreationDate){$t=0;if($p.CreationDate){$t=[int64]($p.CreationDate.ToUniversalTime().Ticks/10000)};"$($p.ProcessId),$($p.ParentProcessId),$($p.WorkingSetSize),$t"}
[Console]::Out.WriteLine($rows -join ';');[Console]::Out.Flush();Start-Sleep -Milliseconds 1000}`]]
      : ['/bin/sh', ['-c', "while ps -axo pid=,ppid=,rss= | awk '{printf \"%s,%s,%.0f,0;\",$1,$2,$3*1024} END {print \"\"}'; do sleep 1; done"]];
    this.child = spawn(loop[0], loop[1], { windowsHide: true, stdio: ['ignore', 'pipe', 'ignore'] });
    this.child.on('error', () => {});
    readline.createInterface({ input: this.child.stdout }).on('line', (line) => this.sample(line));
  }
  sample(line) {
    if (!this.roots.size) return;
    const procs = new Map(), children = new Map();
    for (const row of line.split(';')) {
      const [pid, ppid, rss, created] = row.split(',').map(Number);
      if (!pid) continue;
      procs.set(pid, { rss, created });
      if (!children.has(ppid)) children.set(ppid, []);
      children.get(ppid).push(pid);
    }
    for (const [root, peak] of this.roots) {
      if (!procs.has(root)) continue;
      const seen = new Set(), queue = [root];
      let total = 0;
      for (let pid; (pid = queue.pop()) !== undefined;) {
        if (seen.has(pid)) continue;
        seen.add(pid);
        total += procs.get(pid).rss;
        // A child older than its parent only shares a reused parent PID.
        for (const c of children.get(pid) ?? []) if (procs.get(c).created >= procs.get(pid).created) queue.push(c);
      }
      peak.bytes = Math.max(peak.bytes, total);
    }
  }
  begin() { this.current = { bytes: 0 }; }
  peakMb() { return this.current?.bytes ? Math.round(this.current.bytes / 1048576) : null; }
  track(pid) {
    if (!pid) return null;
    this.roots.set(pid, this.current ??= { bytes: 0 });
    return () => this.roots.delete(pid);
  }
  stop() { this.child.kill(); }
}

// ---------------------------------------------------------------- executables

function which(name) {
  for (const dir of (process.env.PATH ?? process.env.Path ?? '').split(path.delimiter).filter(Boolean)) {
    for (const ext of WIN ? ['.exe', '.cmd'] : ['']) {
      const file = path.join(dir.replace(/^"|"$/g, ''), name + ext);
      if (fs.existsSync(file) && fs.statSync(file).isFile()) return file;
    }
  }
  return null;
}

/**
 * Resolves a CLI to a directly spawnable program. Node cannot spawn .cmd files without a shell,
 * and cmd.exe would mangle quotes such as model_reasoning_effort="medium".
 */
function resolveCli(name) {
  const file = which(name);
  if (!file) return { error: `${name} not found on PATH` };
  if (!/\.cmd$/i.test(file)) return { file, args: [] };
  if (name === 'codex') {
    const js = path.join(path.dirname(file), 'node_modules/@openai/codex/bin/codex.js');
    if (fs.existsSync(js)) return { file: process.execPath, args: [js] };
  }
  if (name === 'paseo') {
    // Mirrors resources/bin/paseo.cmd. The PATH entry may be a shim that names the bundled one.
    const bundled = /BUNDLED_CLI=([^"\r\n]+)/.exec(fs.readFileSync(file, 'utf8'))?.[1] ?? file;
    const resources = path.resolve(path.dirname(bundled), '..');
    const app = path.resolve(resources, '..', 'Paseo.exe');
    if (fs.existsSync(app)) {
      return {
        file: app,
        args: [
          '--disable-warning=DEP0040', path.join(resources, 'app.asar.unpacked/dist/daemon/node-entrypoint-runner.js'),
          'node-script', path.join(resources, 'app.asar/node_modules/@getpaseo/cli/dist/index.js'),
        ],
        env: { ELECTRON_RUN_AS_NODE: '1', PASEO_NODE_ENV: 'production', PASEO_CLI: bundled },
      };
    }
  }
  return { error: `Unsupported ${name} shim: ${file}` };
}

function resolveBench(override) {
  const exe = `harness_bench${WIN ? '.exe' : ''}`;
  const candidates = override
    ? [path.resolve(override)]
    : ['release', 'debug'].map((p) => path.join(REPO, 'target', p, 'examples', exe));
  const file = candidates.find((f) => fs.existsSync(f));
  if (!file) {
    return {
      error: `harness_bench not found (${candidates.join(', ')}). Build: cargo build --release -p sietch-bridge && cargo build --release -p sietch-core --example harness_bench`,
    };
  }
  const binDir = path.dirname(path.dirname(file));
  const bridge = fs.existsSync(path.join(binDir, `sietch-bridge${WIN ? '.exe' : ''}`));
  return { file, args: [], binDir, warning: bridge ? null : `sietch-bridge not found in ${binDir}` };
}

const withArgs = (cli, args) => {
  if (cli.error) throw new Error(cli.error);
  return { ...cli, args: [...cli.args, ...args] };
};

/** Mirrors isolated_codex_config in crates/sietch-core/src/accounts.rs. Keep the two in sync. */
export function isolatedCodexConfig(profile = os.homedir()) {
  let config = 'project_doc_max_bytes = 0\n[memories]\nuse_memories = false\n[features]\napps = false\nplugins = false\n[sandbox_workspace_write]\nnetwork_access = true\n';
  if (WIN) config += '[windows]\nsandbox = "unelevated"\n';
  const root = path.join(profile, '.agents', 'skills');
  const dirs = fs.existsSync(root) ? [root] : [];
  const seen = new Set();
  for (let dir; (dir = dirs.pop());) {
    const real = fs.realpathSync.native(dir);
    if (seen.has(real)) continue;
    seen.add(real);
    if (seen.size > 4096) throw new Error('Too many external skill directories');
    const skill = path.join(dir, 'SKILL.md');
    if (fs.statSync(skill, { throwIfNoEntry: false })?.isFile()) {
      config += `[[skills.config]]\npath = ${JSON.stringify(skill)}\nenabled = false\n`;
      continue;
    }
    for (const name of fs.readdirSync(dir)) {
      const child = path.join(dir, name);
      if (fs.statSync(child, { throwIfNoEntry: false })?.isDirectory()) dirs.push(child);
    }
  }
  return config;
}
const isolatedCodexHome = (fx) => path.join(fx.temp, 'codex-home');
function createIsolatedCodexHome(fx) {
  const home = isolatedCodexHome(fx);
  fs.mkdirSync(home, { recursive: true });
  const auth = path.join(codexHome(), 'auth.json');
  if (fs.existsSync(auth)) fs.copyFileSync(auth, path.join(home, 'auth.json'));
  fs.writeFileSync(path.join(home, 'config.toml'), isolatedCodexConfig());
  return home;
}
/** Mirrors ProviderAccount::apply_agent, including the credentials it scrubs. */
const isolatedCodexEnv = (home) => ({
  CODEX_HOME: home, HOME: home, USERPROFILE: home,
  ...Object.fromEntries(['OPENAI_API_KEY', 'GOOGLE_API_KEY', 'GEMINI_API_KEY', 'ANTHROPIC_API_KEY', 'ANTHROPIC_AUTH_TOKEN', 'CLAUDE_CODE_OAUTH_TOKEN'].map((k) => [k, undefined])),
});
/** Mirrors isolate_args in crates/sietch-core/src/claude.rs. */
const CLAUDE_ISOLATION = [
  '--settings', '{"fastMode":false,"disableAllHooks":true,"claudeMdExcludes":["**/*"]}', '--strict-mcp-config',
  '--mcp-config', '{"mcpServers":{}}', '--setting-sources', '', '--disable-slash-commands',
];

// Builders are shared by --dry-run and the runners so that the printed plan is what runs.
export const commands = {
  codex: (cli, space, thread) => withArgs(cli, [
    'exec', ...(thread ? ['resume', thread] : []), '--json', '--skip-git-repo-check',
    // `resume` has neither -s nor -C; it takes the sandbox from config and the directory from cwd.
    ...(thread ? ['-c', 'sandbox_mode="workspace-write"'] : ['-s', 'workspace-write', '-C', space]),
    '-m', PROVIDERS.codex.model, '-c', `model_reasoning_effort="${THINKING}"`,
  ]),
  claude: (cli, session, isolate) => withArgs(cli, [
    '-p', '--output-format', 'stream-json', '--verbose', '--model', PROVIDERS.claude.model,
    '--effort', THINKING, '--permission-mode', PROVIDERS.claude.mode, ...(session ? ['--resume', session] : []),
    ...(isolate ? CLAUDE_ISOLATION : []),
  ]),
  agy: (cli) => withArgs(cli, ['acp', '--stdio']),
  harness: (cli, provider, isolate, fx) => withArgs(cli, [
    '--provider', provider, '--model', PROVIDERS[provider].model, '--thinking', THINKING,
    '--mode', PROVIDERS[provider].mode, '--space', fx.space, '--isolate', String(isolate),
    '--delegation', DELEGATION, '--prompts-file', fx.prompts,
  ]),
  paseoRun: (cli, provider, fx, label) => withArgs(cli, [
    'run', '--provider', `${provider}/${PROVIDERS[provider].model}`, '--thinking', THINKING,
    '--mode', PROVIDERS[provider].paseoMode, '--cwd', fx.space, '--title', `bench-${provider}-paseo`,
    '--label', label, '--wait-timeout', '3m', '--json', PROMPTS[0],
  ]),
  paseoSend: (cli, id, fx, turn) => withArgs(cli, ['send', id, '--prompt-file', path.join(fx.dir, `prompt-${turn}.txt`), '--json']),
  paseo: (cli, ...args) => withArgs(cli, args),
};

// ---------------------------------------------------------------- usage

const num = (v) => (typeof v === 'number' && Number.isFinite(v) ? v : null);
/** `input` includes cached tokens for every provider. */
function usage(input, cached, output, basis) {
  return { inputTokens: num(input), cachedInputTokens: num(cached), outputTokens: num(output), usageBasis: basis };
}
const claudeUsage = (u, basis) => usage(
  (u.input_tokens ?? 0) + (u.cache_creation_input_tokens ?? 0) + (u.cache_read_input_tokens ?? 0),
  u.cache_read_input_tokens ?? 0, u.output_tokens ?? 0, basis,
);
/** Antigravity reports inputTokens without cached tokens: total = input + cached + output. */
const agyUsage = (input, cached, output, basis) => usage(num(input) === null ? null : input + (cached ?? 0), cached ?? 0, output, basis);
const hitPct = (t) => (t.inputTokens === null || t.cachedInputTokens === null ? null
  : t.inputTokens > 0 ? (t.cachedInputTokens / t.inputTokens) * 100 : 0);

export function jsonLines(text) {
  return text.split('\n').flatMap((line) => {
    if (!line.trim().startsWith('{')) return [];
    try { return [JSON.parse(line)]; } catch { return []; }
  });
}
const readable = (f, fallback = null) => { try { return fs.readFileSync(f, 'utf8'); } catch { return fallback; } };
const list = (d) => { try { return fs.readdirSync(d, { withFileTypes: true }); } catch { return []; } };

/** Model calls from a Codex rollout: cumulative `total` and per-call `last` usage. */
export function codexCalls(text) {
  return jsonLines(text).flatMap((e) => {
    const info = e.type === 'event_msg' && e.payload?.type === 'token_count' ? e.payload.info : null;
    return info?.total_token_usage && info.last_token_usage
      ? [{ at: Date.parse(e.timestamp), total: info.total_token_usage, last: info.last_token_usage }] : [];
  });
}
/** Codex files are named by thread and dated by start day. Without a thread, match by cwd. */
function codexRollout({ thread, cwd, since, homes }) {
  for (const home of homes) {
    for (const offset of [0, 1, -1]) {
      const d = new Date(since + offset * 86_400_000);
      const day = [d.getFullYear(), d.getMonth() + 1, d.getDate()].map((n) => String(n).padStart(2, '0'));
      const dir = path.join(home, 'sessions', ...day);
      for (const { name } of list(dir).sort((a, b) => a.name.localeCompare(b.name))) {
        if (!name.endsWith('.jsonl') || (thread && !name.includes(thread))) continue;
        const file = path.join(dir, name);
        if (!thread && fs.statSync(file).mtimeMs < since) continue;
        const text = readable(file, '');
        if (thread) return text;
        const meta = jsonLines(text.slice(0, text.indexOf('\n') + 1))[0]?.payload;
        if (meta?.cwd && path.resolve(meta.cwd).toLowerCase() === cwd.toLowerCase() && text.includes(PROMPTS[0])) return text;
      }
    }
  }
  return null;
}
const codexHome = () => process.env.CODEX_HOME || path.join(os.homedir(), '.codex');

/** Model calls from Claude events. One call repeats its usage on every content block. */
export function claudeCalls(events) {
  const calls = new Map();
  for (const e of events) {
    if (e.type !== 'assistant' || e.isSidechain || e.parent_tool_use_id || !e.message?.usage) continue;
    const id = e.message.id ?? e.uuid;
    const u = claudeUsage(e.message.usage);
    const call = calls.get(id) ?? { at: Date.parse(e.timestamp), ...u };
    call.outputTokens = Math.max(call.outputTokens, u.outputTokens);
    calls.set(id, call);
  }
  return [...calls.values()];
}
function claudeTranscript(space) {
  const root = path.join(process.env.CLAUDE_CONFIG_DIR || path.join(os.homedir(), '.claude'), 'projects');
  const dir = path.join(root, space.replace(/[^a-zA-Z0-9]/g, '-'));
  for (const { name } of list(dir)) {
    const text = name.endsWith('.jsonl') ? readable(path.join(dir, name), '') : '';
    if (text.includes(PROMPTS[0])) return text;
  }
  return null;
}

/** Per-turn usage and context from a provider's own session log, split by turn start times. */
export function nativeTurns(provider, text, starts) {
  if (!text) return [];
  const calls = provider === 'codex' ? codexCalls(text) : claudeCalls(jsonLines(text));
  let previous = { input_tokens: 0, cached_input_tokens: 0, output_tokens: 0 };
  return starts.map((from, i) => {
    const mine = calls.filter((c) => c.at >= from && c.at < (starts[i + 1] ?? Infinity));
    if (!mine.length) return null;
    const first = mine[0], last = mine.at(-1);
    if (provider === 'claude') {
      const sum = (k) => mine.reduce((n, c) => n + c[k], 0);
      return {
        ...usage(sum('inputTokens'), sum('cachedInputTokens'), sum('outputTokens'), 'claude-transcript'),
        firstCallContextTokens: first.inputTokens, contextTokens: last.inputTokens + last.outputTokens,
      };
    }
    const delta = (k) => last.total[k] - previous[k];
    const result = {
      ...usage(delta('input_tokens'), delta('cached_input_tokens'), delta('output_tokens'), 'codex-rollout'),
      firstCallContextTokens: first.last.input_tokens, contextTokens: last.last.input_tokens + last.last.output_tokens,
    };
    previous = last.total;
    return result;
  });
}
/** Session logs are flushed asynchronously, so wait briefly for the current turn to appear. */
async function nativeTurn(provider, read, starts) {
  for (let i = 0; ; i++) {
    const found = nativeTurns(provider, read(), starts).at(-1);
    if (found || i === 10 || aborted) return found ?? null;
    await sleep(300);
  }
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// ---------------------------------------------------------------- runners
// Each runner pushes finished turns to cell.turns, so a failure keeps the earlier ones.

function saveRaw(ctx, name, text) {
  fs.writeFileSync(path.join(ctx.raw, `${ctx.cell.provider}-${ctx.cell.env}-${name}`), text);
}

function addTurn(cell, turn) {
  const t = {
    turn: cell.turns.length + 1, status: turn.error ? 'error' : 'done', inputTokens: null, cachedInputTokens: null, outputTokens: null,
    firstCallContextTokens: null, contextTokens: null, commands: null, failedCommands: null, answer: '', error: null, ...turn,
  };
  t.cacheHitPct = hitPct(t);
  t.correct = !t.error && checkAnswer(t.turn, t.answer);
  if (t.cachedInputTokens > t.inputTokens) cell.warnings.push(`Turn ${t.turn}: cached input exceeds total input`);
  cell.turns.push(t);
  if (t.error) throw new Error(`Turn ${t.turn}: ${t.error}`);
}

async function stockCodexIsolated(ctx) {
  const { cell, fx } = ctx;
  try {
    await stockCodex(ctx, createIsolatedCodexHome(fx));
  } finally {
    try { fs.rmSync(fx.temp, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 }); }
    catch (e) { cell.warnings.push(`Could not delete ${fx.temp}, which holds a copy of the Codex credentials: ${e.message}`); }
  }
}

async function stockCodex(ctx, isolatedHome = null) {
  const { cell, fx } = ctx;
  const env = cleanEnv(isolatedHome ? isolatedCodexEnv(isolatedHome) : {});
  let thread = null, previous = null;
  const starts = [];
  for (let i = 0; i < PROMPTS.length; i++) {
    checkAborted();
    starts.push(Date.now());
    const r = await run(commands.codex(ctx.cli.codex, fx.space, thread), {
      cwd: fx.space, input: PROMPTS[i], timeoutMs: TURN_TIMEOUT_MS, sample: true, env,
    });
    saveRaw(ctx, `turn${i + 1}.jsonl`, r.stdout);
    const events = jsonLines(r.stdout);
    thread ??= events.find((e) => e.type === 'thread.started')?.thread_id ?? null;
    cell.threadId = thread;
    const items = events.filter((e) => e.type === 'item.completed').map((e) => e.item);
    const execs = items.filter((x) => x.type === 'command_execution');
    const total = events.findLast((e) => e.type === 'turn.completed')?.usage;
    const failed = events.findLast((e) => e.type === 'turn.failed' || e.type === 'error');
    let counts = thread && await nativeTurn('codex', () => codexRollout({ thread, since: starts[0], homes: [isolatedHome ?? codexHome()] }), starts);
    if (!counts && total) {
      // turn.completed is cumulative for a resumed thread.
      const delta = (k) => total[k] - (previous?.[k] ?? 0);
      counts = usage(delta('input_tokens'), delta('cached_input_tokens'), delta('output_tokens'), 'turn.completed-delta');
    }
    previous = total ?? previous;
    const error = failure(r) ?? (total ? null : failed?.error?.message ?? failed?.message ?? 'No turn.completed event');
    addTurn(cell, {
      ...counts, wallMs: r.wallMs, rawUsage: total ?? null, commands: execs.length,
      failedCommands: execs.filter((x) => x.status === 'failed' || (x.exit_code ?? 0) !== 0).length,
      answer: items.findLast((x) => x.type === 'agent_message')?.text ?? '',
      error: error ?? (thread ? null : 'No thread id'),
    });
  }
}

// Planning tools, which Sietch does not count either, and Paseo's synthetic log entries.
const NON_COMMANDS = new Set(['TodoWrite', 'TaskCreate', 'TaskUpdate', 'agent_message', 'task_notification']);

async function stockClaude(ctx, isolate = false) {
  const { cell, fx } = ctx;
  let session = null;
  for (let i = 0; i < PROMPTS.length; i++) {
    checkAborted();
    const r = await run(commands.claude(ctx.cli.claude, session, isolate), {
      cwd: fx.space, input: PROMPTS[i], timeoutMs: TURN_TIMEOUT_MS, sample: true,
    });
    saveRaw(ctx, `turn${i + 1}.jsonl`, r.stdout);
    const events = jsonLines(r.stdout);
    const result = events.findLast((e) => e.type === 'result');
    session = result?.session_id ?? session;
    cell.threadId = session;
    const calls = claudeCalls(events);
    const blocks = (type) => events.filter((e) => e.type === type && !e.parent_tool_use_id)
      .flatMap((e) => (Array.isArray(e.message?.content) ? e.message.content : []));
    const tools = new Set(blocks('assistant').filter((b) => b.type === 'tool_use' && !NON_COMMANDS.has(b.name)).map((b) => b.id));
    const last = calls.at(-1);
    addTurn(cell, {
      ...(result?.usage && claudeUsage(result.usage, 'result-event')), wallMs: r.wallMs, rawUsage: result?.usage ?? null,
      firstCallContextTokens: calls[0]?.inputTokens ?? null,
      contextTokens: last ? last.inputTokens + last.outputTokens : null, commands: tools.size,
      failedCommands: blocks('user').filter((b) => b.type === 'tool_result' && b.is_error && tools.has(b.tool_use_id)).length,
      answer: result?.result ?? '',
      error: failure(r) ?? (!result ? 'No result event' : result.is_error ? String(result.result ?? result.subtype) : null),
    });
  }
}

/** Minimal ACP client. Mirrors crates/sietch-core/src/agy.rs without the Sietch system prompt. */
export class Acp {
  constructor(cmd, cwd) {
    this.child = start(cmd, { cwd, sample: true });
    this.pending = new Map();
    this.seq = 0;
    this.stderr = '';
    this.log = [];
    this.onUpdate = () => {};
    this.child.stderr.on('data', (d) => { this.stderr = (this.stderr + d).slice(-4096); });
    const fail = (message) => {
      this.closed = message;
      for (const p of this.pending.values()) p.reject(new Error(message));
      this.pending.clear();
    };
    this.child.once('error', (e) => { active.delete(this.child); fail(e.message); });
    this.child.once('close', (code) => fail(`Antigravity ACP closed (exit ${code}): ${this.stderr.trim().slice(-600)}`));
    readline.createInterface({ input: this.child.stdout }).on('line', (line) => this.receive(line));
  }
  receive(line) {
    let msg;
    try { msg = JSON.parse(line); } catch { return; }
    this.log.push(line);
    if (!msg.method) {
      const p = this.pending.get(msg.id);
      this.pending.delete(msg.id);
      if (msg.error) p?.reject(new Error(`Antigravity: ${msg.error.message ?? JSON.stringify(msg.error)}`));
      else p?.resolve(msg.result ?? {});
    } else if (msg.method === 'session/update') {
      this.onUpdate(msg.params?.update ?? {});
    } else if (msg.id !== undefined && msg.id !== null) {
      if (msg.method === 'session/request_permission') {
        const options = msg.params?.options ?? [];
        const allow = options.find((o) => o.kind === 'allow_once') ?? options.find((o) => !o.kind && o.optionId === 'allow');
        this.write({ id: msg.id, result: { outcome: allow ? { outcome: 'selected', optionId: allow.optionId } : { outcome: 'cancelled' } } });
      } else this.write({ id: msg.id, error: { code: -32601, message: 'Method not found' } });
    }
  }
  write(msg) { this.child.stdin.write(JSON.stringify({ jsonrpc: '2.0', ...msg }) + '\n'); }
  call(method, params, timeoutMs = CLI_TIMEOUT_MS) {
    if (this.closed) return Promise.reject(new Error(this.closed));
    const id = ++this.seq;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => { this.pending.delete(id); reject(new Error(`${method} timed out after ${timeoutMs / 1000}s`)); }, timeoutMs);
      const settle = (done) => (v) => { clearTimeout(timer); done(v); };
      this.pending.set(id, { resolve: settle(resolve), reject: settle(reject) });
      this.write({ id, method, params });
    });
  }
  async close() {
    if (this.child.exitCode !== null || this.closed) return;
    const closed = new Promise((r) => this.child.once('close', r));
    this.child.stdin.end();
    await Promise.race([closed, sleep(2000)]);
    killTree(this.child);
  }
}

async function stockAgy(ctx) {
  const { cell, fx } = ctx;
  const { model, mode } = PROVIDERS.antigravity;
  let began = Date.now();
  const acp = new Acp(commands.agy(ctx.cli.antigravity), fx.space);
  try {
    await acp.call('initialize', { protocolVersion: 1, clientInfo: { name: 'harness-bench', version: '1.0.0' }, clientCapabilities: {} });
    const { sessionId } = await acp.call('session/new', { cwd: fx.space, mcpServers: [] });
    if (!sessionId) throw new Error('Missing ACP sessionId');
    cell.threadId = sessionId;
    for (const [configId, value] of [['mode', mode], ['model', model], ['thought_level', THINKING]]) {
      const reply = await acp.call('session/set_config_option', { sessionId, configId, value });
      const current = reply.configOptions?.find((o) => o.id === configId)?.currentValue;
      if (current !== undefined && current !== value) throw new Error(`Antigravity kept ${configId}=${current}, expected ${value}`);
    }
    for (const prompt of PROMPTS) {
      checkAborted();
      const tools = new Map();
      let text = '', first = null, seen = {}, reply = {}, error = null;
      acp.onUpdate = (u) => {
        if (u.sessionUpdate === 'agent_message_chunk') text += u.content?.text ?? '';
        else if (u.sessionUpdate === 'tool_call' || u.sessionUpdate === 'tool_call_update') {
          if (u.sessionUpdate === 'tool_call') text = ''; // Keep only the message after the last tool.
          if (!/update_(steps|plan)/i.test(`${u.title} ${u.name}`)) tools.set(u.toolCallId, u.status ?? tools.get(u.toolCallId));
        } else if (u.sessionUpdate === 'usage_update') {
          const used = num(u.usage?.contextTokens) ?? num(u.contextTokens) ?? num(u.used);
          first ??= used || null;
          seen = { ...seen, ...u, ...u.usage, ...(used && { contextTokens: used }) };
        }
      };
      // Turn 1 includes process start and session setup, as it does for the other environments.
      if (cell.turns.length) began = Date.now();
      try {
        reply = await acp.call('session/prompt', { sessionId, prompt: [{ type: 'text', text: prompt }] }, TURN_TIMEOUT_MS);
        if (reply.stopReason && reply.stopReason !== 'end_turn') error = `Stopped: ${reply.stopReason}`;
      } catch (e) { error = e.message; }
      const u = { ...seen, ...reply.usage };
      addTurn(cell, {
        ...agyUsage(u.inputTokens, u.cachedReadTokens ?? u.cachedInputTokens, u.outputTokens, 'acp (input + cached)'),
        wallMs: Date.now() - began, rawUsage: reply.usage ?? seen, firstCallContextTokens: first,
        contextTokens: num(u.contextTokens), commands: tools.size,
        failedCommands: [...tools.values()].filter((s) => s === 'failed').length, answer: text, error,
      });
    }
  } finally {
    await acp.close();
    saveRaw(ctx, 'acp.jsonl', acp.log.join('\n') + '\n');
  }
}

async function sietch(ctx, isolate) {
  const { cell, fx } = ctx;
  const { provider } = cell;
  const cmd = commands.harness(ctx.bench, provider, isolate, fx);
  if (ctx.bench.warning) cell.warnings.push(ctx.bench.warning);
  // harness_bench copies settings, secrets and an isolated CODEX_HOME into its temp dir and deletes
  // it on exit. A private temp dir lets us read the rollout meanwhile and clean up after a kill.
  fs.mkdirSync(fx.temp, { recursive: true });
  const began = Date.now();
  let rollout = null;
  const readRollout = () => {
    const homes = isolate
      ? list(fx.temp).flatMap((d) => {
        const root = path.join(fx.temp, d.name, 'runtime', 'codex-isolated');
        return list(root).map((a) => path.join(root, a.name));
      })
      : [codexHome()];
    const text = codexRollout({ cwd: fx.space, since: began, homes });
    if (text && codexCalls(text).length) rollout = text;
  };
  // Only the first model call is needed; turn totals come from harness_bench.
  const poll = provider === 'codex' && isolate ? setInterval(() => { try { rollout ?? readRollout(); } catch { /* being written */ } }, 1000) : null;
  try {
    const r = await run(cmd, {
      cwd: fx.dir, timeoutMs: PROMPTS.length * TURN_TIMEOUT_MS + CLI_TIMEOUT_MS, sample: true,
      env: cleanEnv({ TEMP: fx.temp, TMP: fx.temp, TMPDIR: fx.temp }, ctx.bench.binDir),
    });
    clearInterval(poll);
    saveRaw(ctx, 'harness.json', r.stdout);
    let data;
    try { data = JSON.parse(r.stdout); } catch { data = jsonLines(r.stdout).at(-1); }
    if (!data?.turns) throw new Error(failure(r) ?? 'harness_bench printed no result');
    cell.threadId = data.threadId;
    cell.harnessPreview = data.harnessPreview;
    if (provider === 'codex' && !isolate) readRollout();
    const native = provider === 'claude' ? claudeTranscript(fx.space) : rollout;
    const first = provider === 'antigravity' ? null : nativeTurns(provider, native, [began])[0]?.firstCallContextTokens ?? null;
    for (const [i, t] of data.turns.entries()) {
      // harness_bench prints 0 when the provider reported no usage.
      const known = t.inputTokens > 0;
      if (!known) cell.warnings.push(`Turn ${t.turn}: Sietch reported no token usage`);
      const counts = !known ? null : provider === 'antigravity'
        ? agyUsage(t.inputTokens, t.cachedInputTokens, t.outputTokens, 'sietch (input + cached)')
        : usage(t.inputTokens, t.cachedInputTokens, t.outputTokens, 'sietch');
      addTurn(cell, {
        ...counts, runId: t.runId, wallMs: t.wallMs, rawUsage: t, firstCallContextTokens: i === 0 ? first : null,
        contextTokens: t.contextTokens || null, commands: t.commands, failedCommands: t.failedCommands, answer: t.answer,
        error: t.error || (t.status === 'done' ? null : `Run status: ${t.status}`),
      });
    }
    if (data.turns.length < PROMPTS.length) throw new Error(`Only ${data.turns.length} of ${PROMPTS.length} turns ran`);
    if (failure(r)) throw new Error(failure(r));
  } finally {
    clearInterval(poll);
    try { fs.rmSync(fx.temp, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 }); } catch (e) {
      cell.warnings.push(`Temp cleanup failed: ${e.message}`);
    }
  }
}

/** Tool calls and final answer of the latest turn in `paseo logs --json`. `from` counts items of earlier turns. */
export function paseoTurn(items, provider, from = 0) {
  // Logs do not always contain the user message.
  const mine = items.slice(Math.max(from, items.findLastIndex((x) => x.type === 'user_message') + 1));
  const tools = mine.filter((x) => x.type === 'tool_call' && !NON_COMMANDS.has(x.name)
    && (provider !== 'codex' || x.detail?.type === 'shell'));
  const failed = tools.filter((x) => x.status === 'failed' || x.error || (x.detail?.exitCode ?? 0) !== 0);
  const lastTool = mine.findLastIndex((x) => x.type === 'tool_call');
  return {
    commands: tools.length, failedCommands: failed.length,
    answer: mine.slice(lastTool + 1).filter((x) => x.type === 'assistant_message').map((x) => x.text).join(''),
  };
}

async function paseo(ctx) {
  const { cell, fx } = ctx;
  const { provider } = cell;
  const cli = ctx.cli.paseo;
  const label = `sietch-bench=${path.basename(ctx.work)}-${provider}`;
  const call = async (...args) => {
    const r = await run(commands.paseo(cli, ...args), { cwd: fx.dir });
    if (failure(r)) throw new Error(`paseo ${args[0]}: ${failure(r)}`);
    return JSON.parse(r.stdout);
  };
  const starts = [];
  let id = null, workspace = null, logged = 0;
  try {
    for (let i = 0; i < PROMPTS.length; i++) {
      checkAborted();
      starts.push(Date.now());
      const cmd = i === 0 ? commands.paseoRun(cli, provider, fx, label) : commands.paseoSend(cli, id, fx, i + 1);
      // `run` and `send` both wait for the turn. `send` has a fixed 10 minute limit of its own.
      const r = await run(cmd, { cwd: fx.dir, timeoutMs: TURN_TIMEOUT_MS + (i === 0 ? 30_000 : 0) });
      saveRaw(ctx, `turn${i + 1}.txt`, `${r.stdout}\n${r.stderr}`);
      workspace ??= /Created workspace (\S+)/.exec(r.stderr)?.[1] ?? null;
      let reply = null;
      try { reply = JSON.parse(r.stdout); } catch { /* reported below */ }
      id ??= reply?.agentId ?? null;
      cell.threadId = id;
      if (!id) throw new Error(failure(r) ?? 'paseo run returned no agent id');
      const info = await call('inspect', id, '--json');
      if (path.resolve(info.Cwd).toLowerCase() !== fx.space.toLowerCase()) throw new Error(`Paseo used ${info.Cwd} instead of the fixture`);
      const { items = [] } = await call('logs', id, '--json');
      saveRaw(ctx, `turn${i + 1}-logs.json`, JSON.stringify(items, null, 2));
      const last = info.LastUsage ?? {};
      let counts;
      if (provider === 'antigravity') {
        counts = agyUsage(last.InputTokens, last.CachedTokens, last.OutputTokens, 'paseo LastUsage (input + cached)');
      } else {
        // LastUsage omits cache writes for Claude and covers only the last model call for Codex.
        counts = await nativeTurn(provider, () => (provider === 'claude' ? claudeTranscript(fx.space)
          : codexRollout({ cwd: fx.space, since: starts[0], homes: [codexHome()] })), starts);
        if (!counts) cell.warnings.push(`Turn ${i + 1}: no ${provider} session log; LastUsage is not a turn total, so tokens are n/a`);
      }
      addTurn(cell, {
        ...counts, wallMs: r.wallMs, rawUsage: info.LastUsage ?? null, ...paseoTurn(items, provider, logged),
        error: failure(r) ?? (reply?.status === 'completed' ? null : `Paseo status: ${reply?.status} ${reply?.message ?? ''}`.trim()),
      });
      logged = items.length;
    }
  } finally {
    // Look up by label as well: a timed out `run` leaves an agent whose id was never printed.
    const ids = new Set(id ? [id] : []);
    try {
      for (const a of await call('ls', '-a', '-g', '--label', label, '--json')) ids.add(a.id);
    } catch (e) { cell.warnings.push(`Cleanup lookup failed: ${e.message}`); }
    for (const agent of ids) {
      try {
        const { deletedCount } = await call('delete', agent, '--json');
        if (deletedCount !== 1) throw new Error('not deleted');
      } catch (e) { cell.warnings.push(`Leftover Paseo agent ${agent}: ${e.message}`); }
    }
    // The workspace was created by `run` for this fixture only.
    if (workspace) {
      try { await call('workspace', 'archive', workspace, '--json'); }
      catch (e) { cell.warnings.push(`Leftover Paseo workspace ${workspace}: ${e.message}`); }
    }
  }
}

export const runners = {
  stock: (ctx) => ({ codex: stockCodex, claude: stockClaude, antigravity: stockAgy })[ctx.cell.provider](ctx),
  'stock-isolated': (ctx) => ({
    codex: stockCodexIsolated,
    claude: (c) => stockClaude(c, true),
    antigravity: stockAgy, // Sietch isolates it only with mcpServers: [], which stock already passes.
  })[ctx.cell.provider](ctx),
  'sietch-isolated': (ctx) => sietch(ctx, true),
  'sietch-unisolated': (ctx) => sietch(ctx, false),
  paseo,
};

// ---------------------------------------------------------------- report

export function finish(cell) {
  const sum = (k) => (cell.turns.length && cell.turns.every((t) => num(t[k]) !== null) ? cell.turns.reduce((n, t) => n + t[k], 0) : null);
  cell.totals = Object.fromEntries(
    ['wallMs', 'inputTokens', 'cachedInputTokens', 'outputTokens', 'commands', 'failedCommands'].map((k) => [k, sum(k)]),
  );
  cell.totals.cacheHitPct = hitPct(cell.totals);
  cell.correctTurns = cell.turns.filter((t) => t.correct).length;
  cell.status = cell.error ? 'error' : 'done';
  return cell;
}

const int = (n) => (num(n) === null ? 'n/a' : Math.round(n).toLocaleString('en-US'));
const pct = (n) => (num(n) === null ? 'n/a' : `${n.toFixed(1)}%`);
const oneLine = (s) => String(s).replace(/\s+/g, ' ').replace(/\|/g, '\\|').slice(0, 400);
const table = (head, rows) => [head, head.map(() => '---'), ...rows].map((r) => `| ${r.join(' | ')} |`).join('\n');

function context(cell) {
  const t = cell.turns[0];
  if (t?.firstCallContextTokens) return `${int(t.firstCallContextTokens)} (first call)`;
  if (t?.contextTokens) return `${int(t.contextTokens)} (turn end)`;
  return t?.inputTokens ? `${int(t.inputTokens)} (turn total)` : 'n/a';
}
function delta(a, b) {
  if (num(a) === null || num(b) === null) return 'n/a';
  const d = a - b;
  const relative = b ? ` (${d >= 0 ? '+' : ''}${((d / b) * 100).toFixed(1)}%)` : '';
  return `${d >= 0 ? '+' : ''}${Math.abs(d) < 100 && !Number.isInteger(d) ? d.toFixed(1) : int(d)}${relative}`;
}
/** Compares contexts only when both sides were measured at the same point. */
function contextDelta(a, b) {
  for (const [key, name] of [['firstCallContextTokens', 'first call'], ['contextTokens', 'turn end']]) {
    const [x, y] = [a.turns[0]?.[key], b.turns[0]?.[key]];
    if (x && y) return `${delta(x, y)}, ${name}`;
  }
  return 'n/a';
}

export function report(results) {
  const { cells, meta } = results;
  const out = [
    '# Harness benchmark', '',
    `Started ${meta.startedAt} on ${meta.platform}. Thinking \`${THINKING}\` everywhere. Sietch delegation \`${DELEGATION}\`. One run per cell.`, '',
    `Expected answers: ${EXPECTED.lines}; ${EXPECTED.sum} and ${EXPECTED.rows}; ${EXPECTED.average}.`,
  ];
  for (const [provider, p] of Object.entries(PROVIDERS)) {
    const mine = cells.filter((c) => c.provider === provider);
    if (!mine.length) continue;
    out.push('', `## ${p.title} (\`${p.model}\`)`, '', table(
      ['Env', 'Turn-1 Context', 'Turn-1 Total In', 'Turn-2 Cache %', 'Turn-3 Cache %', '3-Turn Total In / Cached / Out', 'Wall (s)', 'Cmds (Fail)', 'Peak RSS (MB)', 'Score'],
      mine.map((c) => [
        c.error ? `${c.env} ⚠` : c.env, context(c), int(c.turns[0]?.inputTokens), pct(c.turns[1]?.cacheHitPct), pct(c.turns[2]?.cacheHitPct),
        `${int(c.totals.inputTokens)} / ${int(c.totals.cachedInputTokens)} / ${int(c.totals.outputTokens)}`,
        c.totals.wallMs === null ? 'n/a' : (c.totals.wallMs / 1000).toFixed(1),
        c.totals.commands === null ? 'n/a' : `${c.totals.commands} (${c.totals.failedCommands ?? 'n/a'})`,
        c.env === 'paseo' ? 'n/a (daemon)' : int(c.peakRssMb), `${c.correctTurns}/${PROMPTS.length}`,
      ]),
    ));
    const base = mine.find((c) => c.env === 'sietch-isolated');
    const labels = { 'stock-isolated': '**stock-isolated** (pure Sietch overhead)' };
    const others = mine.filter((c) => c !== base).sort((a, b) => (b.env === 'stock-isolated') - (a.env === 'stock-isolated'));
    if (base && others.length) {
      out.push('', '`sietch-isolated` minus each environment (negative means Sietch isolated used less):', '', table(
        ['Compared with', 'Turn-1 Context', '3-Turn In', '3-Turn Uncached In', '3-Turn Out', 'Wall (s)', 'Peak RSS (MB)'],
        others.map((c) => {
          if (base.error || c.error) return [labels[c.env] ?? c.env, ...Array(6).fill('n/a (incomplete)')];
          const uncached = (x) => (x.totals.inputTokens === null ? null : x.totals.inputTokens - x.totals.cachedInputTokens);
          return [
            labels[c.env] ?? c.env, contextDelta(base, c), delta(base.totals.inputTokens, c.totals.inputTokens), delta(uncached(base), uncached(c)),
            delta(base.totals.outputTokens, c.totals.outputTokens), delta(base.totals.wallMs / 1000, c.totals.wallMs / 1000),
            delta(base.peakRssMb, c.peakRssMb),
          ];
        }),
      ));
    }
    const notes = mine.flatMap((c) => [...(c.error ? [`**${c.env} failed:** ${oneLine(c.error)}`] : []), ...c.warnings.map((w) => `${c.env}: ${oneLine(w)}`)]);
    if (provider === 'antigravity' && mine.some((c) => c.env === 'stock-isolated')) {
      notes.push('stock-isolated runs exactly like stock. Sietch isolates Antigravity only with `mcpServers: []`, which stock already passes, so personal CLI settings still apply in every environment. `agy acp` has an `--include-default-customizations` flag, but Sietch does not use it, so neither does this benchmark.');
    }
    if (notes.length) out.push('', ...notes.map((n) => `- ${n}`));
  }
  out.push('', '## Reading the numbers', '',
    '- Input always includes cached tokens. Anthropic and Antigravity report them separately, so they are added back.',
    '- `stock-isolated` is the stock CLI with the isolation Sietch applies (a private Codex home, Claude isolation flags). `sietch-isolated` minus `stock-isolated` is what Sietch itself adds. The other comparisons also include personal instructions, skills and MCP servers.',
    '- **Turn-1 Context** is the input of the first model call where a session log or stream exposes it, otherwise the occupancy after turn 1 (`turn end`) or, failing that, all input of turn 1 (`turn total`). Do not compare different kinds. For Antigravity, `first call` is the first ACP usage update.',
    '- Codex and Claude tokens under Paseo come from the provider session logs, because Paseo `LastUsage` is not a turn total for them. Antigravity uses `LastUsage`.',
    '- Totals of a failed environment (⚠) cover only the turns that ran.',
    '- Wall time includes a CLI process start on every turn for Paseo and for stock Codex and Claude, but only on turn 1 for stock Antigravity. Sietch measures turns inside `harness_bench`, excluding its own startup.',
    '- Peak RSS is sampled about once a second over the process tree. It counts shared pages more than once and misses shorter peaks. Sietch figures include `harness_bench`.',
    '- Permission modes differ where the harnesses do: stock Codex uses the workspace-write sandbox, Paseo Codex `auto-review`, and Paseo Antigravity `full-access`.',
    '- Prompt caches are shared per account, so earlier cells or recent runs can warm turn 1.',
    ...(meta.sietchFastMode.codex || meta.sietchFastMode.claude
      ? [`- Sietch settings enable fast mode for ${Object.keys(meta.sietchFastMode).filter((k) => meta.sietchFastMode[k]).join(' and ')}, which stock and Paseo may not use. Wall times are not comparable there.`] : []), '');
  return out.join('\n');
}

// ---------------------------------------------------------------- main

function select(value, allowed, flag) {
  const names = [...new Set(value.split(',').map((s) => s.trim()).filter(Boolean))];
  const bad = names.filter((n) => !allowed.includes(n));
  if (!names.length || bad.length) throw new Error(`Invalid ${flag}: ${bad.join(', ') || '(empty)'}. Allowed: ${allowed.join(', ')}`);
  return allowed.filter((n) => names.includes(n));
}
const show = (cmd) => [cmd.file, ...cmd.args].map((a) => (/^[\w@%+=:,./\\-]+$/.test(a) ? a : `'${a.replaceAll("'", "''")}'`)).join(' ');

/** The commands a cell will run, with placeholders for ids known only at run time. */
function plan({ cell, fx, cli, bench }) {
  const { provider, env } = cell;
  if (env === 'paseo') {
    return [
      commands.paseoRun(cli.paseo, provider, fx, 'sietch-bench=<run>'), commands.paseo(cli.paseo, 'inspect', '<id>', '--json'),
      commands.paseo(cli.paseo, 'logs', '<id>', '--json'), commands.paseoSend(cli.paseo, '<id>', fx, 2),
      commands.paseoSend(cli.paseo, '<id>', fx, 3), commands.paseo(cli.paseo, 'delete', '<id>', '--json'),
      commands.paseo(cli.paseo, 'workspace', 'archive', '<workspace-id>', '--json'),
    ].map(show);
  }
  if (env.startsWith('sietch')) return [show(commands.harness(bench, provider, env === 'sietch-isolated', fx))];
  const isolate = env === 'stock-isolated';
  if (provider === 'codex') {
    const lines = [null, '<thread-id>'].map((thread) => `${show(commands.codex(cli.codex, fx.space, thread))}  < prompt`);
    if (!isolate) return lines;
    const skills = isolatedCodexConfig().split('[[skills.config]]').length - 1;
    return [`CODEX_HOME, HOME, USERPROFILE = ${isolatedCodexHome(fx)} (auth.json copy, config.toml disabling ${skills} external skills)`, ...lines];
  }
  if (provider === 'claude') return [null, '<session-id>'].map((id) => commands.claude(cli.claude, id, isolate)).map((c) => `${show(c)}  < prompt`);
  return [
    show(commands.agy(cli.antigravity)),
    `  ACP: initialize, session/new {mcpServers: []}, session/set_config_option {mode=${PROVIDERS.antigravity.mode}, model=${PROVIDERS.antigravity.model}, thought_level=${THINKING}}, session/prompt x${PROMPTS.length}`,
  ];
}

async function main() {
  const { values: opts } = parseArgs({
    options: {
      providers: { type: 'string', default: Object.keys(PROVIDERS).join(',') }, envs: { type: 'string', default: ENVS.join(',') },
      out: { type: 'string' }, 'bench-bin': { type: 'string' }, 'dry-run': { type: 'boolean' }, help: { type: 'boolean', short: 'h' },
    },
  });
  if (opts.help) return console.log(HELP);
  const providers = select(opts.providers, Object.keys(PROVIDERS), '--providers');
  const envs = select(opts.envs, ENVS, '--envs');
  const stamp = new Date().toISOString().replace(/[:.]/g, '-');
  // The native real path avoids 8.3 names, which would not match the cwd in session logs.
  const work = fs.realpathSync.native(fs.mkdtempSync(path.join(os.tmpdir(), `sietch-bench-${stamp}-`)));
  const out = path.resolve(opts.out ?? path.join(work, 'results'));
  if (fs.existsSync(path.join(out, 'results.json'))) throw new Error(`${out} already has results.json; choose another --out`);

  const cli = {};
  if (envs.some((e) => e.startsWith('stock'))) for (const p of providers) cli[p] = resolveCli(p === 'antigravity' ? 'agy' : p);
  if (envs.includes('paseo')) cli.paseo = resolveCli('paseo');
  const bench = envs.some((e) => e.startsWith('sietch')) ? resolveBench(opts['bench-bin']) : null;
  const versions = Object.fromEntries(await Promise.all(Object.entries(cli).map(async ([name, c]) => {
    if (c.error) return [name, `unavailable: ${c.error}`];
    try {
      const r = await run(withArgs(c, ['--version']), { timeoutMs: 20_000 });
      return [name, failure(r) ? `unavailable: ${failure(r)}` : r.stdout.trim().split('\n')[0]];
    } catch (e) { return [name, `unavailable: ${e.message}`]; }
  })));
  if (bench) versions.harness_bench = bench.error ? `unavailable: ${bench.error}` : [bench.file, bench.warning].filter(Boolean).join(' - ');

  const matrix = providers.flatMap((provider) => envs.map((env) => ({
    cell: { provider, env, model: PROVIDERS[provider].model, thinking: THINKING, mode: env === 'paseo' ? PROVIDERS[provider].paseoMode : PROVIDERS[provider].mode, threadId: null, turns: [], warnings: [], error: null },
    fx: createFixture(work, provider, env), cli, bench, work, raw: path.join(out, 'raw'),
  })));
  console.log(`Fixtures: ${work}\nOutput:   ${out}\nExpected: ${JSON.stringify(EXPECTED)}\n\nCLIs:`);
  for (const [name, version] of Object.entries(versions)) console.log(`  ${name}: ${version}`);

  if (opts['dry-run']) {
    console.log(`\nPrompts:\n${PROMPTS.map((p, i) => `  ${i + 1}. ${p}`).join('\n')}\n\nMatrix (${matrix.length} cells):`);
    for (const ctx of matrix) {
      const { provider, env, model, mode } = ctx.cell;
      console.log(`\n[${provider} / ${env}] model=${model} thinking=${THINKING} mode=${mode}`);
      let lines;
      try { lines = plan(ctx); } catch (e) { lines = [`UNAVAILABLE: ${e.message}`]; }
      for (const line of lines) console.log(`  ${line}`);
    }
    return console.log('\nDry run: no provider was called.');
  }

  fs.mkdirSync(path.join(out, 'raw'), { recursive: true });
  let settings = {};
  try { settings = JSON.parse(readable(path.join(os.homedir(), '.sietch', 'settings.json'), '{}')); } catch { /* metadata only */ }
  const results = {
    meta: {
      startedAt: new Date().toISOString(), platform: `${os.platform()} ${os.release()} ${os.arch()}`, node: process.version, versions,
      delegation: DELEGATION, prompts: PROMPTS, expected: EXPECTED, fixtures: work,
      sietchFastMode: { codex: settings.codexFastMode === true, claude: settings.claudeFastMode === true },
    },
    cells: [],
  };
  const save = () => {
    fs.writeFileSync(path.join(out, 'results.json'), JSON.stringify(results, null, 2));
    fs.writeFileSync(path.join(out, 'report.md'), report(results));
  };
  process.on('SIGINT', () => {
    if (aborted) process.exit(130);
    aborted = true;
    console.error('\nInterrupted: stopping children and cleaning up. Press Ctrl+C again to force quit.');
    for (const child of active) killTree(child);
  });
  sampler = new RssSampler();
  try {
    for (const ctx of matrix) {
      if (aborted) break;
      const { cell } = ctx;
      process.stdout.write(`${cell.provider} / ${cell.env} ... `);
      sampler.begin();
      cell.startedAt = new Date().toISOString();
      try { await runners[cell.env](ctx); } catch (e) { cell.error = e.message; }
      cell.peakRssMb = cell.env === 'paseo' ? null : sampler.peakMb();
      results.cells.push(finish(cell));
      save();
      console.log(cell.error ? `FAILED: ${oneLine(cell.error)}` : `${(cell.totals.wallMs / 1000).toFixed(1)}s, score ${cell.correctTurns}/${PROMPTS.length}`);
    }
  } finally { sampler.stop(); }
  console.log(`\nReport: ${path.join(out, 'report.md')}`);
  process.exitCode = aborted ? 130 : results.cells.some((c) => c.error) ? 1 : 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(fs.realpathSync(process.argv[1])).href) {
  main().catch((e) => { console.error(e.message); process.exitCode = 2; });
}
