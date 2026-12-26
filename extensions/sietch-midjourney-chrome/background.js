"use strict";
// The only script that talks to the Sietch bridge: a web page origin is rejected there.
importScripts("shared.js");

const DEFAULT_BRIDGE = "http://127.0.0.1:47621";
const MENU_ID = "sietch-send-image";
const PING_TIMEOUT = 40000;
const MIN_RETRY = 1000;
const MAX_RETRY = 10000;
/** The bridge accepts 64 MiB per request. */
const MAX_BODY = 60 * 1024 * 1024;
/** Pause between two image downloads, so a large selection never bursts the CDN. */
const DOWNLOAD_GAP = 150;

/* --------------------------------------------------------------- settings */
// Content scripts get what they need by message, so the token stays out of the page process.
chrome.storage.local.setAccessLevel({ accessLevel: "TRUSTED_CONTEXTS" }).catch(console.error);

async function settings() {
  const stored = await chrome.storage.local.get(["bridgeUrl", "token", "overlayEnabled", "queueExpanded"]);
  return {
    bridgeUrl: stored.bridgeUrl || DEFAULT_BRIDGE,
    token: stored.token || "",
    overlayEnabled: stored.overlayEnabled !== false,
    queueExpanded: stored.queueExpanded === true,
  };
}
/** The extension may only reach 127.0.0.1. */
function normalizeBridge(value) {
  let url;
  try {
    url = new URL(value.trim() || DEFAULT_BRIDGE);
  } catch {
    throw new Error("브리지 주소를 확인하세요.");
  }
  if (url.hostname === "localhost") url.hostname = "127.0.0.1";
  if (url.protocol !== "http:" || url.hostname !== "127.0.0.1") {
    throw new Error("브리지 주소는 http://127.0.0.1:포트 형식이어야 합니다.");
  }
  return url.origin;
}
async function saveSettings({ bridgeUrl, token, overlayEnabled }) {
  const next = {};
  if (bridgeUrl != null) next.bridgeUrl = normalizeBridge(bridgeUrl);
  if (token != null) next.token = token.trim();
  if (overlayEnabled != null) next.overlayEnabled = overlayEnabled;
  await chrome.storage.local.set(next);
  if (next.bridgeUrl != null || next.token != null) await reconnect();
  await broadcast();
}

/** Pages may change this display preference only. The bridge settings stay popup-only. */
async function setUiPref({ queueExpanded }) {
  if (typeof queueExpanded !== "boolean") throw new Error("잘못된 화면 설정입니다.");
  await chrome.storage.local.set({ queueExpanded });
  await broadcast();
}

/* ----------------------------------------------------------------- bridge */
async function api({ bridgeUrl, token }, path, { method = "GET", body, timeout = 15000 } = {}) {
  let response;
  try {
    response = await fetch(bridgeUrl + path, {
      method,
      headers: { "X-Sietch-Bridge-Token": token, ...(body && { "Content-Type": "application/json" }) },
      body: body && JSON.stringify(body),
      cache: "no-store",
      signal: AbortSignal.timeout(timeout),
    });
  } catch {
    throw new Error("Sietch 브리지에 연결할 수 없습니다.");
  }
  if (response.ok) return response;
  const text = await response.text().catch(() => "");
  let detail = text;
  try {
    detail = JSON.parse(text).error;
  } catch {
    // The bridge also answers in plain text.
  }
  const known = {
    401: "페어링 토큰이 올바르지 않습니다.",
    403: "브리지가 이 확장을 거부했습니다.",
    404: "항목을 찾을 수 없습니다.",
    413: "이미지 용량이 너무 큽니다.",
  };
  const suffix = typeof detail === "string" && detail && detail.length < 200 ? ": " + detail : "";
  const message = known[response.status] || `브리지 오류 ${response.status}${suffix}`;
  throw Object.assign(new Error(message), { status: response.status });
}

/** What the page and the popup show. Rebuilt from the bridge whenever the worker wakes up. */
let live = { state: null, connected: false, needsToken: false, error: "" };
/** AbortController of the current connection, null while there is none. */
let link = null;
let connecting = null;
let retryTimer = 0;
let retryDelay = MIN_RETRY;

async function broadcast() {
  const { overlayEnabled, queueExpanded } = await settings();
  const message = { type: "SIETCH_STATE", ...live, overlayEnabled, queueExpanded };
  chrome.runtime.sendMessage(message).catch(() => {});
  for (const tab of await chrome.tabs.query({ url: MJ.TAB_URLS })) {
    chrome.tabs.sendMessage(tab.id, message).catch(() => {});
  }
}
function publish(next) {
  if (JSON.stringify(next) === JSON.stringify(live)) return;
  live = next;
  void broadcast();
}
const online = (state) => publish({ state, connected: true, needsToken: false, error: "" });
const offline = (error, needsToken) => publish({ state: null, connected: false, needsToken, error });

/** Resolves after the first answer of the bridge, or at once while the stream is open. */
function ensureConnected() {
  if (connecting) return connecting;
  if (link) return Promise.resolve();
  const run = connect().finally(() => {
    if (connecting === run) connecting = null;
  });
  connecting = run;
  return run;
}
function reconnect() {
  link?.abort();
  link = connecting = null;
  retryDelay = MIN_RETRY;
  return ensureConnected();
}
function retryLater() {
  clearTimeout(retryTimer);
  retryTimer = setTimeout(ensureConnected, retryDelay);
  retryDelay = Math.min(retryDelay * 2, MAX_RETRY);
}
async function connect() {
  clearTimeout(retryTimer);
  const own = new AbortController();
  link = own;
  const config = await settings();
  let state = null;
  let failure = null;
  if (config.token) {
    try {
      state = await (await api(config, "/api/state")).json();
    } catch (error) {
      failure = error;
    }
  } else {
    failure = Object.assign(new Error("페어링 토큰을 입력하세요."), { status: 401 });
  }
  if (own.signal.aborted) return;
  if (failure) {
    link = null;
    const rejected = failure.status === 401 || failure.status === 403;
    offline(failure.message, rejected);
    // A wrong token is tried again by the page heartbeat only.
    if (!rejected) retryLater();
    return;
  }
  online(state);
  void listen(config, own);
}
/** Reads the event stream. When it breaks, the retry loop polls /api/state instead. */
async function listen({ bridgeUrl, token }, own) {
  let watchdog = 0;
  const alive = () => {
    clearTimeout(watchdog);
    watchdog = setTimeout(() => own.abort(), PING_TIMEOUT);
  };
  try {
    alive();
    const response = await fetch(`${bridgeUrl}/api/events?token=${encodeURIComponent(token)}`, {
      headers: { Accept: "text/event-stream" },
      cache: "no-store",
      signal: own.signal,
    });
    if (!response.ok) throw new Error("HTTP " + response.status);
    const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
    let buffer = "";
    for (;;) {
      const { value, done } = await reader.read();
      if (done || link !== own) break;
      alive();
      // A chunk may end between \r and \n, so carriage returns are dropped first.
      buffer += value.replaceAll("\r", "");
      const blocks = buffer.split("\n\n");
      buffer = blocks.pop();
      for (const block of blocks) readEvent(block);
    }
  } catch {
    // Handled below, like a stream that simply ended.
  }
  clearTimeout(watchdog);
  if (link !== own) return;
  own.abort();
  link = null;
  retryLater();
}
function readEvent(block) {
  let name = "message";
  const data = [];
  for (const line of block.split("\n")) {
    if (line.startsWith("event:")) name = line.slice(6).trim();
    else if (line.startsWith("data:")) data.push(line.slice(5).replace(/^ /, ""));
  }
  if (name !== "state") return;
  try {
    online(JSON.parse(data.join("\n")));
    retryDelay = MIN_RETRY;
  } catch {
    // Skip a damaged event. The next one carries the whole state again.
  }
}

/* ---------------------------------------------------------------- prompts */
const promptPath = (id) => "/api/prompts/" + encodeURIComponent(id);

/** The stream reports changes too. Asking directly also covers a broken stream. */
async function refresh(config) {
  if (live.connected) online(await (await api(config, "/api/state")).json());
}
async function changePrompt(path, method) {
  const config = await settings();
  await api(config, path, { method });
  await refresh(config);
}
async function dismissPrompts({ ids }) {
  if (!Array.isArray(ids) || !ids.every((id) => id && typeof id === "string")) throw new Error("지울 프롬프트를 확인하세요.");
  const config = await settings();
  let failure = null;
  for (const id of new Set(ids)) {
    try {
      await api(config, promptPath(id), { method: "DELETE" });
    } catch (error) {
      if (error.status === 404) continue; // Already gone.
      failure = error;
      break;
    }
  }
  // Also after a failure, because some prompts may be gone by then.
  await refresh(config).catch((error) => (failure ||= error));
  if (failure) throw failure;
}
async function fetchReference({ id, index }) {
  const response = await api(await settings(), `${promptPath(id)}/references/${Number(index)}`);
  const bytes = new Uint8Array(await response.arrayBuffer());
  const known = live.state?.prompts?.find((p) => p.id === id)?.references?.find((r) => r.index === index);
  return {
    dataBase64: MJ.toBase64(bytes),
    mimeType: MJ.sniff(bytes) || known?.mimeType || "image/png",
    filename: known?.filename || `reference-${index}.png`,
  };
}

/* ----------------------------------------------------------------- images */
/**
 * Midjourney images are fetched by an open Midjourney page only, with its normal referrer.
 * Requests from this worker make Cloudflare challenge the whole CDN.
 */
async function downloadFromPage(url, preferCache, tabId) {
  const tabs = await chrome.tabs.query({ url: MJ.TAB_URLS });
  tabs.sort((a, b) => (b.id === tabId) - (a.id === tabId));
  for (const tab of tabs) {
    const result = await chrome.tabs
      .sendMessage(tab.id, { type: "SIETCH_PAGE_FETCH", url, preferCache })
      .catch(() => null);
    if (result?.ok) return result;
    // Another tab would only repeat the same request.
    if (result) {
      const { error, status, cloudflareBlocked } = result;
      throw Object.assign(new Error(error), { status, cloudflareBlocked });
    }
  }
  throw Object.assign(new Error("Midjourney 탭을 찾을 수 없습니다. 탭을 새로고침한 뒤 다시 시도해 주세요."), { noTab: true });
}
async function downloadItem(item, tabId) {
  let failure = new Error("Midjourney 이미지 주소가 아닙니다.");
  for (const url of MJ.candidates(item)) {
    const isThumb = url === item.thumbUrl;
    try {
      const result = await downloadFromPage(url, isThumb, tabId);
      return { ...result, usedFallback: isThumb && item.thumbUrl !== item.fullUrl };
    } catch (error) {
      if (error.cloudflareBlocked || error.noTab) throw error;
      failure = error;
    }
  }
  throw new Error("이미지를 가져오지 못했습니다. " + failure.message);
}
/** A dropped file. Sietch stores PNG, JPEG and WebP only, so other formats become PNG. */
async function readFileItem({ dataBase64, filename = "" }) {
  const bytes = MJ.fromBase64(dataBase64);
  let mimeType = MJ.sniff(bytes);
  if (!mimeType) {
    const png = await MJ.toPng(new Blob([bytes])).catch(() => {
      throw new Error("지원하지 않는 이미지 형식입니다.");
    });
    dataBase64 = MJ.toBase64(new Uint8Array(await png.arrayBuffer()));
    mimeType = "image/png";
  }
  const stem = filename.replace(/\.\w+$/, "").replace(/[/\\:*?"<>|\0]/g, "-") || "image";
  return { dataBase64, mimeType, filename: `${stem}.${MJ.filename({}, mimeType).split(".").pop()}` };
}
/** One entry of `images` in the bridge protocol. */
async function buildImage(item, tabId) {
  const data = item.dataBase64 ? await readFileItem(item) : await downloadItem(item, tabId);
  return {
    usedFallback: !!data.usedFallback,
    image: {
      dataBase64: data.dataBase64,
      mimeType: data.mimeType,
      filename: data.filename || MJ.filename(item, data.mimeType),
      mjJobId: item.mjJobId || "",
      mjImageUrl: item.fullUrl || "",
      mjPageUrl: item.mjPageUrl || "",
      imageIndex: item.imageIndex || 0,
      actualPrompt: item.actualPrompt || "",
    },
  };
}
/** Splits by request size. The caller already limits the number of images. */
function splitBySize(images) {
  const batches = [];
  let size = 0;
  for (const image of images) {
    const length = image.dataBase64.length;
    if (!batches.length || size + length > MAX_BODY) {
      batches.push([]);
      size = 0;
    }
    batches.at(-1).push(image);
    size += length;
  }
  return batches;
}
/** Sends in order. On failure `count` says how many of the first items did arrive. */
async function commitImages({ items = [], promptId, prompt, label }, tabId) {
  let count = 0;
  let usedFallback = false;
  let downloaded = false;
  try {
    if (!items.length) throw new Error("보낼 이미지가 없습니다.");
    const config = await settings();
    for (let at = 0; at < items.length; at += MJ.MAX_IMAGES) {
      const built = [];
      // One at a time. The first failure ends the whole batch without touching the remaining images.
      for (const item of items.slice(at, at + MJ.MAX_IMAGES)) {
        if (!item.dataBase64) {
          if (downloaded) await new Promise((resolve) => setTimeout(resolve, DOWNLOAD_GAP));
          downloaded = true;
        }
        built.push(await buildImage(item, tabId));
      }
      for (const images of splitBySize(built.map((entry) => entry.image))) {
        const body = { images, ...(promptId && { promptId }), ...(prompt && { prompt }), ...(label && { label }) };
        await api(config, "/api/commit", { method: "POST", timeout: 120000, body });
        count += images.length;
      }
      usedFallback ||= built.some((entry) => entry.usedFallback);
    }
    return { ok: true, count, usedFallback };
  } catch (error) {
    return { ok: false, count, usedFallback, error: error.message };
  }
}

/* --------------------------------------------------------------- messages */
const handlers = {
  async SIETCH_GET_STATE(_message, trusted) {
    await ensureConnected();
    const { token, ...rest } = await settings();
    return { ...live, settings: trusted ? { ...rest, token } : rest };
  },
  async SIETCH_SAVE_SETTINGS(message, trusted) {
    if (!trusted) throw new Error("팝업에서만 설정을 바꿀 수 있습니다.");
    await saveSettings(message);
    return { ...live, settings: await settings() };
  },
  SIETCH_MARK_FILLED: ({ id }) => changePrompt(promptPath(id) + "/filled", "POST"),
  SIETCH_DISMISS_PROMPT: ({ id }) => changePrompt(promptPath(id), "DELETE"),
  SIETCH_DISMISS_PROMPTS: dismissPrompts,
  SIETCH_SET_UI_PREF: setUiPref,
  SIETCH_FETCH_REF: fetchReference,
  SIETCH_COMMIT_IMAGES: (message, _trusted, tabId) => commitImages(message, tabId),
};
chrome.runtime.onMessage.addListener((message, sender, reply) => {
  if (!Object.hasOwn(handlers, message?.type)) return false;
  const trusted = !!sender.url?.startsWith(chrome.runtime.getURL(""));
  Promise.resolve(handlers[message.type](message, trusted, sender.tab?.id)).then(
    (result) => reply({ ok: true, ...result }),
    (error) => reply({ ok: false, error: error.message }),
  );
  return true;
});

/* ----------------------------------------------------------- context menu */
chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: MENU_ID,
      title: "Sietch 캔버스로 보내기",
      contexts: ["image"],
      documentUrlPatterns: MJ.TAB_URLS,
    });
  });
});
async function notify(tabId, text, error = false) {
  try {
    await chrome.tabs.sendMessage(tabId, { type: "SIETCH_TOAST", text, error });
  } catch {
    // The tab is older than the extension and has no content script yet.
    chrome.action.setBadgeBackgroundColor({ color: "#3a3a3f" });
    chrome.action.setBadgeText({ text: error ? "!" : "✓" });
    setTimeout(() => chrome.action.setBadgeText({ text: "" }), 4000);
  }
}
async function onMenuClicked(info, tab) {
  if (info.menuItemId !== MENU_ID || !info.srcUrl || !tab) return;
  const described = await chrome.tabs
    .sendMessage(tab.id, { type: "SIETCH_DESCRIBE_IMAGE", srcUrl: info.srcUrl })
    .catch(() => null);
  const item = described?.item || MJ.parse(info.srcUrl);
  if (!item) return notify(tab.id, "Midjourney 이미지가 아닙니다.", true);
  const result = await commitImages({ items: [item], ...described?.context }, tab.id);
  await notify(tab.id, result.ok ? "Sietch 캔버스로 보냈습니다" : result.error, !result.ok);
}
chrome.contextMenus.onClicked.addListener(onMenuClicked);
