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
const main = document.querySelector("main");
function setStage(text = "", error = false) {
  $("stage").textContent = $("stage").title = text;
  $("stage").classList.toggle("error", error);
}
function report(error) {
  setStage(error.message, true);
  if (!error.toasted)
    send({ type: "sietch:toast", kind: "error", message: error.message });
}
let activeJob,
  batch = 1,
  lastSeed,
  cancelled = false,
  shown = true;
const sampling = ["checkpoint", "steps", "cfg", "sampler", "scheduler"];
let context,
  recipe,
  stack = [],
  busy = false,
  ready = false,
  revision = 0,
  searchVersion = 0,
  timer;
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
function remember() {
  if (!recipe) return;
  studio.drafts[recipe.name] = [$("prompt").value, $("negative").value];
  touchStudio();
}
const flushStudio = () => saveTimer !== undefined && saveStudio();
window.addEventListener("pagehide", flushStudio);
window.addEventListener("blur", flushStudio);
$("prompt").oninput = $("negative").oninput = remember;
function menu(open) {
  $("menu").hidden = !open;
  $("recipe").setAttribute("aria-expanded", String(open));
}
$("recipe").onclick = () => menu($("menu").hidden);
function choose(next, reset) {
  menu(false);
  closeCombo();
  const changed =
    reset ||
    recipe?.name !== next?.name ||
    JSON.stringify([recipe?.defaultLoras, recipe?.controls]) !==
      JSON.stringify([next?.defaultLoras, next?.controls]);
  recipe = next;
  $("title").textContent = recipe?.name || "";
  updateActions();
  for (const b of $("menu").children)
    b.setAttribute("aria-current", String(b.textContent === recipe?.name));
  $("embeddedBlock").hidden = !recipe?.embeddedLoras?.length;
  $("embedded").replaceChildren(
    ...(recipe?.embeddedLoras || []).map((name) => el("span", name, "chip")),
  );
  if (!changed) return;
  const defaults = recipe?.defaults || {};
  const draft = recipe && studio.drafts[recipe.name];
  $("prompt").value = draft?.[0] ?? defaults.prompt ?? "";
  $("negative").value = draft?.[1] ?? defaults.negativePrompt ?? "";
  const controls = recipe?.controls || {};
  for (const id of [...sampling, "width", "height"]) {
    $(id).value = controls[id] ?? defaults[id] ?? "";
    $(id).disabled = sampling.includes(id) && controls[id] == null;
  }
  $("kind").textContent =
    controls.checkpointKind === "unet" ? "UNET" : "체크포인트";
  $("upscaleRow").hidden = !controls.hasUpscale;
  pressed($("upscale"), true);
  batch = controls.batchCount ?? defaults.batchCount ?? 1;
  updateCounts();
  hideTags();
  $("seed").value = defaults.seed ?? -1;
  fixedSeed = Math.max(0, Number($("seed").value));
  $("overrides").value =
    typeof defaults.overrides === "string"
      ? defaults.overrides
      : JSON.stringify(defaults.overrides ?? {}, null, 2);
  stack = (recipe?.defaultLoras || []).map((l) => ({
    ...l,
    enabled: l.enabled !== false,
  }));
  updateControls();
  drawStack();
  hydrate();
  closeSearch();
}

function updateActions() {
  $("generate").disabled = busy || !recipe;
  $("generate").hidden = busy;
  $("cancel").hidden = !busy;
  document.querySelector(".track").hidden = !busy;
}
async function refresh() {
  const version = ++revision;
  try {
    const data = await action("list_recipes");
    if (version !== revision) return;
    const recipes = data.recipes;
    $("menu").replaceChildren(
      ...recipes.map((item) =>
        button(item.name, () => {
          choose(item, true);
          studio.recipe = item.name;
          touchStudio();
        }),
      ),
    );
    document.querySelector("header").hidden = recipes.length < 2;
    $("empty").hidden = recipes.length > 0;
    document.querySelector(".layout").hidden = document.querySelector(
      "footer",
    ).hidden = !recipes.length;
    const find = (name) => recipes.find((item) => item.name === name);
    choose(
      find(recipe?.name) ||
        find(studio.recipe) ||
        find(data.default) ||
        recipes[0],
      false,
    );
    if (!busy) setStage();
  } catch (e) {
    if (version === revision) report(e);
  }
}
// Without a recipe the last load failed or the store was empty, so try again.
window.addEventListener("focus", () => {
  if (ready && !busy && !recipe) refresh();
});
// Used until the plugin answers. A live list is never replaced by a fallback.
let samplingOptions = {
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
async function loadSampling() {
  const data = await action("list_sampling_options").catch(() => null);
  if (!data?.samplers?.length || !data.schedulers?.length) return;
  if (samplingOptions.source === "live" && data.source !== "live") return;
  samplingOptions = data;
}
function references() {
  const selection = context.selection || [];
  $("restoreBar").hidden = !selection[0]?.recipe;
  $("seedOnly").disabled = selection[0]?.recipe?.seed == null;
  $("refCount").textContent =
    selection.filter((a) => !excluded.has(a.id)).length +
    " / " +
    selection.length;
  $("refs").replaceChildren(
    ...selection.map((a, i) => {
      const included = !excluded.has(a.id);
      const b = button(
        "@" + (i + 1) + " " + a.label,
        () => {
          if (included) excluded.add(a.id);
          else excluded.delete(a.id);
          references();
        },
        a.mediaKind + " · " + a.width + "×" + a.height,
      );
      pressed(b, included);
      return b;
    }),
  );
  if (!selection.length)
    $("refs").append(el("small", "캔버스에서 참조할 항목을 선택하세요"));
}
function nameBlock(name) {
  const parts = name.split(/[\\/]/);
  const node = el("div", parts.pop(), "name");
  if (parts.length) node.append(el("small", parts.join(" / ")));
  return node;
}
function drawStack() {
  $("count").textContent =
    stack.filter((l) => l.enabled).length + " / " + stack.length;
  $("stack")
    .querySelectorAll(".thumb")
    .forEach((box) => lazy.unobserve(box));
  $("stack").replaceChildren(
    ...stack.map((l, index) => {
      const card = el("div", null, "card"),
        top = el("div", null, "row"),
        bottom = el("div", null, "row");
      const toggle = button(
        l.enabled ? "✓" : "−",
        () => {
          l.enabled = !l.enabled;
          drawStack();
        },
        l.name + " 사용",
      );
      toggle.textContent = "";
      toggle.className = "switch";
      pressed(toggle, l.enabled);
      const remove = button(
        "×",
        () => {
          stack.splice(index, 1);
          drawStack();
        },
        l.name + " 삭제",
      );
      remove.className = "remove";
      top.append(
        thumbnail(l),
        nameBlock(l.name),
        infoButton(l),
        toggle,
        remove,
      );
      if (l.trainedWords?.length) {
        const trigger = button(
          "+ 트리거",
          () => addTriggers(l.trainedWords),
          l.trainedWords.join(", "),
        );
        trigger.className = "trigger";
        bottom.append(trigger);
      }
      const slider = el("input"),
        number = el("input");
      slider.type = "range";
      number.type = "number";
      for (const control of [slider, number]) {
        control.min = -2;
        control.max = 2;
        control.step = "0.05";
        control.disabled = !l.enabled;
        control.setAttribute("aria-label", l.name + " 강도");
        control.value = l.strength;
      }
      function fill() {
        slider.style.setProperty(
          "--fill",
          (Number(slider.value) + 2) * 25 + "%",
        );
      }
      fill();
      slider.oninput = () => {
        l.strength = slider.valueAsNumber;
        number.value = slider.value;
        fill();
      };
      number.oninput = () => {
        if (Number.isFinite(number.valueAsNumber) && number.validity.valid) {
          l.strength = number.valueAsNumber;
          slider.value = number.value;
          fill();
        }
      };
      number.onchange = () => (number.value = l.strength);
      bottom.append(slider, number);
      card.append(top, bottom);
      return card;
    }),
  );
  if (!stack.length)
    $("stack").append(el("div", "검색 결과를 눌러 LoRA를 추가하세요", "empty"));
}
function setResults(...nodes) {
  const results = $("results");
  results
    .querySelectorAll(".thumb")
    .forEach((box) => lazy.unobserve(box));
  results.classList.remove("loading");
  results.style.minHeight = "";
  results.replaceChildren(...nodes);
}
function closeSearch() {
  clearTimeout(timer);
  ++searchVersion;
  $("results").hidden = true;
  setResults();
}
function resultRow(item) {
  const row = el("div", null, "result");
  const add = button(
    "",
    () => {
      stack.push({ ...item, strength: 1, enabled: true });
      $("search").value = "";
      closeSearch();
      drawStack();
    },
    item.name,
  );
  add.className = "add";
  const info = nameBlock(item.name);
  const badge = [item.folder, item.baseModel].filter(Boolean).join(" · ");
  if (info.lastElementChild) info.lastElementChild.remove();
  if (badge) info.append(el("small", badge, "badge"));
  if (item.trainedWords?.length)
    info.append(el("small", item.trainedWords.join(", "), "words"));
  add.append(thumbnail(item), info);
  add.disabled = stack.some((l) => l.name === item.name);
  row.append(add, infoButton(item));
  return row;
}
function search() {
  clearTimeout(timer);
  const version = ++searchVersion;
  const results = $("results");
  // Previous rows stay in place while loading so the page never collapses.
  if (results.childElementCount) results.classList.add("loading");
  else setResults(el("div", "검색 중…", "empty"));
  results.hidden = false;
  timer = setTimeout(async () => {
    try {
      const data = await action("list_loras", {
        query: $("search").value.trim(),
        ...filters,
        limit: 100,
      });
      if (version !== searchVersion) return;
      const top = main.scrollTop;
      renderFilters(data);
      const rows = data.items.map(resultRow);
      if (!data.total) rows.push(el("div", "검색 결과 없음", "empty"));
      if (data.truncated)
        rows.unshift(
          el(
            "div",
            data.total +
              "개 중 " +
              data.returned +
              "개 표시 · 검색어로 좁혀 보세요",
            "empty",
          ),
        );
      setResults(...rows);
      results.scrollTop = 0;
      main.scrollTop = top;
      // A shorter list can clamp the scroll position. Pad it by the difference.
      const lost = top - main.scrollTop;
      if (lost > 0) {
        results.style.minHeight = results.offsetHeight + lost + "px";
        main.scrollTop = top;
      }
    } catch (e) {
      if (version === searchVersion)
        setResults(el("div", e.message, "empty"));
    }
  }, 150);
}
$("search").onfocus = $("search").oninput = search;
document.addEventListener("click", (e) => {
  if (!e.target.closest("#recipe,#menu")) menu(false);
  if (!e.target.closest("#search,#results,#filters,#detail")) closeSearch();
});
let fixedSeed = 0;
const presets = [
  [768, 1024],
  [1024, 1024],
  [1024, 768],
  [832, 1216],
  [1216, 832],
];
presets.forEach(([w, h], i) => {
  const b = button(
    ["3:4", "1:1", "4:3", "13:19", "19:13"][i],
    () => {
      $("width").value = w;
      $("height").value = h;
      updateControls();
    },
    w + "×" + h,
  );
  b.style.setProperty("--w", Math.round((12 * w) / Math.max(w, h)) + "px");
  b.style.setProperty("--h", Math.round((12 * h) / Math.max(w, h)) + "px");
  $("presets").append(b);
});
function updateControls() {
  [...$("batch").children].forEach((b, i) => pressed(b, batch === i + 1));
  pressed($("random"), $("seed").value === "-1");
  presets.forEach(([w, h], i) =>
    pressed(
      $("presets").children[i],
      $("width").valueAsNumber === w && $("height").valueAsNumber === h,
    ),
  );
}
for (const id of ["width", "height", "seed"]) $(id).oninput = updateControls;
$("random").onclick = () => {
  const seed = $("seed");
  if (seed.value === "-1") seed.value = fixedSeed;
  else {
    fixedSeed = seed.valueAsNumber || 0;
    seed.value = -1;
  }
  updateControls();
};
async function generate() {
  if (!recipe || busy || $("detail").open) return;
  closeCombo();
  for (const input of document.querySelectorAll("input[type=number]"))
    if (!input.reportValidity()) return;
  try {
    const overrides = JSON.parse($("overrides").value.trim() || "{}");
    if (!overrides || typeof overrides !== "object" || Array.isArray(overrides))
      throw Error("추가 바인딩에 JSON 객체를 입력하세요");
    const params = {
      recipe: recipe.name,
      negativePrompt: $("negative").value,
      seed: $("seed").valueAsNumber,
      batchCount: batch,
      loras: stack.map(({ name, strength, enabled }) => ({
        name,
        strength,
        enabled,
      })),
      overrides: JSON.stringify(overrides),
    };
    for (const id of ["width", "height"])
      if ($(id).value) params[id] = $(id).valueAsNumber;
    for (const id of sampling) {
      const input = $(id);
      const value =
        input.type === "number" ? input.valueAsNumber : input.value.trim();
      if (!input.disabled && input.value && value !== recipe.controls?.[id])
        params[id] = value;
    }
    if (
      recipe.controls?.hasUpscale &&
      $("upscale").getAttribute("aria-pressed") === "false"
    )
      params.upscaleEnabled = false;
    const referenceIds = (context.selection || [])
      .filter((a) => !excluded.has(a.id))
      .map((a) => a.id);
    hideTags();
    busy = true;
    cancelled = false;
    updateActions();
    $("cancel").disabled = true;
    $("progress").style.width = "0%";
    setStage("생성 준비 중…");
    const result = await request("generate", {
      generatorId: "workflow",
      prompt: $("prompt").value,
      referenceIds,
      params,
    });
    if (result?.seed != null || params.seed >= 0)
      setLast(result?.seed ?? params.seed);
    setStage();
  } catch (e) {
    if (cancelled) setStage();
    else report(e);
  } finally {
    busy = false;
    activeJob = null;
    updateActions();
    // The run may have started the engine, even if it failed.
    loadSampling();
  }
}
$("generate").onclick = generate;
if (/Mac/.test(navigator.platform)) $("shortcut").textContent = "⌘ ↵";
document.addEventListener("keydown", (e) => {
  if ($("detail").open) return;
  if (e.key === "Escape") {
    menu(false);
    closeSearch();
    hideTags();
  }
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
  sampling: "샘플링",
  executing: "생성 중…",
};
let themeKeys = [];
function applyTheme({ theme, cssVars }) {
  const root = document.documentElement;
  root.dataset.theme = theme || "dark";
  for (const key of themeKeys) root.style.removeProperty(key);
  themeKeys = Object.keys(cssVars || {}).filter((key) => key.startsWith("--"));
  for (const key of themeKeys) root.style.setProperty(key, cssVars[key]);
}
document.addEventListener("visibilitychange", () => {
  if (context && !document.hidden) action("warm_server").catch(() => {});
});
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
  } else if (data.type === "sietch:context") {
    if (!context) action("warm_server").catch(() => {});
    const changed = !context || context.spaceDir !== data.spaceDir;
    const reload =
      changed || JSON.stringify(context.plugin) !== JSON.stringify(data.plugin);
    context = data;
    if (changed) {
      clearTimeout(saveTimer);
      saveTimer = undefined;
      filters.folder = filters.baseModel = "";
      $("folder").replaceChildren();
      $("baseModel").replaceChildren();
      $("search").value = "";
      excluded.clear();
      $("detail").close();
      lastSeed = null;
      $("last").disabled = true;
      choose(undefined, true);
    }
    applyTheme(data);
    references();
    if (changed) {
      ready = false;
      loadStudio(data.spaceDir).then((saved) => {
        if (context.spaceDir !== data.spaceDir) return;
        studio = saved;
        ready = true;
        refresh();
        loadSampling();
      });
    } else if (reload && ready) refresh();
  } else if (data.type === "sietch:lifecycle") {
    // The host repeats this message on GPU changes. Only a reveal matters.
    const revealed = data.visible && !shown;
    shown = !!data.visible;
    if (revealed && ready && !busy) {
      refresh();
      loadSampling();
    }
  } else if (
    data.type === "sietch:progress" &&
    busy &&
    data.event?.pluginId === "comfyui-headless"
  ) {
    const { percent, stage, message, jobId } = data.event;
    if (!jobId || (activeJob && jobId !== activeJob)) return;
    // Only the originating frame receives queued. Later progress is broadcast.
    if (!activeJob && stage !== "queued") return;
    if (!activeJob) {
      activeJob = jobId;
      $("cancel").disabled = false;
    }
    if (stage === "seed") {
      setLast(Number(message));
      return;
    }
    const amount = Number.isFinite(percent)
      ? Math.round(Math.max(0, Math.min(100, percent))) + "%"
      : "";
    if (amount) $("progress").style.width = amount;
    // Sampling and node events carry raw stage names or node IDs. Keep the
    // batch counter only. Preview events add no text.
    const counter = /^\[\d+\/\d+\]/.exec(message || "")?.[0];
    const label = stageLabels[stage]
      ? [counter, stageLabels[stage]].filter(Boolean).join(" ")
      : message || "생성 중…";
    if (!cancelled && stage !== "preview")
      setStage(
        [label, amount]
          .filter(Boolean)
          .join(" "),
      );
  }
});

$("cancel").onclick = async () => {
  const jobId = activeJob;
  if (!jobId) return;
  $("cancel").disabled = cancelled = true;
  setStage("취소 중…");
  try {
    await request("cancel", { jobId });
  } catch (e) {
    if (activeJob === jobId) {
      cancelled = false;
      report(e);
      $("cancel").disabled = false;
    }
  }
};
for (let n = 1; n <= 8; n++)
  $("batch").append(
    button(n, () => {
      batch = n;
      updateControls();
    }),
  );
$("swap").onclick = () => {
  const w = $("width"),
    h = $("height");
  [w.value, h.value] = [h.value, w.value];
  updateControls();
};
$("upscale").onclick = () =>
  pressed($("upscale"), $("upscale").getAttribute("aria-pressed") !== "true");
function setLast(seed) {
  if (!Number.isSafeInteger(seed) || seed < 0) return;
  lastSeed = seed;
  $("last").disabled = false;
  $("last").title = String(seed);
}
$("last").onclick = () => {
  $("seed").value = lastSeed;
  updateControls();
};
$("seedOnly").onclick = () => {
  $("seed").value = context.selection[0].recipe.seed;
  updateControls();
};
$("restore").onclick = () => {
  const r = context.selection[0].recipe;
  for (const id of ["prompt", "seed", ...sampling]) {
    const value = r[id] ?? r.metadata?.[id];
    if (value != null && !$(id).disabled) $(id).value = value;
  }
  if (Array.isArray(r.loras)) {
    const embedded = new Set(recipe?.embeddedLoras);
    stack = r.loras
      .map((l) => (typeof l === "string" ? { name: l } : l))
      .filter((l) => l?.name && !embedded.has(l.name))
      .map((l) => ({
        ...l,
        strength: l.strength ?? 1,
        enabled: l.enabled !== false,
      }));
    drawStack();
    hydrate();
  }
  remember();
  updateControls();
  updateCounts();
};
// Shared combobox for checkpoint, sampler and scheduler. The value only changes
// when an option is picked or Enter confirms text that matches nothing.
const options = $("options");
let combo = null,
  comboTimer,
  comboVersion = 0;
function setIndex(box, index) {
  const rows = box.querySelectorAll("[role=option]");
  if (!rows.length) return -1;
  index = (index + rows.length) % rows.length;
  rows.forEach((row, i) =>
    row.setAttribute("aria-selected", String(i === index)),
  );
  const row = rows[index];
  if (row.offsetTop < box.scrollTop) box.scrollTop = row.offsetTop - 4;
  else if (
    row.offsetTop + row.offsetHeight >
    box.scrollTop + box.clientHeight
  )
    box.scrollTop = row.offsetTop + row.offsetHeight - box.clientHeight + 4;
  return index;
}
function placePopup(box, anchor) {
  const rect = anchor.getBoundingClientRect();
  const below = innerHeight - rect.bottom;
  const above = rect.top > below;
  Object.assign(box.style, {
    left: rect.left + "px",
    width: rect.width + "px",
    top: above ? "auto" : rect.bottom + 4 + "px",
    bottom: above ? innerHeight - rect.top + 4 + "px" : "auto",
    maxHeight:
      Math.min(270, Math.max(70, Math.max(below, rect.top) - 10)) + "px",
  });
}
function closeCombo(value) {
  if (!combo) return;
  const { input, saved, names } = combo;
  const typed = input.value.trim().toLowerCase();
  input.value =
    value ?? names.find((name) => name.toLowerCase() === typed) ?? saved;
  input.setAttribute("aria-expanded", "false");
  input.removeAttribute("aria-activedescendant");
  combo = null;
  clearTimeout(comboTimer);
  comboVersion++;
  options.hidden = true;
}
function moveCombo(index) {
  combo.index = setIndex(options, index);
  if (combo.index >= 0)
    combo.input.setAttribute("aria-activedescendant", "option" + combo.index);
  else combo.input.removeAttribute("aria-activedescendant");
}
function showOptions(names, query) {
  const { saved } = combo;
  combo.pending = false;
  if (!query && saved && !names.includes(saved)) names = [saved, ...names];
  combo.names = names;
  options.replaceChildren(
    ...names.map((name, i) => {
      const row = button(name, () => closeCombo(name));
      row.id = "option" + i;
      row.tabIndex = -1;
      row.setAttribute("role", "option");
      row.classList.toggle("current", name === saved);
      return row;
    }),
  );
  if (!names.length) options.append(el("div", "검색 결과 없음", "empty"));
  options.hidden = false;
  placePopup(options, combo.input);
  moveCombo(query ? 0 : Math.max(0, names.indexOf(saved)));
}
function fillCombo(query) {
  const version = ++comboVersion;
  clearTimeout(comboTimer);
  const found = combo.load(query);
  if (Array.isArray(found)) return showOptions(found, query);
  combo.pending = true;
  comboTimer = setTimeout(
    async () => {
      try {
        const names = await found();
        if (version === comboVersion) showOptions(names, query);
      } catch (e) {
        if (version !== comboVersion) return;
        showOptions([], query);
        report(e);
      }
    },
    query ? 120 : 0,
  );
}
function bindCombo(id, load) {
  const input = $(id);
  const open = (query, saved = input.value) => {
    if (combo?.input !== input) {
      closeCombo();
      combo = { input, load, saved, names: [], index: -1 };
      input.setAttribute("aria-expanded", "true");
    }
    fillCombo(query);
  };
  input.onclick = () => {
    if (combo?.input === input) return;
    open("");
    input.select();
  };
  // The value has already changed here, so track the last settled one.
  let settled = "";
  input.onbeforeinput = () => {
    if (combo?.input !== input) settled = input.value;
  };
  input.oninput = () => {
    open(input.value.trim(), settled);
  };
  input.onblur = () => {
    if (combo?.input === input) closeCombo();
  };
  input.onkeydown = (e) => {
    if (e.isComposing || e.ctrlKey || e.metaKey || e.altKey) return;
    const active = combo?.input === input;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!active) open("");
      else moveCombo(combo.index + (e.key === "ArrowDown" ? 1 : -1));
    } else if (active && e.key === "Enter") {
      e.preventDefault();
      if (combo.pending) return;
      const typed = input.value.trim();
      closeCombo(combo.names[combo.index] ?? (typed || undefined));
    } else if (active && e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closeCombo(combo.saved);
    }
  };
}
options.onmousedown = (e) => e.preventDefault();
const matching = (names, query) =>
  names.filter((name) => name.toLowerCase().includes(query.toLowerCase()));
bindCombo("sampler", (query) => matching(samplingOptions.samplers, query));
bindCombo("scheduler", (query) => matching(samplingOptions.schedulers, query));
bindCombo("checkpoint", (query) => async () => {
  const data = await action("list_models", { query });
  return recipe.controls.checkpointKind === "unet"
    ? data.diffusionModels
    : data.checkpoints;
});
const filters = { folder: "", baseModel: "" };
function renderFilters(data) {
  for (const [key, list, label] of [
    ["folder", data.folders, "폴더"],
    ["baseModel", data.baseModels, "기반 모델"],
  ]) {
    const bar = $(key);
    const left = bar.scrollLeft;
    const focused = bar.contains(document.activeElement);
    bar.replaceChildren();
    if (!list?.length) continue;
    bar.append(el("small", label));
    for (const value of ["", ...list]) {
      const b = button(value || "전체", () => {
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
    const start = current.offsetLeft - bar.offsetLeft;
    const end = start + current.offsetWidth;
    if (start < bar.scrollLeft) bar.scrollLeft = start - 8;
    else if (end > bar.scrollLeft + bar.clientWidth)
      bar.scrollLeft = end - bar.clientWidth + 8;
    if (focused) current.focus({ preventScroll: true });
  }
}
const previews = new Map();
function preview(name) {
  if (!previews.has(name))
    previews.set(
      name,
      action("lora_preview", { name })
        .then((v) => v.dataUrl)
        .catch(() => null),
    );
  return previews.get(name);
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
    preview(target.dataset.name).then((url) => {
      if (url && target.isConnected) showImage(target, url);
    });
  }
});
function thumbnail(item) {
  const box = el("span", "L", "thumb");
  box.dataset.name = item.name;
  if (item.hasPreview !== false) lazy.observe(box);
  return box;
}
function infoButton(item) {
  const b = button("", () => openDetail(item), item.name + " 정보");
  b.className = "info";
  b.innerHTML =
    '<svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="6"/><path d="M8 7.5V11M8 5v.01"/></svg>';
  return b;
}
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
    ...new Map(words.map((word) => [normalize(word), word])).values(),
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
  $("detailThumb").replaceChildren(thumbnail(item));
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
async function hydrate() {
  const current = stack;
  await Promise.all(
    current.map(async (l) => {
      const data = await action("list_loras", {
        query: l.name,
        limit: 1,
      }).catch(() => null);
      const item = data?.items[0];
      if (item?.name === l.name) Object.assign(l, item);
    }),
  );
  if (current === stack && stack.length) drawStack();
}
const normalize = (s) => s.trim().replaceAll("_", " ").toLowerCase();
const tokens = (s) =>
  s
    .split(",")
    .map((t) => t.trim())
    .filter(Boolean);
function updateCounts() {
  for (const id of ["prompt", "negative"]) {
    $(id + "Count").textContent = tokens($(id).value).length + " 태그";
    $(id + "Clear").disabled = !$(id).value;
  }
}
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
  remember();
  updateCounts();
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
          const b = button(
            "",
            () => {
              const a = start + raw.length - raw.trimStart().length;
              const to =
                end < 0
                  ? text.length
                  : end + 1 + text.slice(end + 1).search(/\S|$/);
              insert(input, a, to, t.name + ", ");
            },
            t.description || t.name,
          );
          b.setAttribute("role", "option");
          b.tabIndex = -1;
          const dot = el("i");
          dot.dataset.category = t.category;
          const name = el("span", t.name);
          if (t.description) name.append(el("small", t.description, "words"));
          b.append(dot, name, el("small", compact.format(t.postCount)));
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
  $(id + "Clear").onclick = () => insert(input, 0, input.value.length, "");
  input.oninput = (e) => {
    remember();
    updateCounts();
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
function followAnchor() {
  hideTags();
  if (!combo) return;
  const rect = combo.input.getBoundingClientRect();
  const view = main.getBoundingClientRect();
  if (rect.bottom < view.top || rect.top > view.bottom) closeCombo();
  else placePopup(options, combo.input);
}
main.addEventListener("scroll", followAnchor);
window.addEventListener("resize", followAnchor);
send({ type: "sietch:ready" });
