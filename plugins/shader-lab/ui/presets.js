"use strict";
// Starter documents. Each one is a complete shader that is written verbatim to
// docs/shader-lab/main.frag.glsl, so people and agents edit the same text.
(() => {
  const lab = (window.ShaderLab ??= {});

  const feedback = `#version 300 es
// @preset feedback
// Feedback loop: the previous feedback buffer is warped, decayed and refilled
// from the source. "feedbackOut" is what uPrev returns on the next frame, so the
// final grade in "fragColor" never accumulates.
precision highp float;

// @uniform uDecay 0.80 1.0 0.975 잔상 유지
// @uniform uBlend 0.0 1.0 0.16 원본 섞기
// @uniform uZoom -0.05 0.05 0.012 줌
// @uniform uRotate -0.08 0.08 0.006 회전
// @uniform uFlow 0.0 0.02 0.003 흐름
// @uniform uDry 0.0 1.0 0.25 원본 겹침
// @uniform uPulse 0.0 1.0 0.5 비트 펄스
// @uniform uLfoAmt 0.0 1.0 0.4 LFO 세기
uniform float uDecay, uBlend, uZoom, uRotate, uFlow, uDry, uPulse, uLfoAmt;

uniform sampler2D uSource;
uniform sampler2D uPrev;
uniform sampler2D uNoise;
uniform vec2 uResolution;
uniform float uDelta;
uniform int uFrame;
uniform vec4 uAudio;
uniform float uBeat;
uniform float uLfoOut;

in vec2 vUv;
layout(location = 0) out vec4 fragColor;
layout(location = 1) out vec4 feedbackOut;

void main() {
  float aspect = uResolution.x / uResolution.y;
  float frames = uDelta * 60.0;
  vec3 src = texture(uSource, vUv).rgb;
  float luma = dot(src, vec3(0.2126, 0.7152, 0.0722));

  // Warp the previous frame around the centre.
  float angle = uRotate * mix(1.0, 1.0 + uLfoOut, uLfoAmt) * frames;
  float zoom = 1.0 - (uZoom + uPulse * (uBeat * 0.03 + uAudio.x * 0.012)) * frames;
  float c = cos(angle), s = sin(angle);
  vec2 p = (vUv - 0.5) * vec2(aspect, 1.0);
  p = mat2(c, s, -s, c) * p * zoom;
  vec2 uv = p / vec2(aspect, 1.0) + 0.5;
  uv += (texture(uNoise, vUv).xy - 0.5) * uFlow * frames;

  // Bright areas feed the loop faster, dark areas keep more of the trail.
  float feed = clamp(uBlend * (0.3 + 1.4 * luma) + uBeat * uPulse * 0.15, 0.0, 1.0);
  feed = 1.0 - pow(1.0 - min(feed, 0.999), frames);
  vec3 prev = texture(uPrev, uv).rgb * pow(uDecay, frames);
  vec3 trail = uFrame > 0 ? mix(prev, src, feed) : src;
  feedbackOut = vec4(clamp(trail, 0.0, 4.0), 1.0);

  vec3 color = mix(trail, max(trail, src), uDry);
  color *= 1.0 + uBeat * uPulse * 0.25;
  fragColor = vec4(color, 1.0);
}
`;

  const displace = `#version 300 es
// @preset displace
// Displace / remap: uNoise carries a curl field in xy, fbm in z and source
// brightness in w. Bright areas can be pushed further than dark ones.
precision highp float;

// @uniform uAmount 0.0 0.4 0.09 왜곡 양
// @uniform uLuma 0.0 1.0 0.6 밝기 반응
// @uniform uNoiseScale 0.5 12.0 3.0 노이즈 크기
// @uniform uNoiseSpeed 0.0 2.0 0.25 노이즈 속도
// @uniform uDetail 0.0 1.0 0.35 세부 결
// @uniform uChroma 0.0 0.05 0.008 색 분리
// @uniform uAudioAmt 0.0 2.0 0.8 오디오 반응
// @uniform uLfoAmt 0.0 1.0 0.3 LFO 세기
uniform float uAmount, uLuma, uDetail, uChroma, uAudioAmt, uLfoAmt;

uniform sampler2D uSource;
uniform sampler2D uNoise;
uniform vec2 uResolution;
uniform vec4 uPointer;
uniform vec4 uAudio;
uniform float uBeat;
uniform float uLfoOut;

in vec2 vUv;
out vec4 fragColor;

void main() {
  float aspect = uResolution.x / uResolution.y;
  vec2 fit = vec2(1.0 / aspect, 1.0);
  vec4 field = texture(uNoise, vUv);

  // Second lookup along the first one adds finer folds (domain warping).
  vec2 curl = field.xy - 0.5;
  vec2 fold = texture(uNoise, vUv * 2.0 + curl * 0.6).xy - 0.5;
  vec2 flow = (curl + fold * uDetail) * 2.0;

  float gain = uAmount * mix(1.0, field.w * 1.8, uLuma);
  gain *= 1.0 + uLfoOut * uLfoAmt + (uAudio.x + uBeat * 0.6) * uAudioAmt;

  // Pressing the pointer pushes the image away from it.
  vec2 away = (vUv - uPointer.xy) / fit;
  flow += away * exp(-dot(away, away) * 24.0) * uPointer.z * 6.0;

  vec2 offset = flow * fit * gain;
  vec2 split = normalize(offset + 1e-5) * uChroma * (0.3 + length(flow) + uAudio.z * uAudioAmt);
  vec2 uv = vUv + offset;
  vec3 color = vec3(
    texture(uSource, uv + split).r,
    texture(uSource, uv).g,
    texture(uSource, uv - split).b);

  // Shade the folds slightly so the remap reads as a surface.
  color *= 1.0 + (field.z - 0.5) * uDetail * 0.6;
  fragColor = vec4(color, 1.0);
}
`;

  const ringBuffer = `#version 300 es
// @preset ring-buffer
// Temporal ring buffer: the panel stores "historyOut" in a 16 layer texture array
// of at most 960 x 540 pixels. uHistoryStep is the time between layers in 1/60 s.
precision highp float;
precision highp sampler2DArray;

// @uniform uMode 0 2 0 슬릿/에코/잔상
// @uniform uSpan 0.0 1.0 1.0 시간 폭
// @uniform uHistoryStep 1 8 4 프레임 간격
// @uniform uAngle -3.1416 3.1416 0.0 슬릿 각도
// @uniform uMotion 0.0 1.0 0.7 원본 움직임
// @uniform uMix 0.0 1.0 1.0 효과 섞기
// @uniform uAudioAmt 0.0 1.0 0.5 오디오 반응
uniform int uMode;
uniform float uSpan, uAngle, uMotion, uMix, uAudioAmt;

uniform sampler2D uSource;
uniform sampler2DArray uHistory;
uniform int uHistoryHead;     // newest layer
uniform int uHistoryCount;    // filled layers, 0..16
uniform float uHistoryPhase;  // steps since the newest layer was stored
uniform vec2 uResolution;
uniform float uTime;
uniform vec4 uPointer;
uniform vec4 uAudio;
uniform float uBeat;
uniform float uLfoOut;

in vec2 vUv;
layout(location = 0) out vec4 fragColor;
layout(location = 1) out vec4 historyOut;

vec3 layer(vec2 uv, int age) {
  age = clamp(age, 0, uHistoryCount - 1);
  return texture(uHistory, vec3(uv, float((uHistoryHead - age + 16) % 16))).rgb;
}

// Smoothly samples the past. age is measured in history steps, 0 is now.
vec3 past(vec3 now, vec2 uv, float age) {
  if (uHistoryCount == 0) return now;
  float a = age - uHistoryPhase;
  if (a < 0.0) return mix(now, layer(uv, 0), clamp(age / max(uHistoryPhase, 1e-4), 0.0, 1.0));
  int i = int(floor(a));
  return mix(layer(uv, i), layer(uv, i + 1), fract(a));
}

void main() {
  // Stills need movement before time effects show. Video can use 원본 움직임 0.
  vec2 sway = vec2(sin(uTime * 1.7), cos(uTime * 1.1)) * 0.10 + vec2(uLfoOut * 0.06, 0.0);
  sway += (uPointer.xy - 0.5) * uPointer.z * 0.3;
  float zoom = 1.0 - uMotion * (0.12 + uAudioAmt * (uAudio.x * 0.15 + uBeat * 0.1));
  vec3 now = texture(uSource, (vUv - 0.5) * zoom + 0.5 + sway * uMotion).rgb;
  historyOut = vec4(now, 1.0);

  float span = 14.0 * uSpan;
  vec3 color;
  if (uMode == 0) {
    // Slit scan: every line across the frame shows a different moment.
    vec2 dir = vec2(sin(uAngle), cos(uAngle));
    float line = dot(vUv - 0.5, dir) / (abs(dir.x) + abs(dir.y)) + 0.5;
    color = past(now, vUv, clamp(line, 0.0, 1.0) * span);
  } else if (uMode == 1) {
    // Time echo: one moment per colour channel.
    color = vec3(now.r, past(now, vUv, span * 0.4).g, past(now, vUv, span * 0.8).b);
  } else {
    // Ghost trail: fading average with bright highlights kept.
    vec3 sum = now, peak = now;
    float total = 1.0;
    for (int i = 1; i <= 7; i++) {
      float k = float(i) / 7.0;
      vec3 ghost = past(now, vUv, k * span);
      float w = 1.0 - k * 0.8;
      sum += ghost * w;
      peak = max(peak, ghost * w);
      total += w;
    }
    color = mix(sum / total, peak, 0.45);
  }
  fragColor = vec4(mix(now, color, uMix), 1.0);
}
`;

  const instancing = `#version 300 es
// @preset instancing
// GPU instancing: reading uInstances makes the panel draw one camera-facing quad
// per grid cell with drawArraysInstanced. Colour and height come from the source.
// uGrid, uSize, uDepth, uRound, uOrbit, uTilt, uDistance and uWave drive that
// pass. This shader then lights and composites the result.
precision highp float;

// @uniform uGrid 16 256 128 격자 수
// @uniform uSize 0.1 1.6 0.8 점 크기
// @uniform uDepth -1.0 1.0 0.35 높이
// @uniform uRound 0.0 1.0 1.0 둥글기
// @uniform uOrbit -3.1416 3.1416 0.45 좌우 회전
// @uniform uTilt -1.5 1.5 -0.55 기울기
// @uniform uDistance 1.0 4.0 1.9 거리
// @uniform uWave 0.0 2.0 1.0 오디오 물결
// @uniform uBloom 0.0 2.0 0.5 번짐
// @uniform uBack 0.0 1.0 0.06 원본 배경
uniform float uBloom, uBack;

uniform sampler2D uSource;
uniform sampler2D uInstances;  // rgb premultiplied, a coverage
uniform vec2 uResolution;
uniform vec4 uAudio;
uniform float uBeat;

in vec2 vUv;
out vec4 fragColor;

void main() {
  vec4 points = texture(uInstances, vUv);

  // Small golden-angle blur as bloom.
  vec3 glow = vec3(0.0);
  for (int i = 1; i <= 16; i++) {
    float a = float(i) * 2.39996;
    float r = sqrt(float(i)) * 0.0045;
    glow += texture(uInstances, vUv + vec2(cos(a) * uResolution.y / uResolution.x, sin(a)) * r).rgb;
  }
  glow /= 16.0;

  vec3 back = texture(uSource, vUv).rgb * uBack;
  vec3 color = back * (1.0 - points.a) + points.rgb;
  color += glow * glow * uBloom * (1.0 + uAudio.w + uBeat);
  fragColor = vec4(color, 1.0);
}
`;

  lab.presets = [
    { id: "feedback", label: "피드백", glsl: feedback },
    { id: "displace", label: "왜곡", glsl: displace },
    { id: "ring-buffer", label: "시간 잔상", glsl: ringBuffer },
    { id: "instancing", label: "인스턴싱", glsl: instancing },
  ];
})();
