<script lang="ts">
  import { onMount } from "svelte";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { requestCapture } from "$lib/ipc/commands";
  import type { CaptureMode, RevisionContext, SecondaryLaunchIntent } from "$lib/ipc/types";
  import SettingsPanel from "$lib/preferences/SettingsPanel.svelte";
  import HotkeyPanel from "$lib/hotkey/HotkeyPanel.svelte";
  import RevisionEditor from "$lib/revision/RevisionEditor.svelte";
  import RecentCaptures from "$lib/shelf/RecentCaptures.svelte";
  import { createPreferencesStore } from "$lib/preferences/store.svelte";
  import { createHotkeyStore } from "$lib/hotkey/store.svelte";

  let pendingError = $state<string | null>(null);
  let settingsOpen = $state(false);
  let capturing = $state(false);
  let revisionScene = $state<RevisionContext | null>(null);
  let revisionCloseRequest = $state(0);
  const preferences = createPreferencesStore();
  const hotkeys = createHotkeyStore();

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

  /// A chord as the user reads it on a Windows keyboard.
  function chordLabel(chord: string | null | undefined): string | null {
    if (!chord) return null;
    return chord
      .split("+")
      .map((part) => (part === "CommandOrControl" || part === "Control" ? "Ctrl" : part))
      .join("+");
  }
  // Only advertise a shortcut that will actually fire.
  let hotkeysLoaded = $state(false);
  const hotkeysLive = $derived(hotkeysLoaded && hotkeys.status.active && !hotkeys.status.paused);
  const regionHotkey = $derived(hotkeysLive ? chordLabel(hotkeys.value.regionCapture) : null);
  const fullScreenHotkey = $derived(
    hotkeysLive ? chordLabel(hotkeys.value.fullScreenCapture) : null,
  );

  onMount(() => {
    void hotkeys.refresh().then(() => (hotkeysLoaded = true));
    const subscriptions: Promise<UnlistenFn>[] = [
      listen("pixelgrab://request-capture", () => {
        void capture("region");
      }),
      listen<SecondaryLaunchIntent>("pixelgrab://secondary-launch", (event) => {
        if (event.payload.kind === "open_settings" && !revisionScene) settingsOpen = true;
        if (event.payload.kind === "record_region") void capture("region", "video");
      }),
      listen("pixelgrab://pause-hotkeys-toggled", () => {
        void hotkeys.togglePaused();
      }),
      listen<{ message: string }>("pixelgrab://commit-failed", (event) => {
        pendingError = event.payload.message;
      }),
      listen<RevisionContext>("pixelgrab://revision-opened", (event) => {
        settingsOpen = false;
        revisionScene = event.payload;
      }),
      listen("pixelgrab://revision-closed", () => {
        revisionScene = null;
      }),
      listen("pixelgrab://revision-close-requested", () => {
        revisionCloseRequest += 1;
      }),
      listen("pixelgrab://show-recent", () => {
        settingsOpen = false;
      }),
    ];
    void preferences.refresh();
    void hotkeys.refresh().then(() => (hotkeysLoaded = true));
    return () => {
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
  <main class="app">
    <header class="topbar">
      <div class="brand">
        <span class="logo" aria-hidden="true">P</span>
        <h1>PixelGrab</h1>
      </div>
      <button
        type="button"
        class="quiet"
        onclick={() => (settingsOpen = !settingsOpen)}
        data-testid="open-settings"
        aria-expanded={settingsOpen}
      >
        {settingsOpen ? "Back to screenshots" : "Settings"}
      </button>
    </header>
    {#if pendingError}<p class="error" role="alert">{pendingError}</p>{/if}
    {#if settingsOpen}
      <SettingsPanel store={preferences} />
      <HotkeyPanel store={hotkeys} />
    {:else}
      <section class="capture-bar" aria-label="Take a screenshot">
        <div>
          <h2>Capture. Drag. Keep working.</h2>
          <p>
            {#if regionHotkey}
              Press <kbd class="inline">{regionHotkey}</kbd> anywhere, drag, and release. It is copied
              and ready to paste.
            {:else}
              Select an area and release. It is copied and ready to paste.
            {/if}
          </p>
        </div>
        <div class="capture-actions">
          <button
            type="button"
            class="primary"
            onclick={() => capture("region")}
            disabled={capturing}
            >Capture area{#if regionHotkey}<kbd data-testid="region-hotkey">{regionHotkey}</kbd
              >{/if}</button
          >
          <button type="button" onclick={() => capture("full_screen")} disabled={capturing}
            >Full screen{#if fullScreenHotkey}<kbd data-testid="full-screen-hotkey"
                >{fullScreenHotkey}</kbd
              >{/if}</button
          >
          <button
            type="button"
            class="record"
            data-testid="record-area"
            onclick={() => capture("region", "video")}
            disabled={capturing}
            ><span class="rec-dot" aria-hidden="true"></span>Record video</button
          >
        </div>
        <p class="mode-tip" data-testid="video-tip">
          Every area capture starts with a <strong>Screenshot</strong> / <strong>Video</strong>
          switch at the top of the screen. Pick <strong>Video</strong> (or press
          <kbd class="inline">2</kbd>), drag an area, then press <strong>Record</strong>.
        </p>
      </section>
      <RecentCaptures onEdit={(context) => (revisionScene = context)} />
      <p class="tip">
        Need to mark it up first? Hold <kbd class="inline">Ctrl</kbd> as you release to add arrows, text,
        highlights, step numbers and blur before it is copied.
      </p>
    {/if}
  </main>
{/if}

<style>
  :global(body) {
    margin: 0;
    background: #f4f6fb;
    color: #20283b;
    font-family: "Segoe UI", system-ui, sans-serif;
  }
  :global(button) {
    font: inherit;
  }
  .app {
    padding: 24px;
    max-width: 1120px;
    margin: 0 auto;
  }
  .topbar,
  .brand {
    display: flex;
    align-items: center;
  }
  .topbar {
    justify-content: space-between;
    gap: 16px;
    margin-bottom: 28px;
  }
  .brand {
    gap: 10px;
  }
  h1 {
    margin: 0;
    font-size: 1.2rem;
    letter-spacing: -0.03em;
  }
  .logo {
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    color: white;
    font-weight: 700;
    background: #5952dc;
    border-radius: 9px;
  }
  h2 {
    margin: 0;
    font-size: 1.4rem;
    letter-spacing: -0.03em;
  }
  p {
    line-height: 1.5;
  }
  .capture-bar {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    gap: 16px;
    padding: 22px;
    margin-bottom: 28px;
    background: white;
    border: 1px solid #dee4ef;
    border-radius: 14px;
  }
  .capture-bar p {
    color: #626a7b;
    margin-bottom: 0;
  }
  .capture-actions {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }
  button {
    padding: 10px 14px;
    border: 1px solid #b9c3d5;
    border-radius: 8px;
    background: white;
    color: #252d41;
    cursor: pointer;
  }
  button.primary {
    background: #5952dc;
    color: white;
    border-color: #5952dc;
  }
  button.quiet {
    background: transparent;
  }
  button.record {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    border-color: #e3a3ac;
    color: #a3192c;
    font-weight: 600;
  }
  .rec-dot {
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: #d92f45;
  }
  .capture-bar .mode-tip {
    flex-basis: 100%;
    margin: 0;
    font-size: 0.85rem;
  }
  button:focus-visible {
    outline: 3px solid #477fe8;
    outline-offset: 3px;
  }
  button:disabled {
    opacity: 0.55;
    cursor: wait;
  }
  kbd {
    margin-left: 8px;
    padding: 1px 6px;
    border: 1px solid currentColor;
    border-radius: 5px;
    font: inherit;
    font-size: 0.78em;
    opacity: 0.8;
    white-space: nowrap;
  }
  kbd.inline {
    margin-left: 0;
  }
  .tip {
    color: #626a7b;
    font-size: 0.85rem;
  }
  .error {
    padding: 12px;
    border: 1px solid #e6a7b2;
    border-radius: 8px;
    color: #a51b36;
    background: #fff1f3;
  }
  .floating-error {
    position: fixed;
    left: 50%;
    top: 56px;
    transform: translateX(-50%);
    z-index: 60;
    margin: 0;
    padding: 8px 14px;
    border: 1px solid rgba(255, 108, 126, 0.45);
    border-radius: 999px;
    color: #ffd3d9;
    background: rgba(88, 22, 32, 0.94);
    backdrop-filter: blur(12px);
    font-size: 0.82rem;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.45);
  }
  @media (max-width: 420px) {
    .app {
      padding: 16px;
    }
    .capture-bar {
      padding: 16px;
    }
  }
</style>
