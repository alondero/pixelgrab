<script lang="ts">
  import { onDestroy } from "svelte";
  import {
    canonicaliseChord,
    displayChord,
    HOTKEY_ACTIONS,
    HOTKEY_LABELS,
    actionBinding,
    type HotkeyAction,
    type HotkeyStore,
  } from "./store.svelte";

  let { store }: { store: HotkeyStore } = $props();

  let bindings = $derived(store.value);
  let status = $derived(store.status);

  let capturing = $state<HotkeyAction | null>(null);

  let preview = $state<string | null>(null);
  let awaitingConfirmation = false;

  let onKeyDown: ((event: KeyboardEvent) => void) | null = null;
  let onKeyUp: ((event: KeyboardEvent) => void) | null = null;

  const statusText = $derived(
    status.active
      ? "Running. The shortcuts work anywhere on the desktop."
      : status.paused
        ? "Paused. The shortcuts do nothing until you resume them."
        : "Not registered. Rebind a shortcut below to reactivate them.",
  );

  onDestroy(detachListeners);

  function beginCapture(action: HotkeyAction) {
    detachListeners();
    capturing = action;
    preview = null;
    awaitingConfirmation = false;
    onKeyDown = (event: KeyboardEvent) => {
      event.preventDefault();
      if (event.key === "Escape") {
        cancelCapture();
        return;
      }
      const confirmationKey = event.key === "Enter" || event.key === " ";
      const modified = event.ctrlKey || event.metaKey || event.altKey || event.shiftKey;
      if (awaitingConfirmation && confirmationKey && !modified) {
        void acceptPreview();
        return;
      }
      const chord = chordFromEvent(event);
      if (chord) {
        preview = chord;
        awaitingConfirmation = false;
      }
    };
    onKeyUp = (event: KeyboardEvent) => {
      if (preview && !isModifierKey(event.key)) {
        awaitingConfirmation = true;
      }
    };
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
  }

  function cancelCapture() {
    capturing = null;
    preview = null;
    awaitingConfirmation = false;
    detachListeners();
  }

  function isModifierKey(key: string): boolean {
    return key === "Control" || key === "Shift" || key === "Alt" || key === "Meta";
  }

  function detachListeners() {
    if (onKeyDown) window.removeEventListener("keydown", onKeyDown);
    if (onKeyUp) window.removeEventListener("keyup", onKeyUp);
    onKeyDown = null;
    onKeyUp = null;
  }

  function chordFromEvent(event: KeyboardEvent): string | null {
    const parts: string[] = [];
    if (event.ctrlKey) parts.push("Control");
    if (event.metaKey) parts.push("Meta");
    if (event.altKey) parts.push("Alt");
    if (event.shiftKey) parts.push("Shift");
    parts.push(event.key === " " ? "SPACE" : event.key.toUpperCase());
    return canonicaliseChord(parts);
  }

  async function acceptPreview() {
    if (capturing === null || preview === null) return;
    const action = capturing;
    const next = preview;
    cancelCapture();
    await store.setBinding(action, next);
  }

  function clearBinding(action: HotkeyAction) {
    void store.setBinding(action, null);
  }

  function labelFor(action: HotkeyAction): string {
    return HOTKEY_LABELS[action];
  }

  function bindingLabel(action: HotkeyAction): string {
    const value = actionBinding(bindings, action);
    return displayChord(value) ?? "unbound";
  }
</script>

<div class="contents" data-testid="hotkey-settings-panel">
  <section class="pg-card" aria-labelledby="hotkeys-heading">
    <h2 class="pg-card-header" id="hotkeys-heading">Hotkeys</h2>

    {#if status.conflictingAction}
      <p class="pg-alert" data-testid="hotkey-conflict">
        Registration failed for {HOTKEY_LABELS[status.conflictingAction as HotkeyAction] ??
          status.conflictingAction}.
        {store.error ?? "Try a different shortcut."}
      </p>
    {:else if status.lastError}
      <p class="pg-alert" data-testid="hotkey-error">{status.lastError}</p>
    {:else if store.error}
      <p class="pg-alert" data-testid="hotkey-error">{store.error}</p>
    {/if}

    <div class="pg-row">
      <div class="pg-row-text">
        <label class="pg-row-label" for="hotkey-pause">Pause global hotkeys</label>
        <p class="pg-row-hint" data-testid="hotkey-status">{statusText}</p>
      </div>
      <div class="pg-row-control">
        <input
          id="hotkey-pause"
          type="checkbox"
          checked={bindings.paused ?? false}
          data-testid="hotkey-pause-toggle"
          onchange={() => store.togglePaused()}
        />
      </div>
    </div>

    <div class="pg-row pg-row-stacked">
      <ul class="bindings">
        {#each HOTKEY_ACTIONS as action (action)}
          <li class="binding">
            <span class="binding-label">{labelFor(action)}</span>
            <code class="binding-chord" data-testid={`hotkey-binding-${action}`}>
              {bindingLabel(action)}
            </code>
            <div class="binding-actions">
              <button
                type="button"
                class="pg-button"
                data-testid={`hotkey-rebind-${action}`}
                onclick={() => beginCapture(action)}
              >
                Rebind
              </button>
              <button
                type="button"
                class="pg-button pg-button-quiet"
                data-testid={`hotkey-clear-${action}`}
                onclick={() => clearBinding(action)}
              >
                Clear
              </button>
            </div>
          </li>
        {/each}
      </ul>
      <p class="card-note">Choose Rebind, press the new combination, then confirm with Enter.</p>
    </div>
  </section>

  {#if capturing}
    <div class="capture-overlay" role="dialog" aria-modal="true" aria-label="Rebind hotkey">
      <div class="capture-card">
        <p>
          Press the new chord for <strong>{labelFor(capturing)}</strong>. Press Enter or Space to
          confirm, Escape to cancel.
        </p>
        <code class="preview" data-testid="hotkey-preview"
          >{displayChord(preview) ?? "Listening…"}</code
        >
        <div class="capture-actions">
          <button
            type="button"
            class="pg-button pg-button-primary"
            data-testid="hotkey-confirm"
            onclick={acceptPreview}
          >
            Save
          </button>
          <button
            type="button"
            class="pg-button"
            data-testid="hotkey-cancel"
            onclick={cancelCapture}
          >
            Cancel
          </button>
        </div>
      </div>
    </div>
  {/if}
</div>

<style>
  .contents {
    display: contents;
  }
  .bindings {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 8px;
  }
  .binding {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 9px;
    border: 1px solid var(--pg-border);
    border-radius: var(--pg-radius-sm);
    background: var(--pg-bg-sunken);
  }
  .binding-label {
    flex: 1 1 auto;
    min-width: 0;
    font-weight: 600;
    font-size: 0.86rem;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .binding-chord {
    flex: 0 0 auto;
    font-family: var(--pg-font-mono);
    font-size: 0.72rem;
    padding: 2px 6px;
    border: 1px solid var(--pg-border-strong);
    border-radius: 5px;
    background: var(--pg-bg-surface);
    color: var(--pg-text-muted);
  }
  .binding-actions {
    flex: 0 0 auto;
    display: flex;
    gap: 4px;
  }
  .binding-actions .pg-button {
    padding: 4px 9px;
    font-size: 0.8rem;
  }
  .card-note {
    margin: 0;
    color: var(--pg-text-muted);
    font-size: 0.78rem;
  }
  .capture-overlay {
    position: fixed;
    inset: 0;
    z-index: 100;
    display: grid;
    place-items: center;
    background: rgba(12, 14, 22, 0.45);
  }
  .capture-card {
    width: min(420px, 90%);
    display: grid;
    gap: 14px;
    padding: 22px;
    border-radius: var(--pg-radius-lg);
    background: var(--pg-bg-surface);
    border: 1px solid var(--pg-border);
    box-shadow: var(--pg-shadow-pop);
  }
  .capture-card p {
    margin: 0;
  }
  .preview {
    display: block;
    padding: 12px;
    border-radius: var(--pg-radius-sm);
    background: var(--pg-bg-sunken);
    border: 1px solid var(--pg-border);
    font-family: var(--pg-font-mono);
    text-align: center;
  }
  .capture-actions {
    display: flex;
    gap: 8px;
    justify-content: flex-end;
  }
</style>
