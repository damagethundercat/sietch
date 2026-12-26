"use strict";
// Midjourney image helpers for the service worker, the popup and the content script.
// Bridge access lives in background.js only.
const MJ = (() => {
  const TAB_URLS = ["https://www.midjourney.com/*", "https://midjourney.com/*"];
  const MAX_IMAGES = 8;
  const CDN = "https://cdn.midjourney.com/";
  const UUID = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/i;
  const RESIZE_PARAMS = ["width", "height", "w", "h", "quality", "q", "qst", "method", "fit", "format"];
  const EXTENSIONS = { "image/png": "png", "image/jpeg": "jpg", "image/webp": "webp" };

  function isMidjourney(value) {
    try {
      const { protocol, hostname } = new URL(value);
      return protocol === "https:" && ["cdn.midjourney.com", "www.midjourney.com", "midjourney.com"].includes(hostname);
    } catch {
      return false;
    }
  }

  /** Reads a rendered image URL. Returns null when it is not a Midjourney CDN image. */
  function parse(src) {
    if (!src) return null;
    let inner = src;
    if (/https?%3a/i.test(inner)) {
      try {
        inner = decodeURIComponent(inner);
      } catch {
        // Keep the original text.
      }
    }
    const start = inner.lastIndexOf(CDN);
    if (start < 0) return null;
    let url;
    try {
      url = new URL(inner.slice(start));
    } catch {
      return null;
    }
    url.pathname = url.pathname.replace(/^\/cdn-cgi\/image\/[^/]+\//, "/");
    for (const name of RESIZE_PARAMS) url.searchParams.delete(name);
    url.hash = "";
    // 0_2_640_N.webp is a thumbnail of 0_2.png.
    url.pathname = url.pathname.replace(/_\d{2,4}_N\.\w+$/i, ".png");
    const path = url.pathname;
    // /u/<uuid>/ holds user uploads, where the UUID is an account and not a job.
    const job = path.match(new RegExp("^/(?:video/)?(" + UUID.source + ")/", "i"));
    const index = path.match(/\/\d+_(\d+)\.\w+$/);
    const mjJobId = job ? job[1].toLowerCase() : "";
    return {
      key: path,
      thumbUrl: src,
      fullUrl: url.href,
      mjJobId,
      mjPageUrl: jobPage(mjJobId),
      imageIndex: index ? Number(index[1]) : 0,
    };
  }
  const jobPage = (id) => (id ? "https://www.midjourney.com/jobs/" + id : "");

  /** The original, then the thumbnail. Other extensions are never guessed: a burst of misses looks like a bot. */
  function candidates({ fullUrl, thumbUrl }) {
    return [...new Set([fullUrl, thumbUrl])].filter(isMidjourney);
  }

  /** The formats Sietch accepts, by magic bytes. */
  function sniff(bytes) {
    const ascii = (from, to) => String.fromCharCode(...bytes.subarray(from, to));
    if (ascii(1, 4) === "PNG") return "image/png";
    if (bytes[0] === 0xff && bytes[1] === 0xd8) return "image/jpeg";
    if (ascii(0, 4) === "RIFF" && ascii(8, 12) === "WEBP") return "image/webp";
    return "";
  }
  function toBase64(bytes) {
    let binary = "";
    for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    return btoa(binary);
  }
  function fromBase64(text) {
    const binary = atob(text);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
    return bytes;
  }

  const CHALLENGED = "Midjourney CDN에서 Cloudflare 확인이 필요합니다. 이미지를 새 탭에서 한 번 열어 확인을 통과한 뒤 다시 시도해 주세요.";
  const UNREADABLE = "Midjourney CDN에 연결할 수 없습니다. 네트워크를 확인하고, Cloudflare 확인이 필요하면 이미지를 새 탭에서 한 번 열어 통과한 뒤 다시 시도해 주세요.";

  /**
   * Downloads one image with a single request and checks that it is something Sietch can store.
   * An error with `cloudflareBlocked` means that no further CDN request may follow.
   * The CDN answers with a wildcard CORS origin, which rejects credentials.
   */
  async function download(url, { credentials = "omit", cache = "default" } = {}) {
    let response;
    try {
      response = await fetch(url, {
        credentials,
        cache,
        headers: { Accept: "image/png,image/webp,image/jpeg" },
        signal: AbortSignal.timeout(45000),
      });
    } catch (error) {
      if (error.name === "TimeoutError") throw new Error("이미지 응답 시간이 초과되었습니다.");
      // A challenge page without CORS headers ends up here, with no readable status. Stop to be safe.
      throw Object.assign(new Error(UNREADABLE), { cloudflareBlocked: true });
    }
    const { status, headers } = response;
    const type = (headers.get("content-type") || "").toLowerCase();
    if (status === 403 || status === 429 || headers.get("cf-mitigated") === "challenge" || (status !== 404 && type.includes("text/html"))) {
      throw Object.assign(new Error(CHALLENGED), { status, cloudflareBlocked: true });
    }
    if (!response.ok) throw Object.assign(new Error("HTTP " + status), { status });
    if (!type.startsWith("image/")) throw new Error("이미지가 아닌 응답입니다.");
    const bytes = new Uint8Array(await response.arrayBuffer());
    const mimeType = sniff(bytes);
    if (!mimeType) throw new Error("지원하지 않는 이미지 형식입니다.");
    return { dataBase64: toBase64(bytes), mimeType };
  }

  function filename(item, mimeType) {
    const stem = item.mjJobId ? `mj-${item.mjJobId.slice(0, 8)}-${item.imageIndex || 0}` : "mj-image";
    return `${stem}.${EXTENSIONS[mimeType] || "png"}`;
  }

  async function toPng(blob) {
    if (blob.type === "image/png") return blob;
    const bitmap = await createImageBitmap(blob);
    const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
    canvas.getContext("2d").drawImage(bitmap, 0, 0);
    bitmap.close();
    return canvas.convertToBlob({ type: "image/png" });
  }

  return {
    TAB_URLS, MAX_IMAGES, UUID, isMidjourney, parse, jobPage, candidates, sniff,
    toBase64, fromBase64, download, filename, toPng,
  };
})();
