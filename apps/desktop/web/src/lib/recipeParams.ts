import type { ArtifactRecipe } from "../types";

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
  batchCount: "생성 수",
  negativePrompt: "네거티브",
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
export function fieldLabel(key: string): string {
  const label = key.replace(/([a-z])([A-Z])/g, "$1 $2").replace(/[_-]/g, " ");
  return label.charAt(0).toUpperCase() + label.slice(1);
}

const paramLabel = (key: string) => {
  const camel = key.replace(/[_-]+([a-z0-9])/gi, (_, c: string) => c.toUpperCase());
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

export interface ParamRow {
  key: string;
  label: string;
  value: string;
  /** The full value, when the row shows a shorter one. */
  title?: string;
}

/**
 * The recorded parameters as rows. Leaves out empty values and those the recipe already shows as its own fields.
 * A resolved value stands for the requested one, which is only added when the two differ.
 */
export function paramRows(recipe: ArtifactRecipe | undefined, hidden: ReadonlySet<string>): ParamRow[] {
  const params: unknown = recipe?.params;
  if (!isObject(params)) return [];
  const show = (key: string, value: unknown) => (key === "loras" && loraText(value)) || format(value);
  const known: Record<string, unknown> = {
    ...Object.fromEntries(Object.entries(recipe?.metadata ?? {}).filter(([key]) => !hidden.has(key))),
    ...recipe,
  };
  return Object.entries(params).flatMap(([key, value]): ParamRow[] => {
    if (isEmpty(value)) return [];
    if (Object.hasOwn(known, key) && !isEmpty(known[key]) && show(key, known[key]) === show(key, value)) return [];
    let text = show(key, value);
    const resolved = params[`resolved${key.charAt(0).toUpperCase()}${key.slice(1)}`];
    if (!isEmpty(resolved)) {
      const final = format(resolved);
      text = final === text || value === "0x0" ? final : `${final} (요청 ${text})`;
    }
    const requested = /^resolved([A-Z])(.*)$/.exec(key);
    const source = requested && requested[1].toLowerCase() + requested[2];
    // Shown with the requested value.
    if (source && !isEmpty(params[source])) return [];
    const full = typeof value === "string" ? value.trim() : "";
    return [{ key, label: paramLabel(source || key), value: text, title: isPath(full) ? full : undefined }];
  });
}
