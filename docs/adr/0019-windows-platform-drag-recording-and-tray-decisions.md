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

The Windows adapter (`src-tauri/src/platform/windows/`) and the resident
shell around it call Win32, OLE, xcap, arboard and Media Foundation directly.
The correct layout or calling convention is often invisible in code, and the
wrong one fails only on a real desktop, sometimes in one target application.
Several decisions below followed native-acceptance defects; they also protect
invariants from [ADR-0010](0010-overlay-reveal-seam.md),
[ADR-0011](0011-v1-native-workflow-hardening.md) and ADR-0013. These modules
do not compile off Windows, so this record holds the reasons.

## Decision

### Build, startup, tray and second launches

- `src-tauri/build.rs` embeds a Common Controls v6 manifest dependency in
  Windows test executables only: they do not inherit Tauri's application
  manifest, yet native-workflow integration tests import v6 APIs.
- `tauri.conf.json` has no per-plugin entries under `plugins`. Each plugin's
  unit-typed `Config` rejects any present map, even `{}`, and startup panics.
  `src-tauri/tests/tauri_config.rs` guards this.
- The `main` companion window starts hidden, because the tray is the
  resident UI. Cache attach and `Cache::load_or_recover` are best-effort in
  `setup`, so an unusable cache does not stop capture.
- The shelf queue is rehydrated before the shelf window exists, so startup
  pushes a snapshot after `shelf::preallocate` (`ipc::sync_shelf_window`);
  otherwise restored captures stay invisible until the next shelf mutation.
- A second launch never starts another instance: it hands its
  `SecondaryLaunchIntent` to `singleton::forward_to_existing_instance`.
  Capture, recording and shelf-history intents run natively; only settings and
  the default intent show the companion and notify `src/App.svelte`.
- The tray has its own artwork, `src-tauri/icons/tray-{idle,paused,conflict}`
  (SVG source plus the 32×32 PNG embedded at compile time). It keeps the Pixel
  Slab tile and pixels and drops the dashed selection, which is unreadable at
  16 px. Paused and conflict add pause and exclamation badges, so state does not
  rely on colour. `build.rs` watches `icons/`,
  because `include_image!` does not make cargo rebuild when a PNG changes.
- Tray left-click is the pointer equivalent of the region hotkey and uses the
  same dispatch ([ADR-0020](0020-hotkey-and-ipc-wire-decisions.md)).

### Capture, clipboard, shell, dialogs and shelf

- `capture::composite_virtual_desktop` captures monitors in parallel, one
  thread each, so cost is the slowest monitor rather than the sum. Sequential
  capture was rejected. `xcap::Monitor` is not `Send`, so each thread looks
  its monitor up by id.
- A failed monitor capture reports the stable reason `capture_image_failed`,
  because xcap errors can echo HRESULTs and text that must not reach errors or
  logs.
- `platform::clipboard_image` passes RGBA to arboard unswizzled, since
  arboard converts itself. `shell::open_with_default_app` treats a
  `ShellExecuteW` result above 32 as success, per its documented contract.
  The blocking Save As dialog runs in `spawn_blocking` (`save_capture_as`,
  `save_shelf_card_as`), never on the async runtime.
- `shelf::show_queue` reasserts always-on-top on every reposition; overlay
  hides and focus changes can otherwise bury the dock under other topmost
  windows.

### OLE drag (`platform::windows::drag`)

- `run_drag` initialises OLE (`S_FALSE` included) on the thread that calls
  `DoDragDrop`, as Microsoft requires, and a drop guard uninitialises it on
  that thread. Relying on Tauri or WebView2 to have done so failed on some
  machines.
- COM objects leave Rust ownership via `Box::into_raw`; only `Release` frees
  them, since a Rust drop could double-free.
- The formats are byte-exact; each rule replaced an implementation that real
  targets misread. `CF_HDROP` is advertised as `TYMED_HGLOBAL`, matching
  `GetData` (`TYMED_FILE` made Shell, Chromium and Electron reject it).
  `encode_hdrop` writes `DROPFILES` fields at their documented offsets, `fWide`
  set and `fNC` clear (`fWide` in `fNC`'s slot made paths read as ANSI).
  `encode_dib_v5` uses a negative height for top-down rows (positive showed
  captures upside down). `BITMAPV5HEADER` masks directly follow
  `bV5ClrImportant`, not the colour-space fields after them.
- `unhover_shelf_card` is ignored while the card holds a `Drag` lock, so no
  other preview window showing the card resumes its timer during the OLE loop.
- The post-drop retention floor ([ADR-0006](0006-external-drag.md), ADR-0012)
  survives the frontend's later unhover because `ShelfTimerState::unhover`
  acts only on a paused timer.
  `quick_capture_workflow.rs::accepted_share_extends_source_lifetime_for_delayed_path_consumers`
  guards this.

### Recording

- `run_recording` never holds the recorder lock across
  `VideoEncoder::write_frame`, so a slow encode cannot stall pause or status.
- `compute_crop` rounds dimensions down to even values, as H.264 4:2:0
  requires.
- `RecordingTimeline::timestamp_for_frame` clamps a duplicate or early frame
  to one tick after the previous timestamp rather than dropping it.
- `SessionOrchestrator::handle_escape` is a no-op while recording, paused or
  finalizing; only the control window's Stop and Cancel end a recording.
- A capture refused during a recording (`SessionState::is_recording`) is shown
  on the control window (ADR-0013). `request_capture` does not raise the
  companion over the recorded region, and `forward_to_existing_instance` does
  not show the tray error icon, which would misreport a refusal as a failure.
- The Rust core owns the control window (`recording::hud::show`), reusing an
  existing one and closing it only on a successful stop (ADR-0013). It shows
  the backend's duration rather than its own clock, which would drift from the
  media timeline across pauses.
- Native acceptance (`recordRegionVideo`) reads playback length from the MP4,
  not the shelf card, to prove a still screen records for its real length.

## Consequences

Unit tests in `drag.rs` pin some layouts, but only native acceptance proves
drag target compatibility. New OLE code, failure paths, restored-state
windows, capture-failure surfaces and plugin config blocks must follow the
rules above; most cannot be checked off Windows.

## Alternatives

The rejected options are named in the Decision: relying on ambient OLE
initialisation, the earlier drag encodings, sequential monitor capture, a
control-window clock, and trusting the shelf card's duration, which would
not prove idle frames were encoded. The records did not capture
alternatives for the remaining decisions.
