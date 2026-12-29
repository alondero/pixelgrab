import { fireEvent, render, screen } from "@testing-library/svelte";
import { tick } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { annotationStore } from "$lib/annotation/store.svelte";
import type { RevisionMetadata } from "$lib/ipc/types";
import VideoTimeline from "./VideoTimeline.svelte";
import { readyPlayback, type VideoHarness } from "./testing";
import { startSpanAt } from "./timeline";

const DURATION = 25_000;
let video: VideoHarness;

const key = (name: string, init: KeyboardEventInit = {}) =>
  fireEvent.keyDown(window, { key: name, ...init });

async function drawArrow() {
  annotationStore.beginDraft("arrow", { x: 0, y: 0 });
  annotationStore.updateDraft({ x: 40, y: 40 });
  annotationStore.commitDraft();
  await tick();
}

beforeEach(() => {
  if (typeof globalThis.PointerEvent === "undefined") vi.stubGlobal("PointerEvent", MouseEvent);
  const size = { width: 100, height: 80 };
  annotationStore.loadScene({
    size,
    crop: { origin: { x: 0, y: 0 }, size },
    schemaVersion: 1,
    sourceShelfId: "s",
    sourceCaptureId: "c",
    annotations: [],
    badgeCounter: 1,
    activeTool: "arrow",
    activeColor: "red",
    activeStroke: "medium",
    metadata: { title: "", note: "", tags: [] },
    video: {
      durationMs: DURATION,
      clips: [{ startMs: 0, endMs: DURATION, removed: false }],
    },
  } satisfies RevisionMetadata);
  video = readyPlayback(DURATION, () => annotationStore.clips);
  annotationStore.timeNewAnnotations(() =>
    startSpanAt({ startMs: 0, endMs: DURATION }, video.playback.timeMs, DURATION),
  );
  render(VideoTimeline, { playback: video.playback });
});

afterEach(() => {
  annotationStore.reset();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("VideoTimeline", () => {
  it("cuts five seconds from the middle with the keyboard, then undoes it", async () => {
    video.playback.seek(10_000);
    await key("s");
    video.playback.seek(15_000);
    await key("s");
    await fireEvent.click(screen.getAllByTestId("clip")[1]);
    await key("Delete");
    expect(screen.getByTestId("final-length")).toHaveTextContent("Final length 0:20.0");
    expect(screen.getAllByTestId("clip")[1]).toHaveAccessibleName(
      "Section 2, 0:10.0 to 0:15.0, cut",
    );
    annotationStore.undo();
    expect(annotationStore.clips.some((clip) => clip.removed)).toBe(false);
    expect(annotationStore.clips).toHaveLength(3);
  });

  it("times an arrow from where it was drawn until where the viewer stops", async () => {
    video.playback.seek(5_000);
    await drawArrow();
    await key(" ");
    video.playTo(8_000);
    await key(" ");
    expect(video.playback.playing).toBe(false);
    await key("]");
    expect(annotationStore.annotations[0].span).toEqual({ startMs: 5_000, endMs: 8_000 });
    await fireEvent.click(screen.getByRole("button", { name: "Whole video" }));
    expect(annotationStore.annotations[0].span).toBeUndefined();
    annotationStore.undo();
    expect(annotationStore.annotations[0].span).toEqual({ startMs: 5_000, endMs: 8_000 });
  });

  it("retimes only the annotation picked from the layer list", async () => {
    await drawArrow();
    await drawArrow();
    await fireEvent.click(screen.getAllByRole("button", { name: "Arrow" })[1]);
    video.playback.seek(4_000);
    await fireEvent.click(screen.getByRole("button", { name: "End here" }));
    expect(annotationStore.annotations.map((annotation) => annotation.span?.endMs)).toEqual([
      4_000,
      DURATION,
    ]);
  });

  it("resizes an annotation from its keyboard-operable edge", async () => {
    await drawArrow();
    const end = screen.getByRole("slider", { name: "Arrow end" });
    await fireEvent.keyDown(end, { key: "ArrowLeft", shiftKey: true });
    expect(annotationStore.annotations[0].span?.endMs).toBe(24_000);
    expect(end).toHaveAttribute("aria-valuetext", "0:24.0");
    expect(video.playback.timeMs).toBe(0);
  });

  it("records one undo step for a whole drag and none for a click", async () => {
    await drawArrow();
    const lane = screen.getByTestId("playhead").parentElement as HTMLElement;
    lane.getBoundingClientRect = () => ({ left: 0, width: 2_500 }) as DOMRect;
    const bar = screen.getByTestId("annotation-bar");
    const edge = screen.getByRole("slider", { name: "Arrow end" });
    await fireEvent.pointerDown(edge, { button: 0, clientX: 2_500 });
    await fireEvent.pointerMove(edge, { clientX: 1_500 });
    await fireEvent.pointerMove(edge, { clientX: 1_200 });
    await fireEvent.pointerUp(edge);
    expect(annotationStore.annotations[0].span).toEqual({ startMs: 0, endMs: 12_000 });
    annotationStore.undo();
    expect(annotationStore.annotations[0].span?.endMs).toBe(DURATION);
    await fireEvent.pointerDown(bar, { button: 0, clientX: 100 });
    await fireEvent.pointerUp(bar);
    annotationStore.undo();
    expect(annotationStore.annotations).toHaveLength(0);
  });

  it("leaves typing and modified shortcuts alone", async () => {
    const input = document.createElement("input");
    document.body.append(input);
    video.playback.seek(10_000);
    await fireEvent.keyDown(input, { key: "s" });
    await key("s", { ctrlKey: true });
    input.remove();
    expect(annotationStore.clips).toHaveLength(1);
  });
});
