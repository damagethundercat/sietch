"use strict";
const $ = (s) => document.querySelector(s),
  panel = SietchPanel.connect({ timeoutMs: 1800000 }),
  sdk = SietchPanel.controls,
  canvas = $("#canvas"),
  ctx = canvas.getContext("2d");
let context,
  raw, // the document as written by the agent
  doc, // the same document with params filled in, ready to render
  path = "motion.json",
  revision,
  t = 0,
  selected,
  playing = false,
  visible = true,
  busy = false,
  booted = false,
  clock = 0,
  last = 0,
  images = new Map(),
  audioPlayer,
  audioPath,
  epoch = 0,
  dirty = false,
  broken = false, // the file on disk is invalid
  timer,
  writing,
  specs = [],
  tray,
  task,
  scrub;
const sound = () => doc?.tracks.find((a) => a.type === "audio");
function statusText(text = "") {
  $("#status").hidden = !text;
  $("#status").textContent = $("#status").title = text;
}
function report(errors = []) {
  if (context)
    panel.diagnostics({
      docPath: path,
      ok: !errors.length,
      errors,
      fps: doc?.fps,
      uniforms: {
        ...(doc?.params || {}),
        time: t,
        duration: doc?.duration || 0,
        trackCount: doc?.tracks.length || 0,
      },
    });
}
function error(e) {
  console.warn(e);
  statusText(e.message);
  report([e.message]);
}
const run =
  (fn) =>
  (...args) =>
    Promise.resolve()
      .then(() => fn(...args))
      .catch(error);
function validate(d) {
  const check = (test, msg) => {
    if (!test) throw Error(msg);
  };
  check(
    d?.version === 1 &&
      Array.isArray(d.tracks) &&
      /^#[a-f0-9]{6}$/i.test(d.background),
    "version, tracks, background 확인",
  );
  check(
    [d.width, d.height].every(
      (n) => Number.isInteger(n) && n >= 2 && n <= 8192 && n % 2 === 0,
    ) &&
      Number.isInteger(d.fps) &&
      d.fps >= 12 &&
      d.fps <= 60 &&
      Number.isFinite(d.duration) &&
      d.duration > 0 &&
      d.duration <= 3600,
    "크기, FPS, 길이 확인",
  );
  const ids = new Set();
  for (const a of d.tracks) {
    const message = "트랙 확인 · " + a.id;
    check(
      typeof a.id === "string" &&
        a.id &&
        !ids.has(a.id) &&
        ["shape", "text", "image", "audio"].includes(a.type) &&
        Number.isFinite(a.start) &&
        Number.isFinite(a.end) &&
        a.start >= 0 &&
        a.start < a.end &&
        a.end <= d.duration,
      message,
    );
    ids.add(a.id);
    if (a.type === "audio")
      check(
        typeof a.filePath === "string" &&
          a.filePath &&
          Number.isFinite(a.volume ?? 1) &&
          (a.volume ?? 1) >= 0 &&
          (a.volume ?? 1) <= 1,
        message,
      );
    if (a.type === "image")
      check(typeof a.artifactId === "string" && a.artifactId, message);
    if (a.type === "shape")
      check(["rect", "circle", "pill", "ring"].includes(a.shape), message);
    if (a.type === "text") check(typeof a.text === "string", message);
    for (const field of [
      "width",
      "height",
      "radius",
      "borderRadius",
      "fontSize",
      "strokeWidth",
    ])
      if (a[field] != null)
        check(Number.isFinite(a[field]) && a[field] >= 0, message);
    let prev = -Infinity;
    check(Array.isArray(a.keyframes ?? []), message);
    for (const f of [a, ...(a.keyframes ?? [])]) {
      if (f !== a) {
        check(Number.isFinite(f.t) && f.t > prev, message);
        prev = f.t;
      }
      check(!f.ease || Object.hasOwn(eases, f.ease), message);
      for (const k of [
        "x",
        "y",
        "rotation",
        "scale",
        "scaleX",
        "scaleY",
        "opacity",
      ])
        if (f[k] != null)
          check(
            Number.isFinite(f[k]) &&
              (k !== "opacity" || (f[k] >= 0 && f[k] <= 1)),
            message,
          );
    }
  }
  check(
    d.tracks.filter((a) => a.type === "audio").length <= 1,
    "오디오 트랙은 한 개까지 지원합니다",
  );
  return d;
}

// ---------------------------------------------------------------- params

const ROOT_FIELDS = ["title", "width", "height", "fps", "duration", "background"];
const isObject = (v) => !!v && typeof v === "object" && !Array.isArray(v);
const paramKey = (id) => (id.startsWith("params.") ? id.slice(7) : id);
const declared = (d) => (sdk ? sdk.normalize(d.controls) : []);

/** Replaces { "param": "key" } inside tracks with the current parameter value. */
function resolve(d) {
  if (!isObject(d) || !Array.isArray(d.tracks))
    throw Error("version, tracks, background 확인");
  const params = {};
  const known = declared(d);
  for (const c of known.length ? known : Array.isArray(d.controls) ? d.controls : [])
    if (c?.default !== undefined && typeof c.id === "string" && !ROOT_FIELDS.includes(c.id))
      params[paramKey(c.id)] = c.default;
  Object.assign(params, isObject(d.params) ? d.params : {});
  const fill = (value, key) => {
    if (Array.isArray(value)) return value.map((v) => fill(v));
    if (!isObject(value)) return value;
    if (typeof value.param === "string") {
      const name = paramKey(value.param);
      if (!Object.hasOwn(params, name)) throw Error("params 확인 · " + name);
      let found = params[name];
      if (Array.isArray(found)) found = found[value.index ?? 0];
      return key === "opacity" && typeof found === "boolean" ? Number(found) : found;
    }
    return Object.fromEntries(
      Object.entries(value).map(([k, v]) => [k, fill(v, k)]),
    );
  };
  return { ...d, params, tracks: d.tracks.map((a) => fill(a)) };
}
function controlValues() {
  return Object.fromEntries(
    specs
      .filter((s) => s.type !== "action")
      .map((s) => [
        s.id,
        ROOT_FIELDS.includes(s.id) ? doc[s.id] : doc.params[paramKey(s.id)],
      ]),
  );
}
function mountControls() {
  if (!sdk) return;
  const next = declared(raw);
  if (tray && JSON.stringify(next) === JSON.stringify(specs))
    return tray.setValues(controlValues());
  specs = next;
  if (tray) return tray.update(specs, controlValues());
  tray = sdk.mount($("#controls"), {
    specs,
    values: controlValues(),
    title: "조절",
    collapsed: innerWidth < 640,
    onChange: (id, value) => tweak({ [id]: value }),
    onReset: resetControls,
    onAction: run(act),
  });
}
/** Controls without a declared default keep their value, the SDK would invent one. */
function resetControls(defaults) {
  const list = Array.isArray(raw.controls) ? raw.controls : raw.controls.controls;
  tweak(
    Object.fromEntries(
      Object.entries(defaults).filter(([id]) =>
        list.some((c) => c?.id?.trim?.() === id && c.default !== undefined),
      ),
    ),
  );
  tray.setValues(controlValues());
}
/** Applies control values to the preview now and to the file shortly after. */
function tweak(values) {
  // Never replace a broken file with the older composition still on screen.
  if (broken) return tray.setValues(controlValues());
  const next = structuredClone(raw);
  for (const [id, value] of Object.entries(values)) {
    if (ROOT_FIELDS.includes(id))
      next[id] = typeof raw[id] === "number" ? Number(value) : value;
    else {
      if (!isObject(next.params)) next.params = {};
      next.params[paramKey(id)] = value;
    }
  }
  try {
    show(next, validate(resolve(next)));
  } catch (e) {
    tray.setValues(controlValues());
    return statusText(e.message);
  }
  dirty = true;
  clearTimeout(timer);
  timer = setTimeout(run(save), 400);
}
const act = (id) => {
  if (id === "capture") return capture();
  if (id === "export_mp4") return task ? cancelExport() : exportMp4();
  if (id === "play") return toggle();
  throw Error("알 수 없는 동작 · " + id);
};

// ---------------------------------------------------------------- media

function loadAudio() {
  const a = sound();
  if (a?.filePath === audioPath) return syncAudio();
  audioPlayer?.pause();
  audioPlayer = null;
  audioPath = a?.filePath;
  if (!a) return;
  const wanted = audioPath,
    space = context.spaceDir;
  const current = () => wanted === audioPath && space === context.spaceDir;
  run(async () => {
    let dataBase64;
    try {
      ({ dataBase64 } = await panel.action("read_audio", { filePath: wanted }));
    } catch (e) {
      if (!current()) return;
      audioPath = undefined; // the next document change tries again
      throw e;
    }
    if (!current()) return;
    const bytes = Uint8Array.from(atob(dataBase64), (c) => c.charCodeAt(0));
    const url = URL.createObjectURL(new Blob([bytes]));
    const player = (audioPlayer = new Audio(url));
    player.onloadedmetadata = () => {
      URL.revokeObjectURL(url);
      syncAudio();
    };
    player.onerror = () => {
      URL.revokeObjectURL(url);
      if (current()) error(Error("오디오 미리보기 실패"));
    };
  })();
}
function loadImages() {
  const cache = images;
  for (const { artifactId: id } of doc.tracks.filter((a) => a.type === "image")) {
    if (cache.has(id)) continue;
    const img = new Image();
    cache.set(id, img);
    img.onload = () => {
      if (cache === images) paint();
    };
    img.onerror = () => {
      cache.delete(id); // the next document change tries again
      if (cache === images) error(Error("이미지를 열 수 없습니다 · " + id));
    };
    img.src =
      context.selection?.find((a) => a.id === id)?.mediaUrl ||
      context.urls.mediaBaseUrl +
        "/" +
        encodeURIComponent(id) +
        "?space=" +
        encodeURIComponent(context.spaceDir);
  }
}
function syncAudio() {
  const a = sound(),
    player = audioPlayer;
  if (!a || !player?.readyState) return;
  if (!playing || t < a.start || t >= a.end || t - a.start >= player.duration) {
    player.pause();
    return;
  }
  player.volume = a.volume ?? 1;
  if (Math.abs(player.currentTime - (t - a.start)) > 0.075)
    player.currentTime = t - a.start;
  if (player.paused) player.play().catch(() => {});
}

// ---------------------------------------------------------------- document

function reveal() {
  const on = booted && !!doc;
  $("#hint").hidden = !booted || on;
  canvas.hidden = $("#strip").hidden = $("#title").hidden = !on;
}
function show(nextRaw, next) {
  raw = nextRaw;
  doc = next;
  t = Math.min(t, doc.duration);
  if (canvas.width !== doc.width) canvas.width = doc.width;
  if (canvas.height !== doc.height) canvas.height = doc.height;
  $("#title").textContent = $("#title").title = doc.title || path;
  statusText();
  reveal();
  layout();
  loadImages();
  loadAudio();
  paint();
  report();
}
/** The file wins over unsaved control values. */
function receive(snap) {
  if (snap.path === path && (snap.revision === revision || snap.content === writing))
    return;
  epoch++;
  clearTimeout(timer);
  dirty = false;
  if (snap.path !== path) {
    pause();
    raw = doc = undefined;
    t = 0;
  }
  path = snap.path;
  revision = snap.revision;
  try {
    const next = JSON.parse(snap.content);
    show(next, validate(resolve(next)));
    mountControls();
    broken = false;
  } catch (e) {
    broken = true;
    if (!doc) tray?.update((specs = []));
    reveal();
    error(e); // the last valid composition stays on screen
  }
}
async function save() {
  clearTimeout(timer);
  if (!dirty || writing) return; // a running write saves again when it ends
  const token = epoch;
  dirty = false;
  writing = JSON.stringify(raw, null, 2);
  try {
    const snap = await panel.docWrite(path, writing, revision);
    if (token === epoch) revision = snap.revision;
  } catch (e) {
    if (token !== epoch) return;
    writing = undefined;
    const snap = await panel.docRead(path);
    if (token !== epoch) return;
    if (!snap || snap.revision === revision) throw e;
    receive(snap);
  } finally {
    writing = undefined;
    if (dirty) timer = setTimeout(run(save), 0);
  }
}
async function settle() {
  while (dirty || writing) {
    await save();
    if (writing) await new Promise((done) => setTimeout(done, 30));
  }
}
/** The requested document, then motion.json, then the one written last. */
async function openDoc(name) {
  const token = epoch;
  const paths = (await panel.docList()).filter((p) => p.endsWith(".json"));
  const wanted = [name, "motion.json"].find((p) => paths.includes(p));
  const docs = await Promise.all((wanted ? [wanted] : paths).map((p) => panel.docRead(p)));
  if (token !== epoch) return;
  const snap = docs
    .filter(Boolean)
    .sort((a, b) => Date.parse(b.modifiedAt) - Date.parse(a.modifiedAt))[0];
  if (snap) receive(snap);
  else report();
}
async function boot(c) {
  epoch++;
  cancelExport();
  pause();
  clearTimeout(timer); // never write an old Space's document into the new one
  dirty = broken = booted = false;
  raw = doc = revision = selected = undefined;
  path = "motion.json";
  t = 0;
  images = new Map();
  audioPlayer = audioPath = null;
  specs = [];
  tray?.update([]);
  statusText();
  reveal();
  try {
    await openDoc(c.activeDocPath);
  } finally {
    if (context.spaceDir === c.spaceDir) {
      booted = true;
      reveal();
      if (doc) layout();
    }
  }
}
panel.onContext(
  run(async (c) => {
    const changed = context?.spaceDir !== c.spaceDir;
    context = c;
    busy = c.gpuBusy;
    if (changed) await boot(c);
  }),
);
panel.onDocChanged((snap) => {
  if (snap.path === path || (!doc && snap.path.endsWith(".json"))) receive(snap);
});
panel.onOpenDoc(
  run(async ({ path: name }) => {
    if (!name?.endsWith(".json")) return;
    await settle();
    const snap = await panel.docRead(name);
    if (!snap) throw Error("문서를 찾을 수 없습니다 · " + name);
    pause();
    receive(snap);
  }),
);
panel.onLifecycle(({ visible: v, gpuBusy }) => {
  visible = v;
  busy = gpuBusy;
  if (!visible) pause();
});
window.addEventListener("blur", run(save));
window.addEventListener("pagehide", run(save));

// ---------------------------------------------------------------- playback

function timecode(n) {
  const cs = Math.floor(n * 100 + 0.00001),
    pad = (n) => String(n).padStart(2, "0");
  return (
    pad(Math.floor(cs / 6000)) +
    ":" +
    pad(Math.floor(cs / 100) % 60) +
    "." +
    pad(cs % 100)
  );
}
function paint() {
  if (!doc) return;
  renderFrame(ctx, doc, t, images);
  syncAudio();
  $("#time").textContent = timecode(t);
  $("#head").style.left = (100 * t) / doc.duration + "%";
  $("#ruler").setAttribute("aria-valuenow", t.toFixed(2));
}
function setPlaying(on) {
  playing = on;
  document.body.classList.toggle("playing", on);
  $("#play").title = on ? "일시 정지 (Space)" : "재생 (Space)";
  $("#play").setAttribute("aria-label", on ? "일시 정지" : "재생");
}
function pause() {
  setPlaying(false);
  audioPlayer?.pause();
  cancelAnimationFrame(clock);
}
function tick(now) {
  if (!playing) return;
  if (!busy || now - last >= 80) {
    t = (t + (now - last) / 1000) % doc.duration;
    last = now;
    paint();
  }
  clock = requestAnimationFrame(tick);
}
function toggle() {
  if (!doc || !visible) return;
  if (playing) return pause();
  if (t >= doc.duration) t = 0;
  setPlaying(true);
  last = performance.now();
  syncAudio();
  clock = requestAnimationFrame(tick);
}
$("#play").onclick = toggle;
document.addEventListener("keydown", (e) => {
  if (e.code !== "Space" || e.target.closest("#controls, input, textarea")) return;
  e.preventDefault();
  if (!e.repeat) toggle();
});
// Space would also click a focused button on release.
document.addEventListener("keyup", (e) => {
  if (e.code === "Space" && !e.target.closest("#controls")) e.preventDefault();
});

// ---------------------------------------------------------------- timeline

const ICONS = {
  text: "M3 4.5V3h10v1.5M8 3v10M6.5 13h3",
  layer: "M8 2.5 2.5 5.5 8 8.5l5.5-3zM2.5 8.2 8 11.2l5.5-3M2.5 10.8 8 13.8l5.5-3",
  audio: "M2.5 7v2M5 5v6M7.7 2.8v10.4M10.4 5v6M13 7v2",
};
function node(parent, tag, cls = "", text = "") {
  const el = document.createElement(tag);
  el.className = cls;
  el.textContent = text;
  parent.append(el);
  return el;
}
function icon(parent, type) {
  const ns = "http://www.w3.org/2000/svg",
    svg = document.createElementNS(ns, "svg"),
    shape = document.createElementNS(ns, "path");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("aria-hidden", "true");
  shape.setAttribute("d", ICONS[type] || ICONS.layer);
  svg.append(shape);
  parent.append(svg);
}
const STEPS = [0.1, 0.25, 0.5, 1, 2, 3, 5, 10, 15, 30, 60, 120, 300, 600];
function drawRuler() {
  const ruler = $("#ruler");
  ruler.replaceChildren();
  ruler.setAttribute("aria-valuemax", doc.duration);
  const step =
    STEPS.find((s) => (s / doc.duration) * ruler.clientWidth >= 56) || 600;
  const count = Math.floor(doc.duration / step + 1e-6);
  for (let i = 0; i <= count; i++)
    node(ruler, "span", "", +(i * step).toFixed(2) + "s").style.left =
      (100 * i * step) / doc.duration + "%";
  for (let i = 0; i <= count; i++)
    node(ruler, "i").style.left = (100 * i * step) / doc.duration + "%";
}
function layout() {
  drawRuler();
  const rows = $("#rows"),
    top = rows.scrollTop;
  rows.replaceChildren();
  for (const a of doc.tracks) {
    const row = node(rows, "div", "row"),
      label = node(row, "div", "label");
    icon(label, a.type);
    node(label, "span", "", a.name || a.id);
    label.title = a.name || a.id;
    const el = node(node(row, "div", "lane"), "button", "clip");
    icon(el, a.type);
    node(el, "span", "", a.text || a.name || a.shape || a.id);
    el.dataset.id = a.id;
    el.classList.toggle("selected", a.id === selected);
    el.style.left = (100 * a.start) / doc.duration + "%";
    el.style.width = (100 * (a.end - a.start)) / doc.duration + "%";
    for (const k of a.keyframes || [])
      if (k.t >= a.start && k.t <= a.end)
        node(el, "i").style.left =
          `clamp(5px, ${(100 * (k.t - a.start)) / (a.end - a.start)}%, calc(100% - 5px))`;
  }
  rows.scrollTop = top;
}
new ResizeObserver(() => {
  if (doc && !$("#strip").hidden) drawRuler();
}).observe($("#ruler"));

function seek(e) {
  const box = $("#ruler").getBoundingClientRect();
  t = clamp((e.clientX - box.left) / box.width, 0, 1) * doc.duration;
  paint();
}
function select(id) {
  selected = id;
  for (const el of document.querySelectorAll(".clip"))
    el.classList.toggle("selected", el.dataset.id === id);
}
const strip = $("#strip");
strip.addEventListener("pointerdown", (e) => {
  if (!doc || e.button || !e.target.closest("#ruler, .lane")) return;
  const el = e.target.closest(".clip");
  scrub = { x: e.clientX, on: !el };
  strip.setPointerCapture(e.pointerId);
  select(el?.dataset.id);
  if (scrub.on) {
    pause();
    seek(e);
  }
});
strip.addEventListener("pointermove", (e) => {
  if (!scrub) return;
  // A click on a clip selects it, a drag from it scrubs.
  if (!scrub.on && Math.abs(e.clientX - scrub.x) > 3) {
    scrub.on = true;
    pause();
  }
  if (scrub.on) seek(e);
});
strip.addEventListener("lostpointercapture", () => {
  if (scrub?.on) report();
  scrub = null;
});
// Keyboard activation. Pointer clicks were handled on pointerdown.
$("#rows").addEventListener("click", (e) => {
  const el = e.target.closest(".clip");
  if (el && !e.detail) select(el.dataset.id);
});
$("#ruler").addEventListener("keydown", (e) => {
  const step = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1 }[e.key];
  if (!doc || e.altKey || (!step && e.key !== "Home" && e.key !== "End")) return;
  e.preventDefault();
  pause();
  t = step
    ? clamp(t + (step * (e.shiftKey ? 10 : 1)) / doc.fps, 0, doc.duration)
    : e.key === "Home" ? 0 : doc.duration;
  paint();
});

// ---------------------------------------------------------------- capture

function base64(blob) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result.split(",")[1]);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });
}
const png = (c) =>
  new Promise((resolve, reject) =>
    c.toBlob(
      (b) => (b ? resolve(b) : reject(Error("PNG 변환 실패"))),
      "image/png",
    ),
  );
async function ready(d, cache) {
  await Promise.all(
    d.tracks
      .filter((a) => a.type === "image")
      .map((a) => cache.get(a.artifactId).decode()),
  );
  await document.fonts.ready;
}
panel.onSnapshotRequest(
  run(async ({ requestId }) => {
    if (!doc) return;
    await ready(doc, images);
    paint();
    await panel.snapshot(await png(canvas), { requestId, docPath: path, revision });
  }),
);
async function capture() {
  pause();
  await settle();
  await ready(doc, images);
  paint();
  const result = await panel.commit(await png(canvas), {
    stage: "final",
    label: (doc.title || path) + " · " + timecode(t),
    docPath: path,
    docRevision: revision,
    parentIds: doc.tracks
      .filter((a) => a.type === "image")
      .map((a) => a.artifactId),
    uniforms: { ...doc.params, time: t },
  });
  panel.focusArtifact(result.id);
}
const progress = (label, n) => statusText(label + " " + Math.round(n) + "%");
function cancelExport() {
  if (task) {
    task.stop = true;
    if (task.job) run(() => panel.cancel(task.job))();
  }
}
panel.onProgress((event) => {
  if (!task?.encoding) return;
  if (event.stage === "queued" && !task.job) task.job = event.jobId;
  if (task.job === event.jobId) {
    progress("FFmpeg", event.percent || 0);
    if (task.stop) cancelExport();
  }
});
async function exportMp4() {
  if (task || !doc) return;
  pause();
  const job = (task = {});
  const check = () => {
    if (job.stop) throw Error("내보내기 취소됨");
  };
  try {
    progress("준비", 0);
    await settle();
    check();
    const d = structuredClone(doc),
      cache = new Map(images),
      meta = { docPath: path, docRevision: revision },
      a = sound();
    const { width, height, fps } = d,
      totalFrames = Math.ceil(d.duration * fps);
    const info = await panel.action("inspect_space", {});
    if (!info.ffmpegAvailable) throw Error("FFmpeg 경로를 확인하세요");
    await ready(d, cache);
    check();
    const frame = document.createElement("canvas");
    frame.width = width;
    frame.height = height;
    const g = frame.getContext("2d");
    const { exportId } = await panel.action("export_begin", {
      width,
      height,
      fps,
      totalFrames,
      ...meta,
      audioRelPath: a?.filePath,
      start: a?.start,
      end: a?.end,
      volume: a?.volume,
    });
    job.id = exportId;
    for (let i = 0; i < totalFrames; i++) {
      check();
      renderFrame(g, d, i / fps, cache);
      const dataBase64 = await base64(await png(frame));
      check();
      await panel.action("export_push_frames", {
        exportId,
        frames: [{ index: i, dataBase64 }],
      });
      progress("프레임", (100 * (i + 1)) / totalFrames);
    }
    check();
    job.encoding = true;
    progress("FFmpeg", 0);
    const result = await panel.generate(
      "export_mp4",
      d.title || "Motion Timeline",
      { params: { exportId, ...meta, label: d.title } },
    );
    job.id = null;
    if (result.artifactId) panel.focusArtifact(result.artifactId);
    statusText();
  } catch (e) {
    if (job.stop) statusText();
    else throw e;
  } finally {
    if (job.id)
      await panel.action("export_cancel", { exportId: job.id }).catch(() => {});
    task = null;
  }
}
