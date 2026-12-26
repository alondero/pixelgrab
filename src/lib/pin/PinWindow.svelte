<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import { convertFileSrc } from "@tauri-apps/api/core";

  import { PIN_LIMITS, type PinViewModel } from "./types";
  import { pinStore } from "./pinStore.svelte";

  let { view }: { view: PinViewModel } = $props();

  let dragState: {
    pointerId: number;
    startX: number;
    startY: number;
    sentX: number;
    sentY: number;
  } | null = null;
  let contextMenuOpen = $state(false);
  let contextMenuX = $state(0);
  let contextMenuY = $state(0);
  let containerEl: HTMLDivElement | null = null;

  let opacityPct = $derived(Math.round(view.transform.opacity * 100));
  let assetUrl = $derived(view.source.pngPath ? convertFileSrc(view.source.pngPath) : "");

  function onPointerDown(event: PointerEvent) {
    if (event.button !== 0) return;
    if (event.target instanceof Element && event.target.closest("button, [role='menu']")) return;
    event.preventDefault();
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
    dragState = {
      pointerId: event.pointerId,
      startX: event.screenX,
      startY: event.screenY,
      sentX: 0,
      sentY: 0,
    };
  }

  function onPointerMove(event: PointerEvent) {
    if (!dragState || dragState.pointerId !== event.pointerId) return;
    const totalX = Math.round((event.screenX - dragState.startX) * window.devicePixelRatio);
    const totalY = Math.round((event.screenY - dragState.startY) * window.devicePixelRatio);
    const dx = totalX - dragState.sentX;
    const dy = totalY - dragState.sentY;
    if (dx === 0 && dy === 0) return;
    dragState.sentX = totalX;
    dragState.sentY = totalY;
    pinStore.applyCommand(view.id, { kind: "drag", dx, dy });
  }

  function onPointerUp(event: PointerEvent) {
    if (!dragState || dragState.pointerId !== event.pointerId) return;
    dragState = null;
    (event.currentTarget as HTMLElement).releasePointerCapture(event.pointerId);
  }

  function onDoubleClick() {
    pinStore.runAction(view.id, "close");
  }

  function onWheel(event: WheelEvent) {
    if (event.ctrlKey) {
      const step = event.deltaY < 0 ? 0.05 : -0.05;
      const next = clamp(
        view.transform.opacity + step,
        PIN_LIMITS.minOpacity,
        PIN_LIMITS.maxOpacity,
      );
      pinStore.applyCommand(view.id, { kind: "setOpacity", opacity: next });
    } else {
      const factor = event.deltaY < 0 ? 1.1 : 1 / 1.1;
      const rect = containerEl?.getBoundingClientRect();
      const cursorX = rect ? (event.clientX - rect.left) * window.devicePixelRatio : 0;
      const cursorY = rect ? (event.clientY - rect.top) * window.devicePixelRatio : 0;
      pinStore.applyCommand(view.id, {
        kind: "zoom",
        factor,
        cursorX,
        cursorY,
      });
    }
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.key === "Escape") {
      pinStore.runAction(view.id, "close");
    }
  }

  function onContextMenu(event: MouseEvent) {
    event.preventDefault();
    contextMenuX = event.clientX;
    contextMenuY = event.clientY;
    contextMenuOpen = true;
  }

  function closeContextMenu() {
    contextMenuOpen = false;
  }

  async function pickAction(action: "copy" | "save_as" | "reset" | "close") {
    closeContextMenu();
    await pinStore.runAction(view.id, action);
  }

  onMount(() => {
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("click", closeContextMenu);
  });

  onDestroy(() => {
    window.removeEventListener("keydown", onKeyDown);
    window.removeEventListener("click", closeContextMenu);
  });

  function clamp(value: number, min: number, max: number): number {
    if (!Number.isFinite(value)) return min;
    return Math.min(max, Math.max(min, value));
  }
</script>

<svelte:window onwheel={onWheel} />

<div
  bind:this={containerEl}
  class="pin-window"
  style="
    opacity: {view.transform.opacity};
  "
  onpointerdown={onPointerDown}
  onpointermove={onPointerMove}
  onpointerup={onPointerUp}
  onpointercancel={onPointerUp}
  ondblclick={onDoubleClick}
  oncontextmenu={onContextMenu}
  role="img"
  aria-label="Pinned capture; zoom {Math.round(view.transform.zoom * 100)}%; opacity {opacityPct}%"
>
  <img class="pin-image" src={assetUrl} alt="" draggable="false" />
  <button
    type="button"
    class="pin-close"
    aria-label="Close pin"
    onclick={(event) => {
      event.stopPropagation();
      pinStore.runAction(view.id, "close");
    }}
  >
    ×
  </button>
  {#if contextMenuOpen}
    <div
      class="pin-context-menu"
      style="left: {contextMenuX}px; top: {contextMenuY}px;"
      role="menu"
    >
      <button type="button" role="menuitem" onclick={() => pickAction("copy")}>Copy</button>
      <button type="button" role="menuitem" onclick={() => pickAction("save_as")}>Save As…</button>
      <button type="button" role="menuitem" onclick={() => pickAction("reset")}>Reset 100%</button>
      <button type="button" role="menuitem" onclick={() => pickAction("close")}>Close</button>
    </div>
  {/if}
</div>

<style>
  .pin-window {
    position: absolute;
    inset: 0;
    box-sizing: border-box;
    border: 1px solid rgba(0, 0, 0, 0.4);
    background: rgba(0, 0, 0, 0.02);
    box-shadow: 0 6px 12px rgba(0, 0, 0, 0.25);
    overflow: hidden;
    user-select: none;
    touch-action: none;
  }
  .pin-window:focus {
    outline: 2px solid #2b8cff;
    outline-offset: 2px;
  }
  .pin-image {
    width: 100%;
    height: 100%;
    display: block;
    pointer-events: none;
  }
  .pin-close {
    position: absolute;
    top: 4px;
    right: 4px;
    width: 22px;
    height: 22px;
    border: none;
    background: rgba(0, 0, 0, 0.55);
    color: white;
    border-radius: 11px;
    font-size: 16px;
    line-height: 1;
    cursor: pointer;
  }
  .pin-close:hover {
    background: rgba(0, 0, 0, 0.75);
  }
  .pin-context-menu {
    position: fixed;
    background: rgba(28, 28, 28, 0.95);
    color: white;
    border-radius: 4px;
    padding: 4px 0;
    min-width: 140px;
    z-index: 1000;
  }
  .pin-context-menu button {
    display: block;
    width: 100%;
    background: transparent;
    color: inherit;
    border: none;
    text-align: left;
    padding: 6px 12px;
    cursor: pointer;
    font: inherit;
  }
  .pin-context-menu button:hover {
    background: rgba(255, 255, 255, 0.1);
  }
</style>
