"use strict";
const eases = {
  linear: (u) => u,
  easeIn: (u) => u * u,
  easeOut: (u) => 1 - (1 - u) ** 2,
  easeInOut: (u) => (u < 0.5 ? 2 * u * u : 1 - 2 * (1 - u) ** 2),
  spring: (u) => (u === 1 ? 1 : 1 - Math.exp(-7 * u) * Math.cos(11 * u)),
};
const clamp = (n, a, b) => Math.max(a, Math.min(n, b));
const isRecord = (v) => !!v && typeof v === "object" && !Array.isArray(v);
/** Usable keyframes. Malformed input counts as no keys, validation reports it. */
const keysOf = (track) =>
  Array.isArray(track?.keyframes)
    ? track.keyframes.filter((f) => isRecord(f) && Number.isFinite(f.t))
    : [];
function evaluateTrack(track, t) {
  const keys = keysOf(track),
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
      const ease = a.ease || track.ease;
      const u = (Object.hasOwn(eases, ease) ? eases[ease] : eases.linear)(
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
/** Fills in what a track may leave out: `duration` for `end`, and a full-canvas video box. */
function prepareTrack(track, doc) {
  if (!isRecord(track)) return track;
  const a = { ...track },
    video = a.type === "video";
  if (a.end == null && a.duration != null) a.end = a.start + a.duration;
  else if (a.end == null && video && a.trimEnd != null)
    a.end = a.start + (a.trimEnd - (a.trimStart ?? 0)) / (a.playbackRate ?? 1);
  // Absorb rounding such as 0.1 + 0.2.
  if (a.end > doc.duration && a.end - doc.duration < 1e-6) a.end = doc.duration;
  if (video) {
    a.x ??= doc.width / 2;
    a.y ??= doc.height / 2;
    a.width ??= doc.width;
    a.height ??= doc.height;
  }
  return a;
}
/** Position in the source file at timeline time t. */
const videoTime = (track, t) =>
  (track.trimStart ?? 0) + (t - track.start) * (track.playbackRate ?? 1);
/** Where the source runs out. The clip is hidden from there, like in the FFmpeg export. */
const videoEnd = (track, video) =>
  Math.min(
    track.trimEnd ?? Infinity,
    Number.isFinite(video?.duration) ? video.duration : Infinity,
  );
const videoActive = (track, t, video) =>
  t >= track.start && t < track.end && videoTime(track, t) < videoEnd(track, video) - 1e-6;
/** Draws an image, video or canvas centred on the origin, clipped to the track box. */
function drawMedia(ctx, tr, media, mw, mh, w, h) {
  let sx = w / mw,
    sy = h / mh;
  if (tr.fit !== "fill")
    sx = sy = (tr.fit === "cover" ? Math.max : Math.min)(sx, sy);
  ctx.beginPath();
  ctx.roundRect(-w / 2, -h / 2, w, h, tr.borderRadius || 0);
  ctx.clip();
  ctx.drawImage(media, (-mw * sx) / 2, (-mh * sy) / 2, mw * sx, mh * sy);
}
/** `videos` maps track ids to { video, still }. The still covers for a seeking element. */
function renderFrame(ctx, doc, t, imageCache, videos) {
  ctx.save();
  ctx.resetTransform();
  ctx.fillStyle = doc.background;
  ctx.fillRect(0, 0, doc.width, doc.height);
  for (const tr of doc.tracks) {
    if (!isRecord(tr) || !(t >= tr.start && t < tr.end) || tr.type === "audio")
      continue;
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
      if (img?.naturalWidth)
        drawMedia(ctx, tr, img, img.naturalWidth, img.naturalHeight, w, h);
    } else if (tr.type === "video") {
      const { video, still } = videos?.get(tr.id) || {};
      if (video && videoActive(tr, t, video)) {
        if (video.readyState >= 2 && video.videoWidth)
          drawMedia(ctx, tr, video, video.videoWidth, video.videoHeight, w, h);
        else if (still) drawMedia(ctx, tr, still, still.width, still.height, w, h);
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
