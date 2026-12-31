<script lang="ts">
  import { onMount } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { cancelRevision, getActiveRevision, requestCapture } from "$lib/ipc/commands";
  import type { CaptureMode, RevisionContext, SecondaryLaunchIntent } from "$lib/ipc/types";
  import SettingsPage from "$lib/settings/SettingsPage.svelte";
  import RevisionEditor from "$lib/revision/RevisionEditor.svelte";
  import RecentCaptures from "$lib/shelf/RecentCaptures.svelte";
  import { createPreferencesStore } from "$lib/preferences/store.svelte";
  import { createHotkeyStore, displayChord } from "$lib/hotkey/store.svelte";

  type View = "captures" | "settings";

  let pendingError = $state<string | null>(null);
  let view = $state<View>("captures");
  let capturing = $state(false);
  let revisionScene = $state<RevisionContext | null>(null);
  let revisionCloseRequest = $state(0);
  const preferences = createPreferencesStore();
  const hotkeys = createHotkeyStore();
  const RESTORE_RETRY_DELAYS_MS = [100, 400];
  let restoreTimer: ReturnType<typeof setTimeout> | null = null;
  let restoreGeneration = 0;

  async function capture(intent: "region" | "full_screen", mode: CaptureMode = "image") {
    if (capturing || revisionScene) return;
    capturing = true;
    pendingError = null;
    try {
      const response = await requestCapture({ intent, mode });
      if (response.status === "err") pendingError = response.error.message;
    } catch {
      pendingError = "Capture failed. Please try again.";
    } finally {
      capturing = false;
    }
  }

  let hotkeysLoaded = $state(false);
  const hotkeysLive = $derived(hotkeysLoaded && hotkeys.status.active && !hotkeys.status.paused);
  const regionHotkey = $derived(hotkeysLive ? displayChord(hotkeys.value.regionCapture) : null);
  const fullScreenHotkey = $derived(
    hotkeysLive ? displayChord(hotkeys.value.fullScreenCapture) : null,
  );

  function selectView(next: View) {
    if (view === "settings" && next !== "settings") {
      void preferences.commitPreferences();
    }
    view = next;
  }

  function clearRestoreRetry() {
    if (restoreTimer) {
      clearTimeout(restoreTimer);
      restoreTimer = null;
    }
  }

  function scheduleRestoreRetry(attempt: number, generation: number) {
    const delay = RESTORE_RETRY_DELAYS_MS[attempt];
    if (delay === undefined || generation !== restoreGeneration) return;
    restoreTimer = setTimeout(() => {
      restoreTimer = null;
      void restoreActiveRevision(attempt + 1);
    }, delay);
  }

  async function restoreActiveRevision(attempt = 0) {
    if (revisionScene) return;
    const generation = ++restoreGeneration;
    clearRestoreRetry();
    try {
      const response = await getActiveRevision();
      if (generation !== restoreGeneration) return;
      if (response.status === "ok") {
        if (response.data && !revisionScene) revisionScene = response.data;
        return;
      }
    } catch {
      scheduleRestoreRetry(attempt, generation);
      return;
    }
    scheduleRestoreRetry(attempt, generation);
  }

  async function dismissActiveRevision(shelfId: string) {
    restoreGeneration += 1;
    clearRestoreRetry();
    try {
      const response = await cancelRevision({ shelfId });
      if (response.status === "err") {
        pendingError = "Could not close the open edit. Please try again.";
      }
    } catch {
      pendingError = "Could not close the open edit. Please try again.";
    }
  }

  onMount(() => {
    void hotkeys.refresh().then(() => (hotkeysLoaded = true));
    const subscriptions: Promise<UnlistenFn>[] = [
      listen("pixelgrab://request-capture", () => {
        void capture("region");
      }),
      listen<SecondaryLaunchIntent>("pixelgrab://secondary-launch", (event) => {
        if (event.payload.kind === "open_settings" && !revisionScene) selectView("settings");
        if (event.payload.kind === "record_region") void capture("region", "video");
      }),
      listen("pixelgrab://pause-hotkeys-toggled", () => {
        void hotkeys.togglePaused();
      }),
      listen<{ message: string }>("pixelgrab://commit-failed", (event) => {
        pendingError = event.payload.message;
      }),
      listen<RevisionContext>("pixelgrab://revision-opened", (event) => {
        selectView("captures");
        if (revisionScene?.shelfId !== event.payload.shelfId) revisionScene = event.payload;
      }),
      listen("pixelgrab://revision-closed", () => {
        revisionScene = null;
      }),
      listen<string | null>("pixelgrab://revision-close-requested", (event) => {
        if (revisionScene) revisionCloseRequest += 1;
        else if (event.payload) void dismissActiveRevision(event.payload);
        else void restoreActiveRevision();
      }),
      listen("pixelgrab://companion-revealed", () => {
        if (!revisionScene) void restoreActiveRevision();
      }),
      listen("pixelgrab://show-recent", () => {
        selectView("captures");
      }),
    ];
    void Promise.allSettled(subscriptions).then(() => restoreActiveRevision());
    void preferences.refresh();
    return () => {
      restoreGeneration += 1;
      clearRestoreRetry();
      for (const subscription of subscriptions) void subscription.then((fn) => fn());
    };
  });
</script>

{#if revisionScene}
  {#key revisionScene.shelfId}
    <RevisionEditor
      scene={revisionScene}
      closeRequest={revisionCloseRequest}
      onClosed={() => (revisionScene = null)}
    />
  {/key}
  {#if pendingError}
    <p class="floating-error" role="alert">{pendingError}</p>
  {/if}
{:else}
  <div class="shell">
    <nav class="rail" aria-label="Sections">
      <div class="brand">
        <span class="logo" aria-hidden="true">P</span>
        <span class="wordmark">PixelGrab</span>
      </div>
      <ul class="nav-list">
        <li>
          <button
            type="button"
            class="nav-item"
            data-testid="nav-captures"
            aria-current={view === "captures" ? "page" : undefined}
            onclick={() => selectView("captures")}
          >
            <svg
              class="nav-icon"
              viewBox="0 0 20 20"
              aria-hidden="true"
              fill="none"
              stroke="currentColor"
              stroke-width="1.5"
              stroke-linecap="round"
              stroke-linejoin="round"
            >
              <rect x="2.5" y="3.5" width="15" height="13" rx="2.5"></rect>
              <path d="M2.5 12.5 7 8l3.5 3.5L13 9l4.5 4.5"></path>
              <circle cx="13.4" cy="7.4" r="1.1"></circle>
            </svg>
            <span>Captures</span>
          </button>
        </li>
        <li>
          <button
            type="button"
            class="nav-item"
            data-testid="open-settings"
            aria-current={view === "settings" ? "page" : undefined}
            onclick={() => selectView("settings")}
          >
            <svg
              class="nav-icon"
              viewBox="0 0 20 20"
              aria-hidden="true"
              fill="none"
              stroke="currentColor"
              stroke-width="1.5"
              stroke-linecap="round"
              stroke-linejoin="round"
            >
              <path d="M3 6.5h3M10 6.5h7M3 13.5h7M14 13.5h3"></path>
              <circle cx="8" cy="6.5" r="2"></circle>
              <circle cx="12" cy="13.5" r="2"></circle>
            </svg>
            <span>Settings</span>
          </button>
        </li>
      </ul>
    </nav>

    <main class="content">
      {#if pendingError}
        <p class="error" role="alert">{pendingError}</p>
      {/if}
      {#if view === "settings"}
        <SettingsPage {preferences} {hotkeys} />
      {:else}
        <div class="page">
          <header class="page-head">
            <h1>Captures</h1>
            <p class="page-sub">
              {#if regionHotkey}
                Press <kbd>{regionHotkey}</kbd> anywhere, drag, and release. It is copied and ready to
                paste.
              {:else}
                Select an area and release. It is copied and ready to paste.
              {/if}
            </p>
          </header>

          <section class="capture-bar" aria-label="Take a screenshot">
            <div class="capture-actions">
              <button
                type="button"
                class="pg-button pg-button-primary"
                onclick={() => capture("region")}
                disabled={capturing}
                >Capture area{#if regionHotkey}<kbd data-testid="region-hotkey">{regionHotkey}</kbd
                  >{/if}</button
              >
              <button
                type="button"
                class="pg-button"
                onclick={() => capture("full_screen")}
                disabled={capturing}
                >Full screen{#if fullScreenHotkey}<kbd data-testid="full-screen-hotkey"
                    >{fullScreenHotkey}</kbd
                  >{/if}</button
              >
              <button
                type="button"
                class="pg-button pg-button-record"
                data-testid="record-area"
                onclick={() => capture("region", "video")}
                disabled={capturing}
                ><span class="rec-dot" aria-hidden="true"></span>Record video</button
              >
            </div>
            <p class="mode-tip" data-testid="video-tip">
              Every area capture starts with a <strong>Screenshot</strong> / <strong>Video</strong>
              switch at the top of the screen. Pick <strong>Video</strong> (or press
              <kbd>2</kbd>), drag an area, then press <strong>Record</strong>.
            </p>
          </section>

          <RecentCaptures
            onEdit={(context) => {
              if (revisionScene?.shelfId !== context.shelfId) revisionScene = context;
            }}
          />
          <p class="tip">
            Need to mark it up first? Hold <kbd>Ctrl</kbd> as you release to add arrows, text, highlights,
            step numbers and blur before it is copied.
          </p>
        </div>
      {/if}
    </main>
  </div>
{/if}

<style>
  .shell {
    display: flex;
    height: 100vh;
    overflow: hidden;
  }
  .rail {
    flex: 0 0 168px;
    width: 168px;
    display: flex;
    flex-direction: column;
    gap: 20px;
    padding: 18px 12px;
    background: var(--pg-bg-rail);
    border-right: 1px solid var(--pg-border);
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 0 6px;
    overflow: hidden;
  }
  .logo {
    display: grid;
    place-items: center;
    width: 1.625rem;
    height: 1.625rem;
    border-radius: 0.5rem;
    background: var(--pg-accent);
    color: var(--pg-accent-contrast);
    font-size: 0.82rem;
    font-weight: 700;
  }
  .wordmark {
    min-width: 0;
    font-weight: 650;
    letter-spacing: -0.01em;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .nav-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 2px;
  }
  .nav-item {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 8px 10px;
    border: 0;
    border-radius: var(--pg-radius-sm);
    background: transparent;
    color: var(--pg-text-muted);
    font-size: 0.9rem;
    font-weight: 500;
    text-align: left;
    cursor: pointer;
    transition:
      background 120ms ease,
      color 120ms ease;
  }
  .nav-item:hover {
    background: var(--pg-bg-hover);
    color: var(--pg-text);
  }
  .nav-item[aria-current="page"] {
    background: var(--pg-accent-soft);
    color: var(--pg-accent);
    font-weight: 600;
  }
  .nav-icon {
    flex: 0 0 auto;
    width: 18px;
    height: 18px;
  }
  .content {
    flex: 1 1 auto;
    min-width: 0;
    overflow-y: auto;
    padding: 18px 24px 20px;
  }
  .error {
    max-width: 940px;
    margin: 0 auto 16px;
    padding: 10px 14px;
    border: 1px solid var(--pg-danger-border);
    border-radius: var(--pg-radius-sm);
    color: var(--pg-danger);
    background: var(--pg-danger-bg);
    font-size: 0.88rem;
  }
  .capture-bar {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 18px 20px;
    background: var(--pg-bg-surface);
    border: 1px solid var(--pg-border);
    border-radius: var(--pg-radius-lg);
    box-shadow: var(--pg-shadow-card);
  }
  .capture-actions {
    display: flex;
    gap: 10px;
    flex-wrap: wrap;
  }
  .capture-actions kbd {
    margin-left: 2px;
  }
  .pg-button-record {
    color: var(--pg-danger);
    border-color: var(--pg-danger-border);
  }
  .rec-dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    background: var(--pg-danger);
  }
  .mode-tip {
    margin: 0;
    color: var(--pg-text-muted);
    font-size: 0.83rem;
  }
  .tip {
    margin: 0;
    color: var(--pg-text-muted);
    font-size: 0.83rem;
  }
  .tip kbd {
    margin: 0 2px;
  }
  .floating-error {
    position: fixed;
    left: 50%;
    top: 56px;
    transform: translateX(-50%);
    z-index: 60;
    margin: 0;
    padding: 8px 14px;
    border: 1px solid var(--pg-danger-border);
    border-radius: 999px;
    color: var(--pg-danger);
    background: var(--pg-danger-bg);
    box-shadow: var(--pg-shadow-pop);
    font-size: 0.82rem;
  }
</style>
