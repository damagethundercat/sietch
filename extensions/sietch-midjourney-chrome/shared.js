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

  /** Best quality first. The original may be stored as PNG, JPEG or WebP. */
  function candidates({ fullUrl, thumbUrl }) {
    const list = [fullUrl];
    if (fullUrl && fullUrl !== thumbUrl && /\.png($|\?)/i.test(fullUrl)) {
      for (const ext of [".jpeg", ".webp"]) list.push(fullUrl.replace(/\.png(?=$|\?)/i, ext));
    }
    list.push(thumbUrl);
    return [...new Set(list)].filter(isMidjourney);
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

  /** Downloads one image and checks that it is something Sietch can store. */
  async function download(url, credentials = "include") {
    const response = await fetch(url, {
      credentials,
      headers: { Accept: "image/png,image/webp,image/jpeg" },
      signal: AbortSignal.timeout(45000),
    });
    if (!response.ok) throw new Error("HTTP " + response.status);
    const type = response.headers.get("content-type") || "";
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
