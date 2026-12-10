# ADR-0019: Windows platform, drag, recording and tray implementation decisions

## Status

Accepted. Records implementation decisions previously held in code comments
(see [ADR-0016](0016-no-code-comments.md)).

Amends [ADR-0006](0006-external-drag.md): the drag module now imports
`OleInitialize` and `OleUninitialize` from `ole32` as well as `DoDragDrop`.
Restates and extends parts of [ADR-0012](0012-quick-capture-and-editable-sources.md)
(test manifest, post-drop retention) and [ADR-0013](0013-video-region-recording.md)
(recording control window, refusals during a recording) without changing them.

## Context

The Windows adapter under `src-tauri/src/platform/windows/` talks to Win32,
OLE, xcap, arboard, Windows Graphics Capture and Media Foundation directly.
Much of that code is byte layouts and calling conventions where the correct
choice is not visible from the code and the wrong one fails only on a real
desktop, often in a particular target application. Several of these choices
were made after a defect found during native acceptance.

The same applies to the resident shell around the adapter: startup ordering,
the tray, second launches, the shelf window and the recording control window.
These decisions sit in `lib.rs`, `tray`, `singleton`, `shelf`, `ipc::commands`
and the recorder frontend, and they protect invariants from
[ADR-0010](0010-overlay-reveal-seam.md), [ADR-0011](0011-v1-native-workflow-hardening.md)
and ADR-0013.

The Windows-only modules do not compile on non-Windows hosts, so these
decisions cannot all be guarded by tests that run everywhere. This record is
where a maintainer finds the reason before changing the code.

## Decision

### Windows test executables

`src-tauri/build.rs` passes `/MANIFEST:EMBED` and a `/MANIFESTDEPENDENCY` on
Common Controls 6.0.0.0 to Cargo test executables only
(`cargo:rustc-link-arg-tests`) when the target OS is Windows. Tauri embeds
this dependency in the application's manifest, but test binaries do not
inherit that resource, and integration tests that link the native workflow
import Common Controls v6 APIs.

### Tauri configuration and startup

- `tauri.conf.json` must not declare per-plugin entries under `plugins`.
  Every plugin is registered in code and has a unit-typed `Config`; a present
  map for a plugin, even `{}`, fails deserialisation and startup panics. An
  empty `plugins` object or an absent key is safe, because Tauri reads each
  plugin block with `get(..).cloned().unwrap_or_default()` and a missing
  block arrives as JSON `null`, which a unit config accepts.
  `src-tauri/tests/tauri_config.rs` guards this.
- The `main` companion window is declared with `visible: false`. The tray is
  PixelGrab's resident UI; the companion is shown only on request.
- In the `setup` hook, attaching the cache root and `Cache::load_or_recover`
  are best-effort. A failure is logged as a warning and startup continues so
  the user can still capture.
- The shelf queue is rehydrated from the cache before the native shelf
  window exists. After `shelf::preallocate`, `run` calls
  `ipc::sync_shelf_window` with a startup snapshot and emits
  `pixelgrab://shelf-queue-updated`. Without that step, captures that
  survived a restart stay invisible until the next commit or timer mutation.

### Tray and second launches

- A second launch never starts another instance.
  `tauri-plugin-single-instance` parses its argv with
  `singleton::parse_launch_intent` and hands the `SecondaryLaunchIntent` to
  `singleton::forward_to_existing_instance` in the resident process. Capture,
  recording and shelf-history intents run natively there; only settings and
  the default intent show the companion and emit
  `pixelgrab://secondary-launch` for `src/App.svelte`.
- A left-click on the tray icon is the pointer equivalent of the region
  capture hotkey. `tray::TrayState::new` routes it through the same
  `SecondaryLaunchIntent::CaptureRegion` dispatch, so the capture lifecycle
  has one entry point. [ADR-0020](0020-hotkey-and-ipc-wire-decisions.md)
  records the shared dispatcher.

### Windows capture

- `capture::composite_virtual_desktop` captures every monitor in parallel,
  one thread per monitor (`capture_all_monitors_parallel`).
  `xcap::Monitor::capture_image` dominates capture time, so the wall-clock
  cost is the slowest monitor rather than the sum. `xcap::Monitor` is not
  `Send`, so each thread queries the monitor list again and finds its
  monitor by id.
- A failed per-monitor capture keeps the categorical monitor id but replaces
  the xcap error with the stable reason `capture_image_failed`. xcap errors
  can echo COM HRESULTs and other text that must not travel in platform
  errors or logs.

### Clipboard, shell and dialogs

- `platform::clipboard_image` hands RGBA to arboard unchanged. arboard
  converts to Windows bitmap order itself, so swizzling to BGRA first would
  swap red and blue.
- `shell::open_with_default_app` treats a `ShellExecuteW` result above 32 as
  success. Values of 32 or less are the documented error codes.
- The native Save As dialog (`blocking_save_file`) runs inside
  `spawn_blocking` in `save_capture_as` and `save_shelf_card_as`. The
  blocking dialog call must not run on the async runtime.

### Shelf window

`shelf::show_queue` calls `set_always_on_top(true)` on every reposition.
Hiding the overlay, or another application taking focus, can leave the shelf
below other topmost windows such as terminal agents, and the sticky dock must
stay visible.

### OLE drag (`platform::windows::drag`)

- `run_drag` calls `OleInitialize` on the thread that calls `DoDragDrop`, as
  Microsoft requires, rather than relying on Tauri or WebView2 having
  initialised OLE on that thread. Relying on that failed on some machines.
  `S_OK` and `S_FALSE` are both success, and either is balanced by
  `OleUninitialize` on the same thread through a drop guard. This amends
  ADR-0006's statement that `DoDragDrop` is the only `ole32` import.
- The data object and drop source are moved out of Rust ownership with
  `Box::into_raw`. Only their COM `Release` calls free them; a Rust
  `drop(Box)` would bypass COM reference counting and could double-free an
  object the OLE runtime already released.
- `CF_HDROP` is advertised with `TYMED_HGLOBAL`, because it is a `DROPFILES`
  structure in global memory. Advertising `TYMED_FILE` while `GetData`
  returned `TYMED_HGLOBAL` made Shell, Chromium and Electron targets reject
  the format during negotiation, before they requested any bytes.
- `encode_hdrop` writes the 20-byte `DROPFILES` header as `pFiles` (0..4),
  `pt` (4..12), `fNC` (12..16) and `fWide` (16..20). `pt` is (0,0) in client
  coordinates, so `fNC` stays 0; `fWide` is 1 at offset 16 because the list
  is UTF-16LE. Writing `fWide` at offset 12 set `fNC` instead and advertised
  the list as ANSI, so targets saw a NUL between every path character.
- `encode_dib_v5` writes a negative height so `CF_DIBV5` declares top-down
  rows. The RGBA source and BGRA buffer are top-down; a positive height made
  bitmap consumers show the capture upside down.
- In `BITMAPV5HEADER` the red, green, blue and alpha masks sit immediately
  after `bV5ClrImportant`, at offsets 40..56. Offsets from 56 are
  `bV5CSType` and the colour-space endpoints, not masks.

### Shelf lifetime around a drag

- `unhover_shelf_card` does nothing while the card holds a `Drag` lock. The
  same card can be shown in more than one preview window (the shelf and the
  companion's recent captures), and another window must not resume the
  card's expiry timer during the OLE loop.
- After an accepted drop the IPC layer resumes the card with at least
  thirty seconds remaining (ADR-0006, ADR-0012). The frontend still sends its
  ordinary unhover once the drag command returns. That unhover must not
  erase the floor: `ShelfTimerState::unhover` only acts on a paused timer, so it
  is a no-op on the already-resumed card.
  `quick_capture_workflow.rs::accepted_share_extends_source_lifetime_for_delayed_path_consumers`
  guards this.

### Recording

- `run_recording` takes the recorder state lock only to decide whether a
  frame is due and to compute its timestamp, then releases it before
  `VideoEncoder::write_frame`. A slow encode must never stall pause or
  status requests.
- `compute_crop` rounds width and height down to even values because H.264
  with 4:2:0 chroma subsampling requires even dimensions.
- `RecordingTimeline::timestamp_for_frame` clamps a duplicate or early frame
  time to the previous timestamp plus one 100 ns tick, rather than emitting
  a non-increasing timestamp or dropping the frame. Paused wall-clock time is
  excluded from media time.
- `SessionOrchestrator::handle_escape` is a no-op in `Recording`, `Paused`
  and `Finalizing`. The overlay is hidden while recording; only the
  recording control window's Stop and Cancel end a recording.
- When a capture is refused because a recording is active
  (`SessionState::is_recording`), the refusal is shown on the recording
  control window (ADR-0013). `request_capture` then does not raise the
  companion, which would cover the region being recorded, and
  `forward_to_existing_instance` does not switch the tray to its
  capture-error icon, which would misreport the refusal as a failure.
- `stop_region_recording` closes the recording control window only when the
  stop succeeds. On failure the window stays open, because it is the only
  visible surface during a recording, and shows the failure until the user
  closes it.
- The recording control window (`recorder.html`, `src/recorder.ts`,
  `src/lib/recorder/RecordingHud.svelte`) is created by the Rust core
  (`recording::hud::show`) when a recording starts, reused if it already
  exists, and closed when the recording stops. It keeps no clock of its own:
  it polls `get_region_recording_status` and shows the backend's
  `durationMs`, so the elapsed time matches the media timeline with paused
  time excluded.
- Native acceptance (`tests/native/acceptance.mjs`, `recordRegionVideo`)
  reads the playback length from the MP4 `mvhd` box (timescale and
  duration) instead of trusting the shelf card's reported duration. This
  proves that a still screen still records for its real wall-clock length.

## Consequences

- The Windows drag formats are byte-exact. Changes to `encode_hdrop`,
  `encode_dib_v5` or `offered_formats` must keep the offsets, sign and
  `TYMED` values above; unit tests in `drag.rs` pin some of them, but target
  compatibility is proved only by native acceptance.
- Any new code that calls `DoDragDrop` or other OLE APIs must initialise OLE
  on its own thread and must not let Rust free COM objects.
- Platform error text and logs stay categorical: new xcap or Win32 failure
  paths must map to stable kinds, not upstream messages.
- Startup must stay tolerant of an unusable cache, and any later window that
  renders restored state needs an explicit synchronisation step after it is
  preallocated.
- Recording code must not hold the recorder lock across encoder calls, and
  UI that shows recording time must read it from the backend.
- Every surface that reacts to capture failures has to check
  `is_recording()` before raising the companion or the tray error state.
- Adding a plugin block to `tauri.conf.json` requires giving that plugin a
  real deserialisable config type first.

## Alternatives

- Relying on Tauri or WebView2 to have initialised OLE on the UI thread was
  the earlier behaviour; it was rejected because the drag failed on machines
  where that thread had not entered OLE.
- Advertising `CF_HDROP` as `TYMED_FILE`, writing `fWide` at offset 12 and
  writing a positive DIB height were earlier implementations, each rejected
  after real targets misread the data.
- Capturing monitors sequentially was rejected because total time grows with
  the number of monitors.
- A HUD-side elapsed clock was rejected because it drifts from the media
  timeline across pauses.
- Trusting the shelf card's duration in acceptance was rejected because it
  would not prove that idle frames were encoded.
- The records did not capture alternatives for the remaining decisions.
