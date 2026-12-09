# UX audit against Shottr — 2026-12-09

Review base: `c0d2d19`. Scope: the capture overlay, annotation tools, export
quality, the editor window, and the main window, judged against how little
friction Shottr puts between "press the shortcut" and "a clean marked-up
image is on the clipboard". Design decisions are recorded in
[ADR-0015](../adr/0015-annotation-rendering-and-tools.md).

This is a source-level and browser-level review made on Linux. It is not a
packaged Windows acceptance run; see [Not verified](#not-verified).

## Findings and changes

### Export quality

| Finding                                                                                                                                    | Change                                                                                                                                        |
| ------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------- |
| Arrows, lines and rectangle edges were jagged (integer line stepping).                                                                     | Anti-aliased rasterizer built on per-annotation coverage masks.                                                                               |
| Text exported in a 5×7 ASCII bitmap font on a solid plate; accented characters exported blank; the preview used a different font and size. | Embedded Liberation Sans Bold, drawn in the annotation colour with a contrast outline. Preview and export use the same font file and metrics. |
| Blur was one 9×9 box pass, legible on high-DPI captures, and previewed as a dark rectangle.                                                | Three-pass blur (radius 12 by default) sampled from the frozen source; the preview shows the real blurred pixels.                             |
| Step numbers above 9 all exported as `9`.                                                                                                  | Multi-digit badges with a ring so they read on any background.                                                                                |
| Characters outside the embedded font differed between preview and export.                                                                  | Both substitute `?` from one coverage table that a Rust test checks against the font.                                                         |

### Capture overlay

| Finding                                                                                                                            | Change                                                                                      |
| ---------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------- |
| Toolbar, hints and actions were pinned to the edges of the whole virtual desktop, far from the selection on a multi-monitor setup. | One edit bar anchored to the selection (below, else above, else inside), clamped on screen. |
| No feedback on how large the selection is, and no way to place an edge precisely.                                                  | Live `W × H` label and a loupe with coordinates and pixel colour.                           |
| The selection could not be moved once drawn.                                                                                       | Drag it with the Select tool, nudge it with the arrow keys, resize with Alt+arrows.         |
| After Esc cleared the selection with a drawing tool active, dragging did nothing.                                                  | Dragging with no selection always starts a new one.                                         |
| Copy and Done did the same thing.                                                                                                  | One Done button (Enter); Ctrl+C still works.                                                |
| The toolbar flashed for an instant on every quick capture.                                                                         | The edit bar appears only when the user chose to edit.                                      |
| Right-click did nothing.                                                                                                           | Right-click backs out one step, like Esc.                                                   |

### Annotation editing

| Finding                                                                                           | Change                                                                               |
| ------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ |
| Five tools: arrow, rectangle, text, step number, blur.                                            | Added line, ellipse, pen, and highlighter.                                           |
| Dragging a rectangle, blur or text box up or to the left produced a broken shape.                 | Shapes are rebuilt from the fixed anchor each frame.                                 |
| A new shape could not be started inside an existing rectangle; the press grabbed the rectangle.   | Outlined shapes are hit on their stroke only.                                        |
| Undo stepped through tool and colour changes, and clicking an annotation left an empty undo step. | History holds only changes to the drawing.                                           |
| A capture opened with the Select tool, so the first drag did nothing visible.                     | A capture opens on the Arrow tool.                                                   |
| Text needed a dragged box and could not be edited afterwards.                                     | Click to type; double-click to edit; the box fits the text.                          |
| No precise adjustment or repetition.                                                              | Arrow-key nudge (Shift for 10), Ctrl+D duplicate, Shift constrains to 45° or square. |
| Arrow endpoints had no visible handles.                                                           | Tail and tip handles on arrows and lines.                                            |
| The highlighter would have inherited the red shape colour.                                        | The highlighter keeps its own colour, yellow by default.                             |

### Main window

| Finding                                                       | Change                                                                                             |
| ------------------------------------------------------------- | -------------------------------------------------------------------------------------------------- |
| The capture buttons did not say which shortcut triggers them. | Each button shows its live shortcut; the hint is hidden when shortcuts are paused or unregistered. |

## Evidence

Commands run on the review machine (Linux container):

| Command                                                                      | Result                                                                                  |
| ---------------------------------------------------------------------------- | --------------------------------------------------------------------------------------- |
| `pnpm ci:check`                                                              | Passed: Prettier, ESLint, svelte-check (0 errors), 286 tests in 27 files, script tests. |
| `cargo clippy --workspace --all-targets --features synthetic -- -D warnings` | Passed, no warnings.                                                                    |
| `cargo test --workspace --features synthetic`                                | Passed, 0 failures.                                                                     |
| `pnpm licenses:check`                                                        | Passed.                                                                                 |
| `pnpm build`                                                                 | Passed.                                                                                 |

Browser checks, run in headless Chromium against the Vite dev server with
the Tauri IPC replaced by a stub and a synthetic frame (no real capture):

- Selecting an area, the size label, the loupe, and the anchored edit bar
  rendered as intended, including with a negative desktop origin: a quick
  capture at WebView (100, 100) committed a crop at physical (-1500, 100).
- Every tool was drawn in the overlay. The annotation list from the
  resulting `request_commit` payload was deserialized by the Rust contracts
  and flattened over the same crop. Preview and export agreed on position,
  size, colour and text metrics for all ten kinds.
- Scripted gestures passed: quick capture commits with no edit bar; undo and
  redo; Esc then redraw; move and nudge the selection; right-click back-out;
  drawing inside a rectangle; select, nudge, duplicate, delete; double-click
  text re-edit.
- The editor window restored a scene containing every kind at 1200 px and at
  320 px wide without horizontal overflow.

Two defects found by these checks were fixed before commit: the text field
closed on the press that opened it, and re-editing replaced the text
instead of continuing it.

## Not verified

- No packaged Windows build was produced and `tests/native/acceptance.mjs`
  was not run. Its selectors (`tool-rectangle`, `undo`, `redo`, `selection`
  matching `1 annotation`, buttons named Save and Done) were kept, but that
  is a reading of the script, not a run.
- WebView2 behaviour is untested: the canvas blur filter used for the blur
  preview, reading pixel colour for the loupe from an asset-protocol image,
  and font loading from the bundled asset. If the loupe cannot read pixels
  it shows coordinates without a colour; if the font fails to load the
  preview falls back to Arial and text metrics can differ from the export.
- Mixed-DPI monitors and Windows text scaling were not exercised.
- The outstanding gaps in the
  [2026-10-02 workflow review](2026-10-02-shottr-workflow-review.md) remain.

## Still behind Shottr

Not attempted in this change: text recognition (OCR), scrolling capture,
window snapping when choosing an area, an on-screen ruler, and copying the
colour under the loupe. The shelf still asks for confirmation before
deleting a capture; that was a deliberate choice in an earlier change and
was left alone.
