import { useEffect, useRef, useState } from "react";
import { ArrowLeft, ChevronRight, Ellipsis, RefreshCw } from "lucide-react";
import { api, errorText } from "../api";
import { setWidgetHidden, useHiddenWidgets } from "../lib/prefs";
import type { MediaKind, PluginCardRendererMatch, PluginComposerControlKind, PluginHookEvent, PluginInfo, PluginSlashCommandMode, PluginWidgetSpec } from "../types";
import { Menu } from "./AgentControls";
import { SchemaFields, schemaDefaults, schemaDiffers, schemaValid, schemaValues, type Values } from "./pluginSchema";
import { alert, button, CopyButton, EnabledSwitch, heading, iconButton, InfoRow, linkButton, pill, PluginAvatar, rows, statuses, Switch, type Run, type Toast } from "./pluginUi";

const MEDIA: Record<MediaKind, string> = { image: "이미지", video: "영상", audio: "오디오", mask: "마스크" };
const SLASH_MODES: Record<PluginSlashCommandMode, string> = { prompt: "프롬프트", action: "작업 실행", panel: "패널 열기" };
const CONTROLS: Record<PluginComposerControlKind, string> = { toggle: "켜기/끄기", select: "선택", action: "실행" };
const HOOKS: Record<PluginHookEvent, string> = { beforeCommit: "캔버스 등록 전", afterGenerate: "생성 완료 후", onSelectionChange: "선택 변경 시" };

/** Which cards a renderer draws. */
const matchText = (m: PluginCardRendererMatch) => [
  m.mediaKinds?.map(kind => MEDIA[kind]), m.mimeTypes, m.extensions?.map(ext => "." + ext), m.recipePluginIds, m.recipeMethods,
].filter(list => list?.length).map(list => list!.join(", ")).join(" · ");

export function PluginDetailView({ plugin: p, managed, busy, error, run, onToast, onBack, update, updateVersion, updating, updateError, draft, setDraft }: {
  plugin: PluginInfo;
  /** Uninstalling also deletes the files. */
  managed: boolean;
  busy: boolean;
  /** Failure of the last action. */
  error: string;
  run: Run;
  onToast: Toast;
  onBack: () => void;
  /** Present when the marketplace has a newer version. */
  update?: () => void;
  updateVersion?: string;
  /** Stage of a running update. */
  updating?: string;
  updateError?: string;
  draft: Values;
  setDraft: (draft: Values) => void;
}) {
  const [removing, setRemoving] = useState(false);
  const backButton = useRef<HTMLButtonElement>(null);
  useEffect(() => backButton.current?.focus({ preventScroll: true }), []);
  const locked = busy || !!updating;
  const diagnosed = useRef(false);
  useEffect(() => {
    if (diagnosed.current || !p.enabled || p.status !== "running" || p.doctor.some(check => check.name === "ui-only")) return;
    diagnosed.current = true;
    void api.diagnosePlugin(p.id).catch(() => {});
  }, [p.id, p.enabled, p.status, p.doctor]);
  const reload = () => void run(() => api.reloadPlugin(p.id));
  const diagnose = () => void run(() => api.diagnosePlugin(p.id));

  return <div className="min-w-0 space-y-6">
    <div className="space-y-3">
      <button ref={backButton} className={linkButton + " -ml-1 px-1"} onClick={onBack}><ArrowLeft size={13} />플러그인으로 돌아가기</button>
      <div className="flex items-center gap-3">
        <PluginAvatar name={p.name} large />
        <div className="min-w-0 flex-1">
          <h3 className="truncate text-[15px] font-medium text-fg">{p.name}</h3>
          <p className="text-[12px] leading-[18px] text-fg-muted [overflow-wrap:anywhere]" aria-live="polite">
            {[p.id, "v" + p.version, updating ?? statuses[p.status], !updating && update && `v${updateVersion} 업데이트 가능`].filter(Boolean).join(" · ")}
          </p>
        </div>
        <EnabledSwitch plugin={p} busy={locked} run={run} />
        <Menu below align="right" title={p.name + " 작업"} className={iconButton} trigger={<Ellipsis size={16} />}>
          <button type="button" className="menu-item disabled:opacity-40" disabled={locked} onClick={reload}>다시 불러오기</button>
          {update && <button type="button" className="menu-item disabled:opacity-40" disabled={locked} onClick={update}>업데이트</button>}
          <div className="menu-sep" />
          <button type="button" className="menu-item disabled:opacity-40" disabled={locked} onClick={() => setRemoving(true)}>제거</button>
        </Menu>
      </div>
      {removing && <div role="group" aria-label="제거 확인" className={alert + " flex flex-wrap items-center justify-end gap-2"}>
        <span className="flex-[1_1_220px]">{managed ? "플러그인과 내려받은 파일을 삭제할까요?" : "등록만 해제하고 로컬 파일은 그대로 둡니다. 제거할까요?"}</span>
        <button autoFocus className={button} disabled={locked} onClick={() => setRemoving(false)}>취소</button>
        <button className={button + " text-danger!"} disabled={locked} onClick={() => void run(async () => {
          await api.uninstallMarketplacePlugin(p.id);
          setDraft({});
          onBack();
          onToast(`${p.name} 플러그인을 제거했습니다.`);
        })}>제거</button>
      </div>}
      {p.description && <p className="text-[12.5px] leading-[19px] text-fg-muted [overflow-wrap:anywhere]">{p.description}</p>}
      {p.error && <p role="alert" className={alert}><span className="text-danger">오류</span> · {p.error}</p>}
      {updateError && <p role="alert" className={alert}><span className="text-danger">업데이트 실패</span> · {updateError}</p>}
      {error && error !== p.error && <p role="alert" className={alert}>{error}</p>}
    </div>

    {p.settingsSchema.length > 0 && <SettingsSection plugin={p} locked={locked} run={run} onToast={onToast} draft={draft} setDraft={setDraft} />}
    {!!p.widgets?.length && <WidgetSection widgets={p.widgets} />}
    {p.doctor.length > 0 && <DoctorSection plugin={p} busy={busy} locked={locked} diagnose={diagnose} />}

    <section>
      <h4 className={heading + " mb-2"}>제공 기능 및 정보</h4>
      <div className={rows}>
        <Chips label="생성기" items={p.generators.map(g => ({ id: g.modelId, label: g.label, title: g.description }))} />
        <Chips label="에이전트 도구" items={p.actions.map(a => ({ id: a.id, label: a.label, title: a.description }))} />
        <Chips label="패널" items={p.panels.map(panel => ({ id: panel.id, label: panel.title }))} />
        <Chips label="카드 화면" items={(p.cardRenderers ?? []).map(r => ({
          id: r.id, label: `${r.title} · ${matchText(r.match)}`, title: `우선순위 ${r.priority ?? 0}${r.interactive ? " · 카드 조작 가능" : ""}` }))} />
        <Chips label="슬래시 명령" items={(p.slashCommands ?? []).map(c => ({
          id: c.id, label: `/${c.name} · ${c.label}`, title: [SLASH_MODES[c.mode], c.description].filter(Boolean).join(" · ") }))} />
        <Chips label="입력창 도구" items={(p.composerControls ?? []).map(c => ({
          id: c.id, label: `${c.label} · ${CONTROLS[c.kind]}`, title: c.tooltip }))} />
        <Chips label="자동 훅" items={(p.hooks ?? []).map(h => ({
          id: h.id, label: `${HOOKS[h.event]} · ${h.action}`,
          title: [h.mediaKinds?.map(kind => MEDIA[kind]).join(", "), h.timeoutMs && `제한 시간 ${h.timeoutMs}ms`].filter(Boolean).join(" · ") }))} />
        <InfoRow label="경로">
          <span className="min-w-0 flex-1 font-mono text-[11.5px] leading-[18px] text-fg-muted select-text [overflow-wrap:anywhere]">{p.path}</span>
          <CopyButton label="경로 복사" value={p.path} onToast={onToast} />
        </InfoRow>
      </div>
    </section>

    <LogSection id={p.id} onToast={onToast} />
  </div>;
}

function SettingsSection({ plugin: p, locked, run, onToast, draft, setDraft }: {
  plugin: PluginInfo;
  locked: boolean;
  run: Run;
  onToast: Toast;
  draft: Values;
  setDraft: (draft: Values) => void;
}) {
  const schema = p.settingsSchema;
  const saved = schemaValues(schema, p.config);
  const values = { ...saved, ...draft };
  const dirty = schemaDiffers(schema, values, saved);
  // What is shown can also differ from the config itself, e.g. when a saved option no longer exists. That is savable too.
  const configured = Object.fromEntries(schema.map(f => {
    const raw = p.config[f.key];
    return [f.key, raw == null || ((f.kind === "path" || f.kind === "folder") && raw === "") ? f.defaultValue : raw];
  }));
  const unsaved = dirty || schemaDiffers(schema, values, configured);
  const savable = unsaved && schemaValid(schema, values);
  return <section>
    <h4 className={heading + " mb-2"}>설정</h4>
    <fieldset disabled={locked} className="min-w-0 space-y-3">
      <div className={rows}>
        <SchemaFields schema={schema} values={values} rowClassName="px-4 py-3.5" change={(key, v) => setDraft({ ...draft, [key]: v })} />
        <div className="flex items-center justify-between gap-6 px-4 py-3.5">
          <div className="min-w-0">
            <div className="text-[13px] font-medium text-fg">기본값 복원</div>
            <p className="mt-0.5 leading-[18px] text-fg-muted">플러그인 설정을 기본값으로 되돌립니다</p>
          </div>
          <button type="button" className={button} disabled={!schemaDiffers(schema, values, schemaDefaults(schema))}
            onClick={() => setDraft(schemaDefaults(schema))}>초기화</button>
        </div>
      </div>
      <div className="flex min-h-8 flex-wrap items-center justify-end gap-2">
        {unsaved && <span role="status" className="mr-auto px-1 text-[12px] text-fg-muted">저장하지 않은 변경 사항이 있습니다</span>}
        {dirty && <button type="button" className={button} onClick={() => setDraft({})}>되돌리기</button>}
        <button type="button" className={button + (savable ? " btn-primary" : "")} disabled={!savable} onClick={() => void run(async () => {
          // Every key is written, so a stale value that is no longer shown is dropped from the config.
          await api.updatePluginConfig(p.id, { ...p.config, ...Object.fromEntries(schema.map(f => [f.key, values[f.key]])) });
          setDraft({});
          onToast("설정을 저장하고 적용했습니다.");
        })}>설정 저장 및 적용</button>
      </div>
    </fieldset>
  </section>;
}

function WidgetSection({ widgets }: { widgets: PluginWidgetSpec[] }) {
  const hidden = useHiddenWidgets();
  return <section>
    <h4 className={heading + " mb-2"}>상단바 위젯</h4>
    <ul className={rows}>
      {widgets.map(w => {
        const visible = !hidden.has(w.id);
        return <li key={w.id} className="flex items-center gap-3 px-4 py-3">
          <span className="min-w-0 flex-1 truncate text-fg">{w.title}</span>
          <span className="shrink-0 text-fg-muted">{w.slot === "topbar-left" ? "상단 좌측" : "상단 우측"}</span>
          <Switch on={visible} label={w.title + " 표시"} title={visible ? "숨기기" : "표시"} onClick={() => setWidgetHidden(w.id, visible)} />
        </li>;
      })}
    </ul>
  </section>;
}

function DoctorSection({ plugin: p, busy, locked, diagnose }: { plugin: PluginInfo; busy: boolean; locked: boolean; diagnose: () => void }) {
  const failing = p.doctor.filter(d => !d.ok).length;
  return <section>
    <div className="mb-2 flex items-center gap-2">
      <h4 className={heading}>환경 진단</h4>
      <span className={pill}>{failing ? `확인 필요 ${failing}건` : `정상 ${p.doctor.length}/${p.doctor.length}`}</span>
      <button className={linkButton + " ml-auto px-1 disabled:opacity-45"} disabled={locked} onClick={diagnose}>
        <RefreshCw size={12} className={busy ? "animate-spin motion-reduce:animate-none" : ""} />다시 진단
      </button>
    </div>
    <ul className={rows}>
      {p.doctor.map((d, i) => <li key={i} className="flex flex-wrap items-baseline gap-x-4 gap-y-1 px-4 py-2.5">
        <span className="flex min-w-0 flex-[0_1_180px] items-baseline gap-2 text-fg [overflow-wrap:anywhere]">
          <span className={"size-1.5 shrink-0 -translate-y-px rounded-full " + (d.ok ? "bg-fg-faint" : "bg-danger")} />
          <span><span className="sr-only">{d.ok ? "정상" : "확인 필요"} · </span>{d.name}</span>
        </span>
        <span className="min-w-0 flex-[1_1_220px] leading-[18px] text-fg-muted select-text [overflow-wrap:anywhere]">{d.detail}</span>
      </li>)}
    </ul>
  </section>;
}

function Chips({ label, items }: { label: string; items: { id: string; label: string; title?: string }[] }) {
  if (!items.length) return null;
  return <InfoRow label={label}>
    <span className="flex min-w-0 flex-1 flex-wrap gap-1.5">
      {items.map(item => <span key={item.id} title={item.title}
        className="rounded-[6px] bg-base px-2 leading-[20px] text-fg-soft [overflow-wrap:anywhere]">{item.label}</span>)}
    </span>
  </InfoRow>;
}

function LogSection({ id, onToast }: { id: string; onToast: Toast }) {
  const [open, setOpen] = useState(false);
  const [lines, setLines] = useState<string[]>();
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const load = async () => {
    setLoading(true);
    setError("");
    try { setLines(await api.getPluginLogs(id)); }
    catch (err) { setError(errorText(err)); }
    finally { setLoading(false); }
  };
  const text = lines?.join("\n") ?? "";
  return <section>
    <div className="flex h-7 items-center gap-1">
      <button className={linkButton + " -ml-1 px-1 font-medium"} aria-expanded={open} onClick={() => { setOpen(!open); if (!open) void load(); }}>
        <ChevronRight size={13} className={"transition-transform " + (open ? "rotate-90" : "")} />로그
      </button>
      {open && <div className="ml-auto flex items-center gap-1">
        <button className={iconButton + " h-6! w-6!"} title="로그 새로고침" aria-label="로그 새로고침" disabled={loading} onClick={() => void load()}>
          <RefreshCw size={12} className={loading ? "animate-spin motion-reduce:animate-none" : ""} />
        </button>
        {text && <CopyButton label="로그 복사" value={text} onToast={onToast} />}
      </div>}
    </div>
    {open && (error ? <p role="alert" className={alert + " mt-2"}>{error}</p>
      : <pre className="scroll-thin mt-2 max-h-64 overflow-auto rounded-[12px] border-[0.5px] border-line bg-band/65 px-4 py-3 font-mono text-[11.5px] leading-[18px] whitespace-pre-wrap text-fg-soft select-text [overflow-wrap:anywhere]">
        {lines ? text || "기록이 없습니다." : "불러오는 중…"}
      </pre>)}
  </section>;
}
