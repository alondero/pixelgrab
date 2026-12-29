<script lang="ts">
  import { onMount } from "svelte";
  import { convertFileSrc } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import type {
    Annotation,
    CacheEntryMetadata,
    RevisionContext,
    RevisionMetadata,
    VideoExportDestination,
    VideoExportProgress,
  } from "$lib/ipc/types";
  import {
    cancelRevision,
    cancelVideoExport,
    commitRevision,
    exportVideoRevision,
    saveCaptureAs,
    updateRevision,
  } from "$lib/ipc/commands";
  import KonvaStage from "$lib/overlay/KonvaStage.svelte";
  import AnnotationToolbar from "$lib/annotation/AnnotationToolbar.svelte";
  import { annotationStore } from "$lib/annotation/store.svelte";
  import VideoTimeline from "$lib/video/VideoTimeline.svelte";
  import { createPlayback } from "$lib/video/playback.svelte";
  import { clipIndexAt, isVisibleAt, startSpanAt } from "$lib/video/timeline";

  let {
    scene,
    onCommitted = () => {},
    onClosed = () => {},
    closeRequest = 0,
  }: {
    scene: RevisionContext;
    onCommitted?: (newShelfId: string) => void;
    onClosed?: () => void;
    closeRequest?: number;
  } = $props();

  // svelte-ignore state_referenced_locally
  let title = $state(scene.revision.metadata.title ?? "");
  // svelte-ignore state_referenced_locally
  let note = $state(scene.revision.metadata.note ?? "");
  // svelte-ignore state_referenced_locally
  let tagsText = $state((scene.revision.metadata.tags ?? []).join(", "));
  let detailsOpen = $state(false);
  let busy = $state(false);
  let lastError = $state<string | null>(null);
  let saved = $state(false);
  let savedTimer: ReturnType<typeof setTimeout> | null = null;
  let zoom = $state<number | null>(null);
  let viewport: HTMLDivElement;
  let detailsAnchor: HTMLDivElement;
  let workspaceWidth = $state(800);
  let workspaceHeight = $state(600);
  let autosaveTimer: ReturnType<typeof setTimeout> | null = null;
  let persistTail: Promise<void> = Promise.resolve();
  let closeWhenIdle = $state(false);
  // svelte-ignore state_referenced_locally
  let handledCloseRequest = closeRequest;
  // svelte-ignore state_referenced_locally
  const playback = scene.video
    ? createPlayback({
        src: convertFileSrc(scene.video.mediaPath),
        durationMs: scene.video.durationMs,
        clips: () => annotationStore.clips,
      })
    : null;
  const medium = playback ? "recording" : "screenshot";
  let exportPercent = $state<number | null>(null);
  const exporting = $derived(exportPercent !== null);
  const isShown = (annotation: Annotation) =>
    !playback || isVisibleAt(annotation, playback.timeMs, playback.durationMs);
  const atCutSection = $derived(
    playback !== null &&
      !playback.playing &&
      annotationStore.clips[clipIndexAt(annotationStore.clips, playback.timeMs)]?.removed === true,
  );

  function metadataSnapshot(source: CacheEntryMetadata): CacheEntryMetadata {
    return {
      title: source.title ?? "",
      note: source.note ?? "",
      tags: [...(source.tags ?? [])],
    };
  }

  function revisionFingerprint(
    revision: Pick<
      RevisionMetadata,
      | "annotations"
      | "badgeCounter"
      | "activeTool"
      | "activeColor"
      | "activeStroke"
      | "metadata"
      | "video"
    >,
  ): string {
    return JSON.stringify({
      annotations: revision.annotations,
      badgeCounter: revision.badgeCounter,
      activeTool: revision.activeTool,
      activeColor: revision.activeColor,
      activeStroke: revision.activeStroke,
      metadata: metadataSnapshot(revision.metadata),
      video: revision.video,
    });
  }

  // svelte-ignore state_referenced_locally
  let persistedFingerprint = revisionFingerprint(scene.revision);

  const bounds = $derived({ origin: { x: 0, y: 0 }, size: scene.revision.size });
  const padX = $derived(workspaceWidth < 480 ? 24 : 56);
  const padY = $derived(workspaceHeight < 340 ? 24 : 64);
  const availableWidth = $derived(Math.max(120, workspaceWidth - padX));
  const availableHeight = $derived(Math.max(120, workspaceHeight - padY));
  const fitScale = $derived(
    Math.min(1, availableWidth / bounds.size.width, availableHeight / bounds.size.height),
  );
  const scale = $derived(zoom ?? fitScale);
  const stageWidth = $derived(Math.max(1, Math.floor(bounds.size.width * scale + 1e-9)));
  const stageHeight = $derived(Math.max(1, Math.floor(bounds.size.height * scale + 1e-9)));
  const hasMetadata = $derived(
    title.trim().length > 0 || note.trim().length > 0 || tagsText.trim().length > 0,
  );
  const actionsDisabled = $derived(busy || annotationStore.draft !== null);

  function clampZoom(value: number): number {
    return Math.min(4, Math.max(0.125, value));
  }

  function zoomBy(factor: number): void {
    zoom = clampZoom(scale * factor);
  }

  function onWorkspaceWheel(event: WheelEvent): void {
    if (!event.ctrlKey && !event.metaKey) return;
    event.preventDefault();
    const factor = event.deltaY < 0 ? 1.15 : 1 / 1.15;
    zoomBy(factor);
  }

  function onWindowKeyDownCapture(event: KeyboardEvent): void {
    if (exporting) {
      event.stopPropagation();
      if (event.key === "Escape") void cancelVideoExport();
      return;
    }
    if (detailsOpen && event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      detailsOpen = false;
      return;
    }
    if (
      event.target instanceof HTMLTextAreaElement ||
      event.target instanceof HTMLInputElement ||
      (event.target instanceof HTMLElement && event.target.isContentEditable)
    ) {
      return;
    }
    if (event.ctrlKey || event.metaKey) {
      if (event.key === "=" || event.key === "+") {
        event.preventDefault();
        zoomBy(1.25);
      } else if (event.key === "-") {
        event.preventDefault();
        zoomBy(1 / 1.25);
      } else if (event.key === "0") {
        event.preventDefault();
        zoom = null;
      } else if (event.key === "1") {
        event.preventDefault();
        zoom = 1;
      }
    }
  }

  function onWindowPointerDown(event: PointerEvent): void {
    if (!detailsOpen) return;
    if (detailsAnchor && event.target instanceof Node && !detailsAnchor.contains(event.target)) {
      detailsOpen = false;
    }
  }

  onMount(() => {
    annotationStore.loadScene(scene.revision);
    if (playback) {
      const { durationMs } = playback;
      annotationStore.timeNewAnnotations(() =>
        startSpanAt({ startMs: 0, endMs: durationMs }, playback.timeMs, durationMs),
      );
    }
    const progress = playback
      ? listen<VideoExportProgress>("pixelgrab://video-export-progress", (event) => {
          if (busy && event.payload.shelfId === scene.shelfId) {
            exportPercent = event.payload.percent;
          }
        })
      : null;
    const syncSize = () => {
      if (!viewport) return;
      const w = viewport.clientWidth || window.innerWidth;
      const h = viewport.clientHeight || Math.max(160, window.innerHeight - 52);
      workspaceWidth = w;
      workspaceHeight = h;
    };
    const observer = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect;
      if (rect && rect.width > 0 && rect.height > 0) {
        workspaceWidth = rect.width;
        workspaceHeight = rect.height;
      } else {
        syncSize();
      }
    });
    observer.observe(viewport);
    syncSize();
    window.addEventListener("resize", syncSize);
    window.addEventListener("keydown", onWindowKeyDownCapture, true);
    window.addEventListener("pointerdown", onWindowPointerDown);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", syncSize);
      window.removeEventListener("keydown", onWindowKeyDownCapture, true);
      window.removeEventListener("pointerdown", onWindowPointerDown);
      if (savedTimer) clearTimeout(savedTimer);
      if (autosaveTimer) clearTimeout(autosaveTimer);
      annotationStore.reset();
      playback?.dispose();
      void progress?.then((unlisten) => unlisten());
    };
  });

  function metadata(): CacheEntryMetadata {
    return {
      title,
      note,
      tags: tagsText
        .split(",")
        .map((tag) => tag.trim())
        .filter(Boolean),
    };
  }

  function currentRevision(): RevisionMetadata {
    return {
      schemaVersion: scene.revision.schemaVersion,
      sourceShelfId: scene.revision.sourceShelfId,
      sourceCaptureId: scene.revision.sourceCaptureId,
      crop: scene.revision.crop,
      size: scene.revision.size,
      annotations: $state.snapshot(annotationStore.annotations),
      badgeCounter: annotationStore.badgeCounter,
      activeTool: annotationStore.tool,
      activeColor: annotationStore.color,
      activeStroke: annotationStore.stroke,
      metadata: metadata(),
      ...(playback
        ? {
            video: {
              durationMs: playback.durationMs,
              clips: $state.snapshot(annotationStore.clips),
            },
          }
        : {}),
    };
  }

  const currentFingerprint = $derived(revisionFingerprint(currentRevision()));

  async function persistRevisionNow(): Promise<boolean> {
    const fingerprint = currentFingerprint;
    if (fingerprint === persistedFingerprint) return true;
    try {
      const result = await updateRevision({
        shelfId: scene.shelfId,
        revision: currentRevision(),
      });
      if (result.status === "err") {
        lastError = "Could not save your edit. Keep the editor open and try again.";
        return false;
      }
      persistedFingerprint = fingerprint;
      return true;
    } catch {
      lastError = "Could not save your edit. Keep the editor open and try again.";
      return false;
    }
  }

  function persistRevision(): Promise<boolean> {
    const run = persistTail.then(() => persistRevisionNow());
    persistTail = run.then(
      () => undefined,
      () => undefined,
    );
    return run;
  }

  $effect(() => {
    if (currentFingerprint === persistedFingerprint) return;
    const timer = setTimeout(() => {
      if (autosaveTimer === timer) autosaveTimer = null;
      void persistRevision();
    }, 600);
    autosaveTimer = timer;
    return () => {
      clearTimeout(timer);
      if (autosaveTimer === timer) autosaveTimer = null;
    };
  });

  function showSaved(): void {
    saved = true;
    savedTimer = setTimeout(() => {
      saved = false;
    }, 2800);
  }

  async function exportVideo(destination: VideoExportDestination): Promise<void> {
    if (busy || annotationStore.draft) return;
    playback?.pause();
    busy = true;
    saved = false;
    if (savedTimer) clearTimeout(savedTimer);
    lastError = null;
    try {
      const result = await exportVideoRevision({
        shelfId: scene.shelfId,
        revision: currentRevision(),
        destination,
      });
      if (result.status === "err") {
        lastError = "Could not export the video. Your edit is still here, so you can try again.";
      } else if (result.data.status === "saved") {
        showSaved();
      } else if (result.data.status === "committed") {
        if (result.data.outcome.shelfId) onCommitted(result.data.outcome.shelfId);
        onClosed();
      }
    } catch {
      lastError = "Could not export the video. Your edit is still here, so you can try again.";
    } finally {
      busy = false;
      exportPercent = null;
    }
  }

  function focusOnMount(node: HTMLElement) {
    node.focus();
  }

  async function onCommit(toClipboard = false): Promise<void> {
    if (playback) return exportVideo(toClipboard ? "clipboard" : "shelf");
    if (busy || annotationStore.draft) return;
    busy = true;
    lastError = null;
    try {
      const result = await commitRevision({
        shelfId: scene.shelfId,
        annotations: $state.snapshot(annotationStore.annotations),
        badgeCounter: annotationStore.badgeCounter,
        activeTool: annotationStore.tool,
        activeColor: annotationStore.color,
        activeStroke: annotationStore.stroke,
        metadata: metadata(),
        toClipboard,
      });
      if (result.status === "ok") {
        if (result.data.outcome.shelfId) onCommitted(result.data.outcome.shelfId);
        onClosed();
      } else lastError = result.error.message;
    } catch {
      lastError = "Could not save your edit. Please try again.";
    } finally {
      busy = false;
    }
  }

  async function onCancel(): Promise<void> {
    if (busy) return;
    busy = true;
    if (autosaveTimer) {
      clearTimeout(autosaveTimer);
      autosaveTimer = null;
    }
    try {
      if (!(await persistRevision())) return;
      const result = await cancelRevision({ shelfId: scene.shelfId });
      if (result.status === "err") {
        lastError = result.error.message;
        return;
      }
      onClosed();
    } catch {
      lastError = "Could not close the editor. Please try again.";
    } finally {
      busy = false;
    }
  }

  function requestClose(): void {
    if (busy) {
      closeWhenIdle = true;
      return;
    }
    void onCancel();
  }

  $effect(() => {
    if (closeRequest === handledCloseRequest) return;
    handledCloseRequest = closeRequest;
    requestClose();
  });

  $effect(() => {
    if (!closeWhenIdle || busy) return;
    closeWhenIdle = false;
    void onCancel();
  });

  async function onSaveAs(): Promise<void> {
    if (playback) return exportVideo("file");
    if (busy || annotationStore.draft) return;
    busy = true;
    saved = false;
    if (savedTimer) clearTimeout(savedTimer);
    lastError = null;
    try {
      const result = await saveCaptureAs({
        sourceShelfId: scene.shelfId,
        annotations: $state.snapshot(annotationStore.annotations),
        suggestedFilename: `pixelgrab-${scene.captureId.slice(0, 8)}.png`,
      });
      if (result.status === "err") lastError = result.error.message;
      else if (result.data.path) showSaved();
    } catch {
      lastError = "Could not save the screenshot. Please try again.";
    } finally {
      busy = false;
    }
  }
</script>

<section
  class="editor"
  data-testid="revision-editor"
  aria-label={playback ? "Video editor" : "Screenshot editor"}
>
  <header class="editor-bar" inert={exporting}>
    <div class="bar-left" bind:this={detailsAnchor}>
      <button
        type="button"
        class="chrome-btn icon-only"
        data-testid="revision-cancel"
        aria-label="Close editor (Esc)"
        title="Close (Esc)"
        disabled={busy}
        onclick={onCancel}
      >
        <svg
          class="icon"
          viewBox="0 0 16 16"
          fill="none"
          stroke="currentColor"
          stroke-width="1.65"
          stroke-linecap="round"
          aria-hidden="true"
        >
          <path d="M4 4L12 12M12 4L4 12" />
        </svg>
      </button>

      <button
        type="button"
        class="chrome-btn icon-only details-btn"
        class:active={detailsOpen}
        data-testid="revision-details-toggle"
        aria-label="Title and notes"
        aria-expanded={detailsOpen}
        aria-controls="revision-details-popover"
        title={title.trim() ? `Details: ${title.trim()}` : "Title and notes"}
        onclick={() => (detailsOpen = !detailsOpen)}
      >
        <svg
          class="icon"
          viewBox="0 0 16 16"
          fill="none"
          stroke="currentColor"
          stroke-width="1.5"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d="M2.5 4.25H13.5M2.5 8H10.5M2.5 11.75H8" />
        </svg>
        {#if hasMetadata}
          <span class="meta-dot" aria-hidden="true"></span>
        {/if}
      </button>

      {#if detailsOpen}
        <div
          id="revision-details-popover"
          class="details-popover"
          role="dialog"
          aria-label="{playback ? 'Recording' : 'Screenshot'} details"
          data-testid="revision-details-popover"
        >
          <div class="popover-header">
            <span>Details</span>
            <span class="popover-dims">{bounds.size.width} × {bounds.size.height}</span>
          </div>
          <label class="field">
            <span>Title</span>
            <input
              id="revision-title"
              data-testid="revision-title"
              type="text"
              placeholder="Untitled {medium}"
              bind:value={title}
            />
          </label>
          <label class="field">
            <span>Note</span>
            <textarea
              id="revision-note"
              data-testid="revision-note"
              rows="2"
              placeholder="Add a note…"
              bind:value={note}
            ></textarea>
          </label>
          <label class="field">
            <span>Tags</span>
            <input
              id="revision-tags"
              data-testid="revision-tags"
              type="text"
              placeholder="bug, ui, review"
              bind:value={tagsText}
            />
          </label>
        </div>
      {/if}
    </div>

    <div class="bar-center">
      <AnnotationToolbar visible embedded editable={isShown} />
    </div>

    <div class="bar-right" aria-label="Export actions">
      <button
        type="button"
        class="chrome-btn icon-only"
        aria-label="Save as… (Ctrl+S)"
        title="Save as… (Ctrl+S)"
        disabled={actionsDisabled}
        onclick={onSaveAs}
      >
        <svg
          class="icon"
          viewBox="0 0 16 16"
          fill="none"
          stroke="currentColor"
          stroke-width="1.55"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d="M8 2.5V10.25" />
          <path d="M5 7.5L8 10.5L11 7.5" />
          <path
            d="M2.75 12.25V13C2.75 13.4 3.1 13.75 3.5 13.75H12.5C12.9 13.75 13.25 13.4 13.25 13V12.25"
          />
        </svg>
      </button>

      <button
        type="button"
        class="chrome-btn secondary"
        aria-label="Copy and close (Ctrl+C)"
        title="Copy and close (Ctrl+C)"
        disabled={actionsDisabled}
        onclick={() => onCommit(true)}
      >
        <svg
          class="icon"
          viewBox="0 0 16 16"
          fill="none"
          stroke="currentColor"
          stroke-width="1.5"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <rect x="5.25" y="5.25" width="8" height="8" rx="1.6" />
          <path
            d="M10.75 5.25V3.75C10.75 2.9 10.1 2.25 9.25 2.25H3.75C2.9 2.25 2.25 2.9 2.25 3.75V9.25C2.25 10.1 2.9 10.75 3.75 10.75H5.25"
          />
        </svg>
        <span class="btn-label">Copy</span>
      </button>

      <button
        type="button"
        class="chrome-btn primary"
        data-testid="revision-commit"
        aria-label="Done (Enter)"
        title="Done (Enter)"
        disabled={actionsDisabled}
        onclick={() => onCommit()}
      >
        <svg
          class="icon"
          viewBox="0 0 16 16"
          fill="none"
          stroke="currentColor"
          stroke-width="1.85"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d="M3.25 8.25L6.5 11.5L12.75 4.75" />
        </svg>
        <span class="btn-label">Done</span>
      </button>
    </div>
  </header>

  <div class="workspace-shell" inert={exporting}>
    <div class="workspace" bind:this={viewport} onwheel={onWorkspaceWheel}>
      <div class="canvas-center">
        <div class="stage-frame" style:width="{stageWidth}px" style:height="{stageHeight}px">
          <KonvaStage
            assetUrl={scene.pngPath}
            {bounds}
            {stageWidth}
            {stageHeight}
            fixedSelection
            onSelectionChange={() => {}}
            onCommit={(target) => onCommit(target === "clipboard")}
            {onCancel}
            {onSaveAs}
            {playback}
          />
          {#if atCutSection}
            <span class="cut-badge" data-testid="cut-badge">This section is cut from the video</span
            >
          {/if}
        </div>
      </div>
    </div>

    <div class="canvas-hud" role="group" aria-label="Image zoom and dimensions">
      <span class="hud-dims" title="Image dimensions">
        {bounds.size.width} × {bounds.size.height}
      </span>
      <span class="hud-sep" aria-hidden="true"></span>
      <button
        type="button"
        class="hud-btn"
        class:active={zoom === null}
        aria-pressed={zoom === null}
        title="Fit image to window (Ctrl+0)"
        onclick={() => (zoom = null)}
      >
        Fit
      </button>
      <button
        type="button"
        class="hud-btn icon-sm"
        aria-label="Zoom out"
        title="Zoom out (Ctrl+−)"
        disabled={scale <= 0.125}
        onclick={() => zoomBy(1 / 1.25)}
      >
        −
      </button>
      <button
        type="button"
        class="hud-btn readout"
        class:active={zoom === 1}
        aria-pressed={zoom === 1}
        aria-label="Actual size 100%"
        aria-live="polite"
        title="Actual size 100% (Ctrl+1)"
        onclick={() => (zoom = 1)}
      >
        {Math.round(scale * 100)}%
      </button>
      <button
        type="button"
        class="hud-btn icon-sm"
        aria-label="Zoom in"
        title="Zoom in (Ctrl++)"
        disabled={scale >= 4}
        onclick={() => zoomBy(1.25)}
      >
        +
      </button>
    </div>

    {#if saved}
      <div class="toast success" role="status" aria-live="polite">
        <svg
          class="toast-icon"
          viewBox="0 0 16 16"
          fill="none"
          stroke="currentColor"
          stroke-width="1.8"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d="M3.25 8.25L6.5 11.5L12.75 4.75" />
        </svg>
        <span>{playback ? "Video" : "Screenshot"} saved.</span>
      </div>
    {/if}

    {#if lastError}
      <div class="toast error" data-testid="revision-error" role="alert">
        <span>{lastError}</span>
        <button
          type="button"
          class="toast-dismiss"
          aria-label="Dismiss error"
          onclick={() => (lastError = null)}
        >
          ×
        </button>
      </div>
    {/if}
  </div>

  {#if playback}
    <div inert={exporting}>
      <VideoTimeline {playback} />
    </div>
  {/if}

  {#if exportPercent !== null}
    <div class="export-backdrop">
      <div
        class="export-dialog"
        role="dialog"
        aria-modal="true"
        aria-label="Exporting video"
        data-testid="video-export-dialog"
      >
        <strong>Exporting video… {exportPercent}%</strong>
        <progress max="100" value={exportPercent} aria-label="Export progress"></progress>
        <button
          type="button"
          class="chrome-btn secondary"
          use:focusOnMount
          onclick={() => void cancelVideoExport()}
        >
          Cancel export
        </button>
      </div>
    </div>
  {/if}
</section>

<style>
  .editor {
    position: fixed;
    inset: 0;
    display: flex;
    flex-direction: column;
    width: 100vw;
    height: 100vh;
    background: #12141a;
    color: #eceff7;
    font-family:
      "Segoe UI",
      system-ui,
      -apple-system,
      sans-serif;
    overflow: hidden;
    user-select: none;
  }

  .editor-bar {
    position: relative;
    z-index: 25;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px 12px;
    min-height: 46px;
    padding: 6px 10px;
    background: #1a1d25;
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
    box-shadow: 0 1px 0 rgba(0, 0, 0, 0.35);
    box-sizing: border-box;
    flex-shrink: 0;
  }

  .bar-left,
  .bar-right {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-shrink: 0;
  }

  .bar-left {
    position: relative;
  }

  .bar-center {
    display: flex;
    align-items: center;
    justify-content: center;
    flex: 1 1 auto;
    min-width: 0;
  }

  .icon {
    width: 15px;
    height: 15px;
    display: block;
    flex-shrink: 0;
  }

  .chrome-btn {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    height: 30px;
    padding: 0 10px;
    border-radius: 7px;
    border: 1px solid transparent;
    background: transparent;
    color: rgba(236, 239, 247, 0.86);
    font: inherit;
    font-size: 0.79rem;
    font-weight: 500;
    cursor: pointer;
    white-space: nowrap;
    transition:
      background-color 110ms ease,
      border-color 110ms ease,
      color 110ms ease,
      transform 80ms ease;
  }

  .chrome-btn.icon-only {
    width: 30px;
    padding: 0;
  }

  .chrome-btn:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.09);
    color: #ffffff;
  }

  .chrome-btn:active:not(:disabled) {
    transform: scale(0.96);
  }

  .chrome-btn.active {
    background: rgba(255, 255, 255, 0.14);
    border-color: rgba(255, 255, 255, 0.22);
    color: #ffffff;
  }

  .chrome-btn.secondary {
    background: rgba(255, 255, 255, 0.07);
    border-color: rgba(255, 255, 255, 0.12);
    color: #f3f5fb;
  }

  .chrome-btn.secondary:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.13);
    border-color: rgba(255, 255, 255, 0.22);
  }

  .chrome-btn.primary {
    background: #5b5ef6;
    border-color: rgba(164, 168, 255, 0.45);
    color: #ffffff;
    font-weight: 600;
    padding: 0 12px;
    box-shadow:
      0 1px 4px rgba(0, 0, 0, 0.32),
      inset 0 1px 0 rgba(255, 255, 255, 0.24);
  }

  .chrome-btn.primary:hover:not(:disabled) {
    background: #6a6df8;
  }

  .chrome-btn:focus-visible,
  .hud-btn:focus-visible,
  .toast-dismiss:focus-visible,
  .details-popover input:focus-visible,
  .details-popover textarea:focus-visible {
    outline: 2px solid #7fb3ff;
    outline-offset: 2px;
  }

  .chrome-btn:disabled {
    opacity: 0.42;
    cursor: default;
  }

  .meta-dot {
    position: absolute;
    top: 5px;
    right: 5px;
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: #7c82ff;
  }

  .details-popover {
    position: absolute;
    top: calc(100% + 8px);
    left: 0;
    z-index: 40;
    width: min(296px, calc(100vw - 20px));
    padding: 12px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    background: rgba(26, 29, 37, 0.96);
    backdrop-filter: blur(18px);
    -webkit-backdrop-filter: blur(18px);
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 11px;
    box-shadow:
      0 16px 40px rgba(0, 0, 0, 0.55),
      inset 0 1px 0 rgba(255, 255, 255, 0.08);
    user-select: text;
    box-sizing: border-box;
  }

  .popover-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 0.78rem;
    font-weight: 600;
    color: #e6eaf5;
  }

  .popover-dims {
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    color: rgba(215, 222, 240, 0.58);
    font-size: 0.72rem;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 0.72rem;
    color: rgba(215, 222, 240, 0.72);
  }

  .field input,
  .field textarea {
    font: inherit;
    font-size: 0.8rem;
    color: #f3f5fb;
    background: rgba(12, 14, 19, 0.75);
    border: 1px solid rgba(255, 255, 255, 0.13);
    border-radius: 7px;
    padding: 7px 9px;
    resize: vertical;
    box-sizing: border-box;
    width: 100%;
  }

  .field input::placeholder,
  .field textarea::placeholder {
    color: rgba(215, 222, 240, 0.34);
  }

  .workspace-shell {
    position: relative;
    flex: 1 1 auto;
    min-height: 0;
    width: 100%;
    overflow: hidden;
  }

  .workspace {
    width: 100%;
    height: 100%;
    overflow: auto;
    background-color: #12141a;
    background-image: radial-gradient(rgba(255, 255, 255, 0.05) 1px, transparent 1px);
    background-size: 20px 20px;
  }

  .canvas-center {
    min-width: 100%;
    min-height: 100%;
    display: grid;
    place-items: center;
    padding: 24px 24px 52px;
    box-sizing: border-box;
  }

  .stage-frame {
    position: relative;
    overflow: hidden;
    background: #1b1e27;
    border-radius: 3px;
    box-shadow:
      0 20px 56px rgba(0, 0, 0, 0.58),
      0 0 0 1px rgba(255, 255, 255, 0.1);
  }

  .cut-badge {
    position: absolute;
    top: 8px;
    left: 50%;
    transform: translateX(-50%);
    padding: 4px 10px;
    border-radius: 999px;
    background: rgba(18, 20, 26, 0.88);
    border: 1px solid rgba(255, 255, 255, 0.22);
    color: #ffffff;
    font-size: 0.75rem;
    white-space: nowrap;
    pointer-events: none;
  }

  .export-backdrop {
    position: absolute;
    inset: 0;
    z-index: 60;
    display: grid;
    place-items: center;
    background: rgba(10, 12, 17, 0.66);
  }

  .export-dialog {
    display: flex;
    flex-direction: column;
    gap: 12px;
    width: min(320px, calc(100vw - 40px));
    padding: 18px;
    border-radius: 11px;
    border: 1px solid rgba(255, 255, 255, 0.14);
    background: #1a1d25;
    box-shadow: 0 16px 40px rgba(0, 0, 0, 0.55);
    font-size: 0.86rem;
    font-variant-numeric: tabular-nums;
    box-sizing: border-box;
  }

  .export-dialog progress {
    width: 100%;
    accent-color: #7c82ff;
  }

  .canvas-hud {
    position: absolute;
    right: 12px;
    bottom: 12px;
    z-index: 20;
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 4px 6px;
    background: rgba(24, 27, 35, 0.84);
    backdrop-filter: blur(14px);
    -webkit-backdrop-filter: blur(14px);
    border: 1px solid rgba(255, 255, 255, 0.1);
    border-radius: 999px;
    box-shadow: 0 6px 20px rgba(0, 0, 0, 0.4);
    opacity: 0.86;
    transition: opacity 140ms ease;
    max-width: calc(100% - 24px);
  }

  .canvas-hud:hover,
  .canvas-hud:focus-within {
    opacity: 1;
  }

  .hud-dims {
    padding: 0 7px;
    font-size: 0.72rem;
    font-variant-numeric: tabular-nums;
    color: rgba(226, 232, 245, 0.7);
    white-space: nowrap;
  }

  .hud-sep {
    width: 1px;
    height: 14px;
    background: rgba(255, 255, 255, 0.12);
    margin: 0 2px;
  }

  .hud-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    height: 24px;
    padding: 0 7px;
    border-radius: 999px;
    border: 1px solid transparent;
    background: transparent;
    color: rgba(236, 239, 247, 0.84);
    font: inherit;
    font-size: 0.72rem;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    cursor: pointer;
    transition:
      background-color 110ms ease,
      color 110ms ease,
      border-color 110ms ease;
  }

  .hud-btn.icon-sm {
    width: 24px;
    padding: 0;
    font-size: 0.88rem;
  }

  .hud-btn.readout {
    min-width: 44px;
  }

  .hud-btn:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.1);
    color: #ffffff;
  }

  .hud-btn.active {
    background: rgba(94, 98, 245, 0.28);
    border-color: rgba(139, 143, 255, 0.55);
    color: #ffffff;
  }

  .hud-btn:disabled {
    opacity: 0.35;
    cursor: default;
  }

  .toast {
    position: absolute;
    left: 50%;
    bottom: 14px;
    transform: translateX(-50%);
    z-index: 25;
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 7px 13px;
    border-radius: 999px;
    font-size: 0.78rem;
    font-weight: 500;
    backdrop-filter: blur(14px);
    -webkit-backdrop-filter: blur(14px);
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.45);
    max-width: calc(100% - 28px);
  }

  .toast.success {
    background: rgba(22, 68, 42, 0.92);
    border: 1px solid rgba(90, 220, 140, 0.4);
    color: #ccf7dc;
  }

  .toast.error {
    background: rgba(88, 22, 32, 0.94);
    border: 1px solid rgba(255, 108, 126, 0.45);
    color: #ffd3d9;
  }

  .toast-icon {
    width: 14px;
    height: 14px;
    flex-shrink: 0;
  }

  .toast-dismiss {
    display: inline-grid;
    place-items: center;
    width: 20px;
    height: 20px;
    border: none;
    border-radius: 50%;
    background: rgba(255, 255, 255, 0.12);
    color: inherit;
    font: inherit;
    font-size: 0.9rem;
    cursor: pointer;
    padding: 0;
  }

  .toast-dismiss:hover {
    background: rgba(255, 255, 255, 0.22);
  }

  @media (max-width: 560px) {
    .bar-left {
      order: 1;
    }
    .bar-right {
      order: 2;
    }
    .bar-center {
      order: 3;
      flex-basis: 100%;
      padding-top: 2px;
      border-top: 1px solid rgba(255, 255, 255, 0.06);
    }
    .btn-label {
      display: none;
    }
    .chrome-btn.secondary,
    .chrome-btn.primary {
      padding: 0 8px;
    }
    .hud-dims,
    .hud-sep {
      display: none;
    }
    .canvas-center {
      padding: 12px 12px 48px;
    }
  }
</style>
