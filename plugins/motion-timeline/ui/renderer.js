"use strict";
const eases = {
  linear: (u) => u,
  easeIn: (u) => u * u,
  easeOut: (u) => 1 - (1 - u) ** 2,
  easeInOut: (u) => (u < 0.5 ? 2 * u * u : 1 - 2 * (1 - u) ** 2),
  spring: (u) => (u === 1 ? 1 : 1 - Math.exp(-7 * u) * Math.cos(11 * u)),
};
const clamp = (n, a, b) => Math.max(a, Math.min(n, b));
function evaluateTrack(track, t) {
  const keys = track.keyframes || [],
    state = {};
  for (const key of [
    "x",
    "y",
    "scale",
    "scaleX",
    "scaleY",
    "rotation",
    "opacity",
  ]) {
    let a, b;
    for (const frame of keys) {
      if (frame[key] == null) continue;
      if (frame.t <= t) a = frame;
      else {
        b = frame;
        break;
      }
    }
    if (a && b) {
      const u = eases[a.ease || track.ease || "linear"](
        (t - a.t) / (b.t - a.t),
      );
      state[key] = a[key] + (b[key] - a[key]) * u;
    } else
      state[key] =
        (a || b)?.[key] ??
        track[key] ??
        (["scale", "scaleX", "scaleY", "opacity"].includes(key) ? 1 : 0);
  }
  state.opacity = clamp(state.opacity, 0, 1);
  return state;
}
function renderFrame(ctx, doc, t, imageCache) {
  ctx.save();
  ctx.resetTransform();
  ctx.fillStyle = doc.background;
  ctx.fillRect(0, 0, doc.width, doc.height);
  for (const tr of doc.tracks) {
    if (t < tr.start || t >= tr.end || tr.type === "audio") continue;
    const k = evaluateTrack(tr, t),
      w = tr.width ?? 180,
      h = tr.height ?? w;
    ctx.save();
    ctx.translate(k.x, k.y);
    ctx.rotate((k.rotation * Math.PI) / 180);
    ctx.scale(k.scale * k.scaleX, k.scale * k.scaleY);
    ctx.globalAlpha = k.opacity;
    ctx.fillStyle = ctx.strokeStyle = tr.color || "#f4f4f5";
    if (tr.type === "text") {
      ctx.font =
        (tr.fontWeight || 700) +
        " " +
        (tr.fontSize || 80) +
        "px " +
        (tr.fontFamily || "system-ui, sans-serif");
      ctx.textAlign = tr.align || "center";
      ctx.textBaseline = "middle";
      ctx.letterSpacing = (tr.letterSpacing || 0) + "px";
      ctx.fillText(tr.text, 0, 0);
    } else if (tr.type === "image") {
      const img = imageCache.get(tr.artifactId);
      if (img?.naturalWidth) {
        const factor = (tr.fit === "cover" ? Math.max : Math.min)(
          w / img.naturalWidth,
          h / img.naturalHeight,
        );
        const iw = img.naturalWidth * factor,
          ih = img.naturalHeight * factor;
        ctx.beginPath();
        ctx.roundRect(-w / 2, -h / 2, w, h, tr.borderRadius || 0);
        ctx.clip();
        ctx.drawImage(img, -iw / 2, -ih / 2, iw, ih);
      }
    } else {
      ctx.beginPath();
      if (["circle", "ring"].includes(tr.shape))
        ctx.ellipse(0, 0, w / 2, h / 2, 0, 0, 2 * Math.PI);
      else
        ctx.roundRect(
          -w / 2,
          -h / 2,
          w,
          h,
          tr.shape === "pill" ? Math.min(w, h) / 2 : tr.radius || 0,
        );
      if (tr.fill ?? tr.shape !== "ring") {
        if (typeof tr.fill === "string") ctx.fillStyle = tr.fill;
        ctx.fill();
      }
      if (tr.strokeWidth || tr.shape === "ring" || tr.fill === false) {
        ctx.lineWidth = tr.strokeWidth || 4;
        ctx.stroke();
      }
    }
    ctx.restore();
  }
  ctx.restore();
}
function starter(fps = 30) {
  const tracks = [];
  for (let i = 0; i < 3; i++) {
    const start = i * 0.16;
    tracks.push({
      id: "orbit-" + i,
      name: "Orbit 0" + (i + 1),
      type: "shape",
      shape: "ring",
      width: 850 - i * 42,
      height: 320 + i * 48,
      color: ["#9c9ca9", "#676773", "#e3e3e7"][i],
      strokeWidth: i === 2 ? 3 : 1.5,
      start,
      end: 6,
      keyframes: [
        {
          t: start,
          x: 640,
          y: 360,
          rotation: -55 + i * 15,
          opacity: 0,
          scale: 0.52,
          ease: "easeOut",
        },
        {
          t: start + 1.4,
          rotation: -23 + i * 12,
          opacity: 0.82,
          scale: 1,
          ease: "easeInOut",
        },
        { t: 6, rotation: 4 + i * 10, scale: 1.1, opacity: 0.48 },
      ],
    });
  }
  tracks.push({
    id: "dot",
    name: "Satellite",
    type: "shape",
    shape: "circle",
    width: 24,
    height: 24,
    color: "#f4f4f5",
    start: 0,
    end: 6,
    keyframes: [
      { t: 0, x: 230, y: 370, opacity: 0, ease: "easeOut" },
      { t: 1, x: 265, y: 280, opacity: 1, ease: "easeInOut" },
      { t: 6, x: 305, y: 155 },
    ],
  });
  tracks.push({
    id: "headline",
    name: "Headline",
    type: "text",
    text: "SIETCH",
    fontSize: 126,
    fontWeight: 750,
    letterSpacing: 12,
    color: "#f4f4f5",
    start: 0,
    end: 6,
    keyframes: [
      { t: 0, x: 640, y: 390, opacity: 0.32, scale: 0.86, ease: "easeOut" },
      { t: 1.1, y: 360, opacity: 1, scale: 1, ease: "easeInOut" },
      { t: 6, scale: 1.06 },
    ],
  });
  return {
    version: 1,
    title: "Orbit Study",
    width: 1280,
    height: 720,
    fps,
    duration: 6,
    background: "#0b0b0e",
    tracks,
  };
}
