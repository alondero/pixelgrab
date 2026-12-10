# ADR-0021: Frontend UI, annotation preview and pin window implementation decisions

## Status

Accepted. Records implementation decisions previously held in code comments
(see [ADR-0016](0016-no-code-comments.md)). Refines, without changing,
[ADR-0011](0011-v1-native-workflow-hardening.md) (pin windows),
[ADR-0013](0013-video-region-recording.md) (overlay mode switch) and
[ADR-0015](0015-annotation-rendering-and-tools.md) (preview and export
parity).

## Context

Konva draws the annotation preview and `pixelgrab_contracts::raster` paints
the export; ADR-0015 requires the same picture, and each geometric rule is
easy to break from one side. The editor store's history, selection and
toolbar style fail visibly when wrong. Pins (ADR-0011) are frameless
TopMost windows whose lifetime is split between the native window,
`PinRegistry` and the cache lock registry.

## Decision

### Preview and export parity

- Constants follow ADR-0015 (`src/lib/annotation/shapes.ts` mirrors
  `raster.rs`). Each builder in `src/lib/overlay/annotationNodes.ts`
  mirrors a `raster.rs` painter in crop-local physical pixels (ADR-0003);
  only the owning Konva layer applies crop offset and CSS scale.
- The arrow shaft (`raster::paint_arrow`, `arrowHead`) ends inside the head
  so its round cap never passes the tip.
- `raster::paint_text` centres the ascent/descent box in each line box, as
  Konva does. `raster::paint_centered_label` centres badge digits by inked
  bounds; the preview approximates with Konva's centred alignment.
- `raster::paint_blur` blurs a window expanded by the kernel's full reach and
  writes back only the region, so edges match a whole-image blur. The
  preview (`blurredCanvas`) uses the equivalent Gaussian sigma and a margin
  of real source pixels, so it does not fade at the edges.

### Editor store

`annotationStore` (`src/lib/annotation/store.svelte.ts`):

- History records only document changes; tool and next-draw style never
  enter it, so Ctrl+Z always undoes a visible edit. A `Snapshot` holds only
  annotations and selection as deep-copied plain values (`snapshotOf`),
  since reactive proxies would let later edits rewrite history. The badge
  counter survives undo so badges never reuse a number. New changes clear
  redo; `past` is bounded.
- Pointer moves touch only the `draft`. Gestures (`beginTransform`,
  `beginTranslateSelection`) snapshot once at start and project each frame
  from start geometry plus total delta: one undo entry, no drift.
  `dropHistoryIfUnchanged` discards the entry of a gesture that changed
  nothing, so a click never leaves an empty undo.
- The highlighter remembers its own colour (`highlightColor`, swapped by
  `setTool`), usually yellow while shapes are red; white falls back to
  yellow because a white multiply is invisible.
- Selection colour and stroke (`SelectionColorState`,
  `SelectionStrokeState`) are tri-state: `null` edits next-draw style,
  `"mixed"` shows a mixed indicator. Restyling a selection is one entry.
- `handlesFor`: arrows and lines get endpoint handles (no axis-aligned box);
  rectangle, ellipse, highlight and blur get eight; text, badges and
  freehand only translate, as size follows the preset. All support `move`.
- `hitsAnnotation` grabs rectangles and ellipses only near the stroke, so a
  shape can be started inside them; highlight, blur and text are solid.

### Stage, text editor and overlay keys

- `KonvaStage.svelte`: with a drawing tool, a press on an annotation
  (`pendingSelectId`) selects it on click and draws over it on drag.
  `destroyChildren` also destroys the Shift-marquee, so `rerenderSelection`
  recreates it or later marquees silently fail.
- The text editor's opening mousedown prevents default, or the textarea
  blurs and commits before the first key. `focusOnMount` puts the caret at
  the end, now and next frame, so re-editing does not replace the
  double-click word selection. Enter and Escape belong to the IME while
  `isComposing`.
- `onModeSwitchKeyDown` (`OverlayApp.svelte`): arrow keys on the ADR-0013
  radio group switch mode and do not propagate, since on the stage they
  nudge the area. Enter on the switch still records or finishes; the stage
  ignores Enter aimed at a button so it is not handled twice.
- `ShelfCard.svelte` is a composite `role="region"`: the card owns
  single-key shortcuts and its buttons stay tabbable, so
  `a11y_no_noninteractive_tabindex` and
  `a11y_no_noninteractive_element_interactions` are suppressed deliberately.

### Pin windows

- The native window owns position and size; `PinWindow.svelte` sends every
  gesture to `PinRegistry` as a `PinCommand`, and `apply_pin_command`
  updates the window and re-emits `pixelgrab://pin-viewmodel`.
- `setPointerCapture` retargets `click`, so `onPointerDown` never drags from
  a button or the context menu (the close button once failed;
  `PinWindow.test.ts` enforces it).
- Double-click, Escape and the close button close a pin, per the pin
  specification; reset to 100% is only in the context menu.
- `PinRegistry::open` checks `MAX_PINS` before taking the cache `Pin` lock so
  a refusal never charges it. Racing opens may exceed the cap (check and
  insert lock separately); accepted.
- If `create_pin_window` fails, `open_pin` closes the entry to release the
  lock; a windowless pin is invisible and unclosable.
- `pixelgrab_contracts::pin::reanchor` moves a pin wholly outside the
  work-area union just inside it, per axis: to the origin when past the near
  edge or larger than the work area, else to the far edge. Overlapping pins
  stay put.

### Companion and Save As

- `capture_native` hides the companion, so a failed `request_capture` (no
  recording in progress) re-shows and focuses `main` to keep error and retry
  visible.
- `save_capture_as` appends `.png` unless the path ends in `png`
  (case-insensitive), since the dialog filter does not constrain typed
  names; other extensions are kept before it.

## Consequences

Any `raster.rs` painter or constant change needs its `shapes.ts` or
`annotationNodes.ts` counterpart, and the reverse. No test enforces parity;
the ADR-0015 browser comparison must be re-run.

New store state must be classed as document (`Snapshot`) or toolbar state;
new gestures snapshot once, project from the start and drop unchanged
entries; long-lived Konva nodes must be recreated after `destroyChildren`.
New pin controls must be a `button` or inside `role="menu"`, and any new
failure between `PinRegistry::open` and a visible window must close the
entry.

## Alternatives

- **Keep the cursor offset when re-anchoring:** undefined outside every work
  area.
- **Reset 100% on double-click:** the specification makes it a dismissal.
- **Eight handles on segments:** no axis-aligned box to keep.
- **Undo tool and style changes:** Ctrl+Z would appear to do nothing.
- **Restore the badge counter on undo:** visible numbers would repeat.
- **Interior hit-testing of outlines:** users could not draw inside them.
