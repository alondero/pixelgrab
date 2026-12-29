import type { VideoClip } from "$lib/ipc/types";
import { keptEnd, keptStart, nextKeptTime } from "./timeline";

export type PlaybackStatus = "loading" | "ready" | "error";

export interface Playback {
  readonly element: HTMLVideoElement;
  readonly durationMs: number;
  readonly timeMs: number;
  readonly playing: boolean;
  readonly frame: number;
  readonly status: PlaybackStatus;
  play(): void;
  pause(): void;
  toggle(): void;
  seek(timeMs: number): void;
  dispose(): void;
}

export function createPlayback(options: {
  src: string;
  durationMs: number;
  clips: () => VideoClip[];
}): Playback {
  const { durationMs, clips } = options;
  const element = document.createElement("video");
  let timeMs = $state(0);
  let playing = $state(false);
  let frame = $state(0);
  let status = $state<PlaybackStatus>("loading");
  let pendingFrame: number | null = null;

  function moveTo(target: number) {
    timeMs = Math.min(Math.max(0, target), durationMs);
    element.currentTime = timeMs / 1_000;
  }

  function pause() {
    playing = false;
    if (pendingFrame !== null) cancelAnimationFrame(pendingFrame);
    pendingFrame = null;
    element.pause();
  }

  function finish() {
    pause();
    timeMs = keptEnd(clips());
    frame += 1;
  }

  function advance() {
    pendingFrame = null;
    if (!playing) return;
    if (element.seeking) {
      pendingFrame = requestAnimationFrame(advance);
      return;
    }
    const now = element.currentTime * 1_000;
    const kept = nextKeptTime(clips(), now);
    if (kept === null) {
      finish();
      return;
    }
    if (kept > now) moveTo(kept);
    else timeMs = Math.min(now, durationMs);
    frame += 1;
    pendingFrame = requestAnimationFrame(advance);
  }

  function play() {
    if (status !== "ready" || playing) return;
    const kept = nextKeptTime(clips(), timeMs);
    if (kept === null || timeMs >= durationMs) moveTo(keptStart(clips()));
    else if (kept !== timeMs) moveTo(kept);
    playing = true;
    element.play().catch(() => {
      if (playing) pause();
    });
    pendingFrame = requestAnimationFrame(advance);
  }

  const redraw = () => {
    frame += 1;
  };
  element.muted = true;
  element.playsInline = true;
  element.preload = "auto";
  element.addEventListener("loadeddata", () => {
    status = "ready";
    redraw();
  });
  element.addEventListener("seeked", redraw);
  element.addEventListener("ended", () => {
    if (playing) finish();
  });
  element.addEventListener("error", () => {
    pause();
    status = "error";
  });
  element.src = options.src;

  return {
    element,
    durationMs,
    get timeMs() {
      return timeMs;
    },
    get playing() {
      return playing;
    },
    get frame() {
      return frame;
    },
    get status() {
      return status;
    },
    play,
    pause,
    toggle() {
      if (playing) pause();
      else play();
    },
    seek(target: number) {
      if (playing) pause();
      moveTo(target);
    },
    dispose() {
      pause();
      element.removeAttribute("src");
      element.load();
    },
  };
}
