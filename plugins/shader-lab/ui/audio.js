"use strict";
// Audio analysis, beat detection and the LFO. No DOM beyond an <audio> element.
(() => {
  const lab = (window.ShaderLab ??= {});
  const BARS = 28;
  const TAU = Math.PI * 2;

  lab.createAudio = function createAudio() {
    let ctx = null;
    let analyser, bins, previous;
    let element = null; // file player
    let elementNode = null;
    let objectUrl = "";
    let micStream = null;
    let micNode = null;
    let micPending = false;

    const levels = [0, 0, 0, 0]; // bass, mid, high, energy
    const peaks = [0.3, 0.3, 0.3];
    const bars = new Float32Array(BARS);
    let fluxMean = 0;
    let sinceBeat = 1;
    let beat = 0;
    let onBeat = null;
    let onChange = null;

    const lfo = { hz: 0.25, wave: "sin", phase: 0, values: [0, -1, -1, 0], out: 0 };

    // Must be called from a user gesture or the context stays suspended.
    async function open() {
      if (!ctx) {
        const Context = window.AudioContext || window.webkitAudioContext;
        if (!Context) throw Error("이 WebView는 오디오 분석을 지원하지 않습니다");
        ctx = new Context();
        analyser = ctx.createAnalyser();
        analyser.fftSize = 2048;
        analyser.minDecibels = -85;
        analyser.maxDecibels = -20;
        analyser.smoothingTimeConstant = 0.55;
        bins = new Uint8Array(analyser.frequencyBinCount);
        previous = new Uint8Array(analyser.frequencyBinCount);
      }
      if (ctx.state !== "running") await ctx.resume();
    }

    async function loadFile(file) {
      await open();
      if (!element) {
        element = new Audio();
        element.loop = true;
        for (const type of ["play", "pause", "error"])
          element.addEventListener(type, () => onChange?.());
        elementNode = ctx.createMediaElementSource(element);
        elementNode.connect(analyser);
        elementNode.connect(ctx.destination);
      }
      stopMic();
      element.pause();
      if (objectUrl) URL.revokeObjectURL(objectUrl);
      objectUrl = URL.createObjectURL(file);
      element.src = objectUrl;
      try {
        await element.play();
      } catch (e) {
        // A newer file replaced this one before playback began.
        if (e.name === "AbortError") return;
        // The file is fine, the WebView just wants a click on 재생 first.
        if (e.name === "NotAllowedError") return;
        URL.revokeObjectURL(objectUrl);
        objectUrl = "";
        element.removeAttribute("src");
        throw Error("재생할 수 없는 오디오 파일입니다");
      } finally {
        onChange?.();
      }
    }

    async function togglePlay() {
      if (!objectUrl) return;
      await open();
      if (element.paused) await element.play();
      else element.pause();
    }

    function stopMic() {
      micNode?.disconnect();
      micStream?.getTracks().forEach((track) => track.stop());
      micNode = micStream = null;
      onChange?.();
    }

    async function toggleMic() {
      if (micPending) return;
      if (micStream) return stopMic();
      if (!navigator.mediaDevices?.getUserMedia)
        throw Error("이 환경에서는 마이크를 사용할 수 없습니다");
      micPending = true;
      try {
        await open();
        const stream = await navigator.mediaDevices.getUserMedia({
          audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false },
        });
        element?.pause();
        micStream = stream;
        // Analysed only. Routing it to the speakers would cause howling.
        micNode = ctx.createMediaStreamSource(stream);
        micNode.connect(analyser);
        stream.getAudioTracks()[0]?.addEventListener("ended", () => {
          if (micStream === stream) stopMic();
        });
      } catch (e) {
        throw Error(
          {
            NotAllowedError: "마이크 권한이 허용되지 않았습니다",
            NotFoundError: "연결된 마이크가 없습니다",
            NotReadableError: "다른 앱이 마이크를 사용 중입니다",
          }[e.name] || "마이크를 열 수 없습니다: " + e.message,
        );
      } finally {
        micPending = false;
        onChange?.();
      }
    }

    const active = () => !!micStream || !!(element && !element.paused);

    /** Mean level of a frequency range, 0..1. */
    function range(low, high) {
      const width = ctx.sampleRate / analyser.fftSize;
      const from = Math.max(1, Math.floor(low / width));
      const to = Math.min(bins.length, Math.max(from + 1, Math.ceil(high / width)));
      let sum = 0;
      for (let i = from; i < to; i++) sum += bins[i];
      return sum / (to - from) / 255;
    }

    function analyse(dt) {
      analyser.getByteFrequencyData(bins);
      const raw = [range(25, 180), range(180, 2200), range(2200, 11000)];
      raw.forEach((value, i) => {
        // Slow automatic gain keeps quiet tracks usable.
        peaks[i] = Math.max(0.2, value, peaks[i] - dt * 0.03);
        const target = Math.min(1, value / peaks[i]) * Math.min(1, value * 5);
        const rate = target > levels[i] ? 28 : 7;
        levels[i] += (target - levels[i]) * (1 - Math.exp(-dt * rate));
      });

      // Onset: rise in the low bins against its running average.
      const last = Math.ceil(200 / (ctx.sampleRate / analyser.fftSize));
      let flux = 0;
      for (let i = 1; i <= last; i++) flux += Math.max(0, bins[i] - previous[i]);
      flux /= last * 255;
      previous.set(bins);
      if (flux > 0.025 && flux > fluxMean * 2.2 && sinceBeat > 0.22) hit();
      fluxMean += (flux - fluxMean) * (1 - Math.exp(-dt * 2.5));

      const top = Math.log(12000 / 40);
      for (let i = 0; i < BARS; i++)
        bars[i] = range(40 * Math.exp((top * i) / BARS), 40 * Math.exp((top * (i + 1)) / BARS));
    }

    function hit() {
      beat = 1;
      sinceBeat = 0;
      onBeat?.();
    }

    function advanceLfo(dt) {
      lfo.phase = (lfo.phase + dt * lfo.hz) % 1;
      const p = lfo.phase;
      const sin = Math.sin(p * TAU);
      const tri = 1 - 4 * Math.abs(p - 0.5);
      const saw = p * 2 - 1;
      lfo.values = [sin, tri, saw, p];
      lfo.out = { sin, tri, saw }[lfo.wave];
    }

    return {
      BARS,
      bars,
      levels,
      lfo,
      loadFile,
      togglePlay,
      toggleMic,
      hit,
      active,
      get beat() { return beat; },
      get hasFile() { return !!objectUrl; },
      get playing() { return !!(element && !element.paused); },
      get mic() { return !!micStream; },
      set onBeat(fn) { onBeat = fn; },
      set onChange(fn) { onChange = fn; },
      update(dt) {
        sinceBeat += dt;
        beat = beat < 0.002 ? 0 : beat * Math.exp(-dt * 5.5);
        advanceLfo(dt);
        if (active()) analyse(dt);
        else {
          const fall = Math.exp(-dt * 7);
          for (let i = 0; i < 3; i++) levels[i] *= fall;
          for (let i = 0; i < BARS; i++) bars[i] *= fall;
        }
        levels[3] = levels[0] * 0.45 + levels[1] * 0.35 + levels[2] * 0.2;
      },
    };
  };
})();
