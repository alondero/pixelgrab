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
    <header class="header">
      <span class="muted">
        {captureMode === "video"
          ? "Drag to record · Esc to cancel"
          : "Drag to capture · Esc to cancel"}
      </span>
      {#if captureMode !== "video"}
        <button
          type="button"
          aria-pressed={editBeforeSharing}
          onclick={() => (editBeforeSharing = !editBeforeSharing)}
        >
          {editBeforeSharing ? "Edit before sharing: on" : "Edit before sharing"}
        </button>
        <span class="muted">or hold Ctrl as you release</span>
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
      <div class="toolbar-slot" data-testid="toolbar-slot">
        <AnnotationToolbar visible={selection !== null && captureMode !== "video"} />
      </div>
    </div>
  {:else}
    <div class="placeholder" role="status">Preparing screenshot… Press Esc to cancel.</div>
  {/if}
  {#if selection}
    <footer class="footer" data-testid="selection">
      Selection: {selection.size.width} x {selection.size.height}
      {#if annotationStore.annotations.length > 0}
        · {annotationStore.annotations.length} annotation{annotationStore.annotations.length === 1
          ? ""
          : "s"}
      {/if}
      {#if captureMode === "video"}
        <div class="commit-actions" aria-label="Recording actions">
          <span class="muted">
            {recording ? "Starting recording…" : "Release to start recording"}
          </span>
        </div>
      {:else}
        <div class="commit-actions" aria-label="Capture actions">
          <button type="button" onclick={() => onCommit("clipboard")} disabled={committing}>
            Copy <kbd>Ctrl+C</kbd>
          </button>
          <button type="button" onclick={onSaveAs} disabled={committing}>
            Save <kbd>Ctrl+S</kbd>
          </button>
          <button
            type="button"
            class="primary"
            onclick={() => onCommit("shelf")}
            disabled={committing}
          >
            {committing ? "Finishing..." : "Done"} <kbd>Enter</kbd>
          </button>
        </div>
      {/if}
    </footer>
  {/if}
  {#if recordingError}
    <footer class="error" data-testid="recording-error">{recordingError}</footer>
  {/if}
  {#if commitError}
    <footer class="error" data-testid="commit-error">{commitError}</footer>
  {/if}
  {#if saveAsError}
    <footer class="error" data-testid="save-as-error">{saveAsError}</footer>
  {/if}
  {#if lastSaveAsPath}
    <footer class="success" data-testid="save-as-success" aria-live="polite">Saved.</footer>
  {/if}
</section>

<style>
  .overlay {
    position: fixed;
    inset: 0;
    display: flex;
    flex-direction: column;
    height: 100vh;
    width: 100vw;
    overflow: hidden;
    background: #11131a;
    color: white;
    font-family: system-ui, sans-serif;
  }
  .header {
    position: absolute;
    z-index: 20;
    top: 0.75rem;
    left: 0.75rem;
    padding: 5px 10px;
    display: flex;
    gap: 10px;
    align-items: center;
    border-radius: 999px;
    background: rgba(24, 26, 33, 0.88);
    backdrop-filter: blur(14px);
    -webkit-backdrop-filter: blur(14px);
    border: 1px solid rgba(255, 255, 255, 0.11);
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.4);
    pointer-events: auto;
  }
  .header button {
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
  .header button:hover {
    background: rgba(255, 255, 255, 0.14);
  }
  .header button[aria-pressed="true"] {
    background: #5b5ef6;
    border-color: rgba(164, 168, 255, 0.55);
    color: #ffffff;
  }
  .header button:focus-visible {
    outline: 2px solid #7fb3ff;
    outline-offset: 2px;
  }
  .muted {
    opacity: 0.75;
    font-size: 0.78rem;
  }
  .stage-wrap {
    position: absolute;
    inset: 0;
    overflow: hidden;
  }
  .toolbar-slot {
    position: absolute;
    bottom: 1rem;
    max-width: calc(100vw - 2rem);
    width: max-content;
    left: 50%;
    transform: translateX(-50%);
    pointer-events: auto;
  }
  .placeholder {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    opacity: 0.6;
  }
  .footer {
    position: absolute;
    z-index: 20;
    right: 0.75rem;
    top: 0.75rem;
    max-width: calc(100vw - 1.5rem);
    flex-wrap: wrap;
    padding: 6px 10px 6px 12px;
    border-radius: 11px;
    background: rgba(24, 26, 33, 0.9);
    backdrop-filter: blur(16px);
    -webkit-backdrop-filter: blur(16px);
    border: 1px solid rgba(255, 255, 255, 0.11);
    box-shadow:
      0 10px 30px rgba(0, 0, 0, 0.45),
      inset 0 1px 0 rgba(255, 255, 255, 0.08);
    font-size: 0.8rem;
    font-variant-numeric: tabular-nums;
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .commit-actions {
    display: flex;
    gap: 5px;
    margin-left: 4px;
  }
  .commit-actions button {
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 7px;
    padding: 5px 10px;
    background: rgba(255, 255, 255, 0.08);
    color: #f3f5fb;
    font-size: 0.78rem;
    font-weight: 500;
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
  .commit-actions button:focus-visible {
    outline: 2px solid #7fb3ff;
    outline-offset: 2px;
  }
  .commit-actions button:disabled {
    opacity: 0.45;
    cursor: wait;
  }
  .commit-actions kbd {
    margin-left: 4px;
    font-size: 0.66rem;
    opacity: 0.72;
  }
  .error {
    position: absolute;
    z-index: 21;
    left: 0.75rem;
    right: 0.75rem;
    bottom: 0.75rem;
    background: rgba(80, 20, 20, 0.92);
    border-radius: 6px;
    color: #ffb3b3;
    padding: 0.5rem 1rem;
    border-top: 1px solid rgba(255, 80, 80, 0.4);
    font-size: 0.85rem;
  }
  .success {
    position: absolute;
    z-index: 21;
    left: 0.75rem;
    bottom: 0.75rem;
    background: rgba(20, 70, 35, 0.92);
    border-radius: 6px;
    color: #b6f0c8;
    padding: 0.5rem 1rem;
    border-top: 1px solid rgba(80, 200, 120, 0.4);
    font-size: 0.85rem;
  }
</style>
