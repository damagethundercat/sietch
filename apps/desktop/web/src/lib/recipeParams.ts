import type { CanvasArtifact } from "../types";

const LABELS: Record<string, string> = {
  profile: "프로파일",
  preset: "프리셋",
  frames: "프레임",
  size: "크기",
  width: "너비",
  height: "높이",
  fps: "FPS",
  seed: "시드",
  steps: "스텝",
  cfg: "CFG",
  loras: "LoRA",
  checkpoint: "체크포인트",
  audio: "오디오",
  vae: "VAE",
  videoVae: "Video VAE",
  audioVae: "Audio VAE",
  textEncoder: "텍스트 인코더",
  teacache: "TeaCache",
  skipPresetLora: "프리셋 LoRA 끄기",
  dryRun: "설정 검증만",
  sampler: "샘플러",
  scheduler: "스케줄러",
  batchCount: "배치 수",
  outputCount: "출력 수",
  negativePrompt: "네거티브",
  model: "모델",
  recipe: "레시피",
  prompt: "프롬프트",
  aspectRatio: "비율",
  docPath: "문서",
  engine: "엔진",
  samples: "샘플 수",
  upscaleMode: "업스케일",
  upscaleModel: "업스케일러",
  upscaleTargetScale: "업스케일 배율",
  overrides: "오버라이드",
  referenceMode: "참조 방식",
  grainStrength: "그레인 강도",
  grainSize: "그레인 크기",
  blurSigma: "블러 시그마",
  blurRadius: "블러 반경",
  blackPoint: "블랙 포인트",
  whitePoint: "화이트 포인트",
  toneCurve: "톤 커브",
  gamma: "감마",
  exposure: "노출",
  contrast: "대비",
  saturation: "채도",
  temperature: "색온도",
  sharpen: "샤픈",
  vignette: "비네트",
  opacity: "불투명도",
};

/** A readable name for a key without its own label: `edgeSoftness` becomes `Edge Softness`. */
function fieldLabel(key: string): string {
  const label = key.replace(/([a-z])([A-Z])/g, "$1 $2").replace(/[_-]/g, " ");
  return label.charAt(0).toUpperCase() + label.slice(1);
}

const camelKey = (key: string) => key.replace(/[_-]+([a-z0-9])/gi, (_, c: string) => c.toUpperCase());
const paramLabel = (key: string) => {
  const camel = camelKey(key);
  return Object.hasOwn(LABELS, camel) ? LABELS[camel] : fieldLabel(key);
};

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const isEmpty = (v: unknown) =>
  v == null || (typeof v === "string" ? !v.trim() : typeof v === "object" && !Object.keys(v).length);

/** A rooted path, or a relative one that ends in a file extension. `16/9` and URLs are neither. */
const isPath = (v: string) =>
  !/[\n]|:\/\//.test(v) && (/^([a-z]:[\\/]|\\\\|~[\\/]|\/[^/\s]+\/)/i.test(v) || /[\\/][^\\/]*\.[a-z][a-z0-9]{1,11}$/i.test(v));
const baseName = (v: string) => (isPath(v) ? v.split(/[\\/]/).filter(Boolean).pop() ?? v : v);

const WORDS: Record<string, string> = { auto: "자동", on: "켬", off: "끔", true: "켬", false: "끔", "0x0": "자동" };

function format(value: unknown): string {
  if (typeof value === "number") return String(Number.isInteger(value) ? value : Number(value.toPrecision(6)));
  if (typeof value === "object") return JSON.stringify(value);
  const text = String(value).trim();
  if (Object.hasOwn(WORDS, text)) return WORDS[text];
  return /^\d+x\d+$/i.test(text) ? text.replace(/x/i, " × ") : baseName(text);
}

/** LoRAs read as a list of names, however much else each entry carries. */
function loraText(value: unknown): string | null {
  if (!Array.isArray(value) || !value.every((l) => isObject(l) && typeof l.name === "string")) return null;
  return value.map((l) => baseName(l.name) + (typeof l.strength === "number" ? ` × ${l.strength}` : "")).join(", ");
}

/** Different spellings of one setting. */
const ALIASES: Record<string, string> = {
  negative: "negativePrompt",
  samplerName: "sampler",
  schedulerName: "scheduler",
  cfgScale: "cfg",
  ckpt: "checkpoint",
  ckptName: "checkpoint",
  resolution: "size",
  outputCount: "count",
  batchCount: "count",
  batchSize: "count",
  batch: "count",
};
const settingKey = (key: string) => {
  const camel = camelKey(key);
  return Object.hasOwn(ALIASES, camel) ? ALIASES[camel] : camel;
};

/** Bookkeeping that means nothing to a reader. */
const META_HIDDEN = new Set(["promptId", "batchIndex", "pluginId", "panelId", "genWidth", "genHeight"]);
const UPSCALE_MODES: Record<string, string> = { off: "끔", workflow: "워크플로우", model: "모델" };

const show = (key: string, value: unknown) => {
  const setting = settingKey(key);
  if (setting === "loras") return loraText(value) || format(value);
  // Written text stays as it is, even when it looks like a path or a switch.
  if (setting === "prompt" || setting === "negativePrompt") return String(value).trim();
  if (setting === "upscaleMode" && Object.hasOwn(UPSCALE_MODES, String(value))) return UPSCALE_MODES[String(value)];
  if (setting === "upscaleTargetScale") return `${format(value)}×`;
  return format(value);
};

/** Settings that arrive as a JSON string read the same as ones that arrive as an object. */
function unpack(value: unknown): unknown {
  if (typeof value !== "string" || !/^\s*[{[]/.test(value)) return value;
  try {
    return JSON.parse(value);
  } catch {
    return value;
  }
}

export interface ParamRow {
  key: string;
  label: string;
  value: string;
  /** The full value, when the row shows a shorter one. */
  title?: string;
  /** Formatted JSON, for values too deep for a row. */
  block?: boolean;
  /** The entries of a nested group, shown in place of `value`. */
  rows?: ParamRow[];
}

export interface RecipeSheet {
  negative?: string;
  /** What a reader scans for, always visible. */
  specs: ParamRow[];
  /** Everything else that was recorded. */
  details: ParamRow[];
}

/**
 * Splits a recipe into a few core specs and the remaining details. Each setting appears once: a recorded value is left
 * out only when the same value is already shown, so one that differs still reaches the details.
 */
export function recipeSheet({ filename, recipe }: Pick<CanvasArtifact, "filename" | "recipe">, dims: { w: number; h: number }): RecipeSheet {
  const metadata = recipe?.metadata ?? {};
  const params: Record<string, unknown> = isObject(recipe?.params) ? recipe.params : {};
  const specs: ParamRow[] = [];
  const details: ParamRow[] = [];

  const shown = new Map<string, Set<string>>();
  const claim = (key: string, value: unknown) => {
    if (isEmpty(value)) return;
    const setting = settingKey(key);
    shown.set(setting, (shown.get(setting) ?? new Set()).add(show(key, value)));
  };
  const isShown = (key: string, text: string) => !!shown.get(settingKey(key))?.has(text);
  /** The recorded value of a setting, marked as shown. The recipe's own field wins, then metadata, then params. */
  const take = (...keys: string[]): string => {
    for (const source of [recipe ?? {}, metadata, params]) {
      for (const key of keys) {
        const hit = Object.entries(source).find(([k, v]) => camelKey(k) === key && !isEmpty(v));
        if (!hit) continue;
        claim(key, hit[1]);
        return show(key, hit[1]);
      }
    }
    return "";
  };
  const add = (rows: ParamRow[], key: string, label: string, value: string | undefined, title?: string) => {
    if (value?.trim()) rows.push({ key, label, value, title });
  };

  claim("prompt", recipe?.prompt);
  const negative = take("negativePrompt", "negative");

  const provider = recipe?.provider?.toLowerCase();
  const agent = provider === "antigravity" || provider === "agy" ? " · AGY" : provider === "codex" ? " · Codex" : provider === "claude" ? " · Claude" : provider === "acp" ? " · ACP" : "";
  if (recipe?.createdBy === "agent") add(specs, "createdBy", "주체", "에이전트" + agent);
  else add(details, "createdBy", "주체", "사용자");
  add(details, "method", "방식", recipe?.method);
  claim("method", recipe?.method);

  const model = take("model");
  const recipeName = take("recipe");
  // `engine:workflow (Recipe)` reads as the recipe; the full identifier stays in the details.
  const wrapped = !!recipeName && model.endsWith(`(${recipeName})`);
  add(specs, "model", "모델", wrapped ? recipeName : model.includes(recipeName) ? model : [model, recipeName].filter(Boolean).join(" · "), wrapped ? model : undefined);
  if (wrapped) add(details, "model", "모델", model);

  add(specs, "checkpoint", "체크포인트", take("checkpoint", "ckpt", "ckptName"));
  add(specs, "loras", "LoRA", take("loras"));
  add(specs, "seed", "시드", take("seed"));
  const steps = take("steps");
  const cfg = take("cfg", "cfgScale");
  const sampler = [take("sampler", "samplerName"), take("scheduler", "schedulerName")].filter(Boolean).join(" / ");
  add(specs, "sampling", "샘플링", [steps && `${steps} 스텝`, cfg && `CFG ${cfg}`, sampler].filter(Boolean).join(" · "));

  const claimSize = (w: unknown, h: unknown) => {
    claim("width", w);
    claim("height", h);
    claim("size", `${w}x${h}`);
  };
  const size = dims.w && dims.h ? `${dims.w} × ${dims.h}` : "";
  if (size) claimSize(dims.w, dims.h);
  add(specs, "size", "해상도", [size, take("imageSize"), take("aspectRatio")].filter(Boolean).join(" · "));
  const { genWidth, genHeight } = metadata;
  if (Number(genWidth) > 0 && Number(genHeight) > 0 && (Number(genWidth) !== dims.w || Number(genHeight) !== dims.h)) {
    claimSize(genWidth, genHeight);
    add(specs, "genSize", "생성 해상도", `${genWidth} × ${genHeight}`);
  }

  // A single output goes without saying.
  claim("outputCount", 1);
  const count = take("outputCount", "batchCount", "batchSize", "batch");
  if (count !== "1") add(specs, "outputCount", "출력 수", count);

  const mode = take("upscaleMode");
  const upscaler = take("upscaleModel");
  const factor = take("upscaleTargetScale");
  // Without a mode, or with leftover settings of an upscaler that did not run, nothing here is worth a core row.
  if (mode && mode !== UPSCALE_MODES.off) add(specs, "upscale", "업스케일", [mode, upscaler, factor].filter(Boolean).join(" · "));
  else {
    add(details, "upscaleMode", "업스케일", mode);
    if (!mode) {
      add(details, "upscaleModel", LABELS.upscaleModel, upscaler);
      add(details, "upscaleTargetScale", LABELS.upscaleTargetScale, factor);
    }
  }

  add(details, "filename", "파일", filename);

  /** Entries not shown yet. A resolved value stands for the requested one, which is only added when the two differ. */
  const rest = (entries: Record<string, unknown>, prefix = ""): ParamRow[] =>
    Object.entries(entries).flatMap(([key, raw]): ParamRow[] => {
      const value = unpack(raw);
      if (isEmpty(value)) return [];
      const id = prefix + key;
      const setting = settingKey(key);
      if (setting !== "loras" || !loraText(value)) {
        if (isObject(value)) {
          if (prefix) return [{ key: id, label: paramLabel(key), value: JSON.stringify(value, null, 2), block: true }];
          const rows = rest(value, `${id}.`);
          return rows.length ? [{ key: id, label: paramLabel(key), value: "", rows }] : [];
        }
        if (Array.isArray(value)) {
          return value.some((v) => typeof v === "object")
            ? [{ key: id, label: paramLabel(key), value: JSON.stringify(value, null, 2), block: true }]
            : [{ key: id, label: paramLabel(key), value: value.map(format).join(", ") }];
        }
      }
      const requested = /^resolved([A-Z])(.*)$/.exec(key);
      const source = requested && requested[1].toLowerCase() + requested[2];
      // Shown with the requested value.
      if (source && !isEmpty(entries[source])) return [];
      let text = show(key, value);
      const resolved = entries[`resolved${key.charAt(0).toUpperCase()}${key.slice(1)}`];
      if (!isEmpty(resolved)) {
        const final = show(key, resolved);
        text = final === text || value === "0x0" ? final : `${final} (요청 ${text})`;
      }
      if (isShown(source || key, text)) return [];
      claim(source || key, value);
      const full = typeof value === "string" ? value.trim() : "";
      return [{ key: id, label: paramLabel(source || key), value: text, title: isPath(full) && full !== text ? full : undefined }];
    });
  const extra = Object.entries(metadata).filter(([key, value]) => !META_HIDDEN.has(key) && ["string", "number", "boolean"].includes(typeof value));
  details.push(...rest(Object.fromEntries(extra)).map((row) => ({ ...row, key: `metadata.${row.key}` })), ...rest(params));
  return { negative: negative || undefined, specs, details };
}
