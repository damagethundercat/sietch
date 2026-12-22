"use strict";
(() => {
  const $ = (id) => document.getElementById(id);
  const { presets, parseUniforms, createAudio, createEngine } = window.ShaderLab;
  const PLUGIN_ID = "shader-lab";
  const PANEL_ID = "lab";
  // Document paths are relative to <space>/docs/shader-lab/.
  const MAIN_DOC = "main.frag.glsl";
  const CLIP_SECONDS = 30;
  const CLIP_BYTES = 56 * 1024 * 1024; // the host accepts up to 64 MiB
  const PASSES = ["원본", "노이즈", "피드백", "최종"];

  const panel = window.SietchPanel.connect({ timeoutMs: 60000 });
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
  const toast = (message, kind = "info") => tell("toast", message, kind);
  const fail = (prefix, e) => {
    console.warn(prefix, e);
    if (!e.toasted) toast(`${prefix}: ${e.message}`, "error");
  };

  // Space boots, source changes and document switches run strictly in order.
  let queue = Promise.resolve();
  const enqueue = (task) => (queue = queue.then(task).catch((e) => fail("Shader Lab", e)));
  const press = (button, on) => button.setAttribute("aria-pressed", String(!!on));

  // -------------------------------------------------------------- settings

  // Per Space. `sets` holds only the sliders the user moved, per document+preset.
  const freshSettings = () => ({
    docPath: MAIN_DOC, sets: {}, lfoHz: 0.25, lfoWave: "sin",
    beatReset: false, thumbs: false, tab: "uniforms",
  });
  let settings = freshSettings();
  let settingsLoaded = false;
  let persistTimer = 0;

  function persist() {
    if (!settingsLoaded) return;
    clearTimeout(persistTimer);
    persistTimer = setTimeout(flushSettings, 300);
  }
  function flushSettings() {
    if (!persistTimer) return;
    clearTimeout(persistTimer);
    persistTimer = 0;
    panel.storageSet("state", settings, "space").catch((e) => console.warn("State not saved:", e.message));
  }
  window.addEventListener("blur", flushSettings);
  window.addEventListener("pagehide", flushSettings);

  // -------------------------------------------------------------- engine

  const audio = createAudio();
  const engine = createEngine($("view"), {
    onThumbs: paintThumbs,
    onLost,
    onRestored,
  });
  const pointer = [0.5, 0.5, 0, 0];
  let values = {};

  const inputs = () => ({
    values, pointer,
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
  let dirtyFrame = false; // redraw once while paused

  function schedule() {
    cancelAnimationFrame(raf);
    raf = 0;
    if (engine && visible) raf = requestAnimationFrame(tick);
  }
  function tick(now) {
    raf = requestAnimationFrame(tick);
    const elapsed = now - last;
    // About 15 fps while a local model needs the GPU, about 60 on fast displays.
    if (elapsed < (gpuBusy ? 60 : 12)) return;
    last = now;
    const dt = Math.min(Math.max(elapsed, 0), 100) / 1000;
    if (paused) {
      if (dirtyFrame) {
        engine.step(0, inputs());
        engine.present();
      }
      dirtyFrame = false;
      return;
    }
    audio.update(dt);
    pointer[3] *= Math.exp(-dt * 8);
    if (engine.step(dt, inputs())) engine.present();
    drawMeter(now);
    counted++;
    if (now - countedSince >= 500) {
      fps = (counted * 1000) / (now - countedSince);
      $("fps").textContent = Math.round(fps) + " fps";
      counted = 0;
      countedSince = now;
    }
  }
  function restartClock() {
    last = countedSince = performance.now();
    counted = 0;
    fps = undefined;
    schedule();
  }
  function setLifecycle(nextVisible, nextBusy) {
    if (nextVisible === visible && nextBusy === gpuBusy) return;
    const shown = nextVisible !== visible;
    visible = nextVisible;
    gpuBusy = nextBusy;
    $("busy").hidden = !gpuBusy;
    if (shown) {
      if (!visible) stopRecording();
      syncVideo();
    }
    restartClock();
  }
  function setPaused(next) {
    paused = next;
    press($("pause"), paused);
    $("pause").textContent = paused ? "재개" : "정지";
    $("fps").textContent = paused ? "정지됨" : "– fps";
    syncVideo();
    restartClock();
  }
  $("pause").onclick = () => setPaused(!paused);
  function resetFeedback() {
    engine?.reset();
    dirtyFrame = true;
  }
  $("reset").onclick = resetFeedback;

  // -------------------------------------------------------------- uniforms

  let specs = [];
  let setKey = MAIN_DOC;
  const rows = new Map();
  const presetOf = (text) => /^[ \t]*\/\/[ \t]*@preset[ \t]+([\w-]+)/m.exec(text)?.[1];
  const clamp = (n, { min, max }) => Math.min(max, Math.max(min, n));
  const overrides = () => (settings.sets[setKey] ??= {});

  function resolveValues() {
    const mine = settings.sets[setKey] || {};
    values = Object.fromEntries(
      specs.map((s) => [s.name, Number.isFinite(mine[s.name]) ? clamp(mine[s.name], s) : s.initial]));
  }
  function applySpecs(text) {
    setKey = `${docPath}#${presetOf(text) || ""}`;
    const next = parseUniforms(text).map((s) => ({ ...s, integer: engine.isInteger(s.name) }));
    const same = JSON.stringify(next) === JSON.stringify(specs);
    specs = next;
    resolveValues();
    if (same) syncSliders();
    else drawSliders();
    for (const button of $("presets").children)
      press(button, button.dataset.preset === presetOf(text));
  }
  function setValue(name, value) {
    const spec = specs.find((s) => s.name === name);
    if (!spec || !Number.isFinite(value)) return;
    overrides()[name] = clamp(value, spec);
    changed();
  }
  function changed() {
    resolveValues();
    syncSliders();
    dirtyFrame = true;
    persist();
  }
  function drawSliders() {
    rows.clear();
    const nodes = specs.map((s) => {
      const label = document.createElement("label");
      const name = document.createElement("span");
      const input = document.createElement("input");
      const output = document.createElement("output");
      label.className = "slider";
      label.title = `${s.name} · 두 번 눌러 기본값으로`;
      name.textContent = s.label;
      Object.assign(input, { type: "range", min: s.min, max: s.max });
      input.step = s.integer ? 1 : "any";
      input.oninput = () => setValue(s.name, input.valueAsNumber);
      label.ondblclick = () => {
        delete overrides()[s.name];
        changed();
      };
      // step="any" needs an explicit keyboard increment.
      input.onkeydown = (e) => {
        const sign = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1 }[e.key];
        if (!sign || e.altKey || e.ctrlKey || e.metaKey || s.integer) return;
        e.preventDefault();
        setValue(s.name, values[s.name] + (sign * (s.max - s.min)) / (e.shiftKey ? 10 : 100));
      };
      label.append(name, input, output);
      rows.set(s.name, { ...s, input, output });
      return label;
    });
    if (!nodes.length) {
      const hint = document.createElement("p");
      hint.textContent = "// @uniform 이름 최소 최대 기본값 라벨 주석을 추가하면 슬라이더가 생깁니다.";
      nodes.push(hint);
    }
    $("sliders").replaceChildren(...nodes);
    $("defaults").disabled = !specs.length;
    syncSliders();
  }
  function syncSliders() {
    for (const [name, { min, max, integer, input, output }] of rows) {
      const value = values[name];
      if (input.valueAsNumber !== value) input.value = value;
      output.textContent = integer || max - min > 50 ? Math.round(value) : value.toFixed(max - min < 1 ? 3 : 2);
    }
  }
  $("defaults").onclick = () => {
    delete settings.sets[setKey];
    changed();
  };

  // -------------------------------------------------------------- compile

  let errors = [];
  let live = null; // running text: { text, path, revision }
  let good = null; // the text that ran before it, for GPU crash recovery
  let swappedAt = 0;

  /** Returns false on errors. The previous program then keeps rendering. */
  function compile(text) {
    if (!engine) return false;
    const result = engine.compile(text);
    if (result.lost) return false; // onRestored compiles again
    errors = result.errors;
    if (result.ok) {
      good = live;
      live = { text, path: docPath, revision: text === saved ? revision : undefined };
      swappedAt = performance.now();
      applySpecs(text);
      dirtyFrame = true;
    }
    showErrors();
    $("commit").disabled = !canCommit();
    return result.ok;
  }
  function showErrors() {
    $("error").hidden = !errors.length;
    const items = errors.slice(0, 6).map((message) => {
      const button = document.createElement("button");
      button.textContent = message;
      const line = Number(/^\w+:\s*\d+:(\d+):/.exec(message)?.[1]);
      button.onclick = () => showLine(line);
      return button;
    });
    if (errors.length && live) {
      const note = document.createElement("p");
      note.textContent = "마지막 정상 셰이더를 유지하고 있습니다.";
      items.push(note);
    }
    $("error").replaceChildren(...items);
    report();
  }
  function report() {
    if (!engine) return;
    // Agents read the file, so say when the errors belong to an unsaved draft.
    const draft = errors.length && dirty();
    tell("diagnostics", {
      docPath,
      ok: !errors.length,
      errors: draft ? ["Unsaved in-tile draft; the file on disk is unchanged.", ...errors] : errors,
      fps: fps && Math.round(fps * 10) / 10,
      uniforms: { ...values },
    });
  }
  setInterval(() => visible && live && report(), 3000);

  let suspect = false;
  function onLost() {
    // A crash right after a swap points at the new shader. Do not run it again.
    suspect = performance.now() - swappedAt < 8000;
    stopRecording();
  }
  function onRestored() {
    const failed = live;
    live = null;
    const text = suspect ? good?.text ?? presets[0].glsl : failed?.text ?? presets[0].glsl;
    if (compile(text) && suspect) {
      errors = ["GPU 드라이버가 이 셰이더를 중단했습니다. 반복문이나 샘플 수를 줄이세요."];
      showErrors();
    } else if (live) live.revision = failed?.revision;
    suspect = false;
    restartClock();
  }

  // -------------------------------------------------------------- document

  const code = $("code");
  const normal = (text) => text.replace(/\r\n?/g, "\n");
  let docPath = MAIN_DOC;
  let saved = null; // content of `revision` on disk
  let revision;
  let writing = null; // write in flight
  let conflict = null;
  let editTimer = 0;
  let offline = false; // document storage unavailable

  // Textareas normalise line endings, so a CRLF document is not an edit.
  const dirty = () => !offline && saved !== null && code.value !== normal(saved);

  function showDocState() {
    $("docName").textContent = offline ? "문서 저장소 없음" : `docs/${PLUGIN_ID}/${docPath}`;
    $("docState").textContent = conflict ? "충돌"
      : writing ? "저장 중"
      : dirty() ? (errors.length ? "오류 · 저장 안 됨 (Ctrl+S로 강제 저장)" : "편집 중")
      : offline ? "" : "저장됨";
  }
  function setCode(text) {
    if (code.value === normal(text)) return;
    const { scrollTop, selectionStart } = code;
    code.value = text;
    code.setSelectionRange(selectionStart, selectionStart);
    code.scrollTop = scrollTop;
  }
  function setConflict(doc) {
    conflict = doc;
    $("conflict").hidden = !doc;
    if (doc) showTab("code");
    showDocState();
  }
  function adopt(doc) {
    clearTimeout(editTimer);
    editTimer = 0;
    saved = doc.content;
    revision = doc.revision;
    setConflict(null);
    setCode(saved);
    if (live?.text === saved && live.path === docPath && !errors.length) live.revision = revision;
    else if (!compile(saved) && !live && engine) {
      // A broken document at startup still needs a picture behind its errors.
      const found = errors;
      if (compile(presets[0].glsl)) {
        live.path = undefined;
        errors = found;
        showErrors();
      }
    }
    showDocState();
  }

  async function openDocument(path) {
    await flush();
    if (dirty()) throw Error("저장되지 않은 GLSL 편집을 먼저 해결하세요");
    const paths = await panel.docList();
    let doc = paths.includes(path) ? await panel.docRead(path) : null;
    if (!doc) {
      if (path !== MAIN_DOC) {
        toast(`${path} 문서가 없어 기본 문서를 엽니다`, "error");
        return openDocument(MAIN_DOC);
      }
      doc = await panel.docWrite(MAIN_DOC, presets[0].glsl);
    }
    docPath = path;
    if (settings.docPath !== path) {
      settings.docPath = path;
      persist();
    }
    adopt(doc);
  }

  /** Reads the file again so late or reordered change events cannot win. */
  async function syncDocument() {
    if (writing || saved === null || offline) return;
    const path = docPath;
    const doc = await panel.docRead(path);
    if (!doc || path !== docPath || writing || doc.revision === revision) return;
    if (dirty() && code.value !== normal(doc.content)) {
      clearTimeout(editTimer);
      editTimer = 0;
      setConflict(doc);
    } else adopt(doc);
  }

  async function save(expected) {
    if (writing) await writing.catch(() => {});
    if (writing || !dirty()) return;
    const content = code.value;
    writing = panel.docWrite(docPath, content, expected ?? revision);
    showDocState();
    try {
      const doc = await writing;
      saved = content;
      revision = doc.revision;
      if (live?.text === content) live.revision = revision;
      setConflict(null);
    } finally {
      writing = null;
      showDocState();
    }
    // Outside edits that arrived during the write.
    await syncDocument();
  }
  async function trySave(expected) {
    try {
      await save(expected);
    } catch (e) {
      await syncDocument().catch(() => {});
      if (!conflict) fail("GLSL 저장 실패", e);
    }
  }
  /** Applies a pending edit now. Broken drafts stay in the editor. */
  async function flush() {
    if (editTimer) {
      clearTimeout(editTimer);
      editTimer = 0;
      compile(code.value);
    }
    if (!conflict && !errors.length) await trySave();
    showDocState();
  }
  code.oninput = () => {
    clearTimeout(editTimer);
    editTimer = setTimeout(flush, 350);
    showDocState();
  };
  code.onkeydown = (e) => {
    if ((e.ctrlKey || e.metaKey) && e.code === "KeyS") {
      e.preventDefault();
      if (!offline && !conflict) void flush().then(() => dirty() && trySave());
    } else if (e.key === "Tab" && !e.shiftKey && !e.ctrlKey && !e.altKey && !e.isComposing) {
      e.preventDefault();
      code.setRangeText("  ", code.selectionStart, code.selectionEnd, "end");
      code.oninput();
    } else if (e.key === "Escape") code.blur(); // Tab indents, so Escape leaves
  };
  $("takeTheirs").onclick = () => conflict && adopt(conflict);
  $("keepMine").onclick = () => {
    const theirs = conflict.revision;
    setConflict(null);
    compile(code.value);
    void trySave(theirs);
  };
  function showLine(line) {
    showTab("code");
    if (!line) return code.focus();
    const lines = code.value.split("\n");
    const start = lines.slice(0, line - 1).join("\n").length + (line > 1 ? 1 : 0);
    code.focus();
    code.setSelectionRange(start, start + (lines[line - 1]?.length || 0));
    code.scrollTop = Math.max(0, (code.scrollHeight / lines.length) * (line - 4));
  }

  // -------------------------------------------------------------- presets

  for (const { id, label } of presets) {
    const button = document.createElement("button");
    button.textContent = label;
    button.dataset.preset = id;
    press(button, false);
    button.onclick = () => enqueue(() => loadPreset(id));
    $("presets").append(button);
  }

  let undoText = null;
  let noticeTimer = 0;
  function notice(message, text) {
    undoText = text;
    clearTimeout(noticeTimer);
    if (message) noticeTimer = setTimeout(() => notice("", null), 12000);
    $("notice").hidden = !message;
    $("notice").firstElementChild.textContent = message;
  }
  $("dismiss").onclick = () => notice("", null);
  $("undo").onclick = () => {
    const text = undoText;
    notice("", null);
    enqueue(() => replaceMain(text));
  };

  async function replaceMain(text) {
    if (offline) {
      saved = text;
      setCode(text);
      compile(text);
      return;
    }
    try {
      adopt(await panel.docWrite(MAIN_DOC, text, revision));
    } catch (e) {
      await syncDocument();
      throw e;
    }
  }
  async function loadPreset(id) {
    const { glsl } = presets.find((p) => p.id === id);
    if (conflict) throw Error("먼저 문서 충돌을 해결하세요");
    if (!offline && docPath !== MAIN_DOC) await openDocument(MAIN_DOC);
    clearTimeout(editTimer);
    editTimer = 0;
    if (writing) await writing.catch(() => {});
    const current = code.value;
    if (current === glsl && !errors.length) return;
    // Hand-written work is copied aside before a preset replaces it.
    const edited = current.trim() && !presets.some((p) => p.glsl === current);
    let backup;
    if (edited && !offline) {
      const stamp = new Date().toISOString().replace(/\D/g, "").slice(0, 14);
      backup = `backup/${presetOf(current) || "custom"}-${stamp}.frag.glsl`;
      await panel.docWrite(backup, current);
    }
    await replaceMain(glsl);
    if (edited) notice(backup ? `이전 편집을 ${backup}에 보관했습니다.` : "편집한 셰이더를 바꿨습니다.", current);
    else notice("", null);
  }

  // -------------------------------------------------------------- source

  let source = { id: null, kind: "none" };
  let sourceKey = null;
  let sourceToken = 0;

  async function loadImage(url) {
    const image = new Image();
    image.src = url;
    await image.decode();
    const w = image.naturalWidth || 1024, h = image.naturalHeight || 1024;
    const scale = Math.min(1, (engine?.MAX_SOURCE || 2048) / Math.max(w, h));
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
    const old = source;
    source = { ...next, id };
    engine?.setSource(next.kind === "none" ? null : next);
    if (old.kind === "video") unloadVideo(old.element);
    syncVideo();
    dirtyFrame = true;
  }
  /** Own captures continue from their original input, not from the baked result. */
  async function setSource(artifact) {
    const token = ++sourceToken;
    const recipe = recipeOf(artifact);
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
    toast("선택한 미디어를 불러오지 못했습니다", "error");
    sourceKey = undefined;
    useSource({ kind: "none" }, null);
  }

  // -------------------------------------------------------------- capture

  const canCommit = () => !!(engine?.ready && context?.urls && !recorder);

  /** PNG of the current look. Works while hidden or paused. */
  function capture({ fresh = false } = {}) {
    if (!engine?.ready) return Promise.reject(Error("캡처할 프레임이 없습니다"));
    if (!visible && fresh) {
      // No frames run while hidden, so let feedback and history build up briefly.
      const deadline = performance.now() + 500;
      do {
        engine.step(1 / 60, inputs());
        engine.finish();
      } while (engine.frame < 40 && performance.now() < deadline);
    } else if (paused || !engine.frame) engine.step(0, inputs());
    engine.present(); // same task as toBlob: the drawing buffer is not preserved
    return new Promise((resolve, reject) =>
      engine.canvas.toBlob((blob) => (blob ? resolve(blob) : reject(Error("프레임 캡처 실패"))), "image/png"));
  }
  const provenance = () => ({
    stage: "final",
    docPath: live.path,
    docRevision: live.revision,
    uniforms: { ...values },
    parentIds: source.id ? [source.id] : [],
    metadata: {
      pluginId: PLUGIN_ID,
      preset: presetOf(live.text),
      sourceId: source.id,
      sourceKind: source.kind,
      time: Math.round(engine.clock * 1000) / 1000,
    },
  });
  const labelOf = () => presets.find((p) => p.id === presetOf(live.text))?.label || "커스텀";

  $("commit").onclick = async () => {
    $("commit").disabled = true;
    try {
      await flush(); // so the recipe names a stored revision
      const blob = capture();
      const meta = provenance();
      const artifact = await panel.commit(await blob, {
        ...meta,
        filename: "shader-lab.png",
        label: `Shader Lab · ${labelOf()}`,
        method: "shader-lab:capture",
        summary: "Shader Lab WebGL2 frame",
      });
      tell("focusArtifact", artifact.id);
      toast("캔버스에 추가했습니다");
    } catch (e) {
      fail("커밋 실패", e);
    } finally {
      $("commit").disabled = !canCommit();
    }
  };

  panel.onSnapshotRequest(async ({ requestId }) => {
    try {
      const { path, revision: rendered } = live || {};
      const blob = await capture({ fresh: true });
      await panel.snapshot(blob, { requestId, docPath: path, revision: rendered });
    } catch (e) {
      console.warn("Snapshot failed:", e.message);
    }
  });

  // ---- clip

  const clipType =
    window.MediaRecorder && engine?.canvas.captureStream
      ? ["video/webm;codecs=vp9", "video/webm;codecs=vp8", "video/webm", "video/mp4"].find((t) =>
          MediaRecorder.isTypeSupported(t))
      : undefined;
  $("record").hidden = !clipType;
  let recorder = null;

  function startRecording() {
    if (!engine.ready || !context?.urls) return;
    if (paused) setPaused(false);
    const stream = engine.canvas.captureStream(30);
    const chunks = [];
    const meta = provenance();
    const label = labelOf();
    const { spaceDir } = context;
    const started = performance.now();
    let bytes = 0;
    const current = new MediaRecorder(stream, { mimeType: clipType, videoBitsPerSecond: 10_000_000 });
    recorder = current;
    const timer = setInterval(() => {
      const seconds = Math.floor((performance.now() - started) / 1000);
      $("record").textContent = `중지 ${seconds}초`;
      if (seconds >= CLIP_SECONDS) stopRecording();
    }, 250);
    current.ondataavailable = ({ data }) => {
      chunks.push(data);
      bytes += data.size;
      if (bytes > CLIP_BYTES) stopRecording();
    };
    current.onerror = () => stopRecording();
    current.onstop = async () => {
      clearInterval(timer);
      stream.getTracks().forEach((track) => track.stop());
      $("record").textContent = "저장 중";
      $("record").disabled = true;
      try {
        if (!bytes) throw Error("녹화된 프레임이 없습니다");
        if (context.spaceDir !== spaceDir) throw Error("녹화 중 Space가 바뀌었습니다");
        const type = clipType.split(";")[0]; // the host compares the bare type
        const artifact = await panel.commit(new Blob(chunks, { type }), {
          ...meta,
          filename: `shader-lab.${type.split("/")[1]}`,
          label: `Shader Lab 클립 · ${label}`,
          method: "shader-lab:clip",
          summary: "Shader Lab WebGL2 clip",
        });
        tell("focusArtifact", artifact.id);
        toast("클립을 캔버스에 추가했습니다");
      } catch (e) {
        fail("클립 저장 실패", e);
      } finally {
        recorder = null;
        press($("record"), false);
        $("record").textContent = "녹화";
        $("record").disabled = false;
        $("commit").disabled = !canCommit();
      }
    };
    current.start(500);
    press($("record"), true);
    $("record").textContent = "중지 0초";
    $("commit").disabled = true;
  }
  function stopRecording() {
    if (recorder && recorder.state !== "inactive") recorder.stop();
  }
  $("record").onclick = () => {
    if (recorder) return stopRecording();
    try {
      startRecording();
    } catch (e) {
      recorder = null;
      fail("녹화를 시작할 수 없습니다", e);
    }
  };

  // -------------------------------------------------------------- live output

  let liveMode = false;
  let idleTimer = 0;
  function wake() {
    document.body.classList.remove("idle");
    clearTimeout(idleTimer);
    idleTimer = setTimeout(() => document.body.classList.add("idle"), 1800);
  }
  function setLive(on) {
    if (on === liveMode) return;
    liveMode = on;
    document.body.classList.toggle("live", on);
    $("exitBar").hidden = !on;
    if (on) {
      wake();
      document.activeElement?.blur();
      // Without fullscreen permission the picture still fills the tile or window.
      try {
        document.documentElement.requestFullscreen?.()?.catch(() => {});
      } catch {}
    } else {
      clearTimeout(idleTimer);
      document.body.classList.remove("idle");
      if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
    }
  }
  $("goLive").onclick = () => setLive(true);
  $("exitLive").onclick = () => setLive(false);
  $("stage").addEventListener("pointermove", () => liveMode && wake());
  document.addEventListener("fullscreenchange", () => {
    if (!document.fullscreenElement) setLive(false);
    else if (!liveMode) document.exitFullscreen().catch(() => {}); // left before it opened
  });
  window.addEventListener("keydown", (e) => {
    if (e.target === code || e.isComposing || e.repeat) return;
    if (e.key === "Escape") setLive(false);
    // e.code keeps F working with a Korean keyboard layout.
    else if (e.code === "KeyF" && !e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey) {
      e.preventDefault();
      setLive(!liveMode);
    }
  });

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
    // Dragging orbits any document that offers these sliders.
    if (pointer[2] && "uOrbit" in values && "uTilt" in values) {
      setValue("uOrbit", values.uOrbit + e.movementX * 0.006);
      setValue("uTilt", values.uTilt + e.movementY * 0.006);
    }
  });
  $("view").addEventListener("pointerdown", (e) => {
    if (e.button) return;
    pointer[2] = 1;
    $("view").setPointerCapture(e.pointerId);
  });
  for (const type of ["pointerup", "pointercancel", "lostpointercapture"])
    $("view").addEventListener(type, () => (pointer[2] = 0));

  // -------------------------------------------------------------- reactivity UI

  function showAudioError(message = "") {
    $("audioError").hidden = !message;
    $("audioError").textContent = message;
  }
  function syncAudio() {
    $("audioPlay").disabled = !audio.hasFile;
    $("audioPlay").textContent = audio.playing ? "일시정지" : "재생";
    press($("mic"), audio.mic);
  }
  audio.onChange = syncAudio;
  audio.onBeat = () => settings.beatReset && !paused && engine?.reset();
  const attempt = (task) => async (...args) => {
    showAudioError();
    try {
      await task(...args);
    } catch (e) {
      showAudioError(e.message);
    }
    syncAudio();
  };
  $("audioFile").onclick = () => $("audioInput").click();
  $("audioInput").onchange = attempt(async () => {
    const [file] = $("audioInput").files;
    $("audioInput").value = ""; // allow choosing the same file again
    if (!file) return;
    $("audioName").textContent = "";
    await audio.loadFile(file);
    $("audioName").textContent = $("audioName").title = file.name;
  });
  $("audioPlay").onclick = attempt(() => audio.togglePlay());
  $("mic").onclick = attempt(() => audio.toggleMic());
  $("tap").onclick = () => audio.hit();
  $("beatReset").onclick = () => {
    settings.beatReset = !settings.beatReset;
    syncSettings();
    persist();
  };
  $("lfoHz").oninput = () => {
    settings.lfoHz = $("lfoHz").valueAsNumber;
    syncSettings();
    persist();
  };
  for (const button of $("lfoWaves").children)
    button.onclick = () => {
      settings.lfoWave = button.dataset.wave;
      syncSettings();
      persist();
    };

  const meter = $("meter").getContext("2d");
  let meterAt = 0;
  function drawMeter(now) {
    if (settings.tab !== "react" || liveMode || now - meterAt < 33) return;
    meterAt = now;
    const { width, height } = $("meter");
    const style = getComputedStyle(document.documentElement);
    const color = (name) => style.getPropertyValue(name).trim();
    const lfoWidth = 96;
    const slot = (width - lfoWidth) / audio.BARS;
    meter.clearRect(0, 0, width, height);
    for (let i = 0; i < audio.BARS; i++) {
      const h = Math.max(2, audio.bars[i] * height);
      meter.fillStyle = color("--text-fg-muted");
      meter.fillRect(i * slot, height - h, slot - 4, h);
    }
    // Beat lamp and LFO position.
    meter.fillStyle = color("--border-line");
    meter.fillRect(width - 72, height / 2 - 1, 72, 2);
    meter.fillStyle = color("--text-fg");
    meter.beginPath();
    meter.arc(width - 36 + audio.lfo.out * 28, height / 2, 5 + audio.beat * 9, 0, Math.PI * 2);
    meter.fill();
  }

  // -------------------------------------------------------------- tabs, passes

  function showTab(name) {
    settings.tab = name;
    syncSettings();
    persist();
  }
  const tabButtons = [...$("tabs").querySelectorAll("[data-tab]")];
  for (const button of tabButtons)
    button.onclick = () => showTab(settings.tab === button.dataset.tab ? "" : button.dataset.tab);
  $("toggleThumbs").onclick = () => {
    settings.thumbs = !settings.thumbs;
    syncSettings();
    persist();
  };
  const thumbViews = PASSES.map((label) => {
    const figure = document.createElement("figure");
    const canvas = document.createElement("canvas");
    const caption = document.createElement("figcaption");
    canvas.width = 128;
    canvas.height = 72;
    caption.textContent = label;
    figure.append(canvas, caption);
    $("thumbs").append(figure);
    return canvas;
  });
  function paintThumbs(image, width, height) {
    thumbViews.forEach((canvas, i) => {
      if (canvas.width !== width) canvas.width = width;
      canvas.getContext("2d").putImageData(image, -i * width, 0, i * width, 0, width, height);
    });
  }

  function syncSettings() {
    for (const button of tabButtons) {
      const on = settings.tab === button.dataset.tab;
      press(button, on);
      $("tab-" + button.dataset.tab).hidden = !on;
    }
    document.body.classList.toggle("coding", settings.tab === "code");
    press($("toggleThumbs"), settings.thumbs);
    $("thumbs").hidden = !settings.thumbs;
    if (engine) engine.thumbs = settings.thumbs;
    press($("beatReset"), settings.beatReset);
    audio.lfo.hz = settings.lfoHz;
    audio.lfo.wave = settings.lfoWave;
    $("lfoHz").value = settings.lfoHz;
    $("lfoValue").textContent = settings.lfoHz.toFixed(2) + " Hz";
    for (const button of $("lfoWaves").children) press(button, button.dataset.wave === settings.lfoWave);
  }

  // -------------------------------------------------------------- host events

  const object = (value) => (value && typeof value === "object" && !Array.isArray(value) ? value : {});

  async function start(activeDocPath) {
    settingsLoaded = false;
    settings = freshSettings();
    let state = null;
    try {
      state = await panel.storageGet("state", "space");
      settingsLoaded = true;
    } catch (e) {
      console.warn("State not restored:", e.message);
    }
    state = object(state);
    settings.sets = object(state.sets);
    if (typeof state.docPath === "string" && state.docPath) settings.docPath = state.docPath;
    if (state.lfoHz >= 0.05 && state.lfoHz <= 4) settings.lfoHz = state.lfoHz;
    if (["sin", "tri", "saw"].includes(state.lfoWave)) settings.lfoWave = state.lfoWave;
    if (["", "uniforms", "react", "code"].includes(state.tab)) settings.tab = state.tab;
    settings.beatReset = state.beatReset === true;
    settings.thumbs = state.thumbs === true;
    syncSettings();

    offline = false;
    saved = null;
    live = null;
    errors = [];
    notice("", null);
    setConflict(null);
    try {
      await openDocument(activeDocPath || settings.docPath);
    } catch (e) {
      // Without document storage the shaders still run, nothing is saved.
      console.warn("Document unavailable:", e.message);
      offline = true;
      docPath = MAIN_DOC;
      await replaceMain(presets[0].glsl);
      showDocState();
    }
  }

  async function reopen({ path, artifactId }) {
    const artifact = (context.selection || []).find((a) => a.id === artifactId);
    if (path && path !== docPath) await openDocument(path);
    const recipe = recipeOf(artifact);
    if (!recipe) return;
    await setSource(artifact);
    for (const { name } of specs)
      if (Number.isFinite(recipe.uniforms?.[name])) overrides()[name] = recipe.uniforms[name];
    changed();
    if (engine && Number.isFinite(recipe.time)) engine.clock = recipe.time;
    resetFeedback();
  }

  let selectedId; // undefined until the first context
  function onContext(next) {
    const boot = context?.spaceDir !== next.spaceDir;
    if (boot) {
      clearTimeout(persistTimer);
      clearTimeout(editTimer);
      persistTimer = editTimer = 0;
      settingsLoaded = false; // until the new Space is read
      stopRecording();
    }
    context = next;
    setLifecycle(visible, !!next.gpuBusy);
    if (boot) {
      selectedId = undefined;
      sourceKey = undefined;
      enqueue(() => start(next.activeDocPath));
    }
    $("commit").disabled = !canCommit();
    const media = (next.selection || []).filter((a) => a.mediaKind === "image" || a.mediaKind === "video");
    const artifact = media[0];
    const id = artifact?.id ?? null;
    if (id === selectedId) return;
    selectedId = id;
    enqueue(() => (id === selectedId ? setSource(artifact) : undefined));
  }

  if (!engine) {
    errors = ["이 WebView에서 WebGL2를 사용할 수 없습니다"];
    $("error").hidden = false;
    $("error").textContent = errors[0];
    for (const id of ["reset", "pause", "goLive"]) $(id).disabled = true;
    $("fps").hidden = true;
    panel.onContext((next) => {
      context = next;
      tell("diagnostics", { docPath, ok: false, errors });
    });
    return;
  }

  panel.onContext(onContext);
  panel.onLifecycle(({ visible: shown, gpuBusy: busy }) => setLifecycle(!!shown, !!busy));
  panel.onDocChanged((doc) => {
    if (doc?.path === docPath && doc.revision !== revision)
      syncDocument().catch((e) => console.warn("Document sync:", e.message));
  });
  panel.onOpenDoc((message) => enqueue(() => reopen(message)));

  syncSettings();
  syncAudio();
  showDocState();
  restartClock();
})();
