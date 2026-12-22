(() => {
  const $ = (q) => document.querySelector(q);
  const panel = SietchPanel.connect({ timeoutMs: 7200000 });
  const starter = {
    background: "#151518",
    camera: {
      yaw: 28,
      pitch: 18,
      distance: 7.4,
      target: [0, 0, 1.35],
      fov: 40,
    },
    objects: [
      {
        type: "cylinder",
        position: [0, 0, 0.12],
        scale: [1.65, 1.65, 0.12],
        material: { color: "#44454b", metallic: 0.72, roughness: 0.35 },
      },
      {
        type: "cylinder",
        position: [0, 0, 0.275],
        scale: [1.56, 1.56, 0.035],
        material: { color: "#b6ac9f", metallic: 0.85, roughness: 0.23 },
      },
      {
        type: "cylinder",
        position: [0, 0, 0.41],
        scale: [1.58, 1.58, 0.1],
        material: { color: "#37373b", roughness: 0.72 },
      },
      {
        type: "torus",
        position: [-0.18, 0.12, 1.75],
        rotation: [74, 8, 12],
        material: { color: "#d7c6b1", metallic: 0.93, roughness: 0.17 },
      },
      {
        type: "sphere",
        position: [-0.12, 0.06, 1.74],
        scale: [0.52, 0.52, 0.52],
        material: { color: "#708c94", metallic: 0.65, roughness: 0.21 },
      },
      {
        type: "sphere",
        position: [0.91, -0.55, 0.87],
        scale: [0.36, 0.36, 0.36],
        material: { color: "#e1dcd6", roughness: 0.68 },
      },
    ],
  };
  const editor = $("textarea"),
    aside = $("aside"),
    files = $("#files"),
    out = $("output");
  let ctx,
    doc,
    source = {},
    available = false,
    running = false,
    jobId,
    error = "",
    serial = 0,
    stage;
  function message(text = "") {
    out.textContent = text;
    out.hidden = !text;
  }
  function report() {
    if (!ctx) return;
    const objects = stage?.parts.length || 0;
    $("#stats").textContent = objects + " 오브젝트";
    panel.diagnostics({
      docPath: source.path,
      ok: !error,
      errors: error ? [error] : [],
      fps: stage?.fps,
      uniforms: { objects, camera: stage?.camera },
    });
  }
  function fail(e) {
    error = e.message || String(e);
    message(error);
    report();
  }
  const safe =
    (fn) =>
    async (...args) => {
      try {
        message();
        await fn(...args);
      } catch (e) {
        fail(e);
      }
    };
  try {
    stage = new Stage($("canvas"));
    stage.load(starter);
  } catch (e) {
    fail(e);
    return;
  }
  stage.report = report;
  function buttons() {
    const reason = !available
      ? "Blender를 설치하거나 실행 파일 경로를 설정하세요"
      : running
        ? "렌더링 중"
        : !source.render
          ? "JSON 또는 .blend 장면을 여세요"
          : "";
    for (const id of ["#still", "#movie"]) {
      $(id).disabled = !!reason;
      $(id).title = reason || $(id).textContent;
    }
    $("#sync").disabled = !available || running;
    $("#capture").disabled = !ctx?.urls?.commitUrl || source.noPreview;
  }
  function show(info) {
    source = info;
    $("#source").textContent = info.label || info.path;
    error = "";
    message();
    buttons();
    report();
  }
  function applyDoc(d) {
    doc = d;
    editor.value = d.content;
    try {
      stage.load(JSON.parse(d.content));
    } catch (e) {
      aside.hidden = false;
      show({ path: d.path, noPreview: true });
      throw e;
    }
    show({ path: d.path, revision: d.revision, render: true });
  }
  async function open(path, selection, file) {
    const token = ++serial,
      space = ctx.spaceDir;
    files.hidden = true;
    aside.hidden = true;
    if (/\.glb$/i.test(path) || selection) {
      let bytes;
      if (file) bytes = await file.arrayBuffer();
      else if (selection) {
        const res = await fetch(selection.mediaUrl);
        if (!res.ok) throw Error("캔버스 GLB를 읽지 못했습니다");
        bytes = await res.arrayBuffer();
      } else {
        const data = await panel.action("read_binary_doc", { path });
        bytes = Uint8Array.from(atob(data.base64), (c) =>
          c.charCodeAt(0),
        ).buffer;
      }
      const model = await stage.binary(bytes);
      if (token !== serial) return;
      stage.load(model);
      show({
        path: file || selection ? undefined : path,
        label: path,
        parents: selection ? [selection.id] : [],
      });
    } else if (/\.blend$/i.test(path)) {
      stage.load({ objects: [] });
      show({ path, render: true, noPreview: true });
      message("원본 카메라로 렌더합니다. 프리뷰는 GLB 파일을 여세요.");
    } else {
      if (!/\.json$/i.test(path))
        throw Error("JSON, GLB 또는 .blend 파일을 선택하세요");
      let d = await panel.docRead(path);
      if (token !== serial || space !== ctx.spaceDir) return;
      if (!d && path === "scene.json")
        d = await panel.docWrite(path, JSON.stringify(starter, null, 2));
      if (!d) throw Error("문서를 찾지 못했습니다");
      if (token === serial) applyDoc(d);
    }
  }
  async function inspect() {
    const space = ctx.spaceDir;
    const data = await panel.action("inspect_space", {});
    if (space !== ctx.spaceDir) return;
    available = data.blenderAvailable;
    $("#health").textContent = available
      ? data.blenderVersion.split(" ").slice(0, 2).join(" ")
      : "Blender 미설치 — 프리뷰 전용";
    buttons();
    return data.files;
  }
  panel.onContext(
    safe(async (context) => {
      const changed = ctx?.spaceDir !== context.spaceDir;
      const refreshed =
        ctx?.plugin?.healthy !== context.plugin?.healthy ||
        ctx?.plugin?.generators?.[0]?.available !==
          context.plugin?.generators?.[0]?.available;
      ctx = context;
      stage.busy = context.gpuBusy;
      if (changed) {
        available = false;
        doc = null;
        stage.load(starter);
        show({});
        await Promise.all([
          open(context.activeDocPath || "scene.json"),
          inspect(),
        ]);
      } else if (refreshed) await inspect();
    }),
  );
  panel.onOpenDoc(safe(({ path }) => open(path)));
  panel.onDocChanged(
    safe((d) => {
      if (
        d.path !== source.path ||
        !d.path.endsWith(".json") ||
        d.revision === doc?.revision
      )
        return;
      if (
        !aside.hidden &&
        editor.value !== doc?.content &&
        editor.value !== d.content
      )
        throw Error(
          "외부 변경이 있습니다. 편집 내용을 복사한 후 다시 읽으세요.",
        );
      ++serial;
      applyDoc(d);
    }),
  );
  panel.onLifecycle(({ visible, gpuBusy }) => {
    stage.visible = visible;
    stage.busy = gpuBusy;
    stage.dirty = true;
  });
  panel.onSnapshotRequest(
    safe(async ({ requestId }) => {
      const meta = {
        requestId,
        docPath: source.path,
        revision: source.revision,
      };
      await panel.snapshot(await stage.png(), meta);
    }),
  );
  $("#source").onclick = safe(async () => {
    files.hidden = !files.hidden;
    if (files.hidden) return;
    files.replaceChildren();
    function option(label, fn) {
      const b = document.createElement("button");
      b.textContent = label;
      b.onclick = safe(fn);
      files.append(b);
    }
    option("scene.json", () => open("scene.json"));
    for (const a of ctx.selection || [])
      if (
        a.mediaUrl &&
        (/\.glb$/i.test(a.label) || a.mimeType === "model/gltf-binary")
      )
        option("캔버스 · " + a.label, () => open(a.label || "GLB", a));
    for (const path of (await inspect()) || [])
      if (path !== "scene.json" && /\.(glb|blend|json)$/i.test(path))
        option(path, () => open(path));
  });
  $("#edit").onclick = safe(async () => {
    if (!aside.hidden) {
      aside.hidden = true;
      return;
    }
    if (!doc || doc.path !== source.path) await open("scene.json");
    aside.hidden = false;
  });
  $("#close").onclick = () => (aside.hidden = true);
  $("#reload").onclick = safe(async () => {
    await open(doc.path);
    aside.hidden = false;
  });
  async function save() {
    JSON.parse(editor.value);
    const token = serial;
    const d = await panel.docWrite(doc.path, editor.value, doc.revision);
    if (token === serial) applyDoc(d);
    aside.hidden = true;
  }
  $("#save").onclick = safe(save);
  $("#sync").onclick = safe(async () => {
    await save();
    const token = serial;
    message("Blender 장면 동기화 중…");
    await panel.action("sync_scene", { docPath: doc.path });
    if (token === serial) await open("proxy.glb");
  });
  const input = $("input");
  $("#open").onclick = () => input.click();
  function local(file) {
    if (!file || !file.name.toLowerCase().endsWith(".glb"))
      throw Error("GLB 파일을 선택하세요");
    return open(file.name, null, file);
  }
  input.onchange = safe(() => {
    const file = input.files[0];
    input.value = "";
    return local(file);
  });
  window.ondragover = (e) => e.preventDefault();
  window.ondrop = safe((e) => {
    e.preventDefault();
    return local(e.dataTransfer.files[0]);
  });
  for (const [id, key] of [
    ["spin", "spin"],
    ["grid", "showGrid"],
  ]) {
    $("#" + id).onclick = (e) => {
      stage[key] = !stage[key];
      e.currentTarget.setAttribute("aria-pressed", stage[key]);
      stage.dirty = true;
    };
  }
  for (const [id, list] of [
    ["mode", ["Lit", "Clay", "Wireframe"]],
    ["light", ["Studio", "Rim", "Soft"]],
  ]) {
    $("#" + id).onclick = (e) => {
      stage[id] = (stage[id] + 1) % list.length;
      e.currentTarget.textContent = list[stage[id]];
      stage.dirty = true;
    };
  }
  $("#reset").onclick = () => stage.reset();
  let preset = 0;
  $("#view").onclick = (e) => {
    stage.reset(
      [
        { yaw: 45, pitch: 35.264 },
        { yaw: 0, pitch: 0 },
        { yaw: 0, pitch: 89.99 },
      ][preset],
    );
    preset = (preset + 1) % 3;
    e.currentTarget.textContent = ["아이소", "정면", "탑"][preset];
  };
  $("#capture").onclick = safe(async () => {
    const camera = { ...stage.camera };
    const meta = {
      stage: "final",
      label: "Blender Stage · PNG",
      docPath: source.path,
      docRevision: source.revision,
      parentIds: source.parents || [],
      camera,
      uniforms: { camera },
      metadata: { camera },
    };
    const a = await panel.commit(await stage.png(), meta);
    panel.focusArtifact(a.id);
  });
  panel.onProgress((e) => {
    if (
      !running ||
      (!jobId && e.stage !== "queued") ||
      (jobId && e.jobId !== jobId)
    )
      return;
    jobId = e.jobId;
    $("#cancel").disabled = false;
    $("#job span").textContent = e.message || e.stage;
    $("progress").value = e.percent || 0;
  });
  $("#cancel").onclick = safe(async () => {
    if (jobId) await panel.cancel(jobId);
  });
  async function render(video) {
    running = true;
    jobId = null;
    buttons();
    $("#job").hidden = false;
    $("#cancel").disabled = true;
    $("#job span").textContent = "렌더 준비";
    $("progress").value = 0;
    const c = stage.camera,
      params = { docPath: source.path };
    if (!source.noPreview)
      Object.assign(params, {
        cameraYaw: c.yaw,
        cameraPitch: c.pitch,
        cameraDistance: c.distance,
        cameraTarget: c.target,
      });
    if (video) params.frames = 120;
    else params.engine = "CYCLES";
    try {
      const result = await panel.generate(
        video ? "render_turntable" : "render_still",
        video ? "Blender 턴테이블" : "Cycles 스틸",
        { params, referenceIds: [] },
      );
      if (result.artifactId) panel.focusArtifact(result.artifactId);
    } finally {
      running = false;
      jobId = null;
      $("#job").hidden = true;
      buttons();
    }
  }
  $("#still").onclick = safe(() => render(false));
  $("#movie").onclick = safe(() => render(true));
  buttons();
})();
