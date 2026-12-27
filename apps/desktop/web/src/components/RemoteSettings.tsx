import { ChevronRight, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { errorText, isRemoteHost, type RemoteAccessOptions } from "../api";
import { copyText } from "../lib/clipboard";
import { isRelayUrl, osLabel } from "../lib/hosts";
import { useHostApi } from "../lib/useHostApi";
import type { PairedClientInfo, RemoteDaemonStatus } from "../types";
import { alert, button, CopyButton, field, heading, InfoRow, linkButton, quiet, rows, type Toast } from "./pluginUi";

const DEFAULT_PORT = 4790;
const OFFER_TTL_SECS = 300;
/** How often to look for the device that used a code, and at the state of the relay. */
const POLL_MS = 3000;

const title = "text-[13.5px] font-medium text-fg";
const danger = "leading-5 text-danger select-text [overflow-wrap:anywhere]";
const validPort = (text: string) => /^\d{1,5}$/.test(text) && Number(text) >= 1 && Number(text) <= 65535;
const clock = (secs: number) => `${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, "0")}`;
/** The key itself, shortened. Keys are long and only compared by eye. */
const shortKey = (key: string) => (key.length > 24 ? `${key.slice(0, 12)}…${key.slice(-8)}` : key);
function dateTime(iso?: string) {
  const date = new Date(iso ?? "");
  return Number.isNaN(date.getTime()) ? null : date.toLocaleString("ko-KR", { dateStyle: "medium", timeStyle: "short" });
}

/**
 * Copies a text that is still on its way. WebKit only lets a click write to the clipboard at once, so the write
 * starts now and gets the text later.
 */
async function copyPending(text: Promise<string>) {
  try {
    const blob = text.then((t) => new Blob([t], { type: "text/plain" }));
    blob.catch(() => {});
    await navigator.clipboard.write([new ClipboardItem({ "text/plain": blob })]);
  } catch {
    await copyText(await text);
  }
}

/** How other devices reach the host shown in Settings. */
export function RemoteSettings({ onToast }: { onToast: Toast }) {
  const api = useHostApi();
  const [status, setStatus] = useState<RemoteDaemonStatus | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [port, setPort] = useState<string>();
  const [relayUrl, setRelayUrl] = useState<string>();
  /** Undefined leaves the stored secret alone, a blank one deletes it. */
  const [secret, setSecret] = useState<string>();
  const [offer, setOffer] = useState<{ uri: string; until: number; shown: boolean } | null>(null);
  const [advanced, setAdvanced] = useState(false);
  const advancedId = useId();
  const live = useRef(true);
  /** Goes up with every change, so a slower read cannot bring the old state back. */
  const version = useRef(0);

  const load = useCallback(async () => {
    const before = version.current;
    try {
      const next = await api.getRemoteDaemonStatus();
      if (!live.current || before !== version.current) return;
      setStatus(next);
      setError("");
    } catch (err) {
      if (live.current && before === version.current) setError(errorText(err));
    }
  }, [api]);
  useEffect(() => {
    live.current = true;
    void load();
    return () => { live.current = false; };
  }, [load]);

  async function run(failure: string, task: () => Promise<void>) {
    if (busy) return;
    setBusy(true);
    version.current++;
    try {
      await task();
    } catch (err) {
      onToast(`${failure}: ${errorText(err)}`, "error");
    } finally {
      // A read from before the change may still be on its way.
      version.current++;
      if (live.current) setBusy(false);
    }
  }

  const clients = status?.pairedClients.map((c) => c.clientId).join() ?? "";
  const clientsBefore = useRef("");
  const polling = !!offer || !!(status?.enabled && status.relayUrl);
  useEffect(() => {
    if (!polling) return;
    const timer = window.setInterval(() => void load(), POLL_MS);
    return () => window.clearInterval(timer);
  }, [polling, load]);
  useEffect(() => {
    const known = new Set(clientsBefore.current.split(","));
    const added = offer && status?.pairedClients.find((c) => !known.has(c.clientId));
    clientsBefore.current = clients;
    if (!added) return;
    // The code works once.
    setOffer(null);
    onToast(`${added.name} 기기가 연결되었습니다`);
  }, [clients]); // eslint-disable-line react-hooks/exhaustive-deps

  const relayError = status?.enabled && status.relayUrl && !status.relayConnected ? status.relayError : undefined;
  const failing = !!(status?.error || relayError);
  // Opens where the fix is. It never closes by itself, since a relay that keeps retrying clears its error each time.
  useEffect(() => {
    if (failing) setAdvanced(true);
  }, [failing]);

  if (!status) return (
    <div role={error ? "alert" : "status"} className={`${alert} flex items-center justify-between gap-3`}>
      {/embedded mode/i.test(error) ? "백그라운드 데몬(sietchd) 없이 실행 중이라 원격 접속을 쓸 수 없습니다. sietchd가 앱과 함께 설치되어 있는지 확인한 뒤 앱을 다시 시작하세요."
        : error ? `원격 접속 상태를 불러오지 못했습니다. ${error}` : "원격 접속 상태를 불러오는 중…"}
      {error && <button className={button} onClick={() => void load()}><RefreshCw size={13} />다시 확인</button>}
    </div>
  );

  const remoteReadOnly = isRemoteHost();
  const locked = busy || remoteReadOnly;
  const portText = port ?? String(status.port || DEFAULT_PORT);
  const portOk = validPort(portText);
  const portDirty = portOk && Number(portText) !== status.port;
  const save = (opts: RemoteAccessOptions, message: string, done: () => void) => run("원격 접속 설정을 저장하지 못했습니다", async () => {
    const next = await api.setRemoteAccess(opts);
    onToast(message);
    if (!live.current) return;
    setStatus(next);
    done();
    // The code carries the addresses of before.
    setOffer(null);
  });

  const relayText = relayUrl ?? status.relayUrl ?? "";
  const relayNext = relayText.trim();
  const relayOk = !relayNext || isRelayUrl(relayNext);
  const relayDirty = relayOk && (relayNext !== (status.relayUrl ?? "") || secret !== undefined);
  const applyRelay = () => save({ enabled: status.enabled, relayUrl: relayNext || null, relaySecret: secret }, "릴레이 설정을 저장했습니다", () => {
    setRelayUrl(undefined);
    setSecret(undefined);
  });
  const createOffer = () => run("페어링 코드를 만들지 못했습니다", async () => {
    const created = api.createPairingOffer(OFFER_TTL_SECS);
    const copying = copyPending(created.then((o) => o.offerUri)).then(() => true, () => false);
    const { offerUri } = await created;
    const copied = await copying;
    // Counted on this clock: a remote host's may be off. A code that was not copied has to be seen.
    if (live.current) setOffer({ uri: offerUri, until: Date.now() + OFFER_TTL_SECS * 1000, shown: !copied });
    if (copied) onToast("페어링 코드를 복사했습니다 (5분 유효)");
    else onToast("코드를 자동으로 복사하지 못했습니다. 표시된 코드를 직접 복사하세요", "error");
  });

  return (
    <>
      <section>
        <h3 className={`${heading} mb-2 px-1`}>원격 접속</h3>
        <div className={rows}>
          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
            <div className="min-w-0">
              <div className={title}>원격 접속 허용</div>
              <p className="leading-5 text-fg-muted">{remoteReadOnly ? "이 설정은 해당 기기에서 직접 변경할 수 있습니다." : "다른 기기의 Sietch에서 이 기기의 Space와 GPU를 사용할 수 있습니다."}</p>
            </div>
            <button type="button" role="switch" aria-label="원격 접속 허용" aria-checked={status.enabled} disabled={locked} className={`flex shrink-0 rounded-full disabled:opacity-40 ${quiet}`}
              onClick={() => void save({ enabled: !status.enabled }, status.enabled ? "원격 접속을 껐습니다" : "원격 접속을 허용했습니다", () => {})}><span className="switch" /></button>
          </div>
          {status.error && <p role="alert" className={`px-4 py-3 ${danger}`}>원격 접속을 시작하지 못했습니다: {status.error}</p>}
          {status.enabled && (
            <div className="px-4 py-3.5">
              <div className="flex items-center justify-between gap-4">
                <div className="min-w-0">
                  <div className={title}>기기 연결</div>
                  <p className="leading-5 text-fg-muted">복사한 코드를 연결할 기기의 Sietch에 붙여넣으세요.</p>
                </div>
                <button type="button" className={button} disabled={locked} onClick={() => void createOffer()}>페어링 코드 복사</button>
              </div>
              {offer && <ActiveOffer key={offer.uri} {...offer} onExpire={() => setOffer(null)} onToast={onToast} />}
            </div>
          )}
          {relayError ? <p role="alert" className={`px-4 py-3 ${danger}`}>릴레이에 연결하지 못했습니다: {relayError}</p>
            : status.enabled && status.relayUrl && (
              <div role="status" className="flex items-center gap-2 px-4 py-2.5 text-fg-muted">
                <span aria-hidden className={`size-[6px] shrink-0 rounded-full ${status.relayConnected ? "bg-emerald-400" : "pulse-dot bg-fg-muted"}`} />
                {status.relayConnected ? "릴레이 연결됨" : "릴레이 연결 중…"}
              </div>
            )}
        </div>
      </section>

      <section>
        <h3 className={`${heading} mb-2 px-1`}>연결된 기기</h3>
        <div className={rows}>
          {!status.pairedClients.length && <p className="px-4 py-3.5 text-fg-muted">아직 연결된 기기가 없습니다.</p>}
          {status.pairedClients.map((client) => (
            <ClientRow key={client.clientId} client={client} disabled={locked} onRevoke={() => void run("연결을 해제하지 못했습니다", async () => {
              const next = await api.revokePairedClient(client.clientId);
              onToast(`${client.name} 연결을 해제했습니다`);
              if (live.current) setStatus(next);
            })} />
          ))}
        </div>
      </section>

      <section>
        <button type="button" className={linkButton} aria-expanded={advanced} aria-controls={advanced ? advancedId : undefined} onClick={() => setAdvanced(!advanced)}>
          <ChevronRight size={13} aria-hidden className={`shrink-0 transition-transform ${advanced ? "rotate-90" : ""}`} />고급 네트워크 설정
        </button>
        {advanced && (
          <div id={advancedId} className={`${rows} mt-2`}>
            <form className="flex items-center justify-between gap-4 px-4 py-3.5" onSubmit={(e) => {
              e.preventDefault();
              if (portDirty && !locked) void save({ enabled: status.enabled, port: Number(portText) }, "포트를 저장했습니다", () => setPort(undefined));
            }}>
              <div className="min-w-0">
                <div className="text-fg">포트</div>
                {!portOk && <p className={danger}>1–65535 사이로 입력하세요.</p>}
              </div>
              <div className="flex gap-2">
                <input className={`${field} w-[88px] text-right tabular-nums`} inputMode="numeric" aria-label="포트" aria-invalid={!portOk} placeholder={String(DEFAULT_PORT)} value={portText} disabled={locked}
                  onChange={(e) => setPort(e.target.value.replace(/\D/g, "").slice(0, 5))} />
                <button className={`${button} ${portDirty && !locked ? "btn-primary" : ""}`} aria-label="포트 적용" disabled={!portDirty || locked}>적용</button>
              </div>
            </form>
            <form className="space-y-2.5 px-4 py-3.5" onSubmit={(e) => {
              e.preventDefault();
              if (relayDirty && !locked) void applyRelay();
            }}>
              <div>
                <div className="text-fg">외부 접속 릴레이</div>
                <p id="relay-url-help" className={relayOk ? "leading-5 text-fg-muted" : danger}>{relayOk ? "다른 네트워크에서도 연결할 때 씁니다. 비워 두면 사용하지 않습니다." : "ws:// 또는 wss://로 시작하는 주소를 입력하세요."}</p>
              </div>
              <input className={`${field} w-full`} aria-label="릴레이 서버 URL" aria-describedby="relay-url-help" aria-invalid={!relayOk} placeholder="wss://relay.example.com"
                spellCheck={false} autoComplete="off" value={relayText} disabled={locked} onChange={(e) => setRelayUrl(e.target.value)} />
              <div className="flex gap-2">
                <input type="password" className={`${field} flex-1`} aria-label="릴레이 시크릿" autoComplete="new-password" value={secret ?? ""} disabled={locked}
                  placeholder={secret === "" ? "적용하면 삭제됩니다" : status.relaySecretConfigured ? "시크릿 설정됨 (변경 시 입력)" : "시크릿 (선택)"}
                  onChange={(e) => setSecret(e.target.value || undefined)} />
                {status.relaySecretConfigured && (
                  <button type="button" className={`${button} btn-ghost`} disabled={locked} onClick={() => setSecret(secret === "" ? undefined : "")}>{secret === "" ? "취소" : "초기화"}</button>
                )}
                <button className={`${button} ${relayDirty && !locked ? "btn-primary" : ""}`} aria-label="릴레이 설정 적용" disabled={!relayDirty || locked}>적용</button>
              </div>
            </form>
            <InfoRow label="공개 키">
              <span className="min-w-0 flex-1 font-mono text-[11.5px] leading-[20px] text-fg-muted select-text" title={status.daemonPubKey}>{shortKey(status.daemonPubKey)}</span>
              <CopyButton label="공개 키 복사" value={status.daemonPubKey} onToast={onToast} />
            </InfoRow>
            {status.enabled && (
              <InfoRow label="직접 연결">
                <ul className="min-w-0 flex-1 space-y-1">
                  {status.directUrls.map((url) => (
                    <li key={url} className="flex items-center gap-2">
                      <span className="min-w-0 flex-1 font-mono text-[11.5px] leading-[20px] text-fg-muted select-text [overflow-wrap:anywhere]">{url}</span>
                      <CopyButton label="주소 복사" value={url} onToast={onToast} />
                    </li>
                  ))}
                  {!status.directUrls.length && <li className="leading-[20px] text-fg-muted">사용할 수 있는 네트워크 주소가 없습니다</li>}
                </ul>
              </InfoRow>
            )}
          </div>
        )}
      </section>
    </>
  );
}

/** The code that is out. The text itself stays hidden, since copying is all it is for. */
function ActiveOffer({ uri, until, shown, onExpire, onToast }: { uri: string; until: number; shown: boolean; onExpire: () => void; onToast: Toast }) {
  const [left, setLeft] = useState(() => Math.ceil((until - Date.now()) / 1000));
  const [open, setOpen] = useState(shown);
  const expire = useRef(onExpire);
  expire.current = onExpire;
  useEffect(() => {
    const timer = window.setInterval(() => {
      const next = Math.ceil((until - Date.now()) / 1000);
      setLeft(Math.max(0, next));
      if (next <= 0) expire.current();
    }, 500);
    return () => window.clearInterval(timer);
  }, [until]);
  return (
    <div className="mt-2.5 space-y-2">
      <div className="flex items-center gap-3 text-fg-muted">
        <span role="timer" className="mr-auto tabular-nums">코드 유효 · {clock(left)}</span>
        <button type="button" className={linkButton} onClick={() => copyText(uri).then(() => onToast("페어링 코드를 복사했습니다"), (err) => onToast(`복사하지 못했습니다: ${errorText(err)}`, "error"))}>다시 복사</button>
        <button type="button" className={linkButton} aria-expanded={open} onClick={() => setOpen(!open)}>{open ? "코드 숨기기" : "코드 보기"}</button>
      </div>
      {open && <textarea readOnly rows={3} aria-label="페어링 코드" value={uri} onFocus={(e) => e.currentTarget.select()}
        className={`${field} scroll-thin block h-auto! w-full resize-none py-2 font-mono text-[11.5px]! leading-[18px] break-all`} />}
    </div>
  );
}

/** Asks once, in place, before cutting a device off. */
function ClientRow({ client, disabled, onRevoke }: { client: PairedClientInfo; disabled: boolean; onRevoke: () => void }) {
  const [asking, setAsking] = useState(false);
  const paired = dateTime(client.pairedAt);
  const seen = dateTime(client.lastSeenAt);
  return (
    <div className="flex items-center gap-3 px-4 py-2.5">
      <div className="min-w-0 flex-1" title={[`키 지문 ${client.publicKeyFingerprint}`, paired && `페어링 ${paired}`].filter(Boolean).join("\n")}>
        <div className="truncate text-[13px] font-medium text-fg">{client.name}</div>
        <div className="truncate leading-[18px] text-fg-muted tabular-nums">{osLabel(client.platform)}{seen && ` · 최근 연결 ${seen}`}</div>
      </div>
      {asking ? (
        <button autoFocus className={`${button} text-danger!`} disabled={disabled} aria-label={`${client.name} 연결 해제 확인`} onBlur={() => setAsking(false)} onClick={onRevoke}>해제 확인</button>
      ) : (
        <button className={`${button} btn-ghost`} disabled={disabled} aria-label={`${client.name} 연결 해제`} onClick={() => setAsking(true)}>해제</button>
      )}
    </div>
  );
}
