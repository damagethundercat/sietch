(() => {
  const $ = (q) => document.querySelector(q);
  const panel = SietchPanel.connect({ timeoutMs: 7200000 });
  const scene = "scene.json", proxy = "proxy.glb";
  let ctx, stage, current, error = "", polling = false;
  const progress = $("progress");

  function report() {
    if (!ctx) return;
    panel.diagnostics({
      docPath: current?.path,
      ok: !error,
      errors: error ? [error] : [],
      fps: stage?.fps,
      uniforms: { objects: stage.parts.length, camera: stage.camera, params: current?.values },
    });
  }
  function fail(e) {
    const message = e.message || String(e);
    if (error !== message) panel.toast(message, "error");
    error = message;
    report();
  }
  const safe = (fn) => async (...args) => {
    try { await fn(...args); } catch (e) { fail(e); }
  };
  try {
    stage = new Stage($("canvas"));
  } catch (e) {
    $("#hint").textContent = e.message;
    return;
  }
  stage.report = report;

  // Resolve CSS colors (including translucent glass tokens) to sRGB.
  const sample = document.createElement("canvas").getContext("2d");
  function theme() {
    const style = getComputedStyle(document.documentElement);
    function rgb(name, under) {
      sample.clearRect(0, 0, 1, 1);
      for (const key of [under, name].filter(Boolean)) {
        sample.fillStyle = style.getPropertyValue(key).trim();
        sample.fillRect(0, 0, 1, 1);
      }
      return Array.from(sample.getImageData(0, 0, 1, 1).data.slice(0, 3), x => x / 255);
    }
    stage.setThemePalette({
      bg: rgb("--bg-sheet"),
      grid: rgb("--border-line", "--bg-sheet"),
      accent: rgb("--color-accent"),
    });
  }
  theme();
  new MutationObserver(theme).observe(document.documentElement, { attributes: true });

  function refresh() {
    $("#hint").hidden = !!stage.parts.length;
    $("#capture").disabled = !stage.parts.length || !ctx?.urls?.commitUrl;
    error = "";
    report();
  }
  function begin(path) {
    clearTimeout(current?.timer);
    current?.controls?.destroy();
    $("#controls").hidden = true;
    current = { path, values: {}, pending: {}, version: 0 };
    stage.load({});
    stage.setParams({});
    refresh();
    return current;
  }

  // Serialize revision-checked writes. Ignore our own watcher echo so a
  // save never resets the camera or replaces a slider being dragged.
  async function flush(s) {
    while (s.writing) await s.writing;
    if (s !== current || !Object.keys(s.pending).length) return;
    const content = JSON.stringify({ ...s.json, params: { ...s.json.params, ...s.pending } }, null, 2);
    const previous = s.doc, patch = s.pending;
    s.pending = {};
    s.saving = content;
    s.writing = panel.docWrite(previous.path, content, previous.revision)
      .then(doc => {
        if (s.doc === previous) {
          s.doc = doc;
          s.json = JSON.parse(content);
        }
      })
      .catch(e => {
        s.pending = { ...patch, ...s.pending };
        throw e;
      })
      .finally(() => { s.saving = s.writing = null; });
    await s.writing;
  }
  function change(s, patch) {
    Object.assign(s.values, patch);
    Object.assign(s.pending, patch);
    stage.setParams(s.values);
    clearTimeout(s.timer);
    s.timer = setTimeout(safe(() => flush(s)), 300);
  }
  async function action(s, id) {
    await flush(s);
    if (s !== current) return;
    const params = { docPath: s.doc.path };
    if (id === "sync_scene") {
      await panel.action(id, params);
      if (s === current) await reloadProxy(s, true);
      return;
    }
    if (!["render_cycles", "render_eevee", "render_still", "render_turntable"].includes(id)) {
      panel.toast("지원하지 않는 작업입니다 · " + id);
      return;
    }
    const video = id === "render_turntable";
    if (!video) params.engine = id === "render_eevee" ? "EEVEE" : "CYCLES";
    try {
      const result = await panel.generate(video ? id : "render_still", id, { params });
      if (s === current && result.artifactId) panel.focusArtifact(result.artifactId);
    } finally {
      progress.hidden = true;
    }
  }
  function apply(s, doc) {
    const json = doc ? JSON.parse(doc.content) : {};
    const { controls, params, ...model } = json;
    const shape = JSON.stringify(model);
    if (s.shape !== shape && (!s.binary || model.objects?.length)) {
      stage.load(model);
      s.path = doc?.path || scene;
    }
    s.shape = shape;
    s.doc = doc;
    s.json = json;
    const api = SietchPanel.controls;
    const specs = api?.normalize(controls || []) || [];
    const box = $("#controls");
    box.hidden = !specs.length;
    const values = { ...params, ...s.pending };
    if (!specs.length) {
      s.controls?.destroy();
      s.controls = null;
    } else if (s.controls) {
      s.controls.update(specs, values);
    } else {
      s.controls = api.mount(box, {
        specs, values, title: "씬", collapsed: false,
        onChange: (id, value) => change(s, { [id]: value }),
        onReset: defaults => change(s, defaults),
        onAction: safe(id => action(s, id)),
      });
    }
    s.values = { ...values, ...s.controls?.getValues() };
    stage.setParams(s.values);
    refresh();
  }
  async function loadBinary(s, path, file) {
    const version = ++s.version;
    const encoded = file ? null : (await panel.action("read_binary_doc", { path })).base64;
    if (s !== current || version !== s.version || (encoded && encoded === s.binary)) return;
    const bytes = file ? await file.arrayBuffer() :
      Uint8Array.from(atob(encoded), c => c.charCodeAt(0)).buffer;
    const model = await stage.binary(bytes);
    if (s !== current || version !== s.version) return;
    stage.load(model);
    stage.setParams(s.values);
    s.binary = encoded;
    s.path = file ? undefined : path;
    refresh();
  }
  async function reloadProxy(s, force = false) {
    const files = force ? [proxy] : await panel.docList();
    if (s !== current) return;
    if (files.includes(proxy)) await loadBinary(s, proxy);
    else if (s.binary) {
      s.binary = s.shape = null;
      apply(s, s.doc);
    }
  }
  async function open(path = scene, file, spaceChanged = false) {
    const previous = current;
    if (previous && !spaceChanged) await flush(previous);
    if (previous !== current) return;
    const s = begin(path);
    if (file || (/\.glb$/i.test(path) && path !== proxy)) return loadBinary(s, path, file);
    if (/\.blend$/i.test(path)) return;
    s.shared = path === scene || path === proxy || path === "scene.py";
    if (!s.shared && !/\.json$/i.test(path)) throw Error("지원하지 않는 문서입니다.");
    const doc = await panel.docRead(s.shared ? scene : path);
    if (s !== current || s.doc) return;
    apply(s, doc);
    if (s.shared) await reloadProxy(s);
  }

  panel.onContext(safe(async context => {
    const changed = !ctx || ctx.spaceDir !== context.spaceDir;
    ctx = context;
    stage.busy = context.gpuBusy;
    if (changed) {
      progress.hidden = true;
      await open(context.activeDocPath || scene, null, true);
    } else {
      $("#capture").disabled = !stage.parts.length || !ctx.urls?.commitUrl;
    }
  }));
  panel.onOpenDoc(safe(({ path }) => path && open(path)));
  panel.onDocChanged(safe(async doc => {
    const s = current;
    if (!s) return;
    if (s.shared && doc.path === proxy) return reloadProxy(s, true);
    if (doc.path !== (s.shared ? scene : s.path) || !doc.path.endsWith(".json")) return;
    if ((s.doc && doc.revision === s.doc.revision) || doc.content === s.saving) return;
    ++s.version;
    apply(s, doc);
  }));
  // The host watcher reads UTF-8 documents only. Check binary replacements
  // separately, without probing Blender or re-uploading unchanged meshes.
  setInterval(safe(async () => {
    if (!current?.shared || polling || !stage.visible || stage.busy) return;
    polling = true;
    try { await reloadProxy(current); } finally { polling = false; }
  }), 5000);
  panel.onLifecycle(({ visible, gpuBusy }) => {
    if (stage.busy && !gpuBusy) progress.hidden = true;
    stage.visible = visible;
    stage.busy = gpuBusy;
    stage.dirty = true;
  });
  panel.onSnapshotRequest(safe(async ({ requestId }) => {
    const meta = { requestId, docPath: current.path, revision: current.path === current.doc?.path ? current.doc.revision : undefined };
    await panel.snapshot(await stage.png(), meta);
  }));
  window.ondragover = e => e.preventDefault();
  window.ondrop = safe(e => {
    e.preventDefault();
    const file = e.dataTransfer.files[0];
    if (!file?.name.toLowerCase().endsWith(".glb")) throw Error("GLB 파일을 선택하세요.");
    return open(file.name, file);
  });

  for (const [id, key] of [["wire", "wireframe"], ["grid", "showGrid"]]) {
    $("#" + id).onclick = e => {
      stage[key] = !stage[key];
      e.currentTarget.setAttribute("aria-pressed", stage[key]);
      stage.dirty = true;
    };
  }
  $("#reset").onclick = () => stage.reset();
  $("#light").onclick = e => {
    stage.light = (stage.light + 1) % 3;
    e.currentTarget.title = "조명 전환 · " + ["Studio", "Rim", "Soft"][stage.light];
    stage.dirty = true;
  };
  $("#capture").onclick = safe(async () => {
    const s = current;
    await flush(s);
    if (s !== current) return;
    const camera = { ...stage.camera };
    const uniforms = { ...s.values, camera, light: stage.light, grid: stage.showGrid, wireframe: stage.wireframe };
    const meta = {
      stage: "final", label: "Blender Stage · PNG",
      docPath: s.path, docRevision: s.path === s.doc?.path ? s.doc.revision : undefined,
      camera, uniforms, metadata: { camera, sceneRevision: s.doc?.revision },
    };
    const artifact = await panel.commit(await stage.png(), meta);
    panel.focusArtifact(artifact.id);
  });
  panel.onProgress(e => {
    progress.hidden = e.percent >= 100 || /^(done|complete|completed|failed|error|cancelled|canceled)$/.test(e.stage);
    progress.value = Math.max(1, e.percent || 0);
  });
})();
