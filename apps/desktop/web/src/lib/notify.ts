import { api, errorText } from "../api";
import { readToggle } from "./prefs";

export type DoneKind = "done" | "error";

const COOLDOWN_MS = 2000;
/** A chime the browser held back for this long is no longer news. */
const STALE_MS = 500;
let lastAt = -Infinity;
let audio: AudioContext | undefined;

/** Two quiet notes, about 180ms: rising when done, falling on an error. */
export async function playCompletionChime(kind: DoneKind) {
  try {
    audio ??= new AudioContext();
    const ctx = audio;
    if (ctx.state !== "running") {
      const asked = performance.now();
      await ctx.resume();
      if (performance.now() - asked > STALE_MS) return;
    }
    const notes = kind === "done" ? [659.25, 880] : [440, 349.23];
    notes.forEach((frequency, i) => {
      const at = ctx.currentTime + 0.01 + i * 0.07;
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = kind === "done" ? "sine" : "triangle";
      osc.frequency.value = frequency;
      gain.gain.setValueAtTime(0.0001, at);
      gain.gain.exponentialRampToValueAtTime(0.045, at + 0.015);
      gain.gain.exponentialRampToValueAtTime(0.0001, at + 0.11);
      osc.connect(gain).connect(ctx.destination);
      osc.start(at);
      osc.stop(at + 0.12);
    });
  } catch {
    /* no audio device, or autoplay is blocked */
  }
}

/** Reports finished work while the user is elsewhere. A burst of results counts as one. */
export function notifyTaskDone(title: string, body: string, kind: DoneKind = "done") {
  if (document.hasFocus() && !document.hidden) return;
  const now = performance.now();
  if (now - lastAt < COOLDOWN_MS) return;
  lastAt = now;
  if (readToggle("notifyOnComplete"))
    void api.notifyCompletion(title, body).catch((err) => console.warn("[sietch] notification failed:", errorText(err)));
  if (readToggle("notifySound")) void playCompletionChime(kind);
}
