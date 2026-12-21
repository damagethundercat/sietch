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
const send = (message) => window.parent.postMessage(message, "*");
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
  send({ type: "sietch:toast", kind: "error", message: error.message });
}
let context,
  recipe,
  stack = [],
  busy = false,
  revision = 0,
  searchVersion = 0,
  timer;
const drafts = new Map(),
  excluded = new Set();
const key = () =>
  JSON.stringify(["comfyui-studio", context.spaceDir, recipe.name]);
function remember() {
  if (!recipe) return;
  const draft = [$("prompt").value, $("negative").value];
  drafts.set(key(), draft);
  try {
    localStorage.setItem(key(), JSON.stringify(draft));
  } catch {}
}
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
    JSON.stringify(recipe?.defaultLoras) !== JSON.stringify(next?.defaultLoras);
  recipe = next;
  $("title").textContent = recipe?.name || "저장된 레시피 없음";
  $("generate").disabled = busy || !recipe;
  for (const b of $("menu").children)
    b.setAttribute("aria-current", String(b.textContent === recipe?.name));
  $("embeddedBlock").hidden = !recipe?.embeddedLoras?.length;
  $("embedded").replaceChildren(
    ...(recipe?.embeddedLoras || []).map((name) => el("span", name, "chip")),
  );
  if (!changed) return;
  const defaults = recipe?.defaults || {};
  let draft = recipe && drafts.get(key());
  if (recipe && !draft) {
    try {
      draft = JSON.parse(localStorage.getItem(key()));
    } catch {}
  }
  $("prompt").value = draft?.[0] ?? defaults.prompt ?? "";
  $("negative").value = draft?.[1] ?? defaults.negativePrompt ?? "";
  for (const id of ["width", "height"]) $(id).value = defaults[id] ?? "";
  $("batch").value = defaults.batchCount ?? 1;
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
  closeSearch();
}
function server(doctor) {
  const online = doctor?.find((test) => test.name === "Server")?.ok;
  $("status").classList.toggle("online", !!online);
  $("status").title = online ? "서버 연결됨" : "서버 연결 안 됨";
  $("status").setAttribute("aria-label", $("status").title);
}
async function refresh() {
  const version = ++revision;
  action("doctor")
    .then((data) => {
      if (version === revision) server(data.doctor);
    })
    .catch(() => {
      if (version === revision) server();
    });
  try {
    const data = await action("list_recipes");
    if (version !== revision) return;
    const recipes = data.recipes;
    $("menu").replaceChildren(
      ...recipes.map((item) => button(item.name, () => choose(item, true))),
    );
    $("recipe").disabled = !recipes.length;
    const find = (name) => recipes.find((item) => item.name === name);
    choose(find(recipe?.name) || find(data.default) || recipes[0], false);
    if (!busy)
      $("stage").textContent = recipe ? "준비됨" : "먼저 레시피를 저장하세요";
  } catch (e) {
    if (version === revision) report(e);
  }
}
$("refresh").onclick = () => {
  refresh();
  if (!$("results").hidden) search();
};
function references() {
  const selection = context.selection || [];
  $("refCount").textContent =
    selection.filter((a) => !excluded.has(a.id)).length +
    " / " +
    selection.length;
  $("refs").replaceChildren(
    ...selection.map((a) => {
      const included = !excluded.has(a.id);
      const b = button(
        (included ? "✓ " : "") + a.label,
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
      top.append(toggle, nameBlock(l.name), remove);
      const slider = el("input"),
        number = el("input");
      slider.type = "range";
      number.type = "number";
      for (const control of [slider, number]) {
        control.min = control === slider ? -2 : -5;
        control.max = control === slider ? 2 : 5;
        control.step = control === slider ? "0.05" : "any";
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
        limit: 200,
      });
      if (version !== searchVersion) return;
      results.replaceChildren(
        ...data.items.map((item) => {
          const b = button(
            "",
            () => {
              stack.push({ name: item.name, strength: 1, enabled: true });
              $("search").value = "";
              closeSearch();
              drawStack();
            },
            item.name,
          );
          b.append(nameBlock(item.name));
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
  if (!e.target.closest("#search,#results")) closeSearch();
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
  if (!recipe || busy) return;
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
      batchCount: $("batch").valueAsNumber,
      loras: stack,
      overrides: JSON.stringify(overrides),
    };
    for (const id of ["width", "height"])
      if ($(id).value) params[id] = $(id).valueAsNumber;
    const referenceIds = (context.selection || [])
      .filter((a) => !excluded.has(a.id))
      .map((a) => a.id);
    busy = $("generate").disabled = true;
    $("progress").style.width = "0%";
    $("stage").textContent = "생성 준비 중…";
    await request("generate", {
      generatorId: "workflow",
      prompt: $("prompt").value,
      referenceIds,
      params,
    });
    $("progress").style.width = "100%";
    $("stage").textContent = "생성 완료";
  } catch (e) {
    $("progress").style.width = "0%";
    report(e);
  } finally {
    busy = false;
    $("generate").disabled = !recipe;
  }
}
$("generate").onclick = generate;
if (/Mac/.test(navigator.platform)) $("shortcut").textContent = "⌘ ↵";
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    menu(false);
    closeSearch();
  }
  if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && !e.isComposing) {
    e.preventDefault();
    generate();
  }
});
window.addEventListener("message", ({ source, data }) => {
  if (source !== window.parent || !data) return;
  if (data.type === "sietch:response") {
    const task = pending.get(data.requestId);
    if (!task) return;
    pending.delete(data.requestId);
    if (data.ok) task.resolve(data.result);
    else task.reject(Error(data.error?.message || data.error || "요청 실패"));
  } else if (data.type === "sietch:context") {
    const changed = !context || context.spaceDir !== data.spaceDir;
    const reload =
      changed || JSON.stringify(context.plugin) !== JSON.stringify(data.plugin);
    context = data;
    if (changed) {
      excluded.clear();
      choose(undefined, true);
    }
    for (const [key, value] of Object.entries(data.cssVars || {}))
      if (key.startsWith("--"))
        document.documentElement.style.setProperty(key, value);
    $("local").hidden = !data.localOnly;
    references();
    if (reload) refresh();
  } else if (
    data.type === "sietch:progress" &&
    busy &&
    data.event?.pluginId === "comfyui-headless"
  ) {
    const { percent, stage, message } = data.event;
    const amount = Number.isFinite(percent)
      ? Math.round(Math.max(0, Math.min(100, percent))) + "%"
      : "";
    if (amount) $("progress").style.width = amount;
    $("stage").textContent = [stage, message, amount]
      .filter(Boolean)
      .join(" · ");
  }
});
send({ type: "sietch:ready" });
