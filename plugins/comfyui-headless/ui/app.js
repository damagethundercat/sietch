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
  activeJobPluginId,
  lastSeed = null;
let recipes = [],
  recipe,
  pendingRestoreArtifactId,
  // Recipe key to select once the next list arrives.
  wanted,
  synced = false,
  revision = 0;
const excluded = new Set();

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
function set(changes) {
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
  if (!isSd()) return action("warm_server").catch(() => {});
  if (!shown || document.hidden || busy || context.gpuBusy || !peerPlugin()) return;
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
    if (!busy) setStage(failure?.message, !!failure);
    const target = find(wanted);
    if (target) {
      wanted = undefined;
      synced = true;
      switchTo(target);
      applyPendingRestore();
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
    const message =
      data.message ||
      "UI 포맷 워크플로입니다. ComfyUI에서 한 번 실행한 뒤 방금 실행을 가져오세요.";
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
const importLastRun = () =>
  run("방금 실행 가져오는 중…", async () => {
    const data = await action("import_last_run").catch((e) => {
      // Keep the sentence and drop the transport details behind it.
      throw Error(e.message.split(": ")[0]);
    });
    await saveImported(data);
  });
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
const openComfy = () =>
  run("ComfyUI 확인 중…", async () => {
    const { url, running } = await action("comfyui_url", { ensureRunning: true });
    if (!running) return toast("ComfyUI를 시작하고 있습니다. 잠시 후 다시 열어 주세요.");
    if (!/^https?:\/\//i.test(url)) throw Error("ComfyUI 주소를 확인하세요");
    const link = el("a");
    Object.assign(link, { href: url, target: "_blank", rel: "noopener noreferrer" });
    link.click();
  });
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
  toast("현재 설정을 기본값으로 저장했습니다");
  await refresh();
  // The saved values are the new baseline, so the draft no longer pins them.
  remember();
}
const deleteRecipe = (name) =>
  run("레시피 삭제 중…", async () => {
    await action("delete_recipe", { name });
    delete studio.drafts[name];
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
  const rows = [
    menuItem("방금 ComfyUI 실행 가져오기", importLastRun),
    menuItem("워크플로 파일 가져오기", () => $("file").click(), { note: "JSON / PNG" }),
  ];
  if (recipe) {
    const name = recipe.name;
    const remove = item("레시피 삭제", () => {
      const row = el("div", null, "row custom");
      const no = button("취소", () => closePopup(true));
      const yes = button("삭제", () => {
        closePopup();
        deleteRecipe(name);
      });
      yes.className = "item danger";
      yes.style.width = "auto";
      row.append(el("small", "이 레시피를 삭제할까요?", "name"), no, yes);
      remove.replaceWith(row);
      no.focus();
    });
    const mixed = new Set(recipes.map((r) => r.engine)).size > 1;
    const family = (r) =>
      r.name.toLowerCase().includes((r.family || "").toLowerCase()) ? "" : r.family;
    rows.unshift(
      ...recipes.map((r) =>
        menuItem(r.name, () => r !== recipe && switchTo(r), {
          current: r === recipe,
          note: mixed ? (isSd(r) ? "SD.cpp" : "ComfyUI") : family(r),
          title: r.description || r.name,
        }),
      ),
      el("hr"),
    );
    rows.push(
      menuItem("현재 설정을 기본값으로 저장", saveDefaults),
      menuItem("ComfyUI 웹 열기 ↗", openComfy),
      ...(isSd() ? [] : [remove]),
    );
  } else rows.push(menuItem("ComfyUI 웹 열기 ↗", openComfy));
  $("menu").replaceChildren(...rows);
  openPopup($("menu"), anchor, recipe ? undefined : 250);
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
      "ComfyUI 경로를 찾지 못했습니다",
      "플러그인 설정에서 ComfyUI 폴더를 지정하세요",
      button("다시 확인", refresh),
    );
  // An offline scan mixes in diffusion models, which the starter graph cannot load.
  const checkpoints =
    options?.source === "live" ? options.models : local?.checkpoints;
  const from = (label) => {
    const node = button(label, () => openMenu(node));
    return node;
  };
  if (count(checkpoints)) {
    const start = button("스타터 레시피 만들기", async () => {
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
      "첫 레시피를 만들어 보세요",
      "설치된 체크포인트로 바로 시작할 수 있습니다",
      start,
      from("ComfyUI에서 가져오기"),
    );
  } else {
    const open = from("워크플로 가져오기");
    open.className = "primary";
    present(
      "워크플로를 가져오세요",
      "방금 실행한 작업이나 PNG · JSON 파일을 쓸 수 있습니다",
      open,
      button("ComfyUI 웹 열기", openComfy),
    );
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
  if (!recipe) return;
  $("title").textContent = recipe.name;
  put($("prompt"), form.prompt);
  put($("negative"), form.negative);
  document.querySelector(".field").hidden = !caps.hasPrompt;
  const negative = caps.hasNegative && (negativeOpen || !!form.negative);
  $("negativeField").hidden = !negative;
  $("addNegative").hidden = !caps.hasNegative || negative;
  $("promptClear").disabled = !form.prompt;
  drawPromptStyle();
  const clearLabel = form.negative ? "네거티브 프롬프트 지우기" : "네거티브 프롬프트 닫기";
  $("negativeClear").title = clearLabel;
  $("negativeClear").setAttribute("aria-label", clearLabel);

  $("size").hidden = !caps.hasSize;
  $("size").firstElementChild.textContent = (form.width ?? "–") + "×" + (form.height ?? "–");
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
      { workflow: "워크플로우 업스케일", model: "모델 업스케일", off: "업스케일 끔" }[upscale.upscaleMode],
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
    ? "태그 입력 (예: 1girl, solo, …)"
    : "장면이나 이미지를 자연어로 설명하세요";
  for (const [id, text] of [["prompt", form.prompt], ["negative", form.negative]]) {
    const total = tagged ? tokens(text).length : 0;
    $(id + "Count").textContent = total ? total + " 태그" : "";
  }
}
function updateActions() {
  $("generate").disabled = busy || !recipe;
  $("generate").hidden = busy;
  $("cancel").hidden = !busy;
  document.querySelector(".track").hidden = !busy;
}
function acceptsReferences() {
  return caps.hasImage || caps.hasMask ||
    Object.keys(recipe?.bindings || {}).some((key) => /^(image|mask)\d*$/.test(key));
}
function references() {
  const selection = context.selection || [];
  $("refs").hidden = !selection.length;
  $("refs").replaceChildren(
    ...selection.map((a, i) => {
      if (!acceptsReferences()) {
        const label = el("span", "@" + (i + 1) + " " + (a.label || a.mediaKind), "selection");
        label.title = "선택한 카드 · 이 레시피에는 이미지 참조가 없습니다";
        return label;
      }
      const included = !excluded.has(a.id);
      const chip = button(
        "@" + (i + 1) + " " + (a.label || a.mediaKind),
        () => {
          if (included) excluded.add(a.id);
          else excluded.delete(a.id);
          references();
        },
        `참조 ${included ? "제외" : "포함"} · ${a.width}×${a.height}`,
      );
      pressed(chip, included);
      return chip;
    }),
  );
  if (!selection[0]?.recipe) return;
  const restore = button("설정 불러오기", () => restoreSelection(), "첫 번째 카드의 생성 설정 불러오기");
  restore.id = "restore";
  restore.className = "quiet";
  $("refs").append(restore);
}
function applyPendingRestore() {
  const id = pendingRestoreArtifactId;
  if (!id || !ready || !recipe || !context.selection?.some((a) => a.id === id && a.recipe)) return;
  pendingRestoreArtifactId = undefined;
  restoreSelection(id);
}

function restoreSelection(artifactId) {
  const selection = context?.selection || [];
  const card = selection.find((a) => a.id === artifactId) || selection[0];
  const source = card?.recipe;
  if (!source || !recipe) return;
  const meta = source.metadata || {};
  const params = source.params || {};
  const fromSd =
    source.pluginId === PEER || meta.pluginId === PEER || /(^|:)sd-cpp$/.test(source.model || "");
  const name = fromSd ? params.profile || meta.profile : meta.recipe || params.recipe;
  const target =
    name && recipes.find((r) => r.key === (fromSd ? "sdcpp:" + name : name));
  const pick = (key) => source[key] ?? meta?.[key] ?? params?.[key];
  const skipped = new Set();
  const changes = {};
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
  const seed = pick("seed");
  if (seed != null && seed !== -1) {
    assign("seed", Number(seed), caps.hasSeed && Number.isSafeInteger(Number(seed)) && seed >= 0, "시드");
    if ("seed" in changes) changes.randomSeed = false;
  }
  if (!target) {
    if (Object.keys(changes).length) set(changes);
    const loaded = ["prompt" in changes && "프롬프트", "seed" in changes && "시드"].filter(Boolean);
    toast((name ? "‘" + name + "’ 레시피가 없어 " : "레시피 정보가 없어 ") +
      (loaded.length ? loaded.join("와 ") + "만 불러왔습니다" : "설정을 불러오지 못했습니다"));
    return;
  }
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
    if (value == null || value === "") continue;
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
const SIZES = [
  [1024, 1024],
  [832, 1216],
  [1216, 832],
  [896, 1152],
  [1152, 896],
];
$("size").onclick = () => {
  const sizes = [...(recipe.sizes?.length ? recipe.sizes : SIZES)];
  if (base.width && base.height && !sizes.some(([w, h]) => w === base.width && h === base.height))
    sizes.unshift([base.width, base.height]);
  $("sizes").replaceChildren(
    ...sizes.map(([w, h]) => {
      const row = menuItem(w + "×" + h, () => set({ width: w, height: h }), {
        current: w === form.width && h === form.height,
      });
      const shape = el("i", null, "ratio");
      shape.style.setProperty("--w", Math.round((12 * w) / Math.max(w, h)) + "px");
      shape.style.setProperty("--h", Math.round((12 * h) / Math.max(w, h)) + "px");
      row.prepend(shape);
      return row;
    }),
  );
  put($("width"), form.width);
  put($("height"), form.height);
  openPopup($("sizePop"), $("size"), 210);
};
$("swap").onclick = () => {
  set({ width: form.height, height: form.width });
  put($("width"), form.width);
  put($("height"), form.height);
};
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
  const picked = context.selection?.[0]?.recipe?.seed;
  if (Number.isSafeInteger(picked) && picked >= 0) rows.push(fixed("선택 카드 시드", picked));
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
const options = $("options");
const combos = {};
let combo = null;
function setIndex(box, index) {
  const rows = box.querySelectorAll("[role=option]");
  if (!rows.length) return -1;
  index = (index + rows.length) % rows.length;
  rows.forEach((row, i) => row.setAttribute("aria-selected", String(i === index)));
  const row = rows[index];
  const header = box.querySelector(".modelFilters")?.offsetHeight || 0;
  if (row.offsetTop < box.scrollTop + header) box.scrollTop = row.offsetTop - header - 4;
  else if (row.offsetTop + row.offsetHeight > box.scrollTop + box.clientHeight)
    box.scrollTop = row.offsetTop + row.offsetHeight - box.clientHeight + 4;
  return index;
}
function drawCombos() {
  for (const [id, { label }] of Object.entries(combos)) {
    const value = id === "upscaleModel" ? upscaling().upscaleModel : form[id];
    if (combo?.id !== id) put($(id), value ? label(value) : "");
  }
}
function closeCombo(value) {
  if (!combo) return;
  const { id } = combo;
  combo = null;
  options.hidden = true;
  $(id).setAttribute("aria-expanded", "false");
  $(id).removeAttribute("aria-activedescendant");
  options.replaceChildren();
  if (value && value !== form[id]) set({ [id]: value });
  else drawCombos();
}
function moveCombo(index) {
  combo.index = setIndex(options, index);
  if (combo.index >= 0)
    $(combo.id).setAttribute("aria-activedescendant", "option" + combo.index);
  else $(combo.id).removeAttribute("aria-activedescendant");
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
  let bar;
  if (id === "checkpoint") {
    const affinity = recipeAffinity();
    if (all.some((name) => affinity(modelPath(name)))) {
      const ranked = candidates.map((name) => ({ name, score: affinity(modelPath(name)) }));
      ranked.sort((a, b) => b.score - a.score);
      candidates = ranked.filter(({ score }) => showAll || score).map(({ name }) => name);
      bar = el("div", null, "filters modelFilters");
      segments(bar, [[false, "현재 레시피 폴더"], [true, "전체"]], showAll,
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
  if (bar) options.prepend(bar);
  options.hidden = false;
  $(id).setAttribute("aria-expanded", "true");
  placePopup(options, $(id));
  moveCombo(query ? 0 : Math.max(0, names.indexOf(current)));
}
function bindCombo(id, { free, ...source }) {
  combos[id] = { label: (name) => name, ...source };
  const input = $(id);
  for (const [key, value] of Object.entries({
    role: "combobox",
    "aria-autocomplete": "list",
    "aria-expanded": "false",
    "aria-controls": "options",
    autocomplete: "off",
    spellcheck: "false",
  }))
    input.setAttribute(key, value);
  input.onfocus = () => input.select();
  input.onmouseup = (event) => {
    if (event.button === 0) event.preventDefault();
  };
  input.onclick = () => {
    input.select();
    if (combo?.id !== id) openCombo(id, "");
  };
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
    } else if (active && e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closeCombo();
    }
  };
}
options.onmousedown = (e) => e.preventDefault();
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
        const chip = button("", () => {
          openLora = openLora === lora.name ? null : lora.name;
          drawStack();
        });
        chip.className = "chip" + (lora.enabled ? "" : " off");
        chip.title = lora.name;
        chip.setAttribute("aria-expanded", String(openLora === lora.name));
        chip.append(el("span", describeModel(lora.name).label));
        if (lora.strength !== 1) chip.append(el("small", String(lora.strength)));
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
function renderFilters(data) {
  for (const [key, list, label] of [
    ["folder", data.folders, "전체"],
    ["baseModel", data.baseModels, "모든 기반 모델"],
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
  const note = [entry.folder, entry.baseModel].filter(Boolean).join(" · ");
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

// ------------------------------------------------------------------ generation
function generationParams() {
  const params = {
    recipe: recipe.name,
    seed: form.randomSeed ? -1 : form.seed,
    // Runs one prompt per image, so no batch_size binding is needed.
    batchCount: form.batch,
    // Always explicit: leaving it out would bring the recipe's own stack back.
    loras: caps.hasLoraHook ? clone(form.loras) : [],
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
async function generate() {
  if (!recipe || busy || detail.open) return;
  closeCombo();
  closePopup();
  hideTags();
  const { engine, pluginId } = recipe;
  try {
    const params = isSd() ? { profile: recipe.name, ...sdParams() } : generationParams();
    activeJobPluginId = pluginId;
    busy = true;
    cancelled = false;
    updateActions();
    $("cancel").disabled = true;
    $("progress").style.width = "0%";
    setStage("생성 준비 중…");
    const result = await request("generate", {
      pluginId,
      generatorId: engine === "sdcpp" ? "sd-cpp" : "workflow",
      prompt: form.prompt,
      referenceIds: (acceptsReferences() ? context.selection || [] : [])
        .filter((a) => !excluded.has(a.id))
        .map((a) => a.id),
      params,
    });
    setLast(result?.seed ?? params.seed);
    setStage();
  } catch (e) {
    if (cancelled) setStage();
    else report(e);
  } finally {
    busy = false;
    activeJob = activeJobPluginId = null;
    updateActions();
    // The run may have started ComfyUI, even if it failed.
    if (!isSd()) loadNodeOptions();
  }
}
$("generate").onclick = generate;
$("cancel").onclick = async () => {
  const jobId = activeJob;
  if (!jobId) return;
  $("cancel").disabled = cancelled = true;
  setStage("취소 중…");
  try {
    await request("cancel", { pluginId: activeJobPluginId, jobId });
  } catch (e) {
    if (activeJob === jobId) {
      cancelled = false;
      report(e);
      $("cancel").disabled = false;
    }
  }
};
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
  if (!e.altKey || e.ctrlKey || e.metaKey || e.isComposing || e.repeat) return;
  if (!e.key.startsWith("Arrow") && !/^(KeyZ|Digit[1-9]|Backquote)$/.test(e.code)) return;
  if (e.target.closest?.("input, textarea, select, [contenteditable]")) return;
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
function onProgress({ percent, stage, message, jobId }) {
  if (!busy || !jobId || (activeJob && jobId !== activeJob)) return;
  // Only the originating frame receives queued. Later progress is broadcast.
  if (!activeJob && stage !== "queued") return;
  if (!activeJob) {
    activeJob = jobId;
    $("cancel").disabled = false;
  }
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
  applyTheme(data);
  if (changed) {
    clearTimeout(saveTimer);
    saveTimer = undefined;
    excluded.clear();
    detail.close();
    lastSeed = null;
    ready = synced = false;
    show(undefined, true);
    loadStudio(data.spaceDir).then((saved) => {
      if (context.spaceDir !== data.spaceDir) return;
      studio = saved;
      ready = true;
      refresh();
    });
  } else if (reload && ready) refresh();
  references();
  applyPendingRestore();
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
  else if (data.type === "sietch:openDoc" && data.artifactId) {
    pendingRestoreArtifactId = data.artifactId;
    applyPendingRestore();
  } else if (data.type === "sietch:lifecycle") {
    // The host repeats this message on GPU changes. Only a reveal matters.
    const revealed = data.visible && !shown;
    shown = !!data.visible;
    if (revealed && ready && !busy) refresh();
  } else if (data.type === "sietch:progress") {
    // Recipes saved by the agent arrive without a job.
    if (data.event?.stage === "recipes_changed") ready && refresh();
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
    ? "Civitai에 연결하지 못했어요"
    : data.civitai
      ? ""
      : "Civitai에 등록되지 않은 파일이에요";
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
const readPrompts = () =>
  set({ prompt: $("prompt").value, negative: $("negative").value });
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
function autocomplete(input) {
  hideTags();
  if (!isTagPrompt()) return;
  const v = tagVersion,
    text = input.value,
    pos = input.selectionStart;
  const start = text.slice(0, pos).lastIndexOf(",") + 1;
  const end = text.indexOf(",", pos);
  const raw = text.slice(start, pos);
  const query = raw.trim();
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
              const a = start + raw.length - raw.trimStart().length;
              const to =
                end < 0
                  ? text.length
                  : end + 1 + text.slice(end + 1).search(/\S|$/);
              insert(input, a, to, t.name + ", ");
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
  } else if (combo) placePopup(options, anchor);
  else placePopup(popup.box, anchor, popup.width);
}
main.addEventListener("scroll", followAnchor);
window.addEventListener("resize", followAnchor);
send({ type: "sietch:ready" });
