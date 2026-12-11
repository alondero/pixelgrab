<script lang="ts">
  import type { PreferencesStore } from "$lib/preferences/store.svelte";
  import type { HotkeyStore } from "$lib/hotkey/store.svelte";
  import SettingsPanel from "$lib/preferences/SettingsPanel.svelte";
  import HotkeyPanel from "$lib/hotkey/HotkeyPanel.svelte";

  let { preferences, hotkeys }: { preferences: PreferencesStore; hotkeys: HotkeyStore } = $props();
</script>

<div class="page" data-testid="settings-page">
  <header class="page-head">
    <h1>Settings</h1>
    <p class="page-sub">
      Choose where the shelf sits and how captures behave. Changes are saved as you make them.
    </p>
  </header>

  <div class="settings-grid" data-testid="settings-grid">
    <SettingsPanel store={preferences} />
    <HotkeyPanel store={hotkeys} />
  </div>
</div>

<style>
  .page {
    max-width: 940px;
    margin: 0 auto;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .page-head h1 {
    margin: 0;
    font-size: 1.3rem;
    font-weight: 700;
    letter-spacing: -0.02em;
  }
  .page-sub {
    margin: 3px 0 0;
    color: var(--pg-text-muted);
    font-size: 0.88rem;
  }
  .settings-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 16px;
    align-items: start;
  }
  @media (max-width: 940px) {
    .settings-grid {
      grid-template-columns: 1fr;
    }
  }
</style>
