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
    PhysicalBounds,
  } from "$lib/ipc/types";

  let capture = $state<CaptureResolutionDto | null>(null);
  // Whether this capture produces a still image or a video recording.
  // The backend stamps the mode onto the capture so the overlay knows
  // what releasing a selection means.
  let captureMode = $state<CaptureMode>("image");
  let selection = $state<PhysicalBounds | null>(null);
  let recording = $state(false);
  let recordingError = $state<string | null>(null);
  let editBeforeSharing = $state(false);
  let commitError = $state<string | null>(null);
  let saveAsError = $state<string | null>(null);
  let lastSaveAsPath = $state<string | null>(null);
  let committing = $state(false);
  // Konva uses CSS-pixel stage dimensions. The native overlay window is
  // sized in physical pixels, so using a fixed 1920×1080 stage silently
  // breaks mixed-DPI and non-1080p desktops. Track the actual webview
  // viewport and let Konva's layer transform map it to physical capture
  // pixels.
  let stageWidth = $state(1920);
  let stageHeight = $state(1080);
  // Measured size of the floating edit bar, so it can be kept on screen.
  let barWidth = $state(0);
  let barHeight = $state(0);

  /// The selection in WebView (CSS) pixels.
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

  // The tools belong next to the area being edited, not at the far edge
  // of a multi-monitor desktop. Prefer below the selection, then above
  // it, then inside its bottom edge; always stay on screen.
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

  // A quick capture commits the moment the mouse is released; flashing
  // the editing tools for that instant would only be noise.
  const showEditBar = $derived(
    selection !== null && captureMode !== "video" && (editBeforeSharing || !committing),
  );
  const annotationCount = $derived(annotationStore.annotations.length);

  function loadCapture(next: CaptureResolutionDto | null) {
    if (next?.captureId === capture?.captureId) return;
    capture = next;
    captureMode = next?.mode ?? "image";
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
    // Issue #60: the overlay reveal contract is collapsed into one
    // backend seam (`show_over_virtual_desktop` → `overlay_mounted`),
    // so the frontend never has to drive the `Ready -> Selecting`
    // transition. We just read the snapshot the orchestrator already
    // stamped.
    async function refreshCapture() {
      const response = await getSessionSnapshot();
      if (response.status !== "ok") return;
      // The event is authoritative once one has arrived. An initial snapshot
      // request can resolve after `capture-ready`; it must not overwrite that
      // newer capture with the pre-capture snapshot it observed.
      if (!capture) loadCapture(response.data.lastCapture ?? null);
    }

    // The overlay is pre-allocated while the app is idle. Its Svelte tree
    // therefore mounts before a capture exists; subscribe to the native
    // capture-ready event so tray/global-shortcut captures hydrate the
    // already-mounted overlay without a permanent polling loop.
    const unlistenCapture: Promise<UnlistenFn> = listen<CaptureResponse>(
      "pixelgrab://capture-ready",
      (event) => {
        loadCapture(event.payload.capture);
      },
    );
    // Install the listener before reading the initial snapshot. Otherwise a
    // capture can land between the read and listener registration, leaving
    // the pre-warmed overlay permanently empty.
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
    if (captureMode === "video") {
      void onStartRecording(next);
      return;
    }
    if (editRequested || editBeforeSharing) {
      editBeforeSharing = true;
    } else {
      void onCommit("shelf");
    }
  }

  /// Start a recording of the selected region. The backend owns the
  /// region normalization; the overlay only names the monitor the
  /// selection belongs to.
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
    if (!selection || committing || annotationStore.draft) return;
    committing = true;
    commitError = null;
    // Tracer 04: ship the editor's annotations alongside the crop so
    // the Rust commit pipeline can flatten them onto the frozen
    // framebuffer before publishing to the clipboard or the cache.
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
        // The backend has already returned the session to Idle and hidden
        // the overlay on a terminal commit failure. Surface the error in the
        // companion window so it cannot disappear with the overlay.
        await emit("pixelgrab://commit-failed", { message: result.error.message });
        await showMainWindow();
        return;
      }
      // Successful commit cleans up the session so a fresh capture
      // starts with no annotations, no badge counter, and no history.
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
        // Staged escape: selection cleared, annotations retained.
        selection = null;
      } else if (result.data.action === "session_cancelled") {
        // Full cancel: drop the in-flight annotations + draft too.
        selection = null;
        annotationStore.reset();
      }
    }
  }

  /// Tracer-05: native Save As (Ctrl+S). Opens the platform's save
  /// dialog, flattens the active crop + annotations, and writes a
  /// PNG. Cancel returns Ok(None); a write failure is surfaced as a
  /// categorical kind string.
  async function onSaveAs() {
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
        // User cancelled — session is unchanged.
        lastSaveAsPath = null;
      }
    } catch {
      saveAsError = "Could not save the screenshot. Please try again.";
    } finally {
      committing = false;
    }
  }
</script>

<svelte:window
  onkeydown={(event) => {
    if (!capture && event.key === "Escape") {
      event.preventDefault();
      void onCancel();
    }
  }}
/>

<section class="overlay" data-testid="overlay" data-capture-id={capture?.captureId}>
  {#if !selection}
    <header class="hint">
      <span class="hint-text">
        {captureMode === "video" ? "Drag to record" : "Drag to capture"}
        <span class="sep" aria-hidden="true">·</span>
        <kbd>Esc</kbd> to cancel
      </span>
      {#if captureMode !== "video"}
        <button
          type="button"
          aria-pressed={editBeforeSharing}
          title="Keep the capture open to annotate it. You can also hold Ctrl as you release."
          onclick={() => (editBeforeSharing = !editBeforeSharing)}
        >
          {editBeforeSharing ? "Edit before sharing: on" : "Edit before sharing"}
        </button>
        <span class="hint-text muted">or hold <kbd>Ctrl</kbd> as you release</span>
      {/if}
    </header>
  {/if}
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
  {#if selection}
    <p class="sr-only" data-testid="selection" aria-live="polite">
      Selection: {selection.size.width} x {selection.size.height}
      {#if annotationCount > 0}
        · {annotationCount} annotation{annotationCount === 1 ? "" : "s"}
      {/if}
      {#if captureMode === "video"}
        · {recording ? "Starting recording…" : "Release to start recording"}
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
    left: 0.75rem;
    gap: 10px;
    padding: 5px 10px;
    border-radius: 999px;
  }
  .hint-text {
    font-size: 0.78rem;
    opacity: 0.9;
  }
  .hint-text.muted {
    opacity: 0.7;
  }
  .sep {
    margin: 0 2px;
    opacity: 0.6;
  }
  kbd {
    font: inherit;
    font-size: 0.68rem;
    padding: 1px 5px;
    border-radius: 4px;
    background: rgba(255, 255, 255, 0.1);
    border: 1px solid rgba(255, 255, 255, 0.16);
  }
  .hint button {
    color: #eceff7;
    background: rgba(255, 255, 255, 0.08);
    border: 1px solid rgba(255, 255, 255, 0.16);
    border-radius: 999px;
    padding: 4px 10px;
    font-size: 0.78rem;
    font-weight: 500;
    cursor: pointer;
    transition:
      background-color 110ms ease,
      border-color 110ms ease;
  }
  .hint button:hover {
    background: rgba(255, 255, 255, 0.14);
  }
  .hint button[aria-pressed="true"] {
    background: #5b5ef6;
    border-color: rgba(164, 168, 255, 0.55);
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
