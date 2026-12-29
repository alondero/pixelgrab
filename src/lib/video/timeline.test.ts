import { describe, expect, it } from "vitest";
import type { Annotation, VideoClip } from "$lib/ipc/types";
import {
  canRemove,
  cutAfter,
  cutBefore,
  endSpanAt,
  formatTime,
  isVisibleAt,
  keptDuration,
  moveBoundary,
  moveSpan,
  nextKeptTime,
  resizeSpan,
  setRemoved,
  snapTime,
  splitAt,
  startSpanAt,
} from "./timeline";

const DURATION = 25_000;
const whole: VideoClip[] = [{ startMs: 0, endMs: DURATION, removed: false }];
const middleCut = setRemoved(splitAt(splitAt(whole, 10_000), 15_000), 1, true);

function arrow(span?: Annotation["span"]): Annotation {
  return {
    id: 1,
    geometry: { kind: "arrow", tail: { x: 0, y: 0 }, tip: { x: 9, y: 9 } },
    color: "red",
    stroke: "medium",
    zOrder: 1,
    ...(span ? { span } : {}),
  };
}

describe("cutting a recording", () => {
  it("drops the middle five seconds and keeps both ends", () => {
    expect(middleCut).toEqual([
      { startMs: 0, endMs: 10_000, removed: false },
      { startMs: 10_000, endMs: 15_000, removed: true },
      { startMs: 15_000, endMs: DURATION, removed: false },
    ]);
    expect(keptDuration(middleCut)).toBe(20_000);
    expect(nextKeptTime(middleCut, 9_999)).toBe(9_999);
    expect(nextKeptTime(middleCut, 10_000)).toBe(15_000);
    expect(nextKeptTime(middleCut, DURATION)).toBeNull();
  });

  it("never removes the last kept section", () => {
    expect(setRemoved(whole, 0, true)).toBe(whole);
    expect(canRemove(whole, 0)).toBe(false);
    expect(cutBefore(whole, DURATION)).toBe(whole);
    expect(cutAfter(whole, 0)).toBe(whole);
  });

  it("refuses slivers too short to grab", () => {
    expect(splitAt(whole, 40)).toBe(whole);
    expect(splitAt(middleCut, 10_050)).toBe(middleCut);
  });

  it("trims both ends at the playhead", () => {
    const trimmed = cutAfter(cutBefore(whole, 2_000), 20_000);
    expect(keptDuration(trimmed)).toBe(18_000);
    expect(trimmed.map((clip) => clip.removed)).toEqual([true, false, true]);
  });

  it("moves a cut edge without passing its neighbours", () => {
    expect(moveBoundary(middleCut, 0, 12_000)[1].startMs).toBe(12_000);
    expect(moveBoundary(middleCut, 0, 24_000)[0].endMs).toBe(14_900);
    expect(moveBoundary(middleCut, 1, 0)[1].endMs).toBe(10_100);
  });
});

describe("annotation timing", () => {
  it("shows a timed annotation from its start until just before its end", () => {
    const timed = arrow({ startMs: 5_000, endMs: 8_000 });
    const at = (ms: number) => isVisibleAt(timed, ms, DURATION);
    expect([4_999.9, 5_000, 7_999.9, 8_000].map(at)).toEqual([false, true, true, false]);
    expect(isVisibleAt(arrow(), 0, DURATION)).toBe(true);
  });

  it("keeps an annotation that runs to the end on the final frame", () => {
    expect(isVisibleAt(arrow({ startMs: 5_000, endMs: DURATION }), DURATION, DURATION)).toBe(true);
  });

  it("starts and ends an annotation at the playhead", () => {
    const span = startSpanAt({ startMs: 0, endMs: DURATION }, 5_000, DURATION);
    expect(endSpanAt(span, 8_000, DURATION)).toEqual({ startMs: 5_000, endMs: 8_000 });
    expect(startSpanAt({ startMs: 0, endMs: 3_000 }, 6_000, DURATION)).toEqual({
      startMs: 6_000,
      endMs: 6_100,
    });
    expect(startSpanAt({ startMs: 0, endMs: DURATION }, DURATION, DURATION)).toEqual({
      startMs: 24_900,
      endMs: DURATION,
    });
  });

  it("drags edges and whole spans inside the recording", () => {
    const span = { startMs: 5_000, endMs: 8_000 };
    expect(resizeSpan(span, "end", 1_000, DURATION)).toEqual({ startMs: 5_000, endMs: 5_100 });
    expect(resizeSpan(span, "start", 9_000, DURATION)).toEqual({ startMs: 7_900, endMs: 8_000 });
    expect(moveSpan(span, 24_000, DURATION)).toEqual({ startMs: 22_000, endMs: DURATION });
  });
});

it("snaps to the closest target within reach", () => {
  expect(snapTime(9_920, [0, 10_000, 9_800], 150)).toBe(10_000);
  expect(snapTime(9_700, [10_000], 150)).toBe(9_700);
});

it("formats times to a tenth of a second", () => {
  expect([0, 5_249, 62_500].map(formatTime)).toEqual(["0:00.0", "0:05.2", "1:02.5"]);
});
