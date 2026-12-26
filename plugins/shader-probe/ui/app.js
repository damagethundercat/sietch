"use strict";
const $ = (id) => document.getElementById(id);
const PLUGIN_ID = "shader-probe";
const PANEL_ID = "fx";
const DEFAULT_DOC = "main.frag.glsl";
const MAX_SIDE = 2048;

const STARTER = `#version 300 es
precision highp float;

// Each "@uniform <name> <min> <max> <default>" line becomes a slider.
// @uniform u_displace 0.0 0.25 0.04
// @uniform u_feedback 0.0 0.96 0.68
// @uniform u_freq 1.0 16.0 5.0
// @uniform u_speed 0.0 3.0 0.8
// @uniform u_chroma 0.0 0.04 0.008
uniform float u_displace;
uniform float u_feedback;
uniform float u_freq;
uniform float u_speed;
uniform float u_chroma;

// Provided by the panel.
uniform sampler2D u_image;  // selected image
uniform sampler2D u_prev;   // previous output (ping-pong feedback)
uniform vec2 u_resolution;  // output size in pixels
uniform float u_time;       // seconds
uniform int u_frame;        // 0 after a feedback reset

in vec2 v_uv;
out vec4 fragColor;

float hash(vec2 p) {
  p = fract(p * vec2(123.34, 456.21));
  p += dot(p, p + 45.32);
  return fract(p.x * p.y);
}

float noise(vec2 p) {
  vec2 i = floor(p), f = fract(p);
  f = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(hash(i), hash(i + vec2(1, 0)), f.x),
    mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), f.x),
    f.y);
}

float fbm(vec2 p) {
  float sum = 0.0, amp = 0.5;
  for (int i = 0; i < 4; i++) {
    sum += amp * noise(p);
    p = p * 2.03 + 17.1;
    amp *= 0.5;
  }
  return sum;
}

vec3 split(sampler2D tex, vec2 uv, vec2 offset) {
  return vec3(
    texture(tex, uv + offset).r,
    texture(tex, uv).g,
    texture(tex, uv - offset).b);
}

void main() {
  float aspect = u_resolution.x / u_resolution.y;
  vec2 p = v_uv * vec2(aspect, 1.0) * u_freq;
  float t = u_time * u_speed;

  // Noise displace: remap two fbm fields from 0..1 to a signed flow vector.
  vec2 field = vec2(fbm(p + vec2(0.0, t)), fbm(p + vec2(5.2, 1.3 - t)));
  vec2 flow = clamp((field - 0.47) * 2.4, -1.0, 1.0) * u_displace;
  flow.x /= aspect;

  // Subtle chromatic split that grows toward the edges.
  vec2 chroma = (v_uv - 0.5) * u_chroma * 2.0;
  vec3 color = split(u_image, v_uv + flow, chroma);

  // Feedback: drag the previous frame along the flow.
  if (u_frame > 0) {
    vec3 prev = texture(u_prev, v_uv + flow * 0.12).rgb;
    color = mix(color, prev, u_feedback);
  }
  fragColor = vec4(color, 1.0);
}
`;

// ---------------------------------------------------------------- host bridge

// Custom-scheme hosts can omit the referrer or report an opaque origin.
let hostOrigin = (() => {
  try {
    const { origin } = new URL(document.referrer);
    return origin === "null" ? "*" : origin;
  } catch {
    return "*";
  }
})();
const send = (message) => window.parent.postMessage(message, hostOrigin);
const toast = (message, kind = "info") =>
  send({ type: "sietch:toast", message, kind });
const pending = new Map();
let serial = 0;
let context = null;

function request(type, body) {
  // Hosts before SDK v2 never answer these requests.
  if (!(context?.sdkVersion >= 2))
    return Promise.reject(Error("이 기능을 지원하지 않는 Sietch 버전입니다"));
  const requestId = String(++serial);
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      pending.delete(requestId);
      reject(Error("호스트 응답이 없습니다"));
    }, 10000);
    pending.set(requestId, { resolve, reject, timer });
    send({ type: "sietch:" + type, requestId, ...body });
  });
}

// Boot, selection restores and document switches run strictly in order.
let queue = Promise.resolve();
const enqueue = (task) =>
  (queue = queue.then(task).catch((e) => {
    console.error(e);
    toast(e.message, "error");
  }));

// ---------------------------------------------------------------- WebGL2

const canvas = $("view");
const gl = canvas.getContext("webgl2", {
  alpha: false,
  antialias: false,
  depth: false,
  powerPreference: "high-performance",
});
const VERTEX = `#version 300 es
out vec2 v_uv;
void main() {
  v_uv = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
  gl_Position = vec4(v_uv * 2.0 - 1.0, 0.0, 1.0);
}`;
const BLIT = `#version 300 es
precision highp float;
uniform sampler2D u_tex;
in vec2 v_uv;
out vec4 fragColor;
void main() { fragColor = vec4(texture(u_tex, v_uv).rgb, 1.0); }`;

let source = null; // drawable for u_image, kept so a lost context can be rebuilt
let live = null; // last valid shader: { program, text, revision, path, uniforms }
let blit, imageTexture, targets;
let frame = 0;
let clock = 0;

function build(fragment) {
  const program = gl.createProgram();
  const shaders = [];
  try {
    for (const [type, text] of [
      [gl.VERTEX_SHADER, VERTEX],
      [gl.FRAGMENT_SHADER, fragment],
    ]) {
      const shader = gl.createShader(type);
      shaders.push(shader);
      gl.shaderSource(shader, text);
      gl.compileShader(shader);
      if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS))
        throw Error(gl.getShaderInfoLog(shader) || "셰이더 컴파일 실패");
      gl.attachShader(program, shader);
    }
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS))
      throw Error(gl.getProgramInfoLog(program) || "셰이더 링크 실패");
    return program;
  } catch (e) {
    gl.deleteProgram(program);
    throw e;
  } finally {
    shaders.forEach((shader) => gl.deleteShader(shader));
  }
}

function texture() {
  const tex = gl.createTexture();
  gl.bindTexture(gl.TEXTURE_2D, tex);
  for (const [key, value] of [
    [gl.TEXTURE_MIN_FILTER, gl.LINEAR],
    [gl.TEXTURE_MAG_FILTER, gl.LINEAR],
    [gl.TEXTURE_WRAP_S, gl.MIRRORED_REPEAT],
    [gl.TEXTURE_WRAP_T, gl.MIRRORED_REPEAT],
  ])
    gl.texParameteri(gl.TEXTURE_2D, key, value);
  return tex;
}

/** Uploads the source and allocates matching feedback targets. */
function upload() {
  if (gl.isContextLost()) return;
  if (imageTexture) gl.deleteTexture(imageTexture);
  imageTexture = texture();
  gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source);
  gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
  const { width, height } = source;
  if (targets && canvas.width === width && canvas.height === height)
    return resetFeedback();
  targets?.forEach((t) => {
    gl.deleteFramebuffer(t.framebuffer);
    gl.deleteTexture(t.texture);
  });
  canvas.width = width;
  canvas.height = height;
  // Half floats keep long feedback trails free of 8-bit banding.
  const float = !!gl.getExtension("EXT_color_buffer_float");
  targets = [0, 1].map(() => {
    const tex = texture();
    gl.texStorage2D(
      gl.TEXTURE_2D,
      1,
      float ? gl.RGBA16F : gl.RGBA8,
      width,
      height,
    );
    const framebuffer = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, framebuffer);
    gl.framebufferTexture2D(
      gl.FRAMEBUFFER,
      gl.COLOR_ATTACHMENT0,
      gl.TEXTURE_2D,
      tex,
      0,
    );
    return { texture: tex, framebuffer };
  });
  resetFeedback();
}

function resetFeedback() {
  frame = 0;
}

function bind(program, name, unit, tex) {
  gl.activeTexture(gl.TEXTURE0 + unit);
  gl.bindTexture(gl.TEXTURE_2D, tex);
  gl.uniform1i(gl.getUniformLocation(program, name), unit);
}

/** Advances the feedback loop by one step. */
function step() {
  if (!live?.program || !targets) return;
  const { program, uniforms } = live;
  gl.useProgram(program);
  bind(program, "u_image", 0, imageTexture);
  bind(program, "u_prev", 1, targets[0].texture);
  for (const { name, location, type } of uniforms) {
    if (name === "u_resolution")
      gl.uniform2f(location, canvas.width, canvas.height);
    else if (name === "u_time") gl.uniform1f(location, clock);
    else if (name === "u_frame") {
      if (type === gl.INT) gl.uniform1i(location, frame);
      else gl.uniform1f(location, frame);
    } else if (name in values) {
      if (type === gl.FLOAT) gl.uniform1f(location, values[name]);
      else if (type === gl.INT || type === gl.BOOL)
        gl.uniform1i(location, Math.round(values[name]));
    }
  }
  gl.bindFramebuffer(gl.FRAMEBUFFER, targets[1].framebuffer);
  gl.viewport(0, 0, canvas.width, canvas.height);
  gl.drawArrays(gl.TRIANGLES, 0, 3);
  targets.reverse();
  frame++;
}

/** Copies the latest feedback target to the visible canvas. */
function present() {
  if (!targets || !blit) return;
  gl.useProgram(blit);
  bind(blit, "u_tex", 0, targets[0].texture);
  gl.bindFramebuffer(gl.FRAMEBUFFER, null);
  gl.viewport(0, 0, canvas.width, canvas.height);
  gl.drawArrays(gl.TRIANGLES, 0, 3);
}

/** Encodes exactly what is on screen. Works while the panel is hidden. */
function capture() {
  return new Promise((resolve, reject) => {
    if (!gl || gl.isContextLost() || !live?.program || !targets)
      return reject(Error("캡처할 프레임이 없습니다"));
    if (!frame) step();
    present(); // same task as toBlob: the drawing buffer is not preserved
    canvas.toBlob(
      (blob) => (blob ? resolve(blob) : reject(Error("프레임 캡처 실패"))),
      "image/png",
    );
  });
}

// ---------------------------------------------------------------- frame loop

let visible = true;
let gpuBusy = false;
let raf = 0;
let throttle = 0;
let lastTick = 0;
let fps;
let counted = 0;
let countedSince = 0;

function schedule() {
  cancelAnimationFrame(raf);
  clearTimeout(throttle);
  raf = throttle = 0;
  if (!gl || !visible || gl.isContextLost()) return;
  if (gpuBusy)
    throttle = setTimeout(() => (raf = requestAnimationFrame(tick)), 90);
  else raf = requestAnimationFrame(tick);
}

function tick(now) {
  clock += Math.min(Math.max(now - lastTick, 0), 200) / 1000;
  lastTick = now;
  step();
  present();
  counted++;
  const elapsed = now - countedSince;
  if (elapsed >= 500) {
    fps = (counted * 1000) / elapsed;
    $("fps").textContent = Math.round(fps) + " fps";
    $("ms").textContent = (elapsed / counted).toFixed(1) + " ms";
    counted = 0;
    countedSince = now;
  }
  schedule();
}

function setLifecycle(nextVisible, nextBusy) {
  if (nextVisible === visible && nextBusy === gpuBusy) return;
  visible = nextVisible;
  gpuBusy = nextBusy;
  $("busy").hidden = !gpuBusy;
  lastTick = countedSince = performance.now();
  counted = 0;
  if (!visible) fps = undefined;
  schedule();
}

// ---------------------------------------------------------------- uniforms

let values = {};
let specs = [];
const NUMBER = "([-+]?(?:\\d+\\.?\\d*|\\.\\d+)(?:[eE][-+]?\\d+)?)";
const DIRECTIVE = new RegExp(
  `^[ \\t]*//[ \\t]*@uniform[ \\t]+([A-Za-z_]\\w*)[ \\t]+${NUMBER}[ \\t]+${NUMBER}[ \\t]+${NUMBER}[ \\t]*\\r?$`,
  "gm",
);

function parseSpecs(text) {
  const found = new Map();
  for (const [, name, a, b, c] of text.matchAll(DIRECTIVE)) {
    const min = Number(a),
      max = Number(b);
    if (min < max)
      found.set(name, {
        name,
        min,
        max,
        initial: Math.min(max, Math.max(min, Number(c))),
      });
  }
  return [...found.values()];
}

function applySpecs(next) {
  const before = new Map(specs.map((s) => [s.name, s]));
  const merged = {};
  for (const s of next) {
    const value = values[s.name];
    // Values the user never moved follow edits to the document defaults.
    const untouched = before.get(s.name)?.initial === value;
    merged[s.name] =
      !Number.isFinite(value) || untouched
        ? s.initial
        : Math.min(s.max, Math.max(s.min, value));
  }
  const same = JSON.stringify(specs) === JSON.stringify(next);
  specs = next;
  values = merged;
  if (same) syncSliders();
  else drawSliders();
}

const rows = new Map();
function drawSliders() {
  rows.clear();
  $("sliders").replaceChildren(
    ...specs.map((s) => {
      const label = document.createElement("label"),
        name = document.createElement("span"),
        input = document.createElement("input"),
        output = document.createElement("output");
      name.textContent = s.name.replace(/^u_/, "");
      label.title = s.name + " · 두 번 눌러 기본값으로";
      input.type = "range";
      input.min = s.min;
      input.max = s.max;
      input.step = "any";
      input.oninput = () => {
        values[s.name] = input.valueAsNumber;
        syncSliders();
        persist();
      };
      label.ondblclick = () => {
        values[s.name] = s.initial;
        syncSliders();
        persist();
      };
      // Continuous sliders need an explicit keyboard increment.
      input.onkeydown = (e) => {
        const direction = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1 }[e.key];
        if (!direction || e.altKey || e.ctrlKey || e.metaKey) return;
        e.preventDefault();
        const next = values[s.name] + ((s.max - s.min) / (e.shiftKey ? 10 : 100)) * direction;
        values[s.name] = Math.min(s.max, Math.max(s.min, next));
        syncSliders();
        persist();
      };
      label.append(name, input, output);
      rows.set(s.name, { ...s, input, output });
      return label;
    }),
  );
  syncSliders();
}
function syncSliders() {
  for (const [name, { min, max, input, output }] of rows) {
    const value = values[name];
    input.value = value;
    input.style.setProperty("--fill", ((value - min) / (max - min)) * 100 + "%");
    output.textContent = value.toFixed(max - min < 1 ? 3 : 2);
  }
}

// ---------------------------------------------------------------- compile

let errors = [];
function compile(text, path) {
  if (!gl) {
    errors = ["WebGL2를 사용할 수 없습니다"];
    showErrors();
    return;
  }
  if (gl.isContextLost()) return;
  try {
    const program = build(text.replace(/^\uFEFF/, ""));
    if (live?.program) gl.deleteProgram(live.program);
    const count = gl.getProgramParameter(program, gl.ACTIVE_UNIFORMS);
    const uniforms = Array.from({ length: count }, (_, i) => {
      const { name, type } = gl.getActiveUniform(program, i);
      return { name, type, location: gl.getUniformLocation(program, name) };
    });
    live = { program, text, path, uniforms, revision: text === saved ? revision : undefined };
    applySpecs(parseSpecs(text));
    resetFeedback();
    errors = [];
  } catch (e) {
    // The previous program keeps rendering.
    errors = e.message
      .replaceAll("\0", "")
      .split("\n")
      .map((line) => line.trim())
      .filter(Boolean)
      .slice(0, 20);
  }
  showErrors();
}
function showErrors() {
  const box = $("error");
  box.hidden = !errors.length;
  box.textContent =
    errors.slice(0, 3).join("\n") +
    (errors.length > 3 ? `\n외 ${errors.length - 3}개` : "");
  report();
}
function report() {
  if (!(context?.sdkVersion >= 2)) return;
  send({
    type: "sietch:diagnostics",
    docPath,
    ok: !errors.length,
    errors,
    fps: fps && Math.round(fps * 10) / 10,
    uniforms: { ...values },
  });
}
setInterval(() => visible && live && report(), 3000);

// ---------------------------------------------------------------- document

let docPath = DEFAULT_DOC;
let saved = null; // content of `revision` on disk
let revision;
let writing = null; // promise of the write in flight
let conflict = null;
let editTimer = 0;
const code = $("code");

function adopt(doc) {
  saved = doc.content;
  revision = doc.revision;
  setConflict(null);
  if (code.value !== doc.content.replace(/\r\n?/g, "\n")) {
    const { scrollTop, selectionStart } = code;
    code.value = doc.content;
    code.setSelectionRange(selectionStart, selectionStart);
    code.scrollTop = scrollTop;
  }
  $("doc").textContent = $("doc").title = docPath;
  if (live?.text === saved && live.path === docPath && !errors.length)
    live.revision = revision;
  else compile(saved, docPath);
}
// Textareas normalize line endings, so a CRLF document is not an edit.
const dirty = () =>
  saved !== null && code.value !== saved.replace(/\r\n?/g, "\n");
function setConflict(doc) {
  conflict = doc;
  $("conflict").hidden = !doc;
  if (doc) showDrawer(true);
}

async function openDocument(path) {
  await flush();
  // An unsaved draft stays put until the user resolves it.
  if (dirty()) throw Error("저장되지 않은 GLSL 편집을 먼저 해결하세요");
  const paths = await request("docList");
  let doc = paths.includes(path) ? await request("docRead", { path }) : null;
  if (!doc) {
    if (path !== DEFAULT_DOC) {
      toast(path + " 문서를 찾을 수 없어 기본 셰이더를 엽니다", "error");
      return openDocument(DEFAULT_DOC);
    }
    doc = await request("docWrite", { path, content: STARTER });
  }
  docPath = path;
  adopt(doc);
}

/** Reads the document again so late or reordered change events cannot win. */
async function syncDocument() {
  if (writing || saved === null) return;
  const path = docPath;
  const doc = await request("docRead", { path });
  if (!doc || path !== docPath || writing || doc.revision === revision) return;
  if (dirty() && code.value !== doc.content) {
    clearTimeout(editTimer);
    editTimer = 0;
    setConflict(doc);
  } else adopt(doc);
}

async function write(content, expectedRevision) {
  try {
    const doc = await request("docWrite", {
      path: docPath,
      content,
      expectedRevision,
    });
    saved = content;
    revision = doc.revision;
    if (live?.text === content) live.revision = revision;
    setConflict(null);
  } finally {
    writing = null;
  }
}
async function save(expectedRevision) {
  if (writing) await writing.catch(() => {});
  expectedRevision ??= revision;
  if (writing || !dirty()) return;
  writing = write(code.value, expectedRevision);
  await writing;
  // Pick up typing or outside edits that arrived while writing.
  if (dirty()) await save();
  else await syncDocument();
}
/** Writes a pending edit. A failure leaves the draft in the editor. */
async function flush() {
  clearTimeout(editTimer);
  editTimer = 0;
  if (conflict) return;
  try {
    await save();
  } catch (e) {
    await syncDocument().catch(() => {});
    if (!conflict) toast("GLSL 저장 실패: " + e.message, "error");
  }
}
code.oninput = () => {
  clearTimeout(editTimer);
  editTimer = setTimeout(() => {
    editTimer = 0;
    compile(code.value, docPath);
    void flush();
  }, 400);
};
$("takeTheirs").onclick = () => conflict && adopt(conflict);
$("keepMine").onclick = () => {
  const { revision: theirs } = conflict;
  setConflict(null);
  compile(code.value, docPath);
  save(theirs).catch((e) => toast("GLSL 저장 실패: " + e.message, "error"));
};

function showDrawer(open) {
  $("drawer").hidden = !open;
  $("toggleCode").setAttribute("aria-pressed", String(open));
}
$("toggleCode").onclick = () => {
  showDrawer($("drawer").hidden);
  if (!$("drawer").hidden) code.focus();
};

// ---------------------------------------------------------------- persistence

let restoredFrom; // own artifact whose recipe the current state already reflects
let persistTimer = 0;
function persist() {
  clearTimeout(persistTimer);
  persistTimer = setTimeout(flushPersist, 250);
}
function flushPersist() {
  if (!persistTimer) return;
  clearTimeout(persistTimer);
  persistTimer = 0;
  request("storageSet", {
    key: "state",
    scope: "space",
    value: { docPath, uniforms: { ...values }, restoredFrom },
  }).catch((e) => console.warn("State not saved:", e.message));
}
window.addEventListener("blur", flushPersist);
window.addEventListener("pagehide", flushPersist);

function applyUniforms(next) {
  if (!next || typeof next !== "object") return;
  for (const [name, { min, max }] of rows)
    if (Number.isFinite(next[name]))
      values[name] = Math.min(max, Math.max(min, next[name]));
  syncSliders();
}

// ---------------------------------------------------------------- source image

let input = null; // artifact ID actually feeding u_image
let sourceKey;
let selectionToken = 0;

function fallback() {
  const c = document.createElement("canvas");
  c.width = 1280;
  c.height = 720;
  const g = c.getContext("2d");
  const base = g.createLinearGradient(0, 0, c.width, c.height);
  base.addColorStop(0, "#1b1b1f");
  base.addColorStop(0.55, "#55555c");
  base.addColorStop(1, "#c9c9ce");
  g.fillStyle = base;
  g.fillRect(0, 0, c.width, c.height);
  g.lineWidth = 2;
  for (let i = 1; i < 14; i++) {
    g.strokeStyle = `rgba(255,255,255,${0.3 - i * 0.018})`;
    g.beginPath();
    g.arc(c.width * 0.62, c.height * 0.45, i * 46, 0, Math.PI * 2);
    g.stroke();
  }
  return c;
}

async function loadImage(url) {
  const image = new Image();
  image.src = url;
  await image.decode();
  const limit = Math.min(MAX_SIDE, gl?.getParameter(gl.MAX_TEXTURE_SIZE) || MAX_SIDE);
  const w = image.naturalWidth || 1024,
    h = image.naturalHeight || 1024;
  const scale = Math.min(1, limit / Math.max(w, h));
  const c = document.createElement("canvas");
  c.width = Math.max(1, Math.round(w * scale));
  c.height = Math.max(1, Math.round(h * scale));
  const g = c.getContext("2d");
  g.imageSmoothingQuality = "high";
  g.drawImage(image, 0, 0, c.width, c.height);
  return c;
}

const mediaUrl = (id) =>
  `${context.urls.mediaBaseUrl}/${encodeURIComponent(id)}?space=${encodeURIComponent(context.spaceDir)}`;
const recipeOf = (artifact) => {
  const metadata = artifact?.recipe?.metadata;
  return metadata?.pluginId === PLUGIN_ID && metadata.panelId === PANEL_ID
    ? metadata
    : null;
};

/** Own captures continue from their original input, not from the baked result. */
async function setSource(artifact) {
  const token = ++selectionToken;
  const recipe = recipeOf(artifact);
  const candidates = [];
  if (artifact) {
    if (recipe && "sourceId" in recipe) candidates.push(recipe.sourceId);
    candidates.push(artifact.id);
  } else candidates.push(null);
  const key = JSON.stringify(candidates[0]);
  if (key === sourceKey) return;
  for (const id of candidates) {
    let next;
    try {
      if (id === null) next = fallback();
      else if (context.urls) next = await loadImage(mediaUrl(id));
      else throw Error("미디어 URL 없음");
    } catch {
      continue; // the original may have been deleted
    }
    if (token !== selectionToken) return;
    source = next;
    input = id;
    sourceKey = key;
    if (gl) upload();
    return;
  }
  if (token !== selectionToken) return;
  toast("선택한 이미지를 불러오지 못했습니다", "error");
  source = fallback();
  input = null;
  sourceKey = undefined;
  if (gl) upload();
}

async function restore(artifact, path) {
  const recipe = recipeOf(artifact);
  const target = path || recipe?.docPath || docPath;
  if (target !== docPath || saved === null) await openDocument(target);
  if (recipe) {
    applyUniforms(recipe.uniforms);
    if (Number.isFinite(recipe.time)) clock = recipe.time;
    resetFeedback();
    restoredFrom = artifact.id;
  }
  persist();
}

// ---------------------------------------------------------------- output

const post = async (url, blob, meta) => {
  const response = await fetch(url, {
    method: "POST",
    headers: {
      "Content-Type": "image/png",
      "X-Sietch-Meta": encodeURIComponent(
        JSON.stringify({
          spaceDir: context.spaceDir,
          pluginId: PLUGIN_ID,
          panelId: PANEL_ID,
          ...meta,
        }),
      ),
    },
    body: blob,
  });
  if (!response.ok)
    throw Error((await response.text()) || "HTTP " + response.status);
  return response.json();
};

$("commit").onclick = async () => {
  $("commit").disabled = true;
  try {
    const uniforms = { ...values };
    const time = Math.round(clock * 1000) / 1000;
    const parent = input;
    const blob = await capture();
    await flush();
    const artifact = await post(context.urls.commitUrl, blob, {
      filename: "shader-probe.png",
      parentIds: parent ? [parent] : [],
      label: "Shader Probe FX",
      method: "Shader Probe FX",
      summary: "WebGL2 GLSL live FX capture",
      stage: "final",
      docPath: live.path,
      docRevision: live.revision,
      uniforms,
      metadata: { pluginId: PLUGIN_ID, sourceId: parent, time },
    });
    restoredFrom = artifact.id;
    persist();
    send({ type: "sietch:focusArtifact", artifactId: artifact.id });
    toast("캔버스에 추가했습니다");
  } catch (e) {
    toast("커밋 실패: " + e.message, "error");
  } finally {
    $("commit").disabled = !canCommit();
  }
};
const canCommit = () => !!(gl && context?.urls && live);
$("reset").onclick = resetFeedback;

async function answerSnapshot(requestId) {
  if (!context?.urls) return;
  try {
    await post(context.urls.snapshotUrl, await capture(), {
      requestId,
      docPath: live.path,
      revision: live.revision,
    });
  } catch (e) {
    console.warn("Snapshot failed:", e.message);
  }
}

// ---------------------------------------------------------------- messages

let selectedId; // undefined until the first context
function onContext(data) {
  const boot = !context || context.spaceDir !== data.spaceDir;
  context = data;
  for (const [key, value] of Object.entries(data.cssVars || {}))
    if (key.startsWith("--"))
      document.documentElement.style.setProperty(key, value);
  setLifecycle(visible, !!data.gpuBusy);
  const artifact = (data.selection || []).find((a) => a.mediaKind === "image");
  const changed = boot || artifact?.id !== selectedId;
  selectedId = artifact?.id;
  if (boot) enqueue(() => start(data.activeDocPath));
  if (changed) {
    enqueue(async () => {
      if (artifact?.id !== selectedId) return;
      await setSource(artifact);
      if (recipeOf(artifact) && artifact.id !== restoredFrom)
        await restore(artifact);
    });
  }
}

async function start(activeDocPath) {
  let state = null;
  try {
    state = await request("storageGet", { key: "state", scope: "space" });
  } catch (e) {
    console.warn("State not restored:", e.message);
  }
  restoredFrom = state?.restoredFrom;
  try {
    await openDocument(activeDocPath || state?.docPath || DEFAULT_DOC);
  } catch (e) {
    // Without document storage the starter still renders, read-only.
    code.value = STARTER;
    code.readOnly = true;
    $("doc").textContent = "문서 저장소 없음";
    compile(STARTER, DEFAULT_DOC);
    console.warn("Document unavailable:", e.message);
  }
  applyUniforms(state?.uniforms);
  $("commit").disabled = !canCommit();
}

window.addEventListener("message", ({ source: from, origin, data }) => {
  if (from !== window.parent || !data || typeof data !== "object") return;
  if (hostOrigin === "*") {
    if (/^https?:/.test(origin)) hostOrigin = origin;
  } else if (origin !== hostOrigin) return;
  switch (data.type) {
    case "sietch:context":
      return onContext(data);
    case "sietch:response": {
      const task = pending.get(data.requestId);
      if (!task) return;
      pending.delete(data.requestId);
      clearTimeout(task.timer);
      if (data.ok) task.resolve(data.result);
      else task.reject(Error(data.error?.message || data.error || "요청 실패"));
      return;
    }
    case "sietch:docChanged":
      if (data.doc?.path === docPath && data.doc.revision !== revision)
        syncDocument().catch((e) => console.warn(e.message));
      return;
    case "sietch:lifecycle":
      return setLifecycle(!!data.visible, !!data.gpuBusy);
    case "sietch:snapshotRequest":
      return void answerSnapshot(data.requestId);
    case "sietch:openDoc":
      enqueue(() =>
        restore(
          (context?.selection || []).find((a) => a.id === data.artifactId),
          data.path,
        ),
      );
  }
});

window.addEventListener("keydown", (e) => {
  // The scratchpad (Alt+S, Alt+Shift+S) and the command palette (Ctrl/Cmd+K) also open while typing.
  const anywhere =
    (e.altKey && !e.ctrlKey && !e.metaKey && e.code === "KeyS") ||
    ((e.ctrlKey || e.metaKey) && !e.altKey && e.code === "KeyK");
  if (e.repeat || (!anywhere && (!e.altKey || e.isComposing || e.target === code))) return;
  // Alt+Left would otherwise navigate the frame back.
  if (anywhere || e.key.startsWith("Arrow") || /^(KeyZ|Digit[1-9]|Backquote)$/.test(e.code)) e.preventDefault();
  const { key, code: physical, altKey, shiftKey, ctrlKey, metaKey } = e;
  send({ type: "sietch:keydown", key, code: physical, altKey, shiftKey, ctrlKey, metaKey });
});

// ---------------------------------------------------------------- start

function initGl() {
  blit = build(BLIT);
  gl.bindVertexArray(gl.createVertexArray());
  imageTexture = targets = null;
  const info = gl.getExtension("WEBGL_debug_renderer_info");
  const name = String(
    gl.getParameter(info ? info.UNMASKED_RENDERER_WEBGL : gl.RENDERER),
  );
  $("gpu").title = name;
  $("gpu").textContent =
    name
      .match(/^ANGLE \([^,]+, (.+?)(?: \(0x| Direct3D|,|\)$)/)?.[1]
      .replace("ANGLE Metal Renderer: ", "") || name;
}
$("secure").textContent = "SEC: " + (isSecureContext ? "Y" : "N");
$("secure").title = "isSecureContext";
$("wgpu").textContent = "WGPU: " + ("gpu" in navigator ? "Y" : "N");
$("wgpu").title = "WebGPU";
if (gl) {
  canvas.addEventListener("webglcontextlost", (e) => {
    e.preventDefault();
    schedule();
  });
  canvas.addEventListener("webglcontextrestored", () => {
    initGl();
    const { text, path } = live || {};
    live = null;
    if (source) upload();
    if (text) compile(text, path);
    schedule();
  });
  initGl();
  lastTick = countedSince = performance.now();
  schedule();
} else compile("", docPath);
send({ type: "sietch:ready" });
