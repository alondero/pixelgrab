<script lang="ts">
  import { onMount } from "svelte";
  import { emit, listen, type UnlistenFn } from "@tauri-apps/api/event";
  import {
    getMonitorLayout,
    getSessionSnapshot,
    requestCommit,
    requestCancel,
    saveCaptureAs,
    showMainWindow,
    startRegionRecording,
  } from "$lib/ipc/commands";
  import KonvaStage from "./KonvaStage.svelte";
  import AnnotationToolbar from "$lib/annotation/AnnotationToolbar.svelte";
  import { annotationStore } from "$lib/annotation/store.svelte";
  import { commitOptions, type CommitTarget } from "./commitIntent";
  import { pickMonitorForRegion } from "$lib/recorder/monitor";
  import type {
    CaptureMode,
    CaptureResponse,
    CaptureResolutionDto,
    MonitorLayout,
    PhysicalBounds,
  } from "$lib/ipc/types";

  let capture = $state<CaptureResolutionDto | null>(null);
  let captureMode = $state<CaptureMode>("image");
  let monitorLayout = $state<MonitorLayout | null>(null);
  let modeAnnouncement = $state("");
  let selection = $state<PhysicalBounds | null>(null);
  let recording = $state(false);
  let recordingError = $state<string | null>(null);
  let editBeforeSharing = $state(false);
  let commitError = $state<string | null>(null);
  let saveAsError = $state<string | null>(null);
  let lastSaveAsPath = $state<string | null>(null);
  let committing = $state(false);
  let stageWidth = $state(1920);
  let stageHeight = $state(1080);
  let barWidth = $state(0);
  let barHeight = $state(0);

  const selectionCss = $derived.by(() => {
    if (!selection || !capture) return null;
    const sx = stageWidth / capture.bounds.size.width;
    const sy = stageHeight / capture.bounds.size.height;
    return {
      x: (selection.origin.x - capture.bounds.origin.x) * sx,
      y: (selection.origin.y - capture.bounds.origin.y) * sy,
      width: selection.size.width * sx,
      height: selection.size.height * sy,
    };
  });

  const barPosition = $derived.by(() => {
    const rect = selectionCss;
    if (!rect) return null;
    const gap = 12;
    const margin = 8;
    const sizeLabel = 30;
    const width = barWidth || 560;
    const height = barHeight || 44;
    let top = rect.y + rect.height + gap;
    if (top + height > stageHeight - margin) {
      const above = rect.y - gap - sizeLabel - height;
      top = above >= margin ? above : Math.max(margin, rect.y + rect.height - gap - height);
    }
    const centred = rect.x + rect.width / 2 - width / 2;
    const left = Math.max(margin, Math.min(centred, stageWidth - width - margin));
    return { left, top };
  });

  const showEditBar = $derived(
    selection !== null && captureMode !== "video" && (editBeforeSharing || !committing),
  );
  const showRecordBar = $derived(selection !== null && captureMode === "video");
  const annotationCount = $derived(annotationStore.annotations.length);
  const reselectNote = $derived(
    captureMode === "video" && annotationCount > 0
      ? `(discards the screenshot's ${annotationCount} annotation${annotationCount === 1 ? "" : "s"})`
      : null,
  );

  const modeBarAnchor = $derived.by(() => {
    if (!capture || !monitorLayout) return null;
    const primary =
      monitorLayout.monitors.find((m) => m.isPrimary) ?? monitorLayout.monitors[0] ?? null;
    if (!primary) return null;
    const sx = stageWidth / capture.bounds.size.width;
    const sy = stageHeight / capture.bounds.size.height;
    const left =
      (primary.bounds.origin.x - capture.bounds.origin.x + primary.bounds.size.width / 2) * sx;
    const top = (primary.bounds.origin.y - capture.bounds.origin.y) * sy;
    if (left <= 0 || left >= stageWidth || top < 0 || top >= stageHeight) return null;
    return { left, top };
  });

  const CAPTURE_MODES: { id: CaptureMode; label: string; key: string; hint: string }[] = [
    { id: "image", label: "Screenshot", key: "1", hint: "Capture a still image of an area" },
    { id: "video", label: "Video", key: "2", hint: "Record a video of an area" },
  ];

  function setCaptureMode(next: CaptureMode) {
    if (!capture || next === captureMode || recording || committing) return;
    if (annotationStore.draft || annotationStore.transform) return;
    captureMode = next;
    recordingError = null;
    commitError = null;
    saveAsError = null;
    lastSaveAsPath = null;
    if (next === "video") {
      modeAnnouncement = selection
        ? "Video. Press Enter or Record to start recording this area."
        : "Video. Drag to select the area to record.";
    } else {
      modeAnnouncement = selection
        ? "Screenshot. Press Enter or Done to copy this area."
        : "Screenshot. Drag to capture an area.";
    }
  }

  function isTextEntry(target: EventTarget | null): boolean {
    return (
      target instanceof HTMLTextAreaElement ||
      target instanceof HTMLInputElement ||
      (target instanceof HTMLElement && target.isContentEditable)
    );
  }

  function onWindowKeyDown(event: KeyboardEvent) {
    if (!capture) {
      if (event.key === "Escape") {
        event.preventDefault();
        void onCancel();
      }
      return;
    }
    if (event.ctrlKey || event.metaKey || event.altKey || event.repeat) return;
    if (isTextEntry(event.target)) return;
    const key = event.key.toLowerCase();
    const next: CaptureMode | null =
      key === "1"
        ? "image"
        : key === "2"
          ? "video"
          : key === "m"
            ? captureMode === "video"
              ? "image"
              : "video"
            : null;
    if (!next) return;
    event.preventDefault();
    setCaptureMode(next);
  }

  function onModeSwitchKeyDown(event: KeyboardEvent) {
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    if (event.key === "Enter") {
      if (!selection) return;
      event.preventDefault();
      event.stopPropagation();
      void onCommit("shelf");
      return;
    }
    if (!["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(event.key)) return;
    event.preventDefault();
    event.stopPropagation();
    const next = captureMode === "video" ? "image" : "video";
    setCaptureMode(next);
    const group = (event.currentTarget as HTMLElement).parentElement;
    group?.querySelector<HTMLButtonElement>(`[data-mode="${next}"]`)?.focus();
  }

  async function refreshMonitorLayout(captureId: string) {
    try {
      const layout = await getMonitorLayout();
      if (layout.status === "ok" && capture?.captureId === captureId) {
        monitorLayout = layout.data;
      }
    } catch {
      // The switch falls back to the centre of the overlay.
    }
  }

  function loadCapture(next: CaptureResolutionDto | null) {
    if (next?.captureId === capture?.captureId) return;
    capture = next;
    captureMode = next?.mode ?? "image";
    monitorLayout = null;
    modeAnnouncement = "";
    if (next) void refreshMonitorLayout(next.captureId);
    editBeforeSharing = false;
    recordingError = null;
    selection = null;
    commitError = null;
    saveAsError = null;
    lastSaveAsPath = null;
    annotationStore.reset();
  }

  onMount(() => {
    function syncViewport() {
      stageWidth = Math.max(1, window.innerWidth);
      stageHeight = Math.max(1, window.innerHeight);
    }
    syncViewport();
    window.addEventListener("resize", syncViewport);
    async function refreshCapture() {
      const response = await getSessionSnapshot();
      if (response.status !== "ok") return;
      if (!capture) loadCapture(response.data.lastCapture ?? null);
    }

    const unlistenCapture: Promise<UnlistenFn> = listen<CaptureResponse>(
      "pixelgrab://capture-ready",
      (event) => {
        loadCapture(event.payload.capture);
      },
    );
    void unlistenCapture.then(() => refreshCapture());
    return () => {
      unlistenCapture.then((fn) => fn());
      window.removeEventListener("resize", syncViewport);
    };
  });

  function onSelectionChange(next: PhysicalBounds | null) {
    selection = next;
    if (!next) {
      commitError = null;
    }
  }

  function onSelectionComplete(next: PhysicalBounds, editRequested: boolean) {
    selection = next;
    if (captureMode === "video") return;
    if (editRequested || editBeforeSharing) {
      editBeforeSharing = true;
    } else {
      void onCommit("shelf");
    }
  }

  async function onStartRecording(region: PhysicalBounds) {
    if (recording) return;
    recording = true;
    recordingError = null;
    try {
      const layout = await getMonitorLayout();
      if (layout.status !== "ok") {
        recordingError = "Could not read the display layout.";
        return;
      }
      const monitor = pickMonitorForRegion(layout.data, region);
      if (!monitor) {
        recordingError = "Select an area on one display to record it.";
        return;
      }
      const result = await startRegionRecording({ monitorId: monitor.id, region });
      if (result.status === "err") {
        recordingError = result.error.message;
        await emit("pixelgrab://commit-failed", { message: result.error.message });
        await showMainWindow();
      }
    } catch {
      recordingError = "Could not start the recording. Try again.";
    } finally {
      recording = false;
    }
  }

  async function onCommit(target: CommitTarget = "shelf") {
    if (captureMode === "video") {
      if (target === "shelf" && selection) void onStartRecording(selection);
      return;
    }
    if (!selection || committing || annotationStore.draft) return;
    committing = true;
    commitError = null;
    const annotations = annotationStore.annotations.map((a) => ({
      id: a.id,
      geometry: a.geometry,
      color: a.color,
      stroke: a.stroke,
      zOrder: a.zOrder,
      ...(a.number !== undefined ? { number: a.number } : {}),
    }));
    try {
      const result = await requestCommit({
        crop: selection,
        annotations,
        ...commitOptions(target),
        saveAs: false,
      });
      if (result.status === "err") {
        commitError = result.error.message;
        await emit("pixelgrab://commit-failed", { message: result.error.message });
        await showMainWindow();
        return;
      }
      selection = null;
      annotationStore.reset();
    } catch {
      commitError = "Could not finish the screenshot. Try again or press Esc to close.";
    } finally {
      committing = false;
    }
  }

  async function onCancel() {
    if (committing) return;
    const result = await requestCancel();
    if (result.status === "ok") {
      if (result.data.action === "selection_cleared") {
        selection = null;
      } else if (result.data.action === "session_cancelled") {
        selection = null;
        annotationStore.reset();
      }
    }
  }

  async function onSaveAs() {
    if (captureMode === "video") return;
    if (!selection || committing || annotationStore.draft) return;
    committing = true;
    saveAsError = null;
    const annotations = annotationStore.annotations.map((a) => ({
      id: a.id,
      geometry: a.geometry,
      color: a.color,
      stroke: a.stroke,
      zOrder: a.zOrder,
      ...(a.number !== undefined ? { number: a.number } : {}),
    }));
    const suggested = `pixelgrab-${capture?.captureId?.slice(0, 8) ?? "capture"}.png`;
    try {
      const result = await saveCaptureAs({
        crop: selection,
        annotations,
        suggestedFilename: suggested,
      });
      if (result.status === "err") {
        saveAsError = result.error.message;
        lastSaveAsPath = null;
        return;
      }
      if (result.data.path) {
        lastSaveAsPath = result.data.path;
        saveAsError = null;
      } else {
        lastSaveAsPath = null;
      }
    } catch {
      saveAsError = "Could not save the screenshot. Please try again.";
    } finally {
      committing = false;
    }
  }
</script>

<svelte:window onkeydown={onWindowKeyDown} />

<section
  class="overlay"
  data-testid="overlay"
  data-capture-id={capture?.captureId}
  data-capture-mode={captureMode}
>
  {#if capture || !selection}
    <header
      class="hint"
      class:video={captureMode === "video"}
      style:left={modeBarAnchor ? `${modeBarAnchor.left}px` : null}
      style:top={modeBarAnchor ? `calc(${modeBarAnchor.top}px + 0.75rem)` : null}
      data-testid="mode-bar"
    >
      {#if capture}
        <div class="mode-switch" role="radiogroup" aria-label="What to capture">
          {#each CAPTURE_MODES as mode (mode.id)}
            {@const checked = captureMode === mode.id}
            <button
              type="button"
              role="radio"
              class="mode mode-{mode.id}"
              aria-checked={checked}
              aria-label={mode.label}
              aria-keyshortcuts={mode.key}
              tabindex={checked ? 0 : -1}
              title="{mode.hint} ({mode.key})"
              data-mode={mode.id}
              data-testid="capture-mode-{mode.id}"
              disabled={recording || committing}
              onclick={() => setCaptureMode(mode.id)}
              onkeydown={onModeSwitchKeyDown}
            >
              {#if mode.id === "video"}
                <span class="rec-dot" aria-hidden="true"></span>
              {:else}
                <svg class="mode-icon" viewBox="0 0 16 16" aria-hidden="true">
                  <path
                    d="M2 5.5V3.5A1.5 1.5 0 0 1 3.5 2h2M10.5 2h2A1.5 1.5 0 0 1 14 3.5v2M14 10.5v2a1.5 1.5 0 0 1-1.5 1.5h-2M5.5 14h-2A1.5 1.5 0 0 1 2 12.5v-2"
                  />
                </svg>
              {/if}
              <kbd aria-hidden="true">{mode.key}</kbd>
            </button>
          {/each}
        </div>
      {/if}
      {#if !selection}
        <span class="bar-divider" aria-hidden="true"></span>
        <span
          class="hint-glyph"
          title={captureMode === "video" ? "Drag to record an area" : "Drag to capture an area"}
          data-testid="drag-hint"
        >
          <svg class="hint-icon" viewBox="0 0 18 18" aria-hidden="true">
            <path
              d="M12.75 8.25V4.75A1.5 1.5 0 0 0 11.25 3.25H3.75A1.5 1.5 0 0 0 2.25 4.75V10.25A1.5 1.5 0 0 0 3.75 11.75H7.25"
              stroke-dasharray="2.4 2.2"
            />
            <path d="M9.75 9.25V15.5L11.9 13.5L13.35 16.5L14.75 15.8L13.3 12.85L16 12.6Z" />
          </svg>
        </span>
        <span class="hint-key" title="Cancel (Esc)" data-testid="cancel-hint">
          <svg class="hint-icon" viewBox="0 0 18 18" aria-hidden="true">
            <path d="M5.5 5.5L12.5 12.5M12.5 5.5L5.5 12.5" />
          </svg>
          <kbd>Esc</kbd>
        </span>
        {#if captureMode !== "video"}
          <span class="bar-divider" aria-hidden="true"></span>
          <button
            type="button"
            class="toggle"
            aria-pressed={editBeforeSharing}
            aria-label="Edit before sharing"
            title="Edit before sharing, or hold Ctrl as you release"
            data-testid="edit-before-sharing"
            onclick={() => (editBeforeSharing = !editBeforeSharing)}
          >
            <svg class="hint-icon" viewBox="0 0 18 18" aria-hidden="true">
              <path d="M11.1 3.4L14.6 6.9L6.7 14.8H3.2V11.3L11.1 3.4Z" />
              <path d="M9.5 5L13 8.5" />
            </svg>
          </button>
          <span
            class="hint-key"
            title="Hold Ctrl as you release to edit before sharing"
            data-testid="ctrl-hint"
          >
            <kbd>Ctrl</kbd>
          </span>
        {/if}
        <span class="sr-only">
          {captureMode === "video" ? "Drag to record an area." : "Drag to capture an area."}
          Press Esc to cancel.
          {#if captureMode !== "video"}Hold Ctrl as you release to edit before sharing.{/if}
        </span>
      {/if}
    </header>
  {/if}
  <p class="sr-only" aria-live="polite" data-testid="mode-announcement">{modeAnnouncement}</p>
  {#if capture}
    <div class="stage-wrap">
      {#key capture.captureId}
        <KonvaStage
          assetUrl={capture.assetUrl}
          bounds={capture.bounds}
          {stageWidth}
          {stageHeight}
          {onSelectionChange}
          {onSelectionComplete}
          {onCommit}
          {onCancel}
          {onSaveAs}
          recordMode={captureMode === "video"}
        />
      {/key}
    </div>
  {:else}
    <div class="placeholder" role="status">Preparing screenshot… Press Esc to cancel.</div>
  {/if}
  {#if showEditBar && barPosition}
    <div
      class="edit-bar"
      data-testid="toolbar-slot"
      style:left="{barPosition.left}px"
      style:top="{barPosition.top}px"
      bind:clientWidth={barWidth}
      bind:clientHeight={barHeight}
    >
      <AnnotationToolbar visible embedded />
      <div class="bar-divider" aria-hidden="true"></div>
      <div class="commit-actions" role="group" aria-label="Capture actions">
        <button
          type="button"
          title="Save as a file (Ctrl+S)"
          onclick={onSaveAs}
          disabled={committing}
        >
          Save… <kbd>Ctrl+S</kbd>
        </button>
        <button
          type="button"
          class="primary"
          title="Copy to the clipboard and keep a draggable preview (Enter)"
          onclick={() => onCommit("shelf")}
          disabled={committing}
        >
          {committing ? "Finishing…" : "Done"} <kbd>Enter</kbd>
        </button>
      </div>
    </div>
  {/if}
  {#if showRecordBar && barPosition}
    <div
      class="edit-bar record-bar"
      data-testid="record-bar"
      style:left="{barPosition.left}px"
      style:top="{barPosition.top}px"
      bind:clientWidth={barWidth}
      bind:clientHeight={barHeight}
    >
      <span class="ready-label">
        <span class="rec-dot" aria-hidden="true"></span>
        Ready to record
        <span class="muted">· drag to adjust · <kbd>Esc</kbd> to reselect</span>
        {#if reselectNote}
          <span class="muted" data-testid="reselect-discards">{reselectNote}</span>
        {/if}
      </span>
      <div class="bar-divider" aria-hidden="true"></div>
      <div class="commit-actions" role="group" aria-label="Recording actions">
        <button
          type="button"
          class="record"
          title="Start recording this area (Enter)"
          data-testid="start-recording"
          onclick={() => selection && onStartRecording(selection)}
          disabled={recording}
        >
          <span class="rec-dot" aria-hidden="true"></span>
          {recording ? "Starting…" : "Record"} <kbd>Enter</kbd>
        </button>
      </div>
    </div>
  {/if}
  {#if selection}
    <p class="sr-only" data-testid="selection" aria-live="polite">
      Selection: {selection.size.width} x {selection.size.height}
      {#if annotationCount > 0 && captureMode !== "video"}
        · {annotationCount} annotation{annotationCount === 1 ? "" : "s"}
      {/if}
      {#if captureMode === "video"}
        · {recording ? "Starting recording…" : "Ready to record. Press Enter to start."}
      {/if}
    </p>
  {/if}
  {#if recordingError}
    <footer class="error" role="alert" data-testid="recording-error">{recordingError}</footer>
  {/if}
  {#if commitError}
    <footer class="error" role="alert" data-testid="commit-error">{commitError}</footer>
  {/if}
  {#if saveAsError}
    <footer class="error" role="alert" data-testid="save-as-error">{saveAsError}</footer>
  {/if}
  {#if lastSaveAsPath}
    <footer class="success" data-testid="save-as-success" aria-live="polite">
      Saved. Press Enter to finish or keep editing.
    </footer>
  {/if}
</section>

<style>
  .overlay {
    position: fixed;
    inset: 0;
    height: 100vh;
    width: 100vw;
    overflow: hidden;
    background: #11131a;
    color: white;
    font-family: "Segoe UI", system-ui, sans-serif;
  }
  .hint,
  .edit-bar {
    position: absolute;
    z-index: 20;
    display: flex;
    align-items: center;
    background: rgba(24, 26, 33, 0.9);
    backdrop-filter: blur(16px);
    -webkit-backdrop-filter: blur(16px);
    border: 1px solid rgba(255, 255, 255, 0.11);
    box-shadow:
      0 10px 30px rgba(0, 0, 0, 0.45),
      inset 0 1px 0 rgba(255, 255, 255, 0.08);
    pointer-events: auto;
  }
  .hint {
    top: 0.75rem;
    left: 50%;
    transform: translateX(-50%);
    width: max-content;
    max-width: calc(100vw - 1.5rem);
    box-sizing: border-box;
    flex-wrap: wrap;
    justify-content: center;
    gap: 6px;
    padding: 4px 6px;
    border-radius: 999px;
    transition: border-color 140ms ease;
  }
  .hint.video {
    border-color: rgba(255, 77, 94, 0.55);
  }
  .mode-switch {
    display: flex;
    gap: 2px;
    padding: 2px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.1);
  }
  .mode {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 4px 8px;
    border: 1px solid transparent;
    border-radius: 999px;
    background: transparent;
    color: rgba(236, 239, 247, 0.78);
    cursor: pointer;
    transition:
      background-color 110ms ease,
      color 110ms ease;
  }
  .mode:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.1);
    color: #ffffff;
  }
  .mode:disabled {
    cursor: wait;
    opacity: 0.6;
  }
  .mode[aria-checked="true"] {
    color: #ffffff;
    background: #5b5ef6;
    border-color: rgba(164, 168, 255, 0.6);
    box-shadow: 0 2px 8px rgba(0, 0, 0, 0.35);
  }
  .mode[aria-checked="true"] .mode-icon {
    stroke-width: 2.3;
  }
  .mode-video[aria-checked="true"] {
    background: #d92f45;
    border-color: rgba(255, 150, 160, 0.6);
  }
  .mode kbd {
    font-size: 0.62rem;
    opacity: 0.8;
  }
  .mode-icon {
    width: 16px;
    height: 16px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.6;
    stroke-linecap: round;
  }
  .rec-dot {
    display: inline-block;
    flex-shrink: 0;
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: #ff4d5e;
    box-shadow: 0 0 0 2px rgba(255, 77, 94, 0.25);
  }
  .mode-video[aria-checked="true"] .rec-dot,
  .commit-actions button.record .rec-dot {
    background: #ffffff;
    box-shadow: none;
  }
  .hint-glyph,
  .hint-key {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: rgba(236, 239, 247, 0.82);
  }
  .hint-glyph {
    margin-right: 4px;
  }
  .hint-key kbd {
    opacity: 0.8;
  }
  .hint-icon {
    width: 16px;
    height: 16px;
    flex-shrink: 0;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.65;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  kbd {
    font: inherit;
    font-size: 0.68rem;
    padding: 1px 5px;
    border-radius: 4px;
    background: rgba(255, 255, 255, 0.1);
    border: 1px solid rgba(255, 255, 255, 0.16);
  }
  .hint .toggle {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 4px 7px;
    color: #eceff7;
    background: rgba(255, 255, 255, 0.08);
    border: 1px solid rgba(255, 255, 255, 0.16);
    border-radius: 999px;
    cursor: pointer;
    transition:
      background-color 110ms ease,
      border-color 110ms ease;
  }
  .hint .toggle:hover {
    background: rgba(255, 255, 255, 0.14);
  }
  .hint .toggle[aria-pressed="true"] {
    background: #5b5ef6;
    border-color: rgba(164, 168, 255, 0.55);
    box-shadow: inset 0 0 0 1.5px rgba(255, 255, 255, 0.85);
    color: #ffffff;
  }
  .hint button:focus-visible,
  .commit-actions button:focus-visible {
    outline: 2px solid #7fb3ff;
    outline-offset: 2px;
  }
  .stage-wrap {
    position: absolute;
    inset: 0;
    overflow: hidden;
  }
  .edit-bar {
    flex-wrap: wrap;
    justify-content: center;
    gap: 6px;
    padding: 5px 6px 5px 8px;
    max-width: calc(100vw - 16px);
    width: max-content;
    box-sizing: border-box;
    border-radius: 11px;
  }
  .bar-divider {
    width: 1px;
    height: 20px;
    background: rgba(255, 255, 255, 0.14);
    flex-shrink: 0;
  }
  .placeholder {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    opacity: 0.6;
  }
  .commit-actions {
    display: flex;
    gap: 5px;
  }
  .commit-actions button {
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 7px;
    padding: 5px 10px;
    background: rgba(255, 255, 255, 0.08);
    color: #f3f5fb;
    font-size: 0.78rem;
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color 110ms ease,
      border-color 110ms ease;
  }
  .commit-actions button:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.15);
  }
  .commit-actions button.primary {
    background: #5b5ef6;
    border-color: rgba(164, 168, 255, 0.45);
    color: #ffffff;
    font-weight: 600;
  }
  .commit-actions button.primary:hover:not(:disabled) {
    background: #6a6df8;
  }
  .commit-actions button.record {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    background: #d92f45;
    border-color: rgba(255, 150, 160, 0.55);
    color: #ffffff;
    font-weight: 600;
  }
  .commit-actions button.record:hover:not(:disabled) {
    background: #e5414f;
  }
  .record-bar {
    border-color: rgba(255, 77, 94, 0.45);
  }
  .ready-label {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    padding: 0 4px;
    font-size: 0.8rem;
    font-weight: 600;
  }
  .ready-label .muted {
    font-weight: 400;
    opacity: 0.7;
  }
  .commit-actions button:disabled {
    opacity: 0.45;
    cursor: wait;
  }
  .commit-actions kbd {
    margin-left: 4px;
    opacity: 0.8;
  }
  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip: rect(0, 0, 0, 0);
    white-space: nowrap;
    border: 0;
  }
  .error,
  .success {
    position: absolute;
    z-index: 21;
    left: 50%;
    bottom: 1rem;
    transform: translateX(-50%);
    max-width: calc(100vw - 2rem);
    margin: 0;
    padding: 0.5rem 1rem;
    border-radius: 8px;
    font-size: 0.85rem;
    box-shadow: 0 10px 30px rgba(0, 0, 0, 0.45);
  }
  .error {
    background: rgba(80, 20, 20, 0.95);
    border: 1px solid rgba(255, 80, 80, 0.4);
    color: #ffb3b3;
  }
  .success {
    background: rgba(20, 70, 35, 0.95);
    border: 1px solid rgba(80, 200, 120, 0.4);
    color: #b6f0c8;
  }
</style>
