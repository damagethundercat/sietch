// Column-major transforms, Blender Z-up coordinates and angles in degrees.
(() => {
  const rad = Math.PI / 180,
    sin = Math.sin,
    cos = Math.cos;
  const add = (a, b) => a.map((x, i) => x + b[i]),
    sub = (a, b) => a.map((x, i) => x - b[i]);
  const mul = (a, k) => a.map((x) => x * k),
    dot = (a, b) => a.reduce((s, x, i) => s + x * b[i], 0);
  const norm = (a) => mul(a, 1 / (Math.hypot(...a) || 1));
  const cross = ([a, b, c], [x, y, z]) => [
    b * z - c * y,
    c * x - a * z,
    a * y - b * x,
  ];
  const identity = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
  const transform = (m, v) =>
    [0, 1, 2, 3].map((i) => v.reduce((s, x, j) => s + x * m[j * 4 + i], 0));
  const product = (a, b) =>
    [0, 4, 8, 12].flatMap((i) => transform(a, b.slice(i, i + 4)));
  function trs(t = [0, 0, 0], [x, y, z, w] = [0, 0, 0, 1], s = [1, 1, 1]) {
    const m = [
      1 - 2 * (y * y + z * z),
      2 * (x * y + w * z),
      2 * (x * z - w * y),
      0,
      2 * (x * y - w * z),
      1 - 2 * (x * x + z * z),
      2 * (y * z + w * x),
      0,
      2 * (x * z + w * y),
      2 * (y * z - w * x),
      1 - 2 * (x * x + y * y),
      0,
      ...t,
      1,
    ];
    return m.map((n, i) => (i < 12 ? n * s[i >> 2] : n));
  }
  function euler(r = [0, 0, 0]) {
    return r.reduce((m, angle, i) => {
      const q = [0, 0, 0, cos((angle * rad) / 2)];
      q[i] = sin((angle * rad) / 2);
      return product(trs(undefined, q), m);
    }, identity);
  }
  function color(c) {
    if (Array.isArray(c)) return c.slice(0, 3);
    if (!/^#[a-f\d]{6}$/i.test(c))
      throw Error("색상은 #RRGGBB 형식으로 입력하세요");
    return [1, 3, 5].map((i) => (parseInt(c.slice(i, i + 2), 16) / 255) ** 2.2);
  }
  function primitive(type) {
    const pos = [],
      normal = [],
      index = [];
    function surface(cols, rows, point) {
      const base = pos.length / 3;
      for (let j = 0; j <= rows; j++)
        for (let i = 0; i <= cols; i++) {
          const [p, n] = point(i / cols, j / rows);
          pos.push(...p);
          normal.push(...n);
          const a = base + j * (cols + 1) + i,
            b = a + cols + 1;
          if (i < cols && j < rows) index.push(a, a + 1, b, b, a + 1, b + 1);
        }
    }
    if (type === "box" || type === "plane") {
      for (const n of type === "box"
        ? [
            [1, 0, 0],
            [-1, 0, 0],
            [0, 1, 0],
            [0, -1, 0],
            [0, 0, 1],
            [0, 0, -1],
          ]
        : [[0, 0, 1]]) {
        const u = n[0] ? [0, 1, 0] : [1, 0, 0],
          v = cross(n, u);
        surface(1, 1, (x, y) => [
          add(
            mul(n, type === "box" ? 1 : 0),
            add(mul(u, 2 * x - 1), mul(v, 2 * y - 1)),
          ),
          n,
        ]);
      }
    } else if (type === "sphere" || type === "torus") {
      surface(80, 40, (u, v) => {
        const a = u * 2 * Math.PI,
          b = (type === "sphere" ? v - 0.5 : v * 2) * Math.PI;
        const n = [cos(a) * cos(b), sin(a) * cos(b), sin(b)];
        return [
          type === "sphere" ? n : add([cos(a), sin(a), 0], mul(n, 0.28)),
          n,
        ];
      });
    } else if (type === "cylinder" || type === "cone") {
      const cone = type === "cone";
      surface(72, 1, (u, v) => {
        const a = u * 2 * Math.PI,
          r = cone ? 1 - v : 1;
        return [
          [r * cos(a), r * sin(a), 2 * v - 1],
          norm([cos(a), sin(a), cone ? 0.5 : 0]),
        ];
      });
      for (const z of cone ? [-1] : [-1, 1])
        surface(72, 1, (u, v) => [
          [v * cos(u * 2 * Math.PI), v * sin(u * 2 * Math.PI), z],
          [0, 0, z],
        ]);
    } else throw Error("지원하지 않는 도형 · " + type);
    return { pos, normal, index };
  }
  function scene(doc) {
    const parts = (doc.objects ?? []).map((o) => {
      const m = o.material || {};
      const matrix = product(
        product(trs(o.position), euler(o.rotation)),
        trs(undefined, undefined, o.scale),
      );
      if (matrix.length !== 16 || !matrix.every(Number.isFinite))
        throw Error("변환 값 오류");
      return {
        ...primitive(o.type || o.shape),
        matrix,
        color: color(m.color || "#cccccc"),
        metallic: m.metallic ?? 0,
        roughness: m.roughness ?? 0.4,
      };
    });
    return { ...doc, parts };
  }
  function normals(p, idx) {
    const ns = new Float32Array(p.length);
    for (let i = 0; i < idx.length; i += 3) {
      const ids = [idx[i], idx[i + 1], idx[i + 2]];
      const [a, b, c] = ids.map((k) => p.subarray(k * 3, k * 3 + 3));
      const n = cross(sub(b, a), sub(c, a));
      for (const k of ids) n.forEach((x, j) => (ns[k * 3 + j] += x));
    }
    return ns;
  }
  async function glb(buffer) {
    const view = new DataView(buffer);
    const u32 = (i) => view.getUint32(i, true);
    if (
      u32(0) !== 0x46546c67 ||
      u32(4) !== 2 ||
      u32(8) !== buffer.byteLength ||
      u32(16) !== 0x4e4f534a
    )
      throw Error("GLB 2.0 파일이 필요합니다");
    const end = 20 + u32(12);
    const g = JSON.parse(
      new TextDecoder().decode(new Uint8Array(buffer, 20, end - 20)),
    );
    if (u32(end + 4) !== 0x004e4942 || end + 8 + u32(end) > buffer.byteLength)
      throw Error("BIN 청크 오류");
    const bin = new DataView(buffer, end + 8, u32(end));
    function read(id, count, indices = false) {
      const a = g.accessors[id],
        v = g.bufferViews[a.bufferView];
      const [method, size, div] =
        {
          5120: ["getInt8", 1, 127],
          5121: ["getUint8", 1, 255],
          5122: ["getInt16", 2, 32767],
          5123: ["getUint16", 2, 65535],
          5125: ["getUint32", 4, 4294967295],
          5126: ["getFloat32", 4, 1],
        }[a.componentType] || [];
      const step = v.byteStride || size * count,
        off = a.byteOffset || 0;
      if (
        v.buffer !== 0 ||
        !method ||
        a.sparse ||
        a.type !== (count === 1 ? "SCALAR" : "VEC" + count) ||
        !Number.isSafeInteger(a.count) ||
        a.count < 1 ||
        a.count > 6000000 ||
        step < size * count ||
        off + (a.count - 1) * step + size * count > v.byteLength ||
        (v.byteOffset || 0) + v.byteLength > bin.byteLength
      )
        throw Error("지원하지 않는 GLB 접근자");
      const data = indices
        ? new Uint32Array(a.count)
        : new Float32Array(a.count * count);
      for (let i = 0; i < a.count; i++)
        for (let j = 0; j < count; j++) {
          const val = bin[method](
            (v.byteOffset || 0) + off + i * step + j * size,
            true,
          );
          data[i * count + j] = a.normalized ? Math.max(-1, val / div) : val;
        }
      return data;
    }
    const parts = [],
      seen = new Set(),
      images = new Map();
    let lo = [Infinity, Infinity, Infinity],
      hi = mul(lo, -1),
      budget = 6000000;
    async function visit(id, parent) {
      if (seen.has(id)) throw Error("GLB 노드 중복");
      seen.add(id);
      const n = g.nodes[id],
        matrix = product(
          parent,
          n.matrix || trs(n.translation, n.rotation, n.scale),
        );
      if (n.mesh != null)
        for (const pr of g.meshes[n.mesh].primitives) {
          if ((pr.mode ?? 4) !== 4) continue;
          const at = pr.attributes;
          const pos = read(at.POSITION, 3);
          const index =
            pr.indices == null
              ? Uint32Array.from({ length: pos.length / 3 }, (_, i) => i)
              : read(pr.indices, 1, true);
          budget -= index.length + pos.length / 3;
          if (
            budget < 0 ||
            index.length % 3 ||
            index.some((i) => i >= pos.length / 3)
          )
            throw Error("GLB 메시 크기 또는 인덱스 오류");
          const normal =
            at.NORMAL == null ? normals(pos, index) : read(at.NORMAL, 3);
          const uv = at.TEXCOORD_0 == null ? null : read(at.TEXCOORD_0, 2);
          const m = g.materials?.[pr.material]?.pbrMetallicRoughness || {};
          let image;
          if (m.baseColorTexture && uv) {
            const src = g.textures[m.baseColorTexture.index].source;
            if (!images.has(src)) {
              const im = g.images[src],
                v = g.bufferViews[im.bufferView];
              const blob = new Blob(
                [
                  new Uint8Array(
                    buffer,
                    bin.byteOffset + (v.byteOffset || 0),
                    v.byteLength,
                  ),
                ],
                { type: im.mimeType },
              );
              images.set(src, await createImageBitmap(blob));
            }
            image = images.get(src);
          }
          for (let i = 0; i < pos.length; i += 3) {
            const p = transform(matrix, [pos[i], pos[i + 1], pos[i + 2], 1]);
            for (let j = 0; j < 3; j++) {
              lo[j] = Math.min(lo[j], p[j]);
              hi[j] = Math.max(hi[j], p[j]);
            }
          }
          parts.push({
            pos,
            normal,
            index,
            matrix,
            uv,
            image,
            color: (m.baseColorFactor || [1, 1, 1]).slice(0, 3),
            metallic: m.metallicFactor ?? 1,
            roughness: m.roughnessFactor ?? 1,
          });
        }
      for (const child of n.children || []) await visit(child, matrix);
    }
    const roots =
      g.scenes?.[g.scene ?? 0]?.nodes ??
      g.nodes
        .map((_, i) => i)
        .filter((i) => !g.nodes.some((n) => n.children?.includes(i)));
    for (const id of roots) await visit(id, euler([90, 0, 0]));
    if (!parts.length) throw Error("삼각형 메시가 없습니다");
    const scale = 4 / (Math.hypot(...sub(hi, lo)) || 1);
    const fit = trs(
      [
        (-(lo[0] + hi[0]) * scale) / 2,
        (-(lo[1] + hi[1]) * scale) / 2,
        -lo[2] * scale,
      ],
      undefined,
      [scale, scale, scale],
    );
    for (const part of parts) part.matrix = product(fit, part.matrix);
    return {
      parts,
      camera: { target: [0, 0, ((hi[2] - lo[2]) * scale) / 2], distance: 7 },
    };
  }
  const vertex = `#version 300 es
layout(location=0) in vec3 pos;
layout(location=1) in vec3 normal;
layout(location=2) in vec2 uv;
uniform mat4 model,vp;
out vec3 P,N;
out vec2 T;
void main(){
 P=(model*vec4(pos,1)).xyz;
 N=transpose(inverse(mat3(model)))*normal;
 T=uv;
 gl_Position=vp*vec4(P,1);
}`;
  const fragment = `#version 300 es
precision highp float;
in vec3 P,N;
in vec2 T;
uniform vec3 eye,base,lights[4],tints[4];
uniform float metal,rough;
uniform sampler2D tex;
uniform bool textured;
uniform int mode;
out vec4 pixel;
void main(){
 if(mode==3){
 vec2 line=abs(fract(P.xy+.5)-.5)/max(fwidth(P.xy),vec2(.0001));
 float fade=1.-smoothstep(4.,17.,length(P.xy));
 float a=(1.-min(min(line.x,line.y),1.))*fade;
 pixel=vec4(base,a*.65);return;
 }
 if(mode==2){pixel=vec4(base,1.);return;}
 vec3 n=normalize(N),v=normalize(eye-P);
 if(dot(n,v)<0.)n=-n;
 vec3 c=mode==1?vec3(.5):base;
 if(textured&&mode==0)c*=pow(texture(tex,T).rgb,vec3(2.2));
 float m=mode==1?0.:metal,r=mode==1?.64:clamp(rough,.06,1.);
 vec3 f=mix(vec3(.045),c,m);
 vec3 refl=reflect(-v,n);
 vec3 result=c*(.075+.055*n.z)+f*(.12+.5*smoothstep(.05,.7,refl.z)+.8*pow(abs(refl.x),8.));
 for(int i=0;i<4;i++){
 vec3 l=normalize(lights[i]-P);
 float d=max(dot(n,l),0.);
 float spec=pow(max(0.,dot(n,normalize(l+v))),mix(210.,3.,sqrt(r)));
 result+=tints[i]*(c*(1.-m*.8)*d+f*spec*(4.-3.*r));
 }
 result+=mix(vec3(.22),c,m)*pow(1.-max(dot(n,v),0.),3.);
 pixel=vec4(pow(result/(result+.85),vec3(1./2.2)),1.);
}`;
  class Stage {
    constructor(canvas) {
      const gl = (this.gl = canvas.getContext("webgl2", {
        antialias: true,
        alpha: true,
        premultipliedAlpha: true,
      }));
      if (!gl) throw Error("WebGL 2를 사용할 수 없습니다");
      this.canvas = canvas;
      const prog = gl.createProgram();
      for (const [kind, src] of [
        [gl.VERTEX_SHADER, vertex],
        [gl.FRAGMENT_SHADER, fragment],
      ]) {
        const sh = gl.createShader(kind);
        gl.shaderSource(sh, src);
        gl.compileShader(sh);
        if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS))
          throw Error(gl.getShaderInfoLog(sh));
        gl.attachShader(prog, sh);
      }
      gl.linkProgram(prog);
      if (!gl.getProgramParameter(prog, gl.LINK_STATUS))
        throw Error(gl.getProgramInfoLog(prog));
      gl.useProgram(prog);
      this.loc = Object.fromEntries(
        "vp model eye mode base rough metal textured lights tints"
          .split(" ")
          .map((k) => [k, gl.getUniformLocation(prog, k)]),
      );
      this.grid = this.upload({
        ...primitive("plane"),
        matrix: trs([0, 0, -0.005], undefined, [30, 30, 1]),
        color: [0, 0, 0],
      });
      gl.enable(gl.DEPTH_TEST);
      // The canvas is premultiplied, so alpha must accumulate as coverage.
      gl.blendFuncSeparate(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA, gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
      Object.assign(this, {
        parts: [],
        showGrid: true,
        wireframe: false,
        bg: [0.067, 0.067, 0.075],
        accent: [0.36, 0.69, 1],
        rotation: identity,
        intensity: 1,
        light: 0,
        visible: true,
        busy: false,
        dirty: true,
        fps: 0,
      });
      this.load({ objects: [] });
      let drag;
      canvas.oncontextmenu = (e) => e.preventDefault();
      canvas.onpointerdown = (e) => {
        canvas.setPointerCapture(e.pointerId);
        drag = {
          x: e.clientX,
          y: e.clientY,
          pan: e.shiftKey || e.button === 2,
        };
      };
      canvas.onlostpointercapture = () => (drag = null);
      canvas.onpointermove = (e) => {
        if (!drag) return;
        const dx = e.clientX - drag.x,
          dy = e.clientY - drag.y,
          c = this.camera;
        drag.x = e.clientX;
        drag.y = e.clientY;
        if (drag.pan) {
          const { right, up } = this.basis();
          c.target = add(
            c.target,
            mul(
              add(mul(right, -dx), mul(up, dy)),
              (2 * c.distance * Math.tan((c.fov * rad) / 2)) /
                canvas.clientHeight,
            ),
          );
        } else {
          c.yaw -= dx * 0.35;
          c.pitch = Math.max(-89.9, Math.min(89.9, c.pitch + dy * 0.35));
        }
        this.dirty = true;
      };
      canvas.onwheel = (e) => {
        e.preventDefault();
        this.camera.distance = Math.min(
          200,
          Math.max(0.15, this.camera.distance * Math.exp(e.deltaY * 0.001)),
        );
        this.dirty = true;
      };
      canvas.ondblclick = () => this.reset();
      new ResizeObserver(() => (this.dirty = true)).observe(canvas);
      let last = 0,
        start = 0,
        frames = 0;
      const tick = (t) => {
        requestAnimationFrame(tick);
        if (!this.visible || (this.busy && t - last < 250)) return;
        if (this.spin) {
          this.camera.yaw += Math.min(100, t - last) * 0.024;
          this.dirty = true;
        }
        last = t;
        if (this.dirty) {
          this.draw();
          frames++;
        }
        if (t - start >= 1500) {
          this.fps = Math.round((frames * 1000) / (t - start));
          frames = 0;
          start = t;
          this.report?.();
        }
      };
      requestAnimationFrame(tick);
    }
    upload(part) {
      const gl = this.gl,
        vao = gl.createVertexArray(),
        buffers = [];
      gl.bindVertexArray(vao);
      function buffer(type, data) {
        const b = gl.createBuffer();
        buffers.push(b);
        gl.bindBuffer(type, b);
        gl.bufferData(type, data, gl.STATIC_DRAW);
      }
      for (const [slot, data, width] of [
        [0, part.pos, 3],
        [1, part.normal, 3],
        [2, part.uv, 2],
      ]) {
        if (!data) continue;
        buffer(gl.ARRAY_BUFFER, new Float32Array(data));
        gl.enableVertexAttribArray(slot);
        gl.vertexAttribPointer(slot, width, gl.FLOAT, false, 0, 0);
      }
      const idx = part.index,
        all = new Uint32Array(idx.length * 3);
      all.set(idx);
      for (let i = 0; i < idx.length; i += 3) {
        const a = idx[i],
          b = idx[i + 1],
          c = idx[i + 2];
        all.set([a, b, b, c, c, a], idx.length + i * 2);
      }
      buffer(gl.ELEMENT_ARRAY_BUFFER, all);
      let texture;
      if (part.image) {
        texture = gl.createTexture();
        gl.bindTexture(gl.TEXTURE_2D, texture);
        gl.texImage2D(
          gl.TEXTURE_2D,
          0,
          gl.RGBA,
          gl.RGBA,
          gl.UNSIGNED_BYTE,
          part.image,
        );
        gl.generateMipmap(gl.TEXTURE_2D);
      }
      return {
        ...part,
        vao,
        texture,
        count: idx.length,
        dispose() {
          buffers.forEach((b) => gl.deleteBuffer(b));
          gl.deleteVertexArray(vao);
          if (texture) gl.deleteTexture(texture);
        },
      };
    }
    async binary(bytes) {
      return glb(bytes);
    }
    load(input) {
      const doc = input.parts ? input : scene(input);
      const lights = doc.lights
        ?.slice(0, 4)
        .map((l) => [
          l.position,
          mul(color(l.color || "#ffffff"), (l.intensity ?? 500) / 700),
        ]);
      const camera = {
        yaw: 32,
        pitch: 20,
        distance: 8,
        target: [0, 0, 1],
        fov: 40,
        ...doc.camera,
      };
      if (
        ![
          camera.yaw,
          camera.pitch,
          camera.distance,
          camera.fov,
          ...camera.target,
        ].every(Number.isFinite) ||
        camera.target.length !== 3 ||
        camera.distance <= 0 ||
        camera.fov <= 0 ||
        camera.fov >= 180 ||
        lights?.some(([p]) => p?.length !== 3)
      )
        throw Error("카메라 또는 조명 설정 오류");
      const parts = doc.parts.map((p) => this.upload(p));
      this.parts.forEach((p) => p.dispose());
      this.parts = parts;
      this.fit = !!input.parts;
      this.lights = lights;
      this.initial = camera;
      this.reset();
    }
    setThemePalette({ bg, grid, accent }) {
      this.bg = bg;
      this.grid.color = grid;
      this.accent = accent;
      this.dirty = true;
    }
    setParams({ lightIntensity, rotationY }) {
      this.intensity = Number.isFinite(lightIntensity) ? Math.max(0, lightIntensity) : 1;
      const pivot = this.initial.target;
      this.rotation = Number.isFinite(rotationY) && rotationY
        ? product(product(trs(pivot), euler([0, rotationY, 0])), trs(mul(pivot, -1)))
        : identity;
      this.dirty = true;
    }
    reset(preset) {
      this.camera = { ...this.initial, ...preset };
      if (this.fit) {
        const { clientWidth, clientHeight } = this.canvas;
        this.camera.distance *= Math.max(1, clientHeight / Math.max(1, clientWidth));
      }
      this.dirty = true;
    }
    basis() {
      const a = this.camera.yaw * rad,
        b = this.camera.pitch * rad;
      const back = [sin(a) * cos(b), -cos(a) * cos(b), sin(b)],
        right = [cos(a), sin(a), 0];
      return { back, right, up: cross(back, right) };
    }
    /** Glass themes leave the background empty so the tile shows through. */
    draw(opaque = false) {
      this.dirty = false;
      const { gl, canvas: c, camera: cam, loc: u } = this;
      const ratio = Math.min(devicePixelRatio, 2);
      const w = Math.max(1, Math.round(c.clientWidth * ratio)),
        h = Math.max(1, Math.round(c.clientHeight * ratio));
      if (c.width !== w || c.height !== h) {
        c.width = w;
        c.height = h;
      }
      gl.viewport(0, 0, w, h);
      const glass = /glass/.test(document.documentElement.dataset.theme || "");
      if (glass && !opaque) gl.clearColor(0, 0, 0, 0);
      else gl.clearColor(...this.bg, 1);
      gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
      const { back, right, up } = this.basis(),
        eye = add(cam.target, mul(back, cam.distance));
      const view = [0, 1, 2]
        .flatMap((i) => [right[i], up[i], back[i], 0])
        .concat([-dot(right, eye), -dot(up, eye), -dot(back, eye), 1]);
      const f = 1 / Math.tan((cam.fov * rad) / 2);
      const projection = [
        (f * h) / w,
        0,
        0,
        0,
        0,
        f,
        0,
        0,
        0,
        0,
        -1.00004,
        -1,
        0,
        0,
        -0.0200004,
        0,
      ];
      gl.uniformMatrix4fv(u.vp, false, product(projection, view));
      gl.uniform3fv(u.eye, eye);
      const lights = this.lights ?? [
        [
          [-4, -4, 6],
          [1, 0.94, 0.89],
        ],
        [
          [4, -2, 3],
          [0.34, 0.37, 0.46],
        ],
        [
          [1, 4, 5],
          [1.1, 1.1, 1.2],
        ],
        [
          [-3, 2, 1],
          [0.3, 0.32, 0.36],
        ],
      ];
      const powers = [
        [1, 1, 1, 1],
        [0.24, 0.3, 2, 1.7],
        [0.8, 1.6, 0.45, 0.3],
      ][this.light];
      gl.uniform3fv(
        u.lights,
        [0, 1, 2, 3].flatMap((i) => lights[i]?.[0] ?? [0, 0, 8]),
      );
      gl.uniform3fv(
        u.tints,
        [0, 1, 2, 3].flatMap((i) =>
          mul(lights[i]?.[1] ?? [0, 0, 0], powers[i] * this.intensity),
        ),
      );
      const render = (p, mode) => {
        gl.bindVertexArray(p.vao);
        gl.uniformMatrix4fv(u.model, false,
          mode === 3 || this.rotation === identity ? p.matrix : product(this.rotation, p.matrix),
        );
        gl.uniform1i(u.mode, mode);
        gl.uniform3fv(u.base, mode === 2 ? this.accent : p.color);
        gl.uniform1f(u.metal, p.metallic ?? 0);
        gl.uniform1f(u.rough, p.roughness ?? 0.5);
        gl.uniform1i(u.textured, !!p.texture);
        gl.bindTexture(gl.TEXTURE_2D, p.texture || null);
        if (mode === 2)
          gl.drawElements(gl.LINES, p.count * 2, gl.UNSIGNED_INT, p.count * 4);
        else gl.drawElements(gl.TRIANGLES, p.count, gl.UNSIGNED_INT, 0);
      };
      if (this.showGrid) {
        gl.enable(gl.BLEND);
        gl.depthMask(false);
        render(this.grid, 3);
        gl.depthMask(true);
        gl.disable(gl.BLEND);
      }
      if (this.wireframe) {
        gl.enable(gl.POLYGON_OFFSET_FILL);
        gl.polygonOffset(1, 1);
      }
      for (const part of this.parts) render(part, 0);
      if (this.wireframe) {
        gl.disable(gl.POLYGON_OFFSET_FILL);
        for (const part of this.parts) render(part, 2);
      }
    }
    png() {
      this.draw(true); // captures keep a solid background in every theme
      const blob = new Promise((resolve, reject) =>
        this.canvas.toBlob(
          (b) => (b ? resolve(b) : reject(Error("PNG 캡처 실패"))),
          "image/png",
        ),
      );
      this.draw(); // toBlob has copied the frame, so the screen never shows it
      return blob;
    }
  }
  window.Stage = Stage;
})();
