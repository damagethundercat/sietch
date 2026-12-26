// Search and usage ranking of the command palette.

const LEADS = "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ";
const VOWELS = "ㅏ ㅐ ㅑ ㅒ ㅓ ㅔ ㅕ ㅖ ㅗ ㅗㅏ ㅗㅐ ㅗㅣ ㅛ ㅜ ㅜㅓ ㅜㅔ ㅜㅣ ㅠ ㅡ ㅡㅣ ㅣ".split(" ");
const TAILS = " ㄱ ㄲ ㄱㅅ ㄴ ㄴㅈ ㄴㅎ ㄷ ㄹ ㄹㄱ ㄹㅁ ㄹㅂ ㄹㅅ ㄹㅌ ㄹㅍ ㄹㅎ ㅁ ㅂ ㅂㅅ ㅅ ㅆ ㅇ ㅈ ㅊ ㅋ ㅌ ㅍ ㅎ".split(" ");

/** Splits Hangul into letters, so a syllable still being composed ("텀" on the way to "터미널") already matches. */
function letters(text: string, leadsOnly = false) {
  let out = "";
  for (const ch of text) {
    const code = ch.charCodeAt(0) - 0xac00;
    if (code < 0 || code >= 11172) out += ch;
    else {
      const lead = LEADS[Math.floor(code / 588)];
      out += leadsOnly ? lead : lead + VOWELS[Math.floor((code % 588) / 28)] + TAILS[code % 28];
    }
  }
  return out;
}
const normalize = (text: string) => text.normalize("NFC").toLowerCase();

/** Whether the letters of `q` appear in order and close together. */
function scattered(text: string, q: string) {
  for (let start = text.indexOf(q[0]); start >= 0; start = text.indexOf(q[0], start + 1)) {
    let at = start;
    for (let i = 1; i < q.length && at >= 0; i++) at = text.indexOf(q[i], at + 1);
    if (at < 0) return false;
    if (at - start < q.length * 2) return true;
  }
  return false;
}

function matchTerm(field: string, term: string): number {
  const text = normalize(field);
  const spelled = letters(text);
  const q = letters(term);
  const at = spelled.indexOf(q);
  if (at === 0) return spelled.length === q.length ? 100 : 90;
  if (at > 0) return /[\s:_\-·/(]/.test(spelled[at - 1]) ? 80 : 60;
  if (/^[ㄱ-ㅎ]{2,}$/.test(term) && letters(text, true).replace(/\s/g, "").includes(term)) return 50;
  return term.length > 1 && scattered(text, term) ? 30 : 0;
}

/** 0 when any word of the query matches nothing. Aliases count a little less than the title. */
export function matchScore(query: string, title: string, aliases: string[]): number {
  const terms = normalize(query).split(/\s+/).filter(Boolean);
  let total = 0;
  for (const term of terms) {
    const best = Math.max(matchTerm(title, term), ...aliases.map((a) => matchTerm(a, term) * 0.85));
    if (!best) return 0;
    total += best;
  }
  return total / Math.max(1, terms.length);
}

const KEY = "sietch:palette-frecency";
const MAX_ENTRIES = 64;
const HOUR = 3_600_000;
type Usage = Record<string, { count: number; at: number }>;

export function readUsage(): Usage {
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) ?? "{}");
    return Object.fromEntries(
      Object.entries((raw && typeof raw === "object" ? raw : {}) as Usage).filter(([, v]) => Number.isFinite(v?.count) && Number.isFinite(v?.at)),
    );
  } catch {
    return {};
  }
}

export function recordUsage(id: string) {
  const usage = readUsage();
  usage[id] = { count: (usage[id]?.count ?? 0) + 1, at: Date.now() };
  const kept = Object.entries(usage).sort(([, a], [, b]) => b.at - a.at).slice(0, MAX_ENTRIES);
  try {
    localStorage.setItem(KEY, JSON.stringify(Object.fromEntries(kept)));
  } catch {
    // Ranking is a convenience. The command itself must still run.
  }
}

/** Use count, weighted by how recent the last use was. */
export function frecency(usage: Usage, id: string): number {
  const entry = usage[id];
  if (!entry) return 0;
  const age = Date.now() - entry.at;
  return entry.count * (age < HOUR ? 4 : age < 24 * HOUR ? 2 : age < 168 * HOUR ? 1 : 0.25);
}
