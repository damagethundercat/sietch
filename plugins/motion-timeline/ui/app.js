"use strict";
const $ = (s) => document.querySelector(s),
  panel = SietchPanel.connect({ timeoutMs: 1800000 }),
  canvas = $("#canvas"),
  ctx = canvas.getContext("2d"),
  editor = $("textarea"),
  drawer = $("#drawer");
let context,
  doc,
  path = "motion.json",
  revision,
  t = 0,
  selected,
  playing = false,
  loop = true,
  visible = true,
  busy = false,
  clock = 0,
  last = 0,
  images = new Map(),
  audioPlayer,
  epoch = 0,
  saving,
  dirty = false,
  timer,
  conflict = false,
  writing,
  task,
  drag;
const clip = () => doc?.tracks.find((a) => a.id === selected);
const sound = () => doc?.tracks.find((a) => a.type === "audio");
const pretty = () => JSON.stringify(doc, null, 2);
const statusText = (text) => {
  $("#status").textContent = $("#status").title = text;
};
function report(errors = []) {
  if (context)
    panel.diagnostics({
      docPath: path,
      ok: !errors.length,
      errors,
      fps: doc?.fps,
      uniforms: {
        time: t,
        duration: doc?.duration || 0,
        trackCount: doc?.tracks.length || 0,
      },
    });
}
function error(e) {
  statusText(e.message);
  $("#issue").textContent = e.message;
  report([e.message]);
  if (!e.toasted && drawer.hidden) panel.toast(e.message, "error");
}
const run =
  (fn) =>
  (...args) =>
    Promise.resolve()
      .then(() => fn(...args))
      .catch(error);
const bind = (id, fn) => ($(id).onclick = run(fn));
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
async function media() {
  const token = epoch;
  audioPlayer?.pause();
  audioPlayer = null;
  const a = sound();
  if (a)
    run(async () => {
      const { dataBase64 } = await panel.action("read_audio", {
        filePath: a.filePath,
      });
      if (token !== epoch || sound() !== a) return;
      const bytes = Uint8Array.from(atob(dataBase64), (c) => c.charCodeAt(0));
      const url = URL.createObjectURL(new Blob([bytes]));
      const player = (audioPlayer = new Audio(url));
      player.onloadedmetadata = () => {
        URL.revokeObjectURL(url);
        syncAudio();
      };
      player.onerror = () => {
        URL.revokeObjectURL(url);
        error(Error("오디오 미리보기 실패"));
      };
    })();
  for (const tr of doc.tracks.filter((a) => a.type === "image")) {
    const id = tr.artifactId;
    if (images.has(id)) continue;
    const img = new Image();
    images.set(id, img);
    img.onload = () => {
      if (token === epoch) paint();
    };
    img.onerror = () => {
      if (token === epoch) error(Error("이미지를 열 수 없습니다 · " + id));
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
function accept(snap) {
  const next = validate(JSON.parse(snap.content));
  pause();
  doc = next;
  revision = snap.revision;
  t = Math.min(t, doc.duration);
  selected = clip()?.id || doc.tracks.at(-1)?.id;
  canvas.width = doc.width;
  canvas.height = doc.height;
  $("#title").textContent = doc.title || path;
  $("#badge").textContent =
    doc.width + " × " + doc.height + " · " + doc.fps + " fps";
  media();
  layout();
  inspect();
  paint();
  report();
}
function showEditor(content, msg = "") {
  drawer.hidden = false;
  editor.value = content;
  $("#issue").textContent = msg;
}
function block(msg) {
  conflict = true;
  clearTimeout(timer);
  pause();
  if (drawer.hidden) showEditor(pretty(), msg);
  else $("#issue").textContent = msg;
  statusText(msg);
}
async function openDoc(name) {
  if (!name.endsWith(".json")) return;
  pause();
  drag = null;
  const token = ++epoch;
  clearTimeout(timer);
  dirty = conflict = false;
  revision = undefined;
  path = name;
  drawer.hidden = true;
  let snap = await panel.docRead(path);
  if (token !== epoch) return;
  if (!snap && path === "motion.json") {
    const info = await panel.action("inspect_space", {});
    if (token !== epoch) return;
    snap = await panel.docRead(path);
    if (token !== epoch) return;
    if (!snap)
      snap = await panel.docWrite(
        path,
        JSON.stringify(starter(info.defaultFps || 30), null, 2),
      );
  }
  if (token !== epoch) return;
  if (!snap) throw Error("문서를 찾을 수 없습니다");
  receive(snap);
}
function receive(snap) {
  if (
    snap.path !== path ||
    snap.revision === revision ||
    snap.content === writing
  )
    return;
  if (dirty || (saving && writing) || !drawer.hidden || drag) {
    block("외부 변경 감지 · 초안을 복사한 뒤 다시 읽어 병합하세요");
    return;
  }
  try {
    accept(snap);
    statusText("불러옴");
  } catch (e) {
    pause();
    doc = null;
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    revision = snap.revision;
    showEditor(snap.content);
    error(e);
  }
}
async function save() {
  clearTimeout(timer);
  if (saving) await saving;
  if (conflict) {
    block("외부 변경 확인 필요 · 초안을 복사한 뒤 다시 읽어 병합하세요");
    throw Error("외부 변경 확인 필요");
  }
  if (!dirty) return;
  const token = epoch;
  saving = (async () => {
    while (dirty && !conflict && token === epoch) {
      dirty = false;
      writing = pretty();
      try {
        const snap = await panel.docWrite(path, writing, revision);
        if (token === epoch) {
          revision = snap.revision;
          statusText("저장됨");
        }
      } catch (e) {
        if (token === epoch) {
          dirty = true;
          block("저장 실패 · 초안을 복사한 뒤 다시 읽어 병합하세요");
        }
        throw e;
      } finally {
        writing = undefined;
      }
    }
  })();
  try {
    await saving;
  } finally {
    saving = null;
  }
}
function edit() {
  dirty = true;
  clearTimeout(timer);
  timer = setTimeout(run(save), 300);
  paint();
  report();
  statusText("편집 중");
}
panel.onContext(
  run(async (c) => {
    const changed = context?.spaceDir !== c.spaceDir;
    context = c;
    busy = c.gpuBusy;
    if (changed) {
      if (task) cancelExport();
      images = new Map();
      doc = null;
      t = 0;
      ctx.clearRect(0, 0, canvas.width, canvas.height);
      await openDoc(c.activeDocPath || "motion.json");
    }
  }),
);
panel.onDocChanged(receive);
panel.onOpenDoc(
  run(async ({ path }) => {
    if (!drawer.hidden) throw Error("JSON 편집을 먼저 마치세요");
    await save();
    await openDoc(path);
  }),
);
panel.onLifecycle(({ visible: v, gpuBusy }) => {
  visible = v;
  busy = gpuBusy;
  if (!visible) pause();
});
bind("#json", async () => {
  await save();
  pause();
  showEditor(pretty());
});
bind("#reload", () => openDoc(path));
bind("#close", () => {
  if (!doc || conflict) return;
  drawer.hidden = true;
});
bind("#apply", async () => {
  if (conflict) throw Error("초안을 복사한 뒤 다시 읽어 병합하세요");
  accept({ content: editor.value, revision });
  drawer.hidden = true;
  edit();
  await save();
});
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
  $("#time").textContent = timecode(t) + " / " + timecode(doc.duration);
  const frac = t / doc.duration;
  $("#head").style.left =
    "calc(var(--rail) + (100% - var(--rail)) * " + frac + ")";
}
function pause() {
  playing = false;
  audioPlayer?.pause();
  $("#play").textContent = "▶";
  cancelAnimationFrame(clock);
}
function tick(now) {
  if (!playing) return;
  if (!busy || now - last >= 80) {
    t += (now - last) / 1000;
    last = now;
    if (t >= doc.duration) {
      if (loop) t %= doc.duration;
      else {
        t = doc.duration;
        pause();
      }
    }
    paint();
  }
  if (playing) clock = requestAnimationFrame(tick);
}
function toggle() {
  if (!doc || !visible) return;
  if (playing) return pause();
  if (t >= doc.duration) t = 0;
  playing = true;
  $("#play").textContent = "Ⅱ";
  last = performance.now();
  syncAudio();
  clock = requestAnimationFrame(tick);
}
bind("#play", toggle);
bind("#home", () => {
  pause();
  t = 0;
  paint();
});
bind("#loop", () =>
  $("#loop").setAttribute("aria-pressed", String((loop = !loop))),
);
document.addEventListener("keydown", (e) => {
  if (
    e.code === "Space" &&
    !e.target.matches("input,textarea") &&
    drawer.hidden
  ) {
    e.preventDefault();
    if (!e.repeat) toggle();
  }
});
function node(parent, tag, cls, text = "") {
  const el = document.createElement(tag);
  el.className = cls;
  el.textContent = text;
  parent.append(el);
  return el;
}
function position(el, a) {
  el.style.left = (100 * a.start) / doc.duration + "%";
  el.style.width = (100 * (a.end - a.start)) / doc.duration + "%";
  el.classList.toggle("selected", a.id === selected);
}
function layout() {
  const ruler = $("#ruler"),
    rows = $("#rows");
  ruler.replaceChildren();
  rows.replaceChildren();
  const count = Math.min(10, Math.max(2, Math.floor(ruler.clientWidth / 55)));
  for (let i = 0; i <= count; i++) {
    const mark = node(
      ruler,
      "span",
      "",
      +((doc.duration * i) / count).toFixed(2) + "s",
    );
    mark.style.left = (100 * i) / count + "%";
    if (i === count) mark.style.transform = "translateX(-100%)";
  }
  for (const a of doc.tracks) {
    const row = node(rows, "div", "row");
    node(row, "div", "label", a.name || a.type);
    const lane = node(row, "div", "lane"),
      el = node(lane, "button", "clip");
    el.dataset.id = a.id;
    node(el, "i", "start");
    node(el, "span", "", a.text || a.shape || a.name || a.type);
    node(el, "i", "end");
    position(el, a);
  }
  $("#head").style.height =
    Math.max(
      $("#timeline").clientHeight,
      rows.offsetHeight + ruler.offsetHeight,
    ) + "px";
}
new ResizeObserver(() => {
  if (doc && !drag) layout();
}).observe($("#timeline"));
function retime(a, src, mode, delta) {
  const min = Math.min(1 / doc.fps, src.end - src.start);
  if (mode === "start") a.start = clamp(src.start + delta, 0, src.end - min);
  else if (mode === "end")
    a.end = clamp(src.end + delta, src.start + min, doc.duration);
  else {
    const shift = clamp(delta, -src.start, doc.duration - src.end);
    a.start = src.start + shift;
    a.end = Math.min(doc.duration, src.end + shift);
    if (src.keyframes)
      a.keyframes = src.keyframes.map((k) => ({ ...k, t: k.t + shift }));
  }
}
const timeline = $("#timeline");
timeline.onpointerdown = (e) => {
  if (!doc || e.button !== 0 || e.target.closest(".label")) return;
  pause();
  timeline.setPointerCapture(e.pointerId);
  const el = e.target.closest(".clip");
  if (el) {
    selected = el.dataset.id;
    drag = {
      x: e.clientX,
      el,
      src: structuredClone(clip()),
      mode: e.target.tagName === "I" ? e.target.className : "move",
    };
    for (const b of document.querySelectorAll(".clip"))
      b.classList.toggle("selected", b === el);
    inspect();
  } else {
    drag = {};
    timeline.onpointermove(e);
  }
};
timeline.onpointermove = (e) => {
  if (!drag) return;
  const rect = $("#ruler").getBoundingClientRect();
  if (drag.el) {
    retime(
      clip(),
      drag.src,
      drag.mode,
      ((e.clientX - drag.x) / rect.width) * doc.duration,
    );
    position(drag.el, clip());
    drag.changed = true;
  } else t = clamp((e.clientX - rect.left) / rect.width, 0, 1) * doc.duration;
  paint();
};
timeline.onlostpointercapture = () => {
  if (drag?.changed) edit();
  drag = null;
  inspect();
  report();
};
function inspect() {
  const box = $("#inspector"),
    a = clip();
  box.replaceChildren();
  if (!a) {
    box.textContent = "편집할 클립을 선택하세요";
    return;
  }
  function input(label, type, value, change, min, max) {
    const wrap = node(box, "label", "", label),
      el = node(wrap, "input", "");
    el.type = type;
    el.value = value;
    if (type === "number") {
      el.step = "any";
      el.min = min;
      el.max = max;
    }
    el.oninput = () => {
      if (!el.validity.valid || (type === "number" && !el.value)) return;
      change(type === "number" ? el.valueAsNumber : el.value);
      layout();
      edit();
    };
    el.onchange = () => {
      if (type === "number" && !el.validity.valid) inspect();
    };
  }
  if (a.type === "text") input("내용", "text", a.text, (v) => (a.text = v));
  if (["text", "shape"].includes(a.type))
    input("색", "color", a.color || "#ffffff", (v) => (a.color = v));
  for (const k of ["start", "end"])
    input(
      k === "start" ? "시작" : "끝",
      "number",
      +a[k].toFixed(3),
      (v) => retime(a, a, k, v - a[k]),
      0,
      doc.duration,
    );
  if (a.type === "audio")
    input("음량", "number", a.volume ?? 1, (v) => (a.volume = v), 0, 1);
  else {
    const state = evaluateTrack(a, t);
    for (const key of ["opacity", "scale"]) {
      input(
        key === "opacity" ? "불투명" : "배율",
        "number",
        +state[key].toFixed(3),
        (v) => {
          pause();
          const at = clamp(t, a.start, a.end);
          const keys = (a.keyframes ??= []);
          let frame = keys.find((k) => Math.abs(k.t - at) < 0.00001);
          if (!frame) {
            frame = { t: at };
            keys.push(frame);
            keys.sort((x, y) => x.t - y.t);
          }
          frame[key] = v;
        },
        0,
        key === "opacity" ? 1 : 100,
      );
    }
    for (const [ease, label] of Object.entries({
      linear: "선형",
      easeIn: "가속",
      easeOut: "감속",
      easeInOut: "완급",
      spring: "탄성",
    })) {
      const b = node(box, "button", "", label);
      b.setAttribute(
        "aria-pressed",
        String((a.keyframes?.[0]?.ease || a.ease || "linear") === ease),
      );
      b.onclick = () => {
        a.ease = ease;
        for (const k of a.keyframes || []) k.ease = ease;
        edit();
        inspect();
      };
    }
  }
  node(box, "button", "", "삭제").onclick = () => {
    doc.tracks.splice(doc.tracks.indexOf(a), 1);
    selected = null;
    if (a.type === "audio") media();
    layout();
    inspect();
    edit();
  };
}
function add(type, props) {
  pause();
  if (t >= doc.duration) t = 0;
  const a = {
    id: crypto.randomUUID(),
    type,
    start: t,
    end: doc.duration,
    ...props,
  };
  if (type !== "audio") {
    const first = {
      t,
      x: doc.width / 2,
      y: doc.height / 2,
      scale: 0.85,
      opacity: 0.4,
      ease: "easeOut",
    };
    a.keyframes = [
      first,
      { t: Math.min(t + 0.45, a.end), scale: 1, opacity: 1 },
    ];
  }
  doc.tracks.push(a);
  selected = a.id;
  media();
  layout();
  inspect();
  edit();
  timeline.scrollTop = timeline.scrollHeight;
}
bind("#text", () =>
  add("text", {
    name: "텍스트",
    text: "Title",
    fontSize: 84,
    color: "#f4f4f5",
  }),
);
bind("#shape", () =>
  add("shape", {
    name: "도형",
    shape: "pill",
    width: 260,
    height: 80,
    color: "#b8b8c0",
  }),
);
bind("#image", () => {
  const a = context.selection.find((s) => s.mediaKind === "image");
  if (!a) throw Error("캔버스에서 이미지를 선택하세요");
  add("image", {
    name: a.label || "이미지",
    artifactId: a.id,
    width: doc.width * 0.6,
    height: doc.height * 0.6,
    fit: "contain",
  });
});
function base64(blob) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result.split(",")[1]);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });
}
bind("#audio", () => {
  if (sound()) throw Error("기존 오디오를 먼저 삭제하세요");
  $("#file").click();
});
$("#file").onchange = run(async (e) => {
  const f = e.target.files[0];
  e.target.value = "";
  if (!f) return;
  if (f.size > 32 * 1024 * 1024) throw Error("오디오 최대 32 MiB");
  const current = doc;
  const { filePath } = await panel.action("import_audio", {
    audioBase64: await base64(f),
    audioExt: f.name.split(".").pop(),
  });
  if (current === doc && !sound())
    add("audio", { name: f.name, filePath, volume: 1 });
});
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
    if (!doc) throw Error("문서를 확인하세요");
    await ready(doc, images);
    paint();
    await panel.snapshot(await png(canvas), {
      requestId,
      docPath: path,
      revision,
    });
  }),
);
bind("#png", async () => {
  pause();
  await save();
  await ready(doc, images);
  paint();
  const result = await panel.commit(await png(canvas), {
    stage: "final",
    label: doc.title + " · " + timecode(t),
    docPath: path,
    docRevision: revision,
    parentIds: doc.tracks
      .filter((a) => a.type === "image")
      .map((a) => a.artifactId),
    uniforms: { time: t },
  });
  panel.focusArtifact(result.id);
});
function progress(label, n) {
  $("#phase").textContent = label + " · " + Math.round(n) + "%";
  $("progress").value = n;
}
function cancelExport() {
  if (task) {
    task.stop = true;
    if (task.job) run(() => panel.cancel(task.job))();
  }
}
bind("#cancel", cancelExport);
panel.onProgress((event) => {
  if (!task?.encoding) return;
  if (event.stage === "queued" && !task.job) task.job = event.jobId;
  if (task.job === event.jobId) {
    progress("FFmpeg", event.percent || 0);
    if (task.stop) cancelExport();
  }
});
bind("#mp4", async () => {
  if (task || !doc) return;
  pause();
  const job = (task = {});
  $("#progress").hidden = false;
  $("#mp4").disabled = true;
  const check = () => {
    if (job.stop) throw Error("내보내기 취소됨");
  };
  try {
    progress("준비", 0);
    await save();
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
    statusText("MP4 완료");
  } catch (e) {
    if (job.stop) statusText("취소됨");
    else throw e;
  } finally {
    if (job.id)
      await panel.action("export_cancel", { exportId: job.id }).catch(() => {});
    task = null;
    $("#progress").hidden = true;
    $("#mp4").disabled = false;
  }
});
