<script lang="ts">
  import type { ShelfQueueCard } from "$lib/ipc/types";
  import { convertFileSrc as tauriConvertFileSrc } from "@tauri-apps/api/core";
  import { formatRemaining, remainingMs } from "./queue.svelte";

  // One shelf card. Renders the thumbnail, the editable title, the
  // countdown, and the quick-action buttons. The parent component
  // (ShelfQueue) wires the `on*` callbacks to IPC commands.
  //
  // Issue #63: the card also exposes Pin (independent TopMost window),
  // Edit (reopen for non-destructive revision), and a native drag
  // gesture — a pointer press that moves past `DRAG_THRESHOLD_PX`
  // fires `onDrag` exactly once per gesture; the backend owns the OLE
  // drag loop from there.
  //
  // A video card (issue #84) opens in the default player from its
  // thumbnail, Enter or Open, and offers no Pin or Edit: neither applies to
  // an MP4. Copy, Save and drag deliver the MP4 file itself.
  let {
    card,
    nowMs,
    showCountdown = true,
    compact = false,
    onCopy = () => {},
    onSaveAs = () => {},
    onDismiss = () => {},
    onHover = () => {},
    onUnhover = () => {},
    onPin = () => {},
    onEdit = () => {},
    onDrag = () => {},
    onOpen = () => {},
  }: {
    card: ShelfQueueCard;
    nowMs: number;
    showCountdown?: boolean;
    compact?: boolean;
    onCopy?: (shelfId: string) => void;
    onSaveAs?: (shelfId: string) => void;
    onDismiss?: (shelfId: string) => void;
    onHover?: (shelfId: string) => void;
    onUnhover?: (shelfId: string) => void;
    onPin?: (shelfId: string) => void;
    onEdit?: (card: ShelfQueueCard) => void;
    onDrag?: (card: ShelfQueueCard) => void;
    onOpen?: (shelfId: string) => void;
  } = $props();

  let isVideo = $derived(card.mediaKind === "video");

  // The primary action: a video opens in the player, a still opens the editor.
  function activate(): void {
    if (isVideo) onOpen(card.shelfId);
    else onEdit(card);
  }

  const DRAG_THRESHOLD_PX = 6;

  // Native drag gesture state. One gesture = one pointerdown → up
  // sequence; only a movement past the threshold fires the callback.
  let dragGestureActive = false;
  let dragFired = false;
  let dragStartX = 0;
  let dragStartY = 0;

  function onPointerDown(event: PointerEvent): void {
    if (event.button !== 0) return;
    (event.currentTarget as HTMLElement).setPointerCapture?.(event.pointerId);
    dragGestureActive = true;
    dragFired = false;
    dragStartX = event.clientX;
    dragStartY = event.clientY;
  }

  function onPointerMove(event: PointerEvent): void {
    if (!dragGestureActive || dragFired) return;
    const dx = event.clientX - dragStartX;
    const dy = event.clientY - dragStartY;
    if (Math.hypot(dx, dy) >= DRAG_THRESHOLD_PX) {
      dragFired = true;
      dragGestureActive = false;
      (event.currentTarget as HTMLElement).releasePointerCapture?.(event.pointerId);
      onDrag(card);
    }
  }

  function releasePointer(event: PointerEvent): void {
    const target = event.currentTarget as HTMLElement;
    if (target.hasPointerCapture?.(event.pointerId)) {
      target.releasePointerCapture(event.pointerId);
    }
    dragGestureActive = false;
  }

  function onPointerUp(event: PointerEvent): void {
    releasePointer(event);
  }

  function onPointerCancel(event: PointerEvent): void {
    releasePointer(event);
  }

  function openPreview(event: MouseEvent) {
    if (!dragFired || event.detail === 0) activate();
  }

  function onFocusOut(event: FocusEvent) {
    if (
      event.relatedTarget instanceof Node &&
      event.currentTarget instanceof Node &&
      event.currentTarget.contains(event.relatedTarget)
    )
      return;
    onUnhover(card.shelfId);
  }

  function onCardKeyDown(event: KeyboardEvent): void {
    if (event.target !== event.currentTarget) return;
    const key = event.key.toLowerCase();
    if ((event.ctrlKey || event.metaKey) && key === "s") {
      event.preventDefault();
      onSaveAs(card.shelfId);
    } else if (key === "c") {
      event.preventDefault();
      onCopy(card.shelfId);
    } else if (!event.ctrlKey && !event.metaKey && key === "p") {
      event.preventDefault();
      if (!isVideo) onPin(card.shelfId);
    } else if (event.key === "Delete") {
      event.preventDefault();
      onDismiss(card.shelfId);
    } else if (event.key === "Enter" || key === "e") {
      event.preventDefault();
      activate();
    }
  }

  type TauriGlobal = {
    core?: { convertFileSrc?: (p: string) => string };
  };
  function getTauri(): TauriGlobal | undefined {
    return (globalThis as unknown as { __TAURI__?: TauriGlobal }).__TAURI__;
  }
  function convertFileSrc(p: string): string {
    // Tauri 2 does not expose `__TAURI__.core` unless the global API is
    // explicitly enabled. Use the typed module API in packaged builds and
    // retain the raw path fallback for unit tests / non-Tauri previews.
    try {
      return tauriConvertFileSrc(p);
    } catch {
      return getTauri()?.core?.convertFileSrc?.(p) ?? p;
    }
  }

  /// Format a recorded duration as `m:ss` for the video badge.
  function formatDuration(ms: number): string {
    const total = Math.max(0, Math.floor(ms / 1000));
    const minutes = Math.floor(total / 60);
    const seconds = total % 60;
    return minutes + ":" + String(seconds).padStart(2, "0");
  }

  let pngUrl = $derived(convertFileSrc(card.pngPath));
  let titleText = $derived(card.metadata.title?.trim() || "Untitled capture");
  let remaining = $derived(remainingMs(card.timer, nowMs));
  let countdownText = $derived(formatRemaining(remaining));
  let paused = $derived(card.timer.pausedAtElapsedMs !== undefined);
  let expired = $derived(remaining <= 0 && !paused);
</script>

<!-- A shelf card is a composite widget: it owns keyboard shortcuts while
     its child buttons remain independently tabbable. `region` is the correct
     accessible grouping even though Svelte cannot infer this interaction. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div
  class="card"
  class:paused
  class:expired
  data-testid="shelf-card"
  class:compact
  data-shelf-id={card.shelfId}
  aria-label="Shelf card: {titleText}"
  role="region"
  tabindex="0"
  onkeydown={onCardKeyDown}
  onmouseenter={() => onHover(card.shelfId)}
  onmouseleave={() => onUnhover(card.shelfId)}
  onfocusin={() => onHover(card.shelfId)}
  onfocusout={onFocusOut}
>
  <button
    type="button"
    class="drag-surface"
    data-testid="shelf-drag-surface"
    aria-label={isVideo
      ? `Play video: ${titleText}. Drag to another application.`
      : `Open screenshot: ${titleText}. Drag to another application.`}
    title={isVideo ? "Click to play · Drag to share" : "Click to open · Drag to share"}
    onclick={openPreview}
    onpointerdown={onPointerDown}
    onpointermove={onPointerMove}
    onpointerup={onPointerUp}
    onpointercancel={onPointerCancel}
  >
    <div class="thumbnail" data-testid="shelf-thumbnail">
      <img src={pngUrl} alt={titleText} draggable="false" />
    </div>
    <div class="meta">
      <div class="title" data-testid="shelf-title">{titleText}</div>
      <div class="drag-hint">Drag to drop</div>
      <div class="row">
        <span class="dimensions">{card.bounds.size.width} × {card.bounds.size.height}</span>
        <span class="size" data-testid="shelf-size">
          {Math.round(card.sizeBytes / 1024)} KB
        </span>
        {#if card.mediaKind === "video"}
          <span
            class="video-badge"
            data-testid="shelf-video"
            aria-label="Video recording, {formatDuration(card.durationMs ?? 0)} long"
          >
            <span class="play" aria-hidden="true">▶</span>{formatDuration(card.durationMs ?? 0)}
          </span>
        {/if}
        {#if showCountdown && card.timer.deadlineAtElapsedMs < Number.MAX_SAFE_INTEGER}
          <span
            class="countdown"
            class:paused
            class:expired
            data-testid="shelf-countdown"
            aria-label={paused ? "Card timer paused" : "Card timer remaining"}
          >
            {countdownText}
          </span>
        {/if}
      </div>
    </div>
  </button>
  <div class="actions">
    {#if isVideo}
      <button
        type="button"
        class="action"
        data-testid="shelf-open"
        aria-label="Open video in default player"
        onclick={() => onOpen(card.shelfId)}
      >
        Open
      </button>
    {/if}
    <button
      type="button"
      class="action"
      data-testid="shelf-copy"
      aria-label={isVideo ? "Copy video file" : "Copy card to clipboard"}
      onclick={() => onCopy(card.shelfId)}
    >
      Copy
    </button>
    <button
      type="button"
      class="action"
      data-testid="shelf-save-as"
      aria-label={isVideo ? "Save video as MP4" : "Save card as PNG"}
      onclick={() => onSaveAs(card.shelfId)}
    >
      Save
    </button>
    {#if !isVideo}
      <button
        type="button"
        class="action"
        data-testid="shelf-pin"
        aria-label="Pin card as reference window"
        onclick={() => onPin(card.shelfId)}
      >
        Pin
      </button>
      <button
        type="button"
        class="action"
        data-testid="shelf-edit"
        aria-label="Reopen card for editing"
        onclick={() => onEdit(card)}
      >
        Edit
      </button>
    {/if}
    <button
      type="button"
      class="dismiss"
      data-testid="shelf-dismiss"
      aria-label="Dismiss shelf card"
      onclick={() => onDismiss(card.shelfId)}
    >
      ×
    </button>
  </div>
</div>

<style>
  .card {
    width: 260px;
    height: 220px;
    background: rgba(28, 28, 32, 0.92);
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 12px;
    display: grid;
    grid-template-columns: 1fr;
    grid-template-rows: 1fr auto;
    grid-template-areas:
      "surface"
      "actions";
    gap: 6px;
    padding: 6px 8px;
    color: #fff;
    font-family: "Segoe UI", system-ui, sans-serif;
    box-sizing: border-box;
    overflow: hidden;
    transition:
      opacity 180ms ease,
      border-color 140ms ease,
      box-shadow 140ms ease;
  }
  .card.compact {
    position: relative;
    width: 188px;
    height: 126px;
    padding: 0;
    gap: 0;
    border-radius: 9px;
    grid-template-rows: 1fr;
    grid-template-areas: "surface";
    background: #12151e;
    box-shadow: 0 3px 10px rgba(0, 0, 0, 0.35);
  }
  .card.compact:hover,
  .card.compact:focus-within {
    border-color: rgba(124, 155, 255, 0.72);
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.5);
  }
  .drag-surface {
    grid-area: surface;
    display: grid;
    grid-template-columns: 1fr;
    grid-template-rows: minmax(0, 1fr) auto;
    grid-template-areas: "thumbnail" "meta";
    gap: 6px;
    min-height: 0;
    cursor: grab;
    padding: 0;
    border: 0;
    color: inherit;
    font: inherit;
    text-align: left;
    background: transparent;
    touch-action: none;
    user-select: none;
  }
  .drag-surface:active {
    cursor: grabbing;
  }
  .compact .drag-surface {
    position: relative;
    width: 100%;
    height: 100%;
    grid-template-rows: minmax(0, 1fr);
    grid-template-areas: "thumbnail";
    gap: 0;
  }
  .compact .meta {
    position: absolute;
    top: 5px;
    left: 5px;
    right: 28px;
    display: flex;
    align-items: center;
    gap: 4px;
    pointer-events: none;
  }
  .compact .drag-hint {
    margin-top: 0;
    padding: 2px 6px;
    border-radius: 999px;
    background: rgba(14, 16, 22, 0.82);
    border: 1px solid rgba(255, 255, 255, 0.16);
    font-size: 10px;
    font-weight: 500;
    opacity: 0;
    transition: opacity 120ms ease;
  }
  .compact:hover .drag-hint,
  .compact:focus-within .drag-hint {
    opacity: 1;
  }
  .compact .row {
    margin-top: 0;
    margin-left: auto;
  }
  .compact .title,
  .compact .size,
  .compact .dimensions {
    display: none;
  }
  .compact .countdown {
    padding: 2px 5px;
    border-radius: 999px;
    background: rgba(14, 16, 22, 0.82);
    opacity: 0.95;
  }
  .compact .actions {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 3px;
    padding: 5px;
    background: linear-gradient(
      to top,
      rgba(12, 14, 20, 0.92) 0%,
      rgba(12, 14, 20, 0.55) 38%,
      transparent 65%
    );
    opacity: 0;
    pointer-events: none;
    transition: opacity 120ms ease;
  }
  .compact:hover .actions,
  .compact:focus-within .actions {
    opacity: 1;
  }
  .compact .actions button {
    pointer-events: auto;
  }
  .compact .action {
    flex: 1 1 0;
    font-size: 10px;
    padding: 3px 4px;
    background: rgba(24, 27, 36, 0.92);
    border-color: rgba(255, 255, 255, 0.24);
  }
  .compact .dismiss {
    position: absolute;
    top: 5px;
    right: 5px;
    width: 20px;
    height: 20px;
    border-radius: 999px;
    background: rgba(14, 16, 22, 0.86);
    border-color: rgba(255, 255, 255, 0.28);
    font-size: 13px;
    display: grid;
    place-items: center;
  }
  .card.paused {
    border-color: rgba(78, 161, 255, 0.6);
  }
  .card:focus-visible {
    outline: 3px solid #4ea1ff;
    outline-offset: -3px;
  }
  .card.expired {
    opacity: 0.35;
  }
  .thumbnail {
    grid-area: thumbnail;
    width: 100%;
    height: 100%;
    min-height: 0;
    background: #151821;
    border-radius: 4px;
    overflow: hidden;
  }
  .compact .thumbnail {
    border-radius: 0;
  }
  .thumbnail img {
    width: 100%;
    height: 100%;
    object-fit: contain;
    display: block;
  }
  .meta {
    grid-area: meta;
    min-width: 0;
  }
  .title {
    font-size: 11px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .drag-hint {
    margin-top: 2px;
    font-size: 10px;
    opacity: 0.72;
  }
  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 4px;
    margin-top: 2px;
  }
  .size {
    font-size: 10px;
    opacity: 0.7;
  }
  .video-badge {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    font-size: 10px;
    font-variant-numeric: tabular-nums;
    padding: 1px 5px;
    border-radius: 999px;
    background: rgba(91, 94, 246, 0.28);
    border: 1px solid rgba(164, 168, 255, 0.45);
  }
  .video-badge .play {
    font-size: 8px;
  }
  .countdown {
    font-size: 10px;
    opacity: 0.7;
    font-variant-numeric: tabular-nums;
  }
  .countdown.paused {
    color: #4ea1ff;
    opacity: 1;
  }
  .countdown.expired {
    color: #ff7a7a;
    opacity: 1;
  }
  .actions {
    grid-area: actions;
    display: flex;
    gap: 4px;
    justify-content: space-between;
  }
  .action,
  .dismiss {
    background: transparent;
    border: 1px solid rgba(255, 255, 255, 0.24);
    color: #fff;
    border-radius: 4px;
    cursor: pointer;
    font-family: "Segoe UI", system-ui, sans-serif;
  }
  .action {
    font-size: 11px;
    padding: 4px 8px;
  }
  .dismiss {
    width: 22px;
    height: 22px;
    font-size: 14px;
    line-height: 1;
  }
  .action:hover,
  .action:focus-visible,
  .dismiss:hover,
  .dismiss:focus-visible {
    background: rgba(255, 255, 255, 0.16);
    outline: 2px solid #4ea1ff;
  }
</style>
