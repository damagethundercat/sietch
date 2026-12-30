import { useEffect, useRef, useState } from "react";
import { ChevronRight } from "lucide-react";
import { api, errorText } from "../api";
import { DEFAULT_HARNESS, delegationMode } from "../lib/harness";
import type { AppSettings, DelegationMode, HarnessConfig, HarnessPreview, SettingsUpdate } from "../types";
import { button, CopyButton, field, heading, rows, Segmented, Switch, type Toast } from "./pluginUi";

const MAX_PROMPT = 8000;
const delegations: readonly (readonly [DelegationMode, string])[] = [["off", "끔"], ["available", "필요 시"], ["orchestrator", "항상 분담"]];
const delegationHelp: Record<DelegationMode, string> = {
  off: "에이전트 하나가 모두 처리합니다",
  available: "필요할 때만 다른 에이전트에게 맡깁니다",
  orchestrator: "작업을 항상 여러 에이전트가 나눠 맡습니다",
};

const row = "flex flex-wrap items-center justify-between gap-x-4 gap-y-2 px-4 py-3";
const title = "text-[13px] font-medium text-fg";
const muted = "text-[12px] leading-[18px] text-fg-muted";
const viewer = "scroll-thin max-h-[260px] overflow-auto rounded-[8px] border-[0.5px] border-line bg-sheet px-3 py-2.5 font-mono text-[11.5px] leading-[18px] whitespace-pre-wrap text-fg-soft select-text [overflow-wrap:anywhere]";
const num = (n: number) => n.toLocaleString("ko-KR");

type Save = (update: SettingsUpdate, message?: string) => Promise<boolean>;

/** How agents work in Sietch: the user's own instructions, delegation and compaction. */
export function HarnessSettings({ settings, spaceDir, disabled, save, onToast }: {
  settings: AppSettings; spaceDir?: string; disabled: boolean; save: Save; onToast: Toast;
}) {
  const guard = settings.contextGuard;
  const delegation = delegationMode(settings);
  const harness: HarnessConfig = { ...(settings.harness ?? DEFAULT_HARNESS), delegation, includeSwarm: delegation !== "off" };
  const change = (patch: Partial<HarnessConfig>, message?: string) => save({ harness: { ...harness, ...patch } }, message);

  return (
    <>
      <section aria-label="작업 방식">
        <h3 className={heading + " mb-2 px-1"}>작업 방식</h3>
        <div className={rows}>
          <div className={row}>
            <div className="min-w-0">
              <div className={title}>역할 분담</div>
              <p className={muted}>
                {delegationHelp[delegation]}{delegation !== "off" && !settings.agentProfiles.length && " · 프로필 필요"}
              </p>
            </div>
            <Segmented label="역할 분담" options={delegations} value={delegation} disabled={disabled}
              change={(mode) => { if (mode !== delegation) void change({ delegation: mode, includeSwarm: mode !== "off" }); }} />
          </div>
          <div className={row}>
            <div className="min-w-0">
              <div className={title}>자동 대화 정리</div>
              <p className={muted}>대화가 길어지면 자동으로 압축합니다</p>
            </div>
            <Switch on={guard.enabled} label="자동 대화 정리" disabled={disabled}
              onClick={() => void save({ contextGuard: { ...guard, enabled: !guard.enabled } })} />
          </div>
          {!!harness.corePromptOverride?.trim() && (
            <div className={row}>
              <p className={muted}>기본 지침이 수정되어 있습니다</p>
              <button type="button" className={button} disabled={disabled}
                onClick={() => void change({ corePromptOverride: "" }, "기본 지침을 복원했습니다")}>기본값으로 복원</button>
            </div>
          )}
        </div>
      </section>

      <section aria-label="추가 지침">
        <h3 className={heading + " mb-2 px-1"}>추가 지침</h3>
        <InstructionsEditor value={settings.customHarnessPrompt ?? ""} disabled={disabled}
          onSave={(customHarnessPrompt) => save({ customHarnessPrompt }, "추가 지침을 저장했습니다")} />
        <PromptPreview settings={settings} spaceDir={spaceDir} onToast={onToast} />
      </section>
    </>
  );
}

function InstructionsEditor({ value, disabled, onSave }: {
  value: string; disabled: boolean; onSave: (text: string) => Promise<boolean>;
}) {
  const [draft, setDraft] = useState<string>();
  const text = draft ?? value;
  const dirty = text.trim() !== value.trim();
  return (
    <form onSubmit={async (event) => {
      event.preventDefault();
      if (dirty && !disabled && await onSave(text.trim())) setDraft(undefined);
    }}>
      <textarea rows={4} aria-label="추가 지침" placeholder="예: 결과는 16:9로 만들고 완료 후 한 줄로 요약" maxLength={MAX_PROMPT} value={text}
        className={field + " scroll-thin block h-auto! w-full resize-y py-2 leading-[19px]"} onChange={(event) => setDraft(event.target.value)} />
      {dirty && (
        <div className="mt-2 flex items-center gap-2">
          <span className="mr-auto px-1 text-[11.5px] text-fg-muted tabular-nums">{num(text.length)} / {num(MAX_PROMPT)}자</span>
          <button type="button" className={button + " btn-ghost"} onClick={() => setDraft(undefined)}>되돌리기</button>
          <button className={button + " btn-primary"} disabled={disabled}>저장</button>
        </div>
      )}
    </form>
  );
}

/** Built only when asked for. A change of settings closes it, so it never shows an outdated prompt. */
function PromptPreview({ settings, spaceDir, onToast }: { settings: AppSettings; spaceDir?: string; onToast: Toast }) {
  const [preview, setPreview] = useState<HarnessPreview | null>(null);
  const [loading, setLoading] = useState(false);
  const [turn, setTurn] = useState<"fresh" | "resumed">("fresh");
  const request = useRef(0);

  useEffect(() => () => {
    request.current++;
    setPreview(null);
    setLoading(false);
  }, [settings, spaceDir]);

  async function toggle() {
    if (preview) return setPreview(null);
    const id = ++request.current;
    setLoading(true);
    try {
      const next = await api.previewAgentHarness({ spaceDir, profileId: settings.defaultProfileId || undefined });
      if (id === request.current) setPreview(next);
    } catch (err) {
      if (id === request.current) onToast(`미리보기를 불러오지 못했습니다: ${errorText(err)}`, "error");
    } finally {
      if (id === request.current) setLoading(false);
    }
  }

  const text = preview && (turn === "fresh" ? preview.renderedFresh : preview.renderedResumed);
  return (
    <div className="mt-2 space-y-2">
      <button type="button" className={button} disabled={loading} aria-busy={loading} aria-expanded={!!preview} onClick={() => void toggle()}>
        <ChevronRight size={13} className={"transition-transform " + (preview ? "rotate-90" : "")} /> 프롬프트 미리보기
      </button>
      {text !== null && (
        <>
          <div className="flex items-center justify-between">
            <Segmented label="미리볼 턴" options={[["fresh", "첫 턴"], ["resumed", "이어쓰기"]]} value={turn} change={setTurn} />
            <CopyButton key={turn} label="프롬프트 복사" value={text} onToast={onToast} />
          </div>
          <pre data-harness-rendered className={viewer} tabIndex={0} aria-label="프롬프트 미리보기">{text || "전달할 내용이 없습니다."}</pre>
        </>
      )}
    </div>
  );
}
