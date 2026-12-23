"use strict";
(() => {
  const $ = (id) => document.getElementById(id);
  const { parseUniforms, createAudio, createEngine } = window.ShaderLab;
  const PLUGIN_ID = "shader-lab";
  const CONTROLS_DOC = "controls.json";
  // Document paths are relative to <space>/docs/shader-lab/.
  const isShader = (path) => /\.(glsl|frag)$/i.test(path) && !path.startsWith("backup/");
  // Shows the selected Canvas media while the agent has no document.
  const PASSTHROUGH = `#version 300 es
precision highp float;
uniform sampler2D uSource;
in vec2 vUv;
out vec4 fragColor;
void main() { fragColor = vec4(texture(uSource, vUv).rgb, 1.0); }`;

  const panel = window.SietchPanel.connect({ timeoutMs: 60000 });
  const sdk = window.SietchPanel.controls;
  let context = null;

  /** Fire-and-forget host messages throw before the first context. */
  const tell = (method, ...args) => {
    if (!context) return;
    try {
      panel[method](...args);
    } catch (e) {
      console.warn(method, e.message);
    }
  };
  const fail = (prefix, e) => {
    console.warn(prefix, e);
    if (!e.toasted) tell("toast", `${prefix}: ${e.message}`, "error");
  };

  // Space boots, source changes and document updates run strictly in order.
  let queue = Promise.resolve();
  const enqueue = (task) => (queue = queue.then(task).catch((e) => fail("Shader Lab", e)));

  // -------------------------------------------------------------- engine

  const audio = createAudio();
  const engine = createEngine($("view"), { onLost, onRestored });
  const pointer = [0.5, 0.5, 0, 0];
  let values = {}; // control values by id
  let uniforms = {}; // the same values as GLSL numbers

  const inputs = () => ({
    values: uniforms, pointer,
    audio: audio.levels,
    beat: audio.beat,
    lfo: audio.lfo.values,
    lfoOut: audio.lfo.out,
    busy: gpuBusy,
  });

  let visible = true;
  let gpuBusy = false;
  let paused = false;
  let raf = 0;
  let last = 0;
  let fps;
  let counted = 0;
  let countedSince = 0;
  let dirtyFrame = false; // redraw once while the picture stands still

  const running = () => !!live && (!!live.path || source.kind !== "none");
  // A recording needs frames even when nothing moves.
  const still = () => !recording && (paused || (!live.path && source.kind === "image"));

  function schedule() {
    cancelAnimationFrame(raf);
    raf = 0;
    if (visible && booted && running()) raf = requestAnimationFrame(tick);
  }
  function tick(now) {
    raf = requestAnimationFrame(tick);
    const elapsed = now - last;
    // About 15 fps while a local model needs the GPU, about 60 on fast displays.
    if (elapsed < (gpuBusy ? 60 : 12)) return;
    last = now;
    const dt = Math.min(Math.max(elapsed, 0), 100) / 1000;
    if (still()) {
      fps = undefined;
      if (dirtyFrame && engine.step(0, inputs())) {
        engine.present();
        dirtyFrame = false;
      }
      return;
    }
    audio.update(dt);
    pointer[3] *= Math.exp(-dt * 8);
    if (engine.step(dt, inputs())) engine.present();
    counted++;
    if (now - countedSince >= 500) {
      fps = (counted * 1000) / (now - countedSince);
      counted = 0;
      countedSince = now;
    }
  }
  function restartClock() {
    last = countedSince = performance.now();
    counted = 0;
    fps = undefined;
    dirtyFrame = true;
    schedule();
  }
  function setLifecycle(nextVisible, nextBusy) {
    if (nextVisible === visible && nextBusy === gpuBusy) return;
    const shown = nextVisible !== visible;
    visible = nextVisible;
    gpuBusy = nextBusy;
    if (shown) {
      if (!visible) recording?.cancel("패널이 가려져 녹화를 중단했습니다");
      audio.setVisible(visible);
      syncVideo();
    }
    restartClock();
  }

  // -------------------------------------------------------------- view

  let booted = false; // keeps the hint from flashing while a Space loads

  function ready() {
    $("commit").disabled = $("record").disabled = !engine?.ready || !context?.urls;
  }
  function show() {
    const on = running();
    $("view").hidden = !booted || !on;
    $("actions").hidden = !booted || !on;
    $("hint").hidden = !booted || on;
    ready();
    restartClock();
  }
  function showErrors() {
    $("error").hidden = !errors.length;
    $("error").textContent = errors.length ? `셰이더 오류 · ${errors[0]}` : "";
    $("error").title = errors.join("\n");
    report();
  }
  function report() {
    tell("diagnostics", {
      docPath: doc?.path,
      ok: !errors.length,
      errors,
      fps: fps && Math.round(fps * 10) / 10,
      uniforms: { ...values },
    });
  }
  setInterval(() => visible && live?.path && report(), 3000);

  // -------------------------------------------------------------- controls

  // Per Space and document: { [docPath]: { [id]: { value, base } } }. A user value
  // lasts until the agent declares another default for that control.
  let saved = {};
  let savedLoaded = false;
  let persistTimer = 0;

  function persist() {
    if (!savedLoaded) return;
    clearTimeout(persistTimer);
    persistTimer = setTimeout(flushSaved, 300);
  }
  function flushSaved() {
    if (!persistTimer) return;
    clearTimeout(persistTimer);
    persistTimer = 0;
    panel.storageSet("controls", saved, "space").catch((e) => console.warn("Controls not saved:", e.message));
  }
  window.addEventListener("blur", flushSaved);
  window.addEventListener("pagehide", flushSaved);

  let declared = null; // controls.json, or null to use the shader annotations
  let controlsError = "";
  let shaderErrors = [];
  let errors = [];
  let specs = []; // shown in the tray
  let bound = []; // every spec that carries a value
  let tray = null;
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  const mine = () => (saved[live?.path] ??= {});

  /** Colours become 0..1 RGB, toggles 0 or 1, options their number or index. */
  function toUniform(spec, value) {
    if (spec.type === "color") return [1, 3, 5].map((i) => parseInt(value.slice(i, i + 2), 16) / 255);
    if (spec.type === "toggle") return value ? 1 : 0;
    if (spec.type === "select") {
      const n = value.trim() === "" ? NaN : Number(value);
      return Number.isFinite(n) ? n : spec.options.findIndex((o) => o.value === value);
    }
    return value;
  }
  function resolveValues() {
    values = {};
    uniforms = {};
    const kept = live?.path ? saved[live.path] || {} : {};
    for (const spec of bound) {
      const entry = kept[spec.id];
      const value = entry && same(entry.base, spec.default) ? entry.value : spec.default;
      values[spec.id] = value;
      uniforms[spec.id] = toUniform(spec, value);
    }
    audio.lfo.hz = Math.min(20, Math.max(0, Number(values.lfoHz ?? 0.25) || 0));
    audio.lfo.wave = ["sin", "tri", "saw"].includes(values.lfoWave) ? values.lfoWave : "sin";
    dirtyFrame = true;
  }
  function applyControls() {
    const text = live?.path ? live.text : "";
    const pragmas = sdk ? sdk.parseShaderPragmas(text) : [];
    const next = !live?.path ? [] : declared && sdk ? sdk.normalize(declared) : pragmas;
    const legacy = parseUniforms(text).map((s) => ({ id: s.name, type: "range", min: s.min, max: s.max, default: s.initial }));
    // Later entries win, so controls.json overrides annotations of the same uniform.
    bound = [...new Map([...legacy, ...pragmas, ...next].map((s) => [s.id, s])).values()]
      .filter((s) => s.type !== "action");
    resolveValues();
    if (!sdk) return;
    if (tray && same(next, specs)) tray.setValues(values);
    else if (tray) tray.update(next, values);
    else
      tray = sdk.mount($("controls"), {
        specs: next, values, title: "조절", collapsed: innerWidth < 640,
        onChange: setValue, onAction: act, onReset: resetValues,
      });
    specs = next;
  }
  function setValue(id, value) {
    const spec = bound.find((s) => s.id === id);
    if (!spec) return;
    mine()[id] = { value, base: spec.default };
    resolveValues();
    persist();
  }
  function resetValues() {
    delete saved[live?.path];
    resolveValues();
    persist();
  }
  /** Action controls with these ids work without any shader code. */
  function act(id) {
    const task = {
      reset: () => engine.reset(),
      pause: () => setPaused(!paused),
      capture: commitFrame,
      record: toggleRecording,
      capture_video: toggleRecording,
      fullscreen: toggleFullscreen,
      beat: () => audio.hit(),
      mic: () => audio.toggleMic(),
      audio: () => (audio.hasFile ? audio.togglePlay() : pickAudio()),
      audioFile: pickAudio,
    }[id];
    if (!task) return console.warn("Unknown action:", id);
    Promise.resolve().then(task).catch((e) => fail("실행 실패", e));
    dirtyFrame = true;
  }
  function pickAudio() {
    const input = Object.assign(document.createElement("input"), { type: "file", accept: "audio/*" });
    input.onchange = () => input.files[0] && audio.loadFile(input.files[0]).catch((e) => fail("오디오", e));
    input.click();
  }
  function setPaused(next) {
    paused = next;
    syncVideo();
    restartClock();
  }
  async function loadControls() {
    declared = null;
    controlsError = "";
    const file = await panel.docRead(CONTROLS_DOC);
    if (!file) return;
    try {
      declared = JSON.parse(file.content);
    } catch (e) {
      controlsError = `${CONTROLS_DOC}: ${e.message}`;
    }
  }

  // -------------------------------------------------------------- document

  let doc = null; // newest document on disk: { path, content, revision }
  let live = null; // running program: { text, path, revision }, without path for the passthrough
  let good = null; // the document that ran before it, for GPU crash recovery
  let swappedAt = 0;

  function refresh() {
    errors = [...shaderErrors, ...(controlsError ? [controlsError] : [])];
    applyControls();
    showErrors();
    show();
  }
  /** After an error the previous program keeps rendering. */
  function run(next) {
    const result = engine.compile(next.text);
    if (result.lost) {
      wanted = next; // onRestored compiles it
      return false;
    }
    shaderErrors = result.errors;
    if (!result.ok) return false;
    if (live?.path) good = live;
    live = next;
    swappedAt = performance.now();
    return true;
  }
  function adopt(next) {
    if (doc?.path === next.path && doc.revision === next.revision) return;
    doc = next;
    run({ text: next.content, path: next.path, revision: next.revision });
    refresh();
  }

  let suspect = false;
  let wanted = null;
  function onLost() {
    recording?.cancel("GPU 컨텍스트를 잃어 녹화를 중단했습니다");
    // A crash right after a swap points at the new shader. Do not run it again.
    suspect = !!live?.path && performance.now() - swappedAt < 8000;
  }
  function onRestored() {
    const base = { text: PASSTHROUGH };
    const next = wanted || (suspect ? good : live) || base;
    const crashed = suspect && !wanted;
    wanted = good = live = null;
    if (!run(next)) {
      const found = shaderErrors;
      run(base);
      shaderErrors = found;
    }
    if (crashed) shaderErrors = ["GPU 드라이버가 이 셰이더를 중단했습니다. 반복문이나 샘플 수를 줄이세요."];
    suspect = false;
    refresh();
  }

  /** The requested document, else the one written last. */
  async function findDocument(path) {
    const paths = (await panel.docList()).filter(isShader);
    if (paths.includes(path)) return panel.docRead(path);
    const docs = (await Promise.all(paths.map((p) => panel.docRead(p)))).filter(Boolean);
    return docs.sort((a, b) => Date.parse(b.modifiedAt) - Date.parse(a.modifiedAt))[0] || null;
  }
  /** Reads the file again so late or reordered change events cannot win. */
  async function documentChanged(path) {
    if (path === CONTROLS_DOC) {
      await loadControls();
      return refresh();
    }
    const next = await panel.docRead(path);
    if (next) adopt(next);
  }

  // -------------------------------------------------------------- source

  let source = { id: null, kind: "none" };
  let sourceKey;
  let sourceToken = 0;

  async function loadImage(url) {
    const image = new Image();
    image.src = url;
    await image.decode();
    const w = image.naturalWidth || 1024, h = image.naturalHeight || 1024;
    const scale = Math.min(1, engine.MAX_SOURCE / Math.max(w, h));
    const c = document.createElement("canvas");
    c.width = Math.max(1, Math.round(w * scale));
    c.height = Math.max(1, Math.round(h * scale));
    const g = c.getContext("2d");
    g.imageSmoothingQuality = "high";
    g.drawImage(image, 0, 0, c.width, c.height);
    return { kind: "image", element: c, width: c.width, height: c.height };
  }
  function loadVideo(url) {
    return new Promise((resolve, reject) => {
      const video = document.createElement("video");
      Object.assign(video, { muted: true, loop: true, playsInline: true, preload: "auto" });
      const timer = setTimeout(() => done(Error("영상 응답 없음")), 15000);
      function done(error) {
        clearTimeout(timer);
        video.onloadeddata = video.onerror = null;
        if (!error && video.videoWidth)
          return resolve({ kind: "video", element: video, width: video.videoWidth, height: video.videoHeight });
        unloadVideo(video);
        reject(error || Error("영상 트랙 없음"));
      }
      video.onloadeddata = () => done();
      video.onerror = () => done(Error("영상을 읽을 수 없음"));
      video.src = url;
    });
  }
  function unloadVideo(video) {
    video.pause();
    video.removeAttribute("src");
    video.load();
  }
  function syncVideo() {
    if (source.kind !== "video") return;
    if (visible && !paused) source.element.play().catch((e) => console.warn("Video:", e.message));
    else source.element.pause();
  }
  const load = (kind, url) => (kind === "video" ? loadVideo(url) : loadImage(url));
  const mediaUrl = (id) =>
    `${context.urls.mediaBaseUrl}/${encodeURIComponent(id)}?space=${encodeURIComponent(context.spaceDir)}`;
  const recipeOf = (artifact) =>
    artifact?.recipe?.metadata?.pluginId === PLUGIN_ID ? artifact.recipe.metadata : null;

  function useSource(next, id) {
    recording?.stop(); // the output may change size, which ends a video stream
    const old = source;
    source = { ...next, id };
    engine.setSource(next.kind === "none" ? null : next);
    if (old.kind === "video") unloadVideo(old.element);
    syncVideo();
    show();
  }
  async function setSource(artifact) {
    const token = ++sourceToken;
    // Clearing the selection does not pull the input out from under a shader.
    if (!artifact && doc && source.kind !== "none") return;
    // Under a document, own captures continue from their original input.
    const recipe = doc && recipeOf(artifact);
    const candidates = [];
    if (recipe && "sourceId" in recipe)
      candidates.push({ id: recipe.sourceId, kind: recipe.sourceKind });
    if (artifact) candidates.push({ id: artifact.id, kind: artifact.mediaKind, url: artifact.mediaUrl });
    else candidates.push({ id: null });
    if (candidates[0].id === sourceKey) return;
    for (const { id, kind, url } of candidates) {
      let next = { kind: "none" };
      if (id !== null) {
        try {
          if (!context.urls) throw Error("미디어 URL 없음");
          next = await load(kind, url || mediaUrl(id));
        } catch (e) {
          console.warn("Source:", id, e.message);
          continue; // the original may have been deleted
        }
      }
      if (token !== sourceToken) {
        if (next.kind === "video") unloadVideo(next.element);
        return;
      }
      sourceKey = candidates[0].id;
      return useSource(next, id);
    }
    if (token !== sourceToken) return;
    tell("toast", "선택한 미디어를 불러오지 못했습니다", "error");
    sourceKey = undefined;
    useSource({ kind: "none" }, null);
  }

  // -------------------------------------------------------------- capture

  /** PNG of the current look. Works while hidden or paused. */
  function capture({ fresh = false } = {}) {
    if (!engine.ready || !running()) return Promise.reject(Error("캡처할 프레임이 없습니다"));
    if (!visible && fresh) {
      // No frames run while hidden, so let feedback and history build up briefly.
      const deadline = performance.now() + 500;
      do {
        engine.step(1 / 60, inputs());
        engine.finish();
      } while (engine.frame < 40 && performance.now() < deadline);
    } else if (still() || !engine.frame) engine.step(0, inputs());
    engine.present(); // same task as toBlob: the drawing buffer is not preserved
    return new Promise((resolve, reject) =>
      engine.canvas.toBlob((blob) => (blob ? resolve(blob) : reject(Error("프레임 캡처 실패"))), "image/png"));
  }

  async function commitFrame() {
    if ($("commit").disabled) return;
    $("commit").disabled = true;
    try {
      const { path, revision } = live;
      const blob = capture();
      const meta = {
        stage: "final",
        filename: "shader-lab.png",
        label: path ? `Shader Lab · ${path.split("/").pop()}` : "Shader Lab",
        method: "shader-lab:capture",
        summary: "Shader Lab WebGL2 frame",
        docPath: path,
        docRevision: revision,
        uniforms: { ...values },
        parentIds: source.id ? [source.id] : [],
        metadata: {
          pluginId: PLUGIN_ID,
          sourceId: source.id,
          sourceKind: source.kind,
          time: Math.round(engine.clock * 1000) / 1000,
        },
      };
      const artifact = await panel.commit(await blob, meta);
      tell("focusArtifact", artifact.id);
    } catch (e) {
      fail("캔버스에 담기 실패", e);
    } finally {
      ready();
    }
  }

  // Seconds per clip. A range control with the id recordSeconds changes it.
  const CLIP_SECONDS = 5;
  const MAX_CLIP_SECONDS = 30;
  const MAX_CLIP_BYTES = 60 * 1024 * 1024; // the host accepts 64 MiB
  // MP4 first: browser WebM recordings have no length or seek index.
  const CLIP_TYPES = [
    "video/mp4;codecs=avc1.640033", "video/mp4;codecs=avc1.42E033", "video/mp4;codecs=avc1",
    "video/webm;codecs=vp9", "video/webm;codecs=vp8", "video/webm",
  ];
  let recording = null; // { stop(), cancel() } while a clip is being captured

  function toggleRecording() {
    if (recording) return recording.stop();
    return recordClip().catch((e) => fail("영상 녹화 실패", e));
  }
  /** Records the canvas in real time and commits the clip. Pressing again ends it early. */
  async function recordClip() {
    if ($("record").disabled || !engine.ready || !running()) throw Error("녹화할 화면이 없습니다");
    if (!visible) throw Error("패널이 보일 때만 녹화할 수 있습니다");
    const type = window.MediaRecorder && CLIP_TYPES.find((t) => MediaRecorder.isTypeSupported(t));
    if (!type) throw Error("이 WebView는 영상 녹화를 지원하지 않습니다");
    const wanted = Number(values.recordSeconds) || CLIP_SECONDS;
    const seconds = Math.min(MAX_CLIP_SECONDS, Math.max(1, wanted));
    const { path, revision } = live;
    const { width, height } = engine.canvas;
    const { spaceDir } = context;
    const origin = { id: source.id, kind: source.kind };
    const time = Math.round(engine.clock * 1000) / 1000;
    const uniformsAtStart = { ...values };

    const stream = engine.canvas.captureStream(30);
    const recorder = new MediaRecorder(stream, {
      mimeType: type,
      videoBitsPerSecond: Math.floor(Math.min(20e6, (MAX_CLIP_BYTES * 8 * 0.9) / seconds)),
    });
    const chunks = [];
    let cancelled = "";
    let began = 0;
    let ended = 0;
    let timer = 0;
    const stop = () => {
      if (recorder.state === "inactive") return;
      ended = performance.now();
      recorder.stop();
    };
    recording = { stop, cancel: (reason) => { cancelled = reason; stop(); } };
    if (paused) setPaused(false);
    else restartClock();
    document.body.classList.add("recording");
    $("record").setAttribute("aria-pressed", "true");
    $("record").title = "녹화 끝내기";
    $("elapsed").hidden = false;
    $("elapsed").textContent = "0.0s";
    try {
      await new Promise((resolve, reject) => {
        recorder.ondataavailable = (e) => e.data.size && chunks.push(e.data);
        recorder.onerror = (e) => reject(e.error || Error("인코더 오류"));
        recorder.onstop = resolve;
        recorder.onstart = () => {
          began = performance.now();
          timer = setInterval(() => {
            const elapsed = (performance.now() - began) / 1000;
            $("elapsed").textContent = `${Math.min(elapsed, seconds).toFixed(1)}s`;
            if (elapsed >= seconds) stop();
          }, 50);
        };
        recorder.start();
      });
    } finally {
      clearInterval(timer);
      stream.getTracks().forEach((track) => track.stop());
      recording = null;
      document.body.classList.remove("recording");
      $("record").setAttribute("aria-pressed", "false");
      $("record").title = "영상 클립 녹화";
      $("elapsed").hidden = true;
      dirtyFrame = true;
    }
    if (cancelled) throw Error(cancelled);
    const blob = new Blob(chunks, { type: type.split(";")[0] });
    if (!began || !blob.size) throw Error("녹화된 프레임이 없습니다");
    if (blob.size > 64 * 1024 * 1024) throw Error("클립이 64 MiB를 넘습니다. 길이를 줄이세요");
    if (context.spaceDir !== spaceDir) throw Error("Space가 바뀌어 클립을 버렸습니다");
    const duration = Math.round(((ended || performance.now()) - began) / 10) / 100;
    const artifact = await panel.commit(blob, {
      stage: "final",
      filename: `shader-lab.${blob.type.split("/")[1]}`,
      label: `Shader Lab · ${path ? `${path.split("/").pop()} · ` : ""}${duration}s`,
      method: "shader-lab:record",
      summary: "Shader Lab WebGL2 clip",
      docPath: path,
      docRevision: revision,
      uniforms: uniformsAtStart,
      parentIds: origin.id ? [origin.id] : [],
      metadata: {
        pluginId: PLUGIN_ID, sourceId: origin.id, sourceKind: origin.kind,
        time, width, height, duration,
      },
    });
    tell("focusArtifact", artifact.id);
  }
  async function toggleFullscreen() {
    try {
      if (document.fullscreenElement) await document.exitFullscreen();
      else await document.documentElement.requestFullscreen();
    } catch (e) {
      fail("전체화면을 열 수 없습니다", e);
    }
  }
  $("commit").onclick = commitFrame;
  $("record").onclick = toggleRecording;
  $("fullscreen").onclick = toggleFullscreen;

  // -------------------------------------------------------------- pointer

  let pointerAt = 0;
  $("view").addEventListener("pointermove", (e) => {
    const box = $("view").getBoundingClientRect();
    const { width, height } = $("view");
    const scale = Math.min(box.width / width, box.height / height); // object-fit: contain
    const x = (e.clientX - box.left - box.width / 2) / (width * scale) + 0.5;
    const y = 0.5 - (e.clientY - box.top - box.height / 2) / (height * scale);
    const nx = Math.min(1, Math.max(0, x)), ny = Math.min(1, Math.max(0, y));
    const dt = Math.max(0.004, (e.timeStamp - pointerAt) / 1000);
    pointerAt = e.timeStamp;
    const speed = Math.min(1, Math.hypot(nx - pointer[0], ny - pointer[1]) / dt / 4);
    pointer[3] = Math.max(pointer[3], speed);
    pointer[0] = nx;
    pointer[1] = ny;
    // Dragging orbits any document that declares these controls.
    if (pointer[2] && (e.movementX || e.movementY))
      for (const [id, delta] of [["uOrbit", e.movementX], ["uTilt", e.movementY]]) {
        const spec = bound.find((s) => s.id === id && s.type === "range");
        if (!spec) continue;
        setValue(id, Math.min(spec.max, Math.max(spec.min, values[id] + delta * 0.006)));
        tray?.setValues({ [id]: values[id] });
      }
  });
  $("view").addEventListener("pointerdown", (e) => {
    if (e.button) return;
    pointer[2] = 1;
    $("view").setPointerCapture(e.pointerId);
  });
  for (const type of ["pointerup", "pointercancel", "lostpointercapture"])
    $("view").addEventListener(type, () => (pointer[2] = 0));

  // -------------------------------------------------------------- host events

  async function start(activeDocPath) {
    doc = good = live = declared = null;
    shaderErrors = [];
    controlsError = "";
    saved = {};
    paused = false;
    run({ text: PASSTHROUGH });
    useSource({ kind: "none" }, null);
    try {
      const state = await panel.storageGet("controls", "space");
      if (state && typeof state === "object" && !Array.isArray(state)) saved = state;
      savedLoaded = true;
    } catch (e) {
      console.warn("Controls not restored:", e.message);
    }
    try {
      await loadControls();
      const found = await findDocument(activeDocPath);
      if (found) return adopt(found);
    } catch (e) {
      console.warn("Documents unavailable:", e.message);
    }
    refresh();
  }

  async function reopen({ path, artifactId }) {
    if (path && isShader(path)) {
      const found = await panel.docRead(path);
      if (!found) throw Error(`${path} 문서가 없습니다`);
      adopt(found);
    }
    const artifact = (context.selection || []).find((a) => a.id === artifactId);
    const recipe = recipeOf(artifact);
    if (!recipe) return;
    await setSource(artifact);
    for (const spec of bound) {
      const value = artifact.recipe.metadata.uniforms?.[spec.id];
      if (value !== undefined && typeof value === typeof spec.default) mine()[spec.id] = { value, base: spec.default };
    }
    applyControls();
    persist();
    if (Number.isFinite(recipe.time)) engine.clock = recipe.time;
    engine.reset();
  }

  let selectedId; // undefined until the first context
  function onContext(next) {
    const boot = context?.spaceDir !== next.spaceDir;
    context = next;
    setLifecycle(visible, !!next.gpuBusy);
    const artifact = (next.selection || []).find((a) => a.mediaKind === "image" || a.mediaKind === "video");
    const id = artifact?.id ?? null;
    if (boot) {
      recording?.cancel("Space가 바뀌어 녹화를 중단했습니다");
      clearTimeout(persistTimer);
      persistTimer = 0;
      savedLoaded = booted = false; // until the new Space is read
      selectedId = sourceKey = undefined;
      show();
      enqueue(() => start(next.activeDocPath));
    }
    if (id !== selectedId) {
      selectedId = id;
      enqueue(() => (id === selectedId ? setSource(artifact) : undefined));
    }
    if (boot)
      enqueue(() => {
        if (context.spaceDir !== next.spaceDir) return;
        booted = true;
        show();
      });
    ready();
  }

  if (!engine) {
    const message = "이 WebView에서 WebGL2를 사용할 수 없습니다";
    $("hint").textContent = message;
    $("hint").hidden = false;
    panel.onContext((next) => {
      context = next;
      tell("diagnostics", { ok: false, errors: [message] });
    });
    return;
  }

  panel.onContext(onContext);
  panel.onLifecycle(({ visible: shown, gpuBusy: busy }) => setLifecycle(!!shown, !!busy));
  panel.onDocChanged((next) => {
    if (next?.path === CONTROLS_DOC || isShader(next?.path || "")) enqueue(() => documentChanged(next.path));
  });
  panel.onOpenDoc((message) => enqueue(() => reopen(message)));
  panel.onSnapshotRequest(async ({ requestId }) => {
    try {
      const { path, revision } = live || {};
      const blob = await capture({ fresh: true });
      await panel.snapshot(blob, { requestId, docPath: path, revision });
    } catch (e) {
      console.warn("Snapshot failed:", e.message);
    }
  });
})();
