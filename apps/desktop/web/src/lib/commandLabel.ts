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
const SHELL = /\b(powershell|pwsh|cmd|bash|zsh|sh)(\.exe)?\b/i;

/** A short Korean status for a raw tool or shell command. The command itself stays in the step list. */
export function commandLabel(command: string): string {
  const text = command.trim();
  if (HTTP.test(text)) {
    if (/\/docs\//.test(text) && /\bPUT\b/i.test(text)) return "패널 문서 업데이트 중";
    const endpoint = ENDPOINTS.find(([pattern]) => pattern.test(text));
    if (endpoint) return endpoint[1];
  }
  const program = PROGRAMS.find(([pattern]) => pattern.test(text + " "));
  if (program) return program[1];
  // Some agents send readable tool titles instead of commands.
  if (!SHELL.test(text) && text.length <= 48 && /^[\p{L}\p{N}][\p{L}\p{N} _.,:·()-]*$/u.test(text)) return text;
  return "작업 명령 실행 중";
}
