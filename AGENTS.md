# Sietch (`D:\Projects\sietch` / `~/Projects/sietch`)

비주얼 크리에이터를 위한 크로스플랫폼(Windows + macOS) 독립 **Creative ADE** (Tauri v2 + Rust + React 19 + Tailwind v4).
**"과설계 없이 실행 가능한 네이티브 앱을 먼저 띄우고, 직접 써보며 깎아나간다"**는 `h3-studio` 개발 원칙을 따른다.

- **GitHub**: `https://github.com/damagethundercat/sietch`
- **계약 문서**: [IPC_CONTRACT.md](file:///D:/Projects/sietch/IPC_CONTRACT.md)

## 핵심 구조
- **Agent-First Tool-Plugin Creative ADE** — GUI는 최소한으로 유지하고 도메인 도구는 독립 플러그인으로 제공한다.
- **Deferred-First** — 에이전트에는 Space별 최근 도구와 나머지 플러그인 ID만 우선 노출하고 상세 스키마는 브리지에서 필요할 때 조회한다.
- 코어에 플러그인·모델·엔진별 분기를 하드코딩하지 않는다. 생성기와 자원 그룹, 유휴 정책은 manifest와 `plugin.describe`로 선언한다.
- **`crates/sietch-core`**: Tauri 비의존 순수 Rust 코어.
  - **Space 저장소 (`store.rs`, `runs.rs`)**: `<space>/{scratch/, assets/, runs/<runId>.json, board.json, sessions.json}`
    - 모든 파일 쓰기는 원자적(`tempfile` + `persist`)이며 브리지 토큰은 저장 전 마스킹한다.
    - 카드 초기 크기는 동일 시각 면적 기준(`~330px` 기하평균, 원본 비율 100% 보존).
  - **로컬 HTTP 브리지 (`bridge.rs`)**: `127.0.0.1:<port>` + Bearer 토큰 (`GET /context`, `POST /pending`, `POST /commit`, `POST /note`, `POST /generate`).
    - `/generate` 및 `/pending` 호출 시 캔버스에 실시간 대기 카드를 띄우고 완료 시 치환, 실행 종료/실패/취소 시 미해제 대기 카드를 자동 정리한다.
    - `/commit`·`/generate`는 `stage: "draft" | "final"`, `method`, `summary`, `runId` 레시피 출처를 기록한다.
  - **멀티 프로바이더 에이전트 러너 (`codex.rs`, `agy.rs`)**:
    - **Codex CLI**: `codex exec --json` / `codex exec resume`, 멀티모달 `-i`, 5모드(`default`, `plan`, `accept-edits`, `auto`, `full-access`).
    - **Antigravity CLI**: 공식 `agy acp --stdio` JSON-RPC 2.0 프로토콜만 사용(자격증명·내부 파일 절대 비접촉), base64 이미지 첨부, `image-generator` 툴 감지.
    - 크로스플랫폼 프로세스 트리 종료(Windows `taskkill /T /F`, macOS/Unix `process_group(0)` + `kill(-pid)`).
  - **클라우드 이미지 생성 (`generate.rs`)**: Google Gemini (`gemini-nano-banana-3`) / OpenAI (`gpt-image-2.6-flare`, `gpt-image-2.6-sunburst`), OS 비밀 저장소(`~/.sietch/secrets.json`).
- **`apps/desktop/src-tauri`**: 얇은 Tauri v2 데스크톱 어댑터 (`assetProtocol`, 멀티윈도우 팝아웃 `panel-*`, 28개 IPC 커맨드, 실시간 이벤트 브로드캐스트).
- **`apps/desktop/web`**: React 19 + TypeScript + Vite 6 + Tailwind v4 프론트엔드.
  - **디자인 시스템**: 엄격한 **Mixdog 뉴트럴 그라파이트** (`#18181b` band / `#111113` sheet / `#222225` base / `0.5px` 헤어라인 / `#5bb0ff`는 선택·활성 와이어 전용). 브라우저 기본 파란 포커스 링·네이티브 `<select>`·앰버/네온 금지.
  - **타일링 엔진 (`tileTree.ts`, `WorkspaceDock.tsx`)**: Hyprland/Aynx식 임의 N타일 Dwindle 동적 리플로우, `8px` 갭, `12px` 라운드, `320px` 에이전트 최소 폭, 창 밖 드래그 팝아웃, 키보드 디스패처(`Alt+Arrows`, `Alt+Shift+Arrows`, `Alt+Z`).
  - **캔버스 & 에이전트 (`InfiniteCanvas.tsx`, `AgentPanel.tsx`, `MarkdownView.tsx`, `agentSession.ts`)**: 4모서리 비율 고정 리사이즈, 브러시 마스크, 실시간 생성/시안(`시안`) 카드, 마크다운 + 에셋 칩, 작업 과정 아코디언, Space별 채팅 세션 영속화(`sessions.json`) 및 실행 이력 복원.

## 개발 · 이슈 · PR 워크플로우
- **이슈 기반 배치 작업**: 실사용 중 발견한 버그·UX·성능·OS 이슈는 `damagethundercat/sietch` **GitHub Issues**에 라벨(`bug`, `ux`, `agent`, `macos`, `perf`)과 함께 누적한다.
- **브랜치 → PR → 머지**: 연관 이슈를 묶어 작업 브랜치(`fix/...`, `feat/...`)에서 구현·검증한 뒤, PR 본문에 `Closes #<번호>`를 적어 `master`로 머지한다. (직접 `master`에 자잘한 단발성 커밋을 누적하지 않는다.)
- **Windows · macOS 동기화**: PR 머지 후 Windows와 macOS 양쪽에서 `git pull` 후 릴리스 빌드를 갱신한다.
- **병렬 위임**: 큰 배치는 공유 계약(`IPC_CONTRACT.md`, `apps/desktop/web/src/types.ts`)을 먼저 잠근 뒤 Rust 백엔드와 React 프론트엔드를 파일 충돌 없이 분리해 병렬 위임한다.

## 검증 및 빌드 명령

### Windows (PowerShell)
```powershell
# 프론트엔드 타입체크 & 번들 빌드
cd D:\Projects\sietch\apps\desktop\web
npm run build

# Rust 포맷 · 테스트 · 체크
cd D:\Projects\sietch
cargo fmt --all -- --check
cargo test --workspace

# 릴리즈 실행 파일 빌드 (sietch-desktop.exe + 네이티브 sietch-bridge.exe)
cargo build --release -p sietch-desktop -p sietch-bridge -p sietch-daemon
```

### macOS (Apple Silicon)
```bash
cd ~/Projects/sietch
./scripts/build-macos-app.sh          # Sietch.app 번들 생성 (target/release/bundle/macos/Sietch.app)
./scripts/build-macos-app.sh --install # /Applications/Sietch.app 설치까지
cargo test --workspace
```
