import { afterEach, describe, expect, it, vi } from "vitest";
import type { VideoClip } from "$lib/ipc/types";
import { readyPlayback, stubVideoElement } from "./testing";
import { createPlayback } from "./playback.svelte";

const clips: VideoClip[] = [
  { startMs: 0, endMs: 10_000, removed: false },
  { startMs: 10_000, endMs: 15_000, removed: true },
  { startMs: 15_000, endMs: 25_000, removed: false },
];

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("edited playback", () => {
  it("jumps over a cut section", () => {
    const { playback, playTo } = readyPlayback(25_000, () => clips);
    playback.play();
    playTo(9_990);
    expect(playback.timeMs).toBe(9_990);
    playTo(10_020);
    expect(playback.timeMs).toBe(15_000);
    expect(playback.playing).toBe(true);
  });

  it("stops at the end and restarts from the first kept footage", () => {
    const trimmed = [
      { startMs: 0, endMs: 2_000, removed: true },
      { startMs: 2_000, endMs: 6_000, removed: false },
      { startMs: 6_000, endMs: 8_000, removed: true },
    ];
    const { playback, playTo } = readyPlayback(8_000, () => trimmed);
    playback.play();
    expect(playback.timeMs).toBe(2_000);
    playTo(6_010);
    expect(playback.playing).toBe(false);
    expect(playback.timeMs).toBe(6_000);
    playback.play();
    expect(playback.timeMs).toBe(2_000);
  });

  it("waits for a restart seek to land before deciding it has reached the end", () => {
    const { playback, playTo } = readyPlayback(25_000, () => clips);
    playback.seek(25_000);
    playback.play();
    Object.defineProperty(playback.element, "seeking", { configurable: true, value: true });
    playTo(25_000);
    expect(playback.playing).toBe(true);
    expect(playback.timeMs).toBe(0);
    Object.defineProperty(playback.element, "seeking", { configurable: true, value: false });
    playTo(40);
    expect(playback.timeMs).toBe(40);
  });

  it("can inspect cut footage while paused", () => {
    const { playback } = readyPlayback(25_000, () => clips);
    playback.play();
    playback.seek(12_000);
    expect(playback.playing).toBe(false);
    expect(playback.timeMs).toBe(12_000);
    playback.seek(99_000);
    expect(playback.timeMs).toBe(25_000);
  });

  it("reports a recording that cannot be decoded and does not play it", () => {
    stubVideoElement();
    const playback = createPlayback({ src: "x", durationMs: 1_000, clips: () => clips });
    playback.element.dispatchEvent(new Event("error"));
    playback.play();
    expect(playback.status).toBe("error");
    expect(playback.playing).toBe(false);
  });
});
