import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  Bot, ChevronDown, FileJson, Folder, FolderOpen, Images, Info, Keyboard,
  KeyRound, RefreshCw, SlidersHorizontal, Terminal, X,
} from "lucide-react";
import { api, errorText, isTauri, pickFolder } from "../api";
import type { AppSettings, SettingsUpdate } from "../types";
import { ModalSurface } from "./ModalSurface";

interface Props {
  settings: AppSettings | null;
  onChange: (s: AppSettings) => void;
  onClose: () => void;
  onToast: (msg: string, kind?: "info" | "error") => void;
}

const categories = [
  ["일반", SlidersHorizontal], ["에이전트", Bot], ["이미지 API", KeyRound], ["단축키", Keyboard],
] as const;
type Category = (typeof categories)[number][0];
const effortNames: Record<string, string> = {
  low: "낮음", medium: "보통", high: "높음", xhigh: "매우 높음", max: "최대", ultra: "최상",
};
const policies = [
  ["read-only", "읽기 전용", "파일을 읽고 내용을 확인할 수 있습니다."],
  ["workspace-write", "워크스페이스", "작업 공간 안에서 파일을 읽고 수정할 수 있습니다."],
  ["full-access", "전체 허용", "작업 공간 밖의 파일 수정과 명령 실행도 허용합니다."],
] as const;
const folders = [
  [Images, "assets/", "캔버스에 추가한 이미지와 영상"],
  [Folder, "scratch/", "에이전트의 임시 작업 파일"],
  [FileJson, "board.json", "로컬 보드의 배치와 메모"],
] as const;
const shortcuts = [
  ["캔버스", [
    ["캔버스 이동", "Space", "드래그"], ["다중 선택", "Shift", "드래그"],
    ["전체 맞춤", "F"], ["메모 추가", "T"], ["크게 보기", "Space"],
    ["이미지 붙여넣기", "Ctrl", "V"], ["선택 삭제", "Delete"],
  ]],
  ["에이전트", [
    ["메시지 전송", "Enter"], ["줄바꿈", "Shift", "Enter"], ["모달 닫기 · 선택 해제", "Esc"],
  ]],
] as const;

const row = "flex items-center justify-between gap-4 px-4 py-3.5";
const label = "text-[13.5px] font-medium text-fg";
const muted = "text-[12px] leading-5 text-fg-muted";
const field = "h-8 min-w-0 rounded-[8px] border-[0.5px] border-line-2 bg-sheet px-2.5 text-[12px] text-fg hover:border-line-3";
const button = "btn h-8 shrink-0 rounded-[8px] text-[12px]";
const primary = (enabled: boolean) => enabled ? button + " btn-primary" : button;
const keycap = "rounded-[5px] border-[0.5px] border-line-2 bg-layer-1 px-1.5 py-0.5 font-mono text-[11.5px] text-fg-soft";

export function SettingsModal({ settings, onChange, onClose, onToast }: Props) {
  const [category, setCategory] = useState<Category>("일반");
  const [rootDraft, setRootDraft] = useState<string>();
  const [pathDraft, setPathDraft] = useState<string>();
  const [busy, setBusy] = useState<"refresh" | "save" | null>("refresh");
  const [refreshId, setRefreshId] = useState(0);
  const [editing, setEditing] = useState<string | null>(null);
  const locked = busy !== null;
  const root = rootDraft ?? settings?.spacesRoot ?? "";
  const path = pathDraft ?? settings?.codexPath ?? "";
  const connected = settings?.codexAvailable;
  const status = !settings ? "상태 확인 필요" : connected ? "연결됨" : "미감지";

  useEffect(() => {
    let active = true;
    api.getSettings().then(
      (s) => { if (active) onChange(s); },
      (err) => { if (active) onToast(`설정을 불러오지 못했습니다: ${errorText(err)}`, "error"); },
    ).finally(() => { if (active) setBusy(null); });
    return () => { active = false; };
    // Refresh only on open or explicit retry, independent of parent renders.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [refreshId]);

  function refresh() {
    setBusy("refresh");
    setRefreshId((id) => id + 1);
  }

  async function save(update: SettingsUpdate, message?: string) {
    if (locked) return false;
    setBusy("save");
    try {
      onChange(await api.updateSettings(update));
      if (message) onToast(message);
      return true;
    } catch (err) {
      onToast(update.geminiApiKey !== undefined || update.openaiApiKey !== undefined
        ? "API 키를 변경하지 못했습니다."
        : `설정을 저장하지 못했습니다: ${errorText(err)}`, "error");
      return false;
    } finally {
      setBusy(null);
    }
  }

  async function browse() {
    try {
      const dir = await pickFolder("Space 기본 폴더");
      if (dir) setRootDraft(dir);
    } catch (err) {
      onToast(errorText(err), "error");
    }
  }

  const retry = (
    <button className={button} disabled={locked} onClick={refresh}>
      <RefreshCw size={13} className={busy === "refresh" ? "animate-spin" : ""} /> 다시 확인
    </button>
  );

  return (
    <ModalSurface
      aria-label="설정"
      onCancel={(event) => {
        event.preventDefault();
        if (editing) setEditing(null);
        else onClose();
      }}
      className="fixed inset-0 z-[70] flex items-center justify-center bg-black/50"
      onPointerDown={(event) => event.target === event.currentTarget && onClose()}
    >
      <div className="pop-in grid h-[min(620px,calc(100vh-48px))] w-[min(860px,calc(100vw-32px))] grid-cols-[216px_minmax(0,1fr)] grid-rows-[minmax(0,1fr)] overflow-hidden rounded-[14px] border-[0.5px] border-line-2 bg-sheet break-keep shadow-[0_20px_48px_rgb(0_0_0/55%),0_2px_8px_rgb(0_0_0/30%)] max-sm:grid-cols-[52px_minmax(0,1fr)]">
        <nav aria-label="설정 카테고리" className="scroll-thin flex flex-col gap-0.5 overflow-y-auto border-r border-line bg-band p-3.5 max-sm:px-2">
          <div className="px-2.5 pt-1 pb-3 text-[13px] font-medium text-fg-muted max-sm:sr-only">설정</div>
          {categories.map(([name, Icon]) => (
            <button
              key={name}
              aria-current={category === name ? "page" : undefined}
              title={name}
              onClick={() => { setEditing(null); setCategory(name); }}
              className={`flex h-8 shrink-0 items-center gap-2.5 rounded-[8px] px-2.5 text-[13px] transition-colors max-sm:justify-center max-sm:px-0 ${
                category === name ? "bg-white/[0.09] font-medium text-fg" : "text-fg-soft hover:bg-white/[0.05] hover:text-fg"
              }`}
            >
              <Icon size={16} /><span className="max-sm:sr-only">{name}</span>
            </button>
          ))}
          <div className="mt-auto border-t border-line px-2.5 pt-3 text-[11.5px] text-fg-muted max-sm:px-0">
            <div className="mb-1 font-medium text-fg-soft max-sm:hidden">Sietch</div>
            <div className="flex items-center gap-1.5 max-sm:justify-center" title={`Codex ${status}`}>
              <Dot active={connected} />
              <span className="shrink-0 max-sm:sr-only">Codex {status}</span>
              {connected && <span title={settings.codexVersion ?? ""} className="truncate max-sm:hidden">{settings.codexVersion}</span>}
            </div>
          </div>
        </nav>
        <div className="flex min-h-0 min-w-0 flex-col bg-sheet">
          <header className="flex h-[56px] shrink-0 items-center justify-between border-b border-line px-8 max-sm:px-4">
            <h2 className="text-[15px] font-semibold text-fg">{category}</h2>
            <div className="flex items-center gap-1.5">
              <kbd className={keycap}>Esc</kbd>
              <button className="icon-btn" title="닫기 (Esc)" aria-label="닫기" onClick={onClose}><X size={16} /></button>
            </div>
          </header>
          <div key={category} className="scroll-thin @container flex-1 space-y-6 overflow-y-auto px-8 py-6 max-sm:px-4">
            {!settings && category !== "단축키" && (
              <Card><div className={row}>{locked ? "설정을 불러오는 중…" : "설정을 불러오지 못했습니다."}{retry}</div></Card>
            )}
            {settings && category === "일반" && (
              <>
                <Card title="저장 공간">
                  <PathRow title="Space 기본 폴더" description="새 Space를 저장할 위치입니다." value={root}
                    disabled={locked} dirty={!!root.trim() && root.trim() !== settings.spacesRoot}
                    onChange={setRootDraft} onSave={async () => {
                      if (await save({ spacesRoot: root.trim() }, "기본 폴더를 저장했습니다")) setRootDraft(undefined);
                    }}>
                    <button type="button" className={button} disabled={!isTauri || locked} onClick={browse}>
                      <FolderOpen size={14} /> 찾아보기
                    </button>
                  </PathRow>
                </Card>
                <Card title="작업 공간 구조">
                  {folders.map(([Icon, name, description]) => (
                    <div key={name} className={row + " @max-[340px]:flex-col @max-[340px]:items-start @max-[340px]:gap-1"}>
                      <span className="flex items-center gap-2.5 font-mono text-[13px] text-fg">
                        <Icon size={15} className="text-fg-muted" />{name}
                      </span>
                      <span className={muted}>{description}</span>
                    </div>
                  ))}
                </Card>
              </>
            )}
            {settings && category === "에이전트" && (
              <>
                <Card>
                  <div className={row + " flex-wrap"}>
                    <div className="flex items-center gap-3">
                      <span className="grid size-[36px] shrink-0 place-items-center rounded-[8px] bg-layer-1"><Terminal size={19} /></span>
                      <div>
                        <div className={label}>Codex CLI</div>
                        <div role="status" className={muted + " flex items-center gap-1.5"}>
                          <Dot active={connected} />
                          {connected ? [status, settings.codexVersion].filter(Boolean).join(" · ") : "미감지 · Codex CLI를 설치하거나 경로를 지정하세요."}
                        </div>
                      </div>
                    </div>
                    {retry}
                  </div>
                </Card>
                <Defaults settings={settings} disabled={locked} save={save} />
                <Card title="고급 경로">
                  <PathRow title="Codex 실행 파일 경로" description="비워두면 PATH에서 자동 감지합니다."
                    value={path} disabled={locked} dirty={path.trim() !== settings.codexPath} onChange={setPathDraft}
                    onSave={async () => {
                      if (await save({ codexPath: path.trim() }, "실행 파일 경로를 저장했습니다")) setPathDraft(undefined);
                    }} />
                </Card>
              </>
            )}
            {settings && category === "이미지 API" && (
              <>
                <div className="flex gap-2.5 rounded-[10px] border border-line bg-band px-4 py-3 text-[12px] leading-relaxed text-fg-soft">
                  <Info size={15} className="mt-0.5 shrink-0 text-fg-muted" />
                  <div>
                    API 키는 로컬 <code className="break-all">~/.sietch/secrets.json</code>에만 저장되며 원문은 다시 표시되지 않습니다.
                    <p className="mt-1 text-fg-muted">클라우드 이미지 빠른 생성과 에이전트의 <code>/generate</code>에 선택적으로 사용됩니다.</p>
                  </div>
                </div>
                <Card title="연결된 프로바이더">
                  {([
                    ["Google Gemini", "Nano Banana 3", "geminiApiKey", settings.geminiApiKeyConfigured, settings.geminiApiKeyHint],
                    ["OpenAI", "GPT Image 2.6 Flare / Sunburst", "openaiApiKey", settings.openaiApiKeyConfigured, settings.openaiApiKeyHint],
                  ] as const).map(([name, model, key, configured, hint]) => (
                    <Provider key={key} name={name} model={model} configured={configured} hint={hint}
                      disabled={locked} open={editing === key} toggle={() => setEditing(editing === key ? null : key)}
                      commit={async (value) => {
                        if (await save({ [key]: value }, `${name} API 키를 ${value ? "저장" : "삭제"}했습니다`)) setEditing(null);
                      }} />
                  ))}
                </Card>
              </>
            )}
            {category === "단축키" && shortcuts.map(([title, actions]) => (
              <Card key={title} title={title}>
                {actions.map(([action, ...keys]) => (
                  <div key={action} className={row + " flex-wrap gap-y-2 py-2.5 text-[13px] text-fg-soft"}>
                    {action}
                    <span className="flex items-center gap-1.5">
                      {keys.map((key, index) => (
                        <span key={key} className="flex items-center gap-1.5 text-fg-muted">
                          {index > 0 && "+"}<kbd className={keycap}>{key}</kbd>
                        </span>
                      ))}
                    </span>
                  </div>
                ))}
              </Card>
            ))}
          </div>
        </div>
      </div>
    </ModalSurface>
  );
}

function Dot({ active }: { active?: boolean }) {
  return <span aria-hidden className={`size-[6px] shrink-0 rounded-full ${active ? "bg-emerald-400" : "bg-fg-faint"}`} />;
}

function Card({ title, children }: { title?: string; children: ReactNode }) {
  return (
    <section>
      {title && <h3 className="mb-2 px-1 text-[12.5px] font-medium text-fg-muted">{title}</h3>}
      <div className="divide-y divide-line rounded-[12px] border-[0.5px] border-line bg-band/65">{children}</div>
    </section>
  );
}

function PathRow({ title, description, value, dirty, disabled, onChange, onSave, children }: {
  title: string; description: string; value: string; dirty: boolean; disabled: boolean;
  onChange: (value: string) => void; onSave: () => void; children?: ReactNode;
}) {
  return (
    <form className={row + " flex-wrap gap-y-3"} onSubmit={(event) => {
      event.preventDefault();
      if (dirty && !disabled) onSave();
    }}>
      <div>
        <div className={label}>{title}</div>
        <div className={muted}>{description}</div>
      </div>
      <div className="flex min-w-0 flex-[1_1_310px] flex-wrap justify-end gap-2">
        <input className={field + " flex-[1_1_145px] font-mono"} aria-label={title} title={value}
          value={value} placeholder={children ? "폴더 경로" : "PATH 자동 감지"} disabled={disabled} spellCheck={false}
          onChange={(event) => onChange(event.target.value)} />
        {children}
        {(dirty || children) && <button className={primary(dirty)} disabled={!dirty || disabled}>저장</button>}
      </div>
    </form>
  );
}

function Defaults({ settings, disabled, save }: {
  settings: AppSettings; disabled: boolean; save: (update: SettingsUpdate) => void;
}) {
  const { codexModels, codexModel, codexReasoningEffort, codexAccessMode } = settings;
  const model = codexModels.find((option) => option.slug === codexModel) ?? codexModels[0];
  const efforts = model?.reasoningEfforts ?? [];
  const effort = efforts.includes(codexReasoningEffort) ? codexReasoningEffort : model?.defaultReasoningEffort;

  function changeModel(slug: string) {
    const next = codexModels.find((option) => option.slug === slug);
    if (!next) return;
    const allowed = next.reasoningEfforts;
    const update: SettingsUpdate = { codexModel: slug };
    if (!allowed.includes(codexReasoningEffort)) {
      update.codexReasoningEffort = allowed.includes(next.defaultReasoningEffort)
        ? next.defaultReasoningEffort : allowed[0] ?? "";
    }
    save(update);
  }

  return (
    <Card title="실행 기본값">
      <Dropdown title="기본 모델" description={model?.slug ?? "Codex 기본값"}
        disabled={disabled || !model} value={model?.slug ?? ""} onChange={changeModel}>
        {!model && <option value="">자동</option>}
        {codexModels.map(({ slug, displayName }) => (
          <option key={slug} value={slug}>{displayName === slug ? slug : `${displayName} · ${slug}`}</option>
        ))}
      </Dropdown>
      <Dropdown title="기본 추론 강도" description="답변에 들이는 추론량입니다."
        disabled={disabled || !efforts.length} value={effort ?? ""}
        onChange={(codexReasoningEffort) => save({ codexReasoningEffort })}>
        {!efforts.length && <option value="">자동</option>}
        {efforts.map((item) => <option key={item} value={item}>{effortNames[item] ?? item}</option>)}
      </Dropdown>
      <div className="space-y-2 px-4 py-3.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className={label}>기본 접근 권한</span>
          <div role="group" aria-label="기본 접근 권한" className="flex flex-wrap gap-0.5 rounded-[9px] border border-line bg-sheet p-0.5">
            {policies.map(([mode, name]) => (
              <button key={mode} disabled={disabled} aria-pressed={codexAccessMode === mode}
                className="flex-auto rounded-[7px] px-2.5 py-1 text-[12px] text-fg-muted hover:text-fg aria-pressed:bg-layer-1 aria-pressed:font-medium aria-pressed:text-fg aria-pressed:shadow-sm"
                onClick={() => save({ codexAccessMode: mode })}>{name}</button>
            ))}
          </div>
        </div>
        <p className={muted}>{policies.find(([mode]) => mode === codexAccessMode)?.[2]}</p>
      </div>
    </Card>
  );
}

function Dropdown({ title, description, disabled, value, onChange, children }: {
  title: string; description: string; disabled: boolean; value: string;
  onChange: (value: string) => void; children: ReactNode;
}) {
  return (
    <label className={row + " flex-wrap gap-y-2"}>
      <span className="min-w-0">
        <span className={label}>{title}</span>
        <span className={muted + " block truncate"}>{description}</span>
      </span>
      <span className="relative w-[220px] max-w-full">
        <select aria-label={title} className={field + " w-full appearance-none truncate pr-7 [color-scheme:dark]"}
          disabled={disabled} value={value} onChange={(event) => onChange(event.target.value)}>
          {children}
        </select>
        <ChevronDown size={14} className="pointer-events-none absolute top-1/2 right-2.5 -translate-y-1/2 text-fg-muted" />
      </span>
    </label>
  );
}

function Provider({ name, model, configured, hint, disabled, open, toggle, commit }: {
  name: string; model: string; configured: boolean; hint: string | null; disabled: boolean;
  open: boolean; toggle: () => void; commit: (value: string) => void;
}) {
  const trigger = useRef<HTMLButtonElement>(null);
  return (
    <div>
      <button ref={trigger} aria-expanded={open} onClick={toggle} disabled={disabled}
        className={row + " w-full flex-wrap gap-y-2 rounded-[11px] text-left hover:bg-white/[0.035]"}>
        <span>
          <span className={label}>{name}</span>
          <span className={muted + " block"}>{model}</span>
        </span>
        <span className="flex items-center gap-3">
          <span className="flex items-center gap-1.5 rounded-full border border-line bg-sheet px-2 py-1 text-[11.5px] text-fg-soft">
            <Dot active={configured} />{configured ? "설정됨" : "미설정"}
            {configured && hint && <span className="font-mono text-fg-muted">· ****{hint.slice(-4)}</span>}
          </span>
          <ChevronDown size={15} className={`text-fg-muted transition-transform ${open ? "rotate-180" : ""}`} />
        </span>
      </button>
      {open && <KeyEditor name={name} configured={configured} disabled={disabled} commit={commit}
        cancel={() => { toggle(); trigger.current?.focus(); }} />}
    </div>
  );
}

function KeyEditor({ name, configured, disabled, commit, cancel }: {
  name: string; configured: boolean; disabled: boolean; commit: (value: string) => void; cancel: () => void;
}) {
  const [value, setValue] = useState("");
  return (
    <form className="flex flex-wrap items-center justify-end gap-2 px-4 pb-4"
      onKeyDown={(event) => {
        if (event.key === "Escape" && !event.nativeEvent.isComposing) {
          event.preventDefault();
          event.stopPropagation();
          cancel();
        }
      }}
      onSubmit={(event) => {
        event.preventDefault();
        if (!disabled && value.trim()) commit(value.trim());
      }}>
      <input autoFocus type="password" autoComplete="off" className={field + " flex-[1_1_160px] font-mono"}
        aria-label={name + " API 키"} placeholder={configured ? "새 API 키로 교체" : "API 키 입력"}
        value={value} disabled={disabled} onChange={(event) => setValue(event.target.value)} />
      <button className={primary(!!value.trim())} disabled={disabled || !value.trim()}>저장</button>
      {configured && <button type="button" className={button + " hover:text-danger!"} disabled={disabled} onClick={() => commit("")}>삭제</button>}
      <button type="button" className={button + " btn-ghost"} onClick={cancel}>취소</button>
    </form>
  );
}
