# ADR-0021: Frontend UI, annotation preview and pin window implementation decisions

## Status

Accepted. Records implementation decisions previously held in code comments
(see [ADR-0016](0016-no-code-comments.md)). Refines, without changing,
[ADR-0011](0011-v1-native-workflow-hardening.md) (pin windows),
[ADR-0013](0013-video-region-recording.md) (overlay mode switch) and
[ADR-0015](0015-annotation-rendering-and-tools.md) (preview and export
parity).

## Context

The annotation editor has two renderers: Konva draws the live preview in the
overlay WebView, and `pixelgrab_contracts::raster` paints the exported image.
ADR-0015 requires them to produce the same picture. Several small geometric
rules make that true, and each is easy to break from one side only.

The editor's state lives in `src/lib/annotation/store.svelte.ts`. Its undo
history, selection and toolbar style interact in ways a user notices at once
when they are wrong: an undo that does nothing, a highlighter that turns red,
a click that leaves a stray shape.

Pins (ADR-0011) are separate borderless TopMost WebView windows. The native
window, the Rust `PinRegistry` and the cache lock registry each own part of a
pin's lifetime, and the pin's Svelte content has to cooperate with pointer
capture inside a frameless window.

These decisions were recorded beside the code until code comments were
removed. This ADR is now their home.

## Decision

### Preview and export parity

- `src/lib/annotation/shapes.ts` holds the pure annotation geometry shared by
  the store, the canvas preview and the tests. Its constants (palette, stroke
  widths, font sizes, halo widths, line height, arrowhead proportions, badge
  sizes) mirror `crates/pixelgrab-contracts/src/raster.rs` and change in both
  files together. All geometry there is in crop-local physical pixels
  (ADR-0003).
- Each Konva builder in `src/lib/overlay/annotationNodes.ts` mirrors a
  painter in `raster.rs`: the same arrowhead, corner radii, embedded font and
  a real blur of the pixels underneath. Builders work in crop-local physical
  pixels; the owning Konva layer applies the crop offset and the
  physical-to-CSS scale.
- **Arrow shaft.** The shaft stops inside the head, at 0.85 of the head
  length from the tip (`raster::paint_arrow`, `arrowHead` in `shapes.ts`), so
  the shaft's round cap never pokes past the tip.
- **Text baseline.** `raster::paint_text` centres the font's
  ascent/descent box in each line box, the same rule Konva uses for the
  preview, so exported text sits where the preview showed it.
- **Badge numerals.** `raster::paint_centered_label` lays the label out at the
  origin, measures the inked glyph bounds, then shifts so the ink, not the
  advance box, is centred in the disc. Digits therefore look optically
  centred. The preview approximates this with Konva's centred alignment in
  the badge's box.
- **Blur support.** `raster::paint_blur` blurs a working window of the region
  expanded by the kernel's full reach (radius × three passes, clipped to the
  image), then writes back only the region. Every output pixel sees exactly
  the samples a whole-image blur would, so region edges are neither darkened
  nor skewed.
- **Blur preview.** `blurredCanvas` in `annotationNodes.ts` converts three box
  passes of half-extent `r` into the equivalent Gaussian
  `sigma = sqrt(((2r + 1)^2 - 1) / 4)` for the canvas `blur()` filter, and
  draws a margin of `ceil(3 * sigma)` real neighbouring source pixels around
  the region so the preview does not fade to transparent at the edges.

### Undo history

`annotationStore` owns the editor's view of the capture: active tool, active
style, annotation list, badge counter, selection and history.

- History covers only document changes: a drawn shape, a restyle, a
  deletion, a transform, a z-order change. Choosing a tool or the next-draw
  colour or size never enters history, so Ctrl+Z always undoes the last
  visible edit rather than stepping back through toolbar clicks.
- Each change pushes the pre-mutation snapshot onto `past`; `undo` moves the
  current state to `future` and restores the popped snapshot, and `redo`
  mirrors it. Any new change clears `future`, discarding the obsolete redo
  branch. `past` is capped at 256 entries.
- A snapshot (`Snapshot`) holds only the annotation list and the selection.
  The active tool and next-draw style are toolbar state and are never
  restored. The badge counter is session-scoped and deliberately survives
  undo and redo, so a redrawn badge continues the sequence instead of reusing
  a number.
- `snapshotOf` takes `$state.snapshot` of the annotations and stores the
  selection `Set` as an id array. History entries are therefore plain,
  deep-copied values outside Svelte reactivity; holding proxy references
  would let later live edits silently rewrite history.
- Pointer-move frames mutate only the uncommitted `draft`, never the
  committed list, so drawing does not flood history.
- A transform (`beginTransform`) or multi-select translate
  (`beginTranslateSelection`) pushes one snapshot at gesture start, so the
  whole drag is one undo entry. `updateTransform` and
  `updateTranslateSelection` project from the geometry and cursor captured at
  gesture start (total delta), never from the previous frame, so the result
  depends only on the current cursor and accumulates no drift.
- `dropHistoryIfUnchanged`: a press that never moved (a plain click to
  select) is not an edit. If the annotations are unchanged at gesture end,
  the entry opened at gesture start is discarded, so the next undo never
  appears to do nothing.

### Toolbar style state

- The highlighter keeps its own remembered colour (`highlightColor`), apart
  from the shape colour, because a highlighter is almost always yellow while
  shapes are drawn in red. `setTool` swaps the highlighter colour in when the
  highlighter is picked up and restores the shape colour when it is put down.
  White is never used as the highlighter colour, because a white multiply
  highlight is invisible; it falls back to yellow.
- The colour and stroke shown for a selection (`SelectionColorState`,
  `SelectionStrokeState`) are tri-state. `null` means nothing is selected and
  the toolbar shows and edits the next-draw style. `"mixed"` means the
  selection spans several values and the toolbar shows a mixed indicator. A
  concrete value means every selected annotation agrees. A style edit on a
  selection applies to every selected annotation as a single history entry.

### Handles and hit-testing

- `handlesFor` exposes only the handles meaningful for each geometry. Arrows
  and lines get their two endpoints (`tail`, `tip`): they have no
  axis-aligned box to maintain, so the eight-handle contract does not apply.
  Rectangle, ellipse, highlight and blur get the eight conventional resize
  handles. Text, numbered badges and freehand strokes are translate-only,
  because text and badge size follow the size preset. Every geometry also
  supports a body-drag `move` handle.
- `hitsAnnotation` in `shapes.ts` treats rectangles and ellipses as outlines:
  only the stroke, within a tolerance, grabs the pointer, so the user can
  still start drawing inside an outlined shape. Highlight, blur and text are
  solid and are grabbed anywhere in their box.

### Stage gestures and the inline text editor

In `src/lib/overlay/KonvaStage.svelte`:

- With a drawing tool active, a press on an existing annotation is ambiguous
  until the pointer moves. `pendingSelectId` records the annotation under the
  press. A click without a drag produces a degenerate draft, which is
  discarded, and the annotation is selected instead; a drag draws a new shape
  over it.
- `layer.destroyChildren()` also destroys the Shift-marquee rectangle, so
  `rerenderSelection` recreates the marquee node on every redraw. Without
  this, later marquee gestures silently do nothing.
- The mousedown that opens the inline text editor calls `preventDefault`, so
  the browser does not move focus back to the page; otherwise the textarea
  would blur, and so commit and close, before the first key lands.
- `focusOnMount` moves the caret to the end of the text immediately and again
  on the next animation frame. Re-editing continues the existing text: the
  double-click that opened the editor leaves the browser's word selection in
  the field, and the first keystroke would otherwise replace the text.
- While an IME composition is active (`isComposing`), Enter and Escape belong
  to the IME and do not commit or cancel the annotation text.

### Overlay mode switch

ADR-0013 makes the `Screenshot | Video` switch a radio group. In
`onModeSwitchKeyDown` (`src/lib/overlay/OverlayApp.svelte`) arrow keys move
between the modes and are stopped from propagating, because on the stage
they would nudge the area. Clicking the switch leaves focus on it, so Enter
there still records (or finishes) an existing area, as everywhere else in
the overlay. The stage's own Enter handling ignores events whose target is a
button, so Enter is not handled twice.

### Shelf card accessibility

A shelf card (`src/lib/shelf/ShelfCard.svelte`) is a composite widget. The
focusable card element owns single-key shortcuts while its child buttons
stay independently tabbable. `role="region"` is the chosen accessible
grouping. Svelte cannot infer this interaction, so its
`a11y_no_noninteractive_tabindex` and
`a11y_no_noninteractive_element_interactions` warnings are suppressed
deliberately on that element.

### Pin windows

- **Ownership.** The native pin window owns its on-screen position and size.
  `src/lib/pin/PinWindow.svelte` renders at viewport scale and routes every
  gesture to the Rust `PinRegistry` as a `PinCommand`; a drag inside the
  content becomes a `drag` command. `apply_pin_command` applies the updated
  transform to the native window and re-emits the view model as
  `pixelgrab://pin-viewmodel`.
- **Pointer capture.** A pin starts a window drag with `setPointerCapture`,
  which retargets `pointerup`, and therefore `click`, to the capturing
  element. `onPointerDown` does not start a drag when the press lands on a
  button or the context menu, or those controls' clicks never fire. The
  close button once did nothing for this reason; `PinWindow.test.ts` covers
  it.
- **Double-click.** Double-clicking a pin closes it, alongside Escape and the
  visible close button, as the pin specification lists. Reset to 100% lives
  only in the context menu.
- **Capacity before lock.** `PinRegistry::open` checks `MAX_PINS` before
  acquiring the cache `Pin` lock. The lock is an external resource, and a
  refused open must not charge a reference on it. The check and the insert
  take the registry mutex separately, so concurrent opens can still exceed
  the cap by the number of racing requests; this is accepted.
- **Window failure rolls back.** If `create_pin_window` fails, `open_pin`
  closes the registry entry so the `Pin` lock is released. A pin without a
  window would be invisible and unclosable.
- **Re-anchoring.** When a display change leaves a pin wholly outside the
  work-area union, `pixelgrab_contracts::pin::reanchor` snaps each axis just
  inside the work area: to its origin when the pin is past the near edge or
  larger than the work area, to the far edge when it is past the far edge.
  The previous cursor-relative offset is not preserved, because it is
  undefined once the pin is outside every work area. A pin that still
  overlaps the work area is left where it is.

### Companion and Save As

- `request_capture` is the companion's capture button. `capture_native`
  hides the companion window, so when the capture fails (and no recording is
  in progress) `request_capture` shows and focuses the `main` window again.
  Its error and retry controls must not disappear with the hidden window.
- `save_capture_as` appends `.png` when the chosen path does not already end
  in `png`, compared case-insensitively so `screenshot.PNG` is kept. The
  native dialog filter only restricts the displayed list, not a typed name;
  any other extension is kept and `.png` is appended after it.

## Consequences

- A change to any rendering constant or painter in `raster.rs` needs the
  matching change in `shapes.ts` or `annotationNodes.ts`, and the reverse.
  Parity is not enforced by a test; the browser comparison in ADR-0015 has to
  be re-run.
- Anything added to the annotation store must decide whether it is document
  state (in `Snapshot`, undoable) or toolbar state (not). Adding the tool,
  style or badge counter to snapshots would make undo step through toolbar
  clicks or reuse badge numbers.
- New gestures must snapshot once at start, project from that start, and
  drop their history entry when nothing changed.
- Any new control inside a pin must be a `button` or sit inside the
  `role="menu"` element, or pointer capture will swallow its click.
- Pin windows are created after the registry entry; any new failure between
  `PinRegistry::open` and a visible window must close the entry.
- Konva's `destroyChildren` destroys every node on a layer, including
  long-lived ones such as the marquee; they must be recreated.

## Alternatives

- **Preserve the cursor-relative offset when re-anchoring a pin.** Rejected:
  the offset is undefined once the pin is outside every work area.
- **Reset 100% on double-click.** Rejected: the pin specification makes
  double-click a dismissal route; reset stays in the context menu.
- **Eight resize handles on arrows and lines.** Rejected: a segment has no
  axis-aligned box to maintain during a resize.
- **Undo through tool and style changes.** Rejected: Ctrl+Z would appear to
  do nothing while it stepped back through toolbar clicks.
- **Restore the badge counter on undo.** Rejected: a redrawn badge would
  reuse a number already shown to the user.
- **Hit-test outlined shapes across their interior.** Rejected: the user
  could not start a new shape inside an existing rectangle or ellipse.
