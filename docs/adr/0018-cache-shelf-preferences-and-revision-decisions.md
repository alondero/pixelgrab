# ADR-0018: Cache, shelf, preferences and revision implementation decisions

## Status

Accepted. Records decisions previously held in code comments
([ADR-0016](0016-no-code-comments.md)).

Amends [ADR-0009](0009-revision-metadata.md) §2: dismissing a shelf card does
not drop the `Editor` lock. ADR-0009 says the lock "is dropped on the dismiss
path even when the IPC handler misses the release"; the code does the
opposite, as [ADR-0012](0012-quick-capture-and-editable-sources.md) §6
already implies ("Shelf dismissal cannot release another consumer's Editor
guard").

## Context

The cache owns durable entries and active locks
([ADR-0005](0005-cache-and-shelf.md), [ADR-0007](0007-cache-bounds-and-recovery.md)).
The shelf queue engine owns card order and timers and mirrors the cache.
Settings stores persist beside the cache, and the revision editor reopens
entries (ADR-0009, ADR-0012).

Three hazards recur: a lock released at the wrong moment deletes pixels still
in use; clocks with different zero points give cards the wrong lifetime; a log
line or message leaks a path outside the application cache.

## Decision

### Entry size accounting

- **`size_bytes` counts every file in the entry directory**, revision sidecar
  and source image included, so bounds and stats see the true footprint.
- **The manifest, the publish sentinel, does not record its own size.**
  `Cache::commit_inner`, `Cache::update_metadata` and `load_manifest` each
  recompute it from disk, so memory, manifest and restart state cannot drift.

### Dismissal and lock ordering

- **The queue drops the card before the cache releases the `Shelf` lock**
  (`dismiss_cache_entry`), so no snapshot shows a card without an entry. The
  queue engine owns no locks.
- **A failed cache dismiss restores the card** and re-emits the snapshot, so a
  live capture is not hidden until restart.
- **Dismissal releases only the `Shelf` lock.** `Cache::dismiss` never touches
  editor guards; with an editor open it returns `still_locked` and the entry
  stays on disk. Closing the editor (`release_editor_lock`) does not reap it;
  a later dismissal, eviction or restart rehydration does. Enforced by
  `dismiss_preserves_editor_lock_until_editor_closes`.
- **Directory removal runs outside the cache mutex**, which is not
  re-entrant, so a recursive delete never blocks other cache calls.

### Shelf expiry and clocks

- **The backend expires cards itself** (`spawn_shelf_ticker`), so a hidden or
  throttled shelf WebView cannot strand a `Shelf` lock.
- **All shelf timing uses `ipc::commands::now_ms`.** A private ticker epoch
  extended card lifetimes by the gap between epoch start times.
- **Expired ids are returned newest first** (`ShelfQueueEngine::tick`), the
  order in which cards leave the UI.
- **The frontend countdown is cosmetic.** Rust owns timer state and pushes
  `pixelgrab://shelf-queue-updated`; `src/lib/shelf/queue.svelte.ts` only
  redraws between events.
- **The visual clock is re-anchored on every snapshot** (`clock.sync` in
  `ShelfQueue.svelte`), because `performance.now()` and the Rust clock have
  different zero points.
- **`readNowMs` does not subscribe to the render ticker**, so expiry checks do
  not re-run on every animation frame.

### Shelf cards and recovery

- **Native drag starts once per gesture**, past `DRAG_THRESHOLD_PX`
  (`ShelfCard.svelte`); the backend then owns the OLE drag loop
  ([ADR-0011](0011-v1-native-workflow-hardening.md)).
- **The debris pass skips `frames/` and `recordings/`**
  (`Cache::recover_debris`). They hold live freeze frames (ADR-0011) and
  recording staging ([ADR-0013](0013-video-region-recording.md)) without
  manifests by design, each with its own reaping policy.
- **`purge_on_exit` applies only on graceful exit** (`handle_run_event`); a
  panic or kill bypasses it by design.

### Preferences and policy files

- **Settings apply live; Apply makes them durable.** Each change updates
  memory and schedules a debounced write (`update_shelf_preferences_native`);
  Apply also flushes synchronously, so an exit right after Apply loses nothing.
- **Writes keep the previous good file.** Preferences, hotkey and
  cache-policy stores rotate the primary into `.bak` and write atomically
  (temporary file, `fsync`, rename); loading falls back to backup, then
  defaults.
- **A missing preferred monitor does not erase the preference**
  (`resolve_preferred_monitor`), so it survives a temporary disconnect.
- **The cache policy lives outside the cache root**
  (`default_preferences_root`), so a partial cache reap cannot delete it.

### Revision

- **Revision Save As exports the whole source.** It carries `sourceShelfId`
  and no crop; `SaveCaptureAsRequest::source` rejects both together, and a
  session Save As must carry its crop.
- **The loader drops annotations and drafts with id zero**
  (`RevisionMetadata::sanitize`) as tampered input that would collide with the
  frontend's `nextId` and corrupt undo and redo.
- **The loader keeps geometry outside the canvas**: the rasterizer clips it,
  and an annotation dragged past the edge is legitimate.
- **An unsupported sidecar is not deleted on open.** `open_revision_context`
  opens the flat-PNG fallback and leaves `revision.json` for a future
  migration; the fallback's first persisted edit replaces it.
- **The session machine owns only state.** `cancel_revision_native`, not the
  orchestrator, releases the `Editor` lock on cancel.
- **The source lock outlives the new entry's commit.** `commit_revision_inner`
  never mutates the original's assets and releases the source's `Editor` lock
  only once the new entry is durable and queued. On failure the lock is kept
  and `Reopening` restored, so the editor can retry or close while a competing
  capture stays blocked.

### Privacy in logs and messages

The rule is in the `CLAUDE.md` privacy section and ADR-0007; the cache root
itself may appear.

- `CacheError::BadRoot` already shows the cache root; callers do not repeat it.
- Preferences, hotkey and cache-policy directories are outside the cache:
  their failures log a fixed category or `PlatformErrorKind`. The
  `PreferencesStore::set_root` error shows the path, so no caller may log it.
- `shelf_ticker_loop` dismiss failures log a fixed message, no error text.
- `platform::asset::write_capture_asset` discards `io::Error`, which can embed
  an absolute Windows path, in favour of fixed messages.
- Shelf quick-action feedback (`src/lib/shelf/feedback.svelte.ts`) is a polite
  live region; callers scrub paths before `flash`.

## Consequences

A new file in an entry directory must be counted by every `size_bytes`
computation. A new consumer holding an entry needs its own lock owner. An
entry dismissed while an editor is open lingers without a card until
eviction, dismissal or restart: a short-lived orphan traded for editor safety.

Shelf timers read `ipc::commands::now_ms`. New on-disk stores use the rotate
and atomic-write shape outside the cache root. New log lines and messages
from these modules stay categorical unless they carry only cache paths.

## Alternatives

Most alternatives were not recorded. Where the rejected option is clear:

- **Release the `Editor` lock on dismiss** (ADR-0009's wording): an open
  editor could lose its pixels.
- **Dismiss from the cache before the queue**: a snapshot could show a card
  whose entry is gone.
- **Let the WebView drive expiry**: a hidden WebView strands `Shelf` locks.
- **Store `size_bytes` in the manifest**: it drifts from disk.
- **Clear a missing monitor's preference**: a brief unplug loses the choice.
