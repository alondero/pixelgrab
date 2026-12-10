# ADR-0020: Hotkey and IPC wire implementation decisions

## Status

Accepted. Records implementation decisions previously held in code comments
(see [ADR-0016](0016-no-code-comments.md)).

## Context

The frontend and the Rust core share wire types across the Tauri IPC
boundary. Rust owns the canonical types in `pixelgrab-contracts` and
`src-tauri`; TypeScript mirrors them in `src/lib/ipc/` and
`src/lib/shelf/types.ts`. Nothing at compile time links the two sides, so
drift shows up only as a runtime failure unless tests on both sides pin the
same shape.

Global hotkeys cross a second boundary: the operating system. The hotkey
registry holds OS registration handles through `tauri-plugin-global-shortcut`,
and the configured bindings must never disagree with those handles. A
binding typed by the user is also untrusted input whose text must not leak
through errors or logs.

These decisions keep the two sides of each boundary consistent and say who
owns canonical state.

## Decision

### Wire shape

- Wire structs use camelCase field names (`#[serde(rename_all = "camelCase")]`);
  enum tags and unit variants use snake_case, as in `IpcResponse`'s
  `status` tag and `CaptureIntent`. Each Rust wire type has a TypeScript
  mirror in `src/lib/ipc/types.ts` or `src/lib/shelf/types.ts`. Rust tests
  (`src-tauri/tests/ipc_contracts.rs`) and frontend tests
  (`src/lib/ipc/types.test.ts`) assert the same serialised shape, so a
  rename on one side fails the other side's tests.
- `shelf::ShelfCardView`, sent with `pixelgrab://shelf-updated`, is a
  hand-written projection of `CacheEntry`. It deliberately omits
  cache-internal fields (`bitmap_path`, `size`, `last_access_at_ms`,
  `monitor_id`) so the frontend shelf contract stays small, and a new
  `CacheEntry` field does not reach the wire unless the projection adds it.
  `shelf_card_view_round_trips` asserts the omitted keys are absent.
- `Annotation::blur` still sets `color` (white) and `stroke` (medium). The
  blur rasterizer ignores them, but every annotation variant then has the
  same shape for IPC and revision metadata.
- The annotation palette is pinned on both sides of the boundary: the
  swatch hex values in `src/lib/annotation/AnnotationToolbar.test.ts` and
  `AnnotationColor::rgba` in
  `src-tauri/tests/ipc_contracts.rs::annotation_palette_and_stroke_widths_are_pinned`.
  A one-byte drift on either side fails CI.
- `NOTICE_EVENT` in `src/lib/recorder/RecordingHud.svelte` is the literal
  `pixelgrab://recording-notice` and must equal `RECORDING_NOTICE_EVENT` in
  `src-tauri/src/recording/hud.rs`. It carries short non-error notices from
  the backend, such as a capture refused while a recording runs.
- In a commit (`ipc::commands::commit_body`), `to_shelf` and `save_as` are
  independent. `save_as` writes an additional loose PNG through the
  platform; when both are set, the shelf entry's `png_path` stays the one
  reported in `CommitOutcome`.

### Hotkey binding grammar (`pixelgrab_contracts::hotkey`)

- `parse_binding` replaces `,` with `+` before splitting, because
  `global-hotkey` accepts both separators; `Ctrl, Shift, S` parses the same
  as `Ctrl+Shift+S`.
- A binding without a modifier is rejected unless its main key is a function
  or navigation key. An unmodified letter or digit is almost always
  accidental and would capture the user's typing system-wide, whereas
  `global-hotkey` explicitly supports function and navigation keys as
  stand-alone accelerators.
- Modifier aliases and the canonical modifier order live in one file,
  `crates/pixelgrab-contracts/data/hotkey_modifiers.json`. Rust embeds it with
  `include_str!`; `src/lib/hotkey/store.svelte.ts` imports the same file
  through the Vite `$contracts` alias. The TypeScript chord canonicaliser and
  the Rust parser therefore cannot drift.

### Hotkey ownership and registry (`src-tauri/src/hotkey`)

- The Rust `HotkeyRegistry` owns the bindings: it holds the OS registration
  handles, and `hotkey::store` persists the bindings atomically. The Svelte
  store in `src/lib/hotkey/store.svelte.ts` is an optimistic mirror only. It
  writes through IPC, adopts the bindings the backend returns, and re-reads
  them after a failed write; it never becomes the canonical state.
- `HotkeyRegistry::apply` is all-or-nothing. If the backend refuses any
  binding, every binding registered earlier in the same pass is unregistered,
  so the OS handles never diverge from the configured bindings. The status
  then reports the failing action as `conflicting_action`.
- The registry never holds its `bindings` lock while it locks `status` or
  calls the backend. `parking_lot::Mutex` is not reentrant, so a nested
  acquisition deadlocks. `set_paused` updates the flag and snapshots the
  bindings under the lock, releases it, and only then talks to the backend.
  `set_paused_resume_registers_all_current_bindings` guards this.
- A resume (`set_paused(false)`) that fails to register any binding
  unregisters every action and sets the in-memory paused flag back to
  `true`. A half-resumed state can then never leak OS handles, and the next
  toggle starts from a consistent paused state.

### Tauri global-shortcut backend (`hotkey::tauri_backend`)

- `TauriGlobalShortcutBackend::install` calls `handle.global_shortcut()`
  before storing the handle. If `tauri_plugin_global_shortcut` was not
  registered on the `Builder` before the `setup` hook, this panics at startup
  rather than failing on the first hotkey IPC call.
- `register` calls `global_shortcut().on_shortcut`, which blocks the caller
  while the plugin registers the chord on the main thread. If the OS rejects
  the chord, the plugin returns an error before recording the handler, so the
  backend updates its own id and action maps only after `on_shortcut`
  succeeds. The plugin error is replaced with the categorical
  `on_shortcut_failed`, so no upstream text crosses IPC.
- `parse_shortcut` replaces the `global-hotkey` parse error with
  `invalid_shortcut[len=N]`, where `N` is the length of the canonical string.
  The upstream message can repeat raw user input, which must not cross the
  IPC boundary.

### Hotkey persistence privacy (`hotkey::store`)

When the bindings file fails to parse, `try_load` logs only the file name,
never its full path, with the serde error and its category. The bindings
file lives outside the cache root, and the privacy rule forbids logging paths
outside it. The serde error itself carries no path because the file is
parsed from bytes already read.

### One dispatcher for capture entry points

Tray menu items, tray left-click, global hotkeys and second launches all call
`singleton::forward_to_existing_instance`. Capture intents go from there to
`ipc::capture_native`, which runs `recording::reject_while_recording` and the
session overlap guard. Every entry point therefore gets the same refusal
while a recording is active, without separate checks
([ADR-0013](0013-video-region-recording.md),
[ADR-0019](0019-windows-platform-drag-recording-and-tray-decisions.md)).

## Consequences

- A wire change must touch the Rust type, its TypeScript mirror and the
  tests on both sides; a change to only one side should fail CI.
- Adding a field to `CacheEntry` does not change the shelf wire shape until
  `ShelfCardView` is updated on purpose.
- Changes to modifier aliases or order go in the shared JSON file, never in
  one language only.
- Anyone editing `HotkeyRegistry` must keep the lock discipline and the
  rollback paths. A partially applied set of OS handles is a bug even if the
  in-memory bindings look correct.
- New hotkey error paths must produce categorical messages; the raw upstream
  `Display` is discarded.
- A new capture entry point must go through
  `singleton::forward_to_existing_instance` to inherit the recording and
  session guards.

## Alternatives

- Letting the frontend own hotkey state is rejected: the registry holds the
  OS handles, so a frontend copy could disagree with what is registered.
- Separate modifier tables in Rust and TypeScript are rejected because the
  two could drift (issue #46); the shared JSON file removes that risk.
- Sending the full `CacheEntry` to the shelf was rejected to keep
  cache-internal fields off the wire.
- The records did not capture alternatives for the remaining decisions.
