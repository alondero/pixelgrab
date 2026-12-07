<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import {
    cancelRegionRecording,
    getRegionRecordingStatus,
    pauseRegionRecording,
    resumeRegionRecording,
    stopRegionRecording,
  } from "$lib/ipc/commands";
  import type { RecordingStatus } from "$lib/ipc/types";

  let status = $state<RecordingStatus | null>(null);
  let error = $state<string | null>(null);
  /// Set when the recording ended without producing a video. The backend
  /// leaves this window open so the failure is seen, not silently lost.
  let failure = $state<string | null>(null);
  let busy = $state(false);
  /// Brief non-error notice from the backend, such as a capture refused
  /// while this recording runs. Mirrors `RECORDING_NOTICE_EVENT` in
  /// src-tauri/src/recording/hud.rs.
  let notice = $state<string | null>(null);
  let noticeTimer: ReturnType<typeof setTimeout> | undefined;
  const NOTICE_EVENT = "pixelgrab://recording-notice";
  const NOTICE_MS = 4_000;

  function showNotice(text: string) {
    notice = text;
    clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => (notice = null), NOTICE_MS);
  }

  const paused = $derived(status?.state === "paused");
  const elapsed = $derived(formatDuration(status?.durationMs ?? 0));

  function formatDuration(ms: number): string {
    const total = Math.max(0, Math.floor(ms / 1000));
    const minutes = Math.floor(total / 60);
    const seconds = total % 60;
    return minutes + ":" + String(seconds).padStart(2, "0");
  }

  /// Poll the backend for the live recording state. The backend owns the
  /// elapsed time, so the HUD never keeps a clock of its own.
  async function refresh() {
    if (failure !== null) return;
    const response = await getRegionRecordingStatus();
    if (response.status !== "ok") return;
    if (!response.data) {
      // The recording is over. The backend closes this window, but the
      // close can race the poll, so close it again here.
      if (!busy) await closeWindow();
      return;
    }
    status = response.data;
    // The recorder stopped on its own (a capture or encoder failure):
    // collect the outcome so the reason is shown.
    if (response.data.state === "stopped" && !busy) await stop();
  }

  async function closeWindow() {
    try {
      await getCurrentWindow().close();
    } catch {
      // The window may already be closed.
    }
  }

  async function togglePause() {
    if (busy) return;
    busy = true;
    error = null;
    const response = paused ? await resumeRegionRecording() : await pauseRegionRecording();
    if (response.status === "err") error = response.error.message;
    else status = response.data;
    busy = false;
  }

  async function stop() {
    if (busy) return;
    busy = true;
    error = null;
    const response = await stopRegionRecording();
    if (response.status === "err") failure = response.error.message;
    busy = false;
  }

  async function cancel() {
    if (busy) return;
    busy = true;
    error = null;
    const response = await cancelRegionRecording();
    if (response.status === "err") error = response.error.message;
    busy = false;
  }

  onMount(() => {
    void refresh();
    const timer = window.setInterval(() => void refresh(), 250);
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<string>(NOTICE_EVENT, (event) => showNotice(event.payload)).then((stop) => {
      if (disposed) stop();
      else unlisten = stop;
    });
    return () => {
      disposed = true;
      window.clearInterval(timer);
      clearTimeout(noticeTimer);
      unlisten?.();
    };
  });
</script>

{#if failure !== null}
  <section class="hud" aria-label="Recording controls">
    <span class="dot failed" aria-hidden="true"></span>
    <p class="failed-text" role="alert" data-testid="recording-failed" title={failure}>
      Recording failed
    </p>
    <button type="button" data-testid="recording-close" onclick={closeWindow}>Close</button>
  </section>
{:else}
  <section class="hud" data-testid="recording-hud" aria-label="Recording controls">
    <span class="dot" class:paused aria-hidden="true"></span>
    {#if notice}
      <p class="notice" role="status" data-testid="recording-notice">{notice}</p>
    {:else}
      <span class="state" data-testid="recording-state">{paused ? "PAUSED" : "REC"}</span>
      <span class="time" data-testid="recording-time">{elapsed}</span>
    {/if}
    <button type="button" data-testid="recording-pause" onclick={togglePause} disabled={busy}>
      {paused ? "Resume" : "Pause"}
    </button>
    <button type="button" class="stop" data-testid="recording-stop" onclick={stop} disabled={busy}>
      Stop
    </button>
    <button
      type="button"
      class="cancel"
      data-testid="recording-cancel"
      aria-label="Cancel recording"
      title="Cancel recording"
      onclick={cancel}
      disabled={busy}
    >
      ✕
    </button>
  </section>
  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}
{/if}

<style>
  :global(body) {
    margin: 0;
    background: transparent;
    color: #f4f6fb;
    font-family: "Segoe UI", system-ui, sans-serif;
    overflow: hidden;
  }
  :global(button) {
    font: inherit;
  }
  .hud {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 100vh;
    box-sizing: border-box;
    padding: 0 14px;
    border-radius: 12px;
    background: rgba(24, 26, 33, 0.92);
    backdrop-filter: blur(14px);
    -webkit-backdrop-filter: blur(14px);
    border: 1px solid rgba(255, 255, 255, 0.12);
    box-shadow: 0 10px 30px rgba(0, 0, 0, 0.45);
  }
  .dot {
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: #ff5f6d;
    flex: none;
  }
  .dot.paused {
    background: #f4b740;
  }
  .dot.failed {
    background: #9aa3b5;
  }
  .state {
    font-size: 0.72rem;
    font-weight: 700;
    letter-spacing: 0.06em;
    min-width: 46px;
  }
  .failed-text {
    margin: 0;
    flex: 1;
    font-size: 0.85rem;
    font-weight: 600;
  }
  .hud button.cancel {
    padding: 5px 8px;
  }
  .notice {
    margin: 0;
    flex: 1;
    min-width: 0;
    font-size: 0.72rem;
    line-height: 1.2;
    color: #f4b740;
  }
  .time {
    font-variant-numeric: tabular-nums;
    font-size: 0.95rem;
    font-weight: 600;
    min-width: 44px;
  }
  .hud button {
    border: 1px solid rgba(255, 255, 255, 0.16);
    border-radius: 8px;
    padding: 5px 10px;
    background: rgba(255, 255, 255, 0.08);
    color: #f3f5fb;
    font-size: 0.8rem;
    font-weight: 500;
    cursor: pointer;
  }
  .hud button:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.16);
  }
  .hud button:focus-visible {
    outline: 2px solid #7fb3ff;
    outline-offset: 2px;
  }
  .hud button.stop {
    background: #d9384f;
    border-color: rgba(255, 255, 255, 0.2);
    color: #ffffff;
  }
  .hud button.stop:hover:not(:disabled) {
    background: #e8475e;
  }
  .hud button:disabled {
    opacity: 0.5;
    cursor: wait;
  }
  .error {
    position: absolute;
    left: 8px;
    right: 8px;
    bottom: 6px;
    margin: 0;
    padding: 4px 8px;
    border-radius: 6px;
    background: rgba(80, 20, 20, 0.94);
    color: #ffb3b3;
    font-size: 0.72rem;
  }
</style>
