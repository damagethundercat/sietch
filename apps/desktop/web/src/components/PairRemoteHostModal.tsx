import { Loader2, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api, errorText } from "../api";
import { osLabel, parsePairingOffer, type PairingOffer } from "../lib/hosts";
import type { HostEntry } from "../types";
import { ModalSurface } from "./ModalSurface";
import { button, field, iconButton, type Toast } from "./pluginUi";

/** Connects this device to another one with a code made there. */
export function PairRemoteHostModal({ onClose, onPaired, onToast }: { onClose: () => void; onPaired: (host: HostEntry) => void; onToast: Toast }) {
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  /** `detail` is what the system said. It is only a tooltip. */
  const [failure, setFailure] = useState<{ text: string; detail?: string } | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => { live.current = false; };
  }, []);

  let offer: PairingOffer | undefined;
  let invalid = "";
  if (code.trim()) {
    try {
      offer = parsePairingOffer(code);
    } catch (err) {
      invalid = errorText(err);
    }
  }
  const error = invalid || failure?.text;

  function change(text: string) {
    setCode(text);
    setFailure(null);
  }

  async function paste() {
    try {
      const text = (await navigator.clipboard.readText()).trim();
      if (!live.current) return;
      if (text) change(text);
      else onToast("클립보드가 비어 있습니다");
    } catch {
      onToast("클립보드를 읽지 못했습니다. 입력칸에 직접 붙여넣으세요", "error");
    }
    // Enter connects from here.
    input.current?.focus();
  }

  async function submit() {
    if (!offer || busy) return;
    try {
      // Checked again: the code may have expired while the form was open.
      parsePairingOffer(code);
    } catch (err) {
      return setFailure({ text: errorText(err) });
    }
    setBusy(true);
    setFailure(null);
    try {
      const host = await api.pairRemoteHost(code.trim());
      if (live.current) onPaired(host);
    } catch (err) {
      if (live.current) setFailure({ text: "연결하지 못했습니다. 기기가 켜져 있는지 확인하고 새 코드로 다시 시도하세요.", detail: errorText(err) });
    } finally {
      if (live.current) setBusy(false);
    }
  }

  return (
    <ModalSurface aria-label="원격 기기 연결" className="fixed inset-0 z-[70] flex items-center justify-center bg-scrim"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClose={(e) => { if (!e.currentTarget.open) onClose(); }}
      onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <form className="glass-panel pop-in w-[min(400px,calc(100vw-32px))] rounded-[14px] border-[0.5px] border-line-2 bg-sheet px-5 pt-3.5 pb-4 text-[12px] break-keep shadow-[0_20px_48px_rgb(0_0_0/55%),0_2px_8px_rgb(0_0_0/30%)]"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}>
        <header className="-mr-2.5 flex items-center justify-between">
          <h2 className="text-[14px] font-semibold text-fg">원격 기기 연결</h2>
          <button type="button" className={iconButton} title="닫기 (Esc)" aria-label="닫기" onClick={onClose}><X size={16} /></button>
        </header>
        <p id="pair-help" className="mt-0.5 leading-5 text-fg-muted">연결할 기기의 설정 → 원격 접속에서 복사한 코드를 붙여넣으세요.</p>
        <div className="mt-3.5 flex gap-2">
          <input ref={input} autoFocus className={`${field} flex-1 font-mono`} aria-label="페어링 코드" aria-describedby="pair-help pair-status" aria-invalid={!!invalid}
            placeholder="sietch://pair#offer=..." spellCheck={false} autoComplete="off" value={code} disabled={busy} onChange={(e) => change(e.target.value)} />
          <button type="button" className={button} disabled={busy} onClick={() => void paste()}>붙여넣기</button>
        </div>
        <div className="mt-3.5 flex min-h-8 items-center justify-between gap-4">
          <div id="pair-status" role={error ? "alert" : "status"} title={failure?.detail} className={`min-w-0 leading-[18px] [overflow-wrap:anywhere] ${error ? "text-danger" : "text-fg-soft"}`}>
            {error || (offer && (
              <>
                {offer.name ?? "이름 없는 기기"}{offer.platform && ` (${osLabel(offer.platform)})`} · 연결 준비됨
                {offer.relayUrl && <span className="ml-1.5 text-fg-muted">릴레이</span>}
              </>
            ))}
          </div>
          <button className={`${button} ${offer ? "btn-primary" : ""}`} disabled={!offer || busy}>
            {busy && <Loader2 size={13} className="animate-spin" />}{busy ? "연결 중…" : "연결"}
          </button>
        </div>
      </form>
    </ModalSurface>
  );
}
