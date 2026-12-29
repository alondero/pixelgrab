import { vi } from "vitest";
import type { VideoClip } from "$lib/ipc/types";
import { createPlayback, type Playback } from "./playback.svelte";

export interface VideoHarness {
  playback: Playback;
  playTo(ms: number): void;
}

export function stubVideoElement() {
  vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
  vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(() => {});
  vi.spyOn(HTMLMediaElement.prototype, "load").mockImplementation(() => {});
}

export function readyPlayback(durationMs: number, clips: () => VideoClip[]): VideoHarness {
  stubVideoElement();
  let pending: FrameRequestCallback | null = null;
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
    pending = callback;
    return 1;
  });
  vi.stubGlobal("cancelAnimationFrame", () => {
    pending = null;
  });
  const playback = createPlayback({ src: "clip.mp4", durationMs, clips });
  let seconds = 0;
  Object.defineProperty(playback.element, "currentTime", {
    get: () => seconds,
    set: (value: number) => {
      seconds = value;
    },
  });
  playback.element.dispatchEvent(new Event("loadeddata"));
  return {
    playback,
    playTo(ms) {
      seconds = ms / 1_000;
      const callback = pending;
      pending = null;
      callback?.(0);
    },
  };
}
