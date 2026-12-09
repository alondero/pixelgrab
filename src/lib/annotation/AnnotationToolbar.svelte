<script lang="ts">
  // Studio annotation toolbar shared by both the floating capture overlay
  // and the full-bleed revision editor. In `embedded` mode it melts into
  // the editor's unified top chrome bar; in floating mode (default) it
  // renders as a frosted dark pill over the frozen desktop.
  //
  // Keyboard shortcuts are bound by the parent (KonvaStage) so the
  // toolbar stays focused on rendering and accessible click/keyboard use.

  import { annotationStore } from "./store.svelte";
  import type { AnnotationColor, AnnotationStroke, AnnotationTool } from "$lib/ipc/types";

  interface Props {
    visible?: boolean;
    embedded?: boolean;
  }
  let { visible = true, embedded = false }: Props = $props();

  type ToolDef = { id: AnnotationTool; label: string; key: string };
  const TOOLS: ToolDef[] = [
    { id: "select", label: "Select and move", key: "V" },
    { id: "arrow", label: "Arrow", key: "A" },
    { id: "line", label: "Line", key: "L" },
    { id: "rectangle", label: "Rectangle", key: "R" },
    { id: "ellipse", label: "Ellipse", key: "O" },
    { id: "freehand", label: "Pen", key: "P" },
    { id: "highlight", label: "Highlighter", key: "H" },
    { id: "text", label: "Text", key: "T" },
    { id: "numbered_badge", label: "Step number", key: "N" },
    { id: "blur", label: "Blur", key: "B" },
  ];

  type ColorDef = { id: AnnotationColor; label: string; swatch: string };
  const COLORS: ColorDef[] = [
    { id: "red", label: "Red", swatch: "#e53b3b" },
    { id: "green", label: "Green", swatch: "#3be55c" },
    { id: "blue", label: "Blue", swatch: "#3b82e5" },
    { id: "yellow", label: "Yellow", swatch: "#f6e33b" },
    { id: "white", label: "White", swatch: "#ffffff" },
  ];

  type StrokeDef = { id: AnnotationStroke; label: string; px: number };
  const STROKES: StrokeDef[] = [
    { id: "thin", label: "Small", px: 2 },
    { id: "medium", label: "Medium", px: 4 },
    { id: "thick", label: "Large", px: 8 },
  ];

  // Resolved toolbar state sourced from the selection. With an empty
  // selection we fall back to the next-draw colour / stroke.
  const selectionColor = $derived(annotationStore.selectionColor());
  const selectionStroke = $derived(annotationStore.selectionStroke());
  const activeColor = $derived(selectionColor === null ? annotationStore.color : selectionColor);
  const activeStroke = $derived(
    selectionStroke === null ? annotationStore.stroke : selectionStroke,
  );

  function selectTool(tool: AnnotationTool) {
    annotationStore.setTool(tool);
  }
  function selectColor(color: AnnotationColor) {
    annotationStore.applyColorToSelection(color);
  }
  function selectStroke(stroke: AnnotationStroke) {
    annotationStore.applyStrokeToSelection(stroke);
  }
  function runUndo() {
    annotationStore.undo();
  }
  function runRedo() {
    annotationStore.redo();
  }
</script>

{#if visible}
  <div
    class="toolbar"
    class:embedded
    data-testid="annotation-toolbar"
    role="toolbar"
    aria-orientation="horizontal"
    aria-label="Annotation tools"
  >
    <div class="group tool-group" data-testid="tool-group" aria-label="Tools">
      {#each TOOLS as tool (tool.id)}
        <button
          type="button"
          class="tool"
          class:active={annotationStore.tool === tool.id}
          aria-pressed={annotationStore.tool === tool.id}
          aria-label="{tool.label} (shortcut {tool.key})"
          title="{tool.label} ({tool.key})"
          data-testid="tool-{tool.id}"
          onclick={() => selectTool(tool.id)}
        >
          <svg
            class="icon"
            viewBox="0 0 18 18"
            fill="none"
            stroke="currentColor"
            stroke-width="1.65"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
          >
            {#if tool.id === "select"}
              <path d="M4.25 3.25L13.75 9.1L9.45 10.25L7.4 14.5L4.25 3.25Z" />
            {:else if tool.id === "arrow"}
              <path d="M4.25 13.75L13.75 4.25" />
              <path d="M7.25 4.25H13.75V10.75" />
            {:else if tool.id === "line"}
              <path d="M4 14L14 4" />
            {:else if tool.id === "rectangle"}
              <rect x="3.25" y="4.25" width="11.5" height="9.5" rx="2" />
            {:else if tool.id === "ellipse"}
              <ellipse cx="9" cy="9" rx="6" ry="4.75" />
            {:else if tool.id === "freehand"}
              <path
                d="M3.5 12.5C5 8.5 6.6 7.3 7.9 9.2C9.1 11 10.4 11.4 11.3 9.4C12 7.8 12.9 6.4 14.5 5.5"
              />
            {:else if tool.id === "highlight"}
              <path d="M10.6 3.6L14.4 7.4L8.4 13.4H4.6V9.6L10.6 3.6Z" />
              <path d="M3.5 15.25H14.5" />
            {:else if tool.id === "numbered_badge"}
              <circle cx="9" cy="9" r="6" />
              <path d="M7.9 7.1L9.2 6.1V12" />
              <path d="M7.8 12H10.5" />
            {:else if tool.id === "text"}
              <path d="M4.25 4.75H13.75" />
              <path d="M9 4.75V13.75" />
              <path d="M6.75 13.75H11.25" />
            {:else if tool.id === "blur"}
              <rect
                x="3.25"
                y="3.25"
                width="3.5"
                height="3.5"
                rx="0.6"
                fill="currentColor"
                stroke="none"
                opacity="0.95"
              />
              <rect
                x="7.25"
                y="3.25"
                width="3.5"
                height="3.5"
                rx="0.6"
                fill="currentColor"
                stroke="none"
                opacity="0.35"
              />
              <rect
                x="11.25"
                y="3.25"
                width="3.5"
                height="3.5"
                rx="0.6"
                fill="currentColor"
                stroke="none"
                opacity="0.8"
              />
              <rect
                x="3.25"
                y="7.25"
                width="3.5"
                height="3.5"
                rx="0.6"
                fill="currentColor"
                stroke="none"
                opacity="0.4"
              />
              <rect
                x="7.25"
                y="7.25"
                width="3.5"
                height="3.5"
                rx="0.6"
                fill="currentColor"
                stroke="none"
                opacity="0.95"
              />
              <rect
                x="11.25"
                y="7.25"
                width="3.5"
                height="3.5"
                rx="0.6"
                fill="currentColor"
                stroke="none"
                opacity="0.45"
              />
              <rect
                x="3.25"
                y="11.25"
                width="3.5"
                height="3.5"
                rx="0.6"
                fill="currentColor"
                stroke="none"
                opacity="0.85"
              />
              <rect
                x="7.25"
                y="11.25"
                width="3.5"
                height="3.5"
                rx="0.6"
                fill="currentColor"
                stroke="none"
                opacity="0.4"
              />
              <rect
                x="11.25"
                y="11.25"
                width="3.5"
                height="3.5"
                rx="0.6"
                fill="currentColor"
                stroke="none"
                opacity="0.95"
              />
            {/if}
          </svg>
          <span class="kbd" aria-hidden="true">{tool.key}</span>
        </button>
      {/each}
    </div>

    <div class="divider" aria-hidden="true"></div>

    <div class="group color-group" data-testid="color-group" aria-label="Color">
      <span
        class="state-pill"
        class:sr-only={selectionColor === null}
        data-testid="color-state"
        data-state={selectionColor === "mixed"
          ? "mixed"
          : selectionColor === null
            ? "none"
            : "selected"}
      >
        {selectionColor === "mixed" ? "Mixed" : selectionColor === null ? "Next" : "Selected"}
      </span>
      {#each COLORS as color (color.id)}
        <button
          type="button"
          class="swatch"
          class:active={activeColor === color.id}
          class:indeterminate={selectionColor === "mixed"}
          aria-pressed={activeColor === color.id}
          aria-label="{color.label} color"
          title={color.label}
          data-testid="color-{color.id}"
          data-active={selectionColor === "mixed"
            ? "mixed"
            : activeColor === color.id
              ? "active"
              : "inactive"}
          style="--swatch: {color.swatch}"
          onclick={() => selectColor(color.id)}
        ></button>
      {/each}
    </div>

    <div class="divider" aria-hidden="true"></div>

    <div class="group stroke-group" data-testid="stroke-group" aria-label="Size">
      <span
        class="state-pill"
        class:sr-only={selectionStroke === null}
        data-testid="stroke-state"
        data-state={selectionStroke === "mixed"
          ? "mixed"
          : selectionStroke === null
            ? "none"
            : "selected"}
      >
        {selectionStroke === "mixed" ? "Mixed" : selectionStroke === null ? "Next" : "Selected"}
      </span>
      {#each STROKES as stroke (stroke.id)}
        <button
          type="button"
          class="stroke"
          class:active={activeStroke === stroke.id}
          class:indeterminate={selectionStroke === "mixed"}
          aria-pressed={activeStroke === stroke.id}
          aria-label="{stroke.label} size"
          title="{stroke.label} — line width, text and number size"
          data-testid="stroke-{stroke.id}"
          data-active={selectionStroke === "mixed"
            ? "mixed"
            : activeStroke === stroke.id
              ? "active"
              : "inactive"}
          onclick={() => selectStroke(stroke.id)}
        >
          <span class="stroke-bar" style="--bar-height: {stroke.px}px"></span>
        </button>
      {/each}
    </div>

    <div class="divider" aria-hidden="true"></div>

    <div class="group history-group" data-testid="history-group" aria-label="History">
      <button
        type="button"
        class="action"
        aria-label="Undo (Ctrl+Z)"
        title="Undo (Ctrl+Z)"
        data-testid="undo"
        disabled={!annotationStore.canUndo}
        onclick={runUndo}
      >
        <svg
          class="icon"
          viewBox="0 0 18 18"
          fill="none"
          stroke="currentColor"
          stroke-width="1.65"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d="M6.25 5.25L3.25 8.25L6.25 11.25" />
          <path d="M3.75 8.25H10.5C12.7 8.25 14.5 10.05 14.5 12.25V13" />
        </svg>
      </button>
      <button
        type="button"
        class="action"
        aria-label="Redo (Ctrl+Shift+Z)"
        title="Redo (Ctrl+Shift+Z)"
        data-testid="redo"
        disabled={!annotationStore.canRedo}
        onclick={runRedo}
      >
        <svg
          class="icon"
          viewBox="0 0 18 18"
          fill="none"
          stroke="currentColor"
          stroke-width="1.65"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d="M11.75 5.25L14.75 8.25L11.75 11.25" />
          <path d="M14.25 8.25H7.5C5.3 8.25 3.5 10.05 3.5 12.25V13" />
        </svg>
      </button>
    </div>
  </div>
{/if}

<style>
  .toolbar {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 5px 8px;
    max-width: 100%;
    background: rgba(24, 26, 33, 0.9);
    backdrop-filter: blur(16px);
    -webkit-backdrop-filter: blur(16px);
    color: #e6e9f2;
    border: 1px solid rgba(255, 255, 255, 0.11);
    border-radius: 11px;
    box-shadow:
      0 10px 30px rgba(0, 0, 0, 0.45),
      inset 0 1px 0 rgba(255, 255, 255, 0.08);
    font-family:
      "Segoe UI",
      system-ui,
      -apple-system,
      sans-serif;
    font-size: 0.8rem;
    user-select: none;
    box-sizing: border-box;
  }

  .toolbar.embedded {
    background: transparent;
    backdrop-filter: none;
    -webkit-backdrop-filter: none;
    border: none;
    border-radius: 0;
    box-shadow: none;
    padding: 0;
  }

  .group {
    display: inline-flex;
    flex-wrap: wrap;
    max-width: 100%;
    align-items: center;
    gap: 2px;
  }

  .color-group {
    gap: 6px;
    padding: 0 3px;
  }

  .divider {
    width: 1px;
    height: 18px;
    background: rgba(255, 255, 255, 0.12);
    margin: 0 2px;
    flex-shrink: 0;
  }

  .icon {
    width: 16px;
    height: 16px;
    display: block;
    flex-shrink: 0;
  }

  .tool,
  .stroke,
  .action {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 30px;
    padding: 0;
    background: transparent;
    border: 1px solid transparent;
    border-radius: 7px;
    color: rgba(235, 238, 247, 0.82);
    cursor: pointer;
    transition:
      background-color 110ms ease,
      border-color 110ms ease,
      color 110ms ease,
      transform 80ms ease;
  }

  .tool:hover:not(:disabled),
  .stroke:hover:not(:disabled),
  .action:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.09);
    color: #ffffff;
  }

  .tool:active:not(:disabled),
  .stroke:active:not(:disabled),
  .action:active:not(:disabled) {
    transform: scale(0.95);
  }

  .tool.active,
  .stroke.active {
    background: rgba(94, 98, 245, 0.94);
    border-color: rgba(215, 218, 255, 0.82);
    border-width: 1.5px;
    color: #ffffff;
    box-shadow:
      0 1px 6px rgba(0, 0, 0, 0.38),
      inset 0 1px 0 rgba(255, 255, 255, 0.28);
  }

  .tool:focus-visible,
  .stroke:focus-visible,
  .action:focus-visible,
  .swatch:focus-visible {
    outline: 2px solid #7fb3ff;
    outline-offset: 2px;
  }

  .action:disabled {
    opacity: 0.3;
    cursor: default;
  }

  .kbd {
    position: absolute;
    right: 2px;
    bottom: 1px;
    font-size: 0.52rem;
    font-weight: 600;
    line-height: 1;
    color: rgba(235, 238, 247, 0.45);
    pointer-events: none;
  }

  .tool:hover .kbd {
    color: rgba(255, 255, 255, 0.72);
  }

  .tool.active .kbd {
    color: rgba(255, 255, 255, 0.9);
  }

  .swatch {
    position: relative;
    width: 18px;
    height: 18px;
    border-radius: 50%;
    border: 1.5px solid rgba(255, 255, 255, 0.24);
    background: var(--swatch);
    cursor: pointer;
    padding: 0;
    box-shadow: inset 0 1px 2px rgba(0, 0, 0, 0.22);
    transition:
      transform 110ms ease,
      box-shadow 110ms ease,
      border-color 110ms ease;
  }

  .swatch:hover {
    transform: scale(1.12);
    border-color: rgba(255, 255, 255, 0.65);
  }

  .swatch.active {
    border-color: #181a21;
    box-shadow:
      0 0 0 2px #ffffff,
      0 2px 6px rgba(0, 0, 0, 0.4);
    transform: scale(1.08);
  }

  .swatch.indeterminate {
    border-style: dashed;
    border-color: rgba(255, 255, 255, 0.8);
    box-shadow: 0 0 0 1px rgba(94, 98, 245, 0.6);
  }

  .stroke {
    width: 28px;
  }

  .stroke.indeterminate {
    border-style: dashed;
    border-color: rgba(164, 168, 255, 0.7);
  }

  .stroke-bar {
    display: block;
    width: 15px;
    height: var(--bar-height);
    background: currentColor;
    border-radius: 999px;
  }

  .state-pill {
    font-size: 0.62rem;
    font-weight: 600;
    padding: 2px 6px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.08);
    border: 1px solid rgba(255, 255, 255, 0.16);
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: rgba(235, 238, 247, 0.85);
    margin-right: 2px;
  }

  .state-pill[data-state="mixed"] {
    background: rgba(246, 227, 59, 0.16);
    border-color: rgba(246, 227, 59, 0.48);
    color: #f6e33b;
  }

  .state-pill[data-state="selected"] {
    background: rgba(94, 98, 245, 0.22);
    border-color: rgba(139, 143, 255, 0.55);
    color: #d4d7ff;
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

  @media (max-width: 520px) {
    .divider {
      display: none;
    }
  }
</style>
