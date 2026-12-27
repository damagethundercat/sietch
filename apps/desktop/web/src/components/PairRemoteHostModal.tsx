import { Loader2, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api, errorText } from "../api";
import { osLabel, parsePairingOffer, type PairingOffer } from "../lib/hosts";
import type { HostEntry } from "../types";
import { ModalSurface } from "./ModalSurface";
import { button, field, iconButton, pill } from "./pluginUi";

/** Connects this device to another one with a code made there. */
export function PairRemoteHostModal({ onClose, onPaired }: { onClose: () => void; onPaired: (host: HostEntry) => void }) {
  const [code, setCode] = useState("");
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");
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
  const error = invalid || failure;

  async function submit() {
    if (!offer || busy) return;
    setBusy(true);
    setFailure("");
    try {
      // Checked again: the code may have expired while the form was open.
      parsePairingOffer(code);
    } catch (err) {
      setBusy(false);
      return setFailure(errorText(err));
    }
    try {
      const host = await api.pairRemoteHost(code.trim(), name.trim() || undefined);
      if (live.current) onPaired(host);
    } catch (err) {
      if (live.current) setFailure(`연결하지 못했습니다. ${offer.relayUrl ? "호스트가 켜져 있고 릴레이에 연결되어 있는지" : "호스트가 켜져 있고 같은 네트워크에 있는지"}, 코드가 아직 유효한지 확인하세요. (${errorText(err)})`);
    } finally {
      if (live.current) setBusy(false);
    }
  }

  return (
    <ModalSurface aria-label="원격 호스트 연결" className="fixed inset-0 z-[70] flex items-center justify-center bg-scrim"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClose={(e) => { if (!e.currentTarget.open) onClose(); }}
      onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <form className="glass-panel pop-in w-[min(460px,calc(100vw-32px))] rounded-[14px] border-[0.5px] border-line-2 bg-sheet break-keep shadow-[0_20px_48px_rgb(0_0_0/55%),0_2px_8px_rgb(0_0_0/30%)]"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}>
        <header className="flex h-[48px] items-center justify-between border-b-[0.5px] border-line pr-2.5 pl-5">
          <h2 className="text-[14px] font-semibold text-fg">원격 호스트 연결</h2>
          <button type="button" className={iconButton} title="닫기 (Esc)" aria-label="닫기" onClick={onClose}><X size={16} /></button>
        </header>
        <div className="space-y-4 px-5 py-4">
          <p className="text-[12px] leading-5 text-fg-muted">연결할 기기의 Sietch에서 설정 → 원격 접속 → 페어링 코드 생성을 누른 뒤 코드를 붙여넣으세요.</p>
          <label className="block space-y-1.5">
            <span className="block text-[12.5px] font-medium text-fg">페어링 코드</span>
            <textarea autoFocus rows={4} spellCheck={false} placeholder="sietch://pair#offer=…" value={code} disabled={busy}
              aria-invalid={!!invalid} aria-describedby="pair-status"
              className={`${field} scroll-thin block h-auto! w-full resize-none py-2 font-mono leading-[18px] break-all`}
              onChange={(e) => {
                setCode(e.target.value);
                setFailure("");
              }}
              onKeyDown={(e) => {
                if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
                e.preventDefault();
                void submit();
              }} />
          </label>
          <label className="block space-y-1.5">
            <span className="block text-[12.5px] font-medium text-fg">표시 이름 <span className="font-normal text-fg-muted">(선택)</span></span>
            <input className={`${field} w-full`} maxLength={40} placeholder={offer?.name ?? "예: 작업실 PC"} value={name} disabled={busy} onChange={(e) => setName(e.target.value)} />
          </label>
          <div id="pair-status" role={error ? "alert" : "status"} className={`flex min-h-[18px] items-center gap-2 text-[12px] leading-[18px] [overflow-wrap:anywhere] ${error ? "text-danger" : "text-fg-muted"}`}>
            {error || (offer && (
              <>
                <span className="min-w-0 truncate">{[offer.name ?? "이름 없는 호스트", offer.platform && osLabel(offer.platform)].filter(Boolean).join(" · ")}</span>
                <span className={pill}>{!offer.relayUrl ? "직접 연결" : offer.directUrls.length ? "직접 연결 + 릴레이" : "릴레이 연결"}</span>
              </>
            ))}
          </div>
        </div>
        <footer className="flex justify-end gap-2 border-t-[0.5px] border-line px-5 py-3">
          <button type="button" className={`${button} btn-ghost`} onClick={onClose}>취소</button>
          <button className={`${button} ${offer ? "btn-primary" : ""}`} disabled={!offer || busy}>
            {busy && <Loader2 size={13} className="animate-spin" />}{busy ? "연결 중…" : "연결"}
          </button>
        </footer>
      </form>
    </ModalSurface>
  );
}
