# ADR-0017: Capture, overlay, coordinate and session-lifecycle implementation decisions

## Status

Accepted. Records implementation decisions previously held in code comments
(see [ADR-0016](0016-no-code-comments.md)).

Amends [ADR-0010](0010-overlay-reveal-seam.md): single-monitor and region
captures, and a virtual-desktop capture whose layout query or reveal fails,
reveal the overlay through `overlay::show_over_bounds`. That function shares
the show, focus and `Ready → Selecting` step with
`show_over_virtual_desktop`, so the frontend still drives no reveal step.

## Context

A capture runs through one native operation, `ipc::commands::capture_native`.
It freezes the desktop, reveals the overlay, and hands the frozen image to a
WebView that was created at startup and outlives every capture. Konva draws
that WebView in CSS pixels; the capture, the overlay window and every
annotation are in physical pixels; monitors can have negative origins and
different scale factors ([ADR-0003](0003-physical-coordinate-ownership.md)).

The session orchestrator (`session::state::SessionOrchestrator`) is the only
gate on whether a capture can start. Any path that leaves it outside `Idle`
blocks every later hotkey. Cancellation, failure and commit therefore each
need a defined owner for the cleanup.

The overlay stage owns state that the orchestrator never sees: the crop
rectangle, the annotation scene, drafts and gestures. Escape, right-click
and pointer presses must unwind that local state in a predictable order
before they reach the backend.

These decisions were previously recorded only in comments beside the code.
Each was checked against the current code before it was recorded here.

## Decision

### Capture pipeline

- **A composite capture fails as a whole.** A virtual-desktop capture fails
  if any one monitor fails to capture. The platform never commits a partial
  desktop as a complete capture. In the Windows engine this is
  `platform::windows::capture::composite_virtual_desktop`; the synthetic
  platform reproduces it as `CaptureUnavailable` through
  `SyntheticPlatform::set_failing_monitors`.
- **The composite origin is the virtual desktop's minimum.** The bounds of a
  virtual-desktop capture start at the inclusive minimum over all monitors,
  which can be negative. They do not start at the primary monitor's origin
  (`MonitorLayout::virtual_bounds().as_top_left_bounds()`).
- **PixelGrab hides itself before reading the framebuffer.** `capture_native`
  hides the companion (`main`) window and the shelf before the platform
  reads pixels. Capture can be requested while Settings is open, not only
  from the hidden tray resident, so guards at each entry point cannot
  prevent PixelGrab from capturing its own windows.
- **Background capture failures do not steal focus.** When a tray, hotkey or
  second-launch capture fails, the failure is stored in the session
  diagnostics, returned in the typed response and shown through the tray
  error icon (`TrayState::show_capture_error`). The application where the
  user pressed the hotkey keeps focus. The companion's own capture button,
  the `request_capture` IPC, is the exception: it re-shows the companion so
  that the error and its retry button stay visible.

### Overlay reveal

- **The overlay covers only the pixels that were captured.** A
  virtual-desktop capture reveals the overlay through
  `overlay::show_over_virtual_desktop`. Single-monitor and physical-region
  captures use `overlay::show_over_bounds` over the capture's own bounds.
  The frozen image has no pixels for the other displays and must not be
  stretched across them.
- **Reveal falls back to the captured bounds.** If the monitor-layout query
  fails, or the virtual-desktop reveal fails, `capture_native` reveals the
  overlay over the captured bounds instead. The capture's bounds are already
  trustworthy, so a transient layout failure must not lose it. Both
  functions share the private `show_positioned` step: show, focus, then
  `SessionOrchestrator::overlay_mounted` (ADR-0010).
- **A failed reveal hides the overlay before releasing the capture.** The
  window can already be shown when focus or positioning fails. On any
  reveal error `capture_native` calls `overlay::hide` first, then
  `cancel_session`, which releases the frozen pixels and returns to `Idle`.
- **The overlay listens before it reads.** `OverlayApp.svelte` subscribes to
  `pixelgrab://capture-ready` before it requests the initial session
  snapshot. Otherwise a capture landing between the read and the
  subscription would leave the pre-warmed overlay empty. Once an event has
  delivered a capture, a snapshot that resolves later is ignored, so it
  cannot replace the newer capture with the older pre-capture state.
- **The mode switch sits on the primary display.** The Screenshot/Video
  switch is anchored at the top centre of the primary monitor once the
  layout is known (`modeBarAnchor` in `OverlayApp.svelte`). The overlay spans
  the whole virtual desktop, so its own centre can fall on the seam between
  two monitors. Until the layout is known, or when the anchor falls outside
  the stage, the bar uses its default top-centre placement.

### Coordinates and window geometry

- **Annotations are stored in crop-local physical pixels.** Konva draws in
  stage CSS pixels. The conversion happens only at the layer boundary:
  `placeLayer` in `KonvaStage.svelte` positions each annotation layer at the
  crop's CSS origin and scales it by the physical-to-CSS ratio. Annotation
  geometry itself is never stored in CSS pixels.
- **Pin windows re-apply physical geometry after creation.**
  `WebviewWindowBuilder` accepts only logical position and size. On a scaled
  monitor that places the window away from the requested physical
  transform. `pin::window::create_pin_window` therefore calls
  `sync_window_to_view` immediately after `build()`. That call sets
  `PhysicalPosition` and `PhysicalSize` from the pin's transform.
- **The display watcher invalidates before every poll.**
  `display::react_to_layout_change` calls `invalidate_layout()` before each
  `monitor_layout()` call. `monitor_layout` may return a cached layout, and
  polling a cache would never see a topology, DPI or work-area change.
  Invalidation only marks topology dirty; it never releases frozen pixels
  ([ADR-0012](0012-quick-capture-and-editable-sources.md)).

### Session lifecycle

- **A platform failure returns the session to Idle.**
  `SessionOrchestrator::request_capture` enters `Capturing` before calling
  the platform. If the platform fails, it calls `reset()` before returning
  the error, so a failed capture never leaves later hotkeys stuck in
  `Capturing`.
- **Escape is ignored while a commit is in flight.**
  `SessionOrchestrator::handle_escape` returns `NoOp` in `Committing` and in
  `RevisionCommitting`. The commit owns terminal cleanup. Resetting to `Idle`
  while its I/O runs would let a new capture start, and the stale commit
  could then hide that new overlay.
- **A terminal commit failure is reported in the companion.** When
  `request_commit` fails, the backend (`commit_capture`) has already finished
  the session and hidden the overlay. `OverlayApp.svelte` emits
  `pixelgrab://commit-failed` and shows the companion window, which displays
  the message. Shown only in the overlay, the error would disappear with it.

### Back-out order in the overlay stage

- **One back-out sequence for Escape and right-click.** `backOut` in
  `KonvaStage.svelte` cancels the innermost in-flight state first: an open
  text edit, then a transform gesture, then a draft, then a crop being drawn,
  then the annotation selection, then the crop itself. Only when none of
  these remain does it call `onCancel`, which asks the backend to cancel and
  hide the session. The crop belongs to the stage, not to the Rust
  orchestrator, so it is cleared locally first. The revision editor's fixed
  crop (`fixedSelection`) is never cleared this way.
- **Clearing the crop clears the scene.** When the crop is cleared so the
  user can draw a new one in the same capture,
  `annotationStore.clearForRecrop` discards annotations, draft, selection,
  transform, undo and redo history, and resets badge numbering to 1. It keeps
  the active tool, colour and stroke. A previous scene must never leak into a
  different exported rectangle.
- **A press outside the crop never detaches annotations.** A pointer press
  outside the current crop starts a new crop only when there are no
  annotations. Otherwise it is ignored, so crop-local annotations are never
  silently separated from the pixels they point at.

## Consequences

- Any new capture entry point must go through `capture_native`. Calling the
  platform directly would skip self-hiding, the reveal fallback and failure
  cleanup.
- Any new reveal path must use `show_positioned` through one of the two
  `show_over_*` functions. If the overlay is shown without
  `overlay_mounted`, the session stays in `Ready`.
- A new session state must decide what Escape does while it is active. If
  the state owns I/O that ends in terminal cleanup, Escape must be a no-op
  there.
- New overlay listeners follow the listen-then-read order and must not let a
  late snapshot overwrite newer event data.
- Any new annotation state the stage tracks must also be cleared by
  `clearForRecrop`, or it will leak across crops.
- Pins and any future native window created through the builder must
  re-apply physical geometry after `build()`. Logical builder geometry is
  wrong on scaled monitors.
- Synthetic tests cover partial composite failure, negative origins and the
  session resets. Mixed-DPI pin placement and focus preservation still need
  native acceptance on real hardware.

## Alternatives

The records did not capture alternatives for most of these decisions. Where
the rejected option is clear:

- **Commit the monitors that succeeded.** Rejected: the result would look
  like a complete desktop but contain black regions.
- **Stretch a single-monitor capture over the virtual desktop.** Rejected:
  the image would be distorted and misaligned with the screen it shows.
- **Raise the companion on every capture failure.** Rejected for background
  captures: it would take focus away from the application where the user
  pressed the hotkey.
- **Allow Escape to cancel a running commit.** Rejected: the commit would
  later hide whatever overlay the next capture had shown.
- **Start a new crop on any press outside the current one.** Rejected while
  annotations exist: they are crop-local, so they would silently point at
  different pixels.
