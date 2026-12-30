import { useEffect, useRef, useState, type ReactNode } from "react";
import { ChevronRight, RefreshCw } from "lucide-react";
import { api, errorText, estimateTokens } from "../api";
import { DEFAULT_HARNESS, delegationMode } from "../lib/harness";
import type { AgentProvider, AppSettings, DelegationMode, HarnessConfig, HarnessLayer, HarnessPreview, PluginInfo, ProviderIsolationStatus, SettingsUpdate } from "../types";
import { HoverCard, useHoverCard } from "./HoverCard";
import { button, CopyButton, field, heading, pill, quiet, rowButton, rows, Segmented, Switch, type Toast } from "./pluginUi";
import { ProviderLogo } from "./ProviderLogo";

const MAX_PROMPT = 8000;
const deliveries: Record<HarnessLayer["delivery"], string> = { fresh: "첫 턴", changed: "변경 시", "on-demand": "온디맨드", always: "항상" };
const providerTitles: Record<AgentProvider, string> = { codex: "Codex", claude: "Claude", antigravity: "Antigravity", acp: "ACP" };
type Toggle = "includeBridgeGuide" | "includePlugins" | "includeSkills";
const toggles: Partial<Record<HarnessLayer["id"], Toggle>> = {
  bridge: "includeBridgeGuide", plugins: "includePlugins", skills: "includeSkills",
};
const delegations: readonly (readonly [DelegationMode, string])[] = [["off", "끔"], ["available", "사용 가능"], ["orchestrator", "오케스트레이터"]];
const delegationHelp: Record<DelegationMode, string> = {
  off: "단일 에이전트로 작업합니다. 스웜 지침과 추가 토큰이 없습니다.",
  available: "다른 프로바이더의 워커를 쓸 수 있다고만 알리고, 위임은 에이전트가 필요할 때 선택합니다.",
  orchestrator: "프로필이나 추가 지침에 적은 방식대로 에이전트가 워커에게 작업을 나눠 맡깁니다.",
};

const title = "text-[13px] font-medium text-fg";
const muted = "text-[12px] leading-[18px] text-fg-muted";
const viewer = "scroll-thin max-h-[260px] overflow-auto rounded-[8px] border-[0.5px] border-line bg-sheet px-3 py-2.5 font-mono text-[11.5px] leading-[18px] whitespace-pre-wrap text-fg-soft select-text [overflow-wrap:anywhere]";
const num = (n: number) => n.toLocaleString("ko-KR");

type Save = (update: SettingsUpdate, message?: string) => Promise<boolean>;

/** Everything Sietch puts in front of an agent, open to inspect, switch off or rewrite. `children` is the advanced part. */
export function HarnessSettings({ settings, plugins, spaceDir, disabled, save, onToast, children }: {
  settings: AppSettings; plugins: PluginInfo[]; spaceDir?: string; disabled: boolean; save: Save; onToast: Toast; children: ReactNode;
}) {
  const guard = settings.contextGuard;
  const delegation = delegationMode(settings);
  const harness: HarnessConfig = { ...(settings.harness ?? DEFAULT_HARNESS), delegation, includeSwarm: delegation !== "off" };
  const [preview, setPreview] = useState<HarnessPreview | null>(null);
  const [error, setError] = useState<string>();
  const [attempt, setAttempt] = useState(0);
  const [viewing, setViewing] = useState(false);
  const [open, setOpen] = useState<HarnessLayer["id"] | null>(null);
  const request = useRef(0);

  // The old preview stays up while the next one loads, and only the newest request may land.
  useEffect(() => {
    const id = ++request.current;
    api.previewAgentHarness({ spaceDir, profileId: settings.defaultProfileId || undefined }).then(
      (next) => { if (id === request.current) { setPreview(next); setError(undefined); } },
      (err) => { if (id === request.current) setError(errorText(err)); },
    );
    return () => { request.current++; };
  }, [settings, plugins, spaceDir, attempt]);

  const change = (patch: Partial<HarnessConfig>, message?: string) => save({ harness: { ...harness, ...patch } }, message);

  return (
    <>
      <section aria-label="하네스 · 토큰 절약">
        <h3 className={heading + " mb-2 px-1"}>하네스 · 토큰 절약</h3>
        <div className={rows}>
          <div className="px-4 py-3">
            <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
              {preview && !error ? (
                <span data-harness-budget className={pill + " px-2.5! leading-[22px]! tabular-nums"}>
                  하네스 추정치 · 첫 턴 ~{num(preview.freshEstTokens)} 토큰 ({num(preview.freshChars)}자) · 이어쓰기 ~{num(preview.resumedEstTokens)} 토큰 ({num(preview.resumedChars)}자)
                </span>
              ) : <span className={muted + " min-w-0 [overflow-wrap:anywhere]"} role="status">{error ? `미리보기를 불러오지 못했습니다: ${error}` : "계산 중…"}</span>}
              {error
                ? <button type="button" className={button} onClick={() => setAttempt((n) => n + 1)}><RefreshCw size={13} /> 다시 시도</button>
                : <button type="button" className={button} disabled={!preview} aria-expanded={viewing} onClick={() => setViewing(!viewing)}>
                    <ChevronRight size={13} className={"transition-transform " + (viewing ? "rotate-90" : "")} /> 실제 프롬프트 미리보기
                  </button>}
            </div>
            <p className={muted + " mt-1.5"}>Sietch가 더하는 지침만 계산한 값입니다. 대화 내용, 이미지, CLI 기본 프롬프트는 포함하지 않습니다.</p>
            {viewing && preview && !error && <PromptViewer preview={preview} onToast={onToast} />}
          </div>
          <SettingRow name="외부 CLI 코딩 설정 격리" on={harness.isolateCli} disabled={disabled}
            description="Codex·Claude 실행 시 전역 코딩 지침·메모리·외부 스킬·MCP 상속을 차단해 토큰 낭비를 줄입니다"
            onClick={() => void change({ isolateCli: !harness.isolateCli })}>
            {!!preview?.isolation.length && !error && (
              <div className="mt-2 flex flex-wrap gap-1.5">
                {preview.isolation.map((status) => <IsolationBadge key={status.provider} status={status} />)}
              </div>
            )}
          </SettingRow>
          <div className="px-4 py-3">
            <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
              <div className={title}>서브에이전트 위임 (Swarm)</div>
              <Segmented label="서브에이전트 위임" options={delegations} value={delegation} disabled={disabled}
                change={(mode) => { if (mode !== delegation) void change({ delegation: mode, includeSwarm: mode !== "off" }); }} />
            </div>
            <p className={muted + " mt-1"}>
              {delegationHelp[delegation]}{delegation !== "off" && !settings.agentProfiles.length && " 에이전트 프로필을 추가하면 적용됩니다."}
            </p>
          </div>
          <SettingRow name="자동 컴팩션 (Context Guard)" on={guard.enabled} disabled={disabled}
            description="대화가 유휴 상태이거나 한 턴을 마친 뒤 토큰 상한에 도달하면 컨텍스트를 압축합니다. 상한은 모델 컨텍스트의 85%를 넘지 않습니다."
            onClick={() => void save({ contextGuard: { ...guard, enabled: !guard.enabled } })}>
            <details className="mt-2 text-xs text-fg-muted">
              <summary className="cursor-pointer hover:text-fg">시간과 토큰 기준</summary>
              <div className="mt-3 grid grid-cols-[repeat(auto-fit,minmax(130px,1fr))] gap-3">
                {([["idleMinutes", "기본 유휴 (분)"], ["claudeIdleMinutes", "Claude 유휴 (분)"], ["maxIdleMinutes", "상한 유휴 (분)"],
                  ["minIdleTokens", "유휴 토큰 임계치"], ["hardCapTokens", "즉시 상한 토큰"], ["cooldownMinutes", "쿨다운 (분)"]] as const).map(([key, label]) =>
                  <label key={key} className="grid gap-1">{label}
                    <input key={guard[key]} type="number" min={1} max={key.endsWith("Tokens") ? 10000000 : key === "idleMinutes" || key === "claudeIdleMinutes" ? 1439 : 1440}
                      disabled={disabled} defaultValue={guard[key]}
                      className="min-w-0 rounded-md border-[0.5px] border-current/20 bg-transparent px-2 py-1.5 text-fg tabular-nums outline-none focus:border-current/60"
                      onKeyDown={(e) => { if (e.key === "Enter") e.currentTarget.blur(); }}
                      onBlur={({ currentTarget: input }) => {
                        const value = input.valueAsNumber;
                        input.value = String(guard[key]);
                        if (Number.isSafeInteger(value) && value > 0 && value !== guard[key]) {
                          const next = { ...guard, [key]: Math.min(value, Number(input.max)) };
                          next.maxIdleMinutes = Math.max(next.maxIdleMinutes, next.idleMinutes + 1, next.claudeIdleMinutes + 1);
                          next.hardCapTokens = Math.max(next.hardCapTokens, next.minIdleTokens);
                          void save({ contextGuard: next });
                        }
                      }} />
                  </label>)}
              </div>
            </details>
          </SettingRow>
          <SettingRow name="자동 AI 채팅 제목 생성" on={harness.autoAiTitle} disabled={disabled}
            description="꺼두면 추가 AI 추론 없이 프롬프트 기반 로컬 제목을 즉시 사용합니다"
            onClick={() => void change({ autoAiTitle: !harness.autoAiTitle })} />
        </div>
      </section>

      {preview && (
        <section aria-label="하네스 레이어">
          <h3 className={heading + " mb-2 px-1"}>하네스 레이어</h3>
          <div className={rows + " overflow-hidden"}>
            {preview.layers.map((layer) => {
              const key = toggles[layer.id];
              return (
                <LayerRow key={layer.id} layer={layer} open={open === layer.id} onToggle={() => setOpen(open === layer.id ? null : layer.id)}
                  state={layer.id === "core" ? (harness.corePromptOverride ? "수정됨" : "기본값")
                    : layer.id === "swarm" ? delegations.find(([mode]) => mode === delegation)![1] : undefined}
                  control={key && <Switch on={harness[key]} label={layer.title + " 사용"} disabled={disabled}
                    onClick={() => void change({ [key]: !harness[key] })} />}>
                  {layer.id === "core" ? (
                    <PromptEditor label={layer.title} value={harness.corePromptOverride || preview.defaultCorePrompt} fallback={preview.defaultCorePrompt} disabled={disabled}
                      onSave={(text) => change({ corePromptOverride: text }, text ? `${layer.title} 저장됨` : `${layer.title} 기본값으로 복원됨`)} />
                  ) : layer.id === "custom" ? (
                    <PromptEditor label={layer.title} value={settings.customHarnessPrompt ?? ""} disabled={disabled}
                      placeholder="예: 결과 이미지는 항상 16:9로 만들고, 완료 후 한 줄로 요약하세요"
                      onSave={(customHarnessPrompt) => save({ customHarnessPrompt }, `${layer.title} 저장됨`)} />
                  ) : layer.content
                    ? <pre className={viewer} tabIndex={0} aria-label={layer.title + " 내용"}>{layer.content}</pre>
                    : <p className={muted}>지금은 전달할 내용이 없습니다.</p>}
                </LayerRow>
              );
            })}
          </div>
        </section>
      )}

      <details className="group">
        <summary className={"flex w-fit cursor-pointer list-none items-center gap-1 rounded-md px-1 py-1 text-[12px] text-fg-muted hover:text-fg [&::-webkit-details-marker]:hidden " + quiet}>
          <ChevronRight size={13} className="transition-transform group-open:rotate-90" />고급 · 모델별 컨텍스트 한도
        </summary>
        <div className={rows + " mt-2"}>{children}</div>
      </details>
    </>
  );
}

function SettingRow({ name, description, on, disabled, onClick, children }: {
  name: string; description: string; on: boolean; disabled: boolean; onClick: () => void; children?: ReactNode;
}) {
  return (
    <div className="flex items-start justify-between gap-4 px-4 py-3">
      <div className="min-w-0">
        <div className={title}>{name}</div>
        <p className={muted}>{description}</p>
        {children}
      </div>
      <span className="flex h-[20px] items-center"><Switch on={on} label={name} disabled={disabled} onClick={onClick} /></span>
    </div>
  );
}

function IsolationBadge({ status }: { status: ProviderIsolationStatus }) {
  const { card, trigger } = useHoverCard();
  return (
    <>
      <span tabIndex={0} {...trigger} className={pill + " flex cursor-default items-center gap-1.5 px-2! " + (status.isolated ? "text-fg-soft! " : "") + quiet}>
        <ProviderLogo provider={status.provider} size={11} />{providerTitles[status.provider]} · {status.summary}
      </span>
      <HoverCard {...card} side="top" className="w-[248px]">
        <div className="font-medium text-fg">{providerTitles[status.provider]} · {status.summary}</div>
        <ul className="mt-1.5 space-y-1">{status.details.map((detail) => <li key={detail} className="[overflow-wrap:anywhere]">{detail}</li>)}</ul>
      </HoverCard>
    </>
  );
}

function PromptViewer({ preview, onToast }: { preview: HarnessPreview; onToast: Toast }) {
  const [turn, setTurn] = useState<"fresh" | "resumed">("fresh");
  const text = turn === "fresh" ? preview.renderedFresh : preview.renderedResumed;
  return (
    <div className="mt-3 space-y-2">
      <div className="flex items-center justify-between">
        <Segmented label="미리볼 턴" options={[["fresh", "첫 턴"], ["resumed", "이어쓰기"]]} value={turn} change={setTurn} />
        <CopyButton key={turn} label="프롬프트 복사" value={text} onToast={onToast} />
      </div>
      <pre data-harness-rendered className={viewer} tabIndex={0} aria-label="실제 프롬프트">{text || "전달할 내용이 없습니다."}</pre>
    </div>
  );
}

function LayerRow({ layer, open, onToggle, state, control, children }: {
  layer: HarnessLayer; open: boolean; onToggle: () => void; state?: string; control?: ReactNode; children: ReactNode;
}) {
  return (
    <div data-layer={layer.id}>
      <div className="relative flex items-center gap-3 px-4 py-2.5">
        <button type="button" className={rowButton} aria-expanded={open} aria-label={layer.title + " 내용 보기"} onClick={onToggle} />
        <div className="pointer-events-none relative min-w-0 flex-1">
          <div className="flex items-center gap-1.5">
            <span className={title + " truncate"}>{layer.title}</span>
            <span className={pill}>{deliveries[layer.delivery]}</span>
            {state && <span className={pill}>{state}</span>}
          </div>
          <p className={muted + " truncate"} title={layer.description}>{layer.description}</p>
        </div>
        <span className={pill + " pointer-events-none relative tabular-nums " + (layer.enabled ? "" : "opacity-50")}>
          {layer.content ? `~${num(layer.estTokens)} 토큰` : "없음"}
        </span>
        <span className="relative flex w-8 shrink-0 justify-end">{control}</span>
        <ChevronRight size={14} aria-hidden className={"pointer-events-none relative shrink-0 text-fg-faint transition-transform " + (open ? "rotate-90" : "")} />
      </div>
      {open && <div className="px-4 pb-3.5">{children}</div>}
    </div>
  );
}

/** Edits a prompt. With a `fallback`, saving that text or nothing goes back to the default. */
function PromptEditor({ label, value, fallback, placeholder, disabled, onSave }: {
  label: string; value: string; fallback?: string; placeholder?: string; disabled: boolean; onSave: (text: string) => Promise<boolean>;
}) {
  const [draft, setDraft] = useState<string>();
  const text = draft ?? value;
  const dirty = text.trim() !== value.trim();
  const commit = async (next: string) => {
    if (!disabled && await onSave(next === fallback?.trim() ? "" : next)) setDraft(undefined);
  };
  return (
    <form onSubmit={(event) => { event.preventDefault(); if (dirty) void commit(text.trim()); }}>
      <textarea rows={fallback === undefined ? 4 : 8} aria-label={label} placeholder={placeholder ?? fallback} maxLength={MAX_PROMPT} value={text}
        className={field + " scroll-thin block h-auto! w-full resize-y py-2 leading-[19px]"} onChange={(event) => setDraft(event.target.value)} />
      <div className="mt-2 flex items-center gap-2">
        <span className="mr-auto text-[11.5px] text-fg-muted tabular-nums">
          {num(text.length)} / {num(MAX_PROMPT)}자 · ~{num(estimateTokens(text))} 토큰
        </span>
        {fallback !== undefined && (
          <button type="button" className={button + " btn-ghost"} disabled={disabled || text.trim() === fallback.trim()}
            onClick={() => value.trim() === fallback.trim() ? setDraft(undefined) : void commit("")}>기본값 복원</button>
        )}
        {fallback === undefined && dirty && <button type="button" className={button + " btn-ghost"} onClick={() => setDraft(undefined)}>되돌리기</button>}
        <button className={button + (dirty ? " btn-primary" : "")} disabled={!dirty || disabled}>저장</button>
      </div>
    </form>
  );
}
