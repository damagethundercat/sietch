/** Sietch bridge calls, most telling first: one command often reads the context and then generates. */
const ENDPOINTS: [RegExp, string][] = [
  [/\/generate(?![\w.-])/, "생성 요청 중"],
  [/\/commit(?![\w.-])/, "캔버스에 저장 중"],
  [/\/pending(?![\w.-])/, "생성 준비 중"],
  [/\/note(?![\w.-])/, "메모 추가 중"],
  [/\/snapshot(?![\w.-])/, "화면 미리보기 확인 중"],
  [/\/docs(?![\w.-])/, "패널 문서 확인 중"],
  [/\/plugins(?![\w.-])/, "플러그인 확인 중"],
  [/\/tools(?![\w.-])/, "사용 가능한 도구 확인 중"],
  [/\/context(?![\w.-])/, "작업 공간 확인 중"],
];
/** Paths such as `/tools` only mean the bridge when the command talks to it. */
const HTTP = /SIETCH_API|127\.0\.0\.1|localhost|\b(curl|irm|iwr|Invoke-RestMethod|Invoke-WebRequest)\b/i;

const PROGRAMS: [RegExp, string][] = [
  [/generate_image|image-generator/i, "이미지 생성 중"],
  [/\b(ffmpeg|ffprobe|opencv|cv2|pil|pillow|imagemagick|magick)\b/i, "미디어 처리 중"],
  [/\b(python[\d.]*|py|node|deno|bun|uv)(\.exe)?["']?\s/i, "스크립트 실행 중"],
  [/\b(apply_patch|Set-Content|Add-Content|Out-File)\b/i, "파일 편집 중"],
  [/\b(rg|grep|findstr|Select-String|Get-ChildItem)\b/i, "파일 찾는 중"],
  [/\b(Get-Content|cat|head|tail)\b/i, "파일 읽는 중"],
];
/** `bash -lc "…"` and the like. Only the inner command is worth showing. */
const SHELL_WRAPPER = /^(?:"[^"]*?|\S*?)\b(?:powershell|pwsh|cmd|bash|zsh|sh)(?:\.exe)?"?\s+(?:-\w+\s+(?:\w+\s+)?)*?(?:-Command|-l?c|\/c)\s+(["']?)([\s\S]+)\1$/i;

export interface StepInfo {
  kind: "read" | "edit" | "search" | "web" | "command";
  verb: string;
  detail: string;
}

/** The last two parts of a path. */
const shortPath = (path: string) => path.replace(/^["']|["']$/g, "").split(/[\\/]+/).filter(Boolean).slice(-2).join("/");

/** Sorts a raw tool call or shell command into what it did and to what. */
export function classifyStep(command: string): StepInfo {
  const text = command.trim();
  const [, tool, target = ""] = /^(Read|Edit|Write|WebSearch|WebFetch)(?:[ \t:]+(.+))?$/.exec(text) ?? [];
  switch (tool) {
    case "Read":
      return { kind: "read", verb: "파일 읽기", detail: shortPath(target) };
    case "Edit":
    case "Write":
      return { kind: "edit", verb: "파일 수정", detail: shortPath(target) };
    case "WebSearch":
      return { kind: "search", verb: "웹 검색", detail: target };
    case "WebFetch":
      return { kind: "web", verb: "웹페이지 가져오기", detail: target };
  }
  const inner = SHELL_WRAPPER.exec(text)?.[2] ?? text;
  return { kind: "command", verb: "커맨드 실행", detail: inner.trim().replace(/\s+/g, " ") };
}

/** One line on what finished steps did, e.g. `파일 4개 읽기, 커맨드 4회 실행, 1회 실패`. */
export function summarizeSteps(commands: { command: string; failed: boolean }[], thoughts: number): string {
  const count = (kind: StepInfo["kind"]) => commands.filter((c) => classifyStep(c.command).kind === kind).length;
  // Reading one file twice is still one file.
  const files = (kind: StepInfo["kind"]) => new Set(commands.filter((c) => classifyStep(c.command).kind === kind).map((c) => c.command.trim().replace(/^\w+\s+/, ""))).size;
  const parts: [number, (n: number) => string][] = [
    [count("search"), (n) => `웹 검색 ${n}회`],
    [count("web"), (n) => `웹페이지 ${n}개 가져오기`],
    [files("read"), (n) => `파일 ${n}개 읽기`],
    [files("edit"), (n) => `파일 ${n}개 수정`],
    [count("command"), (n) => `커맨드 ${n}회 실행`],
    [commands.filter((c) => c.failed).length, (n) => `${n}회 실패`],
    [thoughts, (n) => `생각 ${n}개`],
  ];
  return parts.filter(([n]) => n > 0).map(([n, text]) => text(n)).join(", ");
}

/** What a running step is doing. Known programs and bridge calls read better than their command line. */
export function liveStep(command: string): string {
  const { kind, verb, detail } = classifyStep(command);
  return `${verb} · ${(kind === "command" && commandHint(command)) || detail}`.replace(/ · $/, "");
}

function commandHint(command: string): string | undefined {
  const text = command.trim();
  if (HTTP.test(text)) {
    if (/\/docs\//.test(text) && /\bPUT\b/i.test(text)) return "패널 문서 업데이트 중";
    const endpoint = ENDPOINTS.find(([pattern]) => pattern.test(text));
    if (endpoint) return endpoint[1];
  }
  return PROGRAMS.find(([pattern]) => pattern.test(text + " "))?.[1];
}
