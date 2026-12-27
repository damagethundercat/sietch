"use strict";
const $ = (id) => document.getElementById(id);
function el(tag, text, cls) {
  const node = document.createElement(tag);
  if (text != null) node.textContent = text;
  if (cls) node.className = cls;
  return node;
}
function button(label, action, title) {
  const node = el("button", label);
  node.onclick = action;
  if (title) {
    node.title = title;
    node.setAttribute("aria-label", title);
  }
  return node;
}
const pressed = (node, on) => node.setAttribute("aria-pressed", String(on));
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
const action = (action, params) => request("action", { action, params });
const COMFY = "comfyui-headless";
// Optional second engine. Its sd-cpp profiles join the recipe list while it is enabled.
const PEER = "local-inference";
const peerAction = (pluginId, action, params) =>
  request("action", { pluginId, action, params });
const peerPlugin = () =>
  context?.peers?.find((p) => p?.id === PEER && p.enabled !== false);
const main = document.querySelector("main");
const layout = document.querySelector(".layout");
const footer = document.querySelector("footer");
function setStage(text = "", error = false) {
  $("stage").textContent = $("stage").title = text;
  $("stage").classList.toggle("error", error);
}
function toast(message, kind = "info") {
  send({ type: "sietch:toast", kind, message });
}
function report(error) {
  setStage(error.message, true);
  if (!error.toasted) toast(error.message, "error");
}
const clone = (value) => JSON.parse(JSON.stringify(value));
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

let context,
  ready = false,
  shown = true,
  busy = false,
  cancelled = false,
  activeJob,
  hostJobId,
  lastSeed = null;
let recipes = [],
  recipe,
  pendingRestoreArtifactId,
  // Recipe key to select once the next list arrives.
  wanted,
  synced = false,
  revision = 0;
const queue = [];
const ownGeneratedIds = new Map();
const seenCardIds = new Set();
let pinnedRefs = [],
  dropSupport,
  lastAutoLoadedId,
  dirtySinceGenerate = false,
  submission = 0,
  pruneTimer;


// One document per Space. The panel port changes on every app start, so
// localStorage alone only survives reloads within a single session.
let studio = { savedAt: 0, drafts: {} },
  saveTimer;
const localKey = (spaceDir) => JSON.stringify(["comfyui-studio", spaceDir]);
const hosted = () => context?.sdkVersion >= 2;
function saveStudio() {
  clearTimeout(saveTimer);
  saveTimer = undefined;
  if (hosted())
    request("storageSet", {
      key: "studio_draft",
      value: studio,
      scope: "space",
    }).catch(() => {});
}
function touchStudio() {
  studio.savedAt = Date.now();
  try {
    localStorage.setItem(localKey(context.spaceDir), JSON.stringify(studio));
  } catch {}
  clearTimeout(saveTimer);
  saveTimer = setTimeout(saveStudio, 250);
}
async function loadStudio(spaceDir) {
  const valid = (v) =>
    v && typeof v === "object" && v.drafts && typeof v.drafts === "object"
      ? v
      : null;
  let local = null,
    remote = null;
  try {
    local = valid(JSON.parse(localStorage.getItem(localKey(spaceDir))));
  } catch {}
  if (hosted())
    remote = valid(
      await request("storageGet", {
        key: "studio_draft",
        scope: "space",
      }).catch(() => null),
    );
  const [first, second] =
    (local?.savedAt ?? 0) > (remote?.savedAt ?? 0)
      ? [local, remote]
      : [remote, local];
  return first || second || { savedAt: 0, drafts: {} };
}
const flushStudio = () => saveTimer !== undefined && saveStudio();
window.addEventListener("pagehide", flushStudio);
window.addEventListener("blur", flushStudio);
// ------------------------------------------------------------------ per-recipe state
//
// `form` holds every setting of the current recipe and is the only source for
// drafts, generation and saved defaults. Inputs just mirror it.
const KEYS = [
  "prompt", "negative", "width", "height", "batch", "seed", "randomSeed",
  "checkpoint", "steps", "cfg", "sampler", "scheduler",
  "upscaleMode", "upscaleModel", "upscaleScale", "loras", "exposed",
];
const SAMPLING = ["checkpoint", "steps", "cfg", "sampler", "scheduler"];
// These bindings already have their own control.
const RESERVED = new Set([
  ...SAMPLING, "prompt", "negativePrompt", "width", "height", "batchCount", "seed", "loras",
]);
let form = {},
  base = {};

function capabilities(r) {
  const controls = r?.controls || {};
  const has = (key) => !!r?.bindings?.[key] || controls[key] != null;
  return {
    hasPrompt: true,
    hasNegative: has("negativePrompt"),
    hasSize: has("width") && has("height"),
    hasSeed: has("seed"),
    hasCheckpoint: has("checkpoint"),
    hasSteps: has("steps"),
    hasCfg: has("cfg"),
    hasSampler: has("sampler"),
    hasScheduler: has("scheduler"),
    hasUpscale: !!controls.hasUpscale,
    canModelUpscale: false,
    hasLoraHook: !!r?.loraHook,
    ...r?.capabilities,
  };
}
let caps = capabilities();

const cleanLoras = (list) =>
  (Array.isArray(list) ? list : [])
    .map((l) => (typeof l === "string" ? { name: l } : l))
    .filter((l) => l?.name)
    .map(({ name, strength, enabled }) => ({
      name,
      strength: Number.isFinite(strength) ? strength : 1,
      enabled: enabled !== false,
    }));
function graphValue(r, key) {
  const { node, input } = r.bindings?.[key] || {};
  const value = r.workflow?.[node]?.inputs?.[input];
  return value !== null && typeof value === "object" ? undefined : value;
}
/** What the recipe itself asks for, before any edits in this Space. */
function baseline(r) {
  const defaults = r.defaults || {};
  const can = capabilities(r);
  const pick = (key) => defaults[key] ?? r.controls?.[key] ?? graphValue(r, key) ?? null;
  const text = (key) => String(defaults[key] ?? graphValue(r, key) ?? "");
  const seed = Number(defaults.seed ?? -1);
  return {
    prompt: text("prompt"),
    negative: text("negativePrompt"),
    width: pick("width"),
    height: pick("height"),
    batch: pick("batchCount") ?? 1,
    seed: seed > 0 ? seed : 0,
    randomSeed: !(seed >= 0),
    checkpoint: pick("checkpoint"),
    steps: pick("steps"),
    cfg: pick("cfg"),
    sampler: pick("sampler"),
    scheduler: pick("scheduler"),
    upscaleMode:
      defaults.upscaleMode ??
      (can.hasUpscale && defaults.upscaleEnabled !== false ? "workflow" : "off"),
    upscaleModel: defaults.upscaleModel ?? "",
    upscaleScale: defaults.upscaleTargetScale ?? defaults.upscaleScale ?? null,
    loras: cleanLoras(defaults.loras ?? r.defaultLoras),
    exposed: {},
  };
}
function overlay(r) {
  base = baseline(r);
  form = clone(base);
  let draft = studio.drafts[r.key];
  // Drafts used to be a [prompt, negative] pair.
  if (Array.isArray(draft)) draft = { prompt: draft[0], negative: draft[1] };
  if (!draft) return;
  // Untouched fields keep following the recipe, so edits made by the agent show up.
  for (const key of KEYS)
    if (draft[key] != null || (draft[key] === null && key === "upscaleScale"))
      if (!draft.edited || draft.edited.includes(key)) form[key] = clone(draft[key]);
}
function remember() {
  if (!recipe) return;
  studio.drafts[recipe.key] = {
    ...clone(form),
    edited: KEYS.filter((key) => !same(form[key], base[key])),
  };
  touchStudio();
}
function markEdited() {
  dirtySinceGenerate = true;
  $("restoreNotice").hidden = true;
}
function set(changes) {
  markEdited();
  Object.assign(form, changes);
  remember();
  draw();
}

// ------------------------------------------------------------------ engines
//
// Every entry of `recipes` has the shape of a ComfyUI recipe plus `engine`, `pluginId`
// and `key`. Names can repeat across engines, so entries are only compared by key.
const isSd = (r = recipe) => r?.engine === "sdcpp";
const slash = (path) => path.replaceAll("\\", "/");
const comfyEntry = (r) => ({ ...r, engine: "comfyui", pluginId: COMFY, key: r.name });
// What the backend falls back to when a profile leaves these out.
const SD_DEFAULTS = { width: 1024, height: 1024, steps: 20, cfg: 4.5 };
/** Profiles may write LoRA names relative to the models folder. */
const sdLoras = (list) =>
  cleanLoras(list).map((l) => ({ ...l, name: slash(l.name).replace(/^loras\//, "") }));
function sdEntry(profile) {
  const params = profile.params || {};
  const known = Object.entries(params).filter(([, value]) => value != null);
  return {
    engine: "sdcpp",
    pluginId: PEER,
    key: "sdcpp:" + profile.name,
    name: profile.name,
    description: profile.description,
    promptStyle: profile.promptStyle || profile.effectivePromptStyle || "natural",
    // Kept as received, so saving writes back everything Studio does not show.
    profile,
    defaults: { ...SD_DEFAULTS, ...Object.fromEntries(known), loras: sdLoras(params.loras) },
    capabilities: {
      hasPrompt: true,
      hasNegative: true,
      hasSize: true,
      hasSeed: true,
      hasCheckpoint: true,
      hasSteps: true,
      hasCfg: true,
      hasSampler: true,
      hasScheduler: true,
      hasLoraHook: true,
      hasUpscale: false,
      canModelUpscale: false,
      // Any image turns a run into img2img, so the profile has to ask for one.
      hasImage: !!params.referenceMode,
    },
  };
}
/** The settings of the current profile as sd-cpp parameters. */
function sdParams() {
  const params = {
    seed: form.randomSeed ? -1 : form.seed,
    batchCount: form.batch,
    // Always explicit, or cleared LoRAs would come back from the profile.
    // The backend ignores `enabled`, so disabled ones are left out.
    loras: form.loras
      .filter((l) => l.enabled)
      .map(({ name, strength }) => ({ name, strength })),
  };
  for (const key of ["width", "height", ...SAMPLING])
    if (form[key] != null && form[key] !== "") params[key] = form[key];
  if (form.negative || base.negative) params.negativePrompt = form.negative;
  return params;
}
/** Loads the engine behind the current recipe before the first run needs it. */
function warm() {
  if (busy) return;
  if (!isSd()) return action("warm_server").catch(() => {});
  if (!shown || document.hidden || context.gpuBusy || !peerPlugin()) return;
  peerAction(PEER, "warm_server", { profile: recipe.name }).catch(() => {});
}

// ------------------------------------------------------------------ recipes
function activate({ engine, name }) {
  // Only ComfyUI resolves a recipe per Space.
  if (engine !== "comfyui") return;
  action("set_active_recipe", { spaceDir: context.spaceDir, recipe: name }).catch((e) =>
    console.warn("Active recipe was not saved:", e.message),
  );
}
/** Drops everything that belongs to the recipe on screen, including late answers. */
function resetPickers() {
  closePopup();
  closeCombo();
  hideTags();
  stopSearch();
  optionsVersion++;
  filters.folder = filters.baseModel = "";
  manualFolder = false;
  $("search").value = "";
  openLora = null;
  negativeOpen = false;
}
function show(next, changed) {
  if (changed) {
    resetPickers();
    nodeOptions = emptyOptions(next);
  }
  recipe = next;
  caps = capabilities(recipe);
  references();
  if (recipe) overlay(recipe);
  draw();
  drawExposed();
  hydrate();
}
function switchTo(next) {
  if (!next) return;
  markEdited();
  remember();
  studio.recipe = next.key;
  touchStudio();
  const previous = recipe;
  show(next, previous !== next);
  activate(next);
  // ComfyUI keeps running across its recipes. Each profile can need another model.
  if (isSd() ? previous?.key !== next.key : isSd(previous)) warm();
  loadNodeOptions();
}
async function refresh() {
  const version = ++revision;
  try {
    const [comfy, sd] = await Promise.allSettled([
      action("list_recipes"),
      peerPlugin() ? peerAction(PEER, "list_profiles", {}) : null,
    ]);
    if (version !== revision) return;
    // One engine failing keeps its last known entries and never hides the other.
    const known = (engine) => recipes.filter((r) => r.engine === engine);
    const profiles = sd.reason
      ? known("sdcpp")
      : (sd.value?.profiles || [])
          .filter((p) => p?.name && p.generatorId === "sd-cpp")
          .map(sdEntry);
    if (comfy.reason && !profiles.length) throw comfy.reason;
    const data = comfy.value || {};
    recipes = [
      ...(comfy.reason ? known("comfyui") : (data.recipes || []).map(comfyEntry)),
      ...profiles,
    ];
    const failure = comfy.reason || sd.reason;
    const find = (key) => recipes.find((item) => item.key === key);
    $("empty").hidden = recipes.length > 0;
    layout.hidden = footer.hidden = !recipes.length;
    if (!recipes.length) {
      show(undefined, true);
      drawEmpty();
      if (!synced) warm();
      synced = true;
      return;
    }
    if (!busy && !rewriting) setStage(failure?.message, !!failure);
    const target = find(wanted);
    if (target) {
      wanted = undefined;
      synced = true;
      switchTo(target);
      applyPendingRestore();
      consumePendingApply();
      return;
    }
    // The saved choice comes first: its engine may have become available only now.
    const next =
      find(studio.recipe) || find(recipe?.key) || find(data.default) || recipes[0];
    const changed = next.key !== recipe?.key;
    show(next, changed);
    if (!synced && studio.recipe === next.key) activate(next);
    if (!synced || (changed && isSd())) warm();
    synced = true;
    loadNodeOptions();
    applyPendingRestore();
    consumePendingApply();
  } catch (e) {
    if (version === revision) report(e);
  }
}
// Without a recipe the last load failed or the store was empty, so try again.
window.addEventListener("focus", () => {
  if (ready && !busy && !recipe) refresh();
});

const count = (list) => (Array.isArray(list) ? list.length : 0);
function validationSummary(v) {
  return [
    count(v?.missingNodes) && "누락 노드 " + count(v.missingNodes),
    count(v?.missingModels) && "누락 모델 " + count(v.missingModels),
    count(v?.invalidLinks) && "잘못된 연결 " + count(v.invalidLinks),
    count(v?.errors) && "오류 " + count(v.errors),
  ]
    .filter(Boolean)
    .join(" · ");
}
async function saveImported(data) {
  if (data.format !== "api") {
    const message = "API 형식 워크플로가 아닙니다";
    setStage(message);
    $("emptyHint").textContent = message;
    toast(message);
    return;
  }
  // Saving replaces a recipe of the same name without asking.
  const name = (data.suggestedName || "").trim() || "가져온 레시피";
  let unique = name;
  for (let n = 2; recipes.some((r) => r.key === unique); n++) unique = name + " " + n;
  const video = Object.values(data.workflow).some((node) =>
    /VideoCombine|SaveVideo|SaveWEBM|SaveAnimated/i.test(node?.class_type || ""),
  );
  const saved = {
    name: unique,
    mediaKind: video ? "video" : "image",
    workflow: data.workflow,
    bindings: data.suggestedBindings || {},
  };
  if (data.suggestedLoraHook) saved.loraHook = data.suggestedLoraHook;
  wanted = unique;
  await action("save_recipe", { recipe: saved });
  await refresh();
  const problems = validationSummary(data.validation);
  toast(`‘${unique}’ 레시피를 저장했습니다` + (problems ? ` · ${problems}` : ""));
  if (problems) setStage(problems, true);
}
async function run(label, task) {
  setStage(label);
  try {
    await task();
    if (!busy && $("stage").textContent === label) setStage();
  } catch (e) {
    report(e);
  }
}
function readFile(file, method) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result);
    reader.onerror = () => reject(Error("파일을 읽지 못했습니다"));
    reader[method](file);
  });
}
$("file").onchange = () => {
  const [file] = $("file").files;
  $("file").value = "";
  if (!file) return;
  run("워크플로 읽는 중…", async () => {
    if (file.size > 16 * 1024 ** 2) throw Error("16MB 이하 파일만 가져올 수 있습니다");
    const params = { filename: file.name };
    if (/\.png$/i.test(file.name) || file.type === "image/png")
      params.base64Png = (await readFile(file, "readAsDataURL")).split(",")[1];
    else params.content = await readFile(file, "readAsText");
    await saveImported(await action("import_workflow", params));
  });
};
const saveDefaults = () =>
  run("기본값 저장 중…", async () => {
    if (isSd()) {
      const { name, description, promptStyle, promptGuide, params } = recipe.profile;
      await peerAction(PEER, "save_profile", {
        name,
        generatorId: "sd-cpp",
        description,
        promptStyle,
        promptGuide,
        params: { ...params, ...sdParams() },
      });
      return defaultsSaved();
    }
    const { prompt, batch, seed, randomSeed, loras, ...rest } = form;
    const defaults = {
      prompt,
      loras,
      batchCount: batch,
      seed: randomSeed ? -1 : seed,
      ...exposedValues(),
      upscaleMode: rest.upscaleMode,
      upscaleModel: rest.upscaleModel,
      upscaleScale: rest.upscaleScale,
      upscaleTargetScale: rest.upscaleScale,
    };
    if (caps.hasNegative) defaults.negativePrompt = rest.negative;
    if (caps.hasSize) Object.assign(defaults, { width: rest.width, height: rest.height });
    for (const key of SAMPLING)
      if (hasField(key) && rest[key] != null) defaults[key] = rest[key];
    await action("update_recipe_defaults", { name: recipe.name, defaults });
    await defaultsSaved();
  });
async function defaultsSaved() {
  toast("기본값으로 저장했습니다");
  await refresh();
  // The saved values are the new baseline, so the draft no longer pins them.
  remember();
}
const deleteRecipe = (name) =>
  run("레시피 삭제 중…", async () => {
    await action("delete_recipe", { name });
    delete studio.drafts[name];
    forgetRewrite(name);
    if (recipe?.key === name) recipe = undefined;
    touchStudio();
    toast(`‘${name}’ 레시피를 삭제했습니다`);
    await refresh();
  });

function item(label, onclick, { note, current, title } = {}) {
  const node = el("button", null, "item");
  node.append(el("span", label));
  if (note) node.append(el("small", note));
  if (title) node.title = title;
  node.classList.toggle("current", !!current);
  node.onclick = onclick;
  return node;
}
function menuItem(label, onclick, options) {
  const node = item(label, () => {
    closePopup();
    onclick();
  }, options);
  node.setAttribute("role", "menuitem");
  return node;
}
function openMenu(anchor) {
  const { name } = recipe;
  const remove = item("레시피 삭제", () => {
    const row = el("div", null, "row custom");
    const no = button("취소", () => closePopup(true));
    const yes = button("삭제", () => {
      closePopup();
      deleteRecipe(name);
    });
    yes.className = "item danger";
    yes.style.width = "auto";
    row.append(el("small", "삭제할까요?", "name"), no, yes);
    remove.replaceWith(row);
    no.focus();
  });
  const mixed = new Set(recipes.map((r) => r.engine)).size > 1;
  const family = (r) =>
    r.name.toLowerCase().includes((r.family || "").toLowerCase()) ? "" : r.family;
  $("menu").replaceChildren(
    ...recipes.map((r) =>
      menuItem(r.name, () => r !== recipe && switchTo(r), {
        current: r === recipe,
        note: mixed ? (isSd(r) ? "SD.cpp" : "ComfyUI") : family(r),
        title: r.description || r.name,
      }),
    ),
    el("hr"),
    menuItem("기본값으로 저장", saveDefaults, { title: "현재 설정을 이 레시피의 기본값으로 저장" }),
    ...(isSd() ? [] : [remove]),
  );
  openPopup($("menu"), anchor);
}
$("recipe").onclick = () => openMenu($("recipe"));

let emptyVersion = 0;
async function drawEmpty() {
  const version = ++emptyVersion;
  const present = (title, hint, ...actions) => {
    if (version !== emptyVersion || recipes.length) return;
    $("emptyTitle").textContent = title;
    $("emptyHint").textContent = hint;
    $("emptyActions").replaceChildren(...actions);
  };
  if (!$("emptyTitle").textContent) present("ComfyUI 확인 중…", "");
  const [health, options, local] = await Promise.all([
    action("doctor").catch(() => null),
    action("list_node_options").catch(() => null),
    action("list_models", { limit: 1 }).catch(() => null),
  ]);
  const ok = (name) => !!health?.doctor?.find((check) => check.name === name)?.ok;
  if (health && !ok("ComfyUI") && !ok("Server"))
    return present(
      "ComfyUI를 찾지 못했습니다",
      "플러그인 설정에서 폴더를 지정하세요",
      button("다시 확인", refresh),
    );
  // An offline scan mixes in diffusion models, which the starter graph cannot load.
  const checkpoints =
    options?.source === "live" ? options.models : local?.checkpoints;
  const pickFile = button("워크플로 열기", () => $("file").click(), "워크플로 열기 (JSON / PNG)");
  if (count(checkpoints)) {
    const start = button("스타터 만들기", async () => {
      start.disabled = true;
      await run("스타터 레시피 만드는 중…", async () => {
        const data = await action("create_starter_recipe");
        wanted = data.recipe?.name;
        await refresh();
      });
      start.disabled = false;
    });
    start.className = "primary";
    present(
      "레시피 없음",
      "",
      start,
      pickFile,
    );
  } else {
    pickFile.className = "primary";
    present("레시피 없음", "", pickFile, button("다시 확인", refresh));
  }
}

// ------------------------------------------------------------------ popups
let popup = null;
function placePopup(box, anchor, width) {
  const rect = anchor.getBoundingClientRect();
  const wide = Math.min(width ?? rect.width, innerWidth - 16);
  // The host titlebar covers the top of a docked panel.
  const inset = parseFloat(getComputedStyle(main).paddingTop);
  const top = rect.top - inset;
  // Stay clear of the footer, which keeps the generate button in reach.
  const floor = footer.hidden ? innerHeight : footer.getBoundingClientRect().top;
  const bottom = Math.max(rect.bottom, inset);
  const below = floor - bottom;
  const above = top > below && below < 260;
  Object.assign(box.style, {
    left: Math.max(8, Math.min(rect.left, innerWidth - wide - 8)) + "px",
    width: wide + "px",
    top: above ? "auto" : bottom + 4 + "px",
    bottom: above ? innerHeight - rect.top + 4 + "px" : "auto",
    maxHeight: Math.min(380, Math.max(70, (above ? top : below) - 12)) + "px",
  });
}
function openPopup(box, anchor, width) {
  const again = popup?.anchor === anchor;
  closePopup();
  closeCombo();
  if (again) return false;
  popup = { box, anchor, width };
  box.hidden = false;
  anchor.setAttribute("aria-expanded", "true");
  placePopup(box, anchor, width);
  (box.querySelector(".current") || box.querySelector(".item"))?.focus();
  return true;
}
function closePopup(refocus) {
  if (!popup) return;
  const { box, anchor } = popup;
  popup = null;
  box.hidden = true;
  anchor.setAttribute("aria-expanded", "false");
  if (box === $("loraPop")) stopSearch();
  if (refocus) anchor.focus();
}
document.addEventListener("pointerdown", ({ target }) => {
  if (!popup || detail.open) return;
  if (!popup.box.contains(target) && !popup.anchor.contains(target)) closePopup();
});
window.addEventListener("blur", () => {
  if (!detail.open) closePopup();
});
function movePopupFocus(e) {
  if (!popup || !["ArrowDown", "ArrowUp"].includes(e.key) || e.altKey) return;
  if (e.target.type === "number") return;
  const rows = [...popup.box.querySelectorAll(".item:enabled")];
  if (!rows.length) return;
  e.preventDefault();
  const at = rows.indexOf(document.activeElement);
  const next = e.key === "ArrowDown" ? at + 1 : at < 0 ? rows.length - 1 : at - 1;
  rows[(next + rows.length) % rows.length].focus();
}

// ------------------------------------------------------------------ drawing
let negativeOpen = false;
const hasField = (key) => !!caps["has" + key[0].toUpperCase() + key.slice(1)];
/** Leaves the caret alone when nothing changed. */
function put(input, value) {
  const text = value == null ? "" : String(value);
  if (input.value !== text) input.value = text;
}
function draw() {
  updateActions();
  publishStack();
  if (!recipe) return;
  $("title").textContent = recipe.name;
  put($("prompt"), form.prompt);
  put($("negative"), form.negative);
  $("promptField").hidden = !caps.hasPrompt;
  const negative = caps.hasNegative && (negativeOpen || !!form.negative);
  $("negativeField").hidden = !negative;
  $("addNegative").hidden = !caps.hasNegative || negative;
  $("promptClear").disabled = !form.prompt;
  drawPromptStyle();
  const clearLabel = form.negative ? "네거티브 프롬프트 지우기" : "네거티브 프롬프트 닫기";
  $("negativeClear").title = clearLabel;
  $("negativeClear").setAttribute("aria-label", clearLabel);

  drawSize();
  $("batch").firstElementChild.textContent = "×" + form.batch;
  $("seed").hidden = !caps.hasSeed;
  $("seed").firstElementChild.textContent = form.randomSeed ? "무작위" : form.seed;

  for (const id of ["steps", "cfg"])
    if (document.activeElement !== $(id)) put($(id), form[id]);
  for (const id of ["steps", "cfg", "sampler", "scheduler"])
    $(id + "Field").hidden = !hasField(id);
  drawCombos();
  drawModel();
  drawUpscale();
  drawStack();
  const upscale = upscaling();
  $("summary").textContent = [
    caps.hasSteps && form.steps,
    caps.hasCfg && form.cfg != null && "CFG " + form.cfg,
    (caps.hasUpscale || caps.canModelUpscale) &&
      { workflow: "업스케일", model: "업스케일" }[upscale.upscaleMode],
  ]
    .filter(Boolean)
    .join(" · ");
  $("settings").hidden =
    $("upscale").hidden &&
    !["steps", "cfg", "sampler", "scheduler"].some(hasField) &&
    !exposedSpecs().length;
}
const isTagPrompt = () => (recipe?.promptStyle ?? "tags") === "tags";
function drawPromptStyle() {
  const tagged = isTagPrompt();
  if (!tagged) hideTags();
  $("prompt").placeholder = tagged
    ? "1girl, solo, …"
    : "장면 설명";
  const total = tagged ? tokens(form.negative).length : 0;
  $("negativeCount").textContent = total ? total + " 태그" : "";
}
function updateActions() {
  drawRewrite();
  $("generate").disabled = rewriting || !recipe;
  $("generateLabel").textContent = queue.length ? `큐에 추가 (${queue.length})` : busy ? "큐에 추가" : "생성";
}
function acceptsReferences() {
  return caps.hasImage || caps.hasMask ||
    Object.keys(recipe?.bindings || {}).some((key) => /^(image|mask)\d*$/.test(key));
}
function pin(refs) {
  pinnedRefs = refs;
  studio.pinnedRefs = refs;
  touchStudio();
  references();
}
function references() {
  drawRewrite();
  const strip = $("refs");
  strip.hidden = !recipe || !acceptsReferences();
  // The host offers this panel as a drop target only while the recipe can use references.
  if (dropSupport !== !strip.hidden) {
    dropSupport = !strip.hidden;
    send({ type: "sietch:dropSupport", artifacts: dropSupport });
  }
  if (strip.hidden) return;
  if (!pinnedRefs.length)
    return strip.replaceChildren(el("small", "캔버스 카드를 끌어다 놓아 참조 추가", "hint"));
  strip.replaceChildren(el("small", "참조 (snapref)"));
  for (const ref of pinnedRefs) {
    const chip = el("span", null, "line selection");
    chip.append(el("span", ref.label), button("×", () =>
      pin(pinnedRefs.filter((r) => r !== ref)), ref.label + " 참조 제거"));
    strip.append(chip);
  }
  const clear = button("비우기", () => pin([]));
  clear.className = "quiet";
  strip.append(clear);
}
/** Cards dragged from the canvas become references. The settings being edited stay as they are. */
function dropReferences(artifacts) {
  if (!ready || !recipe || !acceptsReferences() || !Array.isArray(artifacts)) return;
  const usable = artifacts.filter((a) => a?.id && ["image", "video"].includes(a.mediaKind));
  if (!usable.length) return toast("이미지나 영상 카드만 참조할 수 있습니다");
  const added = usable.filter((a) => !pinnedRefs.some((r) => r.id === a.id));
  if (!added.length) return toast("이미 추가된 참조입니다");
  pin([...pinnedRefs,
    ...added.map(({ id, label, mediaKind }) => ({ id, label: label || mediaKind, mediaKind }))]);
  toast("참조 이미지 추가됨");
}
// The v2 host usually sends only selection. Deselecting a pin is not deletion.
function schedulePrune() {
  clearTimeout(pruneTimer);
  if (!pinnedRefs.length) return;
  if (context.board?.artifacts || context.artifacts) pruneRefs();
  else pruneTimer = setTimeout(pruneRefs, 200);
}
async function pruneRefs() {
  const refs = pinnedRefs;
  if (!refs.length) return;
  const board = context.board?.artifacts ?? context.artifacts;
  const root = context.urls?.mediaBaseUrl;
  const space = encodeURIComponent(context.spaceDir);
  const missing = await Promise.all(refs.map(async ({ id }) => {
    if (Array.isArray(board)) return !board.some((a) => a.id === id);
    if (!root) return false;
    try {
      const url = root + "/" + encodeURIComponent(id) + "?space=" + space;
      return (await fetch(url, { method: "HEAD" })).status === 404;
    } catch {
      return false;
    }
  }));
  if (refs === pinnedRefs && missing.some(Boolean)) pin(refs.filter((_, i) => !missing[i]));
}
function sourceRecipe(source) {
  const meta = source.metadata || {};
  const params = source.params || {};
  const plugin = source.pluginId || meta.pluginId;
  const fromSd = plugin === PEER || /(^|:)sd-cpp$/.test(source.model || "");
  const name = fromSd ? params.profile || meta.profile : meta.recipe || params.recipe;
  const generator = source.generatorId || meta.generatorId;
  if (fromSd && generator && generator !== "sd-cpp") return { fromSd, name };
  const target = name && recipes.find((r) =>
    r.name === name && isSd(r) === fromSd && (!plugin || plugin === r.pluginId));
  return { fromSd, name, target };
}
function notice(text, label, action) {
  const bar = $("restoreNotice");
  bar.hidden = false;
  const control = button(label, action);
  control.className = "quiet";
  bar.replaceChildren(el("small", text), control);
}
function applyPendingRestore() {
  if (!ready || !recipe) return;
  const selected = context.selection || [];
  const card = selected[0];
  const id = pendingRestoreArtifactId;
  if (id && selected.some((a) => a.id === id && a.recipe)) {
    pendingRestoreArtifactId = undefined;
    lastAutoLoadedId = card?.id;
    restoreSelection(id);
    return;
  }
  if (lastAutoLoadedId === card?.id) return;
  $("restoreNotice").hidden = true;
  const target = card?.recipe && sourceRecipe(card.recipe).target;
  if (!target) {
    lastAutoLoadedId = undefined;
    return;
  }
  lastAutoLoadedId = card.id;
  // Canvas selection may arrive before the generate response identifies the output.
  const recent = ownGeneratedIds.get(card.id);
  ownGeneratedIds.delete(card.id);
  const own = recent && Date.now() - recent.completedAt < 30000 ? recent.number : null;
  const running = activeJob?.sent && activeJob.payload;
  const matches = running && !seenCardIds.has(card.id) && (card.recipe.jobId
    ? card.recipe.jobId === hostJobId
    : target.key === activeJob.key && (card.recipe.prompt === running.prompt ||
        (card.recipe.prompt == null && card.recipe.seed === running.params.seed)));
  const number = own ?? (matches ? activeJob.number : null);
  if (number != null && (dirtySinceGenerate || number !== submission)) {
    notice("작성 중인 설정 유지", "설정 불러오기", () => restoreSelection(card.id));
    return;
  }
  const previous = { key: recipe.key, form: clone(form), rewrite: lastRewrite(), negativeOpen };
  restoreSelection(card.id);
  notice("선택 카드 설정 반영됨", "이전으로", () => {
    const target = recipes.find((r) => r.key === previous.key);
    if (!target) return toast("이전 레시피를 찾을 수 없습니다");
    if (recipe !== target) switchTo(target);
    if (previous.rewrite) (studio.rewrites ??= {})[target.key] = previous.rewrite;
    else forgetRewrite();
    negativeOpen = previous.negativeOpen;
    set(previous.form);
    drawExposed();
    hydrate();
  });
}

function restoreSelection(artifactId) {
  const card = context.selection.find((a) => a.id === artifactId);
  const source = card?.recipe;
  if (!source || !recipe) return;
  const meta = source.metadata || {};
  const params = source.params || {};
  const { fromSd, name, target } = sourceRecipe(source);
  const pick = (key) => source[key] ?? meta?.[key] ?? params?.[key];
  const skipped = new Set();
  // Preserve the current seed mode even when the card switches recipes.
  const changes = { seed: form.seed, randomSeed: form.randomSeed };
  closeCombo();
  closePopup();
  hideTags();
  if (main.contains(document.activeElement)) document.activeElement.blur();
  if (target && target !== recipe) switchTo(target);
  const assign = (key, value, supported, label) => {
    if (value == null) return;
    if (supported) changes[key] = value;
    else skipped.add(label);
  };
  assign("prompt", pick("prompt"), caps.hasPrompt, "프롬프트");
  if (!target) {
    if ("prompt" in changes) {
      forgetRewrite();
      set(changes);
    }
    toast((name ? "‘" + name + "’ 레시피가 없어 " : "레시피 정보가 없어 ") +
      ("prompt" in changes ? "프롬프트만 불러왔습니다" : "설정을 불러오지 못했습니다"));
    return;
  }
  const batch = Number(pick("batchCount") ?? 1);
  if (Number.isInteger(batch) && batch >= 1 && batch <= 8) changes.batch = batch;
  const negative = String(pick("negativePrompt") ?? pick("negative") ?? "");
  negativeOpen = caps.hasNegative && !!negative.trim();
  if (caps.hasNegative || negative) assign("negative", negative, caps.hasNegative, "네거티브");
  const mode = pick("upscaleMode") ?? (pick("upscaleEnabled") === false ? "off" : base.upscaleMode);
  for (const [key, dimension] of [["width", "genWidth"], ["height", "genHeight"]]) {
    const value = params[key] ?? meta[dimension] ?? source[key] ?? meta[key] ??
      (mode === "off" && caps.hasSize ? card[key] : null);
    if (caps.hasSize && value == null) skipped.add("생성 크기");
    assign(key, value == null ? null : Number(value), caps.hasSize && Number(value) > 0, "생성 크기");
  }
  for (const key of SAMPLING) {
    const value = pick(key);
    if (value == null || value === "") {
      if (hasField(key)) changes[key] = base[key];
      continue;
    }
    const numeric = key === "steps" || key === "cfg";
    assign(key, numeric ? Number(value) : String(value),
      hasField(key) && (!numeric || Number.isFinite(Number(value))), key);
  }
  const embedded = new Set((target.embeddedLoras || []).map(nameOf));
  const loras = (fromSd ? sdLoras : cleanLoras)(pick("loras")).filter((l) => !embedded.has(l.name));
  if (caps.hasLoraHook || loras.length) assign("loras", loras, caps.hasLoraHook, "LoRA");
  const model = pick("upscaleModel");
  const supported = mode === "off" || (mode === "workflow" && caps.hasUpscale) ||
    (mode === "model" && caps.canModelUpscale && model);
  changes.upscaleMode = supported ? mode : "off";
  if (!supported) skipped.add("업스케일");
  if (changes.upscaleMode === "model") {
    changes.upscaleModel = model;
    const scale = pick("upscaleTargetScale") ?? pick("upscaleScale");
    changes.upscaleScale = null;
    assign("upscaleScale", scale == null ? null : Number(scale), scale > 0.1 && scale <= 8, "업스케일 배율");
  }
  const ids = new Set(exposedSpecs().filter((c) => c.type !== "action").map((c) => c.id));
  changes.exposed = {};
  for (const id of ids) if (params?.[id] != null) changes.exposed[id] = params[id];
  for (let values of [params?.exposedControls, params?.overrides]) {
    if (!values) continue;
    try {
      if (typeof values === "string") values = JSON.parse(values);
      if (Array.isArray(values)) values = Object.fromEntries(values.map(({ id, value }) => [id, value]));
      for (const [id, value] of Object.entries(values)) {
        if (ids.has(id)) changes.exposed[id] = value;
        else if (!RESERVED.has(id)) skipped.add(id);
      }
    } catch {
      skipped.add("추가 설정");
    }
  }
  if ("prompt" in changes) forgetRewrite();
  set(changes);
  drawExposed();
  hydrate();
  if (skipped.size) toast("‘" + name + "’ 설정을 불러왔습니다. 제외된 항목은 " + [...skipped].join(", ") + "입니다");
}

// ------------------------------------------------------------------ size, batch, seed
function bindNumber(id, key, { min = 0, max = Infinity, integer = true } = {}, extra) {
  const input = $(id);
  input.oninput = () => {
    const value = input.valueAsNumber;
    if (!Number.isFinite(value) || value < min || value > max) return;
    if (integer && !Number.isInteger(value)) return;
    set({ [key]: value, ...extra });
  };
  input.onchange = () => (input.value = form[key] ?? "");
}
bindNumber("width", "width", { min: 1, max: 16384 });
bindNumber("height", "height", { min: 1, max: 16384 });
bindNumber("steps", "steps", { min: 1 });
bindNumber("cfg", "cfg", { integer: false });
bindNumber("seedValue", "seed", { max: Number.MAX_SAFE_INTEGER }, { randomSeed: false });
const RATIOS = ["1:1", "3:4", "4:3", "2:3", "3:2", "9:16", "16:9"];
const MEGAPIXELS = [0.5, 1, 1.5, 2, 3, 4];
/** Both edges come from the area, so swapping the ratio swaps the size exactly. */
function sizeFor(rw, rh, mp) {
  const step = isSd() ? 64 : 16;
  const edge = (a, b) =>
    Math.max(step, Math.round(Math.sqrt((mp * 1024 * 1024 * a) / b) / step) * step);
  return { width: edge(rw, rh), height: edge(rh, rw) };
}
const ratioOf = (label) => label.split(":").map(Number);
/** The pills that describe the current size. Either is undefined when none comes close. */
function sizeMatch() {
  const { width, height } = form;
  if (!(width > 0 && height > 0)) return {};
  // Coarse steps can move a size far from its nominal ratio, so exact pairs come first.
  for (const ratio of RATIOS)
    for (const mp of MEGAPIXELS)
      if (same(sizeFor(...ratioOf(ratio), mp), { width, height })) return { ratio, mp };
  const close = (value, target) => Math.abs(value / target - 1) <= 0.04;
  return {
    ratio: RATIOS.find((label) => {
      const [w, h] = ratioOf(label);
      return close(width / height, w / h);
    }),
    mp: MEGAPIXELS.find((mp) => close((width * height) / 1024 ** 2, mp)),
  };
}
function pickSize({ ratio, mp }) {
  const now = sizeMatch();
  const sized = form.width > 0 && form.height > 0;
  const area = sized ? (form.width * form.height) / 1024 ** 2 : 1;
  // A size typed by hand keeps its own proportions, or moves to the nearest area.
  const shape = ratio ?? now.ratio;
  const [w, h] = shape ? ratioOf(shape) : sized ? [form.width, form.height] : [1, 1];
  const nearest = MEGAPIXELS.reduce((a, b) => (Math.abs(b - area) < Math.abs(a - area) ? b : a));
  set(sizeFor(w, h, mp ?? now.mp ?? nearest));
}
for (const ratio of RATIOS) {
  const [w, h] = ratioOf(ratio);
  const node = button("", () => pickSize({ ratio }));
  const shape = el("i", null, "ratio");
  shape.style.setProperty("--w", Math.round((14 * w) / Math.max(w, h)) + "px");
  shape.style.setProperty("--h", Math.round((14 * h) / Math.max(w, h)) + "px");
  node.dataset.value = ratio;
  node.append(shape, ratio);
  $("ratios").append(node);
}
for (const mp of MEGAPIXELS) {
  const node = button(mp + "MP", () => pickSize({ mp }));
  node.dataset.value = mp;
  $("megapixels").append(node);
}
function drawSize() {
  $("size").hidden = !caps.hasSize;
  const { ratio, mp } = sizeMatch();
  const pixels = (form.width ?? "–") + "×" + (form.height ?? "–");
  $("size").firstElementChild.textContent = ratio && mp ? `${ratio} · ${mp}MP` : pixels;
  $("size").title = pixels;
  $("size").setAttribute("aria-label", "해상도 " + pixels);
  for (const node of $("ratios").children) pressed(node, node.dataset.value === ratio);
  for (const node of $("megapixels").children) pressed(node, node.dataset.value === String(mp));
  for (const id of ["width", "height"])
    if (document.activeElement !== $(id)) put($(id), form[id]);
}
$("size").onclick = () => {
  if (!openPopup($("sizePop"), $("size"), 296)) return;
  // A field left empty while typing starts over from the current size.
  for (const id of ["width", "height"]) put($(id), form[id]);
  ($("ratios").querySelector("[aria-pressed=true]") || $("ratios").firstElementChild).focus();
};
$("swap").onclick = () => set({ width: form.height, height: form.width });
$("batch").onclick = () => {
  $("batchPop").replaceChildren(
    ...[1, 2, 3, 4, 5, 6, 7, 8].map((n) =>
      menuItem("×" + n, () => set({ batch: n }), { current: n === form.batch }),
    ),
  );
  openPopup($("batchPop"), $("batch"));
};
$("seed").onclick = () => {
  const fixed = (label, seed) =>
    menuItem(label, () => set({ seed, randomSeed: false }), { note: String(seed) });
  const rows = [
    menuItem("무작위", () => set({ randomSeed: true }), { current: form.randomSeed }),
  ];
  if (lastSeed != null) rows.push(fixed("직전 시드", lastSeed));
  const source = context.selection?.[0]?.recipe;
  const raw = source?.seed ?? source?.metadata?.seed ?? source?.params?.seed;
  const picked = typeof raw === "string" && raw.trim() ? Number(raw) : raw;
  if (Number.isSafeInteger(picked) && picked >= 0) rows.push(fixed("선택 카드 시드 사용", picked));
  $("seedChoices").replaceChildren(...rows);
  $("seedValue").value = form.randomSeed ? "" : form.seed;
  openPopup($("seedPop"), $("seed"), 230);
};
function setLast(seed) {
  if (Number.isSafeInteger(seed) && seed >= 0) lastSeed = seed;
}

// ------------------------------------------------------------------ options of the bound nodes
// Used until the plugin answers.
const SD_SAMPLING = {
  samplers: [
    "euler",
    "euler_a",
    "er_sde",
    "dpm++2m",
    "dpm++2m_sde",
    "lcm",
    "res_multistep",
    "res_2s",
    "heun",
    "tcd",
    "ddim_trailing",
  ],
  schedulers: [
    "discrete",
    "karras",
    "sgm_uniform",
    "simple",
    "smoothstep",
    "beta",
    "flux",
    "flux2",
    "lcm",
    "bong_tangent",
    "ays",
  ],
};
const COMFY_SAMPLING = {
  samplers: [
    "euler",
    "euler_ancestral",
    "heun",
    "dpmpp_2m",
    "dpmpp_2m_sde",
    "dpmpp_sde",
    "dpmpp_3m_sde",
    "ddim",
    "uni_pc",
  ],
  schedulers: ["normal", "karras", "exponential", "sgm_uniform", "simple", "beta"],
};
const emptyOptions = (r = recipe) => ({
  source: "",
  models: [],
  upscalers: [],
  ...(isSd(r) ? SD_SAMPLING : COMFY_SAMPLING),
});
let nodeOptions = emptyOptions(),
  optionsVersion = 0;
const nameOf = (entry) => (typeof entry === "string" ? entry : entry?.name);
function describeModel(entry) {
  const name = nameOf(entry);
  const parts = name.split(/[\\/]/);
  const file = parts.pop();
  return {
    label: file.replace(/\.(safetensors|ckpt|gguf|pth?|bin|sft|onnx)$/i, ""),
    folder: parts.join(" / "),
    ...(typeof entry === "string" ? null : entry),
    name,
  };
}
/** Values are absolute paths and labels are relative to the models folder. */
function sdModel({ value, label }) {
  const path = slash(label || value);
  const { label: title, folder } = describeModel(path);
  return { name: value, label: title, folder, path };
}
const samePath = (a, b) => slash(a).toLowerCase() === slash(b).toLowerCase();
async function loadNodeOptions() {
  if (!recipe) return;
  const version = ++optionsVersion;
  if (isSd()) {
    const [models, sampling] = await Promise.all([
      // Without a kind the plugin also scans its video models.
      peerAction(PEER, "list_models", { kind: "sdCpp", limit: 500 }).catch(() => null),
      peerAction(PEER, "list_samplers", {}).catch(() => null),
    ]);
    if (version !== optionsVersion) return;
    const names = (list, fallback) => {
      const found = (Array.isArray(list) ? list : []).map((v) => v?.value ?? nameOf(v));
      return found.some(Boolean) ? found.filter(Boolean) : fallback;
    };
    nodeOptions = {
      source: "sdcpp",
      models: models
        ? (models.sdCpp?.checkpoints?.items || []).filter((m) => m?.value).map(sdModel)
        : nodeOptions.models,
      samplers: names(sampling?.samplers, nodeOptions.samplers),
      schedulers: names(sampling?.schedulers, nodeOptions.schedulers),
      upscalers: [],
    };
    draw();
    return;
  }
  const data = await action("list_node_options", { recipe: recipe.name }).catch(() => null);
  if (version !== optionsVersion || !data) return;
  // A live list is never replaced by a fallback for the same recipe.
  if (nodeOptions.source === "live" && data.source !== "live") return;
  const fallback = emptyOptions();
  nodeOptions = {
    source: data.source,
    models: (data.models || []).filter(nameOf).map(describeModel),
    samplers: count(data.samplers) ? data.samplers : fallback.samplers,
    schedulers: count(data.schedulers) ? data.schedulers : fallback.schedulers,
    upscalers: (data.upscalers || []).map(nameOf).filter(Boolean),
  };
  draw();
}
const modelKind = () => (recipe.controls?.checkpointKind === "unet" ? "unet" : "checkpoint");
function findModel(name) {
  const found =
    nodeOptions.models.find((m) => m.name === name) ||
    // Profiles may spell the same file with other slashes or relative to the models folder.
    (isSd() &&
      nodeOptions.models.find((m) => samePath(m.name, name) || samePath(m.path, name)));
  if (found) return found;
  const model = describeModel(name);
  // The rest of an absolute path says nothing useful.
  if (isSd()) model.folder = model.folder.split(" / ").pop();
  return model;
}
function drawModel() {
  $("modelRow").hidden = !caps.hasCheckpoint;
  if (!caps.hasCheckpoint) return;
  if (!form.checkpoint) {
    $("checkpoint").title = $("modelFolder").textContent = "";
    $("modelThumb").hidden = true;
    return;
  }
  const model = findModel(form.checkpoint);
  $("checkpoint").title = model.name;
  const twins = nodeOptions.models.filter((m) => m.label === model.label);
  $("modelFolder").textContent = twins.length > 1 ? model.folder : "";
  const box = $("modelThumb");
  if (box.dataset.name === model.name && box.childElementCount && model.hasPreview) return;
  box.hidden = true;
  box.dataset.name = model.name;
  box.replaceChildren();
  if (model.hasPreview === true)
    preview(model.name, modelKind()).then((url) => {
      if (!url || box.dataset.name !== model.name) return;
      showImage(box, url);
      box.hidden = false;
    });
}

// ------------------------------------------------------------------ upscaling and declared controls
function segments(box, choices, current, pick) {
  box.replaceChildren(
    ...choices.map(([value, label]) => {
      const node = button(label, () => pick(value));
      pressed(node, value === current);
      return node;
    }),
  );
}
/** The upscale parameters that can actually run with this recipe. */
function upscaling() {
  let mode = form.upscaleMode;
  const model = form.upscaleModel || nodeOptions.upscalers[0];
  if (mode === "model" && (!caps.canModelUpscale || !model))
    mode = caps.hasUpscale ? "workflow" : "off";
  if (mode === "workflow" && !caps.hasUpscale) mode = "off";
  if (mode !== "model") return { upscaleMode: mode };
  const params = { upscaleMode: mode, upscaleModel: model };
  params.upscaleScale = form.upscaleScale;
  return params;
}
function drawUpscale() {
  const current = upscaling();
  const choices = [["off", "끔"]];
  if (caps.hasUpscale) choices.push(["workflow", "워크플로우"]);
  if (current.upscaleMode === "model" || (caps.canModelUpscale && nodeOptions.upscalers.length))
    choices.push(["model", "모델"]);
  $("upscale").hidden = choices.length < 2;
  segments($("upscaleMode"), choices, current.upscaleMode, (value) =>
    set({
      upscaleMode: value,
      upscaleModel: form.upscaleModel || nodeOptions.upscalers[0] || "",
    }),
  );
  $("upscaleDetail").hidden = current.upscaleMode !== "model";
  segments(
    $("upscaleScale"),
    [
      [null, "원본 배율"],
      [2, "2×"],
      [1.5, "1.5×"],
      ...(!form.upscaleScale || [2, 1.5].includes(form.upscaleScale)
        ? [] : [[form.upscaleScale, form.upscaleScale + "×"]]),
    ],
    form.upscaleScale,
    (value) => set({ upscaleScale: value }),
  );
}
const exposedRaw = () =>
  (recipe?.exposedControls || []).filter((c) => c?.id && !RESERVED.has(c.id));
const exposedSpecs = () =>
  window.SietchPanel ? SietchPanel.controls.normalize(exposedRaw()) : [];
function exposedValues() {
  const values = {};
  for (const { id, type } of exposedSpecs()) {
    if (type === "action") continue;
    const raw = exposedRaw().find((c) => c.id === id);
    const value =
      form.exposed[id] ?? recipe.defaults?.[id] ?? raw.default ?? graphValue(recipe, id);
    if (value != null) values[id] = value;
  }
  return values;
}
let exposedTray;
function drawExposed() {
  if (!recipe || !window.SietchPanel) return;
  const specs = exposedSpecs().filter((spec) => spec.type !== "action");
  exposedTray ??= SietchPanel.controls.mount($("exposed"), {
    onChange: (id, value) => set({ exposed: { ...form.exposed, [id]: value } }),
  });
  exposedTray.update(specs, exposedValues());
}

// ------------------------------------------------------------------ comboboxes
// The value only changes when an option is picked or Enter confirms text that
// matches nothing (samplers of custom nodes may be missing from the list).
const comboPop = $("comboPop");
const options = $("options");
const comboInput = (id) => $(id === "checkpoint" ? "modelSearch" : id);
const combos = {};
let combo = null;
function setIndex(box, index) {
  const rows = box.querySelectorAll("[role=option]");
  if (!rows.length) return -1;
  index = (index + rows.length) % rows.length;
  rows.forEach((row, i) => row.setAttribute("aria-selected", String(i === index)));
  const row = rows[index];
  if (row.offsetTop < box.scrollTop) box.scrollTop = row.offsetTop - 4;
  else if (row.offsetTop + row.offsetHeight > box.scrollTop + box.clientHeight)
    box.scrollTop = row.offsetTop + row.offsetHeight - box.clientHeight + 4;
  return index;
}
function drawCombos() {
  for (const [id, { label }] of Object.entries(combos)) {
    const value = id === "upscaleModel" ? upscaling().upscaleModel : form[id];
    if (id === "checkpoint") $(id).textContent = value ? label(value) : "모델 선택";
    else if (combo?.id !== id) put($(id), value ? label(value) : "");
  }
}
function closeCombo(value) {
  if (!combo) return;
  const { id } = combo;
  combo = null;
  comboPop.hidden = true;
  comboInput(id).setAttribute("aria-expanded", "false");
  $(id).setAttribute("aria-expanded", "false");
  comboInput(id).removeAttribute("aria-activedescendant");
  options.replaceChildren();
  if (value && value !== form[id]) set({ [id]: value });
  else drawCombos();
}
function moveCombo(index) {
  combo.index = setIndex(options, index);
  if (combo.index >= 0)
    comboInput(combo.id).setAttribute("aria-activedescendant", "option" + combo.index);
  else comboInput(combo.id).removeAttribute("aria-activedescendant");
}
/** The path below its category folder, which is all ComfyUI names contain. */
const modelPath = (name) =>
  isSd()
    ? slash(findModel(name).path || name).replace(/^(.*\/)?(checkpoints|diffusion_models|unet)\//i, "")
    : name;
// Match whole tokens so short names don't accidentally match unrelated paths.
function recipeAffinity() {
  const parts = (name) => name.toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  const folders = [base.checkpoint, form.checkpoint]
    .map((name) => name && modelPath(name))
    .filter((name) => name && /[\\/]/.test(name))
    .map((name) => name.split(/[\\/]/)[0].toLowerCase());
  const hints = new Set([...folders.map((folder) => parts(folder)[0]), ...parts(recipe.name)]);
  return (path) => {
    const top = path.split(/[\\/]/)[0].toLowerCase();
    if (folders.includes(top)) return 2;
    return parts(top).some((token) => hints.has(token)) ? 1 : 0;
  };
}

function openCombo(id, query, showAll = combo?.id === id && combo.showAll) {
  closePopup();
  if (combo?.id !== id) closeCombo();
  combo = { id, names: [], index: -1, showAll };
  const { list, label, note, kind } = combos[id];
  const current = id === "checkpoint" && form[id] ? findModel(form[id]).name : form[id];
  const all = list();
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  let candidates = current && !all.includes(current) ? [current, ...all] : all;
  $("modelFilters").hidden = id !== "checkpoint";
  if (id === "checkpoint") {
    const bar = $("modelTabs");
    bar.replaceChildren();
    const affinity = recipeAffinity();
    if (all.some((name) => affinity(modelPath(name)))) {
      const ranked = candidates.map((name) => ({ name, score: affinity(modelPath(name)) }));
      ranked.sort((a, b) => b.score - a.score);
      candidates = ranked.filter(({ score }) => showAll || score).map(({ name }) => name);
      segments(bar, [[false, "추천"], [true, "전체"]], showAll,
        (value) => openCombo(id, query, value));
    }
  }
  const names = candidates.filter((name) =>
    words.every((word) => name.toLowerCase().includes(word)),
  );
  combo.names = names;
  options.replaceChildren(
    ...names.map((name, i) => {
      const row = item(label(name), () => closeCombo(name), {
        note: note?.(name),
        title: name,
        current: name === current,
      });
      const image = kind && thumbnail(findModel(name), kind());
      if (image) row.prepend(image);
      row.id = "option" + i;
      row.tabIndex = -1;
      row.setAttribute("role", "option");
      return row;
    }),
  );
  if (!names.length) options.append(el("div", "검색 결과 없음", "note"));
  comboPop.hidden = false;
  comboInput(id).setAttribute("aria-expanded", "true");
  $(id).setAttribute("aria-expanded", "true");
  placePopup(comboPop, $(id));
  if (id === "checkpoint") comboInput(id).focus({ preventScroll: true });
  moveCombo(query ? 0 : Math.max(0, names.indexOf(current)));
}
function bindCombo(id, { free, ...source }) {
  combos[id] = { label: (name) => name, ...source };
  const input = comboInput(id);
  for (const [key, value] of Object.entries({
    role: "combobox",
    "aria-autocomplete": "list",
    "aria-expanded": "false",
    "aria-controls": "options",
    autocomplete: "off",
    spellcheck: "false",
  }))
    input.setAttribute(key, value);
  if (id === "checkpoint") {
    const trigger = $(id);
    trigger.onmousedown = (e) => e.preventDefault();
    trigger.onclick = () => {
      if (combo?.id === id) {
        closeCombo();
        trigger.focus();
      } else {
        input.value = "";
        openCombo(id, "");
      }
    };
    trigger.onkeydown = (e) => {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        trigger.click();
      }
    };
  } else {
    input.onfocus = () => input.select();
    input.onmouseup = (event) => {
      if (event.button === 0) event.preventDefault();
    };
    input.onclick = () => {
      input.select();
      if (combo?.id !== id) openCombo(id, "");
    };
  }
  input.oninput = () => openCombo(id, input.value.trim());
  input.onblur = () => {
    if (combo?.id === id) closeCombo();
  };
  input.onkeydown = (e) => {
    if (e.isComposing || e.ctrlKey || e.metaKey || e.altKey) return;
    const active = combo?.id === id;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!active) openCombo(id, "");
      else moveCombo(combo.index + (e.key === "ArrowDown" ? 1 : -1));
    } else if (active && e.key === "Enter") {
      e.preventDefault();
      closeCombo(combo.names[combo.index] ?? (free ? input.value.trim() : undefined));
      if (id === "checkpoint") $(id).focus();
    } else if (active && e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closeCombo();
      if (id === "checkpoint") $(id).focus();
    }
  };
}
$("modelTabs").onmousedown = options.onmousedown = (e) => e.preventDefault();
bindCombo("sampler", { list: () => nodeOptions.samplers, free: true });
bindCombo("scheduler", { list: () => nodeOptions.schedulers, free: true });
bindCombo("upscaleModel", {
  list: () => nodeOptions.upscalers,
  label: (name) => describeModel(name).label,
});
bindCombo("checkpoint", {
  list: () => nodeOptions.models.map((m) => m.name),
  label: (name) => findModel(name).label,
  note: (name) => {
    const { folder, precision } = findModel(name);
    return [folder, precision].filter(Boolean).join(" · ");
  },
  kind: modelKind,
});

// ------------------------------------------------------------------ thumbnails
const previews = new Map();
function preview(name, kind) {
  const key = kind + ":" + name;
  if (!previews.has(key))
    previews.set(
      key,
      (kind === "lora"
        ? action("lora_preview", { name })
        : action("model_preview", { name, kind })
      )
        .then((v) => v.dataUrl)
        .catch(() => null),
    );
  return previews.get(key);
}
function showImage(box, url) {
  const image = el("img");
  image.alt = "";
  image.onload = () => box.replaceChildren(image);
  image.src = url;
}
const lazy = new IntersectionObserver((entries) => {
  for (const { target, isIntersecting } of entries) {
    if (!isIntersecting) continue;
    lazy.unobserve(target);
    preview(target.dataset.name, target.dataset.kind).then((url) => {
      if (url && target.isConnected) showImage(target, url);
    });
  }
});
/** Nothing at all when the file has no preview, so rows never carry an empty box. */
function thumbnail(entry, kind = "lora") {
  if (entry.hasPreview !== true) return null;
  const box = el("span", null, "thumb");
  box.dataset.name = entry.name;
  box.dataset.kind = kind;
  lazy.observe(box);
  return box;
}

// ------------------------------------------------------------------ LoRA
const loraMeta = new Map();
let openLora = null;
// The catalog with previews, triggers and Civitai details covers ComfyUI only.
const loraInfo = (name) => ({ ...(isSd() ? null : loraMeta.get(name)), name });
function rememberStack() {
  markEdited();
  remember();
  publishStack();
}
function drawStack() {
  const embedded = recipe.embeddedLoras || [];
  $("loraRow").hidden = !caps.hasLoraHook && !embedded.length;
  $("addLora").hidden = !caps.hasLoraHook;
  const fixed = embedded.map((name) => {
    const chip = el("span", null, "chip embedded");
    chip.title = name + " · 레시피 내장";
    chip.append(el("span", describeModel(name).label));
    return chip;
  });
  const chips = !caps.hasLoraHook
    ? []
    : form.loras.map((lora) => {
        const chip = el("div", null, "chip" + (lora.enabled ? "" : " off"));
        const toggle = button("", () => {
          lora.enabled = !lora.enabled;
          pressed(toggle, lora.enabled);
          chip.classList.toggle("off", !lora.enabled);
          rememberStack();
          drawLoraEditor();
        });
        toggle.title = lora.name + " · 클릭으로 켜기/끄기 · 휠로 강도 조절 · 우클릭으로 편집";
        pressed(toggle, lora.enabled);
        const weight = el("small", lora.strength.toFixed(2));
        toggle.append(el("span", describeModel(lora.name).label), weight);
        toggle.oncontextmenu = (e) => {
          e.preventDefault();
          openLora = openLora === lora.name ? null : lora.name;
          drawStack();
        };
        chip.classList.toggle("editing", openLora === lora.name);
        chip.addEventListener("wheel", (e) => {
          const delta = e.deltaY || (e.shiftKey && e.deltaX);
          if (!delta || e.ctrlKey || e.metaKey) return;
          e.preventDefault();
          const next = lora.strength - Math.sign(delta) * (e.shiftKey ? 0.1 : 0.05);
          const strength = Math.max(-5, Math.min(5, Number(next.toFixed(2))));
          if (strength === lora.strength) return;
          // Keep the hovered element mounted throughout a wheel gesture.
          lora.strength = strength;
          weight.textContent = strength.toFixed(2);
          rememberStack();
          if (openLora === lora.name) {
            editing = undefined;
            drawLoraEditor();
          }
        }, { passive: false });
        const remove = button("×", (e) => {
          e.stopPropagation();
          if (openLora === lora.name) openLora = null;
          set({ loras: form.loras.filter((l) => l !== lora) });
        }, lora.name + " 제거");
        remove.className = "removeLora";
        chip.append(toggle, remove);
        return chip;
      });
  $("stack").replaceChildren(...fixed, ...chips);
  drawLoraEditor();
}
let editing;
function drawLoraEditor() {
  const box = $("loraEdit");
  const lora = caps.hasLoraHook && form.loras.find((l) => l.name === openLora);
  box.hidden = !lora;
  const meta = lora && loraInfo(lora.name);
  // Rebuilding would interrupt a slider drag, so only do it when something else changed.
  const key = lora && JSON.stringify([recipe.key, lora.name, lora.enabled, meta]);
  if (editing === key && box.childElementCount) return;
  editing = key;
  box.replaceChildren();
  if (!lora) return;
  const update = (changes) =>
    set({ loras: form.loras.map((l) => (l.name === meta.name ? { ...l, ...changes } : l)) });
  const top = el("div", null, "row"),
    bottom = el("div", null, "row");
  const name = el("span", describeModel(lora.name).label, "name");
  name.title = lora.name;
  const toggle = button("", () => update({ enabled: !lora.enabled }), "LoRA 사용");
  toggle.className = "switch";
  pressed(toggle, lora.enabled);
  const remove = button(
    "×",
    () => {
      openLora = null;
      set({ loras: form.loras.filter((l) => l.name !== meta.name) });
    },
    "LoRA 제거",
  );
  remove.className = "icon";
  top.append(...[thumbnail(meta), name, infoButton(meta), toggle, remove].filter(Boolean));
  const slider = el("input"),
    number = el("input");
  slider.type = "range";
  number.type = "number";
  Object.assign(slider, { min: -2, max: 2 });
  Object.assign(number, { min: -5, max: 5 });
  const fill = () =>
    slider.style.setProperty("--fill", (Number(slider.value) + 2) * 25 + "%");
  for (const control of [slider, number]) {
    control.step = "0.05";
    control.disabled = !lora.enabled;
    control.setAttribute("aria-label", "LoRA 강도");
    control.value = lora.strength;
  }
  fill();
  slider.oninput = () => {
    number.value = slider.value;
    fill();
    update({ strength: slider.valueAsNumber });
  };
  number.oninput = () => {
    const value = number.valueAsNumber;
    if (!Number.isFinite(value) || Math.abs(value) > 5) return;
    slider.value = value;
    fill();
    update({ strength: value });
  };
  number.onchange = () =>
    (number.value = form.loras.find((l) => l.name === meta.name)?.strength ?? 1);
  bottom.append(slider, number);
  if (meta.trainedWords?.length) {
    const trigger = button(
      "+ 트리거",
      () => addTriggers(meta.trainedWords),
      meta.trainedWords.join(", "),
    );
    trigger.className = "quiet";
    bottom.append(trigger);
  }
  box.append(top, bottom);
}
function infoButton(entry) {
  if (isSd()) return null;
  const b = button("", () => openDetail(entry), entry.name + " 정보");
  b.className = "icon";
  b.innerHTML =
    '<svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="6"/><path d="M8 7.5V11M8 5v.01"/></svg>';
  return b;
}
/** Triggers and previews live in the plugin's catalog, not in the draft. */
async function hydrate() {
  if (isSd()) return;
  const missing = (recipe ? form.loras : []).filter((l) => !loraMeta.has(l.name));
  if (!missing.length) return;
  await Promise.all(
    missing.map(async ({ name }) => {
      const data = await action("list_loras", { query: name, limit: 1 }).catch(() => null);
      if (data?.items?.[0]?.name === name) loraMeta.set(name, data.items[0]);
    }),
  );
  if (recipe) drawStack();
}
let manualFolder = false;
const filters = { folder: "", baseModel: "" };
// Matches the fade width in style.css.
const FADE = 28;
/** Fades the edges that hide more filters. */
function fadeFilters(bar) {
  const rest = bar.scrollWidth - bar.clientWidth - bar.scrollLeft;
  bar.classList.toggle("before", bar.scrollLeft > 1);
  bar.classList.toggle("after", rest > 1);
}
for (const key of Object.keys(filters)) {
  const bar = $(key);
  bar.onscroll = () => fadeFilters(bar);
  new ResizeObserver(() => fadeFilters(bar)).observe(bar);
  // A plain mouse wheel has no horizontal axis.
  bar.addEventListener(
    "wheel",
    (e) => {
      if (e.deltaX || e.ctrlKey || bar.scrollWidth <= bar.clientWidth) return;
      e.preventDefault();
      bar.scrollLeft += e.deltaY;
    },
    { passive: false },
  );
}
/** A second row only helps while the selected folder mixes several base models. */
function baseChoices({ baseModels = [] }) {
  return filters.folder && baseModels.length < 2 ? [] : baseModels;
}
function renderFilters(data) {
  for (const [key, list, label] of [
    ["folder", data.folders, "전체"],
    ["baseModel", baseChoices(data), "전체"],
  ]) {
    const bar = $(key);
    const left = bar.scrollLeft;
    const focused = bar.contains(document.activeElement);
    bar.replaceChildren();
    if (!list?.length) continue;
    for (const value of ["", ...list]) {
      const b = button(value || label, () => {
        if (key === "folder") manualFolder = true;
        filters[key] = value;
        for (const other of bar.querySelectorAll("button"))
          pressed(other, other === b);
        search();
      });
      pressed(b, value === filters[key]);
      bar.append(b);
    }
    // scrollIntoView would also move the page, so only shift the bar itself.
    const current = bar.querySelector("[aria-pressed=true]");
    bar.scrollLeft = left;
    if (!current) continue;
    const start = current.offsetLeft - bar.offsetLeft - FADE;
    const end = start + current.offsetWidth + 2 * FADE;
    if (start < bar.scrollLeft) bar.scrollLeft = start;
    else if (end > bar.scrollLeft + bar.clientWidth) bar.scrollLeft = end - bar.clientWidth;
    fadeFilters(bar);
    if (focused) current.focus({ preventScroll: true });
  }
}
let searchTimer,
  searchVersion = 0;
function stopSearch() {
  clearTimeout(searchTimer);
  searchVersion++;
}
function resultRow(entry) {
  const row = el("div", null, "result");
  const add = item("", () => {
    if (!isSd()) loraMeta.set(entry.name, entry);
    if (!form.loras.some((l) => l.name === entry.name))
      set({ loras: [...form.loras, { name: entry.name, strength: 1, enabled: true }] });
    closePopup(true);
  });
  add.title = entry.name;
  add.disabled = form.loras.some((l) => l.name === entry.name);
  const name = add.firstElementChild;
  name.className = "name";
  name.textContent = describeModel(entry.name).label;
  const sameFamily = entry.baseModel && entry.folderBaseModel === entry.baseModel;
  const note = [!sameFamily && entry.folder, entry.baseModel].filter(Boolean).join(" · ");
  if (note) name.append(el("small", note));
  const image = thumbnail(entry);
  if (image) add.prepend(image);
  row.append(...[add, infoButton(entry)].filter(Boolean));
  return row;
}
/** The profile engine returns bare paths, so folders are derived here. */
async function sdLoraPage({ query, folder, limit }) {
  const data = await peerAction(PEER, "list_loras", { kind: "sdCpp", query, limit: 500 });
  const page = data.sdCpp || {};
  const all = (page.items || [])
    .filter((l) => l?.value)
    .map((l) => {
      const name = slash(l.label || l.value).replace(/^loras\//, "");
      return { name, folder: name.includes("/") ? name.split("/")[0] : "" };
    });
  const items = all.filter((l) => !folder || l.folder === folder);
  const rest = folder ? 0 : (page.total || all.length) - all.length;
  return {
    items: items.slice(0, limit),
    folders: [...new Set(all.map((l) => l.folder).filter(Boolean))].sort(),
    total: items.length + rest,
    returned: Math.min(items.length, limit),
    truncated: items.length + rest > limit,
  };
}
function search(delay = 150) {
  stopSearch();
  const version = searchVersion;
  const results = $("results");
  if (results.childElementCount) results.classList.add("loading");
  else results.append(el("div", "검색 중…", "note"));
  searchTimer = setTimeout(async () => {
    let rows;
    try {
      const params = { query: $("search").value.trim(), ...filters, limit: 100 };
      const data = await (isSd() ? sdLoraPage(params) : action("list_loras", params));
      if (version !== searchVersion) return;
      if (!manualFolder && !filters.folder && data.folders?.length) {
        const affinity = recipeAffinity();
        const best = [...data.folders].sort((a, b) => affinity(b) - affinity(a))[0];
        if (affinity(best)) {
          filters.folder = best;
          return search(0);
        }
      }
      // A filter without a visible pill could not be cleared again.
      if (filters.baseModel && !baseChoices(data).includes(filters.baseModel)) {
        filters.baseModel = "";
        return search(0);
      }
      renderFilters(data);
      rows = data.items.map(resultRow);
      if (!rows.length) rows.push(el("div", "검색 결과 없음", "note"));
      if (data.truncated)
        rows.push(el("div", `${data.total}개 중 ${data.returned}개 표시`, "note"));
    } catch (e) {
      if (version !== searchVersion) return;
      rows = [el("div", e.message, "note")];
    }
    results.classList.remove("loading");
    results.replaceChildren(...rows);
    results.scrollTop = 0;
  }, delay);
}
$("search").oninput = () => search();
$("addLora").onclick = () => {
  if (!openPopup($("loraPop"), $("loraRow"))) return;
  if (!manualFolder) filters.folder = "";
  $("results").replaceChildren();
  $("search").focus();
  search(0);
};

// ------------------------------------------------------------------ prompt rewriting
//
// `studio.rewrites` keeps the last { original, rewritten } pair of each recipe. The
// original backs the undo button. The rewritten text stops a second automatic rewrite.
let rewriting = false,
  rewriteVision = false,
  llmStatus = null,
  llmVersion = 0;
const lastRewrite = () => studio.rewrites?.[recipe?.key];
function forgetRewrite(key = recipe?.key) {
  if (studio.rewrites) delete studio.rewrites[key];
}
const visionCards = () =>
  (context?.selection || []).filter(
    (a) =>
      a.mediaKind === "image" && a.mediaUrl,
  );
function drawRewrite() {
  const available = !!recipe && caps.hasPrompt;
  const idle = !busy && !rewriting;
  $("rewritePrompt").hidden = $("autoRewrite").hidden = !available;
  $("rewritePrompt").disabled = !idle || !form.prompt?.trim();
  $("rewritePrompt").setAttribute("aria-busy", String(rewriting));
  $("rewriteUndo").hidden = !available || !lastRewrite();
  $("rewriteUndo").disabled = !idle;
  pressed($("autoRewrite"), studio.autoRewrite === true);
  // A failed probe says nothing about the model, so only a real answer disables this.
  const blind = !!llmStatus?.modelInstalled && !llmStatus.supportsVision && !llmStatus.error;
  if (blind) rewriteVision = false;
  $("rewriteVision").hidden = !available || !visionCards().length;
  $("rewriteVision").disabled = blind;
  $("rewriteVision").title = blind
    ? "현재 모델은 이미지를 지원하지 않습니다"
    : "선택한 이미지 참고 (최대 2장)";
  pressed($("rewriteVision"), rewriteVision);
}
async function loadLlmStatus() {
  const version = ++llmVersion;
  const status = await action("prompt_llm_status").catch(() => null);
  if (version !== llmVersion) return;
  llmStatus = status;
  drawRewrite();
}
/** Bare base64 JPEG, at most 1024px on the longest edge. */
async function visionImage({ mediaUrl }) {
  try {
    const response = await fetch(mediaUrl);
    if (!response.ok) throw Error("HTTP " + response.status);
    const bitmap = await createImageBitmap(await response.blob());
    const scale = Math.min(1, 1024 / Math.max(bitmap.width, bitmap.height));
    const canvas = el("canvas");
    canvas.width = Math.max(1, Math.round(bitmap.width * scale));
    canvas.height = Math.max(1, Math.round(bitmap.height * scale));
    const draw = canvas.getContext("2d");
    // JPEG has no alpha and would turn transparent areas black.
    draw.fillStyle = "#fff";
    draw.fillRect(0, 0, canvas.width, canvas.height);
    draw.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    bitmap.close();
    return canvas.toDataURL("image/jpeg", 0.85).split(",")[1];
  } catch (e) {
    console.warn("Reference image was not read:", e.message);
    throw Error("참고할 이미지를 읽지 못했습니다");
  }
}
function promptGuide() {
  const guide = isSd() ? recipe.profile.promptGuide : recipe.promptGuide;
  if (!guide || typeof guide === "string") return guide || undefined;
  return typeof guide.content === "string" ? guide.content : JSON.stringify(guide);
}
function rewriteSnapshot() {
  const params = {
    prompt: form.prompt,
    promptStyle: isTagPrompt() ? "tags" : "natural",
    promptGuide: promptGuide(),
  };
  // Profile names can match an unrelated ComfyUI recipe.
  if (!isSd()) params.recipe = recipe.name;
  const cards = rewriteVision ? visionCards().slice(0, 2).map(({ mediaUrl }) => ({ mediaUrl })) : [];
  return { params, cards };
}
async function rewrittenPrompt({ params, cards }) {
  if (cards.length) params.images = await Promise.all(cards.map(visionImage));
  const { prompt } = await action("rewrite_prompt", params);
  return prompt;
}
async function rewrite() {
  const { key } = recipe;
  const { spaceDir } = context;
  const original = form.prompt;
  rewriting = true;
  updateActions();
  try {
    const prompt = await rewrittenPrompt(rewriteSnapshot());
    if (context.spaceDir !== spaceDir || recipe?.key !== key || form.prompt !== original)
      throw Error("프롬프트나 레시피가 바뀌어 변환을 취소했습니다");
    studio.rewrites = { ...studio.rewrites, [key]: { original, rewritten: prompt } };
    set({ prompt });
  } finally {
    rewriting = false;
    // The host does not announce setting changes, so the model may be another one by now.
    loadLlmStatus();
    updateActions();
  }
}
const REWRITING = "프롬프트 변환 중…";
$("rewritePrompt").onclick = () => {
  if (!recipe || busy || rewriting || !form.prompt.trim()) return;
  hideTags();
  run(REWRITING, rewrite);
};
$("rewriteUndo").onclick = () => {
  const last = lastRewrite();
  if (!last || busy || rewriting) return;
  hideTags();
  forgetRewrite();
  set({ prompt: last.original });
  $("prompt").focus();
};
$("autoRewrite").onclick = () => {
  studio.autoRewrite = studio.autoRewrite !== true;
  touchStudio();
  drawRewrite();
};
$("rewriteVision").onclick = () => {
  rewriteVision = !rewriteVision;
  drawRewrite();
};

// ------------------------------------------------------------------ generation
function generationParams() {
  const params = {
    recipe: recipe.name,
    seed: form.randomSeed ? -1 : form.seed,
    // Runs one prompt per image, so no batch_size binding is needed.
    batchCount: form.batch,
    // Always explicit: leaving it out would bring the recipe's own stack back.
    loras: caps.hasLoraHook ? clone(form.loras.filter((l) => l.enabled)) : [],
  };
  if (caps.hasNegative) params.negativePrompt = form.negative;
  if (caps.hasSize)
    for (const key of ["width", "height"]) if (form[key]) params[key] = form[key];
  for (const key of SAMPLING)
    if (hasField(key) && form[key] != null && form[key] !== "") params[key] = form[key];
  if (caps.hasUpscale || caps.canModelUpscale) Object.assign(params, upscaling());
  let overrides = recipe.defaults?.overrides ?? {};
  if (typeof overrides === "string") overrides = JSON.parse(overrides.trim() || "{}");
  params.overrides = JSON.stringify({ ...overrides, ...exposedValues() });
  return params;
}
// A reloaded frame cannot receive the previous frame's pending response.
// Save only unsent entries, and never replay an in-flight host request.
const queueKey = () => JSON.stringify(["studio-waiting", context.spaceDir]);
window.addEventListener("pagehide", () => {
  if (!ready) return;
  try {
    sessionStorage.setItem(queueKey(), JSON.stringify({ queue, lastAutoLoadedId }));
  } catch {}
});
function recoverQueue() {
  try {
    const saved = JSON.parse(sessionStorage.getItem(queueKey()));
    if (!Array.isArray(saved?.queue)) return;
    sessionStorage.removeItem(queueKey());
    lastAutoLoadedId = saved.lastAutoLoadedId;
    for (const job of saved.queue) {
      if (job?.spaceDir !== context.spaceDir || !job.payload?.params) continue;
      job.number = ++submission;
      queue.push(job);
    }
  } catch {}
  drawQueue();
}
function jobSummary(job) {
  const { prompt, params } = job.payload;
  const name = el("span", job.name);
  const preview = el("span", prompt.trim() || "—");
  preview.title = prompt;
  name.title = job.name;
  const info = el("small", params.seed + " · ×" + params.batchCount);
  info.title = "시드 " + params.seed + " · 배치 " + params.batchCount;
  return [name, preview, info];
}
function drawQueue() {
  updateActions();
  $("queuePanel").hidden = !activeJob && !queue.length;
  $("resumeQueue").hidden = !!activeJob;
  $("resumeQueue").disabled = !!context.gpuBusy;
  $("activeRow").hidden = document.querySelector(".track").hidden = !activeJob;
  $("queueToggle").textContent = "생성 큐 · 대기 " + queue.length;
  $("queueToggle").setAttribute("aria-expanded", String(!$("waiting").hidden));
  $("clearQueue").hidden = !queue.length;
  $("activeSummary").replaceChildren(...(activeJob ? jobSummary(activeJob) : []));
  $("waiting").replaceChildren(...queue.map((job, i) => {
    const row = el("div", null, "line");
    const description = el("div", null, "job");
    description.append(...jobSummary(job));
    row.append(el("small", "#" + (i + 1)), description, button("×", () => {
      const index = queue.indexOf(job);
      if (index >= 0) queue.splice(index, 1);
      drawQueue();
    }, "대기 " + (i + 1) + " 제거"));
    return row;
  }));
}
$("resumeQueue").onclick = () => {
  if (!busy && queue.length && !context.gpuBusy) drainQueue();
};
$("queueToggle").onclick = () => {
  $("waiting").hidden = !$("waiting").hidden;
  drawQueue();
};
$("clearQueue").onclick = () => {
  queue.length = 0;
  drawQueue();
};
function generate() {
  if (!recipe || rewriting || detail.open) return;
  closeCombo();
  closePopup();
  hideTags();
  try {
    const params = isSd() ? { profile: recipe.name, ...sdParams() } : generationParams();
    if (form.randomSeed) params.seed = crypto.getRandomValues(new Uint32Array(1))[0] >>> 1;
    const auto = studio.autoRewrite && caps.hasPrompt && form.prompt.trim() &&
      form.prompt !== lastRewrite()?.rewritten;
    const paused = !busy && queue.length > 0;
    queue.push({
      key: recipe.key,
      name: recipe.name,
      spaceDir: context.spaceDir,
      number: ++submission,
      rewrite: auto ? rewriteSnapshot() : null,
      payload: {
        pluginId: recipe.pluginId,
        generatorId: isSd() ? "sd-cpp" : "workflow",
        prompt: form.prompt,
        referenceIds: acceptsReferences() ? pinnedRefs.map((r) => r.id) : [],
        params,
      },
    });
    dirtySinceGenerate = false;
    $("restoreNotice").hidden = true;
    if (busy || paused) drawQueue();
    else drainQueue();
  } catch (e) {
    report(e);
  }
}
async function drainQueue() {
  busy = true;
  try {
    while (queue.length) {
      const job = queue.shift();
      activeJob = job;
      const { payload, spaceDir } = job;
      hostJobId = null;
      cancelled = false;
      $("cancel").disabled = false;
      $("progress").style.width = "0%";
      drawQueue();
      try {
        if (job.rewrite) {
          setStage(REWRITING);
          payload.prompt = await rewrittenPrompt(job.rewrite);
          if (cancelled || context.spaceDir !== spaceDir) continue;
          drawQueue();
        }
        setStage("생성 준비 중…");
        job.sent = true;
        const result = await request("generate", payload);
        if (context.spaceDir !== spaceDir) continue;
        if (result?.artifactId && result.artifactId !== lastAutoLoadedId) {
          ownGeneratedIds.set(result.artifactId, { number: job.number, completedAt: Date.now() });
          if (ownGeneratedIds.size > 64) ownGeneratedIds.delete(ownGeneratedIds.keys().next().value);
        }
        setLast(result?.seed ?? payload.params.seed);
        setStage();
      } catch (e) {
        if (!cancelled) report(e);
      } finally {
        if (cancelled) setStage();
      }
    }
  } finally {
    busy = false;
    activeJob = hostJobId = null;
    drawQueue();
    if (recipe && !isSd()) loadNodeOptions();
  }
}
$("generate").onclick = generate;
async function cancelCurrent() {
  const job = activeJob;
  if (!job) return;
  $("cancel").disabled = cancelled = true;
  setStage("취소 중…");
  // A rewrite has no host job yet. Wait for it to settle before draining the next entry.
  if (!hostJobId) return;
  try {
    await request("cancel", { pluginId: job.payload.pluginId, jobId: hostJobId });
  } catch (e) {
    if (activeJob === job) {
      cancelled = false;
      report(e);
      $("cancel").disabled = false;
    }
  }
}
$("cancel").onclick = cancelCurrent;
if (/Mac/.test(navigator.platform)) $("shortcut").textContent = "⌘ ↵";
document.addEventListener("keydown", (e) => {
  if (detail.open) return;
  if (e.key === "Escape") {
    closePopup(true);
    hideTags();
  }
  movePopupFocus(e);
  if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && !e.isComposing) {
    e.preventDefault();
    generate();
  }
});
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
    if (e.target.closest?.("input, textarea, select, [contenteditable]")) return;
  }
  e.preventDefault();
  const { key, code, altKey, shiftKey, ctrlKey, metaKey } = e;
  send({ type: "sietch:keydown", key, code, altKey, shiftKey, ctrlKey, metaKey });
});
const stageLabels = {
  sampling: "샘플링 중…",
  executing: "생성 중…",
};

// ------------------------------------------------------------------ host messages
let themeKeys = [];
function applyTheme({ theme, cssVars }) {
  const root = document.documentElement;
  root.dataset.theme = theme || "dark";
  for (const key of themeKeys) root.style.removeProperty(key);
  themeKeys = Object.keys(cssVars || {}).filter((key) => key.startsWith("--"));
  for (const key of themeKeys) root.style.setProperty(key, cssVars[key]);
}
document.addEventListener("visibilitychange", () => {
  if (synced && !document.hidden) warm();
});
function onProgress({ percent, stage, message, jobId, pluginId }) {
  if (!activeJob?.sent || pluginId !== activeJob.payload.pluginId || !jobId) return;
  // Only the originating frame receives queued. Later progress is broadcast.
  if (!hostJobId) {
    if (stage !== "queued") return;
    hostJobId = jobId;
    if (cancelled) cancelCurrent();
  } else if (jobId !== hostJobId) return;
  if (stage === "seed") return setLast(Number(message));
  const amount = Number.isFinite(percent)
    ? Math.round(Math.max(0, Math.min(100, percent))) + "%"
    : "";
  if (amount) $("progress").style.width = amount;
  // Older servers may send a raw node ID for executing events.
  const counter = /^\[\d+\/\d+\]/.exec(message || "")?.[0];
  const label = stageLabels[stage]
    ? [counter, stageLabels[stage]].filter(Boolean).join(" ")
    : message || "생성 중…";
  if (!cancelled && stage !== "preview")
    setStage([label, amount].filter(Boolean).join(" "));
}
function onContext(data) {
  const changed = !context || context.spaceDir !== data.spaceDir;
  const reload =
    changed || !same(context.plugin, data.plugin) || !same(context.peers, data.peers);
  context = data;
  $("resumeQueue").disabled = !!data.gpuBusy;
  applyTheme(data);
  if (reload) loadLlmStatus();
  if (changed) {
    clearTimeout(saveTimer);
    saveTimer = undefined;
    pinnedRefs = [];
    ownGeneratedIds.clear();
    seenCardIds.clear();
    queue.length = 0;
    lastAutoLoadedId = undefined;
    dirtySinceGenerate = false;
    $("restoreNotice").hidden = true;
    detail.close();
    lastSeed = null;
    ready = synced = false;
    show(undefined, true);
    loadStudio(data.spaceDir).then((saved) => {
      if (context.spaceDir !== data.spaceDir) return;
      studio = saved;
      pinnedRefs = Array.isArray(studio.pinnedRefs) ? studio.pinnedRefs : [];
      recoverQueue();
      schedulePrune();
      ready = true;
      refresh();
    });
  } else if (reload && ready) refresh();
  references();
  schedulePrune();
  applyPendingRestore();
  for (const card of data.selection || []) seenCardIds.add(card.id);
  consumePendingApply();
}
window.addEventListener("message", ({ source, origin, data }) => {
  if (source !== window.parent || !data) return;
  if (hostOrigin !== "*" && origin !== hostOrigin) return;
  if (data.type === "sietch:response") {
    const task = pending.get(data.requestId);
    if (!task) return;
    pending.delete(data.requestId);
    if (data.ok) task.resolve(data.result);
    else
      task.reject(
        Object.assign(Error(data.error?.message || data.error || "요청 실패"), {
          toasted: data.toasted,
        }),
      );
  } else if (data.type === "sietch:context") onContext(data);
  else if (data.type === "sietch:dropArtifacts") dropReferences(data.artifacts);
  else if (data.type === "sietch:openDoc" && data.artifactId) {
    pendingRestoreArtifactId = data.artifactId;
    applyPendingRestore();
  } else if (data.type === "sietch:lifecycle") {
    // The host repeats this message on GPU changes. Only a reveal matters.
    const revealed = data.visible && !shown;
    shown = !!data.visible;
    if (revealed) loadLlmStatus();
    if (data.visible) consumePendingApply();
    if (revealed && ready && !busy) refresh();
  } else if (data.type === "sietch:progress") {
    // Recipes saved by the agent arrive without a job.
    if (data.event?.stage === "recipes_changed") ready && refresh();
    else if (data.event?.stage === "loras_changed" && data.event.pluginId === COMFY)
      forgetLoras();
    else if ([COMFY, PEER].includes(data.event?.pluginId)) onProgress(data.event);
  }
});

// ------------------------------------------------------------------ LoRA detail
const detail = $("detail");
let detailItem,
  detailVersion = 0;
function plainText(text) {
  if (!/<\/?(p|br|div|span|a|strong|em|b|i|ul|ol|li|h\d|img|code|pre)\b/i.test(text))
    return text.trim();
  const breaks = text.replace(/<br\s*\/?>|<\/(p|div|li|h\d|pre)>/gi, "$&\n");
  const { body } = new DOMParser().parseFromString(breaks, "text/html");
  body.querySelectorAll("script, style").forEach((node) => node.remove());
  return body.textContent.replace(/\n{3,}/g, "\n\n")
    .trim();
}
function formatSize(bytes) {
  if (!(bytes > 0)) return "";
  return bytes >= 1024 ** 3
    ? (bytes / 1024 ** 3).toFixed(2) + " GB"
    : (bytes / 1024 ** 2).toFixed(1) + " MB";
}
function wordChips(title, words) {
  const block = el("section");
  const row = el("div", null, "wrap");
  block.append(el("h2", title), row);
  for (const word of words) {
    const chip = button(word, () => {
      addTriggers([word]);
      mark();
    });
    chip.title = "프롬프트에 추가";
    const mark = () => {
      const used = new Set(tokens($("prompt").value).map(normalize));
      chip.classList.toggle(
        "used",
        tokens(word).every((token) => used.has(normalize(token))),
      );
    };
    mark();
    row.append(chip);
  }
  return block;
}
function drawDetail(data) {
  const civitai = data.civitai || {};
  const parts = data.name.split(/[\\/]/);
  const file = data.fileName || parts.at(-1);
  const title = data.title || civitai.modelName || file;
  $("detailTitle").textContent = title;
  $("detailFile").textContent = title === file ? "" : file;
  $("detailBadges").replaceChildren(
    ...[
      data.baseModel || civitai.baseModel,
      civitai.versionName,
      formatSize(data.sizeBytes),
    ]
      .filter(Boolean)
      .map((text) => el("span", text, "chip")),
  );
  const unique = (words) => [
    ...new Map(words
      .filter((word) => typeof word === "string" && tokens(word).length)
      .map((word) => [normalize(word), word])).values(),
  ];
  const trained = unique([
    ...(data.trainedWords || []),
    ...(civitai.trainedWords || []),
  ]);
  const known = new Set(trained.map(normalize));
  const tags = unique(data.topTags || []).filter(
    (tag) => !known.has(normalize(tag)),
  );
  const body = [];
  if (trained.length) body.push(wordChips("트리거", trained));
  if (tags.length) body.push(wordChips("자주 쓰인 태그", tags));
  const description = plainText(data.description || "");
  if (description) body.push(el("p", description));
  $("detailBody").replaceChildren(...body);
  const link = $("detailLink");
  link.hidden = !/^https:\/\//i.test(civitai.url || "");
  if (link.hidden) link.removeAttribute("href");
  else link.href = civitai.url;
}
async function loadDetail(fetchCivitai) {
  const version = ++detailVersion;
  const { name } = detailItem;
  const current = () => version === detailVersion && detail.open;
  const merge = (data) => {
    for (const [key, value] of Object.entries(data))
      if (value != null) detailItem[key] = value;
    drawDetail(detailItem);
  };
  $("detailFetch").hidden = true;
  $("detailState").textContent = "";
  // Local metadata is instant. The Civitai lookup may hash a large file.
  const local = await action("lora_detail", {
    name,
    fetchCivitai: false,
  }).catch(() => null);
  if (!current()) return;
  if (local) merge(local);
  if (!fetchCivitai || context.localOnly) return;
  $("detailState").textContent = "Civitai 확인 중…";
  const data = await action("lora_detail", { name, fetchCivitai: true }).catch(
    () => null,
  );
  if (!current()) return;
  if (data) merge(data);
  const failed = !data || !!data.civitaiError;
  $("detailState").textContent = failed
    ? "Civitai 연결 실패"
    : data.civitai
      ? ""
      : "Civitai에 없는 파일";
  $("detailFetch").hidden = !failed || context.localOnly;
}
function openDetail(item) {
  detailItem = { ...item };
  $("detailThumb").replaceChildren(...[thumbnail(item)].filter(Boolean));
  drawDetail(detailItem);
  if (!detail.open) detail.showModal();
  loadDetail(!context.localOnly);
}
$("detailFetch").onclick = () => loadDetail(!context.localOnly);
$("detailClose").onclick = () => detail.close();
detail.onclick = (e) => {
  if (e.target === detail) detail.close();
};
detail.onclose = () => detailVersion++;
// ------------------------------------------------------------------ prompt and tags
const normalize = (s) => s.trim().replaceAll("_", " ").toLowerCase();
const tokens = (s) =>
  s
    .split(",")
    .map((t) => t.trim())
    .filter(Boolean);
const readPrompts = () => {
  // An emptied prompt starts over, so the old draft no longer belongs to it.
  if (!$("prompt").value.trim()) forgetRewrite();
  set({ prompt: $("prompt").value, negative: $("negative").value });
};
function insert(input, start, end, text) {
  // The prompt cannot take focus behind the modal, so edit it directly there.
  const focusable = !$("detail").open;
  if (focusable) {
    input.focus();
    input.setSelectionRange(start, end);
  }
  if (!focusable || !document.execCommand?.("insertText", false, text))
    input.setRangeText(text, start, end, "end");
  hideTags();
  readPrompts();
}
function addTriggers(words) {
  const input = $("prompt");
  const existing = new Set(tokens(input.value).map(normalize));
  const missing = words.flatMap(tokens).filter((w) => {
    const k = normalize(w);
    if (existing.has(k)) return false;
    existing.add(k);
    return true;
  });
  if (!missing.length) return;
  const tail = input.value.trimEnd();
  const separator = tail ? (tail.endsWith(",") ? " " : ", ") : "";
  insert(
    input,
    tail.length,
    input.value.length,
    separator + missing.join(", ") + ", ",
  );
}
const suggest = $("suggest");
const compact = new Intl.NumberFormat("en", {
  notation: "compact",
  maximumFractionDigits: 1,
});
let tagTimer,
  tagVersion = 0,
  highlight = 0;
function hideTags() {
  clearTimeout(tagTimer);
  tagVersion++;
  suggest.hidden = true;
}
function selectTag(i) {
  highlight = setIndex(suggest, i);
}
/** Commas and line breaks both end a tag. */
const tagStart = (text, pos) =>
  Math.max(text.lastIndexOf(",", pos - 1), text.lastIndexOf("\n", pos - 1), -1) + 1;
/**
 * The edit that completes the tag at `pos` with `name`. Behind the caret it only replaces
 * words that belong to `name`. Anything else is a following tag and stays.
 */
function completion(text, pos, name) {
  const start = pos ? tagStart(text, pos) : 0;
  const typed = text.slice(start, pos);
  const from = start + typed.length - typed.trimStart().length;
  const stop = pos + text.slice(pos).search(/[,\n]|$/);
  const squash = (s) => s.toLowerCase().replace(/[\s_\\]/g, "");
  const target = squash(name);
  let to = pos;
  for (const word of text.slice(pos, stop).matchAll(/\S+/g)) {
    const end = pos + word.index + word[0].length;
    if (!target.includes(squash(text.slice(from, end)))) break;
    to = end;
  }
  const blanks = (at) => at + text.slice(at).search(/[^ \t]|$/);
  to = blanks(to);
  if (text[to] === ",") to = blanks(to + 1);
  return { from, to, insert: name + (text[to] === "\n" ? "," : ", ") };
}
function autocomplete(input) {
  hideTags();
  if (!isTagPrompt()) return;
  const v = tagVersion,
    text = input.value,
    pos = input.selectionStart;
  const query = text.slice(pos ? tagStart(text, pos) : 0, pos).trim();
  if (!query || input.selectionEnd !== pos) return;
  tagTimer = setTimeout(async () => {
    try {
      const data = await action("search_tags", { query });
      if (
        v !== tagVersion ||
        !data.items.length ||
        document.activeElement !== input ||
        input.selectionStart !== pos
      )
        return;
      const used = new Set(tokens(text).map(normalize));
      placePopup(suggest, input);
      suggest.replaceChildren(
        ...data.items.map((t) => {
          const b = item(
            t.name,
            () => {
              // Something else may have rewritten the prompt while the list was open.
              if (input.value !== text) return hideTags();
              const edit = completion(text, pos, t.name);
              insert(input, edit.from, edit.to, edit.insert);
            },
            { note: compact.format(t.postCount), title: t.description || t.name },
          );
          b.setAttribute("role", "option");
          b.tabIndex = -1;
          b.classList.toggle("used", used.has(normalize(t.name)));
          b.onmousedown = (e) => e.preventDefault();
          return b;
        }),
      );
      suggest.hidden = false;
      selectTag(0);
    } catch (e) {
      if (v === tagVersion && !busy) setStage(e.message, true);
    }
  }, 120);
}
for (const id of ["prompt", "negative"]) {
  const input = $(id);
  $(id + "Clear").onclick = () => {
    if (id === "negative" && !form.negative) {
      negativeOpen = false;
      draw();
      $("addNegative").focus();
    } else insert(input, 0, input.value.length, "");
  };
  input.oninput = (e) => {
    readPrompts();
    if (!e.isComposing) autocomplete(input);
    else hideTags();
  };
  input.onblur = input.onclick = hideTags;
  input.oncompositionend = () => autocomplete(input);
  input.onkeydown = (e) => {
    if (suggest.hidden || e.ctrlKey || e.metaKey || e.isComposing) return;
    if (!["ArrowUp", "ArrowDown", "Enter", "Tab", "Escape"].includes(e.key)) {
      hideTags();
      return;
    }
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") hideTags();
    else if (e.key.startsWith("Arrow"))
      selectTag(highlight + (e.key === "ArrowDown" ? 1 : -1));
    else suggest.children[highlight].click();
  };
}
// Emptying the field while editing must not make it vanish.
$("negative").onfocus = () => (negativeOpen = true);
$("addNegative").onclick = () => {
  negativeOpen = true;
  draw();
  $("negative").focus();
};
function followAnchor() {
  hideTags();
  const anchor = combo ? $(combo.id) : popup?.anchor;
  if (!anchor) return;
  const rect = anchor.getBoundingClientRect();
  const view = main.getBoundingClientRect();
  if (rect.bottom < view.top || rect.top > view.bottom) {
    closeCombo();
    closePopup();
  } else if (combo) placePopup(comboPop, anchor);
  else placePopup(popup.box, anchor, popup.width);
}
main.addEventListener("scroll", followAnchor);
window.addEventListener("resize", followAnchor);

// ------------------------------------------------------------------ LoRA Manager sync
//
// Both panels share an origin. localStorage keeps the last message for a panel that opens
// later, and the channel wakes one that is already open.
const syncChannel =
  typeof BroadcastChannel !== "undefined" ? new BroadcastChannel("sietch:comfyui-headless") : null;
const stackKey = (spaceDir) => "sietch.comfyui.studioStack:" + spaceDir;
const applyKey = (spaceDir) => "sietch.comfyui.pendingApply:" + spaceDir;
let publishedStack;
function publishStack() {
  // Before the first recipe loads, an empty stack would wipe the last snapshot.
  if (!ready || !context?.spaceDir) return;
  const loras = recipe && caps.hasLoraHook ? form.loras.filter((l) => l.enabled) : [];
  const stack = {
    spaceDir: context.spaceDir,
    recipeName: recipe?.name ?? "",
    engine: recipe?.engine ?? "",
    baseModel: loras.map((l) => loraInfo(l.name).baseModel).find(Boolean) ?? "",
    loras: loras.map(({ name, strength }) => ({ name, strength })),
    prompt: (recipe && form.prompt) || "",
    negative: (recipe && form.negative) || "",
  };
  if (same(stack, publishedStack)) return;
  publishedStack = stack;
  const payload = { updatedAt: Date.now(), ...stack };
  try {
    localStorage.setItem(stackKey(stack.spaceDir), JSON.stringify(payload));
  } catch {}
  syncChannel?.postMessage({ type: "studio_stack", ...payload });
}

const appliedIds = new Set();
let applying = Promise.resolve();
function storedApply() {
  try {
    return JSON.parse(localStorage.getItem(applyKey(context.spaceDir)));
  } catch {
    return null;
  }
}
/** The manager joins paths with "/", but ComfyUI only accepts its own spelling on Windows. */
async function nativeLora({ name, strength }) {
  const known = [...form.loras.map((l) => l.name), ...loraMeta.keys()].find((n) => samePath(n, name));
  if (known) return { name: known, strength };
  const query = slash(name).split("/").pop();
  const data = await action("list_loras", { query, limit: 200 }).catch(() => null);
  const entry = data?.items?.find((l) => samePath(l.name, name));
  if (entry) loraMeta.set(entry.name, entry);
  return { name: entry?.name ?? name, strength };
}
function consumePendingApply(message) {
  applying = applying
    .then(async () => {
      if (message) await applyLoras(message);
      if (context?.spaceDir) await applyLoras(storedApply());
    })
    .catch((e) => console.warn("LoRA apply failed:", e.message));
}
async function applyLoras(payload) {
  // Left in storage until a recipe is ready to take it.
  if (!payload?.id || !ready || !recipe || payload.spaceDir !== context.spaceDir) return;
  const finish = () => {
    appliedIds.add(payload.id);
    if (storedApply()?.id === payload.id) localStorage.removeItem(applyKey(payload.spaceDir));
  };
  if (appliedIds.has(payload.id)) return finish();
  const replace = payload.mode === "replace";
  const incoming = cleanLoras(payload.loras);
  const blocked = () => (incoming.length || replace) && (isSd() || !caps.hasLoraHook);
  const resolved = blocked() ? [] : await Promise.all(incoming.map(nativeLora));
  // The Space or recipe may have changed while the names were looked up.
  if (!ready || !recipe || payload.spaceDir !== context.spaceDir) return;
  finish();
  if (blocked())
    return toast(
      isSd()
        ? "SD.cpp 레시피에는 로라 매니저의 LoRA를 적용할 수 없습니다"
        : `‘${recipe.name}’ 레시피는 LoRA를 지원하지 않습니다`,
    );
  const changes = {};
  if (incoming.length || replace) {
    const loras = replace ? [] : clone(form.loras);
    for (const lora of cleanLoras(resolved)) {
      const existing = loras.find((l) => samePath(l.name, lora.name));
      if (existing) Object.assign(existing, { strength: lora.strength, enabled: true });
      else loras.push(lora);
    }
    changes.loras = loras;
  }
  let added = 0;
  if (caps.hasPrompt && Array.isArray(payload.triggerWords)) {
    const used = new Set(tokens(form.prompt).map(normalize));
    const missing = payload.triggerWords
      .filter((word) => typeof word === "string")
      .flatMap(tokens)
      .filter((word) => !used.has(normalize(word)) && used.add(normalize(word)));
    added = missing.length;
    if (added)
      changes.prompt = [form.prompt.replace(/[,\s]+$/, ""), ...missing].filter(Boolean).join(", ");
  }
  if (Object.keys(changes).length) set(changes);
  hydrate();
  const count = incoming.length;
  toast(
    !count && !replace
      ? added
        ? `트리거워드 ${added}개를 프롬프트에 넣었습니다`
        : "트리거워드가 이미 프롬프트에 있습니다"
      : payload.label
        ? replace
          ? `‘${payload.label}’ 레시피 LoRA ${count}개를 스튜디오에 적용했습니다`
          : `‘${payload.label}’ LoRA ${count}개를 스튜디오에 추가했습니다`
        : `LoRA ${count}개를 스튜디오에 ${replace ? "적용" : "추가"}했습니다`,
  );
}
if (syncChannel)
  syncChannel.onmessage = ({ data }) => {
    if (data?.type === "apply_loras") consumePendingApply(data);
  };
window.addEventListener("storage", (e) => {
  if (context?.spaceDir && e.newValue && e.key === applyKey(context.spaceDir)) consumePendingApply();
});
/** LoRA files were added, moved, edited or deleted. */
function forgetLoras() {
  for (const key of previews.keys()) if (key.startsWith("lora:")) previews.delete(key);
  loraMeta.clear();
  if (!ready) return;
  if (popup?.box === $("loraPop")) search(0);
  hydrate();
}
send({ type: "sietch:ready" });
