# Glossary

This document defines the domain vocabulary used throughout PixelGrab. The
terms are also referenced from `AGENTS.md`. When introducing new terms,
add them here.

## Capture

- **Capture** — the act of reading pixels from the desktop framebuffer.
  Implemented behind the `PixelGrabPlatform::capture` contract.
- **Capture session** — the lifecycle from idle through capture, overlay,
  selection, editing, commit, and cleanup.
- **Capture id** — a UUID v4 assigned by the Rust core. Stable for the
  lifetime of the cache entry.
- **Frozen frame** — the immutable RGBA buffer captured before the overlay
  is shown. All annotations are layered on top of this immutable source.
- **Synthetic capture** — a deterministic test framebuffer with no real
  desktop content. The only capture path allowed in CI.

## Recording

- **Recording** — a time-bounded video capture of a single-monitor
  rectangular region encoded as a silent MP4 (H.264) asset. Distinct
  from a still **Capture** / **Frozen frame**.
- **Recording session** — the stateful lifecycle of an active video
  recording from ready-to-record through live recording, optional
  pause/resume, finalization (or cancellation), and cleanup.
- **Capture mode switch** — the `Screenshot | Video` choice at the top
  of the region-capture overlay (`1`, `2`, `M`). Entrypoints only choose
  the starting mode.
- **Ready-to-record** — the Video-mode overlay state in which a
  single-monitor, even-dimension region is selected and adjustable
  before recording begins.
- **Region border** — the capture-excluded, click-through frame drawn
  outside the recorded bounds during a live recording, conveying
  recording versus paused state beyond color alone.
- **Recording bar** — the capture-excluded, non-focus-stealing floating
  control bar displayed during a live recording with status indicator,
  elapsed timer, Pause/Resume, Stop, and Cancel controls.

## Video editing

- **Clip** — one stretch of a recording's timeline, kept or removed.
  Clips are contiguous and cover the whole source, so a cut can always
  be restored. See [ADR-0024](adr/0024-video-editing.md).
- **Annotation span** — the source times between which an annotation is
  on screen. An annotation without one shows for the whole video.
- **Playhead** — the source time the video editor is showing.
- **Video export** — rendering the kept clips and their annotations into
  a new MP4 for a new shelf card, the clipboard, or a chosen file.

## Coordinate systems

- **Client coordinates** — coordinates relative to the WebView's CSS
  origin. Used by Konva.
- **Physical coordinates** — positions in actual desktop pixels. Always
  non-negative. The canonical wire format.
- **Virtual desktop coordinates** — the union of every monitor's
  framebuffer, including negative origins when monitors are positioned
  left of or above the primary. See `VirtualBounds`.
- **Capture buffer coordinates** — physical coordinates relative to the
  captured framebuffer's origin (top-left of the virtual desktop).
- **Export crop coordinates** — the physical coordinates of the final
  flattened PNG.

## Monitor

- **Monitor** — a single display. Identified by a stable `id` that
  survives topology changes for the same physical device.
- **Monitor layout** — the ordered list of currently-connected monitors.
- **Primary monitor** — the monitor designated by the OS as primary.
- **Work area** — the area of a monitor that is not consumed by the
  taskbar or other docked toolbars.
- **Display watcher** — the background thread that polls the monitor
  layout fingerprint every 3 s and reacts to topology, resolution,
  scale, and work-area changes by invalidating the layout cache,
  re-anchoring pins, repositioning the shelf, and emitting
  `pixelgrab://display-changed`.
- **Cursor-monitor targeting** — the reserved `"cursor"` shelf target
  that anchors the shelf to whichever monitor contains the pointer,
  resolved via the platform contract's `cursor_position()`.

## Overlay

- **Overlay** — the borderless TopMost window that shows the freeze frame
  after capture. Pre-allocated and hidden during setup.
- **Pre-allocated overlay** — the overlay window is created during app
  setup and hidden. The first capture does not pay a window-creation cost.
- **Capture-ready event** — `pixelgrab://capture-ready`, emitted by
  `request_capture` with the fresh `CaptureResolution`. The
  pre-allocated overlay webview outlives captures, so this push (not a
  mount-time read) is how the page learns about a new frozen frame.
- **Frame asset** — the encoded PNG of a capture's freeze frame,
  persisted under `<cache-root>/frames/{capture_id}.png` by the
  bounded local asset transport. The IPC carries the path; the webview
  loads it through the asset protocol. Reaped at startup and by the
  periodic sweep.

## Annotation

- **Annotation** — a vector entity drawn on top of the frozen frame.
- **Region-first** — the interaction model: the user selects a region
  first, then annotation tools become active.
- **Annotation tools** — Select, Arrow, Line, Rectangle, Ellipse, Pen
  (freehand), Highlighter, Text, Step number (numbered badge), Blur. Each
  has a keyboard shortcut.
- **Highlight** — a translucent marker rectangle that multiplies into the
  image and always flattens beneath every other annotation (ADR-0015).
- **Style palette** — Red, Green, Blue, Yellow, White. Plus a Small /
  Medium / Large size that sets stroke width (2, 4, 8 px), text size, and
  step-number size. The highlighter keeps its own colour, yellow by default.
- **Edit bar** — the floating toolbar and Save / Done actions anchored to
  the selected area in the capture overlay.
- **Loupe** — the magnifier shown beside the pointer while choosing an
  area, with the pointer's physical coordinates and pixel colour.

## Shelf

- **Shelf** — the floating queue of recent captures that floats over
  the taskbar. Tracer 08 ships a queue of up to four cards with an
  expandable `+N` overflow group.
- **Shelf queue** — the ordered list of shelf cards managed by the
  Rust `ShelfQueueEngine`. Newest-first; cards beyond `MAX_VISIBLE_CARDS`
  live in the overflow group until the queue shrinks.
- **Shelf card** — a single still capture or video recording on the
  shelf. Exposes copy, save-as, hover-pause, drag, and dismiss actions;
  still cards additionally support reopen and pin, while video cards
  show a first-frame thumbnail with a duration badge, open in the
  default media player, and can be edited. Rendered by `ShelfCard.svelte`.
- **Shelf placement** — `pixelgrab_contracts::shelf_preferences::fit_shelf_snapshot`
  fits the visible cards and overflow group to the selected monitor's work
  area. It uses `placement_for_overflow` to convert card, gap, and overflow
  dimensions from WebView logical pixels to physical window bounds using
  the monitor's scale factor. Preferences choose the monitor, corner, and
  physical margin; defaults are the primary monitor, bottom-right, and 24 px.
- **Shelf timer** — the 60-second default countdown for each card.
  Tracked by the `ShelfTimerState` per-card struct in
  `pixelgrab_contracts::shelf_queue`. Hover pauses the timer; leave
  resumes it with a three-second grace period so a card with very
  little remaining time still gets a fair chance to be read.
- **Hover grace** — minimum remaining time after a card is un-hovered,
  in milliseconds. Defaults to 3 000 ms. Configurable via
  `ShelfTimerConfig`.
- **`pixelgrab://shelf-queue-updated`** — event the backend emits when
  the queue changes (new commit, hover state, dismissal, expiry).
  Carries a typed `ShelfQueueSnapshot` payload so the frontend can
  re-render the entire queue idempotently.
- **`pixelgrab://shelf-cleared`** — event the backend emits when a
  dismissal removes an entry from disk. Carries a typed
  `{ shelfId: string }` payload; the frontend uses it to clear its
  local card.
- **Pin** — a TopMost reference window that displays a captured image.
  Each pin is its own native webview window (`pin-{pinId}`, loaded
  from `pin.html`). Independent of the shelf. Acquires a
  reference-counted `LockOwner::Pin` lock on the backing cache entry
  so the entry cannot be reaped while any pin holds it.

## Delivery

- **OLE drag** — the native drag-and-drop protocol used to send a
  capture or recording to other applications. Still captures offer
  `CF_HDROP`, the registered `PNG` and `image/png` formats, `CF_DIBV5`,
  `CF_UNICODETEXT`, and copy-preferred drop metadata; video recordings
  offer `CF_HDROP` and `CF_UNICODETEXT` only (omitting bitmap/PNG formats
  so targets receive the `.mp4` file). See `docs/adr/0006-external-drag.md`.
- **Drop-target** — the application receiving a drag. Chromium
  browsers, Electron apps, Windows Explorer, and IDEs are the primary
  targets.
- **Drag outcome** — the terminal classification of a drag:
  `Accepted`, `Rejected`, `Cancelled`, or `Failed`. Only `Accepted`
  triggers the optional card dismissal.
- **Drag lock** — the cache lock that owns a shelf entry for the
  full synchronous OLE drag. The cache must not prune an entry while
  the lock is held.
- **CF_HDROP** — the Windows clipboard format that exposes a file list.
  The payload contains the absolute PNG or MP4 path.
- **CF_DIBV5** — the legacy bitmap clipboard format with a V5
  header. Pixel data is top-down BGRA. Offered for still captures only.
- **CF_UNICODETEXT** — the Windows clipboard format for a UTF-16
  wide string. The drag returns the absolute PNG or MP4 path.
- **Registered PNG** — the `PNG` clipboard format registered via
  `RegisterClipboardFormatW`, with the `image/png` MIME-oriented alias also
  offered. Both names return the same PNG bytes; Chromium-family consumers
  conventionally recognize `PNG` in preference to the bitmap.
- **Preferred DropEffect** — the `CFSTR_PREFERREDDROPEFFECT` clipboard
  format. PixelGrab sets it to copy because a drag must never be treated as
  a move of the cached source file.

## Settings

- **Settings file** — the versioned JSON file at
  `%LOCALAPPDATA%\com.alondero.pixelgrab\settings.json`.
- **Last-known-good** — the previous valid settings file preserved as
  `settings.json.bak`. Used when the primary file is corrupt.
- **Atomic write** — settings are written to a sibling temp file,
  flushed, then renamed to the primary path.

## Cache

- **Cache entry** — a single still capture or video recording stored in
  the local cache, discriminated by media kind (`image` or `video`).
  Each entry is a directory under `<cache_root>/<capture_id>/`
  containing its primary media asset (`capture.png` for stills, or
  `capture.mp4` plus first-frame `thumb.png` for videos), optional
  staging/source/revision files, `metadata.json`, and a final
  `manifest.json` (the publish sentinel).
- **Active lock** — a guard that prevents a cache entry from being
  pruned while it is visible in the shelf, open in an editor or pin
  window, being dragged, or actively recording. Owners are typed as
  `LockOwner::{Shelf, Editor, Drag, Pin, Recording}`. The cache always
  holds a `Shelf` lock for the lifetime of the card.
- **Two-phase commit** — the cache writes assets first (`capture.png` or
  `capture.mp4` + `thumb.png`, optional staging/source files, and
  `metadata.json`), then writes `manifest.json`. The manifest is the
  publish sentinel; the shelf only ever sees entries with a manifest.
- **LRU** — least-recently-used; the cache eviction order.
- **Recovery scan** — the startup pass that reaps any partial entry
  (assets present, manifest absent) as well as orphaned in-progress
  recording staging directories under `<cache_root>/recordings/`. Runs
  on every process start.

## Lifecycle

- **Idle** — no overlay. The pre-allocated overlay is hidden.
- **Capturing** — native capture is running against all monitor
  framebuffers.
- **Ready** — frame captured, overlay is about to be shown.
- **Selecting** — user is selecting a region, adjusting a
  ready-to-record region, and/or editing annotations.
- **Recording** — live video capture and encoding are actively running
  for the selected region.
- **Paused** — live recording is temporarily suspended; incoming frames
  are dropped and elapsed duration is frozen until resumed or stopped.
- **Finalizing** — recording has stopped; the encoder is flushing and
  writing the MP4 container index (`moov` atom) and committing the cache
  entry.
- **Committing** — still-capture commit/cancel cleanup is in progress.
- **Cleanup** — overlay or recording HUD being hidden, locks released.

## Quality

- **CI** — the GitHub Actions pipeline that runs every quality gate.
- **Quality gate** — a check that must pass before a PR can merge.
- **Golden image** — a checked-in reference PNG used for visual
  regression tests.
- **Contract test** — a test that verifies the Rust and TypeScript
  sides of the IPC stay in sync.
- **WebdriverIO** — the end-to-end test runner for the packaged app.

## Privacy

- **Privacy boundary** — the flattened bitmap is the privacy boundary;
  exports must never omit the redaction layer.
- **Scrubbed diagnostics** — diagnostic output that has been stripped of
  pixel data, annotation text, clipboard content, and external paths.
