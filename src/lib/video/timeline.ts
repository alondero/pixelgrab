import type { Annotation, TimeSpan, VideoClip } from "$lib/ipc/types";

export const MIN_LENGTH_MS = 100;

function clamp(value: number, low: number, high: number): number {
  return Math.min(Math.max(value, low), high);
}

export function formatTime(ms: number): string {
  const tenths = Math.floor(Math.max(0, ms) / 100);
  const seconds = Math.floor(tenths / 10);
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}.${tenths % 10}`;
}

export function keptDuration(clips: VideoClip[]): number {
  return clips
    .filter((clip) => !clip.removed)
    .reduce((total, clip) => total + clip.endMs - clip.startMs, 0);
}

export function clipIndexAt(clips: VideoClip[], timeMs: number): number {
  const index = clips.findIndex((clip) => timeMs < clip.endMs);
  return index === -1 ? clips.length - 1 : index;
}

export function keptStart(clips: VideoClip[]): number {
  return clips.find((clip) => !clip.removed)?.startMs ?? 0;
}

export function keptEnd(clips: VideoClip[]): number {
  return clips.reduce((end, clip) => (clip.removed ? end : clip.endMs), 0);
}

export function nextKeptTime(clips: VideoClip[], timeMs: number): number | null {
  const next = clips.find((clip) => !clip.removed && timeMs < clip.endMs);
  return next ? Math.max(timeMs, next.startMs) : null;
}

export function canSplit(clips: VideoClip[], timeMs: number): boolean {
  const at = Math.round(timeMs);
  const clip = clips[clipIndexAt(clips, at)];
  return !!clip && at - clip.startMs >= MIN_LENGTH_MS && clip.endMs - at >= MIN_LENGTH_MS;
}

export function splitAt(clips: VideoClip[], timeMs: number): VideoClip[] {
  if (!canSplit(clips, timeMs)) return clips;
  const at = Math.round(timeMs);
  const index = clipIndexAt(clips, at);
  const clip = clips[index];
  return [
    ...clips.slice(0, index),
    { ...clip, endMs: at },
    { ...clip, startMs: at },
    ...clips.slice(index + 1),
  ];
}

function keepingSomething(before: VideoClip[], after: VideoClip[]): VideoClip[] {
  return after.some((clip) => !clip.removed) ? after : before;
}

export function setRemoved(clips: VideoClip[], index: number, removed: boolean): VideoClip[] {
  return keepingSomething(
    clips,
    clips.map((clip, i) => (i === index ? { ...clip, removed } : clip)),
  );
}

export function canRemove(clips: VideoClip[], index: number): boolean {
  return clips.some((clip, i) => i !== index && !clip.removed);
}

function cutSide(
  clips: VideoClip[],
  timeMs: number,
  isCut: (clip: VideoClip, at: number) => boolean,
): VideoClip[] {
  const at = Math.round(timeMs);
  const parts = splitAt(clips, at);
  const boundary = parts.some((clip) => clip.startMs === at || clip.endMs === at);
  if (!boundary) return clips;
  return keepingSomething(
    clips,
    parts.map((clip) => (isCut(clip, at) ? { ...clip, removed: true } : clip)),
  );
}

export function cutBefore(clips: VideoClip[], timeMs: number): VideoClip[] {
  return cutSide(clips, timeMs, (clip, at) => clip.endMs <= at);
}

export function cutAfter(clips: VideoClip[], timeMs: number): VideoClip[] {
  return cutSide(clips, timeMs, (clip, at) => clip.startMs >= at);
}

export function moveBoundary(clips: VideoClip[], index: number, timeMs: number): VideoClip[] {
  const left = clips[index];
  const right = clips[index + 1];
  if (!left || !right) return clips;
  const at = clamp(Math.round(timeMs), left.startMs + MIN_LENGTH_MS, right.endMs - MIN_LENGTH_MS);
  return [
    ...clips.slice(0, index),
    { ...left, endMs: at },
    { ...right, startMs: at },
    ...clips.slice(index + 2),
  ];
}

export function spanOf(annotation: Annotation, durationMs: number): TimeSpan {
  return annotation.span ?? { startMs: 0, endMs: durationMs };
}

export function isVisibleAt(annotation: Annotation, timeMs: number, durationMs: number): boolean {
  if (!annotation.span) return true;
  const at = Math.min(Math.floor(timeMs), durationMs - 1);
  return at >= annotation.span.startMs && at < annotation.span.endMs;
}

export function startSpanAt(span: TimeSpan, timeMs: number, durationMs: number): TimeSpan {
  const startMs = clamp(Math.round(timeMs), 0, Math.max(0, durationMs - MIN_LENGTH_MS));
  return {
    startMs,
    endMs: Math.min(durationMs, Math.max(span.endMs, startMs + MIN_LENGTH_MS)),
  };
}

export function endSpanAt(span: TimeSpan, timeMs: number, durationMs: number): TimeSpan {
  const endMs = clamp(Math.round(timeMs), Math.min(MIN_LENGTH_MS, durationMs), durationMs);
  return { startMs: Math.max(0, Math.min(span.startMs, endMs - MIN_LENGTH_MS)), endMs };
}

export function resizeSpan(
  span: TimeSpan,
  edge: "start" | "end",
  timeMs: number,
  durationMs: number,
): TimeSpan {
  return edge === "start"
    ? startSpanAt(span, Math.min(timeMs, span.endMs - MIN_LENGTH_MS), durationMs)
    : endSpanAt(span, Math.max(timeMs, span.startMs + MIN_LENGTH_MS), durationMs);
}

export function moveSpan(span: TimeSpan, startMs: number, durationMs: number): TimeSpan {
  const length = span.endMs - span.startMs;
  const start = clamp(Math.round(startMs), 0, durationMs - length);
  return { startMs: start, endMs: start + length };
}

export function snapTime(timeMs: number, targets: number[], toleranceMs: number): number {
  let best = timeMs;
  let distance = toleranceMs;
  for (const target of targets) {
    const away = Math.abs(target - timeMs);
    if (away <= distance) {
      best = target;
      distance = away;
    }
  }
  return best;
}

export function rulerStep(durationMs: number, maxTicks = 8): number {
  const steps = [500, 1_000, 2_000, 5_000, 10_000, 15_000, 30_000, 60_000, 120_000, 300_000];
  return steps.find((step) => durationMs / step <= maxTicks) ?? 600_000;
}
