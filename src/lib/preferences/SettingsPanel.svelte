<script lang="ts">
  import type { ShelfCorner } from "$lib/ipc/types";
  import type { PreferencesStore } from "./store.svelte";
  import {
    LIFETIME_PRESETS_SECONDS,
    MAX_LIFETIME_SECONDS,
    MAX_MARGIN_PX,
    MAX_VISIBLE_CARDS,
    MIN_LIFETIME_SECONDS,
    MIN_MARGIN_PX,
    MIN_VISIBLE_CARDS,
  } from "./constants";

  let { store }: { store: PreferencesStore } = $props();

  let prefs = $derived(store.value);
  let errorMessage = $derived(store.error);

  const CORNERS: { value: ShelfCorner; label: string }[] = [
    { value: "top_left", label: "Top left" },
    { value: "top_right", label: "Top right" },
    { value: "bottom_left", label: "Bottom left" },
    { value: "bottom_right", label: "Bottom right" },
  ];

  const CORNER_ZONES: Record<ShelfCorner, { x: number; y: number }> = {
    top_left: { x: 1, y: 1 },
    top_right: { x: 16, y: 1 },
    bottom_left: { x: 1, y: 10 },
    bottom_right: { x: 16, y: 10 },
  };

  const CORNER_DOCKS: Record<ShelfCorner, { x: number; y: number }> = {
    top_left: { x: 2.5, y: 2 },
    top_right: { x: 23.5, y: 2 },
    bottom_left: { x: 2.5, y: 8 },
    bottom_right: { x: 23.5, y: 8 },
  };

  function clamp(value: number, min: number, max: number): number {
    if (Number.isNaN(value)) return min;
    return Math.max(min, Math.min(max, value));
  }

  function onCorner(value: ShelfCorner) {
    void store.applyPatch({ corner: value });
  }

  function onMarginInput(value: number) {
    void store.applyPatch({ marginPx: clamp(value, MIN_MARGIN_PX, MAX_MARGIN_PX) });
  }

  function onVisibleCount(value: number) {
    void store.applyPatch({
      visibleCardCount: clamp(value, MIN_VISIBLE_CARDS, MAX_VISIBLE_CARDS),
    });
  }

  function onAutoDismissToggle(enabled: boolean) {
    void store.applyPatch({ autoDismissEnabled: enabled });
  }

  function onLifetimePreset(seconds: number) {
    void store.applyPatch({ lifetimeSeconds: seconds });
  }

  function onLifetimeInput(value: number) {
    void store.applyPatch({
      lifetimeSeconds: clamp(value, MIN_LIFETIME_SECONDS, MAX_LIFETIME_SECONDS),
    });
  }

  function onCountdownToggle(show: boolean) {
    void store.applyPatch({ showCountdown: show });
  }

  const PREVIEW_W = 116;
  const PREVIEW_H = 65;
  const TASKBAR_H = 6;
  const WORK_H = PREVIEW_H - TASKBAR_H;
  const DOCK_W = Math.round((204 / 1920) * PREVIEW_W);
  let shelfRect = $derived.by(() => {
    const scaleX = PREVIEW_W / 1920;
    const scaleY = WORK_H / 1040;
    const marginX = prefs.marginPx * scaleX;
    const marginY = prefs.marginPx * scaleY;
    const logicalDockH = 40 + prefs.visibleCardCount * 126 + (prefs.visibleCardCount - 1) * 8;
    const height = Math.min(WORK_H - marginY * 2, Math.max(12, Math.round(logicalDockH * scaleY)));
    switch (prefs.corner) {
      case "top_left":
        return { x: marginX, y: marginY, w: DOCK_W, h: height };
      case "top_right":
        return { x: PREVIEW_W - marginX - DOCK_W, y: marginY, w: DOCK_W, h: height };
      case "bottom_left":
        return { x: marginX, y: WORK_H - marginY - height, w: DOCK_W, h: height };
      default:
        return {
          x: PREVIEW_W - marginX - DOCK_W,
          y: WORK_H - marginY - height,
          w: DOCK_W,
          h: height,
        };
    }
  });
</script>

<div class="contents" data-testid="shelf-settings-panel">
  {#if errorMessage}
    <p class="pg-alert settings-alert" role="alert" data-testid="settings-error">{errorMessage}</p>
  {/if}

  <section class="pg-card pg-card--wide" aria-labelledby="placement-heading">
    <h2 class="pg-card-header" id="placement-heading">Shelf placement</h2>

    <div class="pg-row corner-row">
      <div class="pg-row-text">
        <span class="pg-row-label" id="corner-label">Anchor corner</span>
        <p class="pg-row-hint">Where the shelf docks on the display you pick below.</p>
      </div>
      <div class="pg-row-control corner-control">
        <svg
          class="preview"
          data-testid="placement-preview"
          role="img"
          aria-label="Preview of where the shelf will appear on the selected monitor"
          width={PREVIEW_W}
          height={PREVIEW_H}
          viewBox={`0 0 ${PREVIEW_W} ${PREVIEW_H}`}
        >
          <rect x="0" y="0" width={PREVIEW_W} height={PREVIEW_H} rx="3" class="preview-screen"
          ></rect>
          <rect
            x="0"
            y={PREVIEW_H - TASKBAR_H}
            width={PREVIEW_W}
            height={TASKBAR_H}
            class="preview-taskbar"
          ></rect>
          <rect
            data-testid="placement-rect"
            data-corner={prefs.corner}
            data-margin={prefs.marginPx}
            x={shelfRect.x}
            y={shelfRect.y}
            width={shelfRect.w}
            height={shelfRect.h}
            rx="2"
            class="preview-shelf"
          ></rect>
        </svg>
        <div class="corner-grid" role="group" aria-labelledby="corner-label">
          {#each CORNERS as corner (corner.value)}
            <button
              type="button"
              class="corner"
              aria-pressed={prefs.corner === corner.value}
              aria-label={corner.label}
              title={corner.label}
              data-corner={corner.value}
              data-testid={`corner-${corner.value}`}
              onclick={() => onCorner(corner.value)}
            >
              <svg class="corner-diagram" viewBox="0 0 32 20" aria-hidden="true">
                <rect class="frame" x="1" y="1" width="30" height="18" rx="2.5"></rect>
                <rect
                  class="zone"
                  x={CORNER_ZONES[corner.value].x}
                  y={CORNER_ZONES[corner.value].y}
                  width="15"
                  height="9"
                  rx="1.5"
                ></rect>
                <rect
                  class="dock"
                  x={CORNER_DOCKS[corner.value].x}
                  y={CORNER_DOCKS[corner.value].y}
                  width="6"
                  height="10"
                  rx="1.5"
                ></rect>
              </svg>
            </button>
          {/each}
        </div>
      </div>
    </div>

    <div class="pg-row">
      <div class="pg-row-text">
        <label class="pg-row-label" for="display-picker">Display</label>
        <p class="pg-row-hint">
          The shelf follows the primary monitor. A named display is reconnected automatically.
        </p>
      </div>
      <div class="pg-row-control">
        <select
          id="display-picker"
          value={prefs.targetMonitorId ?? ""}
          data-testid="display-picker"
          onchange={(event) => {
            const next = (event.currentTarget as HTMLSelectElement).value;
            const target = next === "" ? null : next;
            void store.applyPatch({ targetMonitorId: target });
          }}
        >
          <option value="">Primary (follow)</option>
          <option value="cursor" data-testid="display-option-cursor">Cursor monitor</option>
          {#if prefs.targetMonitorId && prefs.targetMonitorId !== "" && prefs.targetMonitorId !== "cursor"}
            <option value={prefs.targetMonitorId}>Pinned: {prefs.targetMonitorId}</option>
          {/if}
        </select>
      </div>
    </div>

    <div class="pg-row">
      <div class="pg-row-text">
        <label class="pg-row-label" for="margin-slider">Edge margin</label>
        <p class="pg-row-hint">Gap between the shelf and the work-area edges.</p>
      </div>
      <div class="pg-row-control">
        <input
          id="margin-slider"
          type="range"
          min={MIN_MARGIN_PX}
          max={MAX_MARGIN_PX}
          step="1"
          value={prefs.marginPx}
          data-testid="margin-slider"
          oninput={(event) => {
            const next = Number((event.currentTarget as HTMLInputElement).value);
            onMarginInput(next);
          }}
        />
        <output data-testid="margin-value" for="margin-slider">{prefs.marginPx} px</output>
      </div>
    </div>

    <div class="pg-row">
      <div class="pg-row-text">
        <label class="pg-row-label" for="visible-card-slider">Cards on screen</label>
        <p class="pg-row-hint">How many captures the shelf keeps visible at once.</p>
      </div>
      <div class="pg-row-control">
        <input
          id="visible-card-slider"
          type="range"
          min={MIN_VISIBLE_CARDS}
          max={MAX_VISIBLE_CARDS}
          step="1"
          value={prefs.visibleCardCount}
          data-testid="visible-card-stepper"
          oninput={(event) => {
            const next = Number((event.currentTarget as HTMLInputElement).value);
            onVisibleCount(next);
          }}
        />
        <output data-testid="visible-card-value" for="visible-card-slider">
          {prefs.visibleCardCount}
        </output>
      </div>
    </div>
  </section>

  <section class="pg-card" aria-labelledby="behaviour-heading">
    <h2 class="pg-card-header" id="behaviour-heading">Card behaviour</h2>

    <div class="pg-row">
      <div class="pg-row-text">
        <label class="pg-row-label" for="auto-dismiss-toggle">Dismiss after a while</label>
        <p class="pg-row-hint">Cards leave the shelf once their lifetime ends.</p>
      </div>
      <div class="pg-row-control">
        <input
          id="auto-dismiss-toggle"
          type="checkbox"
          checked={prefs.autoDismissEnabled}
          data-testid="auto-dismiss-toggle"
          onchange={(event) =>
            onAutoDismissToggle((event.currentTarget as HTMLInputElement).checked)}
        />
      </div>
    </div>

    <div class="pg-row pg-row-stacked" class:pg-row-dim={!prefs.autoDismissEnabled}>
      <div class="pg-row-text">
        <label class="pg-row-label" for="lifetime-slider">Lifetime</label>
        <p class="pg-row-hint">How long a card stays on the shelf before it is dismissed.</p>
      </div>
      <div class="pg-row-control lifetime-control">
        <div class="preset-chips" role="group" aria-label="Lifetime presets">
          {#each LIFETIME_PRESETS_SECONDS as preset (preset)}
            <button
              type="button"
              class="preset-chip"
              aria-pressed={prefs.lifetimeSeconds === preset}
              disabled={!prefs.autoDismissEnabled}
              data-testid={`lifetime-preset-${preset}`}
              onclick={() => onLifetimePreset(preset)}
            >
              {preset}s
            </button>
          {/each}
        </div>
        <div class="lifetime-slider">
          <input
            id="lifetime-slider"
            type="range"
            min={MIN_LIFETIME_SECONDS}
            max={MAX_LIFETIME_SECONDS}
            step="1"
            value={prefs.lifetimeSeconds}
            disabled={!prefs.autoDismissEnabled}
            data-testid="lifetime-slider"
            oninput={(event) => {
              const next = Number((event.currentTarget as HTMLInputElement).value);
              onLifetimeInput(next);
            }}
          />
          <output data-testid="lifetime-value" for="lifetime-slider"
            >{prefs.lifetimeSeconds}s</output
          >
        </div>
      </div>
    </div>

    <div class="pg-row">
      <div class="pg-row-text">
        <label class="pg-row-label" for="countdown-toggle">Show countdown</label>
        <p class="pg-row-hint">Each card shows the time left before it is dismissed.</p>
      </div>
      <div class="pg-row-control">
        <input
          id="countdown-toggle"
          type="checkbox"
          checked={prefs.showCountdown}
          data-testid="countdown-toggle"
          onchange={(event) => onCountdownToggle((event.currentTarget as HTMLInputElement).checked)}
        />
      </div>
    </div>
  </section>
</div>

<style>
  .contents {
    display: contents;
  }
  .pg-card--wide {
    grid-column: 1 / -1;
  }
  .settings-alert {
    grid-column: 1 / -1;
    border: 1px solid var(--pg-danger-border);
    border-radius: var(--pg-radius-sm);
  }
  .corner-control {
    flex-wrap: wrap;
    justify-content: flex-end;
  }
  .preview {
    flex: 0 0 auto;
    border-radius: 5px;
    overflow: hidden;
  }
  .preview-screen {
    fill: var(--pg-bg-sunken);
    stroke: var(--pg-border-strong);
    stroke-width: 1.5;
  }
  .preview-taskbar {
    fill: var(--pg-border-strong);
  }
  .preview-shelf {
    fill: var(--pg-accent);
  }
  .corner-grid {
    display: flex;
    gap: 8px;
  }
  .corner {
    padding: 5px;
    border: 1px solid var(--pg-border-strong);
    border-radius: var(--pg-radius-sm);
    background: var(--pg-bg-surface);
    cursor: pointer;
    transition:
      background 120ms ease,
      border-color 120ms ease;
  }
  .corner:hover {
    background: var(--pg-bg-hover);
  }
  .corner[aria-pressed="true"] {
    border-color: var(--pg-accent);
    box-shadow: inset 0 0 0 1px var(--pg-accent);
  }
  .corner-diagram {
    display: block;
    width: 44px;
    height: 28px;
  }
  .corner-diagram .frame {
    fill: var(--pg-bg-sunken);
    stroke: var(--pg-border-strong);
    stroke-width: 1.4;
  }
  .corner-diagram .zone {
    fill: var(--pg-bg-active);
  }
  .corner-diagram .dock {
    fill: none;
    stroke: var(--pg-text-muted);
    stroke-width: 1.6;
  }
  .corner[aria-pressed="true"] .corner-diagram .zone {
    fill: var(--pg-accent);
    opacity: 0.22;
  }
  .corner[aria-pressed="true"] .corner-diagram .dock {
    fill: var(--pg-accent);
    stroke: var(--pg-accent);
  }
  .corner[aria-pressed="true"] .corner-diagram .frame {
    stroke: var(--pg-accent);
  }
  .pg-row-dim .pg-row-text,
  .pg-row-dim .pg-row-label {
    opacity: 0.6;
  }
  .lifetime-control {
    flex-direction: column;
    align-items: stretch;
    gap: 10px;
  }
  .preset-chips {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
  .preset-chip {
    padding: 5px 11px;
    border: 1px solid var(--pg-border-strong);
    border-radius: 999px;
    background: var(--pg-bg-surface);
    color: var(--pg-text);
    font-size: 0.82rem;
    font-weight: 500;
    cursor: pointer;
    transition:
      background 120ms ease,
      border-color 120ms ease;
  }
  .preset-chip:hover:not(:disabled) {
    background: var(--pg-bg-hover);
  }
  .preset-chip[aria-pressed="true"] {
    background: var(--pg-accent);
    border-color: var(--pg-accent);
    color: var(--pg-accent-contrast);
  }
  .preset-chip:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .lifetime-slider {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .lifetime-slider input[type="range"] {
    flex: 1 1 auto;
    min-width: 0;
  }
  output {
    min-width: 58px;
    text-align: right;
    color: var(--pg-text-muted);
    font-size: 0.85rem;
    font-variant-numeric: tabular-nums;
  }
  .pg-row-control input[type="range"] {
    width: 170px;
  }
  select {
    min-width: 190px;
    padding: 7px 10px;
    border: 1px solid var(--pg-border-strong);
    border-radius: var(--pg-radius-sm);
    background: var(--pg-bg-surface);
    cursor: pointer;
  }
</style>
