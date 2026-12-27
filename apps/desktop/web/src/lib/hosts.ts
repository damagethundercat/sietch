import type { HostEntry } from "../types";

export const LOCAL_HOST_ID = "local";

/**
 * Identifies a Space across hosts, since two machines can use the same path. Local Spaces keep their bare path,
 * so everything stored under it before remote hosts existed still applies.
 */
export const spaceKey = (hostId: string, spaceDir: string) => (hostId === LOCAL_HOST_ID ? spaceDir : `${hostId}::${spaceDir}`);

const OS_LABELS: Record<string, string> = { windows: "Windows", macos: "macOS", linux: "Linux" };
export const osLabel = (platform: string) => OS_LABELS[platform.toLowerCase()] ?? platform;

const OFFER_PREFIX = "sietch://pair#offer=";

export interface PairingOffer {
  name?: string;
  platform?: string;
  serverId: string;
  expiresAt?: string;
  /** At least one way in: an address of the host, a relay, or both. */
  directUrls: string[];
  relayUrl?: string;
}

function socketUrl(text: string): URL | null {
  try {
    const url = new URL(text);
    return /^wss?:$/.test(url.protocol) && url.hostname ? url : null;
  } catch {
    return null;
  }
}

/** The base address of a relay. The daemon takes no credentials or query in it. */
export const isRelayUrl = (text: string): boolean => /^wss?:\/\/[^?#@]+$/.test(text) && !!socketUrl(text);

/** Reads a pairing URI. Throws a message for the user when it cannot be used. The daemon has the last word. */
export function parsePairingOffer(uri: string, now = Date.now()): PairingOffer {
  const text = uri.trim();
  if (!text.startsWith(OFFER_PREFIX)) throw new Error("sietch://pair#offer= 로 시작하는 페어링 코드를 붙여넣으세요");
  let raw: Record<string, unknown>;
  try {
    const base64 = text.slice(OFFER_PREFIX.length).replace(/-/g, "+").replace(/_/g, "/");
    raw = JSON.parse(new TextDecoder().decode(Uint8Array.from(atob(base64), (c) => c.charCodeAt(0))));
  } catch {
    throw new Error("페어링 코드가 손상되었습니다. 전체를 다시 복사하세요");
  }
  const string = (key: string) => (typeof raw?.[key] === "string" && raw[key] ? (raw[key] as string) : undefined);
  const serverId = string("serverId");
  if (!serverId || !string("daemonPubKey") || !string("pairingToken")) throw new Error("페어링 코드가 손상되었습니다. 전체를 다시 복사하세요");
  const expiresAt = string("expiresAt");
  if (expiresAt && Date.parse(expiresAt) <= now) throw new Error("만료된 페어링 코드입니다. 호스트에서 새 코드를 만드세요");
  const directUrls = Array.isArray(raw.directUrls) ? raw.directUrls : [];
  const relayUrl = string("relayUrl");
  if (!directUrls.every((url) => typeof url === "string" && socketUrl(url)) || (relayUrl && !isRelayUrl(relayUrl)))
    throw new Error("페어링 코드의 연결 주소가 올바르지 않습니다. 호스트에서 새 코드를 만드세요");
  if (!directUrls.length && !relayUrl) throw new Error("페어링 코드에 연결할 주소가 없습니다. 호스트에서 새 코드를 만드세요");
  return { directUrls, relayUrl, serverId, name: string("name"), platform: string("platform"), expiresAt };
}

/** The inverse, for the browser preview. */
export function formatPairingOffer(offer: Record<string, unknown>): string {
  const bytes = new TextEncoder().encode(JSON.stringify(offer));
  return OFFER_PREFIX + btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

/** Stands in until the host list has loaded, or when it cannot. */
export const fallbackLocalHost = (): HostEntry => {
  const ua = typeof navigator === "undefined" ? "" : navigator.userAgent;
  return {
    id: LOCAL_HOST_ID, name: "이 기기", isLocal: true, serverId: "", hostname: "", version: "", gpuBusy: false,
    platform: /Mac/i.test(ua) ? "macos" : /Linux/i.test(ua) ? "linux" : "windows", status: "online", transport: "local",
  };
};
