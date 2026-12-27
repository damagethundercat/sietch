import { KeyRound, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { errorText, isRemoteHost, type RemoteAccessOptions } from "../api";
import { copyText } from "../lib/clipboard";
import { isRelayUrl, osLabel } from "../lib/hosts";
import { useHostApi } from "../lib/useHostApi";
import type { PairedClientInfo, RemoteDaemonStatus } from "../types";
import { alert, button, CopyButton, field, heading, InfoRow, quiet, rows, type Toast } from "./pluginUi";

const DEFAULT_PORT = 4790;
const OFFER_TTL_SECS = 300;
/** How often to look for the device that used a code, and at the state of the relay. */
const POLL_MS = 3000;

const validPort = (text: string) => /^\d{1,5}$/.test(text) && Number(text) >= 1 && Number(text) <= 65535;
const clock = (secs: number) => `${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, "0")}`;
/** The key itself, shortened. Keys are long and only compared by eye. */
const shortKey = (key: string) => (key.length > 24 ? `${key.slice(0, 12)}…${key.slice(-8)}` : key);
function dateTime(iso?: string) {
  const date = new Date(iso ?? "");
  return Number.isNaN(date.getTime()) ? null : date.toLocaleString("ko-KR", { dateStyle: "medium", timeStyle: "short" });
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
  const [offer, setOffer] = useState<{ uri: string; until: number } | null>(null);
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
  const apply = (enabled: boolean, message: string) =>
    save({ enabled, port: portOk ? Number(portText) : undefined }, message, () => setPort(undefined));

  const relayText = relayUrl ?? status.relayUrl ?? "";
  const relayNext = relayText.trim();
  const relayOk = !relayNext || isRelayUrl(relayNext);
  const relayDirty = relayOk && (relayNext !== (status.relayUrl ?? "") || secret !== undefined);
  const applyRelay = () => save({ enabled: status.enabled, relayUrl: relayNext || null, relaySecret: secret }, "릴레이 설정을 저장했습니다", () => {
    setRelayUrl(undefined);
    setSecret(undefined);
  });
  const createOffer = () => run("페어링 코드를 만들지 못했습니다", async () => {
    const { offerUri } = await api.createPairingOffer(OFFER_TTL_SECS);
    // Counted on this clock: a remote host's may be off.
    if (live.current) setOffer({ uri: offerUri, until: Date.now() + OFFER_TTL_SECS * 1000 });
  });

  return (
    <>
      {status.error && (
        <div role="alert" className={alert}>
          원격 리스너를 시작하지 못했습니다: {status.error}
        </div>
      )}
      <section>
        <h3 className={`${heading} mb-2 px-1`}>원격 접속</h3>
        <div className={rows}>
          <div className="flex items-center justify-between gap-4 px-4 py-3.5">
            <div className="min-w-0">
              <div className="text-[13.5px] font-medium text-fg">원격 접속 허용 (E2EE)</div>
              <p className="leading-5 text-fg-muted">페어링한 기기만 종단간 암호화로 이 호스트에 연결할 수 있습니다.</p>
              {remoteReadOnly && <p className="leading-5 text-fg-muted">보안을 위해 원격 접속 설정과 기기 페어링·해제는 해당 호스트 기기에서 직접 변경할 수 있습니다.</p>}
            </div>
            <button type="button" role="switch" aria-label="원격 접속 허용" aria-checked={status.enabled} disabled={locked || !portOk} className={`flex shrink-0 rounded-full disabled:opacity-40 ${quiet}`}
              onClick={() => void apply(!status.enabled, status.enabled ? "원격 접속을 껐습니다" : "원격 접속을 허용했습니다")}><span className="switch" /></button>
          </div>
          <form className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5" onSubmit={(e) => {
            e.preventDefault();
            if (portDirty && !locked) void apply(status.enabled, "포트를 저장했습니다");
          }}>
            <div className="min-w-0">
              <div className="text-[13.5px] font-medium text-fg">포트</div>
              <p className={`leading-5 ${portOk ? "text-fg-muted" : "text-danger"}`}>{portOk ? `기본값은 ${DEFAULT_PORT}입니다.` : "1–65535 사이로 입력하세요."}</p>
            </div>
            <div className="flex gap-2">
              <input className={`${field} w-[88px] text-right tabular-nums`} inputMode="numeric" aria-label="포트" aria-invalid={!portOk} value={portText} disabled={locked}
                onChange={(e) => setPort(e.target.value.replace(/\D/g, "").slice(0, 5))} />
              <button className={`${button} ${portDirty && !locked ? "btn-primary" : ""}`} disabled={!portDirty || locked}>적용</button>
            </div>
          </form>
          {status.enabled && (
            <>
              <InfoRow label="공개 키">
                <span className="min-w-0 flex-1 font-mono text-[11.5px] leading-[20px] text-fg-muted select-text" title={status.daemonPubKey}>{shortKey(status.daemonPubKey)}</span>
                <CopyButton label="공개 키 복사" value={status.daemonPubKey} onToast={onToast} />
              </InfoRow>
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
            </>
          )}
        </div>
      </section>

      <section>
        <h3 className={`${heading} mb-2 px-1`}>외부 접속 릴레이 (Relay)</h3>
        <form className={rows} onSubmit={(e) => {
          e.preventDefault();
          if (relayDirty && !locked) void applyRelay();
        }}>
          <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
            <div className="min-w-0 flex-[1_1_200px]">
              <div className="text-[13.5px] font-medium text-fg">릴레이 서버 URL</div>
              <p id="relay-url-help" className={`leading-5 ${relayOk ? "text-fg-muted" : "text-danger"}`}>{relayOk ? "비워 두면 릴레이를 쓰지 않습니다." : "ws:// 또는 wss://로 시작하는 주소를 입력하세요."}</p>
            </div>
            <input className={`${field} flex-[1_1_220px]`} aria-label="릴레이 서버 URL" aria-describedby="relay-url-help" aria-invalid={!relayOk} placeholder="wss://relay.example.com"
              spellCheck={false} autoComplete="off" value={relayText} disabled={locked} onChange={(e) => setRelayUrl(e.target.value)} />
          </div>
          <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
            <div className="min-w-0 flex-[1_1_200px]">
              <div className="text-[13.5px] font-medium text-fg">릴레이 시크릿 (선택)</div>
              <p className="leading-5 text-fg-muted">릴레이 서버가 요구할 때만 입력하세요.</p>
            </div>
            <div className="flex min-w-0 flex-[1_1_220px] gap-2">
              <input type="password" className={`${field} flex-1`} aria-label="릴레이 시크릿" autoComplete="new-password" value={secret ?? ""} disabled={locked}
                placeholder={secret === "" ? "적용하면 삭제됩니다" : status.relaySecretConfigured ? "설정됨 (변경 시 입력)" : "선택 사항"}
                onChange={(e) => setSecret(e.target.value || undefined)} />
              {status.relaySecretConfigured && (
                <button type="button" className={`${button} btn-ghost`} disabled={locked} onClick={() => setSecret(secret === "" ? undefined : "")}>{secret === "" ? "취소" : "초기화"}</button>
              )}
            </div>
          </div>
          {status.enabled && status.relayUrl && status.relayError && (
            <p role="alert" className="px-4 py-3 leading-[18px] text-danger select-text [overflow-wrap:anywhere]">릴레이 연결 오류: {status.relayError}</p>
          )}
          <div className="flex items-center justify-between gap-3 px-4 py-3">
            <span role="status" className="flex min-w-0 items-center gap-2 text-fg-muted">
              {status.enabled && status.relayUrl ? (status.relayConnected || !status.relayError) && (
                <>
                  <span aria-hidden className={`size-[6px] shrink-0 rounded-full ${status.relayConnected ? "bg-emerald-400" : "pulse-dot bg-fg-muted"}`} />
                  {status.relayConnected ? "릴레이 연결됨" : "릴레이 연결 중…"}
                </>
              ) : status.relayUrl && "원격 접속을 허용하면 릴레이에 연결합니다."}
            </span>
            <button className={`${button} ${relayDirty && !locked ? "btn-primary" : ""}`} aria-label="릴레이 설정 적용" disabled={!relayDirty || locked}>적용</button>
          </div>
        </form>
      </section>

      <section>
        <h3 className={`${heading} mb-2 px-1`}>기기 페어링</h3>
        <div className={rows}>
          <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
            <p className="min-w-0 flex-[1_1_220px] leading-5 text-fg-muted">
              {status.enabled ? "다른 기기의 Sietch에서 원격 호스트 연결을 누르고 이 코드를 붙여넣으세요. 5분 동안 한 번만 쓸 수 있습니다." : "원격 접속을 허용하면 페어링 코드를 만들 수 있습니다."}
              {status.enabled && status.relayUrl && <span className="mt-1 block">코드에 릴레이 주소가 포함되어, 카페나 모바일 핫스팟 같은 외부 네트워크의 기기도 포트 포워딩 없이 자동으로 연결됩니다.</span>}
            </p>
            <button className={button} disabled={!status.enabled || locked} onClick={() => void createOffer()}>
              <KeyRound size={13} />{offer ? "새 코드 생성" : "페어링 코드 생성"}
            </button>
          </div>
          {offer && status.enabled && <OfferBox key={offer.uri} {...offer} onExpire={() => setOffer(null)} onToast={onToast} />}
        </div>
      </section>

      <section>
        <h3 className={`${heading} mb-2 px-1`}>페어링된 기기</h3>
        <div className={rows}>
          {!status.pairedClients.length && <p className="px-4 py-3.5 text-fg-muted">페어링된 기기가 없습니다.</p>}
          {status.pairedClients.map((client) => (
            <ClientRow key={client.clientId} client={client} disabled={locked} onRevoke={() => void run("연결을 해제하지 못했습니다", async () => {
              const next = await api.revokePairedClient(client.clientId);
              onToast(`${client.name} 연결을 해제했습니다`);
              if (live.current) setStatus(next);
            })} />
          ))}
        </div>
      </section>
    </>
  );
}

function OfferBox({ uri, until, onExpire, onToast }: { uri: string; until: number; onExpire: () => void; onToast: Toast }) {
  const [left, setLeft] = useState(() => Math.ceil((until - Date.now()) / 1000));
  const [copied, setCopied] = useState(false);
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
  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1400);
    return () => window.clearTimeout(timer);
  }, [copied]);
  return (
    <div className="space-y-2.5 px-4 py-3.5">
      <textarea readOnly rows={4} aria-label="페어링 코드" value={uri} onFocus={(e) => e.currentTarget.select()}
        className={`${field} scroll-thin block h-auto! w-full resize-none py-2 font-mono text-[11.5px]! leading-[18px] break-all`} />
      <div className="flex items-center justify-between gap-3">
        <span role="timer" className="text-fg-muted tabular-nums">{clock(left)} 후 만료</span>
        <button className={`${button} btn-primary`} onClick={() => copyText(uri).then(() => setCopied(true), (err) => onToast(`복사하지 못했습니다: ${errorText(err)}`, "error"))}>
          {copied ? "복사됨" : "복사"}
        </button>
      </div>
    </div>
  );
}

/** Asks once, in place, before cutting a device off. */
function ClientRow({ client, disabled, onRevoke }: { client: PairedClientInfo; disabled: boolean; onRevoke: () => void }) {
  const [asking, setAsking] = useState(false);
  const paired = dateTime(client.pairedAt);
  const seen = dateTime(client.lastSeenAt);
  return (
    <div className="flex items-center gap-3 px-4 py-3">
      <div className="min-w-0 flex-1">
        <div className="flex items-baseline gap-2">
          <span className="truncate text-[13px] font-medium text-fg" title={client.name}>{client.name}</span>
          <span className="shrink-0 text-fg-muted">{osLabel(client.platform)}</span>
        </div>
        <div className="truncate font-mono text-[11px] leading-[18px] text-fg-muted select-text" title={client.publicKeyFingerprint}>{client.publicKeyFingerprint}</div>
        <div className="text-[11.5px] leading-[18px] text-fg-muted tabular-nums">{[paired && `페어링 ${paired}`, seen ? `최근 접속 ${seen}` : "접속 기록 없음"].filter(Boolean).join(" · ")}</div>
      </div>
      {asking ? (
        <button autoFocus className={`${button} text-danger!`} disabled={disabled} aria-label={`${client.name} 연결 해제 확인`} onBlur={() => setAsking(false)} onClick={onRevoke}>해제 확인</button>
      ) : (
        <button className={button} disabled={disabled} aria-label={`${client.name} 연결 해제`} onClick={() => setAsking(true)}>연결 해제</button>
      )}
    </div>
  );
}
