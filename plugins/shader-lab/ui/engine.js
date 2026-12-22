"use strict";
// WebGL2 engine: source upload, intermediate passes, feedback, history ring and
// the active document shader. It knows nothing about the host or the DOM layout.
(() => {
  const lab = (window.ShaderLab ??= {});

  const MAX_SIDE = 1920; // output
  const MIN_SIDE = 960;
  const MAX_SOURCE = 2048; // uploaded still images
  const NOISE = [480, 270];
  const LAYERS = 16;
  const RING_W = 960; // history layers never exceed 960 x 540 pixels
  const RING_H = 540;
  const THUMB_H = 72;
  const THUMB_MS = 125;
  const MAX_INSTANCES = 70000;

  // Sliders with these names drive engine passes. Documents may leave them out.
  const DEFAULTS = {
    uNoiseScale: 3, uNoiseSpeed: 0.25, uHistoryStep: 2,
    uGrid: 128, uSize: 0.8, uDepth: 0.35, uRound: 1,
    uOrbit: 0, uTilt: 0, uDistance: 1.9, uWave: 1,
  };
  const BUILTINS = new Set([
    "uResolution", "uTime", "uDelta", "uFrame", "uSource", "uPrev", "uNoise", "uPointer",
    "uLfo", "uLfoOut", "uAudio", "uBeat", "uInstances",
    "uHistory", "uHistoryHead", "uHistoryCount", "uHistoryPhase",
  ]);

  const VERTEX = `#version 300 es
out vec2 vUv;
void main() {
  vUv = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
  gl_Position = vec4(vUv * 2.0 - 1.0, 0.0, 1.0);
}`;

  const BLIT = `#version 300 es
precision highp float;
uniform sampler2D uTex;
uniform float uFlip;
in vec2 vUv;
out vec4 fragColor;
void main() {
  fragColor = vec4(texture(uTex, vec2(vUv.x, mix(vUv.y, 1.0 - vUv.y, uFlip))).rgb, 1.0);
}`;

  // Shown while no Canvas media is selected. It moves so time effects have input.
  const PROCEDURAL = `#version 300 es
precision highp float;
uniform float uTime;
uniform vec2 uResolution;
in vec2 vUv;
out vec4 fragColor;
void main() {
  vec2 p = (vUv - 0.5) * vec2(uResolution.x / uResolution.y, 1.0);
  float shade = 0.05 + 0.09 * vUv.y;
  for (int i = 0; i < 5; i++) {
    float f = float(i);
    float t = uTime * (0.35 + f * 0.07) + f * 1.9;
    vec2 q = p - vec2(cos(t) * (0.25 + f * 0.09), sin(t * 1.3) * (0.14 + f * 0.05));
    float r = 0.07 + 0.026 * f;
    float d = length(q);
    float body = smoothstep(r, r - 0.004, d);
    float light = 0.35 + 0.6 * clamp(dot(q / r, normalize(vec2(-0.5, 0.8))) * 0.5 + 0.5, 0.0, 1.0);
    shade = mix(shade, light, body);
    shade += 0.35 * smoothstep(0.003, 0.0, abs(d - r - 0.03));
  }
  fragColor = vec4(vec3(shade) * vec3(1.0, 1.0, 1.02), 1.0);
}`;

  // xy: curl flow, z: fbm (both remapped to 0..1), w: source brightness.
  const NOISE_FRAGMENT = `#version 300 es
precision highp float;
uniform sampler2D uSource;
uniform vec2 uResolution;
uniform float uNoiseScale;
uniform float uPhase;
in vec2 vUv;
out vec4 fragColor;
float hash(vec3 p) {
  p = fract(p * 0.1031);
  p += dot(p, p.zyx + 31.32);
  return fract((p.x + p.y) * p.z);
}
float noise(vec3 p) {
  vec3 i = floor(p), f = fract(p);
  f = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
  vec2 e = vec2(0.0, 1.0);
  return mix(
    mix(mix(hash(i), hash(i + e.yxx), f.x), mix(hash(i + e.xyx), hash(i + e.yyx), f.x), f.y),
    mix(mix(hash(i + e.xxy), hash(i + e.yxy), f.x), mix(hash(i + e.xyy), hash(i + e.yyy), f.x), f.y),
    f.z);
}
float fbm(vec2 p) {
  float sum = 0.0, amp = 0.5;
  vec3 q = vec3(p, uPhase);
  for (int i = 0; i < 5; i++) {
    sum += amp * noise(q);
    q = q * 2.02 + vec3(17.1, 9.2, 3.7);
    amp *= 0.5;
  }
  return sum / 0.96875;
}
void main() {
  vec2 p = vUv * vec2(uResolution.x / uResolution.y, 1.0) * uNoiseScale;
  float e = 0.12;
  float c = fbm(p), x = fbm(p + vec2(e, 0.0)), y = fbm(p + vec2(0.0, e));
  vec2 curl = vec2(y - c, c - x) / e;
  float luma = dot(texture(uSource, vUv).rgb, vec3(0.2126, 0.7152, 0.0722));
  fragColor = vec4(clamp(curl * 0.5 + 0.5, 0.0, 1.0), clamp((c - 0.5) * 1.6 + 0.5, 0.0, 1.0), luma);
}`;

  const INSTANCE_VERTEX = `#version 300 es
precision highp float;
uniform sampler2D uSource;
uniform vec2 uResolution, uCells;
uniform float uTime, uBeat, uSize, uDepth, uOrbit, uTilt, uDistance, uWave;
uniform vec4 uAudio;
out vec2 vCorner;
out vec3 vColor;
void main() {
  int columns = int(uCells.x);
  vec2 uv = (vec2(gl_InstanceID % columns, gl_InstanceID / columns) + 0.5) / uCells;
  float aspect = uResolution.x / uResolution.y;
  vec3 color = textureLod(uSource, uv, 0.0).rgb;
  float luma = dot(color, vec3(0.2126, 0.7152, 0.0722));
  vec3 p = vec3((uv - 0.5) * vec2(aspect, 1.0), 0.0);
  float ripple = sin(length(p.xy) * 16.0 - uTime * 5.0);
  p.z = (luma - 0.5) * uDepth +
    uWave * (ripple * uAudio.w * 0.08 + luma * (uAudio.x * 0.22 + uBeat * 0.12));
  float c = cos(uOrbit), s = sin(uOrbit);
  p = vec3(c * p.x + s * p.z, p.y, c * p.z - s * p.x);
  c = cos(uTilt); s = sin(uTilt);
  p = vec3(p.x, c * p.y - s * p.z, s * p.y + c * p.z);
  vCorner = vec2(gl_VertexID & 1, gl_VertexID >> 1) * 2.0 - 1.0;
  float cell = 0.5 / uCells.y;
  p.xy += vCorner * cell * uSize * (0.35 + 0.85 * luma + uWave * uAudio.y * 0.4);
  vColor = color * (1.0 + p.z * 0.5);
  float w = max(uDistance - p.z, 0.001);
  const float FOCAL = 3.4, NEAR = 0.05, FAR = 12.0;
  gl_Position = vec4(p.x * FOCAL / aspect, p.y * FOCAL,
    (w * (FAR + NEAR) - 2.0 * FAR * NEAR) / (FAR - NEAR), w);
}`;
  const INSTANCE_FRAGMENT = `#version 300 es
precision highp float;
uniform float uRound;
in vec2 vCorner;
in vec3 vColor;
out vec4 fragColor;
void main() {
  // Between a square and a disc. Alpha becomes MSAA coverage.
  float square = max(abs(vCorner.x), abs(vCorner.y));
  float d = mix(square, length(vCorner), uRound);
  float edge = max(fwidth(d), 1e-4);
  float alpha = clamp((1.0 - d) / edge + 0.5, 0.0, 1.0);
  if (alpha < 0.05) discard;
  fragColor = vec4(vColor, alpha);
}`;

  const NUMBER = "([-+]?(?:\\d+\\.?\\d*|\\.\\d+)(?:[eE][-+]?\\d+)?)";
  const DIRECTIVE = new RegExp(
    `^[ \\t]*//[ \\t]*@uniform[ \\t]+([A-Za-z_]\\w*)[ \\t]+${NUMBER}[ \\t]+${NUMBER}[ \\t]+${NUMBER}(?:[ \\t]+(.*?))?[ \\t]*\\r?$`,
    "gm",
  );

  /** Reads "// @uniform uName min max default Label" lines. */
  lab.parseUniforms = function parseUniforms(text) {
    const found = new Map();
    for (const [, name, a, b, c, label] of text.matchAll(DIRECTIVE)) {
      const min = Number(a), max = Number(b);
      if (!(min < max) || BUILTINS.has(name) || found.size >= 48) continue;
      found.set(name, {
        name, min, max,
        initial: Math.min(max, Math.max(min, Number(c))),
        label: label || name.replace(/^u_?(?=[A-Z])/, ""),
      });
    }
    return [...found.values()];
  };

  class ShaderError extends Error {
    constructor(log) {
      super(log);
      this.lines = String(log)
        .replaceAll("\0", "")
        .split("\n")
        .map((line) => line.trim())
        .filter(Boolean)
        .slice(0, 20);
    }
  }

  lab.createEngine = function createEngine(canvas, hooks = {}) {
    const gl = canvas.getContext("webgl2", {
      alpha: false, antialias: false, depth: false, powerPreference: "high-performance",
    });
    if (!gl) return null;

    let float = false;
    let programs = {};
    let blank, blankArray;
    let source = { kind: "none", width: 1280, height: 720 };
    let sourceTarget = null; // procedural source
    let sourceTexture = null; // uploaded source
    let videoTime = -1;
    let targets = null;
    let layout = "";
    let noise = null;
    let instances = null;
    let ring = null;
    let atlas = null;
    let live = null;
    let clock = 0;
    let frame = 0;
    let noisePhase = 0;
    let thumbs = false;
    let thumbsAt = 0;

    // ---------------------------------------------------------- GL helpers

    function build(vertex, fragment) {
      const program = gl.createProgram();
      const shaders = [];
      try {
        for (const [type, text] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]]) {
          const shader = gl.createShader(type);
          shaders.push(shader);
          gl.shaderSource(shader, text);
          gl.compileShader(shader);
          if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS))
            throw new ShaderError(gl.getShaderInfoLog(shader) || "셰이더 컴파일 실패");
          gl.attachShader(program, shader);
        }
        gl.linkProgram(program);
        if (!gl.getProgramParameter(program, gl.LINK_STATUS))
          throw new ShaderError(gl.getProgramInfoLog(program) || "셰이더 링크 실패");
      } catch (e) {
        gl.deleteProgram(program);
        throw e;
      } finally {
        shaders.forEach((shader) => gl.deleteShader(shader));
      }
      const uniforms = new Map();
      const count = gl.getProgramParameter(program, gl.ACTIVE_UNIFORMS);
      for (let i = 0; i < count; i++) {
        const { name, type, size } = gl.getActiveUniform(program, i);
        const location = gl.getUniformLocation(program, name);
        if (location) uniforms.set(name, { type, size, location });
      }
      return { program, uniforms };
    }

    function texture(width, height, format, wrap = gl.MIRRORED_REPEAT) {
      const tex = gl.createTexture();
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, tex);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, wrap);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, wrap);
      if (width) gl.texStorage2D(gl.TEXTURE_2D, 1, format, width, height);
      return tex;
    }

    /** Framebuffer whose attachment points equal the shader output locations. */
    function target(width, height, attachments) {
      const framebuffer = gl.createFramebuffer();
      gl.bindFramebuffer(gl.FRAMEBUFFER, framebuffer);
      const buffers = [];
      const textures = {};
      for (const [name, { location, format }] of Object.entries(attachments)) {
        while (buffers.length <= location) buffers.push(gl.NONE);
        buffers[location] = gl.COLOR_ATTACHMENT0 + location;
        textures[name] = texture(width, height, format);
        gl.framebufferTexture2D(gl.FRAMEBUFFER, buffers[location], gl.TEXTURE_2D, textures[name], 0);
      }
      gl.drawBuffers(buffers);
      clear();
      return { framebuffer, width, height, ...textures, textures };
    }
    function release(t) {
      if (!t) return;
      gl.deleteFramebuffer(t.framebuffer);
      Object.values(t.textures).forEach((tex) => gl.deleteTexture(tex));
    }
    function clear() {
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT);
    }
    const hdr = () => (float ? gl.RGBA16F : gl.RGBA8);

    /** Uploads values by the declared GLSL type, so `float uFrame` also works. */
    function draw({ program, uniforms }, values, samplers, output, instanced = 0) {
      gl.useProgram(program);
      let unit = 0;
      for (const [name, { type, location, size }] of uniforms) {
        if (type === gl.SAMPLER_2D || type === gl.SAMPLER_2D_ARRAY) {
          const array = type === gl.SAMPLER_2D_ARRAY;
          const tex = samplers[name];
          gl.activeTexture(gl.TEXTURE0 + unit);
          gl.bindTexture(
            array ? gl.TEXTURE_2D_ARRAY : gl.TEXTURE_2D,
            tex && array === (name === "uHistory") ? tex : array ? blankArray : blank,
          );
          gl.uniform1i(location, unit++);
          continue;
        }
        if (size > 1) continue; // user arrays keep their zero values
        const value = values[name];
        if (value === undefined) continue;
        const v = typeof value === "number" ? [value, 0, 0, 0] : [...value, 0, 0, 0];
        if (type === gl.FLOAT) gl.uniform1f(location, v[0]);
        else if (type === gl.INT || type === gl.BOOL) gl.uniform1i(location, Math.round(v[0]));
        else if (type === gl.UNSIGNED_INT) gl.uniform1ui(location, Math.max(0, Math.round(v[0])));
        else if (type === gl.FLOAT_VEC2) gl.uniform2f(location, v[0], v[1]);
        else if (type === gl.FLOAT_VEC3) gl.uniform3f(location, v[0], v[1], v[2]);
        else if (type === gl.FLOAT_VEC4) gl.uniform4f(location, v[0], v[1], v[2], v[3]);
      }
      gl.bindFramebuffer(gl.FRAMEBUFFER, output.framebuffer);
      gl.viewport(output.x || 0, 0, output.width, output.height);
      if (instanced) gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, instanced);
      else gl.drawArrays(gl.TRIANGLES, 0, 3);
    }
    const blit = (tex, output, flip = 0) =>
      draw(programs.blit, { uFlip: flip }, { uTex: tex }, output);

    // ---------------------------------------------------------- setup

    function init() {
      float = !!gl.getExtension("EXT_color_buffer_float");
      gl.bindVertexArray(gl.createVertexArray());
      gl.disable(gl.DITHER);
      programs = {
        blit: build(VERTEX, BLIT),
        procedural: build(VERTEX, PROCEDURAL),
        noise: build(VERTEX, NOISE_FRAGMENT),
        instances: build(INSTANCE_VERTEX, INSTANCE_FRAGMENT),
      };
      blank = texture(1, 1, gl.RGBA8);
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4));
      blankArray = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D_ARRAY, blankArray);
      gl.texStorage3D(gl.TEXTURE_2D_ARRAY, 1, gl.RGBA8, 1, 1, 1);
      sourceTarget = sourceTexture = targets = noise = instances = ring = atlas = live = null;
      layout = "";
    }

    function resize() {
      const { width, height } = source;
      const long = Math.max(width, height);
      const scale = Math.min(MAX_SIDE, Math.max(MIN_SIDE, long)) / long;
      // Even sizes keep video encoders happy.
      const even = (n) => Math.max(2, Math.round((n * scale) / 2) * 2);
      const w = even(width), h = even(height);
      if (canvas.width === w && canvas.height === h && targets) return;
      canvas.width = w;
      canvas.height = h;
      freeRing();
      freeInstances();
      freeAtlas();
      if (live) allocate();
    }

    const attachmentsOf = ({ feedback, history }) => ({
      color: { location: 0, format: hdr() },
      ...(feedback > 0 && { feedback: { location: feedback, format: hdr() } }),
      ...(history > 0 && { history: { location: history, format: gl.RGBA8 } }),
    });

    function allocate() {
      targets?.forEach(release);
      const attachments = attachmentsOf(live);
      targets = [0, 1].map(() => target(canvas.width, canvas.height, attachments));
      layout = JSON.stringify(attachments);
    }

    // ---------------------------------------------------------- source

    function setSource(next) {
      source = next || { kind: "none", width: 1280, height: 720 };
      if (gl.isContextLost()) return;
      if (sourceTexture) gl.deleteTexture(sourceTexture);
      sourceTexture = null;
      videoTime = -1;
      if (source.kind !== "none") sourceTexture = texture();
      if (source.kind === "image") uploadSource();
      resize();
      reset();
    }
    function uploadSource() {
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, sourceTexture);
      gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source.element);
      gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
    }
    function currentSource() {
      if (source.kind === "none") {
        sourceTarget ??= target(1280, 720, { color: { location: 0, format: gl.RGBA8 } });
        draw(programs.procedural, { uTime: clock, uResolution: [1280, 720] }, {}, sourceTarget);
        return sourceTarget.color;
      }
      if (source.kind === "video") {
        const video = source.element;
        if (video.readyState >= 2 && video.currentTime !== videoTime) {
          videoTime = video.currentTime;
          uploadSource();
        }
        if (videoTime < 0) return blank;
      }
      return sourceTexture;
    }

    // ---------------------------------------------------------- passes

    function drawNoise(values, src) {
      noise ??= target(...NOISE, { color: { location: 0, format: hdr() } });
      draw(
        programs.noise,
        {
          uResolution: [canvas.width, canvas.height],
          uNoiseScale: values.uNoiseScale ?? DEFAULTS.uNoiseScale,
          uPhase: noisePhase,
        },
        { uSource: src },
        noise,
      );
      return noise.color;
    }

    function freeInstances() {
      if (!instances) return;
      release(instances);
      gl.deleteFramebuffer(instances.multi);
      instances.buffers.forEach((b) => gl.deleteRenderbuffer(b));
      instances = null;
    }
    function drawInstances(values, builtins, src) {
      const { width, height } = canvas;
      if (!instances) {
        instances = target(width, height, { color: { location: 0, format: gl.RGBA8 } });
        const samples = Math.min(4, gl.getParameter(gl.MAX_SAMPLES));
        instances.multi = gl.createFramebuffer();
        gl.bindFramebuffer(gl.FRAMEBUFFER, instances.multi);
        instances.buffers = [
          [gl.RGBA8, gl.COLOR_ATTACHMENT0],
          [gl.DEPTH_COMPONENT24, gl.DEPTH_ATTACHMENT],
        ].map(([format, attachment]) => {
          const buffer = gl.createRenderbuffer();
          gl.bindRenderbuffer(gl.RENDERBUFFER, buffer);
          gl.renderbufferStorageMultisample(gl.RENDERBUFFER, samples, format, width, height);
          gl.framebufferRenderbuffer(gl.FRAMEBUFFER, attachment, gl.RENDERBUFFER, buffer);
          return buffer;
        });
      }
      // uGrid counts cells along the long side.
      const aspect = width / height;
      const grid = Math.max(1, Math.round(values.uGrid ?? DEFAULTS.uGrid));
      const cells = aspect >= 1
        ? [grid, Math.max(1, Math.round(grid / aspect))]
        : [Math.max(1, Math.round(grid * aspect)), grid];
      const count = Math.min(MAX_INSTANCES, cells[0] * cells[1]);

      gl.bindFramebuffer(gl.FRAMEBUFFER, instances.multi);
      gl.enable(gl.DEPTH_TEST);
      gl.enable(gl.SAMPLE_ALPHA_TO_COVERAGE);
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
      draw(
        programs.instances,
        { ...DEFAULTS, ...values, ...builtins, uCells: cells },
        { uSource: src },
        { framebuffer: instances.multi, width, height },
        count,
      );
      gl.disable(gl.SAMPLE_ALPHA_TO_COVERAGE);
      gl.disable(gl.DEPTH_TEST);
      gl.bindFramebuffer(gl.READ_FRAMEBUFFER, instances.multi);
      gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, instances.framebuffer);
      gl.blitFramebuffer(0, 0, width, height, 0, 0, width, height, gl.COLOR_BUFFER_BIT, gl.NEAREST);
      return instances.color;
    }

    function freeRing() {
      if (!ring) return;
      gl.deleteTexture(ring.texture);
      gl.deleteFramebuffer(ring.framebuffer);
      ring = null;
    }
    function ensureRing() {
      if (ring) return;
      const { width, height } = canvas;
      // Landscape fits 960 x 540, portrait 540 x 960.
      const [maxW, maxH] = width >= height ? [RING_W, RING_H] : [RING_H, RING_W];
      const scale = Math.min(1, maxW / width, maxH / height);
      ring = {
        width: Math.max(1, Math.round(width * scale)),
        height: Math.max(1, Math.round(height * scale)),
        texture: gl.createTexture(),
        framebuffer: gl.createFramebuffer(),
        head: 0, count: 0, elapsed: 0,
      };
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D_ARRAY, ring.texture);
      gl.texStorage3D(gl.TEXTURE_2D_ARRAY, 1, gl.RGBA8, ring.width, ring.height, LAYERS);
      gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    }
    function store(tex) {
      ring.head = (ring.head + 1) % LAYERS;
      gl.bindFramebuffer(gl.FRAMEBUFFER, ring.framebuffer);
      gl.framebufferTextureLayer(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, ring.texture, 0, ring.head);
      blit(tex, ring);
      ring.count = Math.min(LAYERS, ring.count + 1);
      ring.elapsed = 0;
    }

    // ---------------------------------------------------------- thumbnails

    function freeAtlas() {
      if (!atlas) return;
      release(atlas);
      gl.deleteBuffer(atlas.buffer);
      if (atlas.fence) gl.deleteSync(atlas.fence);
      atlas = null;
    }
    /** Collects a finished readback. Never waits for the GPU. */
    function pollThumbs() {
      if (!atlas?.fence) return;
      const status = gl.clientWaitSync(atlas.fence, 0, 0);
      if (status === gl.TIMEOUT_EXPIRED) return;
      gl.deleteSync(atlas.fence);
      atlas.fence = null;
      if (status === gl.WAIT_FAILED) return;
      gl.bindBuffer(gl.PIXEL_PACK_BUFFER, atlas.buffer);
      gl.getBufferSubData(gl.PIXEL_PACK_BUFFER, 0, atlas.pixels);
      gl.bindBuffer(gl.PIXEL_PACK_BUFFER, null);
      hooks.onThumbs?.(atlas.image, atlas.cell, THUMB_H);
    }
    function drawThumbs(textures) {
      if (!atlas) {
        const cell = Math.round(Math.min(180, Math.max(32, (THUMB_H * canvas.width) / canvas.height)));
        atlas = target(cell * textures.length, THUMB_H, { color: { location: 0, format: gl.RGBA8 } });
        atlas.cell = cell;
        atlas.pixels = new Uint8ClampedArray(atlas.width * THUMB_H * 4);
        atlas.image = new ImageData(atlas.pixels, atlas.width, THUMB_H);
        atlas.buffer = gl.createBuffer();
      }
      const { framebuffer, cell } = atlas;
      textures.forEach((tex, i) =>
        blit(tex, { framebuffer, x: i * cell, width: cell, height: THUMB_H }, 1));
      gl.bindFramebuffer(gl.FRAMEBUFFER, framebuffer);
      gl.bindBuffer(gl.PIXEL_PACK_BUFFER, atlas.buffer);
      // Fresh storage per readback avoids a sync with the previous one.
      gl.bufferData(gl.PIXEL_PACK_BUFFER, atlas.pixels.byteLength, gl.STREAM_READ);
      gl.readPixels(0, 0, atlas.width, THUMB_H, gl.RGBA, gl.UNSIGNED_BYTE, 0);
      gl.bindBuffer(gl.PIXEL_PACK_BUFFER, null);
      atlas.fence = gl.fenceSync(gl.SYNC_GPU_COMMANDS_COMPLETE, 0);
      gl.flush();
    }

    // ---------------------------------------------------------- frames

    function reset() {
      frame = 0;
      if (ring) ring.count = ring.head = ring.elapsed = 0;
      targets?.forEach((t) => {
        gl.bindFramebuffer(gl.FRAMEBUFFER, t.framebuffer);
        clear();
      });
    }

    /** Renders one frame. dt 0 redraws the current moment. */
    function step(dt, input) {
      if (!live || !targets || gl.isContextLost()) return false;
      const values = input.values;
      clock += dt;
      noisePhase += dt * (values.uNoiseSpeed ?? DEFAULTS.uNoiseSpeed);
      pollThumbs();

      const now = performance.now();
      const preview = thumbs && !input.busy && !atlas?.fence && now - thumbsAt >= THUMB_MS;
      const src = currentSource();
      const builtins = {
        uResolution: [canvas.width, canvas.height],
        uTime: clock, uDelta: dt, uFrame: frame,
        uPointer: input.pointer, uAudio: input.audio, uBeat: input.beat,
        uLfo: input.lfo, uLfoOut: input.lfoOut,
      };
      const field = live.uses("uNoise") || preview ? drawNoise(values, src) : blank;
      const points = live.uses("uInstances") ? drawInstances(values, builtins, src) : blank;

      const keeps = live.uses("uHistory");
      const interval = Math.max(1, values.uHistoryStep ?? DEFAULTS.uHistoryStep) / 60;
      if (keeps) {
        ensureRing();
        ring.elapsed += dt;
        builtins.uHistoryHead = ring.head;
        builtins.uHistoryCount = ring.count;
        builtins.uHistoryPhase = Math.min(1, ring.elapsed / interval);
      }

      const [last, next] = targets;
      draw(live, { ...values, ...builtins }, {
        uSource: src,
        uPrev: last.feedback || last.color,
        uNoise: field,
        uInstances: points,
        uHistory: ring?.texture,
      }, next);
      targets.reverse();
      frame++;

      // Allow for frame jitter so a one-step interval stores every 60 Hz frame.
      if (keeps && (!ring.count || ring.elapsed >= interval - 0.005)) store(next.history || next.color);
      if (preview) {
        thumbsAt = now;
        drawThumbs([src, field, next.feedback || last.color, next.color]);
      }
      return true;
    }

    /** Copies the latest frame to the visible canvas. */
    function present() {
      if (!targets || gl.isContextLost()) return;
      blit(targets[0].color, { framebuffer: null, width: canvas.width, height: canvas.height });
    }

    // ---------------------------------------------------------- compile

    /** Swaps programs only after the new one compiled, linked and drew cleanly. */
    function compile(text) {
      if (gl.isContextLost()) return { ok: false, lost: true, errors: ["GPU 컨텍스트가 복구 중입니다"] };
      const body = text.replace(/^\uFEFF/, "");
      let next, probe;
      try {
        if (!/^#version 300 es\s*(\r?\n|$)/.test(body))
          throw new ShaderError('ERROR: 0:1: 첫 줄은 "#version 300 es"여야 합니다');
        next = build(VERTEX, body);
        next.feedback = gl.getFragDataLocation(next.program, "feedbackOut");
        next.history = gl.getFragDataLocation(next.program, "historyOut");
        for (const key of ["feedback", "history"])
          if (next[key] === 0 || next[key] > 3)
            throw new ShaderError(`${key}Out의 layout(location)은 1~3이어야 합니다`);
        next.uses = (name) => next.uniforms.has(name);
        while (gl.getError());
        probe = target(4, 4, attachmentsOf(next));
        draw(next, {}, {}, probe);
        const code = gl.getError();
        if (code)
          throw new ShaderError(
            `셰이더를 그릴 수 없습니다 (GL 0x${code.toString(16)}). vec4 출력을 location 0에 선언하세요`);
      } catch (e) {
        if (next) gl.deleteProgram(next.program);
        if (gl.isContextLost()) return { ok: false, lost: true, errors: ["GPU 컨텍스트가 복구 중입니다"] };
        return { ok: false, errors: e.lines || [e.message] };
      } finally {
        release(probe);
      }
      if (live) gl.deleteProgram(live.program);
      live = next;
      // Give back memory that the new document does not use.
      if (!live.uses("uHistory")) freeRing();
      if (!live.uses("uInstances")) freeInstances();
      if (!targets || layout !== JSON.stringify(attachmentsOf(live))) allocate();
      reset();
      return { ok: true, errors: [] };
    }

    canvas.addEventListener("webglcontextlost", (e) => {
      e.preventDefault();
      hooks.onLost?.();
    });
    canvas.addEventListener("webglcontextrestored", () => {
      init();
      setSource(source);
      hooks.onRestored?.();
    });
    init();
    setSource(null);

    return {
      gl, canvas, compile, step, present, reset, setSource,
      MAX_SOURCE: Math.min(MAX_SOURCE, gl.getParameter(gl.MAX_TEXTURE_SIZE)),
      finish: () => gl.finish(),
      isInteger: (name) => [gl.INT, gl.BOOL, gl.UNSIGNED_INT].includes(live?.uniforms.get(name)?.type),
      set thumbs(on) { thumbs = on; if (!on) freeAtlas(); },
      get ready() { return !!live && !gl.isContextLost(); },
      get frame() { return frame; },
      get ring() { return ring && { width: ring.width, height: ring.height, count: ring.count }; },
      get clock() { return clock; },
      set clock(value) { clock = value; },
    };
  };
})();
