# ADR-0017: Capture, overlay, coordinate and session-lifecycle implementation decisions

## Status

Accepted. Records decisions previously held in code comments
([ADR-0016](0016-no-code-comments.md)).

Amends [ADR-0010](0010-overlay-reveal-seam.md): single-monitor and region
captures, and virtual-desktop captures whose layout query or reveal fails,
reveal through `overlay::show_over_bounds`. It shares the show, focus and
`Ready → Selecting` step with `show_over_virtual_desktop`, so the frontend
still drives no reveal step.

## Context

One native operation, `ipc::commands::capture_native`, freezes the desktop and
reveals an overlay WebView that outlives every capture. Konva draws in CSS
pixels; captures, windows and annotations are physical, across monitors with
negative origins and mixed scale factors
([ADR-0003](0003-physical-coordinate-ownership.md)).

`SessionOrchestrator` is the only gate on starting a capture, so any path that
leaves it outside `Idle` blocks every later hotkey. The overlay stage owns the
crop, scene, drafts and gestures, which must unwind locally first.

## Decision

### Capture pipeline

- **A composite capture fails as a whole**; a partial desktop is never
  committed as complete (`platform::windows::capture::composite_virtual_desktop`,
  `SyntheticPlatform::set_failing_monitors`).
- **The composite origin is the virtual desktop's minimum**, which can be
  negative, not the primary monitor's origin (`MonitorLayout::virtual_bounds`).
- **PixelGrab hides its companion and shelf before reading pixels**, inside
  `capture_native`. Capture can start while Settings is open, so per-entry
  guards cannot prevent self-capture.
- **Background capture failures do not steal focus.** Tray, hotkey and
  second-launch failures surface through diagnostics, the typed response and
  `TrayState::show_capture_error`. Only the companion's `request_capture`
  re-shows the companion, keeping its error and retry visible.

### Overlay reveal

- **The overlay covers only captured pixels.** Virtual-desktop captures use
  `overlay::show_over_virtual_desktop`; others use `show_over_bounds` over
  their own bounds, since the image has no pixels for other displays.
- **Reveal falls back to the captured bounds** when the layout query or
  virtual-desktop reveal fails, so a transient layout failure never loses a
  capture. Both paths share `overlay::show_positioned` (ADR-0010).
- **A failed reveal hides the overlay before `cancel_session` releases the
  capture**, because the window may already be visible.
- **The overlay listens before it reads.** `OverlayApp.svelte` subscribes to
  `pixelgrab://capture-ready` before requesting its snapshot, and ignores a
  snapshot resolving after an event delivered a newer capture.
- **The mode switch sits on the primary display** (`modeBarAnchor`), because
  the overlay's centre can fall on a monitor seam. It defaults to top-centre
  without a layout or when the anchor is off-stage.

### Coordinates and window geometry

- **Annotations are stored in crop-local physical pixels**, converted to CSS
  only at the layer boundary (`placeLayer` in `KonvaStage.svelte`).
- **Pin windows re-apply physical geometry after build**
  (`pin::window::create_pin_window`, `sync_window_to_view`), because
  `WebviewWindowBuilder` accepts only logical geometry.
- **The display watcher invalidates before every poll**
  (`display::react_to_layout_change`), because a cached layout never shows a
  topology, DPI or work-area change. Invalidation never releases frozen pixels
  ([ADR-0012](0012-quick-capture-and-editable-sources.md)).

### Session lifecycle

- **A capture request recovers a session stuck in `Ready`.** `capture_native`
  resets the session to `Idle` when it finds it in `Ready`, before starting a
  new capture. A capture is left in `Ready` when the overlay never reaches
  `Selecting`, for example because its WebView failed to mount; without the
  reset every later capture is rejected. Only `Ready` is recovered because it
  holds nothing committed to the shelf. Every other non-`Idle` state
  (`Capturing`, `Selecting`, `Committing`, `Cleanup`, `Reopening`,
  `RevisionCommitting`, `Recording`, `Paused`) owns a running pipeline or
  lock and must not be interrupted.
  This contradicts ADR-0010, which says the reset was removed. The guard hides
  a path that fails to release the session, so it is a workaround to remove
  once that path, tracked in
  [#106](https://github.com/alondero/pixelgrab/issues/106), is fixed. Until
  then, removing it brings back the rejection.
- **A platform failure returns the session to `Idle`**
  (`SessionOrchestrator::request_capture`), so hotkeys never stay stuck in
  `Capturing`.
- **Escape is a no-op in `Committing` and `RevisionCommitting`**
  (`SessionOrchestrator::handle_escape`). The commit owns terminal cleanup;
  a reset during its I/O would let a new capture start that it then hides.
- **A terminal commit failure is shown in the companion.** `commit_capture`
  has already hidden the overlay, so `OverlayApp.svelte` emits
  `pixelgrab://commit-failed` and shows the companion.

### Back-out in the overlay stage

- **Escape and right-click share one innermost-first back-out** (`backOut` in
  `KonvaStage.svelte`): text edit, transform, draft, crop in progress,
  selection, then crop; only then does `onCancel` reach the backend. The
  revision editor's `fixedSelection` is never cleared.
- **Clearing the crop clears the scene** (`annotationStore.clearForRecrop`),
  keeping only tool, colour and stroke, so no scene leaks onto a different
  exported rectangle.
- **A press outside the crop starts a new crop only when there are no
  annotations**, so crop-local annotations never detach from their pixels.

## Consequences

New capture entry points must use `capture_native`, and new reveal paths a
`show_over_*` function, or they skip self-hiding, fallback, cleanup or the
`Ready → Selecting` transition. A new session state must define Escape, as a
no-op if it owns I/O ending in terminal cleanup. New overlay listeners listen
before reading; new stage state is cleared by `clearForRecrop`; builder-made
native windows re-apply physical geometry.

Synthetic tests cover partial composite failure, negative origins and session
resets. Mixed-DPI pin placement and focus preservation still need native
acceptance. The `Ready` recovery stays a workaround until #106 is fixed.

## Alternatives

Most alternatives were not recorded. Where the rejected option is clear:

- **Commit the monitors that succeeded**: looks complete but has black regions.
- **Stretch a single-monitor capture over the desktop**: distorted and
  misaligned.
- **Raise the companion on every failure**: steals focus from the hotkey's
  application.
- **Let Escape cancel a running commit**: the commit later hides the next
  overlay.
- **Re-crop on any outside press**: crop-local annotations would point at
  different pixels.
