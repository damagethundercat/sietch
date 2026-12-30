import { Check, SlidersHorizontal } from "lucide-react";
import { controlOption, isControlOn, type ComposerControlState } from "../lib/pluginComposer";
import type { PluginComposerControlSpec } from "../types";
import { Menu, Segments } from "./AgentControls";
import { CardActionIcon } from "./canvas/CardActionIcon";

interface Props {
  controls: PluginComposerControlSpec[];
  state: ComposerControlState;
  onChange: (control: PluginComposerControlSpec, value: string | boolean) => void;
  onAction: (control: PluginComposerControlSpec) => void;
}

const PILL = "flex h-[24px] max-w-[200px] min-w-0 items-center gap-1 rounded-full border-[0.5px] px-2 text-[12px] outline-none! focus-visible:ring-1 focus-visible:ring-line-3";
const pill = (on: boolean) => `${PILL} ${on ? "border-accent/50 bg-accent/10 text-fg" : "border-line-2 text-fg-muted hover:bg-hover hover:text-fg"}`;
/** Choices of a select. Without a default the user can also go back to none. */
const choices = (c: PluginComposerControlSpec) => [...(c.defaultValue ? [] : [{ value: "", label: "선택 안 함" }]), ...(c.options ?? [])];
const isActive = (c: PluginComposerControlSpec, state: ComposerControlState) =>
  c.kind === "toggle" ? isControlOn(c, state) : c.kind === "select" && !!controlOption(c, state)?.promptPrefix?.trim();

/** Plugin presets above the composer toolbar. Lit ones shape every message. */
export function ComposerControlRow({ controls, state, onChange, onAction }: Props) {
  return (
    <div role="group" aria-label="플러그인 도구" className="flex flex-wrap gap-1 px-1 pt-0.5">
      {controls.map((c) => {
        const on = isActive(c, state);
        const title = c.tooltip ?? c.label;
        if (c.kind !== "select") {
          const toggle = c.kind === "toggle";
          return (
            <button key={c.id} type="button" title={title} aria-pressed={toggle ? on : undefined} className={pill(on)}
              onClick={() => (toggle ? onChange(c, !on) : onAction(c))}>
              <CardActionIcon token={c.icon} size={12} /><span className="truncate">{c.label}</span>
            </button>
          );
        }
        const chosen = controlOption(c, state);
        return (
          <Menu key={c.id} title={title} className={pill(on)} chevron
            trigger={<><CardActionIcon token={c.icon} size={12} /><span className="truncate">{chosen ? `${c.label} · ${chosen.label}` : c.label}</span></>}>
            <div className="px-2 py-1 text-[12px] text-fg-muted">{c.label}</div>
            {choices(c).map((o) => {
              const picked = o.value === (chosen?.value ?? "");
              return (
                <button key={o.value} type="button" aria-pressed={picked} className="menu-item" onClick={() => onChange(c, o.value)}>
                  <span>{o.label}</span>
                  {picked && <Check className="ml-auto shrink-0 text-accent" size={14} />}
                </button>
              );
            })}
          </Menu>
        );
      })}
    </div>
  );
}

/** The same controls behind one toolbar button, for a narrow composer. */
export function ComposerControlMenu({ controls, state, onChange, onAction }: Props) {
  const active = controls.filter((c) => isActive(c, state));
  const title = active.length ? `플러그인 도구 · ${active.map((c) => c.label).join(", ")} 켜짐` : "플러그인 도구";
  return (
    <Menu chevron={false} title={title} className={`${pill(active.length > 0)} shrink-0`}
      trigger={<><SlidersHorizontal size={12} />{active.length > 0 && <span className="tabular-nums">{active.length}</span>}</>}>
      {controls.map((c) => {
        if (c.kind === "action") return (
          <button key={c.id} type="button" title={c.tooltip} className="menu-item" onClick={() => onAction(c)}>
            <CardActionIcon token={c.icon} size={14} /><span>{c.label}</span>
          </button>
        );
        // Several presets are set in one visit, so changing one keeps the menu open.
        return (
          <div key={c.id} title={c.tooltip} onClick={(e) => e.stopPropagation()}>
            {c.kind === "toggle" ? (
              <button type="button" aria-pressed={isControlOn(c, state)} className="menu-item" onClick={() => onChange(c, !isControlOn(c, state))}>
                <CardActionIcon token={c.icon} size={14} /><span>{c.label}</span>
                {isControlOn(c, state) && <Check className="ml-auto shrink-0 text-accent" size={14} />}
              </button>
            ) : (
              <Segments lead title={c.label} icon={<CardActionIcon token={c.icon} size={12} />} value={controlOption(c, state)?.value ?? ""}
                options={choices(c)} change={(value) => onChange(c, value)} />
            )}
          </div>
        );
      })}
    </Menu>
  );
}
