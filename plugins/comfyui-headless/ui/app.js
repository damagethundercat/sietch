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
function report(error) {
  $("stage").textContent = $("stage").title = error.message;
  if (!error.toasted)
    send({ type: "sietch:toast", kind: "error", message: error.message });
}
let activeJob,
  batch = 1,
  lastSeed,
  online = false,
  managing = false,
  booting = false;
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
  const changed =
    reset ||
    recipe?.name !== next?.name ||
    JSON.stringify([recipe?.defaultLoras, recipe?.controls]) !==
      JSON.stringify([next?.defaultLoras, next?.controls]);
  recipe = next;
  $("title").textContent = recipe?.name || "저장된 레시피 없음";
  $("generate").disabled = busy || managing || !recipe;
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
    controls.checkpointKind === "unet" ? "UNET" : "Checkpoint";
  $("upscaleRow").hidden = !controls.hasUpscale;
  pressed($("upscale"), true);
  batch = controls.batchCount ?? defaults.batchCount ?? 1;
  updateCounts();
  hideTags();
  closeModels();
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

function serverBar() {
  $("status").textContent = booting
    ? "기동 중"
    : online
      ? "온라인"
      : "오프라인";
  $("status").classList.toggle("online", online && !booting);
  $("start").hidden = online || booting;
  $("free").hidden = $("stop").hidden = !online || booting;
  for (const id of ["start", "stop", "free"]) $(id).disabled = busy || managing;
  $("generate").disabled = busy || managing || !recipe;
}
let probeId = 0;
async function checkServer() {
  const id = ++probeId;
  try {
    const data = await action("doctor");
    if (id === probeId && !managing && !booting) {
      online = !!data.doctor?.find((t) => t.name === "Server")?.ok;
      serverBar();
    }
  } catch {
    if (id === probeId && !managing) {
      online = false;
      serverBar();
    }
  }
}
for (const [id, cmd, label] of [
  ["start", "start_server", "서버 시작 완료"],
  ["free", "free_vram", "VRAM 해제 요청 완료"],
  ["stop", "stop_server", "서버 중지 완료"],
]) {
  $(id).onclick = async () => {
    managing = true;
    booting = id === "start";
    serverBar();
    const start = Date.now();
    const tick = () => {
      $("stage").textContent = booting
        ? "서버 기동 중… (" + Math.floor((Date.now() - start) / 1000) + "s)"
        : "요청 처리 중…";
    };
    tick();
    const timer = setInterval(tick, 1000);
    try {
      const data = await action(cmd);
      online = data.online ?? online;
      $("stage").textContent =
        id === "stop" && online ? "외부 서버 VRAM 해제 요청 완료" : label;
    } catch (e) {
      report(e);
    } finally {
      clearInterval(timer);
      managing = booting = false;
      serverBar();
      checkServer();
    }
  };
}
// Doctor counts as activity in the host. Polling would defeat idle unload.
window.addEventListener("focus", () => {
  if (context && !managing && !busy) checkServer();
});
async function refresh() {
  const version = ++revision;
  checkServer();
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
    $("recipe").disabled = !recipes.length;
    const find = (name) => recipes.find((item) => item.name === name);
    choose(
      find(recipe?.name) ||
        find(studio.recipe) ||
        find(data.default) ||
        recipes[0],
      false,
    );
    if (!busy && !managing)
      $("stage").textContent = recipe ? "준비됨" : "먼저 레시피를 저장하세요";
  } catch (e) {
    if (version === revision) report(e);
  }
}
$("refresh").onclick = () => {
  if (ready) refresh();
  previews.clear();
  hydrate();
  if (!$("results").hidden) search();
};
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
      top.append(thumbnail(l), nameBlock(l.name), toggle, remove);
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
function closeSearch() {
  clearTimeout(timer);
  ++searchVersion;
  $("results").hidden = true;
  $("results")
    .querySelectorAll(".thumb")
    .forEach((box) => lazy.unobserve(box));
  $("results").replaceChildren();
}
function search() {
  closeSearch();
  const version = searchVersion;
  const results = $("results");
  results.hidden = false;
  results.replaceChildren(el("div", "검색 중…", "empty"));
  timer = setTimeout(async () => {
    try {
      const data = await action("list_loras", {
        query: $("search").value.trim(),
        ...filters,
        limit: 100,
      });
      if (version !== searchVersion) return;
      renderFilters(data);
      results.replaceChildren(
        ...data.items.map((item) => {
          const b = button(
            "",
            () => {
              stack.push({ ...item, strength: 1, enabled: true });
              $("search").value = "";
              closeSearch();
              drawStack();
            },
            item.name,
          );
          const info = nameBlock(item.name);
          const badge = [item.folder, item.baseModel]
            .filter(Boolean)
            .join(" · ");
          if (info.lastElementChild) info.lastElementChild.remove();
          if (badge) info.append(el("small", badge, "badge"));
          if (item.trainedWords?.length)
            info.append(el("small", item.trainedWords.join(", "), "words"));
          b.append(thumbnail(item), info);
          b.disabled = stack.some((l) => l.name === item.name);
          return b;
        }),
      );
      if (!data.total) results.append(el("div", "검색 결과 없음", "empty"));
      if (data.truncated)
        results.prepend(
          el(
            "div",
            data.total +
              "개 중 " +
              data.returned +
              "개 표시 · 검색어로 좁혀 보세요",
            "empty",
          ),
        );
    } catch (e) {
      if (version === searchVersion) results.textContent = e.message;
    }
  }, 150);
}
$("search").onfocus = $("search").oninput = search;
document.addEventListener("click", (e) => {
  if (!e.target.closest("#recipe,#menu")) menu(false);
  if (!e.target.closest("#search,#results,#filters")) closeSearch();
  if (!e.target.closest("#checkpoint,#models")) closeModels();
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
  if (!recipe || busy || managing) return;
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
    serverBar();
    $("cancel").hidden = false;
    $("cancel").disabled = true;
    $("progress").style.width = "0%";
    $("stage").textContent = "생성 준비 중…";
    const result = await request("generate", {
      generatorId: "workflow",
      prompt: $("prompt").value,
      referenceIds,
      params,
    });
    if (result?.seed != null || params.seed >= 0)
      setLast(result?.seed ?? params.seed);
    $("progress").style.width = "100%";
    $("stage").textContent = "생성 완료";
  } catch (e) {
    $("progress").style.width = "0%";
    report(e);
  } finally {
    busy = false;
    activeJob = null;
    booting = false;
    $("cancel").hidden = true;
    serverBar();
    checkServer();
  }
}
$("generate").onclick = generate;
if (/Mac/.test(navigator.platform)) $("shortcut").textContent = "⌘ ↵";
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    menu(false);
    closeSearch();
    closeModels();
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
      lastSeed = null;
      $("last").disabled = true;
      choose(undefined, true);
    }
    for (const [key, value] of Object.entries(data.cssVars || {}))
      if (key.startsWith("--"))
        document.documentElement.style.setProperty(key, value);
    $("local").hidden = !data.localOnly;
    references();
    if (changed) {
      ready = false;
      loadStudio(data.spaceDir).then((saved) => {
        if (context.spaceDir !== data.spaceDir) return;
        studio = saved;
        ready = true;
        refresh();
      });
    } else if (reload && ready) refresh();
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
    booting = stage === "starting";
    if (!booting && stage !== "preparing" && stage !== "queued") online = true;
    serverBar();
    const amount = Number.isFinite(percent)
      ? Math.round(Math.max(0, Math.min(100, percent))) + "%"
      : "";
    if (amount) $("progress").style.width = amount;
    $("stage").textContent = [message || stage, amount]
      .filter(Boolean)
      .join(" · ");
  }
});

$("cancel").onclick = async () => {
  const jobId = activeJob;
  if (!jobId) return;
  $("cancel").disabled = true;
  $("stage").textContent = "취소 중…";
  try {
    await request("cancel", { jobId });
  } catch (e) {
    if (activeJob === jobId) {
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
let modelTimer,
  modelVersion = 0;
function closeModels() {
  clearTimeout(modelTimer);
  modelVersion++;
  $("models").hidden = true;
}
function findModels() {
  closeModels();
  const v = modelVersion;
  const box = $("models");
  modelTimer = setTimeout(async () => {
    try {
      const data = await action("list_models", {
        query:
          $("checkpoint").value === recipe.controls.checkpoint
            ? ""
            : $("checkpoint").value,
      });
      if (v !== modelVersion) return;
      const names =
        recipe.controls.checkpointKind === "unet"
          ? data.diffusionModels
          : data.checkpoints;
      box.replaceChildren(
        ...names.map((name) =>
          button(name, () => {
            $("checkpoint").value = name;
            closeModels();
          }),
        ),
      );
      if (!names.length) box.append(el("small", "검색 결과 없음"));
      box.hidden = false;
    } catch (e) {
      if (v === modelVersion) report(e);
    }
  }, 120);
}
$("checkpoint").oninput = findModels;
$("checkpoint").onfocus = () => {
  $("checkpoint").select();
  findModels();
};
const filters = { folder: "", baseModel: "" };
function renderFilters(data) {
  for (const [key, list, label] of [
    ["folder", data.folders, "폴더"],
    ["baseModel", data.baseModels, "기반 모델"],
  ]) {
    const bar = $(key);
    bar.replaceChildren();
    if (!list?.length) continue;
    bar.append(el("small", label));
    for (const value of ["", ...list]) {
      const b = button(value || "전체", () => {
        filters[key] = value;
        search();
      });
      pressed(b, value === filters[key]);
      bar.append(b);
    }
    bar
      .querySelector("[aria-pressed=true]")
      ?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }
}
const previews = new Map();
const lazy = new IntersectionObserver((entries) => {
  for (const { target, isIntersecting } of entries) {
    if (!isIntersecting) continue;
    lazy.unobserve(target);
    const name = target.dataset.name;
    if (!previews.has(name))
      previews.set(
        name,
        action("lora_preview", { name })
          .then((v) => v.dataUrl)
          .catch(() => null),
      );
    previews.get(name).then((url) => {
      if (!url || !target.isConnected) return;
      const image = el("img");
      image.alt = "";
      image.src = url;
      target.replaceChildren(image);
    });
  }
});
function thumbnail(item) {
  const box = el("span", "L", "thumb");
  box.dataset.name = item.name;
  if (item.hasPreview !== false) lazy.observe(box);
  return box;
}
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
  input.focus();
  input.setSelectionRange(start, end);
  if (!document.execCommand?.("insertText", false, text))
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
  const rows = suggest.children;
  highlight = (i + rows.length) % rows.length;
  [...rows].forEach((b, j) =>
    b.setAttribute("aria-selected", String(j === highlight)),
  );
  rows[highlight].scrollIntoView({ block: "nearest" });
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
      const rect = input.getBoundingClientRect();
      const below = innerHeight - rect.bottom;
      const above = rect.top > below;
      const space = Math.max(below, rect.top);
      Object.assign(suggest.style, {
        left: rect.left + "px",
        width: rect.width + "px",
        top: above ? "auto" : rect.bottom + 4 + "px",
        bottom: above ? innerHeight - rect.top + 4 + "px" : "auto",
        maxHeight: Math.min(270, Math.max(70, space - 10)) + "px",
      });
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
      if (v === tagVersion && !busy) $("stage").textContent = e.message;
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
document.querySelector("main").addEventListener("scroll", hideTags);
window.addEventListener("resize", hideTags);
send({ type: "sietch:ready" });
