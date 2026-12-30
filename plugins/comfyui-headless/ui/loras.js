"use strict";
const $ = (id) => document.getElementById(id);
function el(tag, text, cls) {
  const node = document.createElement(tag);
  if (text != null) node.textContent = text;
  if (cls) node.className = cls;
  return node;
}
function box(cls, ...children) {
  const node = el("div", null, cls);
  node.append(...children.filter(Boolean));
  return node;
}
function button(label, action, { cls, title } = {}) {
  const node = el("button", label, cls);
  node.onclick = action;
  if (title) {
    node.title = title;
    node.setAttribute("aria-label", title);
  }
  return node;
}
const pressed = (node, on) => node.setAttribute("aria-pressed", String(on));

// ------------------------------------------------------------------ host transport
// Custom-scheme hosts can omit the referrer or report an opaque origin.
const hostOrigin = (() => {
  try {
    const { origin } = new URL(document.referrer);
    return origin === "null" ? "*" : origin;
  } catch {
    return "*";
  }
})();
const send = (message) => window.parent.postMessage(message, hostOrigin);
const pending = new Map();
let serial = 0;
function request(type, body) {
  const requestId = String(++serial);
  return new Promise((resolve, reject) => {
    pending.set(requestId, { resolve, reject });
    send({ type: "sietch:" + type, requestId, ...body });
  });
}
const action = (name, params = {}) => request("action", { action: name, params });
const toast = (message, kind = "info") => send({ type: "sietch:toast", kind, message });
const ERRORS = [
  [/LoRA already exists|Destination already exists|Metadata already exists/i, "같은 이름의 파일이 이미 있습니다"],
  [/LoRA not found/i, "LoRA 파일을 찾지 못했습니다"],
  [/Reserved recipes folder/i, "recipes 폴더는 레시피 전용입니다"],
  [/Invalid path component|Reserved filename/i, "사용할 수 없는 이름입니다"],
  [/Expected Civitai URL|Invalid Civitai (URL|ID)|relative URL/i, "Civitai 모델 주소나 ID를 확인하세요"],
  [/Civitai transfer failed/i, "Civitai에서 받지 못했습니다. 주소와 API 키를 확인하세요"],
  [/Unsupported LoRA extension|No downloadable model/i, "받을 수 있는 LoRA 파일이 없습니다"],
  [/ComfyUI directory/i, "플러그인 설정에서 ComfyUI 폴더를 지정하세요"],
  [/Unsupported preview format/i, "지원하지 않는 이미지 형식입니다"],
  [/Preview too large/i, "이미지 용량이 너무 큽니다"],
];
const errorText = (e) => ERRORS.find(([pattern]) => pattern.test(e.message))?.[1] ?? e.message;

// ------------------------------------------------------------------ state
let context;
let library = [],
  libraryFolders = [""],
  recipes = [],
  stack = null,
  info = null;
const views = {
  library: { query: "", base: "", loaded: false, error: "" },
  recipes: { query: "", base: "", loaded: false, error: "" },
};
let tab = "library";

const pathKey = (path) => String(path ?? "").replaceAll("\\", "/").toLowerCase();
const stem = (path) =>
  String(path ?? "").split(/[\\/]/).pop().replace(/\.(safetensors|ckpt|pt|pth|bin|sft)$/i, "");
const findLora = (name) => library.find((l) => pathKey(l.name) === pathKey(name));
const unique = (values) => [...new Set(values.filter(Boolean))];
const folderLabel = (folder) => folder || "루트";
/** Empty when a top-level folder only repeats the base model. */
const folderNote = ({ folder, folderBaseModel, baseModel }) =>
  folder === baseModel || (folder && !folder.includes("/") && folderBaseModel === baseModel)
    ? ""
    : folderLabel(folder);
const round = (n) => Math.round(n * 100) / 100;
function formatSize(bytes) {
  if (!(bytes > 0)) return "";
  return bytes >= 1024 ** 3
    ? (bytes / 1024 ** 3).toFixed(2) + " GB"
    : (bytes / 1024 ** 2).toFixed(1) + " MB";
}
/** Civitai descriptions are HTML. Only their text is ever shown. */
function plainText(html) {
  const breaks = String(html ?? "").replace(/<br\s*\/?>|<\/(p|div|li|h\d|pre)>/gi, "$&\n");
  const { body } = new DOMParser().parseFromString(breaks, "text/html");
  body.querySelectorAll("script, style").forEach((node) => node.remove());
  return body.textContent.replace(/\n{3,}/g, "\n\n").trim();
}
/** The folder that already holds most LoRAs of this base model. */
function suggestFolder(baseModel) {
  const base = (baseModel || "").toLowerCase();
  const counts = new Map();
  for (const l of library)
    if (base && l.baseModel?.toLowerCase() === base)
      counts.set(l.folder, (counts.get(l.folder) || 0) + 1);
  const best = [...counts].sort((a, b) => b[1] - a[1])[0];
  return best?.[0] ?? libraryFolders.find((f) => f && f.toLowerCase() === base) ?? "";
}
const cleanFolder = (value) =>
  value.trim().replaceAll("\\", "/").split("/").map((s) => s.trim()).filter(Boolean).join("/");

// ------------------------------------------------------------------ loading
async function fetchLibrary() {
  const items = [];
  let folders = [""];
  for (;;) {
    const page = await action("list_lora_library", { limit: 1000, offset: items.length });
    items.push(...(page.items || []));
    folders = page.folders || folders;
    if (!page.items?.length || items.length >= page.total) break;
  }
  return { items, folders };
}
const versions = { library: 0, recipes: 0 };
async function load(kind) {
  const version = ++versions[kind];
  const view = views[kind];
  try {
    const data = await (kind === "library" ? fetchLibrary() : action("list_lora_recipes"));
    if (version !== versions[kind]) return;
    if (kind === "library") {
      library = data.items;
      libraryFolders = data.folders;
    } else recipes = data.items || [];
    const list = kind === "library" ? library : recipes;
    if (view.base && !list.some((i) => i.baseModel === view.base)) view.base = "";
    view.error = "";
  } catch (e) {
    if (version !== versions[kind]) return;
    view.error = errorText(e);
  }
  view.loaded = true;
  if (kind === tab) render(true);
}
const loadAll = () => Promise.all([load("library"), load("recipes")]);
let reloadTimer;
/** One change can be announced several times, so reloads are collected. */
function reloadSoon() {
  clearTimeout(reloadTimer);
  reloadTimer = setTimeout(loadAll, 200);
}

// ------------------------------------------------------------------ previews
const PREVIEW_ACTIONS = { lora: "lora_preview", recipe: "lora_recipe_preview" };
const MAX_PREVIEWS = 400;
const MAX_REQUESTS = 6;
const previews = new Map();
const queue = [];
let running = 0;
function pump() {
  while (running < MAX_REQUESTS && queue.length) {
    const { entry, params, kind } = queue.shift();
    running++;
    action(PREVIEW_ACTIONS[kind], params)
      .then((v) => v?.dataUrl || null)
      .catch(() => null)
      .then((url) => {
        running--;
        entry.url = url;
        entry.resolve(url);
        pump();
      });
  }
}
const previewKey = (kind, item) =>
  [kind, item.name ?? item.id, item.modified, item.previewModified ?? ""].join("|");
function forgetPreview(kind, id = "") {
  const prefix = id ? [kind, id, ""].join("|") : kind + "|";
  for (const key of [...previews.keys()]) {
    if (key.startsWith(prefix)) previews.delete(key);
  }
}
function rememberPreview(kind, item, url) {
  forgetPreview(kind, item.name ?? item.id);
  previews.set(previewKey(kind, item), { url, promise: Promise.resolve(url) });
  if (previews.size > MAX_PREVIEWS) previews.delete(previews.keys().next().value);
}
function syncLibraryItem(updated) {
  const idx = library.findIndex((l) => pathKey(l.name) === pathKey(updated.name));
  if (idx >= 0) {
    library[idx] = { ...library[idx], ...updated };
    if (tab === "library") render(true);
  }
}
function preview(kind, item) {
  const key = previewKey(kind, item);
  let entry = previews.get(key);
  if (!entry) {
    entry = {};
    entry.promise = new Promise((resolve) => (entry.resolve = resolve));
    previews.set(key, entry);
    if (previews.size > MAX_PREVIEWS) previews.delete(previews.keys().next().value);
    queue.push({ entry, kind, params: kind === "lora" ? { name: item.name } : { id: item.id } });
    pump();
  }
  return entry;
}
function showImage(art, url) {
  art.querySelector("img")?.remove();
  if (!url) return;
  const image = el("img");
  image.alt = "";
  image.decoding = "async";
  image.onerror = () => image.remove();
  image.src = url;
  art.append(image);
}
const wanted = new WeakMap();
const lazy = new IntersectionObserver(
  (entries) => {
    for (const { target, isIntersecting } of entries) {
      if (!isIntersecting) continue;
      lazy.unobserve(target);
      const { kind, item } = wanted.get(target);
      preview(kind, item).promise.then((url) => showImage(target, url));
    }
  },
  { rootMargin: "200px" },
);
function initials(title) {
  const words = String(title || "?").split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  // Two Hangul syllables of different words read as a wrong word.
  const letters = words.length > 1 && !/^\p{Script=Hangul}/u.test(words[0]) ? words[0][0] + words[1][0] : (words[0] || "?").slice(0, 2);
  return letters.toUpperCase();
}
/** Initials stay behind the image and show through when there is none. */
function artwork(kind, item) {
  const art = box("art", el("span", initials(item.title), "initials"));
  if (!item.hasPreview) return art;
  const cached = previews.get(previewKey(kind, item));
  if (cached && "url" in cached) showImage(art, cached.url);
  else {
    wanted.set(art, { kind, item });
    lazy.observe(art);
  }
  return art;
}

// ------------------------------------------------------------------ Studio sync
const channel =
  typeof BroadcastChannel !== "undefined" ? new BroadcastChannel("sietch:comfyui-headless") : null;
const stackKey = () => "sietch.comfyui.studioStack:" + context.spaceDir;
const applyKey = () => "sietch.comfyui.pendingApply:" + context.spaceDir;
function readStored(key) {
  try {
    return JSON.parse(localStorage.getItem(key));
  } catch {
    return null;
  }
}
function setStack(next) {
  if (!context || (next && next.spaceDir !== context.spaceDir)) return;
  stack = next;
  drawStackButton();
  for (const node of document.querySelectorAll("[data-add]")) markAdded(node);
}
const inStudio = (name) => stack?.loras?.find((l) => pathKey(l.name) === pathKey(name));
/** `loras` may be empty to send trigger words alone. */
function sendToStudio({ mode = "add", loras = [], triggerWords = [], label }) {
  const key = applyKey();
  const waiting = readStored(key);
  let payload = { mode, loras, triggerWords, label };
  // Studio has not picked up the last request yet, so this one must not replace it.
  if (mode === "add" && waiting?.spaceDir === context.spaceDir) {
    const merged = new Map((waiting.loras || []).map((l) => [pathKey(l.name), l]));
    for (const lora of loras) merged.set(pathKey(lora.name), lora);
    payload = {
      mode: waiting.mode,
      loras: [...merged.values()],
      triggerWords: unique([...(waiting.triggerWords || []), ...triggerWords]),
    };
  }
  const { spaceDir } = context;
  const id = crypto.randomUUID();
  payload = { id, ts: Date.now(), spaceDir, ...payload };
  try {
    localStorage.setItem(key, JSON.stringify(payload));
  } catch {}
  channel?.postMessage({ type: "apply_loras", ...payload });
  // An open Studio takes the request out of storage and confirms it with its own toast.
  setTimeout(() => {
    if (readStored(key)?.id === id) toast("로컬 스튜디오를 열면 바로 적용됩니다");
  }, 2500);
}
function addLora(item) {
  sendToStudio({
    loras: [{ name: item.name, strength: inStudio(item.name)?.strength ?? 1 }],
    label: item.title,
  });
}
function applyRecipe(recipe, mode) {
  const active = recipe.loras.filter((l) => !l.exclude);
  const usable = active.filter((l) => !l.missing && l.localPath);
  if (!usable.length) return toast("설치된 LoRA가 없어 적용할 수 없습니다", "error");
  sendToStudio({
    mode,
    loras: usable.map((l) => ({ name: l.localPath, strength: l.strength })),
    label: recipe.title || "새 레시피",
  });
  const skipped = active.length - usable.length;
  if (skipped) toast(`누락된 LoRA ${skipped}개를 빼고 보냈습니다`);
}

// ------------------------------------------------------------------ list
const PAGE = 60;
let shownItems = [],
  rendered = 0;
function matches(item, query) {
  const fields =
    tab === "library"
      ? [item.name, item.title, item.baseModel, item.notes, ...(item.trainedWords || [])]
      : [item.title, ...(item.tags || []), ...item.loras.flatMap((l) => [l.fileName, l.modelName])];
  const text = fields.filter(Boolean).join("\n").toLowerCase();
  return query.toLowerCase().split(/\s+/).every((word) => text.includes(word));
}
function filtered() {
  const { query, base } = views[tab];
  return (tab === "library" ? library : recipes).filter(
    (i) =>
      (!base || i.baseModel === base) &&
      matches(i, query.trim()),
  );
}
/** Every base model of the current tab with its item count. */
function baseCounts() {
  const counts = new Map();
  for (const { baseModel } of tab === "library" ? library : recipes)
    if (baseModel) counts.set(baseModel, (counts.get(baseModel) || 0) + 1);
  return [...counts].sort(([a], [b]) => a.localeCompare(b));
}
function drawFilter() {
  const { base } = views[tab];
  const label = base || "전체";
  const node = $("filter");
  node.hidden = !baseCounts().length;
  node.lastElementChild.textContent = label;
  node.title = "모델: " + label;
  node.setAttribute("aria-label", "모델 필터: " + label);
  node.classList.toggle("active", !!base);
  if (node.hidden) closeFilter();
  else if (!$("filterMenu").hidden) fillFilter();
}
function fillFilter() {
  const menu = $("filterMenu");
  const view = views[tab];
  const total = (tab === "library" ? library : recipes).length;
  const at = [...menu.children].indexOf(document.activeElement);
  menu.replaceChildren(
    ...[["", total], ...baseCounts()].map(([base, count]) => {
      const row = button(
        null,
        () => {
          view.base = base;
          closeFilter(true);
          render();
        },
        { cls: "item" + (base === view.base ? " current" : "") },
      );
      row.setAttribute("role", "menuitemradio");
      row.setAttribute("aria-checked", String(base === view.base));
      row.append(el("span", base || "전체"), el("small", String(count)));
      return row;
    }),
  );
  if (at >= 0) (menu.children[at] || menu.lastElementChild).focus();
}
function placeFilter() {
  const rect = $("filter").getBoundingClientRect();
  Object.assign($("filterMenu").style, {
    right: innerWidth - rect.right + "px",
    top: rect.bottom + 4 + "px",
    maxHeight: Math.min(380, innerHeight - rect.bottom - 12) + "px",
  });
}
function closeFilter(refocus) {
  if ($("filterMenu").hidden) return;
  $("filterMenu").hidden = true;
  $("filter").setAttribute("aria-expanded", "false");
  if (refocus) $("filter").focus();
}
$("filter").onclick = () => {
  if (!$("filterMenu").hidden) return closeFilter();
  fillFilter();
  placeFilter();
  $("filterMenu").hidden = false;
  $("filter").setAttribute("aria-expanded", "true");
  $("filterMenu").querySelector(".current")?.focus();
};
$("filterMenu").onkeydown = (e) => {
  const rows = [...$("filterMenu").children];
  const at = rows.indexOf(document.activeElement);
  const next = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: rows.length - 1 }[e.key];
  if (e.key === "Escape") closeFilter(true);
  else if (e.key === "Tab") return closeFilter(true);
  else if (next == null || e.altKey) return;
  else rows[(next + rows.length) % rows.length].focus();
  e.preventDefault();
};
document.addEventListener("pointerdown", ({ target }) => {
  if (!$("filterMenu").contains(target) && !$("filter").contains(target)) closeFilter();
});
window.addEventListener("blur", () => closeFilter());
window.addEventListener("resize", () => closeFilter());
/** `keep` holds the scroll position when only the data changed. */
function render(keep = false) {
  const view = views[tab];
  const isLibrary = tab === "library";
  for (const node of $("tabs").children) pressed(node, node.dataset.tab === tab);
  $("recipeActions").hidden = isLibrary;
  $("query").placeholder = isLibrary ? "LoRA 검색" : "레시피 검색";
  $("query").setAttribute("aria-label", isLibrary ? "LoRA 검색" : "레시피 검색");
  if ($("query").value !== view.query) $("query").value = view.query;
  const all = isLibrary ? library : recipes;
  drawFilter();
  shownItems = filtered();
  const top = $("scroll").scrollTop;
  const amount = keep ? Math.max(PAGE, rendered) : PAGE;
  rendered = 0;
  $("grid").className = isLibrary ? "" : "recipes";
  $("grid").replaceChildren();
  append(amount);
  $("scroll").scrollTop = keep ? top : 0;
  $("total").textContent = !view.loaded
    ? ""
    : shownItems.length === all.length
      ? all.length + "개"
      : `${shownItems.length} / ${all.length}개`;
  drawNote(view, all);
}
function drawNote(view, all) {
  const note = $("note");
  const [title, hint, actions] = note.children;
  note.hidden = shownItems.length > 0 && !view.error;
  if (note.hidden) return;
  const present = (heading, text, ...buttons) => {
    title.textContent = heading;
    hint.textContent = text;
    actions.replaceChildren(...buttons);
  };
  if (!view.loaded) present("불러오는 중…", "");
  else if (view.error)
    present("불러오지 못했습니다", view.error, button("다시 시도", loadAll));
  else if (all.length)
    present(
      "결과 없음",
      "",
      button("필터 지우기", () => {
        Object.assign(view, { query: "", base: "" });
        render();
      }),
    );
  else if (tab === "library")
    present(
      "LoRA 없음",
      "",
      button("Civitai에서 받기", () => openCivitai(), { cls: "primary" }),
    );
  else
    present(
      "레시피 없음",
      "",
      button("새 레시피", () => openRecipe(), { cls: "primary" }),
    );
}
function append(amount) {
  const next = shownItems.slice(rendered, rendered + amount);
  rendered += next.length;
  $("grid").append(...next.map(tab === "library" ? loraCard : recipeCard));
  // Observing again reports a sentinel that never left the viewport.
  more.disconnect();
  if (rendered < shownItems.length) more.observe($("more"));
}
const more = new IntersectionObserver(
  ([entry]) => {
    if (entry.isIntersecting) append(PAGE);
  },
  { rootMargin: "600px" },
);
function markAdded(node) {
  const added = !!inStudio(node.dataset.add);
  node.textContent = added ? "✓ 스튜디오" : "+ 스튜디오";
  node.classList.toggle("inStudio", added);
}
function loraCard(item) {
  const title = el("strong", item.title);
  const open = button(null, () => openLora(item), { cls: "open" });
  open.title = item.name;
  open.append(
    artwork("lora", item),
    box(
      "cardText",
      title,
      box(
        "meta",
        item.baseModel && el("span", item.baseModel, "pill"),
        folderNote(item) && el("small", folderNote(item)),
      ),
    ),
  );
  const add = button("", () => addLora(item));
  add.dataset.add = item.name;
  markAdded(add);
  return box("card", open, box("cardFoot", add));
}
const missingOf = (loras) => loras.filter((l) => l.missing && !l.exclude);
const loraLabel = (l) => l.modelName || findLora(l.localPath)?.title || l.fileName || stem(l.localPath);
function recipeCard(recipe) {
  const open = button(null, () => openRecipe(recipe), { cls: "open" });
  const active = recipe.loras.filter((l) => !l.exclude);
  const missing = missingOf(recipe.loras).length;
  const lines = active.slice(0, 3).map((l) => el("small", `${loraLabel(l)} · ${round(l.strength ?? 1)}`, "cut"));
  if (active.length > 3) lines.push(el("small", `외 ${active.length - 3}개`));
  open.title = ["편집", ...active.map((l) => `${loraLabel(l)} · ${round(l.strength ?? 1)}`)].join("\n");
  open.append(
    artwork("recipe", recipe),
    box(
      "cardText",
      el("strong", recipe.title),
      box(
        "meta",
        recipe.baseModel && el("span", recipe.baseModel, "pill"),
        el("small", `LoRA ${active.length}개`),
        missing && el("span", `누락 ${missing}`, "pill danger"),
      ),
      ...lines,
    ),
  );
  return box(
    "card recipe",
    open,
    box(
      "cardFoot",
      button("적용", () => applyRecipe(recipe, "replace"), { title: "스튜디오 LoRA를 이 레시피로 교체" }),
      button("추가", () => applyRecipe(recipe, "add"), { title: "스튜디오 LoRA에 더하기" }),
    ),
  );
}
function drawStackButton() {
  const count = stack?.loras?.length || 0;
  $("saveStack").disabled = !count;
  $("saveStack").lastElementChild.textContent = count || "";
  $("saveStack").setAttribute("aria-label", `스튜디오 스택 저장 (${count})`);
  $("saveStack").title = count
    ? ["스튜디오 스택 저장", ...stack.loras.map((l) => `${stem(l.name)} · ${l.strength}`)].join("\n")
    : "스튜디오에 추가된 LoRA 없음";
}

// ------------------------------------------------------------------ dialog parts
function fillDialog(dialog, titleId, title, body, foot) {
  const heading = el("strong", title);
  heading.id = titleId;
  const close = button("×", () => requestClose(dialog), { cls: "icon", title: "닫기" });
  dialog
    .querySelector("article")
    .replaceChildren(box("dialogHead", heading, close), box("dialogBody", ...body), box("dialogFoot", ...foot));
  if (!dialog.open) dialog.showModal();
  return heading;
}
/** Returns false once, with a warning, while the dialog holds unsaved edits. */
const guards = new Map();
function requestClose(dialog) {
  if (guards.get(dialog)?.() === false) return;
  dialog.close();
}
for (const dialog of document.querySelectorAll("dialog")) {
  dialog.addEventListener("cancel", (e) => {
    if (guards.get(dialog)?.() === false) e.preventDefault();
  });
  dialog.addEventListener("pointerdown", (e) => {
    if (e.target === dialog) requestClose(dialog);
  });
  dialog.addEventListener("close", () => {
    closeOptions();
    guards.delete(dialog);
    drawThumbActions = () => {};
  });
}
function guardEdits(dialog, isDirty, state) {
  let warned = false;
  guards.set(dialog, () => {
    if (warned || !isDirty()) return true;
    warned = true;
    setTimeout(() => (warned = false), 4000);
    setState(state, "저장하지 않았습니다. 다시 누르면 닫힙니다", true);
    return false;
  });
}
function setState(node, text = "", error = false) {
  node.textContent = text;
  node.classList.toggle("error", error);
}
const stateLine = () => {
  const node = el("small", null, "state");
  node.setAttribute("role", "status");
  return node;
};
/** Runs a task behind a button and reports failures in the dialog. */
async function attempt(node, state, label, task) {
  node.disabled = true;
  setState(state, label);
  try {
    await task();
    if (state.textContent === label) setState(state);
    return true;
  } catch (e) {
    setState(state, errorText(e), true);
    return false;
  } finally {
    node.disabled = false;
  }
}
function field(label, input, full) {
  const node = el("label", null, "formField" + (full ? " full" : ""));
  node.append(label, input.type === "text" && input.dataset.combo ? comboShell(input) : input);
  return node;
}
function textInput(value = "", placeholder = "") {
  const input = el("input");
  Object.assign(input, { type: "text", value, placeholder, spellcheck: false, autocomplete: "off" });
  return input;
}
function textArea(value = "", placeholder = "", rows = 2) {
  const input = el("textarea");
  Object.assign(input, { value, placeholder, rows, spellcheck: false });
  return input;
}
function checkbox(label, on) {
  const node = button(label, () => node.setAttribute("aria-checked", String(!node.checked())), { cls: "check" });
  node.setAttribute("role", "checkbox");
  node.setAttribute("aria-checked", String(on));
  node.checked = () => node.getAttribute("aria-checked") === "true";
  return node;
}
function strengthControl(value, onchange) {
  let current = value;
  const slider = el("input"),
    number = el("input");
  slider.type = "range";
  number.type = "number";
  Object.assign(slider, { min: -2, max: 2, step: 0.05, value });
  Object.assign(number, { min: -5, max: 5, step: 0.05, value: round(value) });
  for (const input of [slider, number]) input.setAttribute("aria-label", "LoRA 강도");
  const fill = () => slider.style.setProperty("--fill", (Number(slider.value) + 2) * 25 + "%");
  const change = (next) => {
    current = next;
    fill();
    onchange?.(next);
  };
  slider.oninput = () => {
    number.value = slider.value;
    change(slider.valueAsNumber);
  };
  number.oninput = () => {
    const next = number.valueAsNumber;
    if (!Number.isFinite(next) || Math.abs(next) > 5) return;
    slider.value = next;
    change(next);
  };
  number.onchange = () => (number.value = round(current));
  fill();
  const node = box("strength", slider, number);
  node.value = () => current;
  return node;
}
function progressBar() {
  const fill = el("i");
  const node = box("bar", fill);
  node.hidden = true;
  node.set = (percent) => {
    node.hidden = percent == null;
    if (percent != null) fill.style.width = Math.max(0, Math.min(100, percent)) + "%";
  };
  return node;
}
/** The host does not grant clipboard-write to panels, so copy through a selection. */
function copy(text) {
  const source = textArea(text);
  Object.assign(source.style, { position: "fixed", opacity: "0", height: "0" });
  const focused = document.activeElement;
  // Everything outside an open modal is inert and cannot be selected.
  (document.querySelector("dialog[open]") || document.body).append(source);
  source.select();
  const ok = document.execCommand("copy");
  source.remove();
  focused?.focus({ preventScroll: true });
  toast(ok ? "클립보드에 복사했습니다" : "복사하지 못했습니다", ok ? "info" : "error");
}

// ------------------------------------------------------------------ suggestions
let openList = null;
function closeOptions() {
  openList?.node.remove();
  openList?.input.setAttribute("aria-expanded", "false");
  openList = null;
}
function comboShell(input) {
  const shell = el("span", null, "combo");
  shell.append(input);
  return shell;
}
/** Rows are { value, label, note }. Picking fills the input unless `pick` is given. */
function combo(input, rows, pick) {
  input.dataset.combo = "1";
  input.setAttribute("role", "combobox");
  input.setAttribute("aria-expanded", "false");
  input.setAttribute("aria-autocomplete", "list");
  const choose = (row) => {
    closeOptions();
    if (pick) {
      input.value = "";
      return pick(row.value);
    }
    input.value = row.value;
    input.dispatchEvent(new Event("change"));
  };
  const highlight = (index) => {
    const items = [...openList.node.querySelectorAll(".item")];
    if (!items.length) return;
    openList.index = (index + items.length) % items.length;
    items.forEach((node, i) => node.setAttribute("aria-selected", String(i === openList.index)));
    items[openList.index].scrollIntoView({ block: "nearest" });
  };
  const show = (query) => {
    closeOptions();
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    const found = rows()
      .filter((r) => words.every((w) => `${r.label} ${r.note ?? ""} ${r.value.name ?? r.value}`.toLowerCase().includes(w)))
      .slice(0, 100);
    // Free text needs no "nothing found" message.
    if (!found.length && !pick) return;
    const node = box("options");
    node.setAttribute("role", "listbox");
    node.onpointerdown = (e) => e.preventDefault();
    node.append(
      ...found.map((row) => {
        const item = button(null, () => choose(row), { cls: "item" });
        item.type = "button";
        item.tabIndex = -1;
        item.setAttribute("role", "option");
        item.append(el("span", row.label));
        if (row.note) item.append(el("small", row.note));
        return item;
      }),
    );
    if (!found.length) node.append(box("note", "검색 결과 없음"));
    (input.closest("dialog") || document.body).append(node);
    if (node.showPopover) {
      node.popover = "manual";
      node.showPopover();
    }
    const rect = input.getBoundingClientRect();
    const below = innerHeight - rect.bottom - 12;
    const above = below < 180 && rect.top > below;
    Object.assign(node.style, {
      left: rect.left + "px",
      width: rect.width + "px",
      maxHeight: Math.min(260, above ? rect.top - 12 : below) + "px",
      ...(above ? { bottom: innerHeight - rect.top + 4 + "px" } : { top: rect.bottom + 4 + "px" }),
    });
    openList = { node, input, index: -1, found };
    input.setAttribute("aria-expanded", "true");
    if (query && pick) highlight(0);
  };
  input.onclick = () => openList?.input !== input && show("");
  input.oninput = () => show(input.value.trim());
  input.onblur = () => openList?.input === input && closeOptions();
  input.onkeydown = (e) => {
    if (e.isComposing || e.altKey || e.ctrlKey || e.metaKey) return;
    const active = openList?.input === input;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!active) show("");
      if (openList) highlight(openList.index + (e.key === "ArrowDown" ? 1 : openList.index < 0 ? 0 : -1));
    } else if (active && e.key === "Enter") {
      e.preventDefault();
      if (openList.found[openList.index]) choose(openList.found[openList.index]);
      else closeOptions();
    } else if (active && e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closeOptions();
    }
  };
  return input;
}
const folderInput = (value) =>
  combo(textInput(value, "루트 또는 새 폴더"), () =>
    libraryFolders.map((f) => ({ value: f, label: folderLabel(f) })),
  );
const baseInput = (value) =>
  combo(textInput(value, "예: Anima"), () =>
    unique([...library, ...recipes].map((i) => i.baseModel)).sort().map((b) => ({ value: b, label: b })),
  );
document.addEventListener(
  "scroll",
  (e) => {
    if (openList && !openList.node.contains(e.target)) closeOptions();
  },
  true,
);
window.addEventListener("resize", closeOptions);

// ------------------------------------------------------------------ downloads
const downloads = new Map();
async function download(params, onProgress) {
  const jobId = crypto.randomUUID();
  downloads.set(jobId, onProgress);
  try {
    return await action("civitai_download", { ...params, jobId });
  } finally {
    downloads.delete(jobId);
  }
}

// ------------------------------------------------------------------ LoRA detail
function openLora(item) {
  const dialog = $("loraDialog");
  const state = stateLine();
  const file = el("small"),
    badges = box("wrap"),
    link = el("a", "Civitai ↗");
  Object.assign(link, { target: "_blank", rel: "noopener noreferrer" });
  const fetchInfo = button(
    "Civitai 조회",
    () =>
      attempt(fetchInfo, state, "Civitai 확인 중…", async () => {
        const data = await action("lora_detail", { name: item.name, fetchCivitai: true });
        if (data.civitaiError) throw Error("Civitai 연결 실패");
        merge(data);
        if (!data.civitai) setState(state, "Civitai에 없는 파일");
      }),
    { cls: "quiet" },
  );
  const title = textInput(item.title),
    base = baseInput(item.baseModel),
    words = textArea((item.trainedWords || []).join("\n"), "한 줄에 하나씩", 3),
    notes = textArea(item.notes, "");
  const wordChips = box("wrap words"),
    description = el("p", null, "description");
  const readWords = () => unique(words.value.split("\n").map((w) => w.trim()));
  const edits = () => {
    const changes = {};
    if (title.value.trim() && title.value.trim() !== item.title) changes.title = title.value.trim();
    if (base.value.trim() !== (item.baseModel || "")) changes.baseModel = base.value.trim();
    if (notes.value !== (item.notes || "")) changes.notes = notes.value;
    if (JSON.stringify(readWords()) !== JSON.stringify(item.trainedWords || []))
      changes.trainedWords = readWords();
    return changes;
  };
  const tools = $("loraTools").content.cloneNode(true);
  const [editPanel, filePanel] = tools.querySelectorAll("details");
  const hint = editPanel.querySelector("small");
  const updateHint = () => {
    hint.textContent = Object.keys(edits()).length ? "수정됨" : "저장됨";
  };
  editPanel.addEventListener("input", updateHint);
  const wordActions = [
    button("모두 복사", () => copy(readWords().join(", ")), { cls: "quiet" }),
    button("프롬프트에 넣기", () => sendToStudio({ triggerWords: readWords() }), { cls: "quiet" }),
  ];
  const drawWords = () => {
    const list = readWords();
    for (const node of wordActions) node.hidden = !list.length;
    wordChips.replaceChildren(
      ...(list.length
        ? list.map((word) => button(word, () => copy(word), { title: "복사: " + word }))
        : [el("small", "없음")]),
    );
  };
  words.oninput = drawWords;
  let heading;
  const drawFile = () => {
    if (heading) heading.textContent = item.title;
    updateHint();
    file.title = file.textContent = item.name;
    badges.replaceChildren(
      ...[item.baseModel, item.civitai?.versionName, formatSize(item.sizeBytes)]
        .filter(Boolean)
        .map((text) => el("span", text, "pill")),
    );
    const url = item.civitai?.url;
    link.hidden = !/^https:\/\//i.test(url || "");
    if (!link.hidden) link.href = url;
    fetchInfo.hidden = !link.hidden || !!context.localOnly;
  };
  /** Embedded or remote details only fill what the library entry lacks. */
  const merge = (data) => {
    if (!words.value.trim() && data.trainedWords?.length) {
      words.value = data.trainedWords.join("\n");
      drawWords();
    }
    if (data.civitai?.url && !item.civitai?.url) item = { ...item, civitai: data.civitai };
    description.textContent = plainText(data.description);
    description.hidden = !description.textContent;
    drawFile();
  };
  description.hidden = true;

  const strength = strengthControl(inStudio(item.name)?.strength ?? 1);
  const include = checkbox("트리거워드 포함", false);
  const add = button(
    "스튜디오에 추가",
    () =>
      sendToStudio({
        loras: [{ name: item.name, strength: strength.value() }],
        triggerWords: include.checked() ? readWords() : [],
        label: item.title,
      }),
    { cls: "primary" },
  );
  const save = button("저장", () =>
    attempt(save, state, "저장 중…", async () => {
      const changes = edits();
      if (!Object.keys(changes).length) return setState(state, "변경 없음");
      const { item: saved } = await action("update_lora_metadata", { name: item.name, ...changes });
      item = saved;
      base.value = item.baseModel || "";
      drawFile();
      setState(state, "저장했습니다");
      reloadSoon();
    }),
  );

  const folder = folderInput(item.folder),
    rename = textInput(item.fileName);
  const manage = async (params, message) => {
    const { newName } = await action("manage_lora", { name: item.name, ...params });
    const parts = newName.split("/");
    item = { ...item, name: newName, fileName: stem(parts.pop()), folder: parts.join("/") };
    folder.value = item.folder;
    rename.value = item.fileName;
    drawFile();
    setState(state, message);
    reloadSoon();
  };
  const move = button("이동", () => {
    const targetFolder = cleanFolder(folder.value);
    if (targetFolder === item.folder) return setState(state, "이미 이 폴더에 있습니다");
    attempt(move, state, "이동 중…", () => manage({ op: "move", targetFolder }, `${folderLabel(targetFolder)} 폴더로 옮겼습니다`));
  });
  const renameButton = button("변경", () => {
    const newName = rename.value.trim();
    if (!newName || newName === item.fileName) return setState(state, "새 이름을 입력하세요");
    attempt(renameButton, state, "이름 변경 중…", () => manage({ op: "rename", newName }, "이름을 바꿨습니다"));
  });
  const remove = confirmButton("파일 삭제", "미리보기·메타데이터까지 삭제할까요?", (yes) =>
    attempt(yes, state, "삭제 중…", async () => {
      await action("manage_lora", { op: "delete", name: item.name });
      toast(`‘${item.title}’ LoRA를 삭제했습니다`);
      dialog.close();
      reloadSoon();
    }),
  );
  const withButton = (input, node) => box("row", comboShellIfNeeded(input), node);

  // Thumbnail controls
  let thumbBusy = false;
  let art = artwork("lora", item);
  const overlayLabel = el("span");
  const thumbPicker = el("button", null, "thumbPicker");
  thumbPicker.type = "button";
  thumbPicker.append(art, box("thumbOverlay", overlayLabel));
  const fileInput = el("input");
  fileInput.type = "file";
  fileInput.accept = "image/png,image/jpeg,image/webp,image/gif,image/bmp,image/avif,image/*";
  fileInput.hidden = true;
  const pickFile = button("", () => !thumbBusy && fileInput.click());
  const useCard = button("선택 카드", () => {
    const card = selectedCard();
    if (!card) return setState(state, "캔버스에서 이미지 카드를 선택하세요", true);
    runThumbTask(useCard, "이미지 읽는 중…", async () => {
      const dataUrl = await cardImage(card);
      await savePreview(dataUrl);
    });
  });
  const clearThumb = button(
    "제거",
    () =>
      runThumbTask(clearThumb, "썸네일 제거 중…", async () => {
        const { item: saved } = await action("set_lora_preview", {
          name: item.name,
          clearPreview: true,
        });
        item = { ...item, ...saved, civitai: saved.civitai?.url ? saved.civitai : item.civitai };
        forgetPreview("lora", item.name);
        syncLibraryItem(item);
        refreshArt(null);
        setState(state, "썸네일을 제거했습니다");
      }),
    { cls: "quiet" },
  );
  const drawThumbControls = () => {
    const card = selectedCard();
    const has = !!item.hasPreview;
    pickFile.textContent = has ? "썸네일 변경" : "썸네일 추가";
    pickFile.disabled = thumbBusy;
    thumbPicker.disabled = thumbBusy;
    thumbPicker.title = has
      ? "클릭하거나 이미지를 드래그해 썸네일 변경"
      : "클릭하거나 이미지를 드래그해 썸네일 추가";
    thumbPicker.setAttribute("aria-label", thumbPicker.title);
    if (!thumbPicker.classList.contains("dragging")) {
      overlayLabel.textContent = has ? "변경" : "추가";
    }
    useCard.disabled = thumbBusy || !card;
    useCard.title = card
      ? `선택한 캔버스 카드 사용${card.label ? `: ${card.label}` : ""}`
      : "캔버스에서 이미지 카드를 선택하세요";
    clearThumb.hidden = !has;
    clearThumb.disabled = thumbBusy;
  };
  const refreshArt = (dataUrl) => {
    const next = artwork("lora", item);
    if (dataUrl !== undefined) showImage(next, dataUrl);
    art.replaceWith(next);
    art = next;
    drawThumbControls();
  };
  const savePreview = async (dataUrl) => {
    const had = !!item.hasPreview;
    const { item: saved } = await action("set_lora_preview", {
      name: item.name,
      previewBase64: dataUrl,
    });
    item = { ...item, ...saved, civitai: saved.civitai?.url ? saved.civitai : item.civitai };
    rememberPreview("lora", item, dataUrl);
    syncLibraryItem(item);
    refreshArt(dataUrl);
    setState(state, had ? "썸네일을 변경했습니다" : "썸네일을 추가했습니다");
  };
  const runThumbTask = async (node, label, task) => {
    if (thumbBusy) return;
    thumbBusy = true;
    drawThumbControls();
    try {
      await attempt(node, state, label, task);
    } finally {
      thumbBusy = false;
      drawThumbControls();
    }
  };
  const uploadPreviewFile = (blob) =>
    runThumbTask(pickFile, "썸네일 저장 중…", async () => {
      const dataUrl = await encodePreviewBlob(blob);
      await savePreview(dataUrl);
    });
  thumbPicker.onclick = () => !thumbBusy && fileInput.click();
  fileInput.onchange = () => {
    const picked = fileInput.files?.[0];
    fileInput.value = "";
    if (picked) uploadPreviewFile(picked);
  };
  const hasFileTransfer = (e) => Array.from(e.dataTransfer?.types || []).includes("Files");
  let dragDepth = 0;
  dialog.ondragenter = (e) => {
    if (thumbBusy || !hasFileTransfer(e)) return;
    e.preventDefault();
    dragDepth++;
    thumbPicker.classList.add("dragging");
    overlayLabel.textContent = "놓아서 적용";
  };
  dialog.ondragover = (e) => {
    if (thumbBusy || !hasFileTransfer(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "copy";
  };
  dialog.ondragleave = (e) => {
    if (!hasFileTransfer(e)) return;
    dragDepth = Math.max(0, dragDepth - 1);
    if (dragDepth === 0) {
      thumbPicker.classList.remove("dragging");
      drawThumbControls();
    }
  };
  dialog.ondrop = (e) => {
    if (!hasFileTransfer(e)) return;
    e.preventDefault();
    dragDepth = 0;
    thumbPicker.classList.remove("dragging");
    drawThumbControls();
    if (thumbBusy) return;
    const files = [...(e.dataTransfer?.files || [])];
    const picked = files.find((f) => f.type.startsWith("image/")) || files[0];
    if (picked) uploadPreviewFile(picked);
  };
  dialog.onpaste = (e) => {
    if (thumbBusy) return;
    const files = [...(e.clipboardData?.items || [])]
      .filter((entry) => entry.kind === "file" && entry.type.startsWith("image/"))
      .map((entry) => entry.getAsFile())
      .filter(Boolean);
    if (!files.length) return;
    e.preventDefault();
    uploadPreviewFile(files[0]);
  };
  drawThumbActions = () => {
    if (dialog.open && thumbPicker.isConnected) drawThumbControls();
  };

  editPanel.append(section(null,
    box("fields", field("제목", title), field("베이스 모델", base),
      field("트리거워드", words, true), field("메모", notes, true)),
    save, description,
  ));
  filePanel.append(section(null,
    box("fields", labelled("폴더 이동", withButton(folder, move)),
      labelled("이름 변경", withButton(rename, renameButton))),
    remove,
  ));
  drawWords();
  drawFile();
  drawThumbControls();
  heading = fillDialog(
    dialog,
    "loraTitle",
    item.title,
    [
      box(
        "summary",
        thumbPicker,
        box(
          "",
          badges,
          file,
          box("wrap", link, fetchInfo),
          box("wrap thumbActions", pickFile, useCard, clearThumb, fileInput),
        ),
      ),
      box("quickControls", strength, include),
      section(["트리거워드", ...wordActions], wordChips),
      editPanel,
      filePanel,
    ],
    [state, add],
  );
  guardEdits(dialog, () => Object.keys(edits()).length > 0, state);
  const { name } = item;
  action("lora_detail", { name, fetchCivitai: false })
    .then((data) => dialog.open && heading.isConnected && merge(data))
    .catch(() => {});
}
const comboShellIfNeeded = (input) => (input.dataset.combo ? comboShell(input) : input);
/** A label element would forward clicks on its text to the first control, here often a button. */
function labelled(label, content) {
  const node = box("formField", el("span", label), content);
  content.querySelector("input")?.setAttribute("aria-label", label);
  return node;
}
function section(head, ...children) {
  const node = el("section");
  if (head) node.append(box("sectionHead", el("h2", head[0]), ...head.slice(1)));
  node.append(...children.filter(Boolean));
  return node;
}
function confirmButton(label, question, run) {
  const node = box("row wrap");
  const ask = button(
    label,
    () => {
      const no = button("취소", () => {
        node.replaceChildren(ask);
        ask.focus();
      });
      const yes = button("삭제", () => run(yes), { cls: "danger" });
      node.replaceChildren(el("small", question), no, yes);
      no.focus();
    },
    { cls: "danger" },
  );
  node.append(ask);
  return node;
}

// ------------------------------------------------------------------ recipe editor
const fromLibrary = (item, strength = 1) => ({
  localPath: item.name,
  fileName: item.fileName,
  strength,
  hash: item.sha256 || undefined,
  modelVersionId: item.civitai?.versionId ?? undefined,
  modelName: item.title,
  modelVersionName: item.civitai?.versionName || undefined,
  exclude: false,
  missing: false,
});
function stackDraft() {
  const loras = stack.loras.map(({ name, strength }) => {
    // SD.cpp profiles can use another models folder, so their files are matched by name.
    const item =
      findLora(name) || library.find((l) => l.fileName.toLowerCase() === stem(name).toLowerCase());
    return item
      ? fromLibrary(item, strength)
      : { fileName: stem(name), strength, exclude: false, missing: true };
  });
  return {
    title: "",
    baseModel:
      stack.baseModel || loras.map((l) => findLora(l.localPath)?.baseModel).find(Boolean) || "",
    tags: [],
    prompt: stack.prompt || "",
    negativePrompt: stack.negative || "",
    loras,
  };
}
/** Longest edge 768px, which stays far below the plugin's preview limit. */
async function encodePreviewBlob(blob) {
  if (!blob) throw Error("이미지를 읽지 못했습니다");
  let bitmap;
  try {
    bitmap = await createImageBitmap(blob);
  } catch {
    throw Error("지원하지 않는 이미지 형식입니다");
  }
  try {
    const scale = Math.min(1, 768 / Math.max(bitmap.width, bitmap.height));
    const canvas = el("canvas");
    canvas.width = Math.max(1, Math.round(bitmap.width * scale));
    canvas.height = Math.max(1, Math.round(bitmap.height * scale));
    const draw = canvas.getContext("2d");
    draw.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    const webp = canvas.toDataURL("image/webp", 0.88);
    if (webp.startsWith("data:image/webp;")) return webp;
    // JPEG has no alpha and would turn transparent areas black.
    draw.globalCompositeOperation = "destination-over";
    draw.fillStyle = "#fff";
    draw.fillRect(0, 0, canvas.width, canvas.height);
    return canvas.toDataURL("image/jpeg", 0.85);
  } finally {
    bitmap.close();
  }
}
async function cardImage({ mediaUrl }) {
  const response = await fetch(mediaUrl);
  if (!response.ok) throw Error("선택한 이미지를 읽지 못했습니다");
  return encodePreviewBlob(await response.blob());
}
const selectedCard = () => {
  const card = context?.selection?.[0];
  return card?.mediaKind === "image" && card.mediaUrl ? card : null;
};
let drawThumbActions = () => {};
function openRecipe(source) {
  const dialog = $("recipeDialog");
  const recipe = source || { title: "", baseModel: "", tags: [], prompt: "", negativePrompt: "", loras: [] };
  let { id } = recipe;
  let loras = recipe.loras.map((l) => ({ ...l, strength: l.strength ?? 1 }));
  // A new thumbnail wins over removing the saved one.
  let image = null,
    cleared = false;
  const state = stateLine();
  const title = textInput(recipe.title, "레시피 이름"),
    base = baseInput(recipe.baseModel),
    tags = textInput((recipe.tags || []).join(", "), "쉼표로 구분"),
    prompt = textArea(recipe.prompt, "", 3),
    negative = textArea(recipe.negativePrompt);
  const values = () => ({
    title: title.value.trim(),
    baseModel: base.value.trim(),
    tags: unique(tags.value.split(",").map((t) => t.trim())),
    prompt: prompt.value,
    negativePrompt: negative.value,
    loras,
  });
  // A stack taken from Studio is not saved anywhere yet, so it starts out dirty.
  let saved = id || !loras.length ? JSON.stringify(values()) : "";

  // Thumbnail
  const drawArt = () => {
    const hasPreview = recipe.hasPreview && !cleared && !image;
    const node = artwork("recipe", { ...recipe, hasPreview, title: recipe.title || "레시피" });
    if (image) showImage(node, image);
    return node;
  };
  let art = drawArt();
  // A new node also drops a saved preview that is still loading.
  const updateArt = () => {
    const next = drawArt();
    art.replaceWith(next);
    art = next;
    drawThumbActions();
  };
  const useCard = button("선택 카드 사용", () =>
    attempt(useCard, state, "이미지 읽는 중…", async () => {
      const card = selectedCard();
      if (!card) throw Error("캔버스에서 이미지 카드를 선택하세요");
      image = await cardImage(card);
      updateArt();
    }).then(() => drawThumbActions()),
  );
  const clearCard = button(
    "",
    () => {
      if (image) image = null;
      else cleared = !cleared;
      updateArt();
    },
    { cls: "quiet" },
  );
  const cardHint = el("small");
  drawThumbActions = () => {
    const card = selectedCard();
    useCard.disabled = !card;
    clearCard.hidden = !image && !recipe.hasPreview;
    clearCard.textContent = image ? "선택 취소" : cleared ? "제거 취소" : "썸네일 제거";
    cardHint.textContent = card ? card.label || "" : "캔버스에서 이미지 선택";
  };

  // LoRA rows
  const rows = box("loraRows");
  const missingBox = box("");
  const count = el("h2");
  const picker = combo(
    textInput("", "LoRA 추가"),
    () =>
      library
        .filter((l) => !loras.some((x) => pathKey(x.localPath) === pathKey(l.name)))
        .map((l) => ({
          value: l,
          label: l.title,
          note: unique([folderNote(l), l.baseModel]).join(" · "),
        })),
    (item) => {
      loras = [...loras, fromLibrary(item)];
      if (!base.value) base.value = item.baseModel || "";
      drawRows();
    },
  );
  const drawRows = () => {
    count.textContent = `LoRA ${loras.length}개`;
    rows.replaceChildren(
      ...loras.map((lora) => {
        const name = el("span", loraLabel(lora), "name");
        name.title = lora.localPath || lora.fileName || "";
        const remove = button(
          "×",
          () => {
            loras = loras.filter((l) => l !== lora);
            drawRows();
          },
          { cls: "icon", title: "LoRA 제거" },
        );
        return box(
          "",
          box(
            "row",
            name,
            lora.missing && el("span", "누락", "pill danger"),
            lora.exclude && el("span", "제외됨", "pill"),
            remove,
          ),
          strengthControl(lora.strength, (strength) => (lora.strength = strength)),
        );
      }),
    );
    drawMissing();
  };
  let fetching = false;
  const drawMissing = () => {
    if (fetching) return;
    const missing = missingOf(loras);
    const available = missing.filter((l) => l.modelVersionId);
    missingBox.replaceChildren();
    if (!missing.length) return;
    if (!available.length || context.localOnly) {
      missingBox.append(
        el(
          "small",
          context.localOnly
            ? "로컬 전용 스페이스라 받을 수 없습니다"
            : "Civitai 정보가 없어 받을 수 없습니다",
        ),
      );
      return;
    }
    const target = folderInput(suggestFolder(base.value.trim()));
    const bar = progressBar();
    const get = button(`누락 LoRA 받기 (${available.length})`, () => fetchMissing(available, target, bar, get));
    missingBox.append(labelled("받을 폴더", box("row", comboShell(target), get)), bar);
  };
  const fetchMissing = async (available, target, bar, get) => {
    fetching = get.disabled = true;
    const folder = cleanFolder(target.value);
    const clean = JSON.stringify(values()) === saved;
    let done = 0,
      failure = "";
    for (const [index, lora] of available.entries()) {
      const step = (percent = 0) => {
        bar.set((index * 100 + percent) / available.length);
        setState(state, `${loraLabel(lora)} 받는 중… ${Math.round(percent)}% (${index + 1}/${available.length})`);
      };
      step();
      try {
        const { name } = await download({ versionId: lora.modelVersionId, folder }, step);
        Object.assign(lora, { localPath: name, missing: false });
        done++;
      } catch (e) {
        failure = `${loraLabel(lora)}: ${errorText(e)}`;
      }
    }
    fetching = false;
    // Installing a file is not an edit, so it must not trigger the unsaved warning.
    if (clean) saved = JSON.stringify(values());
    setState(state, failure || `LoRA ${done}개를 받았습니다`, !!failure);
    if (done && !dialog.open) toast(`누락된 LoRA ${done}개를 받았습니다`);
    await loadAll();
    drawRows();
  };

  const save = button("저장", () =>
    attempt(save, state, "저장 중…", async () => {
      const draft = values();
      if (!draft.title) {
        title.focus();
        throw Error("레시피 이름을 입력하세요");
      }
      if (!loras.length) throw Error("LoRA를 하나 이상 추가하세요");
      const snapshot = JSON.stringify(draft);
      const params = {
        ...draft,
        loras: loras.map(({ localPath, missing, ...l }) => ({
          ...Object.fromEntries(
            ["fileName", "strength", "hash", "modelVersionId", "modelName", "modelVersionName", "exclude"]
              .filter((key) => l[key] != null)
              .map((key) => [key, l[key]]),
          ),
          ...(localPath && !missing && { localPath }),
        })),
      };
      if (id) params.id = id;
      // The field shows the canonical name, so an untouched one must not replace the saved name.
      if (id && draft.baseModel === (recipe.baseModel || "")) delete params.baseModel;
      if (image) params.previewBase64 = image;
      else if (id && cleared) params.clearPreview = true;
      const result = await action("save_lora_recipe", params);
      id = result.recipe?.id ?? id;
      saved = snapshot;
      image = null;
      cleared = false;
      toast(`‘${draft.title}’ 레시피를 저장했습니다`);
      dialog.close();
      if (tab !== "recipes") tab = "recipes";
      await load("recipes");
      render(true);
    }),
  { cls: "primary" });
  const current = () => ({ ...values(), title: title.value.trim() });
  const remove =
    id &&
    confirmButton("레시피 삭제", "레시피만 삭제할까요?", (yes) =>
      attempt(yes, state, "삭제 중…", async () => {
        await action("delete_lora_recipe", { id });
        toast(`‘${recipe.title}’ 레시피를 삭제했습니다`);
        dialog.close();
        load("recipes");
      }),
    );

  drawRows();
  drawThumbActions();
  const loraSection = section(null, box("sectionHead", count), rows, comboShell(picker), missingBox);
  fillDialog(
    dialog,
    "recipeTitle",
    id ? "레시피 편집" : "새 레시피",
    [
      box("summary", art, box("", useCard, clearCard, cardHint)),
      box("fields", field("제목", title), field("베이스 모델", base), field("태그", tags, true)),
      loraSection,
      section(null, box("fields", field("프롬프트", prompt, true), field("네거티브", negative, true))),
      remove && section(null, remove),
    ],
    [
      state,
      button("추가", () => applyRecipe(current(), "add"), { title: "스튜디오 LoRA에 더하기" }),
      button("적용", () => applyRecipe(current(), "replace"), { title: "스튜디오 LoRA를 이 레시피로 교체" }),
      save,
    ],
  );
  guardEdits(dialog, () => !!image || cleared || JSON.stringify(values()) !== saved, state);
  if (!id) title.focus();
}

// ------------------------------------------------------------------ Civitai
let civitaiBusy = false;
const KEY_SOURCES = { plugin: "플러그인 설정", env: "환경 변수", "lora-manager": "LoRA Manager" };
function openCivitai() {
  const dialog = $("civitaiDialog");
  // Reopening during a download returns to its progress.
  if (civitaiBusy) return dialog.open || dialog.showModal();
  const state = stateLine();
  const address = textInput("", "Civitai 주소 또는 ID");
  address.setAttribute("aria-label", "Civitai 주소 또는 ID");
  const hint = el("small");
  const drawHint = () => {
    hint.textContent = context.localOnly
      ? "로컬 전용 스페이스에서는 사용할 수 없습니다"
      : !info
        ? ""
        : info.hasApiKey
          ? `API 키 · ${KEY_SOURCES[info.apiKeySource] || info.apiKeySource}`
          : "API 키 없음 · 공개 모델만";
  };
  drawHint();
  action("lora_manager_info")
    .then((data) => {
      info = data;
      drawHint();
    })
    .catch(() => {});
  const result = box("");
  const foot = [];
  const lookup = button("조회", () => {
    const urlOrId = address.value.trim();
    if (!urlOrId) return address.focus();
    attempt(lookup, state, "Civitai 확인 중…", async () => {
      const model = await action("civitai_lookup", { urlOrId });
      if (!model.versions?.length) throw Error("받을 수 있는 버전이 없습니다");
      drawModel(model, model.selectedVersionId);
    });
  });
  address.onkeydown = (e) => {
    if (e.key !== "Enter" || e.isComposing) return;
    e.preventDefault();
    if (!lookup.disabled) lookup.click();
  };
  address.disabled = lookup.disabled = !!context.localOnly;

  function drawModel(model, versionId) {
    const version = model.versions.find((v) => v.versionId === versionId) || model.versions[0];
    const supported = /lora|locon|dora/i.test(model.modelType || "lora");
    const pick = box("pills versions");
    pick.append(
      ...model.versions.map((v) => {
        const node = button(v.name || String(v.versionId), () => {
          if (civitaiBusy) return;
          setState(state);
          drawModel(model, v.versionId);
        });
        pressed(node, v === version);
        return node;
      }),
    );
    const art = box("art", el("span", initials(model.modelName), "initials"));
    // The panel's CSP blocks remote images, so only inline previews can be shown.
    const previewUrl = version.previewDataUrl || version.previewUrl || "";
    if (/^(data|blob):/.test(previewUrl)) showImage(art, previewUrl);
    const link = el("a", "Civitai에서 보기 ↗");
    Object.assign(link, {
      target: "_blank",
      rel: "noopener noreferrer",
      href: `https://civitai.com/models/${model.modelId}?modelVersionId=${version.versionId}`,
    });
    const words = version.trainedWords || [];
    const text = plainText(model.description);
    const parts = [
      box(
        "summary",
        art,
        box(
          "",
          el("strong", model.modelName),
          box(
            "wrap",
            ...unique([model.modelType, version.baseModel, formatSize(version.sizeBytes)]).map((t) => el("span", t, "pill")),
          ),
          el("small", version.fileName),
          version.installedPath && el("small", "✓ 설치됨 · " + version.installedPath),
          link,
        ),
      ),
      model.versions.length > 1 && section(["버전"], pick),
      words.length > 0 &&
        section(["트리거워드"], box("wrap words", ...words.map((w) => button(w, () => copy(w), { title: "복사: " + w })))),
      text && el("p", text, "description"),
    ];
    if (!supported) parts.push(el("small", "LoRA가 아닌 모델입니다"));
    if (version.installedPath) {
      const include = checkbox("트리거워드 포함", false);
      include.hidden = !words.length;
      parts.push(
        section(
          null,
          box(
            "row wrap",
            button(
              "스튜디오에 바로 추가",
              () =>
                sendToStudio({
                  loras: [{ name: version.installedPath, strength: inStudio(version.installedPath)?.strength ?? 1 }],
                  triggerWords: include.checked() ? words : [],
                  label: model.modelName,
                }),
              { cls: "primary" },
            ),
            include,
          ),
        ),
      );
    } else if (supported) {
      const folder = folderInput(suggestFolder(version.baseModel)),
        name = textInput(stem(version.fileName)),
        bar = progressBar();
      const get = button(
        "다운로드",
        async () => {
          civitaiBusy = lookup.disabled = address.disabled = true;
          const step = (percent) => {
            bar.set(percent ?? 0);
            setState(state, `받는 중… ${Math.round(percent ?? 0)}%`);
          };
          step(0);
          const ok = await attempt(get, state, "받는 중… 0%", async () => {
            const params = { versionId: version.versionId, folder: cleanFolder(folder.value) };
            const fileName = name.value.trim();
            if (fileName && fileName !== stem(version.fileName)) params.fileName = fileName;
            const { name: installed } = await download(params, step);
            version.installedPath = installed;
          });
          civitaiBusy = lookup.disabled = address.disabled = false;
          if (!ok) {
            bar.set(null);
            if (!dialog.open) toast(`‘${model.modelName}’ 다운로드에 실패했습니다`, "error");
            return;
          }
          toast(`‘${model.modelName}’ LoRA를 받았습니다`);
          drawModel(model, version.versionId);
          setState(state, "완료");
          loadAll();
        },
        { cls: "primary" },
      );
      parts.push(
        section(null, box("fields", field("저장 폴더", folder), field("파일 이름", name)), box("row", el("span", null, "spacer"), get), bar),
      );
    }
    result.className = "dialogResult";
    result.replaceChildren(...parts.filter(Boolean));
  }
  foot.push(state);
  fillDialog(dialog, "civitaiTitle", "Civitai에서 받기", [box("formField", box("row", address, lookup), hint), result], foot);
  address.focus();
}

// ------------------------------------------------------------------ controls
for (const node of $("tabs").children)
  node.onclick = () => {
    if (tab === node.dataset.tab) return;
    tab = node.dataset.tab;
    closeFilter();
    render();
  };
let queryTimer;
$("query").oninput = () => {
  views[tab].query = $("query").value;
  clearTimeout(queryTimer);
  queryTimer = setTimeout(render, 80);
};
$("reload").onclick = async () => {
  $("reload").disabled = true;
  previews.clear();
  await loadAll();
  $("reload").disabled = false;
};
$("openCivitai").onclick = () => openCivitai();
$("newRecipe").onclick = () => openRecipe();
$("saveStack").onclick = () => stack?.loras?.length && openRecipe(stackDraft());
// Workspace and tile shortcuts belong to the host, except while typing.
window.addEventListener("keydown", (e) => {
  // The scratchpad (Alt+S, Alt+Shift+S) and the command palette (Ctrl/Cmd+K) also open while typing.
  const anywhere =
    (e.altKey && !e.ctrlKey && !e.metaKey && e.code === "KeyS") ||
    ((e.ctrlKey || e.metaKey) && !e.altKey && e.code === "KeyK");
  if (e.repeat) return;
  if (!anywhere) {
    if (!e.altKey || e.ctrlKey || e.metaKey || e.isComposing) return;
    if (!e.key.startsWith("Arrow") && !/^(KeyZ|Digit[1-9]|Backquote)$/.test(e.code)) return;
    if (e.target.closest?.("input, textarea, [contenteditable]")) return;
  }
  e.preventDefault();
  const { key, code, altKey, shiftKey, ctrlKey, metaKey } = e;
  send({ type: "sietch:keydown", key, code, altKey, shiftKey, ctrlKey, metaKey });
});

// ------------------------------------------------------------------ messages
let themeKeys = [];
function applyTheme({ theme, cssVars }) {
  const root = document.documentElement;
  root.dataset.theme = theme || "dark";
  for (const key of themeKeys) root.style.removeProperty(key);
  themeKeys = Object.keys(cssVars || {}).filter((key) => key.startsWith("--"));
  for (const key of themeKeys) root.style.setProperty(key, cssVars[key]);
}
function onContext(data) {
  const first = !context;
  const configured = first || JSON.stringify(context.plugin) !== JSON.stringify(data.plugin);
  const moved = first || context.spaceDir !== data.spaceDir;
  context = data;
  applyTheme(data);
  if (moved) setStack(readStored(stackKey()));
  if (configured) loadAll();
  drawThumbActions();
}
if (channel)
  channel.onmessage = ({ data }) => {
    if (data?.type === "studio_stack") setStack(data);
  };
window.addEventListener("storage", (e) => {
  if (context && e.key === stackKey()) setStack(readStored(e.key));
});
function onProgress({ stage, jobId, percent, message }) {
  if (stage === "loras_changed") {
    forgetPreview("lora", message || "");
    reloadSoon();
  } else if (stage === "lora_recipes_changed") {
    forgetPreview("recipe", message || "");
    reloadSoon();
  } else if (stage === "civitai_download" && Number.isFinite(percent)) {
    downloads.get(jobId)?.(percent);
  }
}
window.addEventListener("message", ({ source, origin, data }) => {
  if (source !== window.parent || !data) return;
  if (hostOrigin !== "*" && origin !== hostOrigin) return;
  if (data.type === "sietch:response") {
    const task = pending.get(data.requestId);
    if (!task) return;
    pending.delete(data.requestId);
    if (data.ok) task.resolve(data.result);
    else task.reject(Error(data.error?.message || data.error || "요청 실패"));
  } else if (data.type === "sietch:context") onContext(data);
  else if (data.type === "sietch:progress" && data.event?.pluginId === "comfyui-headless")
    onProgress(data.event);
});
drawStackButton();
render();
send({ type: "sietch:ready" });
