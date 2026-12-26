import { useEffect, useRef, useState } from "react";

/** The one player that may sound at a time: a second one pauses it. */
let current: { audio: HTMLAudioElement; id: string } | null = null;

/** Lets the canvas keep an off-screen card mounted while it sounds. */
export const isAudioPlaying = (id: string) => current?.id === id && !current.audio.paused;

const known = (secs?: number | null) => (typeof secs === "number" && Number.isFinite(secs) && secs > 0 ? secs : undefined);

/**
 * Playback state for one `<audio ref={player.ref} {...player.events} />`.
 * With a recorded duration nothing is fetched before the first play.
 */
export function useAudioPlayer({ id, src, durationSecs, autoPlay = false }: { id: string; src: string; durationSecs?: number; autoPlay?: boolean }) {
  const ref = useRef<HTMLAudioElement>(null);
  const recorded = known(durationSecs);
  const [playing, setPlaying] = useState(false);
  const [time, setTime] = useState(0);
  const [measured, setMeasured] = useState<number>();
  const [muted, setMuted] = useState(false);
  const [failed, setFailed] = useState(false);
  const duration = measured ?? recorded;

  // A blocked autoplay just stays paused. An unsupported file also raises `error`.
  const play = () => void ref.current?.play().catch(() => {});

  // A detached element keeps its decoder and may go on sounding, so the source is released explicitly.
  // Setting it here as well lets the effect run twice under StrictMode.
  useEffect(() => {
    const audio = ref.current;
    if (!audio) return;
    setPlaying(false);
    setTime(0);
    setMeasured(undefined);
    setFailed(false);
    audio.preload = recorded ? "none" : "metadata";
    audio.src = src;
    if (autoPlay) play();
    return () => {
      if (current?.audio === audio) current = null;
      audio.pause();
      audio.removeAttribute("src");
      audio.load();
    };
    // `recorded` only picks the preload mode: a late board update must not restart playback.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [src]);

  return {
    ref, playing, time, duration, muted, failed,
    toggle() {
      const audio = ref.current;
      if (!audio) return;
      if (audio.paused) play();
      else audio.pause();
    },
    seek(secs: number) {
      const audio = ref.current;
      if (!audio || !duration) return;
      const next = Math.max(0, Math.min(duration, secs));
      audio.currentTime = next;
      setTime(next);
    },
    toggleMuted() {
      if (ref.current) ref.current.muted = !ref.current.muted;
    },
    events: {
      onPlay() {
        const audio = ref.current!;
        if (current && current.audio !== audio) current.audio.pause();
        current = { audio, id };
        setPlaying(true);
      },
      onPause: () => setPlaying(false),
      onEnded: () => setPlaying(false),
      onTimeUpdate: () => setTime(ref.current?.currentTime ?? 0),
      onDurationChange: () => setMeasured(known(ref.current?.duration)),
      onVolumeChange: () => setMuted(!!ref.current?.muted),
      onError: () => {
        setPlaying(false);
        setFailed(true);
      },
    },
  };
}
