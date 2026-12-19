import { AgentControls } from "./AgentControls";
import { CheckCircle2, FolderOpen, KeyRound, Loader2, TriangleAlert, X } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { api, errorText, isTauri, pickFolder } from "../api";
import type { AppSettings, SettingsUpdate } from "../types";

interface Props {
  settings: AppSettings | null;
  onChange: (s: AppSettings) => void;
  onClose: () => void;
  onToast: (msg: string, kind?: "info" | "error") => void;
}

export function SettingsModal({ settings, onChange, onClose, onToast }: Props) {
  const [codexPath, setCodexPath] = useState(settings?.codexPath ?? "");
  const [spacesRoot, setSpacesRoot] = useState(settings?.spacesRoot ?? "");
  const [busy, setBusy] = useState<string | null>(null);

  useEffect(() => {
    // Refresh on open so codex detection / key status is current.
    api.getSettings().then(
      (s) => {
        onChange(s);
        setCodexPath(s.codexPath);
        setSpacesRoot(s.spacesRoot);
      },
      () => {},
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && !document.querySelector(".picker-menu:popover-open") && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const save = async (key: string, update: SettingsUpdate, okMsg?: string) => {
    setBusy(key);
    try {
      const s = await api.updateSettings(update);
      onChange(s);
      if (okMsg) onToast(okMsg);
      return true;
    } catch (err) {
      onToast(`설정을 저장하지 못했습니다: ${errorText(err)}`, "error");
      return false;
    } finally {
      setBusy(null);
    }
  };

  const dirty = settings && (codexPath !== settings.codexPath || spacesRoot !== settings.spacesRoot);

  return (
    <div
      className="fixed inset-0 z-[70] flex items-center justify-center bg-black/50"
      onPointerDown={(e) => e.target === e.currentTarget && onClose()}
    >
      <div className="pop-in flex max-h-[86vh] w-[560px] flex-col overflow-hidden rounded-[12px] border-[0.5px] border-line-2 bg-band shadow-[0_12px_28px_rgb(0_0_0/38%),0_2px_6px_rgb(0_0_0/24%)]">
        <div className="flex h-[44px] shrink-0 items-center justify-between border-b border-line pr-2 pl-5">
          <span className="text-[14px] font-medium text-fg">설정</span>
          <button className="icon-btn" onClick={onClose}>
            <X size={16} />
          </button>
        </div>

        <div className="scroll-thin flex-1 space-y-6 overflow-y-auto px-5 py-5">
          <Section title="Codex CLI" desc="에이전트는 로그인된 Codex 계정으로 실행됩니다.">
            <div className="mb-3 flex items-center gap-2 rounded-[8px] border border-line bg-sheet px-3 py-2.5 text-[13px]">
              {settings?.codexAvailable ? (
                <>
                  <CheckCircle2 size={16} className="text-fg" />
                  <span className="text-fg">연결됨</span>
                  {settings.codexVersion && <span className="font-mono text-[12px] text-fg-muted">({settings.codexVersion})</span>}
                </>
              ) : (
                <>
                  <TriangleAlert size={16} className="text-fg-muted" />
                  <span className="text-fg">Codex CLI를 찾지 못했습니다</span>
                  <span className="text-[12px] text-fg-muted">· 설치 후 `codex login` 하거나 경로를 지정하세요</span>
                </>
              )}
            </div>
            <Field label="Codex 실행 파일 경로">
              <input
                className="field font-mono text-[12px]"
                value={codexPath}
                onChange={(e) => setCodexPath(e.target.value)}
                placeholder="비워두면 PATH에서 자동 감지"
              />
            </Field>
            {settings && (
              <div className="flex items-center gap-1">
                <AgentControls settings={settings} update={(u) => void save("agent", u)} />
              </div>
            )}
          </Section>

          <Section title="Space 기본 폴더" desc="새 Space가 만들어지는 위치입니다.">
            <div className="flex gap-2">
              <input className="field font-mono text-[12px]" value={spacesRoot} onChange={(e) => setSpacesRoot(e.target.value)} />
              <button
                className="btn shrink-0"
                disabled={!isTauri}
                onClick={async () => {
                  const dir = await pickFolder("Space 기본 폴더");
                  if (dir) setSpacesRoot(dir);
                }}
              >
                <FolderOpen size={16} /> 찾아보기
              </button>
            </div>
          </Section>

          {dirty && (
            <div className="flex justify-end">
              <button
                className="btn btn-primary"
                disabled={busy === "general"}
                onClick={() => void save("general", { codexPath, spacesRoot }, "설정을 저장했습니다")}
              >
                {busy === "general" && <Loader2 size={13} className="animate-spin" />} 변경사항 저장
              </button>
            </div>
          )}

          <Section title="이미지 생성 API 키 (선택)" desc="등록하면 캔버스에서 바로 이미지를 생성할 수 있어요. 키는 OS 보안 저장소에 보관됩니다.">
            <KeyRow
              name="Google Gemini API"
              model="Nano Banana 3"
              configured={!!settings?.geminiApiKeyConfigured}
              hint={settings?.geminiApiKeyHint ?? null}
              busy={busy === "gemini"}
              placeholder="AIza…"
              onSave={(v) => save("gemini", { geminiApiKey: v }, "Gemini API 키를 저장했습니다")}
              onClear={() => save("gemini", { geminiApiKey: "" }, "Gemini API 키를 삭제했습니다")}
            />
            <KeyRow
              name="OpenAI API"
              model="GPT Image 2.6"
              configured={!!settings?.openaiApiKeyConfigured}
              hint={settings?.openaiApiKeyHint ?? null}
              busy={busy === "openai"}
              placeholder="sk-…"
              onSave={(v) => save("openai", { openaiApiKey: v }, "OpenAI API 키를 저장했습니다")}
              onClear={() => save("openai", { openaiApiKey: "" }, "OpenAI API 키를 삭제했습니다")}
            />
          </Section>
        </div>
      </div>
    </div>
  );
}

function Section({ title, desc, children }: { title: string; desc?: string; children: ReactNode }) {
  return (
    <section>
      <div className="mb-0.5 text-[13px] font-semibold text-fg">{title}</div>
      {desc && <div className="mb-3 text-[12px] text-fg-muted">{desc}</div>}
      {children}
    </section>
  );
}

function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <label className="mb-2.5 block">
      <span className="mb-1 block text-[12px] text-fg-muted">{label}</span>
      {children}
    </label>
  );
}

function KeyRow(props: {
  name: string;
  model: string;
  configured: boolean;
  hint: string | null;
  busy: boolean;
  placeholder: string;
  onSave: (v: string) => Promise<boolean>;
  onClear: () => Promise<boolean>;
}) {
  const [value, setValue] = useState("");
  return (
    <div className="mb-2.5 rounded-[10px] border border-line bg-sheet p-3">
      <div className="mb-2 flex items-center gap-2">
        <KeyRound size={15} className={props.configured ? "text-fg" : "text-fg-faint"} />
        <span className="text-[13px] font-medium text-fg">{props.name}</span>
        <span className="text-[12px] text-fg-muted">· {props.model}</span>
        <span className="ml-auto text-[12px]">
          {props.configured ? (
            <span className="font-mono text-fg-soft">{props.hint ?? "등록됨"}</span>
          ) : (
            <span className="text-fg-faint">미등록</span>
          )}
        </span>
      </div>
      <div className="flex gap-2">
        <input
          type="password"
          className="field font-mono text-[12px]"
          value={value}
          placeholder={props.configured ? "새 키로 교체" : props.placeholder}
          onChange={(e) => setValue(e.target.value)}
          autoComplete="off"
        />
        <button
          className="btn shrink-0"
          disabled={!value.trim() || props.busy}
          onClick={async () => {
            if (await props.onSave(value.trim())) setValue("");
          }}
        >
          {props.busy ? <Loader2 size={13} className="animate-spin" /> : null} 저장
        </button>
        {props.configured && (
          <button className="btn shrink-0 hover:text-danger!" disabled={props.busy} onClick={() => void props.onClear()}>
            삭제
          </button>
        )}
      </div>
    </div>
  );
}
