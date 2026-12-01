<script lang="ts">
  import { onMount } from "svelte";
  import type { ShelfQueueCard, ShelfQueueSnapshot } from "$lib/ipc/types";
  import ShelfCard from "./ShelfCard.svelte";
  import { createClockStore } from "./queue.svelte";
  import type { FeedbackEntry } from "./feedback.svelte";

  // The shelf queue. Renders up to four cards in a newest-first vertical stack with an
  // expandable "+N" overflow group for older captures. The component
  // subscribes to `nowMs` via `requestAnimationFrame` so each card's
  // countdown updates smoothly without a backend round-trip. The
  // optional `feedback` prop surfaces quick-action success / error
  // messages in an `aria-live="polite"` region.
  let {
    snapshot,
    feedback = null,
    showCountdown = true,
    onCopy = () => {},
    onSaveAs = () => {},
    onDismiss = () => {},
    onDismissAll,
    onHover = () => {},
    onUnhover = () => {},
    onTickExpired = () => {},
    onPin = () => {},
    onEdit = () => {},
    onDrag = () => {},
  }: {
    snapshot: ShelfQueueSnapshot | null;
    feedback?: FeedbackEntry | null;
    showCountdown?: boolean;
    onCopy?: (shelfId: string) => void;
    onSaveAs?: (shelfId: string) => void;
    onDismiss?: (shelfId: string) => void;
    onDismissAll?: () => void;
    onHover?: (shelfId: string) => void;
    onUnhover?: (shelfId: string) => void;
    onTickExpired?: () => void;
    onPin?: (shelfId: string) => void;
    onEdit?: (card: ShelfQueueCard) => void;
    onDrag?: (card: ShelfQueueCard) => void;
  } = $props();

  let clock = createClockStore();
  let overflowOpen = $state(false);

  // Detect cards that just expired locally so we can notify the
  // backend (the authoritative dismiss happens server-side via the
  // background ticker AND the rAF-driven IPC). The `reportedExpired`
  // set remembers which shelves we already reported so a card that
  // lingers in the DOM for one frame after expiry doesn't fire twice.
  let reportedExpired = $state(new Set<string>());
  let expiryPulse = $state(0);

  onMount(() => {
    const interval = window.setInterval(() => {
      expiryPulse += 1;
    }, 1_000);
    return () => window.clearInterval(interval);
  });

  // Browser performance.now() and Rust's process-monotonic clock have
  // different zero points. Anchor the visual clock to every authoritative
  // snapshot, then interpolate locally between backend events.
  $effect(() => {
    if (snapshot) clock.sync(snapshot.snapshotAtMs);
  });

  let allCards = $derived(snapshot ? snapshot.cards.concat(snapshot.overflow) : []);

  $effect(() => {
    void expiryPulse;
    if (!snapshot) return;
    const now = clock.readNowMs();
    const newly: string[] = [];
    for (const card of allCards) {
      const isPaused = card.timer.pausedAtElapsedMs !== undefined;
      const isExpired = !isPaused && now >= card.timer.deadlineAtElapsedMs;
      if (isExpired && !reportedExpired.has(card.shelfId)) {
        newly.push(card.shelfId);
      }
    }
    if (newly.length > 0) {
      const next = new Set(reportedExpired);
      for (const id of newly) next.add(id);
      reportedExpired = next;
      onTickExpired();
    }
    // Garbage-collect ids that are no longer in the queue so the set
    // does not grow unboundedly across many commits.
    if (reportedExpired.size > 0) {
      const live = new Set(allCards.map((c) => c.shelfId));
      if ([...reportedExpired].some((id) => !live.has(id))) {
        const next = new Set<string>();
        for (const id of reportedExpired) {
          if (live.has(id)) next.add(id);
        }
        reportedExpired = next;
      }
    }
  });

  // Stop the rAF clock loop when the queue empties so the shelf
  // window does not leak requestAnimationFrame handles between
  // sessions.
  $effect(() => {
    if (!snapshot || (snapshot.cards.length === 0 && snapshot.overflow.length === 0)) {
      clock.stop();
    } else {
      clock.start();
    }
  });

  let hasCards = $derived(
    !!snapshot && (snapshot.cards.length > 0 || snapshot.overflow.length > 0),
  );
  let overflowCount = $derived(snapshot?.overflow.length ?? 0);
  let totalCount = $derived(allCards.length);

  function dismissAll() {
    if (onDismissAll) {
      onDismissAll();
      return;
    }
    for (const card of allCards) onDismiss(card.shelfId);
  }
</script>

{#if snapshot && hasCards}
  <div
    class="queue"
    data-testid="shelf-queue"
    role="region"
    aria-label="Recent screenshot stickies"
  >
    <div class="dock-header" data-testid="shelf-dock-header">
      <div class="dock-title">
        <span class="dock-dot" aria-hidden="true"></span>
        <span>Stickies</span>
        <span class="dock-count">{totalCount}</span>
      </div>
      <button
        type="button"
        class="dock-clear"
        data-testid="shelf-clear-all"
        aria-label="Clear all stickies"
        onclick={dismissAll}
      >
        Clear
      </button>
    </div>
    {#each snapshot.cards as card (card.shelfId)}
      <ShelfCard
        compact
        {card}
        nowMs={clock.nowMs}
        {showCountdown}
        {onCopy}
        {onSaveAs}
        {onDismiss}
        {onHover}
        {onUnhover}
        {onPin}
        {onEdit}
        {onDrag}
      />
    {/each}
    {#if overflowCount > 0}
      <div class="overflow" data-testid="shelf-overflow">
        <button
          type="button"
          class="overflow-toggle"
          aria-expanded={overflowOpen}
          aria-label="Show {overflowCount} older capture{overflowCount === 1 ? '' : 's'}"
          onclick={() => (overflowOpen = !overflowOpen)}
        >
          +{overflowCount} older
        </button>
        {#if overflowOpen}
          <div
            class="overflow-panel"
            data-testid="shelf-overflow-panel"
            role="region"
            aria-label="Older captures"
          >
            {#each snapshot.overflow as card (card.shelfId)}
              <ShelfCard
                compact
                {card}
                nowMs={clock.nowMs}
                {showCountdown}
                {onCopy}
                {onSaveAs}
                {onDismiss}
                {onHover}
                {onUnhover}
                {onPin}
                {onEdit}
                {onDrag}
              />
            {/each}
          </div>
        {/if}
      </div>
    {/if}
  </div>
{/if}

<div
  class="status"
  data-testid="shelf-feedback"
  data-kind={feedback?.kind ?? ""}
  role="status"
  aria-live="polite"
  aria-atomic="true"
>
  {feedback?.text ?? ""}
</div>

<style>
  :global(html),
  :global(body),
  :global(#shelf) {
    width: 100%;
    height: 100%;
    margin: 0;
    overflow: hidden;
  }
  :global(body) {
    background: transparent;
  }
  .queue {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 8px;
    padding: 7px;
    background: rgba(18, 20, 26, 0.88);
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 14px;
    color: #fff;
    font-family: "Segoe UI", system-ui, sans-serif;
    height: 100%;
    box-sizing: border-box;
    backdrop-filter: blur(12px);
  }
  .dock-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: 24px;
    flex-shrink: 0;
    padding: 0 2px;
    user-select: none;
  }
  .dock-title {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: rgba(255, 255, 255, 0.88);
  }
  .dock-dot {
    width: 7px;
    height: 7px;
    border-radius: 999px;
    background: #5952dc;
    box-shadow: 0 0 6px rgba(124, 115, 255, 0.85);
  }
  .dock-count {
    font-size: 10px;
    font-weight: 600;
    padding: 1px 5px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.12);
    color: rgba(255, 255, 255, 0.84);
    font-variant-numeric: tabular-nums;
  }
  .dock-clear {
    background: transparent;
    border: 1px solid rgba(255, 255, 255, 0.16);
    border-radius: 5px;
    color: rgba(255, 255, 255, 0.78);
    font-size: 10px;
    padding: 2px 6px;
    cursor: pointer;
    font-family: inherit;
  }
  .dock-clear:hover,
  .dock-clear:focus-visible {
    background: rgba(255, 255, 255, 0.14);
    color: #fff;
    outline: 2px solid #4ea1ff;
    outline-offset: 1px;
  }
  .queue :global(.card) {
    flex-shrink: 0;
    width: 100%;
  }
  .overflow {
    position: relative;
    flex-shrink: 0;
  }
  .overflow-toggle {
    width: 100%;
    height: 32px;
    background: rgba(255, 255, 255, 0.08);
    border: 1px solid rgba(255, 255, 255, 0.16);
    border-radius: 8px;
    color: #fff;
    font-size: 12px;
    font-weight: 600;
    cursor: pointer;
    font-family: inherit;
  }
  .overflow-toggle:hover,
  .overflow-toggle:focus-visible {
    background: rgba(255, 255, 255, 0.16);
    outline: 2px solid #4ea1ff;
  }
  .overflow-panel {
    position: absolute;
    left: 0;
    bottom: 40px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    width: 100%;
    max-height: calc(100vh - 80px);
    overflow-y: auto;
    padding: 6px;
    border-radius: 10px;
    background: rgba(14, 16, 22, 0.96);
    z-index: 3;
    scrollbar-width: thin;
    box-sizing: border-box;
    border: 1px solid rgba(255, 255, 255, 0.2);
  }
  .status {
    position: absolute;
    left: 8px;
    right: 8px;
    bottom: 8px;
    padding: 4px 8px;
    border-radius: 6px;
    font-size: 11px;
    font-family: "Segoe UI", system-ui, sans-serif;
    text-align: center;
    color: #fff;
    background: rgba(18, 20, 28, 0.94);
    border: 1px solid rgba(255, 255, 255, 0.2);
    opacity: 0.96;
    pointer-events: none;
    z-index: 5;
  }
  .status:empty {
    display: none;
  }
  .status[data-kind="success"] {
    border-color: rgba(120, 220, 140, 0.7);
  }
  .status[data-kind="error"] {
    border-color: rgba(255, 122, 122, 0.75);
    color: #ff9c9c;
  }
  .status[data-kind="info"] {
    border-color: rgba(78, 161, 255, 0.7);
  }
</style>
