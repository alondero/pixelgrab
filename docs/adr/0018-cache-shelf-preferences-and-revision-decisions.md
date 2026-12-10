# ADR-0018: Cache, shelf, preferences and revision implementation decisions

## Status

Accepted. Records implementation decisions previously held in code comments
(see [ADR-0016](0016-no-code-comments.md)).

Amends [ADR-0009](0009-revision-metadata.md) §2: dismissing a shelf card does
not drop the `Editor` lock. ADR-0009 says the lock "is dropped on the dismiss
path even when the IPC handler misses the release"; the code does the
opposite, as [ADR-0012](0012-quick-capture-and-editable-sources.md) §6
already implies ("Shelf dismissal cannot release another consumer's Editor
guard").

## Context

The cache owns durable capture entries and the registry of active locks
([ADR-0005](0005-cache-and-shelf.md), [ADR-0007](0007-cache-bounds-and-recovery.md)).
The shelf queue engine owns card order and timers, and mirrors the cache.
The IPC layer and a background ticker keep the two in step. The settings
stores persist user choices next to the cache, and the revision editor reopens
cache entries for non-destructive editing (ADR-0009, ADR-0012).

These modules share three hazards. A lock released at the wrong moment can
delete pixels that are still on screen or being edited. Two clocks with
different zero points can give cards the wrong lifetime. A log line or
message can carry a filesystem path outside the application cache.

These decisions were previously recorded only in comments beside the code.
Each was checked against the current code before it was recorded here. Two
of the deleted comments cited "AGENTS.md §9" for the privacy rule. That
section no longer exists; the rule now lives in the privacy section of
`CLAUDE.md` and in ADR-0007.

## Decision

### Entry size accounting

- **`size_bytes` counts every file on disk.** For an image entry this is
  `capture.png`, `metadata.json`, `revision.json`, `source.png` (when
  present) and `manifest.json`. For a video entry it is the MP4, thumbnail,
  metadata and manifest. Cache bounds and stats must see the true footprint,
  so the revision sidecar is never left out.
- **The manifest does not record its own size.** `manifest.json` is the
  publish sentinel (commit phase 2) and stores no byte count.
  `Cache::commit_inner`, `Cache::update_metadata` and `load_manifest` each
  recompute `size_bytes` from the files on disk. The manifest and the
  in-memory `PublicCacheEntry` therefore cannot drift, and stats match what
  the cache will serve after a restart.

### Dismissal and lock ordering

- **The queue drops the card before the cache releases the lock.**
  `dismiss_cache_entry` calls `shelf_queue().dismiss` first and
  `cache().dismiss` second. The `Shelf` lock stays held until the card has
  left every shelf representation, the main row and the overflow group. Its
  release coincides with the visible disappearance, and a snapshot taken
  between the two steps never shows a card without a backing entry. The
  queue engine owns no locks.
- **A failed cache dismiss restores the card.** If `cache().dismiss` returns
  an error, `dismiss_cache_entry` re-adds the entry to the queue and
  re-emits the snapshot. A partial mutation would hide a capture that is
  still live until the next restart.
- **Dismissal releases only the `Shelf` lock.** `Cache::dismiss` drops the
  cache-held `Shelf` guard and calls `ActiveLockSet::try_dismiss`. It never
  touches `editor_guards`. If an editor has the entry open, the outcome is
  `still_locked`. The entry stays registered, and its directory stays on
  disk, so the editor keeps its pixels. Closing the editor
  (`release_editor_lock`) does not reap the entry. A later dismissal or cache
  eviction reclaims it, and a restart rehydrates it as a card like any other
  durable entry. The test `dismiss_preserves_editor_lock_until_editor_closes`
  pins this behaviour.
- **Directory removal runs outside the cache mutex.** `Cache::dismiss`
  resolves the entry directory under the mutex, decides removal under the
  mutex, then drops the mutex before `fs::remove_dir_all`. The mutex is not
  re-entrant, and a recursive delete must not block every other cache call.

### Shelf expiry and clocks

- **The backend expires cards on its own.** `spawn_shelf_ticker` runs
  `ShelfQueueEngine::tick` on a background thread and dismisses every
  expired card from the cache. A hidden or throttled shelf WebView cannot
  strand a `Shelf` lock.
- **The ticker uses the process-wide epoch.** `shelf_ticker_loop` reads
  `ipc::commands::now_ms`, the same monotonic epoch used by commit, hover,
  unhover and rehydration. A private ticker epoch made restored and newly
  added cards live longer by the gap between the two epoch start times.
- **Expired ids are returned newest first.** `ShelfQueueEngine::tick` removes
  expired cards in reverse index order, so the indices of remaining cards
  stay valid, then reverses the result. The caller dismisses cache entries in
  the order cards leave the UI: the most recent capture first.
- **The frontend countdown is cosmetic.** The Rust core owns the timer state
  and pushes it with `pixelgrab://shelf-queue-updated`. The
  `requestAnimationFrame` loop in `src/lib/shelf/queue.svelte.ts` only
  redraws the remaining seconds without waiting for a round trip.
- **The visual clock is re-anchored on every snapshot.** `performance.now()`
  and the Rust monotonic clock have different zero points. `ShelfQueue.svelte`
  calls `clock.sync(snapshot.snapshotAtMs)` on each authoritative snapshot and
  interpolates locally only between backend events.
- **`readNowMs` does not subscribe to the render ticker.** It computes the
  interpolated time without reading the reactive `nowMs` state. Expiry checks
  can therefore sample the clock without re-running on every 60 or 144 Hz
  animation frame.

### Shelf cards and recovery

- **Native drag starts once per gesture.** A pointer press that moves at
  least `DRAG_THRESHOLD_PX` fires `onDrag` once (`ShelfCard.svelte`). From
  then on the backend owns the OLE drag loop
  ([ADR-0011](0011-v1-native-workflow-hardening.md)).
- **The debris pass skips `frames/` and `recordings/`.**
  `Cache::recover_debris` deletes manifest-less directories as crashed
  commits, counting their bytes before the delete. `frames/` (ADR-0011) and
  `recordings/` ([ADR-0013](0013-video-region-recording.md)) have no
  manifest by design. They hold live freeze frames and recording staging,
  and each has its own reaping policy.
- **`purge_on_exit` applies only on graceful exit.** The exit branch of
  `handle_run_event` (`ExitRequested` or `Exit`) calls
  `clear_unlocked_entries` when the policy asks for it. A panic or
  kill bypasses the purge by design.

### Preferences and policy files

- **Settings apply live; Apply makes them durable.** `SettingsPanel.svelte`
  sends every change at once with `commit: false`.
  `update_shelf_preferences_native` updates memory, reapplies the visible
  card count and timer configuration, and schedules a debounced disk write,
  so the shelf previews the change. Apply sends `commit: true`, which also
  calls `flush_blocking`, so a process that exits straight after Apply cannot
  lose the change.
- **Writes keep the previous good file.** Each preferences write rotates the
  existing primary file into the `.bak` slot (skipped on first run), then
  writes the new primary through a `.tmp` file, `fsync` and rename.
  `load_from_disk` falls back to the backup when the primary is missing or
  corrupt, and to defaults when both are. The hotkey and cache-policy stores
  use the same shape.
- **A missing preferred monitor does not erase the preference.**
  `resolve_preferred_monitor` falls back to the primary monitor (then the
  first monitor) when the stored monitor is absent. It takes the preferences
  by shared reference and never clears `target_monitor_id`, so the choice
  survives a temporary disconnect.
- **The cache policy lives outside the cache root.** `cache-policy.json`
  sits in the per-app directory beside `shelf-preferences.json`
  (`default_preferences_root`), not under `cache\`. A partial cache reap can
  never delete the user's policy.

### Revision

- **Revision Save As exports the whole source.** The revision editor sends
  `sourceShelfId` and no crop. `SaveCaptureAsRequest::source` rejects a crop
  combined with a source shelf id, and a session Save As must carry its crop.
  The `crop` key is absent from a revision request on the wire.
- **The loader drops annotations with id zero.** `RevisionMetadata::sanitize`
  treats a zero id, on an annotation or the draft, as tampered input. A zero
  id would collide with the frontend's `nextId` counter and corrupt undo and
  redo.
- **The loader keeps geometry outside the canvas.** The rasterizer clips
  out-of-bounds geometry, so `sanitize` accepts annotations that extend past
  the edge. Selecting or moving pixels the user cannot reach simply does
  nothing, which suits an annotation that was dragged past the edge.
- **An unsupported sidecar is not deleted on open.** When `revision.json` has
  a different `schema_version`, `open_revision_context` opens the flat-PNG
  fallback and leaves the file as it is, so a future migration could still
  read it. The fallback editor's first persisted edit (`update_revision`)
  replaces it.
- **The session machine owns only the state.** Cancelling a reopen walks
  `Reopening → Idle` with `RevisionCancelled`. `cancel_revision_native`, not
  the orchestrator, releases the `Editor` lock.
- **The source lock outlives the new entry's commit.** `commit_revision_inner`
  publishes a new entry that owns its own source and scene and never mutates
  the original's assets. It releases the source's `Editor` lock only after
  the new entry is durable and queued. If the commit fails,
  `commit_revision_native` keeps the lock and restores `Reopening`, so the
  visible editor can retry or close while a competing capture stays blocked.

### Privacy in logs and messages

The rule is in `CLAUDE.md`: never log paths outside the application cache,
and use categorical IPC errors. The cache root itself may appear in logs.

- `CacheError::BadRoot` carries the cache root in its `Display`, so the
  startup hook logs `{err}` and does not append the path a second time.
- The preferences, hotkey and cache-policy directories are outside the cache.
  Failure to attach them is logged with a fixed category only. The
  `set_root` error of `PreferencesStore` still includes the path in its
  `Display` (a unit test pins this), so no caller may log that error.
- A debounced preferences flush failure logs only the `PlatformErrorKind`. A
  cache-policy flush failure logs a fixed message.
- A cache dismiss failure in `shelf_ticker_loop` logs a fixed message and no
  error text.
- `platform::asset::write_capture_asset` maps frame I/O failures to fixed
  messages and discards the `io::Error`, whose `Display` can embed an
  absolute path on Windows.
- Shelf quick-action feedback (`src/lib/shelf/feedback.svelte.ts`) is
  announced in an `aria-live="polite"` region and clears after 3.5 seconds.
  Its text must never include a filesystem path; callers scrub paths before
  calling `flash`.

## Consequences

- Any new file written into an entry directory must be added to all three
  `size_bytes` computations, or the cache bounds undercount.
- Any new consumer that holds an entry must take its own lock owner. It
  cannot rely on the `Shelf` lock, which dismissal releases.
- An entry dismissed while an editor is open lingers without a card until
  eviction, a later dismissal, or a restart rehydrates it. This keeps the
  editor safe at the cost of a short-lived orphan.
- Any code that reads time for shelf timers must use `ipc::commands::now_ms`.
- New on-disk stores must follow the rotate, write, `fsync` and rename shape,
  and live outside the cache root.
- New log lines and user messages from these modules must be categorical
  unless the only path they carry is inside the cache.

## Alternatives

The records did not capture alternatives for most of these decisions. Where
the rejected option is clear:

- **Release the `Editor` lock on dismiss** (ADR-0009's original wording).
  Rejected: an open editor could lose its pixels to the sweeper or the
  dismiss reap.
- **Dismiss from the cache before the queue.** Rejected: a snapshot between
  the steps could show a card whose entry is gone.
- **Let the WebView drive expiry.** Rejected: a hidden or throttled WebView
  would strand `Shelf` locks.
- **Store `size_bytes` in the manifest.** Rejected: it would drift from the
  files on disk.
- **Clear a stored monitor preference when that monitor is missing.**
  Rejected: unplugging a monitor briefly would lose the user's choice.
