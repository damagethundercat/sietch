"use strict";
// Human in the loop: this script never submits a prompt and never presses a Midjourney button.
// Bridge traffic goes through the service worker, because the bridge rejects this page's origin.
(() => {
  const MIN_SIZE = 160;
  const SCAN_DELAY = 250;
  const HEARTBEAT = 20000;
  const MAX_PROMPT = 4000;
  /** Files travel to the service worker in one message, which Chrome limits to 64 MiB. */
  const MAX_DROP = 45 * 1024 * 1024;
  const INPUTS = [
    'textarea[id*="desktop_input" i]',
    'textarea[placeholder*="imagine" i]',
    'textarea[aria-label*="imagine" i]',
    "textarea",
    '[contenteditable="true"][role="textbox"]',
  ];

  /* ------------------------------------------------------------------- DOM */
  const CSS = `
    :host { color-scheme: dark; }
    * { box-sizing: border-box; }
    [hidden] { display: none !important; }
    button {
      display: inline-flex; align-items: center; justify-content: center; margin: 0; padding: 0;
      font: inherit; color: inherit; background: none; border: 0; cursor: pointer; user-select: none;
    }
    button:disabled { cursor: default; }
    button:focus-visible { outline: 1px solid #5bb0ff; outline-offset: 1px; }
    svg { width: 14px; height: 14px; fill: none; stroke: currentColor; stroke-width: 1.6; stroke-linecap: round; stroke-linejoin: round; }
    .sietch-mj-layer, .sietch-mj-dock {
      font: 12px/1.45 "Segoe UI", -apple-system, BlinkMacSystemFont, "Malgun Gothic", sans-serif;
      color: #e4e4e7;
    }
    .sietch-mj-controls {
      position: absolute; top: 0; left: 0; display: flex; overflow: hidden; pointer-events: auto;
      background: #18181b; border: 0.5px solid rgba(255, 255, 255, 0.22); border-radius: 13px;
    }
    .sietch-mj-controls button { width: 28px; height: 26px; }
    .sietch-mj-controls button:hover:enabled { background: #2f2f34; }
    .sietch-mj-controls button:focus-visible { outline-offset: -2px; border-radius: 13px; }
    .sietch-mj-pick[aria-pressed="true"] { color: #5bb0ff; }
    .sietch-mj-spinner {
      width: 12px; height: 12px; border: 1.5px solid rgba(255, 255, 255, 0.25); border-top-color: #e4e4e7;
      border-radius: 50%; animation: sietch-mj-spin 0.7s linear infinite;
    }
    @keyframes sietch-mj-spin { to { transform: rotate(360deg); } }
    .sietch-mj-dock {
      position: absolute; right: 18px; bottom: 18px; display: flex; flex-direction: column;
      align-items: flex-end; gap: 8px; max-width: calc(100vw - 36px);
    }
    .sietch-mj-view { display: flex; flex-direction: column; align-items: flex-end; gap: 8px; max-width: 100%; }
    /* The gaps around the panel stay clickable for the page. */
    .sietch-mj-view > * { pointer-events: auto; }
    .sietch-mj-toast, .sietch-mj-card, .sietch-mj-panel {
      max-width: 100%; background: #18181b; border: 0.5px solid rgba(255, 255, 255, 0.16);
      border-radius: 12px; box-shadow: 0 6px 20px rgba(0, 0, 0, 0.35);
    }
    .sietch-mj-toast { padding: 8px 12px; word-break: keep-all; overflow-wrap: anywhere; }
    .sietch-mj-pill {
      display: inline-flex; align-items: center; height: 28px; background: #18181b;
      border: 0.5px solid rgba(255, 255, 255, 0.22); border-radius: 14px; box-shadow: 0 2px 8px rgba(0, 0, 0, 0.3);
    }
    .sietch-mj-pill.active, .dropping .sietch-mj-pill { border: 1px solid #5bb0ff; }
    .sietch-mj-main { gap: 6px; padding: 0 11px; font-weight: 600; white-space: nowrap; }
    div.sietch-mj-pill .sietch-mj-main { height: 100%; border-radius: 14px; }
    div.sietch-mj-pill .sietch-mj-icon { margin-right: 4px; }
    button.sietch-mj-pill:hover { background: #2a2a2e; }
    .sietch-mj-dot { width: 6px; height: 6px; border: 1px solid #8b8b93; border-radius: 50%; }
    .sietch-mj-dot[data-on="true"] { background: #e4e4e7; border-color: #e4e4e7; }
    .sietch-mj-card { width: 320px; padding: 10px; }
    .sietch-mj-help { margin: 2px 0 0; color: #a1a1aa; word-break: keep-all; }
    .sietch-mj-panel {
      display: flex; flex-direction: column; width: 440px; max-width: calc(100vw - 36px);
      max-height: min(64vh, 540px); overflow: hidden;
    }
    .sietch-mj-panel.large { width: min(720px, calc(100vw - 36px)); max-height: min(82vh, 780px); }
    .sietch-mj-head { display: flex; flex: none; align-items: center; gap: 6px; padding: 10px 10px 8px 12px; }
    .sietch-mj-title { font-size: 13px; white-space: nowrap; }
    .sietch-mj-count { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: #a1a1aa; font-variant-numeric: tabular-nums; }
    .sietch-mj-bar {
      display: flex; flex: none; flex-wrap: wrap; align-items: center; gap: 2px; padding: 0 10px 8px;
      border-bottom: 0.5px solid rgba(255, 255, 255, 0.14);
    }
    .sietch-mj-gap { flex: 1; }
    .sietch-mj-small { height: 24px; padding: 0 8px; color: #a1a1aa; border-radius: 6px; white-space: nowrap; font-variant-numeric: tabular-nums; }
    .sietch-mj-small:hover:enabled { color: #e4e4e7; background: #2f2f34; }
    .sietch-mj-small:disabled { opacity: 0.5; }
    .sietch-mj-small[aria-pressed="true"] { color: #e4e4e7; font-weight: 600; background: #2f2f34; }
    .sietch-mj-small.armed, .sietch-mj-small.armed:hover:enabled { color: #18181b; font-weight: 600; background: #e4e4e7; }
    .sietch-mj-list {
      position: relative; display: flex; flex: 1; flex-direction: column; gap: 8px; min-height: 0; padding: 10px;
      overflow-y: auto; overscroll-behavior: contain; scrollbar-width: thin; scrollbar-color: #3a3a40 transparent;
    }
    .sietch-mj-item { flex: none; padding: 8px; background: #222225; border: 0.5px solid rgba(255, 255, 255, 0.22); border-radius: 10px; }
    .sietch-mj-row { display: flex; align-items: center; gap: 6px; padding-left: 2px; }
    .sietch-mj-index { color: #a1a1aa; font-variant-numeric: tabular-nums; }
    .sietch-mj-label { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .sietch-mj-badge { flex: none; padding: 0 7px; font-size: 11px; line-height: 18px; background: #3a3a40; border-radius: 9px; }
    .sietch-mj-icon { flex: none; width: 22px; height: 22px; color: #a1a1aa; border-radius: 6px; }
    .sietch-mj-icon:hover { color: #e4e4e7; background: #2f2f34; }
    .sietch-mj-well { margin: 6px 0 8px; padding: 6px 8px; background: #111113; border-radius: 8px; }
    .sietch-mj-text {
      display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 4; overflow: hidden;
      white-space: pre-wrap; overflow-wrap: anywhere; user-select: text; cursor: text;
    }
    .large .sietch-mj-text { -webkit-line-clamp: 8; }
    .open .sietch-mj-text { display: block; }
    .sietch-mj-more { margin-top: 2px; color: #a1a1aa; }
    .sietch-mj-more:hover { color: #e4e4e7; }
    .filled.sietch-mj-item { background: transparent; border-color: rgba(255, 255, 255, 0.14); }
    .filled .sietch-mj-label, .filled .sietch-mj-text { color: #a1a1aa; font-weight: 400; }
    .filled .sietch-mj-badge { color: #a1a1aa; background: #222225; }
    .sietch-mj-empty { display: flex; flex-direction: column; align-items: center; gap: 8px; padding: 20px 0; color: #a1a1aa; }
    .sietch-mj-empty button { color: #e4e4e7; background: #222225; }
    .sietch-mj-refs { display: flex; flex-wrap: wrap; gap: 4px; margin-bottom: 8px; }
    .sietch-mj-ref { gap: 6px; max-width: 100%; height: 26px; padding: 0 8px 0 3px; background: #2f2f34; border-radius: 6px; }
    .sietch-mj-ref span { max-width: 110px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .sietch-mj-thumb { width: 20px; height: 20px; background: #111113; border-radius: 4px; }
    .sietch-mj-foot { display: flex; gap: 6px; }
    .sietch-mj-foot button { height: 28px; padding: 0 12px; border-radius: 7px; background: #2f2f34; }
    .sietch-mj-foot button:hover, .sietch-mj-ref:hover { background: #3a3a40; }
    .sietch-mj-foot .sietch-mj-fill { flex: 1; }
    .large .sietch-mj-foot .sietch-mj-fill { max-width: 280px; }
    .sietch-mj-foot .sietch-mj-primary { font-weight: 600; color: #18181b; background: #e4e4e7; }
    .sietch-mj-foot .sietch-mj-primary:hover { background: #fff; }
    @media (prefers-reduced-motion: reduce) { .sietch-mj-spinner { animation-duration: 2s; } }
  `;
  const ICONS = {
    plus: "M8 3v10M3 8h10",
    check: "M3 8.5l3.2 3.2L13 5",
    send: "M5 11l6-6M6 5h5v5",
    close: "M4 4l8 8M12 4l-8 8",
    down: "M3 6l5 5 5-5",
  };
  // The shadow root keeps Midjourney's styles out. The page policy cannot block a constructed sheet.
  const host = document.createElement("div");
  host.id = "sietch-mj-root";
  const root = host.attachShadow({ mode: "open" });
  const sheet = new CSSStyleSheet();
  sheet.replaceSync(CSS);
  root.adoptedStyleSheets = [sheet];
  const layer = el("div", "sietch-mj-layer");
  const dock = el("div", "sietch-mj-dock");
  const toastBox = el("div", "sietch-mj-toast");
  const view = el("div", "sietch-mj-view");
  toastBox.setAttribute("role", "status");
  toastBox.hidden = true;
  dock.append(toastBox, view);
  root.append(layer, dock);
  // Midjourney must not take these as clicks, shortcuts or drops of its own.
  for (const type of [
    "pointerdown", "pointerup", "mousedown", "mouseup", "click", "dblclick", "touchstart", "touchend",
    "keydown", "keypress", "keyup", "wheel", "dragenter", "dragover", "drop",
  ]) host.addEventListener(type, (event) => event.stopPropagation(), { passive: type === "wheel" || type === "touchstart" });

  function el(tag, cls, ...children) {
    const node = document.createElement(tag);
    if (cls) node.className = cls;
    node.append(...children);
    return node;
  }
  function icon(name) {
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("viewBox", "0 0 16 16");
    svg.setAttribute("aria-hidden", "true");
    const path = document.createElementNS(svg.namespaceURI, "path");
    path.setAttribute("d", ICONS[name]);
    svg.append(path);
    return svg;
  }
  /** `id` lets the focus survive a redraw. Only real user input runs the action. */
  function button(id, cls, title, action, ...children) {
    const node = el("button", cls, ...children);
    node.type = "button";
    node.dataset.id = id;
    if (title) {
      node.title = title;
      node.setAttribute("aria-label", title);
    }
    node.addEventListener("click", (event) => {
      event.preventDefault();
      if (event.isTrusted) Promise.resolve(action()).catch((error) => toast(error.message, true));
    });
    return node;
  }
  let toastTimer = 0;
  function toast(text, error = false) {
    toastBox.textContent = text;
    toastBox.hidden = false;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toastBox.hidden = true), error ? 5000 : 2000);
  }

  /* ---------------------------------------------------------------- worker */
  async function ask(message) {
    if (!chrome.runtime?.id) {
      // The extension was reloaded. This copy of the script can no longer reach it.
      stop();
      throw new Error("Midjourney 탭을 새로고침하세요.");
    }
    const result = await chrome.runtime.sendMessage(message);
    if (!result) throw new Error("확장이 응답하지 않습니다.");
    return result;
  }
  async function must(message) {
    const result = await ask(message);
    if (!result.ok) throw new Error(result.error);
    return result;
  }
  let prompts = [];
  let connected = false;
  let connectionError = "";
  let overlay = false;
  /** Wakes the service worker, which keeps the bridge connection open, and catches up. */
  function heartbeat() {
    ask({ type: "SIETCH_GET_STATE" }).then(
      (result) => result.ok && applyState({ ...result, ...result.settings }),
      () => {},
    );
  }
  function applyState(next) {
    connected = !!next.connected;
    connectionError = next.error || "";
    const list = next.state?.prompts || [];
    const fresh = list.find((p) => p.status === "queued" && !seen.has(p.id));
    prompts = list;
    for (const { id } of list) seen.add(id);
    if (typeof next.queueExpanded === "boolean") queueExpanded = next.queueExpanded;
    if (fresh) {
      scrollTarget = fresh.id;
      if (filter === "filled") filter = "all";
      // The confirmation was for the older prompts only.
      armClear(false);
      if (!collapsedByUser) cardOpen = true;
    }
    // A lost connection also empties the list, but the same prompts may come back.
    if (connected) {
      const ids = new Set(list.map((p) => p.id));
      for (const id of cards.keys()) if (!ids.has(id)) cards.delete(id);
      if (!list.length) {
        filter = "all";
        armClear(false);
      }
    }
    if (overlay !== next.overlayEnabled) setOverlay(next.overlayEnabled);
    render();
  }

  /* ---------------------------------------------------------------- prompt */
  function usable(node) {
    if (node.disabled || node.readOnly) return false;
    const { width, height } = node.getBoundingClientRect();
    const style = getComputedStyle(node);
    return width > 0 && height > 0 && style.visibility !== "hidden" && style.display !== "none";
  }
  function findInput() {
    for (const selector of INPUTS) {
      const node = [...document.querySelectorAll(selector)].find(usable);
      if (node) return node;
    }
    return null;
  }
  async function fillInput(prompt) {
    // A line break could submit the prompt, so the text must stay on one line.
    const text = String(prompt || "").replace(/\s*[\r\n]+\s*/g, " ").trim();
    if (!text) return { ok: false, error: "프롬프트가 비어 있습니다." };
    const node = findInput();
    if (!node) return { ok: false, error: "Midjourney 입력창을 찾지 못했습니다." };
    node.focus();
    if (node instanceof HTMLTextAreaElement) {
      // React tracks the instance setter. The prototype setter lets it notice the change.
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set.call(node, text);
      node.dispatchEvent(new Event("input", { bubbles: true }));
      node.dispatchEvent(new Event("change", { bubbles: true }));
      node.setSelectionRange(text.length, text.length);
    } else {
      getSelection().selectAllChildren(node);
      if (!document.execCommand("insertText", false, text)) {
        node.textContent = text;
        node.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText", data: text }));
      }
      getSelection().selectAllChildren(node);
      getSelection().collapseToEnd();
    }
    // A controlled input can revert the value on its next render.
    await new Promise((resolve) => setTimeout(resolve, 80));
    const squash = (value) => value.replace(/\s+/g, "");
    const current = node instanceof HTMLTextAreaElement ? node.value : node.textContent;
    if (squash(current) !== squash(text)) return { ok: false, error: "입력창이 프롬프트를 받지 않았습니다." };
    return { ok: true };
  }

  /* ---------------------------------------------------------------- images */
  /** Key → image description, in the order of selection. */
  const selected = new Map();
  /** Key → "busy" or "done", for the instant send button. */
  const sending = new Map();
  let images = new Map();
  let hovered = null;
  let pointer = null;
  let scanTimer = 0;
  let frame = 0;
  /** Image element → its pair of buttons. */
  const controls = new Map();

  function sourceOf(node) {
    if (node instanceof HTMLImageElement) return node.currentSrc || node.src;
    return node.style?.backgroundImage?.match(/url\(["']?(.*?)["']?\)/)?.[1] || "";
  }
  function promptOf(node, jobId) {
    const alt = node.alt?.trim();
    if (alt && alt.length > 12) return alt.slice(0, MAX_PROMPT);
    let box = node.parentElement;
    for (let depth = 0; box && box !== document.body && depth < 7; depth++, box = box.parentElement) {
      // Stop before the container covers another job's prompt.
      const jobs = [...box.querySelectorAll('a[href*="/jobs/"]')].map((a) => a.href.match(MJ.UUID)?.[0].toLowerCase());
      if (jobs.some((id) => id && id !== jobId)) break;
      const text = box.querySelector('[class*="prompt" i], [data-testid*="prompt" i], p')?.textContent.trim();
      if (text && text.length > 3) return text.slice(0, MAX_PROMPT);
    }
    return "";
  }
  function describe(node, source = sourceOf(node)) {
    const item = MJ.parse(source);
    if (!item) return null;
    if (!item.mjJobId) {
      const link = node.closest('a[href*="/jobs/"]') || node.parentElement?.querySelector('a[href*="/jobs/"]');
      item.mjJobId = link?.href.match(MJ.UUID)?.[0].toLowerCase() || "";
      item.mjPageUrl = MJ.jobPage(item.mjJobId);
    }
    return { ...item, actualPrompt: promptOf(node, item.mjJobId) };
  }
  const largeEnough = (rect) => rect.width >= MIN_SIZE && rect.height >= MIN_SIZE;
  // Some Midjourney grids paint the image as a CSS background instead of an <img>.
  const imageNodes = () => document.querySelectorAll('img[src*="cdn.midjourney.com"], [style*="cdn.midjourney.com"]');

  function scan() {
    scanTimer = 0;
    images = new Map();
    if (overlay) {
      for (const node of imageNodes()) {
        const key = largeEnough(node.getBoundingClientRect()) && MJ.parse(sourceOf(node))?.key;
        if (key) images.set(node, key);
      }
    }
    if (hovered && !images.has(hovered)) hovered = null;
    requestDraw();
  }
  function requestScan() {
    if (!scanTimer) scanTimer = setTimeout(scan, SCAN_DELAY);
  }
  function requestDraw() {
    if (!frame) frame = requestAnimationFrame(draw);
  }
  const contains = (rect, x, y) => x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom;

  function hitTest({ x, y }) {
    const stack = document.elementsFromPoint(x, y);
    // The pointer is on our own controls, so its image stays hovered.
    if (stack[0] === host) return hovered;
    const direct = stack.find((node) => images.has(node));
    if (direct) return direct;
    // Images without pointer events are missing from the stack.
    return [...images.keys()].find((node) => contains(node.getBoundingClientRect(), x, y) && uncovered(node, x, y)) || null;
  }
  /** False when a dialog or a sticky header lies over the image at this point. */
  function uncovered(node, x, y) {
    const top = document.elementsFromPoint(x, y).find((other) => other !== host);
    if (!top) return false;
    let card = node;
    for (let i = 0; i < 4 && card.parentElement && card.parentElement !== document.body; i++) card = card.parentElement;
    return card.contains(top) || top.contains(node);
  }
  function createControls(node) {
    const pick = button("pick", "sietch-mj-pick", "", () => toggle(node));
    const send = button("send", "sietch-mj-send", "Sietch로 바로 보내기", () => sendOne(node));
    const box = el("div", "sietch-mj-controls", pick, send);
    layer.append(box);
    return { box, pick, send, shown: "" };
  }
  function draw() {
    frame = 0;
    if (!host.isConnected) document.documentElement.append(host);
    if (pointer && overlay) hovered = hitTest(pointer);
    const wanted = new Set();
    for (const [node, key] of images) {
      const on = selected.has(key);
      const status = sending.get(key) || "";
      if (!on && !status && node !== hovered) continue;
      const rect = node.getBoundingClientRect();
      if (!largeEnough(rect) || rect.bottom < 0 || rect.top > innerHeight || rect.right < 0 || rect.left > innerWidth) continue;
      const right = Math.min(rect.right, innerWidth) - 8;
      const top = Math.max(rect.top, 0) + 8;
      if (node !== hovered && !uncovered(node, right - 20, top + 13)) continue;
      wanted.add(node);
      let control = controls.get(node);
      if (!control) controls.set(node, (control = createControls(node)));
      const { box, pick, send } = control;
      const shown = on + status;
      if (control.shown !== shown) {
        control.shown = shown;
        pick.replaceChildren(icon(on ? "check" : "plus"));
        pick.title = on ? "선택 해제" : "선택";
        pick.setAttribute("aria-label", pick.title);
        pick.setAttribute("aria-pressed", String(on));
        send.replaceChildren(status === "busy" ? el("span", "sietch-mj-spinner") : icon(status ? "check" : "send"));
        send.disabled = !!status;
      }
      box.style.transform = `translate(${right}px, ${top}px) translateX(-100%)`;
    }
    for (const [node, { box }] of controls) {
      if (wanted.has(node)) continue;
      box.remove();
      controls.delete(node);
    }
  }
  function toggle(node) {
    const item = describe(node);
    if (!item) return;
    if (!selected.delete(item.key)) selected.set(item.key, item);
    render();
    requestDraw();
  }
  function setOverlay(on) {
    overlay = on;
    if (!on) {
      hovered = null;
      selected.clear();
    }
    scan();
  }

  /* ------------------------------------------------------------------ send */
  const plain = (text) => (text || "").replace(/\s+--\w.*$/s, "").replace(/\s+/g, " ").trim().toLowerCase();
  /** Links images to a Sietch prompt only when every image was clearly made from it. */
  function contextOf(items) {
    const made = items.map((item) => plain(item.actualPrompt));
    const source = prompts.find((p) => plain(p.prompt) && made.every((text) => text === plain(p.prompt)));
    if (source) return { promptId: source.id, prompt: source.prompt, label: source.label || "" };
    return { prompt: items[0]?.actualPrompt || "" };
  }
  const commit = (items) => ask({ type: "SIETCH_COMMIT_IMAGES", items, ...contextOf(items) });
  function reportSent({ count, usedFallback }) {
    toast(`Sietch 캔버스로 ${count}장 보냈습니다` + (usedFallback ? " (일부는 썸네일 화질)" : ""));
  }
  let busy = false;
  async function withBusy(work) {
    if (busy) return;
    busy = true;
    render();
    try {
      await work();
    } finally {
      busy = false;
      render();
      requestDraw();
    }
  }
  const sendSelected = () =>
    withBusy(async () => {
      const items = [...selected.values()];
      const result = await commit(items);
      // Images that did arrive leave the selection, so a second try sends no duplicates.
      for (const { key } of items.slice(0, result.count || 0)) selected.delete(key);
      if (!result.ok) throw new Error(result.count ? `${result.count}장만 보냈습니다. ${result.error}` : result.error);
      reportSent(result);
    });
  async function sendOne(node) {
    const item = describe(node);
    if (!item || sending.has(item.key)) return;
    sending.set(item.key, "busy");
    requestDraw();
    try {
      const result = await commit([item]);
      if (!result.ok) throw new Error(result.error);
      sending.set(item.key, "done");
      setTimeout(() => {
        sending.delete(item.key);
        requestDraw();
      }, 1500);
      reportSent(result);
    } catch (error) {
      sending.delete(item.key);
      throw error;
    } finally {
      requestDraw();
    }
  }

  /* ------------------------------------------------------------------ drop */
  /** The image being dragged on this page. It knows more than the drag data does. */
  let dragged = null;
  function itemFromTransfer(data) {
    const text = data.getData("text/uri-list") + "\n" + data.getData("text/html").replaceAll("&amp;", "&");
    for (const url of text.match(/https:\/\/[^\s"'<>]+/g) || []) {
      const item = MJ.parse(url);
      if (item) return item;
    }
    return null;
  }
  async function readFiles(files) {
    if (files.reduce((sum, file) => sum + file.size, 0) > MAX_DROP) throw new Error("한 번에 45MB까지 보낼 수 있습니다.");
    return Promise.all(files.map(async (file) => ({
      dataBase64: MJ.toBase64(new Uint8Array(await file.arrayBuffer())),
      mimeType: file.type,
      filename: file.name,
    })));
  }
  function onDrop(event) {
    event.preventDefault();
    dock.classList.remove("dropping");
    if (!event.isTrusted) return;
    // The drag data is only readable during the event.
    const item = dragged || itemFromTransfer(event.dataTransfer);
    const files = [...event.dataTransfer.files].filter((file) => file.type.startsWith("image/"));
    if (!item && !files.length) return toast("Midjourney 이미지나 이미지 파일만 보낼 수 있습니다.", true);
    if (busy) return toast("보내는 중입니다. 잠시 뒤 다시 놓아 주세요.", true);
    withBusy(async () => {
      const result = await commit(item ? [item] : await readFiles(files));
      if (!result.ok) throw new Error(result.error);
      reportSent(result);
    }).catch((error) => toast(error.message, true));
  }
  function onDragOver(event) {
    event.preventDefault();
    event.dataTransfer.dropEffect = "copy";
    dock.classList.add("dropping");
  }
  view.addEventListener("dragenter", onDragOver);
  view.addEventListener("dragover", onDragOver);
  view.addEventListener("dragleave", (event) => {
    if (!view.contains(event.relatedTarget)) dock.classList.remove("dropping");
  });
  view.addEventListener("drop", onDrop);

  /* ------------------------------------------------------------------ dock */
  const seen = new Set();
  /** Prompt id → its element in the list, kept so a redraw loses no text selection or thumbnail. */
  const cards = new Map();
  const FILTERS = { all: "전체", queued: "대기", filled: "채움" };
  const CONFIRM_TIME = 3500;
  /** The second click of an accidental double click must not confirm. */
  const DOUBLE_CLICK = 300;
  const panel = el("div", "sietch-mj-panel");
  const list = el("div", "sietch-mj-list");
  panel.setAttribute("role", "region");
  panel.setAttribute("aria-label", "프롬프트 큐");
  let filter = "all";
  let queueExpanded = false;
  let listTop = 0;
  /** Id of a new prompt to scroll to the next time the list is visible. */
  let scrollTarget = "";
  let armedAt = 0;
  let armTimer = 0;
  let clearing = false;
  let cardOpen = false;
  let collapsedByUser = false;
  let hintOpen = false;
  let drawn = "";

  function render() {
    const mode = !overlay ? "off" : busy || selected.size ? "send" : prompts.length ? "prompts" : "idle";
    const key = JSON.stringify([
      mode, busy, selected.size, connected, connectionError, prompts, cardOpen, hintOpen,
      filter, queueExpanded, armedAt, clearing, scrollTarget,
    ]);
    if (key === drawn) return;
    drawn = key;
    const focused = root.activeElement;
    const id = focused?.dataset.id;
    const wasOpen = panel.isConnected;
    if (wasOpen) listTop = list.scrollTop;
    place(view, { off: () => [], send: sendBar, prompts: promptDock, idle: idleDock }[mode]());
    if (panel.isConnected) {
      measure();
      // A detached element forgets its scroll position.
      if (list.scrollTop !== listTop) list.scrollTop = listTop;
      const target = scrollTarget && cards.get(scrollTarget)?.node;
      if (target?.isConnected) list.scrollTop = target.offsetTop - 10;
      scrollTarget = "";
    }
    if (id && root.activeElement !== focused) {
      [...view.querySelectorAll("[data-id]")].find((node) => node.dataset.id === id)?.focus({ preventScroll: true });
    }
  }
  /** Like replaceChildren, but nodes that stay are not detached. */
  function place(parent, nodes) {
    for (const node of [...parent.childNodes]) if (!nodes.includes(node)) node.remove();
    nodes.forEach((node, at) => {
      if (parent.childNodes[at] !== node) parent.insertBefore(node, parent.childNodes[at] || null);
    });
  }
  function sendBar() {
    const label = busy ? "보내는 중…" : `Sietch로 보내기 (${selected.size}장)`;
    const send = button("sendAll", "sietch-mj-main", "", sendSelected, label);
    send.disabled = busy;
    const bar = el("div", "sietch-mj-pill active", send);
    if (!busy) {
      bar.append(button("clear", "sietch-mj-icon", "선택 해제", () => {
        selected.clear();
        render();
        requestDraw();
      }, icon("close")));
    }
    return [bar];
  }
  function statusDot() {
    const dot = el("span", "sietch-mj-dot");
    dot.dataset.on = String(connected);
    return dot;
  }
  function pill(label, open, action) {
    const node = button("pill", "sietch-mj-pill sietch-mj-main", "", action, statusDot(), label);
    node.setAttribute("aria-expanded", String(open));
    return node;
  }
  function idleDock() {
    const parts = [];
    if (hintOpen) {
      const status = connected ? "Sietch에 연결됨" : connectionError || "Sietch에 연결하는 중";
      const help = connected
        ? "이미지를 여기에 끌어다 놓으면 캔버스로 보냅니다."
        : "Chrome 도구 모음의 Sietch 아이콘에서 연결을 확인하세요.";
      parts.push(el("div", "sietch-mj-card", el("strong", "", status), el("p", "sietch-mj-help", help)));
    }
    parts.push(pill("Sietch", hintOpen, () => {
      hintOpen = !hintOpen;
      render();
    }));
    return parts;
  }
  function promptDock() {
    const queued = prompts.filter((p) => p.status === "queued").length;
    const parts = [];
    if (cardOpen) parts.push(queuePanel(queued));
    parts.push(pill(queued ? `Sietch · 대기 ${queued}` : `Sietch · ${prompts.length}`, cardOpen, () => setCard(!cardOpen)));
    return parts;
  }
  function setCard(open) {
    cardOpen = open;
    collapsedByUser = !open;
    armClear(false);
    render();
  }
  function setFilter(next) {
    filter = next;
    listTop = list.scrollTop = 0;
    render();
  }
  async function toggleSize() {
    queueExpanded = !queueExpanded;
    render();
    await must({ type: "SIETCH_SET_UI_PREF", queueExpanded });
  }
  function armClear(on) {
    clearTimeout(armTimer);
    armedAt = on ? Date.now() : 0;
    if (!on) return;
    armTimer = setTimeout(() => {
      armClear(false);
      render();
    }, CONFIRM_TIME);
  }
  async function clearPrompts(targets) {
    armClear(false);
    clearing = true;
    render();
    try {
      await must({ type: "SIETCH_DISMISS_PROMPTS", ids: targets.map((p) => p.id) });
      if (filter === "filled") filter = "all";
      toast(`프롬프트 ${targets.length}개를 지웠습니다`);
    } finally {
      clearing = false;
      render();
    }
  }
  function clearAll() {
    if (armedAt) return Date.now() - armedAt < DOUBLE_CLICK ? undefined : clearPrompts(prompts);
    armClear(true);
    render();
  }
  function queuePanel(queued) {
    const filled = prompts.filter((p) => p.status === "filled");
    const counts = { all: prompts.length, queued, filled: filled.length };
    const head = el("div", "sietch-mj-head",
      el("strong", "sietch-mj-title", "프롬프트 큐"),
      el("span", "sietch-mj-count", `대기 ${queued} · 전체 ${prompts.length}`),
      button("size", "sietch-mj-small", "", toggleSize, queueExpanded ? "작게 보기" : "크게 보기"),
      button("collapse", "sietch-mj-icon", "접기", () => setCard(false), icon("down")),
    );
    const bar = el("div", "sietch-mj-bar", ...Object.entries(FILTERS).map(([name, label]) => {
      const tab = button("filter:" + name, "sietch-mj-small", "", () => setFilter(name), `${label} (${counts[name]})`);
      tab.setAttribute("aria-pressed", String(filter === name));
      return tab;
    }), el("span", "sietch-mj-gap"));
    if (filled.length) bar.append(button("clearFilled", "sietch-mj-small", "", () => clearPrompts(filled), "채움 정리"));
    bar.append(button("clearAll", "sietch-mj-small" + (armedAt ? " armed" : ""), "", clearAll, armedAt ? "비우기 확인" : "전체 비우기"));
    for (const node of bar.querySelectorAll('[data-id^="clear"]')) node.disabled = clearing;

    const items = [];
    prompts.forEach((prompt, at) => {
      if (filter === "all" || prompt.status === filter) items.push(promptItem(prompt, at + 1));
    });
    if (!items.length) {
      items.push(el("div", "sietch-mj-empty", `${FILTERS[filter]} 상태인 프롬프트가 없습니다`,
        button("filterReset", "sietch-mj-small", "", () => setFilter("all"), "전체 보기")));
    }
    panel.classList.toggle("large", queueExpanded);
    place(list, items);
    place(panel, [head, bar, list]);
    return panel;
  }
  function promptItem(prompt, number) {
    const { id } = prompt;
    let card = cards.get(id);
    if (!card) cards.set(id, (card = { drawn: "", open: false }));
    const shown = JSON.stringify([number, prompt]);
    if (card.drawn === shown) return card.node;
    card.drawn = shown;
    const filled = prompt.status === "filled";
    const row = el("div", "sietch-mj-row",
      el("span", "sietch-mj-index", "#" + number),
      el("strong", "sietch-mj-label", prompt.label || "Midjourney 프롬프트"),
      el("span", "sietch-mj-badge", filled ? "채움" : "대기"),
      button("dismiss:" + id, "sietch-mj-icon", "프롬프트 지우기", () => must({ type: "SIETCH_DISMISS_PROMPT", id }), icon("close")),
    );
    card.text = el("div", "sietch-mj-text", prompt.prompt);
    card.more = button("more:" + id, "sietch-mj-more", "", () => {
      card.open = !card.open;
      showOpen(card);
      measure();
    });
    card.more.hidden = true;
    const node = el("div", "sietch-mj-item" + (filled ? " filled" : ""), row, el("div", "sietch-mj-well", card.text, card.more));
    if (prompt.references?.length) {
      // The chips never change, and keeping them avoids another download.
      card.refs ||= el("div", "sietch-mj-refs", ...prompt.references.map((reference) => referenceChip(prompt, reference)));
      node.append(card.refs);
    }
    node.append(el("div", "sietch-mj-foot",
      button("fill:" + id, "sietch-mj-fill" + (filled ? "" : " sietch-mj-primary"), "", () => fill(prompt), filled ? "다시 채우기" : "입력창 채우기"),
      button("copy:" + id, "", "", async () => {
        await navigator.clipboard.writeText(prompt.prompt);
        toast("프롬프트를 복사했습니다");
      }, "복사"),
    ));
    card.node = node;
    showOpen(card);
    return node;
  }
  function showOpen({ node, more, open }) {
    node.classList.toggle("open", open);
    more.textContent = open ? "간단히" : "더 보기";
    more.setAttribute("aria-expanded", String(open));
  }
  /** Offers "더 보기" only where the text is cut off. */
  function measure() {
    const cut = [...cards.values()]
      .filter(({ node, open }) => node.isConnected && !open)
      .map(({ text, more }) => [more, text.scrollHeight > text.clientHeight + 1]);
    for (const { more, open } of cards.values()) if (open) more.hidden = false;
    for (const [more, long] of cut) more.hidden = !long;
  }
  async function fill(prompt) {
    const result = await fillInput(prompt.prompt);
    if (!result.ok) {
      await navigator.clipboard.writeText(prompt.prompt);
      throw new Error(`${result.error} 프롬프트를 복사했으니 직접 붙여넣으세요.`);
    }
    toast("입력창에 채웠습니다. 확인 후 직접 제출하세요");
    await must({ type: "SIETCH_MARK_FILLED", id: prompt.id });
  }

  /** Prompt id and index → Promise<Blob>. */
  const references = new Map();
  function loadReference({ id }, { index }) {
    const key = id + "/" + index;
    if (!references.has(key)) {
      const loading = must({ type: "SIETCH_FETCH_REF", id, index }).then(
        ({ dataBase64, mimeType }) => new Blob([MJ.fromBase64(dataBase64)], { type: mimeType }),
      );
      loading.catch(() => references.delete(key));
      references.set(key, loading);
      // Reference images can be large, so only the latest few stay in memory.
      if (references.size > 8) references.delete(references.keys().next().value);
    }
    return references.get(key);
  }
  /** A long queue can hold many large references, so each one loads when it scrolls into view. */
  const painters = new WeakMap();
  const thumbs = new IntersectionObserver((entries) => {
    for (const { target, isIntersecting } of entries) {
      if (!isIntersecting) continue;
      thumbs.unobserve(target);
      void painters.get(target)();
    }
  }, { root: list });
  function referenceChip(prompt, reference) {
    // A canvas, because the page policy may block data: and blob: images.
    const thumb = el("canvas", "sietch-mj-thumb");
    thumb.width = thumb.height = 40;
    const paint = () => loadReference(prompt, reference).then(createImageBitmap).then((bitmap) => {
      const side = Math.min(bitmap.width, bitmap.height);
      thumb.getContext("2d")
        .drawImage(bitmap, (bitmap.width - side) / 2, (bitmap.height - side) / 2, side, side, 0, 0, 40, 40);
      bitmap.close();
    }).catch(() => {});
    painters.set(thumb, paint);
    thumbs.observe(thumb);
    return button(`ref:${prompt.id}:${reference.index}`, "sietch-mj-ref", "참조 이미지 복사 (Ctrl+V로 붙여넣기)", async () => {
      // The clipboard takes the promise at once, while the click still counts as user activation.
      const png = loadReference(prompt, reference).then(MJ.toPng);
      void paint();
      await navigator.clipboard.write([new ClipboardItem({ "image/png": png })]);
      toast("이미지를 복사했습니다. Ctrl+V로 붙여넣으세요");
    }, thumb, el("span", "", reference.filename || `참조 ${reference.index + 1}`));
  }

  /* -------------------------------------------------------------- messages */
  chrome.runtime.onMessage.addListener((message, _sender, reply) => {
    switch (message?.type) {
      case "SIETCH_STATE":
        applyState(message);
        return false;
      case "SIETCH_TOAST":
        toast(message.text, message.error);
        return false;
      case "SIETCH_DESCRIBE_IMAGE": {
        const node = [...imageNodes()].find((n) => sourceOf(n) === message.srcUrl);
        const item = node ? describe(node) : null;
        reply({ item, context: item ? contextOf([item]) : null });
        return false;
      }
      case "SIETCH_PAGE_FETCH":
        if (!MJ.isMidjourney(message.url)) return false;
        // One request at most. "force-cache" reuses a displayed image and asks the network only on a miss.
        MJ.download(message.url, { cache: message.preferCache ? "force-cache" : "default" }).then(
          (result) => reply({ ok: true, ...result }),
          ({ message: error, status, cloudflareBlocked }) =>
            reply({ ok: false, error, status, cloudflareBlocked: !!cloudflareBlocked }),
        );
        return true;
      default:
        return false;
    }
  });

  const observer = new MutationObserver(requestScan);
  const listeners = new AbortController();
  const passive = { passive: true, capture: true, signal: listeners.signal };
  const beat = setInterval(heartbeat, HEARTBEAT);
  function stop() {
    observer.disconnect();
    thumbs.disconnect();
    clearTimeout(armTimer);
    listeners.abort();
    clearInterval(beat);
    clearTimeout(scanTimer);
    cancelAnimationFrame(frame);
    host.remove();
  }
  addEventListener("pointermove", (event) => {
    pointer = { x: event.clientX, y: event.clientY };
    requestDraw();
  }, passive);
  document.documentElement.addEventListener("pointerleave", (event) => {
    if (event.target !== document.documentElement) return;
    pointer = hovered = null;
    requestDraw();
  }, passive);
  addEventListener("scroll", () => {
    requestDraw();
    requestScan();
  }, passive);
  addEventListener("resize", () => {
    requestScan();
    measure();
  }, passive);
  // An image can finish loading or grow without any DOM change.
  addEventListener("load", requestScan, passive);
  addEventListener("dragstart", (event) => {
    const target = event.target instanceof Element ? event.target : null;
    const node = target?.matches("img") ? target : target?.querySelector('img[src*="cdn.midjourney.com"]');
    dragged = node ? describe(node) : null;
  }, passive);
  addEventListener("dragend", () => {
    dragged = null;
    dock.classList.remove("dropping");
  }, passive);
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) heartbeat();
  }, { signal: listeners.signal });

  document.documentElement.append(host);
  observer.observe(document.body, {
    childList: true, subtree: true, attributes: true, attributeFilter: ["src", "style"],
  });
  heartbeat();
})();
