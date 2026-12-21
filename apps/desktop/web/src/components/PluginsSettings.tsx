import { useState } from "react";
import { FolderOpen, RefreshCw, X } from "lucide-react";
import { api, errorText, isTauri, pickFile, pickFolder } from "../api";
import type { PluginFieldSchema, PluginInfo, RecipeLora } from "../types";
import { Picker } from "./AgentControls";

type Values = Record<string, unknown>;
const field = "h-8 min-w-0 rounded-[8px] border-[0.5px] border-line-2 bg-sheet px-2 text-[12px] text-fg outline-none! focus:border-line-3";
const button = "btn h-8 shrink-0 rounded-[8px] text-[12px]";
const card = "divide-y divide-line rounded-[12px] border-[0.5px] border-line bg-band/65 text-[12px] text-fg-soft";
const statuses = { idle: "대기 중", running: "실행 중", disabled: "비활성", unsupported: "미지원 OS", error: "오류", stopped: "중지" };

export function schemaValues(schema: PluginFieldSchema[], saved: Values): Values {
  const result: Values = {};
  for (const f of schema) {
    const raw = saved[f.key];
    let v = (raw === undefined || raw === null || ((f.kind === "path" || f.kind === "folder") && raw === ""))
      ? f.defaultValue
      : raw;
    if (f.kind === "boolean") v = v === true;
    if (f.kind === "select" && !f.options?.some(o => o.value === v))
      v = f.options?.find(o => o.value === f.defaultValue)?.value ?? (f.required ? f.options?.[0]?.value : undefined);
    if (f.kind === "loras") v = Array.isArray(v) ? v.filter(l => l && Number.isFinite(l.strength) && f.options?.some(o => o.value === l.name)) : [];
    if (v != null) result[f.key] = v;
  }
  return result;
}

export function schemaValid(schema: PluginFieldSchema[], values: Values) {
  return schema.every(f => {
    const v = values[f.key];
    if (v == null || String(v).trim() === "") return !f.required;
    if (f.kind === "loras") return Array.isArray(v) && v.every(l => Number.isFinite(l.strength));
    if (f.kind !== "number") return true;
    if (typeof v !== "number" || !Number.isFinite(v) || v < (f.min ?? -Infinity) || v > (f.max ?? Infinity)) return false;
    const steps = (v - (f.min ?? 0)) / (f.step || 1);
    return !f.step || Math.abs(Math.round(steps) - steps) < 1e-7;
  });
}

export function SchemaFields({ schema, values, change }: {
  schema: PluginFieldSchema[];
  values: Values;
  change: (key: string, value: unknown) => void;
}) {
  const [error, setError] = useState("");
  return <>
    {schema.map(f => {
      const value = values[f.key];
      const set = (v: unknown) => change(f.key, v);
      const options = (f.options ?? []).map(o => ({ ...o, desc: o.hint }));
      const loras: RecipeLora[] = Array.isArray(value) ? value : [];
      const remaining = options.filter(o => !loras.some(l => l.name === o.value));
      const numeric = f.kind === "number";
      const browse = async () => {
        setError("");
        try {
          const path = await (f.kind === "folder" ? pickFolder : pickFile)(f.label);
          if (path) set(path);
        } catch (err) { setError(errorText(err)); }
      };
      return <div key={f.key} className="space-y-1 py-1 text-[12px] text-fg-soft">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className={(f.kind === "path" || f.kind === "folder") ? "w-48 shrink-0 break-keep" : "break-all"}>{f.label}{f.required && " *"}</span>
          {f.kind === "boolean" ?
            <button role="switch" aria-label={f.label} aria-checked={!!value} onClick={() => set(!value)}
              className="btn h-7 rounded-full px-3 aria-checked:bg-layer-1 aria-checked:text-fg">{value ? "켜짐" : "꺼짐"}</button>
          : f.kind === "select" ?
            options.length ? <Picker title={f.label} options={f.required || options.some(o => !o.value) ? options :
              [{ label: "기본값", value: "" }, ...options]} value={String(value ?? "")}
              change={v => set(v === "" && !options.some(o => !o.value) ? f.defaultValue : v)} />
              : <span className="text-fg-muted">선택할 항목이 없습니다</span>
          : f.kind === "loras" ?
            remaining.length ? <Picker title="LoRA 추가" value="" options={[{ label: "LoRA 추가", value: "" }, ...remaining]}
              change={name => { if (name) set([...loras, { name, strength: 1 }]); }} />
            : <span className="text-fg-muted">{options.length ? "모두 추가됨" : "사용 가능한 LoRA가 없습니다"}</span>
          : <div className={"flex min-w-0 gap-1 " + (numeric ? "w-24" : "flex-[1_1_180px]")}>
              <input className={field + " w-full"} type={numeric ? "number" : "text"} aria-label={f.label}
                min={f.min} max={f.max} step={f.step ?? "any"} placeholder={f.placeholder} required={f.required}
                value={String(value ?? "")} onChange={e => set(numeric ? (e.target.value === "" ? undefined : e.target.valueAsNumber) : e.target.value)} />
              {isTauri && (f.kind === "folder" || f.kind === "path") &&
                <button className="icon-btn shrink-0" title={f.kind === "folder" ? "폴더 선택" : "파일 선택"} onClick={browse}><FolderOpen size={15} /></button>}
            </div>}
        </div>
        {f.kind === "loras" && loras.map((l, i) =>
          <div key={l.name} className="flex items-center gap-2 rounded-lg bg-base p-1 pl-2">
            <span className="flex-1 truncate" title={l.name}>{options.find(o => o.value === l.name)?.label ?? l.name}</span>
            <input className={field + " w-20"} aria-label={l.name + " 강도"} type="number" step="0.1"
              value={Number.isFinite(l.strength) ? l.strength : ""}
              onChange={e => set(loras.map((item, j) => i === j ? { ...item, strength: e.target.valueAsNumber } : item))} />
            <button className="icon-btn" title={l.name + " 제거"} onClick={() => set(loras.filter((_, j) => j !== i))}><X size={12} /></button>
          </div>)}
        {f.description && <p className="text-fg-muted">{f.description}</p>}
        {!schemaValid([f], values) && <p role="alert">
          {f.kind === "select" && !options.length ? "플러그인 설정에서 경로를 확인하고 리로드해 주세요." :
            numeric ? ["숫자를 확인해 주세요.", f.min != null && "최소 " + f.min, f.max != null && "최대 " + f.max,
              f.step && "간격 " + f.step].filter(Boolean).join(" · ") : "값을 입력해 주세요."}
        </p>}
      </div>;
    })}
    {error && <p role="alert">{error}</p>}
  </>;
}

type Run = (task: () => Promise<unknown>) => Promise<void>;

export function PluginsSettings({ plugins, onToast }: {
  plugins: PluginInfo[];
  onToast: (msg: string, kind?: "info" | "error") => void;
}) {
  const [path, setPath] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const run: Run = async task => {
    setBusy(true);
    setError("");
    try { await task(); }
    catch (err) { setError(errorText(err)); }
    finally { setBusy(false); }
  };
  return <fieldset disabled={busy} className="min-w-0 space-y-4">
    <div className="flex flex-wrap items-center gap-2">
      {!isTauri && <input className={field + " flex-1"} aria-label="플러그인 폴더" placeholder="미리보기용 폴더 경로" value={path} onChange={e => setPath(e.target.value)} />}
      <button className={button + " btn-primary"} disabled={!isTauri && !path.trim()} onClick={() => run(async () => {
        const folder = isTauri ? await pickFolder("플러그인 폴더 선택") : path.trim();
        if (folder) { await api.installPlugin(folder); setPath(""); }
      })}><FolderOpen size={14} /> 로컬 플러그인 추가</button>
      <button className={button} disabled={!plugins.length} onClick={() => run(async () => {
        const results = await Promise.allSettled(plugins.map(p => api.reloadPlugin(p.id)));
        const failure = results.find(r => r.status === "rejected");
        if (failure) throw failure.reason;
      })}><RefreshCw size={14} /> 모두 새로고침</button>
    </div>
    {error && <p className="break-all rounded-lg border border-line-2 p-3 text-sm" role="alert">{error}</p>}
    {!plugins.length && <div className={card + " p-4 leading-5"}>
      운영체제에 맞는 로컬 생성기와 에이전트 도구를 필요할 때 추가하거나 제거할 수 있어요.
      신뢰하는 플러그인의 sietch-plugin.json 파일이 들어 있는 폴더를 선택하세요.
    </div>}
    {plugins.map(p => <PluginCard key={p.id} plugin={p} run={run} saved={() => onToast("설정을 저장하고 적용했습니다.")} />)}
  </fieldset>;
}

function PluginCard({ plugin: p, run, saved }: { plugin: PluginInfo; run: Run; saved: () => void }) {
  const [draft, setDraft] = useState<Values>({});
  const [logs, setLogs] = useState<string[]>();
  const [removing, setRemoving] = useState(false);
  const values = { ...schemaValues(p.settingsSchema, p.config), ...draft };
  const refresh = () => run(async () => setLogs(await api.getPluginLogs(p.id)));
  return <section className={card + " [overflow-wrap:anywhere]"}>
    <div className="space-y-2 p-4">
      <div className="flex flex-wrap items-center gap-2">
        <strong className="text-sm text-fg">{p.name}</strong> v{p.version}
        <span className="text-fg-muted">{p.id}</span>
        <span className="ml-auto rounded-full bg-base px-2 py-1">{statuses[p.status]}</span>
      </div>
      {p.description && <p>{p.description}</p>}
      <p className="select-text font-mono text-fg-muted">{p.path}</p>
      {p.error && <p role="alert" className="rounded-lg border border-line-2 bg-sheet p-2 text-fg select-text">오류 · {p.error}</p>}
      <div className="flex flex-wrap gap-2">
        <button className={button} role="switch" aria-checked={p.enabled} disabled={!p.supported && !p.enabled}
          onClick={() => run(() => api.setPluginEnabled(p.id, !p.enabled))}>{p.enabled ? "비활성화" : "활성화"}</button>
        <button className={button} onClick={() => run(() => api.reloadPlugin(p.id))}>리로드</button>
        <button className={button} aria-expanded={!!logs} onClick={() => logs ? setLogs(undefined) : refresh()}>로그</button>
        <button className={button + " ml-auto"} onClick={() => setRemoving(!removing)}>제거</button>
      </div>
      {removing && <div className="flex flex-wrap items-center gap-2">로컬 파일은 그대로 두고 등록을 해제할까요?
        <button className={button} onClick={() => run(() => api.removePlugin(p.id))}>등록 해제</button>
        <button className={button} onClick={() => setRemoving(false)}>취소</button>
      </div>}
    </div>
    {logs && <div className="p-4">
      <button className={button} onClick={refresh}>로그 새로고침</button>
      <pre className="scroll-thin mt-2 max-h-48 overflow-auto rounded-lg bg-sheet p-2 whitespace-pre-wrap select-text">{logs.join("\n") || "기록이 없습니다."}</pre>
    </div>}
    {!!(p.generators.length || p.actions.length) && <div className="flex flex-wrap gap-2 p-4">
      {p.generators.map(g => <span className="rounded-md bg-base px-2 py-1" key={g.modelId}>생성기 · {g.label}</span>)}
      {p.actions.map(a => <span className="rounded-md bg-base px-2 py-1" key={a.id} title={a.description}>에이전트 · {a.label}</span>)}
    </div>}
    {!!p.doctor.length && <div className="space-y-1 p-4">
      <h4 className="font-medium text-fg">환경 진단</h4>
      {p.doctor.map((d, i) => <div className="flex items-baseline gap-2" key={i}>
        <span className={"size-1.5 shrink-0 rounded-full " + (d.ok ? "bg-fg" : "bg-fg-faint")} />
        <span className="shrink-0 whitespace-nowrap">{d.ok ? "정상" : "확인 필요"} · {d.name}</span>
        <span className="min-w-0 text-fg-muted">{d.detail}</span>
      </div>)}
    </div>}
    {!!p.settingsSchema.length && <div className="space-y-1 p-4">
      <SchemaFields schema={p.settingsSchema} values={values} change={(key, v) => setDraft(old => ({ ...old, [key]: v }))} />
      <button className={button + " btn-primary mt-2"} disabled={!schemaValid(p.settingsSchema, values)} onClick={() => run(async () => {
        await api.updatePluginConfig(p.id, { ...p.config, ...values });
        setDraft({});
        saved();
      })}>설정 저장 및 적용</button>
    </div>}
  </section>;
}
