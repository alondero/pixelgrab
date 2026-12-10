# ADR-0020: Hotkey and IPC wire implementation decisions

## Status

Accepted. Records implementation decisions previously held in code comments
(see [ADR-0016](0016-no-code-comments.md)).

## Context

Rust owns the canonical IPC wire types (`pixelgrab-contracts`, `src-tauri`);
TypeScript mirrors them in `src/lib/ipc/` and `src/lib/shelf/types.ts`.
Nothing links the two at compile time, so drift appears only at runtime
unless tests on both sides pin the same shape.

Global hotkeys cross a second boundary: the OS registration handles held
through `tauri-plugin-global-shortcut` must never disagree with the configured
bindings, and a user-typed binding is untrusted input that must not leak
through errors or logs.

## Decision

### Wire shape

- Wire structs use camelCase fields; enum tags and unit variants use
  snake_case. `src-tauri/tests/ipc_contracts.rs` and
  `src/lib/ipc/types.test.ts` pin the same serialised shapes, so a one-sided
  change fails CI. The annotation palette is pinned the same way
  (`annotation_palette_and_stroke_widths_are_pinned`, `AnnotationToolbar.test.ts`).
- `shelf::ShelfCardView` is a hand-written projection of `CacheEntry` that
  keeps cache-internal fields off the wire; a new `CacheEntry` field is sent
  only if added on purpose. `shelf_card_view_round_trips` checks omissions.
- `Annotation::blur` still sets the colour and stroke its rasterizer ignores,
  so every variant has one shape for IPC and revision metadata.
- `NOTICE_EVENT` in `RecordingHud.svelte` must equal `RECORDING_NOTICE_EVENT`
  in `recording::hud`; it carries non-error notices such as a refused capture.
- In `ipc::commands::commit_body`, `to_shelf` and `save_as` are independent:
  `save_as` writes an extra loose PNG and does not change the shelf entry's
  `png_path` in `CommitOutcome`.

### Hotkey grammar (`pixelgrab_contracts::hotkey`)

- `parse_binding` accepts `,` as well as `+` as a separator, as
  `global-hotkey` does.
- A binding without a modifier is rejected unless its key is a function or
  navigation key: an unmodified letter or digit is usually accidental and
  would capture typing system-wide.
- Modifier aliases and order live only in
  `crates/pixelgrab-contracts/data/hotkey_modifiers.json`, shared by the Rust
  parser and `src/lib/hotkey/store.svelte.ts`. Separate tables were rejected
  because they drifted (issue #46).

### Hotkey registry and backend (`src-tauri/src/hotkey`)

- `HotkeyRegistry` owns the bindings, holding the OS handles while
  `hotkey::store` persists atomically. The Svelte store is an optimistic
  mirror that adopts the backend's answer; frontend ownership was rejected
  because it could disagree with what is registered.
- Registration is all-or-nothing. A refused binding in `apply` rolls back the
  pass and reports `conflicting_action`; a failed resume unregisters every
  action and returns to paused. A partial set of OS handles is a bug.
- The `bindings` lock is never held while locking `status` or calling the
  backend, because `parking_lot::Mutex` is not reentrant
  (`set_paused_resume_registers_all_current_bindings` guards this).
- `TauriGlobalShortcutBackend::install` touches the plugin eagerly so a
  missing plugin registration panics at startup, not on the first hotkey call.
  `register` updates its maps only after `on_shortcut` succeeds, since the
  plugin fails before recording the handler.
- Hotkey errors are categorical (`on_shortcut_failed`; `invalid_shortcut`
  with only the canonical string's length), because upstream text can repeat
  user input. `hotkey::store::try_load` logs only the bindings file's name and
  the serde error, because the file lives outside the cache root.

### One dispatcher for capture entry points

Tray menu items, tray left-click, global hotkeys and second launches all call
`singleton::forward_to_existing_instance`, which routes capture through
`ipc::capture_native` and its recording and session-overlap guards, so every
entry point refuses alike during a recording
([ADR-0013](0013-video-region-recording.md),
[ADR-0019](0019-windows-platform-drag-recording-and-tray-decisions.md)).

## Consequences

A wire change touches the Rust type, its mirror and both sides' tests;
modifier changes go only in the shared JSON file. Edits to `HotkeyRegistry`
must keep the lock discipline and rollback paths, and new hotkey error paths
must discard upstream `Display` text. A new capture entry point must go
through `forward_to_existing_instance` to inherit the guards.

## Alternatives

Frontend-owned hotkey state, per-language modifier tables and sending the
full `CacheEntry` to the shelf were rejected for the reasons given above. The
records did not capture alternatives for the remaining decisions.
