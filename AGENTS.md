# Sietch (`D:\Projects\sietch`)

비주얼 크리에이터를 위한 크로스플랫폼(Windows + macOS) 독립 **Creative ADE** (Tauri v2 + Rust + React/Tailwind v4).
**"과설계 없이 실행 가능한 네이티브 앱을 먼저 띄우고, 직접 써보며 깎아나간다"**는 `h3-studio` 개발 원칙을 따른다.

## 핵심 구조
- **`crates/sietch-core`**: Tauri 비의존 순수 Rust 코어.
  - 워크스페이스 데이터: `<space>/{scratch/, assets/, board.json}` (원자적 저장, 부모 옆 자동 배치, 계보 기록).
  - 로컬 HTTP 브리지(`127.0.0.1:<port>` + Bearer 토큰): 에이전트가 `/context`, `/commit`, `/note`, `/generate` 호출 시 실시간 반영.
  - OAuth GPT 에이전트 러너(`codex exec --json` / `codex exec resume`, `-i <image>` 멀티모달 첨부, 프로세스 트리 정리).
  - 클라우드 이미지 생성(Google Gemini Nano Banana 3 / OpenAI GPT Image 2.6, 선택 API 키).
- **`apps/desktop/src-tauri`**: 얇은 Tauri v2 데스크톱 어댑터 (`assetProtocol` + IPC 커맨드 + 실시간 이벤트).
- **`apps/desktop/web`**: React 19 + TypeScript + Vite 6 + Tailwind v4 프론트엔드 (무한 캔버스 + 브러시 마스크 + 라이트박스 + 우측 OAuth GPT 에이전트 패널).

## 검증 및 빌드 명령
```powershell
# Rust 코어 + Tauri 체크/테스트
cargo test --workspace
cargo check --workspace

# 프론트엔드 타입체크 & 빌드
cd D:\Projects\sietch\apps\desktop\web
npm run build

# 릴리즈 단일 실행 파일 빌드 (D:\Projects\sietch\target\release\sietch-desktop.exe)
cd D:\Projects\sietch
cargo build --release -p sietch-desktop
```
