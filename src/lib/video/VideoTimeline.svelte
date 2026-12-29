<script lang="ts">
  import type { Annotation, AnnotationKind, TimeSpan } from "$lib/ipc/types";
  import { COLOR_HEX } from "$lib/annotation/shapes";
  import { annotationStore } from "$lib/annotation/store.svelte";
  import type { Playback } from "./playback.svelte";
  import {
    canRemove,
    canSplit,
    clipIndexAt,
    cutAfter,
    cutBefore,
    endSpanAt,
    formatTime,
    isVisibleAt,
    keptDuration,
    moveBoundary,
    moveSpan,
    resizeSpan,
    rulerStep,
    setRemoved,
    snapTime,
    spanOf,
    splitAt,
    startSpanAt,
  } from "./timeline";

  let { playback }: { playback: Playback } = $props();

  const SNAP_PX = 7;
  const FRAME_MS = 1_000 / 30;
  const NAMES: Record<AnnotationKind, string> = {
    arrow: "Arrow",
    line: "Line",
    rectangle: "Rectangle",
    ellipse: "Ellipse",
    freehand: "Pen",
    highlight: "Highlight",
    text: "Text",
    numbered_badge: "Step",
    blur: "Blur",
  };

  let lane: HTMLDivElement;
  let selectedClip = $state<number | null>(null);

  const duration = $derived(playback.durationMs);
  const clips = $derived(annotationStore.clips);
  const activeClip = $derived(
    selectedClip !== null && selectedClip < clips.length
      ? selectedClip
      : clipIndexAt(clips, playback.timeMs),
  );
  const layers = $derived(
    [...annotationStore.annotations].sort((a, b) => b.zOrder - a.zOrder || b.id - a.id),
  );
  const timed = $derived(
    annotationStore.annotations.filter((annotation) =>
      annotationStore.timingIds.includes(annotation.id),
    ),
  );
  const ticks = $derived.by(() => {
    const step = rulerStep(duration);
    return Array.from({ length: Math.ceil(duration / step - 0.4) }, (_, index) => index * step);
  });

  function percent(ms: number): string {
    return `${(ms / duration) * 100}%`;
  }

  function nameOf(annotation: Annotation): string {
    if (annotation.geometry.kind === "text") {
      return annotation.geometry.text.trim().split("\n")[0].slice(0, 40) || NAMES.text;
    }
    const number = annotation.number === undefined ? "" : ` ${annotation.number}`;
    return NAMES[annotation.geometry.kind] + number;
  }

  function describe(span: TimeSpan): string {
    return `${formatTime(span.startMs)} to ${formatTime(span.endMs)}`;
  }

  function timeAt(clientX: number): number {
    const rect = lane.getBoundingClientRect();
    if (rect.width === 0) return 0;
    return Math.min(duration, Math.max(0, ((clientX - rect.left) / rect.width) * duration));
  }

  function snapped(timeMs: number, ignored: number[] = []): number {
    const width = lane.getBoundingClientRect().width || 1;
    const targets = [0, playback.timeMs, ...clips.map((clip) => clip.endMs)].filter(
      (target) => !ignored.includes(target),
    );
    return snapTime(timeMs, targets, (SNAP_PX / width) * duration);
  }

  function drag(event: PointerEvent, onMove: (timeMs: number) => void, onEnd = () => {}) {
    if (event.button !== 0) return;
    const target = event.currentTarget as HTMLElement;
    target.setPointerCapture?.(event.pointerId);
    const move = (next: PointerEvent) => onMove(timeAt(next.clientX));
    const stop = () => {
      target.removeEventListener("pointermove", move);
      target.removeEventListener("lostpointercapture", stop);
      target.removeEventListener("pointerup", stop);
      target.removeEventListener("pointercancel", stop);
      onEnd();
    };
    target.addEventListener("pointermove", move);
    target.addEventListener("lostpointercapture", stop);
    target.addEventListener("pointerup", stop);
    target.addEventListener("pointercancel", stop);
  }

  function dragTiming(event: PointerEvent, onMove: (timeMs: number) => void) {
    if (event.button !== 0) return;
    playback.pause();
    annotationStore.beginTimingDrag();
    drag(event, onMove, () => annotationStore.endTimingDrag());
  }

  function onSliderKey(event: KeyboardEvent, value: number, set: (timeMs: number) => void) {
    const step = event.shiftKey ? 1_000 : 100;
    const targets: Record<string, number> = {
      ArrowLeft: value - step,
      ArrowDown: value - step,
      ArrowRight: value + step,
      ArrowUp: value + step,
      PageDown: value - 5_000,
      PageUp: value + 5_000,
      Home: 0,
      End: duration,
    };
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    if (!(event.key in targets)) return;
    event.preventDefault();
    event.stopPropagation();
    set(Math.min(duration, Math.max(0, targets[event.key])));
  }

  function scrub(event: PointerEvent) {
    if (event.button !== 0) return;
    selectedClip = null;
    playback.seek(timeAt(event.clientX));
    drag(event, (timeMs) => playback.seek(timeMs));
  }

  function pickClip(event: MouseEvent, index: number) {
    if (event.detail !== 0) playback.seek(timeAt(event.clientX));
    annotationStore.clearSelection();
    selectedClip = index;
  }

  function split() {
    annotationStore.setClips(splitAt(clips, playback.timeMs));
    selectedClip = null;
  }

  function toggleRemoved() {
    const clip = clips[activeClip];
    if (!clip) return;
    annotationStore.setClips(setRemoved(clips, activeClip, !clip.removed));
  }

  function pickLayer(annotation: Annotation) {
    selectedClip = null;
    annotationStore.selectOnly(annotation.id);
    if (!isVisibleAt(annotation, playback.timeMs, duration)) {
      playback.seek(spanOf(annotation, duration).startMs);
    }
  }

  function setSpan(annotation: Annotation, span: TimeSpan) {
    annotationStore.setSpans(new Map([[annotation.id, span]]));
  }

  function dragLayer(event: PointerEvent, annotation: Annotation) {
    if (event.button !== 0) return;
    pickLayer(annotation);
    const span = spanOf(annotation, duration);
    const grabbed = timeAt(event.clientX) - span.startMs;
    dragTiming(event, (timeMs) =>
      setSpan(annotation, moveSpan(span, snapped(timeMs - grabbed), duration)),
    );
  }

  function resizeLayer(event: PointerEvent, annotation: Annotation, edge: "start" | "end") {
    event.stopPropagation();
    if (event.button !== 0) return;
    annotationStore.selectOnly(annotation.id);
    dragTiming(event, (timeMs) =>
      setSpan(
        annotation,
        resizeSpan(spanOf(annotation, duration), edge, snapped(timeMs), duration),
      ),
    );
  }

  function retime(change: (span: TimeSpan) => TimeSpan | undefined) {
    annotationStore.setSpans(
      new Map(timed.map((annotation) => [annotation.id, change(spanOf(annotation, duration))])),
    );
  }

  const startHere = () => retime((span) => startSpanAt(span, playback.timeMs, duration));
  const endHere = () => retime((span) => endSpanAt(span, playback.timeMs, duration));

  function movesAnAnnotation(): boolean {
    return (
      !playback.playing &&
      annotationStore.annotations.some(
        (annotation) =>
          annotationStore.isSelected(annotation.id) &&
          isVisibleAt(annotation, playback.timeMs, duration),
      )
    );
  }

  function onWindowKeyDown(event: KeyboardEvent) {
    const target = event.target;
    if (
      event.defaultPrevented ||
      event.ctrlKey ||
      event.metaKey ||
      event.altKey ||
      target instanceof HTMLInputElement ||
      target instanceof HTMLTextAreaElement
    ) {
      return;
    }
    if (event.key === " ") {
      if (target instanceof HTMLButtonElement && target.matches(":focus-visible")) return;
      event.preventDefault();
      if (!event.repeat) playback.toggle();
      return;
    }
    if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
      if (movesAnAnnotation()) return;
      const step = event.shiftKey ? 1_000 : 100;
      event.preventDefault();
      playback.seek(playback.timeMs + (event.key === "ArrowLeft" ? -step : step));
      return;
    }
    if (event.key === "Delete" || event.key === "Backspace") {
      if (selectedClip === null || annotationStore.selection.size > 0) return;
      event.preventDefault();
      toggleRemoved();
      return;
    }
    const actions: Record<string, () => void> = {
      s: split,
      ",": () => playback.seek(playback.timeMs - FRAME_MS),
      ".": () => playback.seek(playback.timeMs + FRAME_MS),
      "[": startHere,
      "]": endHere,
      Home: () => playback.seek(0),
      End: () => playback.seek(duration),
    };
    const action = actions[event.key.length === 1 ? event.key.toLowerCase() : event.key];
    if (!action) return;
    event.preventDefault();
    action();
  }
</script>

<svelte:window onkeydown={onWindowKeyDown} />

<section class="timeline" aria-label="Video timeline" data-testid="video-timeline">
  <div class="transport">
    <button
      type="button"
      class="btn play"
      aria-label={playback.playing ? "Pause (Space)" : "Play (Space)"}
      title={playback.playing ? "Pause (Space)" : "Play (Space)"}
      disabled={playback.status !== "ready"}
      onclick={() => playback.toggle()}
    >
      <svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
        {#if playback.playing}
          <path d="M4 3H7V13H4ZM9 3H12V13H9Z" />
        {:else}
          <path d="M4.5 2.75L13 8L4.5 13.25Z" />
        {/if}
      </svg>
    </button>
    <span class="time" data-testid="video-time">
      {formatTime(playback.timeMs)} <span class="muted">/ {formatTime(duration)}</span>
    </span>
    <span class="length" data-testid="final-length">
      Final length {formatTime(keptDuration(clips))}
    </span>

    <div class="group" role="group" aria-label="Cut the video">
      <button
        type="button"
        class="btn"
        title="Split at the playhead (S)"
        disabled={!canSplit(clips, playback.timeMs)}
        onclick={split}
      >
        Split
      </button>
      <button
        type="button"
        class="btn"
        title="Cut or bring back the selected section (Delete)"
        disabled={!clips[activeClip]?.removed && !canRemove(clips, activeClip)}
        onclick={toggleRemoved}
      >
        {clips[activeClip]?.removed ? "Restore section" : "Cut section"}
      </button>
      <button
        type="button"
        class="btn"
        title="Cut everything before the playhead"
        onclick={() => annotationStore.setClips(cutBefore(clips, playback.timeMs))}
      >
        Cut before
      </button>
      <button
        type="button"
        class="btn"
        title="Cut everything after the playhead"
        onclick={() => annotationStore.setClips(cutAfter(clips, playback.timeMs))}
      >
        Cut after
      </button>
    </div>

    <div class="group timing" role="group" aria-label="Annotation timing">
      <span class="target" data-testid="timing-target">
        {timed.length === 0
          ? "No annotation"
          : timed.length === 1
            ? nameOf(timed[0])
            : `${timed.length} annotations`}
      </span>
      <button
        type="button"
        class="btn"
        title="Show from the playhead ([)"
        disabled={timed.length === 0}
        onclick={startHere}
      >
        Start here
      </button>
      <button
        type="button"
        class="btn"
        title="Hide from the playhead (])"
        disabled={timed.length === 0}
        onclick={endHere}
      >
        End here
      </button>
      <button
        type="button"
        class="btn"
        title="Show for the whole video"
        disabled={timed.length === 0}
        onclick={() => retime(() => undefined)}
      >
        Whole video
      </button>
    </div>
  </div>

  <div class="tracks">
    <div class="labels">
      <span class="label ruler-label">Time</span>
      <span class="label clip-label">Video</span>
      {#each layers as annotation (annotation.id)}
        <button
          type="button"
          class="label layer-label"
          class:active={annotationStore.timingIds.includes(annotation.id)}
          aria-pressed={annotationStore.isSelected(annotation.id)}
          title={nameOf(annotation)}
          onclick={() => pickLayer(annotation)}
        >
          <span class="swatch" style:background={COLOR_HEX[annotation.color]} aria-hidden="true"
          ></span>
          <span class="name">{nameOf(annotation)}</span>
        </button>
      {/each}
    </div>

    <div class="lanes" bind:this={lane}>
      <div
        class="ruler"
        role="slider"
        tabindex="0"
        aria-label="Playhead"
        aria-valuemin="0"
        aria-valuemax={duration}
        aria-valuenow={Math.round(playback.timeMs)}
        aria-valuetext={formatTime(playback.timeMs)}
        data-testid="playhead"
        onpointerdown={scrub}
        onkeydown={(event) =>
          onSliderKey(event, playback.timeMs, (timeMs) => playback.seek(timeMs))}
      >
        {#each ticks as tick (tick)}
          <span class="tick" style:left={percent(tick)}>{formatTime(tick)}</span>
        {/each}
      </div>

      <div class="clips">
        {#each clips as clip, index (index)}
          <button
            type="button"
            class="clip"
            class:removed={clip.removed}
            class:selected={selectedClip === index}
            aria-pressed={selectedClip === index}
            aria-label="Section {index + 1}, {describe(clip)}{clip.removed ? ', cut' : ''}"
            data-testid="clip"
            style:left={percent(clip.startMs)}
            style:width={percent(clip.endMs - clip.startMs)}
            onclick={(event) => pickClip(event, index)}
          >
            <span class="name">
              {clip.removed ? "Cut" : formatTime(clip.endMs - clip.startMs)}
            </span>
          </button>
        {/each}
        {#each clips.slice(1) as clip, index (index)}
          <div
            class="edge boundary"
            role="slider"
            tabindex="0"
            aria-label="Edge between sections {index + 1} and {index + 2}"
            aria-valuemin="0"
            aria-valuemax={duration}
            aria-valuenow={clip.startMs}
            aria-valuetext={formatTime(clip.startMs)}
            style:left={percent(clip.startMs)}
            onpointerdown={(event) =>
              dragTiming(event, (timeMs) =>
                annotationStore.setClips(
                  moveBoundary(clips, index, snapped(timeMs, [clips[index].endMs])),
                ),
              )}
            onkeydown={(event) =>
              onSliderKey(event, clip.startMs, (timeMs) =>
                annotationStore.setClips(moveBoundary(clips, index, timeMs)),
              )}
          ></div>
        {/each}
      </div>

      {#each layers as annotation (annotation.id)}
        {@const span = spanOf(annotation, duration)}
        {@const name = nameOf(annotation)}
        <div class="layer" class:active={annotationStore.timingIds.includes(annotation.id)}>
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div
            class="bar"
            data-testid="annotation-bar"
            style:left={percent(span.startMs)}
            style:width={percent(span.endMs - span.startMs)}
            style:--layer={COLOR_HEX[annotation.color]}
            onpointerdown={(event) => dragLayer(event, annotation)}
          >
            {#each ["start", "end"] as const as edge (edge)}
              {@const at = edge === "start" ? span.startMs : span.endMs}
              <div
                class="edge {edge}"
                role="slider"
                tabindex="0"
                aria-label="{name} {edge}"
                aria-valuemin="0"
                aria-valuemax={duration}
                aria-valuenow={at}
                aria-valuetext={formatTime(at)}
                onpointerdown={(event) => resizeLayer(event, annotation, edge)}
                onkeydown={(event) =>
                  onSliderKey(event, at, (timeMs) =>
                    setSpan(annotation, resizeSpan(span, edge, timeMs, duration)),
                  )}
              ></div>
            {/each}
          </div>
        </div>
      {/each}

      {#each clips as clip, index (index)}
        {#if clip.removed}
          <div
            class="cut-shade"
            style:left={percent(clip.startMs)}
            style:width={percent(clip.endMs - clip.startMs)}
          ></div>
        {/if}
      {/each}
      <div class="playhead" style:left={percent(playback.timeMs)}></div>
    </div>
  </div>
</section>

<style>
  .timeline {
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px 12px 10px;
    background: #1a1d25;
    border-top: 1px solid rgba(255, 255, 255, 0.08);
    font-size: 0.76rem;
    box-sizing: border-box;
  }

  .transport,
  .group {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }

  .group {
    padding-left: 10px;
    border-left: 1px solid rgba(255, 255, 255, 0.14);
  }

  .btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-height: 26px;
    padding: 2px 9px;
    border-radius: 6px;
    border: 1px solid rgba(255, 255, 255, 0.13);
    background: rgba(255, 255, 255, 0.07);
    color: #f3f5fb;
    font: inherit;
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
  }

  .btn:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.14);
  }

  .btn:disabled {
    opacity: 0.42;
    cursor: default;
  }

  .btn.play {
    width: 32px;
    padding: 0;
    background: #5b5ef6;
    border-color: rgba(164, 168, 255, 0.45);
  }

  .btn.play svg {
    width: 14px;
    height: 14px;
  }

  .time,
  .length {
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .time {
    font-weight: 600;
  }

  .muted {
    font-weight: 400;
    color: rgba(226, 232, 245, 0.72);
  }

  .length {
    padding: 3px 8px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.07);
    color: rgba(236, 239, 247, 0.9);
  }

  .target {
    width: 96px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 600;
  }

  .tracks {
    display: flex;
    height: 132px;
    overflow: hidden auto;
  }

  .labels {
    flex: 0 0 104px;
    min-width: 0;
  }

  .label {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    padding: 0 8px 0 4px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: rgba(226, 232, 245, 0.78);
    font: inherit;
    text-align: left;
    box-sizing: border-box;
  }

  .ruler-label,
  .ruler {
    height: 22px;
  }

  .ruler-label,
  .ruler {
    position: sticky;
    top: 0;
    z-index: 3;
    background: #1a1d25;
  }

  .clip-label,
  .clips {
    height: 32px;
  }

  .layer-label,
  .layer {
    height: 24px;
  }

  .layer-label {
    cursor: pointer;
  }

  .layer-label:hover,
  .layer-label.active,
  .layer.active {
    background: rgba(124, 130, 255, 0.2);
    color: #ffffff;
  }

  .swatch {
    flex: 0 0 9px;
    height: 9px;
    border-radius: 3px;
    border: 1px solid rgba(255, 255, 255, 0.5);
    box-sizing: border-box;
  }

  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .lanes {
    position: relative;
    flex: 1 1 auto;
    min-width: 0;
    margin-right: 6px;
  }

  .ruler {
    cursor: ew-resize;
    touch-action: none;
    border-bottom: 1px solid rgba(255, 255, 255, 0.12);
    box-sizing: border-box;
  }

  .tick {
    position: absolute;
    top: 2px;
    padding-left: 4px;
    border-left: 1px solid rgba(255, 255, 255, 0.3);
    color: rgba(226, 232, 245, 0.72);
    font-size: 0.68rem;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    pointer-events: none;
  }

  .clips,
  .layer {
    position: relative;
  }

  .clip {
    position: absolute;
    top: 3px;
    bottom: 3px;
    display: flex;
    align-items: center;
    padding: 0 9px;
    border: 1px solid rgba(164, 168, 255, 0.6);
    border-radius: 5px;
    background: #3a3f78;
    color: #ffffff;
    font: inherit;
    font-variant-numeric: tabular-nums;
    overflow: hidden;
    cursor: pointer;
    box-sizing: border-box;
  }

  .clip.removed {
    border-style: dashed;
    border-color: rgba(255, 255, 255, 0.36);
    background: #23262f;
    color: rgba(236, 239, 247, 0.82);
    text-decoration: line-through;
  }

  .clip.selected {
    border: 2px solid #ffffff;
  }

  .bar {
    position: absolute;
    top: 4px;
    bottom: 4px;
    min-width: 4px;
    border-radius: 4px;
    border: 1px solid var(--layer);
    background: color-mix(in srgb, var(--layer) 48%, #1a1d25);
    cursor: grab;
    touch-action: none;
    box-sizing: border-box;
  }

  .edge {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 10px;
    cursor: ew-resize;
    touch-action: none;
  }

  .edge::after {
    content: "";
    position: absolute;
    top: 2px;
    bottom: 2px;
    left: 4px;
    width: 2px;
    border-radius: 1px;
    background: rgba(255, 255, 255, 0.85);
  }

  .edge.start {
    left: -5px;
  }

  .edge.end {
    right: -5px;
  }

  .edge.boundary {
    transform: translateX(-5px);
  }

  .cut-shade {
    position: absolute;
    top: 54px;
    bottom: 0;
    background: repeating-linear-gradient(
      -45deg,
      rgba(12, 14, 19, 0.72) 0 5px,
      rgba(12, 14, 19, 0.36) 5px 10px
    );
    pointer-events: none;
  }

  .playhead {
    position: absolute;
    top: 0;
    bottom: 0;
    z-index: 4;
    width: 2px;
    transform: translateX(-1px);
    background: #ff5d6c;
    pointer-events: none;
  }

  .playhead::before {
    content: "";
    position: absolute;
    top: 0;
    left: -4px;
    border: 5px solid transparent;
    border-top: 7px solid #ff5d6c;
  }

  .btn:focus-visible,
  .label:focus-visible,
  .clip:focus-visible,
  .ruler:focus-visible,
  .edge:focus-visible {
    outline: 2px solid #7fb3ff;
    outline-offset: 1px;
    z-index: 2;
  }
</style>
