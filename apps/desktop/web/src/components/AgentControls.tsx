import { Brain, Check, ChevronDown, CircleUser, Shield, UserCog, Zap } from "lucide-react";
import { useId, useRef, useState, type ReactNode } from "react";
import type { AgentAccessMode, AgentOptions, AgentProfile, AgentProvider, AppSettings, SettingsUpdate } from "../types";
import { acpProvidersOf, defaultAcpProviderId, findAcpProvider } from "../lib/acp";
import { ProviderLogo, providerLabel, providerNames } from "./ProviderLogo";

/** Prefix of a provider's fields in `AppSettings` and `SettingsUpdate`. */
export function providerKey(provider: BuiltinProvider): "codex" | "agy" | "claude";
export function providerKey(provider: AgentProvider): "codex" | "agy" | "claude" | "acp";
export function providerKey(provider: AgentProvider) {
  return provider === "antigravity" ? "agy" : provider;
}
/** Providers whose models, accounts and quota Sietch reads. An ACP CLI keeps those to itself. */
type BuiltinProvider = Exclude<AgentProvider, "acp">;

/** ACP has no model list, so its models are typed in. */
export const providerModels = (s: AppSettings, provider: AgentProvider) => (provider === "acp" ? [] : s[`${providerKey(provider)}Models`]);

/** Sent to any ACP CLI. One without such an option ignores it. */
const ACP_EFFORTS = ["low", "medium", "high", "xhigh"];
export const reasoningEfforts = (s: AppSettings, provider: AgentProvider, model?: string) =>
  provider === "acp" ? ACP_EFFORTS : providerModels(s, provider).find((m) => m.slug === model)?.reasoningEfforts ?? [];
export const effortTitle = (provider: AgentProvider) => (provider === "acp" ? "추론 강도 (지원하는 CLI만)" : "추론 강도");

/** Fast Mode exists for Codex and Claude only. */
export const hasFastMode = (provider: AgentProvider) => provider === "codex" || provider === "claude";

export const effortLabels: Record<string, string> = {
  minimal: "최소",
  none: "없음",
  low: "낮음",
  medium: "보통",
  high: "높음",
  xhigh: "매우 높음",
  max: "최대",
  ultra: "최상",
};
export const access = [
  { value: "default", label: "기본", desc: "파일 읽기 및 기본 응답 중심" },
  { value: "plan", label: "계획", desc: "수정 없이 분석과 계획만 제안" },
  { value: "accept-edits", label: "편집 허용", desc: "작업 공간 내 파일 편집 자동 허용" },
  { value: "auto", label: "자동", desc: "작업 공간 안에서 자율 실행" },
  { value: "full-access", label: "전체 권한", desc: "작업 공간 밖 파일·명령까지 전체 허용" },
] satisfies { value: AgentAccessMode; label: string; desc: string }[];

const claudeAccess: Record<AgentAccessMode, string> = {
  default: "읽기·기본 응답 중심 (비대화형 거부)",
  plan: "수정 없이 분석과 계획만 제안",
  "accept-edits": "작업 공간 내 파일 편집 자동 승인",
  auto: "Claude 자동 모드로 작업 승인",
  "full-access": "모든 권한 검사 우회 (전체 허용)",
};

export function accessOptions(provider: AgentProvider) {
  if (provider === "codex") return access;
  if (provider === "claude") return access.map((option) => ({ ...option, desc: claudeAccess[option.value] }));
  return access.map((option) => {
    if (option.value === "auto") return { ...option, desc: "모든 도구 권한 요청을 한 번씩 자동 승인" };
    if (option.value === "accept-edits") return { ...option, desc: "읽기·검색·편집 요청만 자동 승인" };
    return option;
  });
}

export function agentOptions(s: AppSettings, provider: AgentProvider = "codex"): AgentOptions {
  if (provider === "acp") {
    const acpProviderId = defaultAcpProviderId(s);
    return {
      provider, acpProviderId, model: s.acpModel || findAcpProvider(s, acpProviderId)?.spec.defaultModel || undefined,
      reasoningEffort: s.acpReasoningEffort || "medium", accessMode: s.acpAccessMode ?? "auto",
    };
  }
  const key = providerKey(provider);
  const models = s[`${key}Models`];
  const saved = s[`${key}Model`];
  const current = models.find((m) => m.slug === saved) ?? models[0];
  const efforts = current?.reasoningEfforts ?? [];
  const reasoningEffort = [s[`${key}ReasoningEffort`], current?.defaultReasoningEffort]
    .find((v) => v && efforts.includes(v)) ?? efforts[0] ?? (current ? "" : undefined);
  const fastMode = provider === "codex" ? s.codexFastMode : provider === "claude" ? s.claudeFastMode : undefined;
  return { provider, model: current?.slug || saved || undefined, reasoningEffort, accessMode: s[`${key}AccessMode`], fastMode };
}

/** Settings as a chat with this profile sees them. Whatever the profile leaves open keeps the saved default. */
export function profileSettings(settings: AppSettings, profile?: AgentProfile): AppSettings {
  return profile ? { ...settings, ...profileUpdate(settings, profile) } : settings;
}
export function profileUpdate(settings: AppSettings, profile: AgentProfile): SettingsUpdate {
  if (profile.provider === "acp") {
    const saved = defaultAcpProviderId(settings);
    const acpProviderId = profile.acpProviderId || saved;
    return {
      acpProviderId, acpModel: profile.model || (acpProviderId === saved ? settings.acpModel : "") || "",
      acpReasoningEffort: profile.reasoningEffort, acpAccessMode: profile.accessMode,
    };
  }
  const key = providerKey(profile.provider);
  return {
    [`${key}Model`]: profile.model || settings[`${key}Model`],
    [`${key}ReasoningEffort`]: profile.reasoningEffort,
    [`${key}AccessMode`]: profile.accessMode,
    ...(profile.fastMode !== undefined && hasFastMode(profile.provider) && { [`${key}FastMode`]: profile.fastMode }),
  };
}

export function modelUpdate(settings: AppSettings, provider: AgentProvider, slug: string): SettingsUpdate {
  const key = providerKey(provider);
  const patch = { [`${key}Model`]: slug };
  const { reasoningEffort } = agentOptions({ ...settings, ...patch }, provider);
  return { ...patch, [`${key}ReasoningEffort`]: reasoningEffort };
}

// Native popovers live in the top layer, outside the tile's clipping boundaries.
export function Menu({ title, trigger, children, below = false, chevron = !below, align = "left", className, popoverClassName = "", onOpen, onClose }: {
  title: string; trigger: ReactNode; children: ReactNode; below?: boolean; chevron?: boolean; align?: "left" | "right"; className?: string; popoverClassName?: string;
  onOpen?: () => void; onClose?: () => void;
}) {
  const id = useId();
  const button = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button ref={button} type="button" title={title} aria-label={title} popoverTarget={id} className={className ?? (below ? "icon-btn" : "agent-picker")}>
        {trigger}
        {chevron && <ChevronDown size={11} />}
      </button>
      <div
        popover="auto"
        role="group"
        aria-label={title}
        onToggle={(e) => {
          if (e.newState === "open") {
            const el = e.currentTarget;
            const current = el.querySelector<HTMLButtonElement>('.menu-item[aria-pressed="true"]')
              ?? el.querySelector<HTMLButtonElement>('button[aria-pressed="true"]');
            (el.querySelector("input:not([data-secondary])") as HTMLElement | null ?? current ?? el.querySelector("button"))?.focus();
            current?.scrollIntoView({ block: "nearest" });
          } else onClose?.();
        }}
        onKeyDown={(e) => {
          if (e.target instanceof HTMLInputElement && ["Home", "End"].includes(e.key)) return;
          if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) return;
          const items = Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>("button:enabled"));
          if (!items.length) return;
          e.preventDefault();
          e.stopPropagation();
          const i = items.indexOf(document.activeElement as HTMLButtonElement);
          const next = e.key === "Home" ? 0 : e.key === "End" ? items.length - 1 : i + (e.key === "ArrowDown" ? 1 : -1);
          items[(next + items.length) % items.length].focus();
        }}
        id={id}
        className={`menu picker-menu scroll-thin rounded-[10px]! ${popoverClassName}`}
        onClick={(e) => e.currentTarget.hidePopover()}
        onBeforeToggle={(e) => {
          if (e.newState === "open") onOpen?.();
          if (!button.current) return;
          const r = button.current.getBoundingClientRect();
          const down = below ? innerHeight - r.bottom >= 180 || r.top < innerHeight - r.bottom : r.top < 250 && r.top < innerHeight - r.bottom;
          Object.assign(e.currentTarget.style, {
            left: align === "right" ? "auto" : Math.max(6, Math.min(innerWidth - Math.min(250, innerWidth * .95) - 6, r.left)) + "px",
            right: align === "right" ? Math.max(6, innerWidth - r.right) + "px" : "auto",
            top: down ? r.bottom + 3 + "px" : "auto",
            bottom: down ? "auto" : innerHeight - r.top + 5 + "px",
            maxHeight: Math.max(60, (down ? innerHeight - r.bottom : r.top) - 12) + "px",
          });
        }}
      >
        {children}
      </div>
    </>
  );
}

export function Picker({
  title,
  value,
  options,
  change,
  icon,
}: {
  title: string;
  value?: string;
  options: { label: string; value: string; desc?: string }[];
  change: (value: string) => void;
  icon?: ReactNode;
}) {
  const [query, setQuery] = useState("");
  const search = options.length > 10;
  const filtered = search && query ? options.filter(o =>
    [o.label, o.value, o.desc].some(v => v?.toLowerCase().includes(query.trim().toLowerCase()))) : options;
  const selected = options.find((o) => o.value === value);
  return (
    <Menu
      onClose={() => setQuery("")}
      title={selected ? `${title} · ${selected.label}` : title}
      trigger={
        <>
          {icon}
          <span>{selected?.label ?? "기본값"}</span>
        </>
      }
    >
      <div className="px-2 py-1 text-[12px] text-fg-muted">{title}</div>
      {search && <input aria-label={title + " 검색"} placeholder="검색" value={query}
        onClick={e => e.stopPropagation()} onChange={e => setQuery(e.target.value)}
        onKeyDown={e => { if (e.key === "Enter") e.preventDefault(); /* Never submits a surrounding form. */ }}
        className="sticky top-0 z-10 w-full rounded-md bg-sheet px-2 py-1.5 text-xs text-fg outline-none focus:outline-none" />}
      {!filtered.length && <div className="p-2 text-xs text-fg-muted">검색 결과 없음</div>}
      {filtered.map((o) => (
        <button key={o.value} type="button" aria-pressed={value === o.value} className="menu-item" onClick={() => { setQuery(""); change(o.value); }}>
          <span>
            {o.label}
            {o.desc && <small className="block text-fg-muted">{o.desc}</small>}
          </span>
          {value === o.value && <Check className="ml-auto shrink-0 text-accent" size={14} />}
        </button>
      ))}
    </Menu>
  );
}

interface ControlProps {
  settings: AppSettings;
  update: (u: SettingsUpdate) => void;
  provider: AgentProvider;
  /** Running or loading chats keep their provider. */
  locked: boolean;
  onProviderChange: (p: AgentProvider, acpProviderId?: string) => void;
  profileId?: string;
  onProfile: (profile: AgentProfile | null) => void;
  accountId?: string;
  onAccount: (accountId?: string) => void;
  onFastMode: (fastMode: boolean) => void;
}

/** Profile and account of this chat. Each row shows up only when there is something to choose. */
function ChatIdentity({ settings, provider, locked, profileId, onProfile, accountId, onAccount }: ControlProps) {
  const { agentProfiles: profiles } = settings;
  const accounts = settings.accounts.filter((a) => a.provider === provider);
  return (
    <>
      {profiles.length > 0 && (
        <Segments lead title="프로필" icon={<UserCog size={12} />} value={profileId} disabled={locked}
          options={profiles.map((p) => ({ value: p.id, label: p.name, desc: [p.role, providerLabel(p.provider, p.acpProviderId, settings.acpProviders)].filter(Boolean).join(" · ") }))}
          change={(id) => onProfile(id === profileId ? null : profiles.find((p) => p.id === id)!)} />
      )}
      {accounts.length > 1 && (
        <Segments lead title="계정" icon={<CircleUser size={12} />} value={accountId ?? ""} disabled={locked}
          options={[
            { value: "", label: "자동", desc: "기본 계정으로 시작" },
            ...accounts.filter((a) => a.enabled || a.id === accountId).map((a) => ({ value: a.id, label: a.label })),
          ]}
          change={(id) => onAccount(id || undefined)} />
      )}
    </>
  );
}

/** Models of every provider in one list. Picking one switches the provider with it. */
function ModelList({ settings, update, provider, locked, onProviderChange, className }: ControlProps & { className?: string }) {
  const [query, setQuery] = useState("");
  const groups = (["codex", "antigravity", "claude"] as const).map((id) => ({
    id,
    installed: settings[`${providerKey(id)}Available`],
    models: settings[`${providerKey(id)}Models`],
  }));
  const search = groups.reduce((n, g) => n + g.models.length, 0) > 10;
  const needle = query.trim().toLowerCase();
  const active = agentOptions(settings, provider).model;
  const acpProviders = acpProvidersOf(settings).filter(({ spec }) => `${spec.name} ${spec.id} acp`.toLowerCase().includes(needle));
  const activeAcp = provider === "acp" ? defaultAcpProviderId(settings) : undefined;
  return (
    <>
      {search && (
        <input aria-label="모델 검색" placeholder="검색" value={query}
          onClick={(e) => e.stopPropagation()} onChange={(e) => setQuery(e.target.value)}
          className="sticky top-0 z-10 w-full rounded-md bg-sheet px-2 py-1.5 text-xs text-fg outline-none focus:outline-none" />
      )}
      <div className={className}>
        {groups.map(({ id, installed, models }) => {
          const shown = models.filter((m) => `${m.displayName} ${m.slug}`.toLowerCase().includes(needle));
          const rows = models.length ? shown : needle ? [] : [{ slug: "", displayName: "기본 모델" }];
          if (!rows.length) return null;
          return (
            <div key={id} role="group" aria-label={providerNames[id]}>
              <div className="flex items-center gap-1.5 px-2.5 pt-2 pb-1 text-[11.5px] text-fg-muted">
                <ProviderLogo provider={id} size={12} />{providerNames[id]}
                {!installed && <span className="ml-auto text-fg-faint">CLI 미감지</span>}
              </div>
              {rows.map((m) => {
                const on = id === provider && (m.slug || undefined) === active;
                return (
                  <button key={m.slug} aria-pressed={on} disabled={id !== provider && (locked || !installed)} className="menu-item disabled:opacity-40"
                    onClick={() => {
                      if (id !== provider) onProviderChange(id);
                      if (m.slug) update(modelUpdate(settings, id, m.slug));
                    }}>
                    <span>{m.displayName}</span>
                    {on && <Check className="ml-auto shrink-0 text-accent" size={14} />}
                  </button>
                );
              })}
            </div>
          );
        })}
        {acpProviders.length > 0 && (
          <div role="group" aria-label="ACP 에이전트">
            <div className="flex items-center gap-1.5 px-2.5 pt-2 pb-1 text-[11.5px] text-fg-muted"><ProviderLogo provider="acp" size={12} />ACP 에이전트</div>
            {acpProviders.map(({ spec, available }) => {
              const on = spec.id === activeAcp;
              return (
                <button key={spec.id} type="button" aria-pressed={on} disabled={!on && (locked || !available)} className="menu-item disabled:opacity-40"
                  onClick={() => {
                    if (on) return;
                    onProviderChange("acp", spec.id);
                    // A model name means nothing to another CLI.
                    if (settings.acpProviderId !== spec.id) update({ acpProviderId: spec.id, acpModel: "" });
                  }}>
                  <span>{spec.name}</span>
                  {on ? <Check className="ml-auto shrink-0 text-accent" size={14} /> : !available && <small className="ml-auto shrink-0 text-fg-faint">미설치</small>}
                </button>
              );
            })}
          </div>
        )}
      </div>
    </>
  );
}

/** The model an ACP chat asks for. Saved on Enter or when focus leaves, since every save goes to the settings file. */
function AcpModel({ settings, update, provider }: ControlProps) {
  const id = defaultAcpProviderId(settings);
  const saved = settings.acpModel ?? "";
  const [draft, setDraft] = useState<string>();
  if (provider !== "acp") return null;
  const commit = () => {
    if (draft !== undefined && draft.trim() !== saved) update({ acpModel: draft.trim() });
    setDraft(undefined);
  };
  return (
    <div role="group" aria-label="ACP 모델" className="shrink-0" onClick={(e) => e.stopPropagation()}>
      <div className="menu-sep" />
      <div className="px-2.5 pt-1 pb-1.5 text-[11.5px] text-fg-muted">모델 (선택)</div>
      <div className="flex items-center gap-1 px-2 pb-1.5">
        <input data-secondary aria-label="ACP 모델 ID" spellCheck={false} autoComplete="off" maxLength={200} value={draft ?? saved}
          placeholder={findAcpProvider(settings, id)?.spec.defaultModel || "CLI 기본 모델"}
          className="h-7 min-w-0 flex-1 rounded-[7px] border-[0.5px] border-line-2 bg-sheet px-2 text-[12px] text-fg outline-none! placeholder:text-fg-faint focus:border-line-3"
          onChange={(e) => setDraft(e.target.value)} onBlur={commit}
          onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) { e.preventDefault(); commit(); } }} />
        <button type="button" aria-pressed={!saved && !draft} className="segment shrink-0" onMouseDown={(e) => e.preventDefault() /* No blur, which would save the draft. */} onClick={() => { setDraft(undefined); if (saved) update({ acpModel: "" }); }}>기본값</button>
      </div>
    </div>
  );
}

/** Fast Mode of this chat. Apart from `update`, because it never lets go of the profile. */
function FastToggle({ settings, provider, locked, onFastMode }: ControlProps) {
  if (!hasFastMode(provider)) return null;
  const on = !!agentOptions(settings, provider).fastMode;
  return (
    <button type="button" aria-label="빠른 모드 (Fast)" aria-pressed={on} title={on ? "빠른 모드 (Fast) 켜짐" : "빠른 모드 (Fast) 켜기"} disabled={locked}
      className={`flex size-[26px] shrink-0 items-center justify-center rounded-[7px] border-[0.5px] outline-none! focus-visible:ring-1 focus-visible:ring-line-3 disabled:opacity-45 ${
        on ? "border-line-2 bg-tint/[0.08] text-accent" : "border-transparent text-fg-muted enabled:hover:bg-hover enabled:hover:text-fg"}`}
      onClick={() => onFastMode(!on)}>
      <Zap size={13} fill={on ? "currentColor" : "none"} />
    </button>
  );
}

/** Composer toolbar: one combined button when narrow, separate dropdowns when there is room. */
export function AgentControls({ compact, ...props }: ControlProps & { compact: boolean }) {
  const { settings, update, provider } = props;
  const key = providerKey(provider);
  const { model, reasoningEffort, accessMode } = agentOptions(settings, provider);
  const name = provider === "acp"
    ? [providerLabel(provider, defaultAcpProviderId(settings), acpProvidersOf(settings)), model].filter(Boolean).join(" · ")
    : providerModels(settings, provider).find((m) => m.slug === model)?.displayName ?? model ?? "기본 모델";
  const efforts = reasoningEfforts(settings, provider, model).map((value) => ({ value, label: effortLabels[value] ?? value }));
  const effort = efforts.find((e) => e.value === reasoningEffort)?.label;
  const setEffort = (value: string) => update({ [`${key}ReasoningEffort`]: value });
  const setAccess = (value: string) => update({ [`${key}AccessMode`]: value });

  if (!compact)
    return (
      <>
        <Menu title={`모델 · ${name}`} trigger={<><ProviderLogo provider={provider} /><span className="ml-0.5">{name}</span></>}>
          <ChatIdentity {...props} />
          <ModelList {...props} />
          <AcpModel {...props} />
        </Menu>
        {efforts.length > 0 && <Picker title={effortTitle(provider)} icon={<Brain size={14} />} value={reasoningEffort} options={efforts} change={setEffort} />}
        <Picker title="실행 모드" icon={<Shield size={14} />} value={accessMode} options={accessOptions(provider)} change={setAccess} />
        <FastToggle {...props} />
      </>
    );
  return (
    <>
      <Menu chevron={false} popoverClassName="picker-split" title={["모델", name, effort].filter(Boolean).join(" · ")}
        trigger={<><ProviderLogo provider={provider} /><span className="ml-0.5">{name}</span>{effort && <span className="shrink-0 text-fg-muted">{effort}</span>}</>}>
        {/* Several settings are adjusted in one visit, so picking one keeps the menu open. */}
        <div className="contents" onClick={(e) => e.stopPropagation()}>
          <ChatIdentity {...props} />
          {/* Only the models scroll. Effort and access stay in view below them. */}
          <ModelList {...props} className="scroll-thin max-h-[220px] min-h-[64px] overflow-y-auto" />
          <AcpModel {...props} />
          {efforts.length > 0 && (
            <Segments title={effortTitle(provider)} icon={<Brain size={12} />} value={reasoningEffort} options={efforts} change={setEffort} />
          )}
          <Segments title="실행 모드" icon={<Shield size={12} />} value={accessMode} options={accessOptions(provider)} change={setAccess} />
        </div>
      </Menu>
      <FastToggle {...props} />
    </>
  );
}

export function Segments({ title, icon, value, options, change, disabled, lead }: {
  title: string; icon: ReactNode; value?: string; options: { value: string; label: string; desc?: string }[]; change: (value: string) => void;
  disabled?: boolean;
  /** Sits above the list, so its divider goes below. */
  lead?: boolean;
}) {
  return (
    <div role="group" aria-label={title} className="shrink-0">
      {!lead && <div className="menu-sep" />}
      <div className="flex items-center gap-1.5 px-2.5 pt-1 pb-1.5 text-[11.5px] text-fg-muted">{icon}{title}</div>
      <div className="flex flex-wrap gap-1 px-2 pb-1.5">
        {options.map((o) => (
          <button key={o.value} aria-pressed={value === o.value} title={o.desc} disabled={disabled} className="segment max-w-full truncate disabled:opacity-50"
            onClick={() => change(o.value)}>{o.label}</button>
        ))}
      </div>
      {lead && <div className="menu-sep" />}
    </div>
  );
}
