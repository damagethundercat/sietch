import { useState } from "react";
import { FolderOpen, X } from "lucide-react";
import { canPickPath, errorText, pickFile, pickFolder } from "../api";
import type { PluginFieldSchema, RecipeLora } from "../types";
import { Picker } from "./AgentControls";
import { field, iconButton, Switch } from "./pluginUi";

export type Values = Record<string, unknown>;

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

/** Every key is present, so spreading this over saved values also clears fields that have no default. */
export function schemaDefaults(schema: PluginFieldSchema[]): Values {
  const defaults = schemaValues(schema, {});
  return Object.fromEntries(schema.map(f => [f.key, defaults[f.key]]));
}

/** Unset, empty and off all mean the same thing to a plugin. */
const comparable = (v: unknown) => v == null || v === "" || v === false || (Array.isArray(v) && !v.length) ? "" : JSON.stringify(v);
export function schemaDiffers(schema: PluginFieldSchema[], a: Values, b: Values) {
  return schema.some(f => comparable(a[f.key]) !== comparable(b[f.key]));
}

const pickerPill = "flex min-w-0 max-w-[260px] rounded-full border-[0.5px] border-line-2 bg-sheet hover:border-line-3 has-[:focus-visible]:border-line-3 [&>.agent-picker]:min-w-0 [&>.agent-picker]:outline-none!";

/** Label and description on the left, control on the right. `rowClassName` sets the padding of each row. */
export function SchemaFields({ schema, values, change, rowClassName = "py-1" }: {
  schema: PluginFieldSchema[];
  values: Values;
  change: (key: string, value: unknown) => void;
  rowClassName?: string;
}) {
  const [error, setError] = useState<{ key: string; message: string }>();
  return <>
    {schema.map(f => {
      const value = values[f.key];
      const set = (v: unknown) => change(f.key, v);
      const options = (f.options ?? []).map(o => ({ ...o, desc: o.hint }));
      const loras: RecipeLora[] = Array.isArray(value) ? value : [];
      const remaining = options.filter(o => !loras.some(l => l.name === o.value));
      const numeric = f.kind === "number";
      const path = f.kind === "path" || f.kind === "folder";
      const wide = path || f.kind === "text";
      const browse = async () => {
        setError(undefined);
        try {
          const picked = await (f.kind === "folder" ? pickFolder : pickFile)(f.label);
          if (picked) set(picked);
        } catch (err) { setError({ key: f.key, message: errorText(err) }); }
      };
      return <div key={f.key} className={rowClassName + " space-y-2.5 text-[12px] text-fg-soft"}>
        <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2">
          <div className={"min-w-0 [overflow-wrap:anywhere] " + (wide ? "flex-[1_1_180px]" : "flex-1")}>
            <div className="text-[13px] font-medium text-fg">{f.label}{f.required && " *"}</div>
            {f.description && <p className="mt-0.5 text-[12px] leading-[18px] text-fg-muted">{f.description}</p>}
            {!schemaValid([f], values) && <p role="alert" className="mt-0.5 leading-[18px] text-danger">
              {f.kind === "select" && !options.length ? "플러그인 설정에서 경로를 확인하고 리로드해 주세요." :
                numeric ? ["숫자를 확인해 주세요.", f.min != null && "최소 " + f.min, f.max != null && "최대 " + f.max,
                  f.step && "간격 " + f.step].filter(Boolean).join(" · ") : "값을 입력해 주세요."}
            </p>}
            {error?.key === f.key && <p role="alert" className="mt-0.5 leading-[18px] text-danger">{error.message}</p>}
          </div>
          {f.kind === "boolean" ?
            <Switch on={!!value} label={f.label} onClick={() => set(!value)} />
          : f.kind === "select" ?
            options.length ? <div className={pickerPill}><Picker title={f.label} options={f.required || options.some(o => !o.value) ? options :
              [{ label: "기본값", value: "" }, ...options]} value={String(value ?? "")}
              change={v => set(v === "" && !options.some(o => !o.value) ? f.defaultValue : v)} /></div>
              : <span className="text-fg-muted">선택할 항목이 없습니다</span>
          : f.kind === "loras" ?
            remaining.length ? <div className={pickerPill}><Picker title="LoRA 추가" value="" options={[{ label: "LoRA 추가", value: "" }, ...remaining]}
              change={name => { if (name) set([...loras, { name, strength: 1 }]); }} /></div>
            : <span className="text-fg-muted">{options.length ? "모두 추가됨" : "사용 가능한 LoRA가 없습니다"}</span>
          : <div className={"flex min-w-0 items-center gap-1 " + (numeric ? "w-24" : "flex-[1_1_240px]")}>
              <input className={field + " w-full" + (path ? " font-mono" : "")} type={numeric ? "number" : "text"} aria-label={f.label}
                title={path && value ? String(value) : undefined} spellCheck={path ? false : undefined}
                min={f.min} max={f.max} step={f.step ?? "any"} placeholder={f.placeholder} required={f.required}
                value={String(value ?? "")} onChange={e => set(numeric ? (e.target.value === "" ? undefined : e.target.valueAsNumber) : e.target.value)} />
              {canPickPath() && path && <button type="button" className={iconButton} title={f.kind === "folder" ? "폴더 선택" : "파일 선택"}
                aria-label={f.label + (f.kind === "folder" ? " 폴더 선택" : " 파일 선택")} onClick={browse}><FolderOpen size={15} /></button>}
            </div>}
        </div>
        {loras.length > 0 && f.kind === "loras" && <div className="space-y-1">{loras.map((l, i) =>
          <div key={l.name} className="flex items-center gap-2 rounded-[8px] bg-base p-1 pl-2.5">
            <span className="flex-1 truncate" title={l.name}>{options.find(o => o.value === l.name)?.label ?? l.name}</span>
            <input className={field + " w-20"} aria-label={l.name + " 강도"} type="number" step="0.1"
              value={Number.isFinite(l.strength) ? l.strength : ""}
              onChange={e => set(loras.map((item, j) => i === j ? { ...item, strength: e.target.valueAsNumber } : item))} />
            <button type="button" className={iconButton} title={l.name + " 제거"} onClick={() => set(loras.filter((_, j) => j !== i))}><X size={12} /></button>
          </div>)}</div>}
      </div>;
    })}
  </>;
}
