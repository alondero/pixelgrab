# Accessibility

PixelGrab must be usable with the keyboard alone, must respect Windows text
scaling, must not rely on color for state, and must expose accessible names
for every interactive control. These expectations are enforced during
interaction tests and (where possible) by automated checks.

## Baseline requirements

Every interactive control MUST:

- Be reachable from a keyboard-only completion of the primary workflows
  (region capture, full-screen capture, edit, commit, shelf, drag, pin).
- Have a visible focus indicator when focused.
- Have an accessible name (`aria-label` or visible label text).
- Convey selected/active state through more than color alone — typically a
  border weight, fill, or shape change in addition to colour.
- Render at the default Windows text scaling of 100%, 125%, 150%, and 200%
  without overlap or clipped content.

The primary workflows are:

1. **Region capture** — tray or global shortcut → overlay → drag and release
   (commit), or hold Ctrl at release / choose Edit before sharing to annotate.
   Escape clears a crop or cancels the session.
2. **Full-screen capture** — tray or shortcut → immediate clipboard and shelf.
3. **Annotation** — toolbar shortcut selection (`V` select, `A` arrow,
   `L` line, `R` rectangle, `O` ellipse, `P` pen, `H` highlighter, `T` text,
   `N` step number, `B` blur) → drag → Enter. Arrow keys nudge the selected
   annotation, or the capture area when nothing is selected (Shift moves by
   10, Alt resizes the area). `Ctrl+D` duplicates, `Delete` removes,
   `Ctrl+Z` / `Ctrl+Shift+Z` undo and redo. Each tool button shows its
   key. Drawing itself needs a pointer.
4. **Shelf** — keyboard focus traversal to a card → `C` (copy) /
   `Ctrl+S` (save) / `P` (pin) / `Delete` (dismiss) / Enter or `E` (edit).
   Recent screenshots in the tray opens the companion gallery. Image buttons
   open the visual editor; its shortcuts do not intercept title/note input.
5. **Drag-out** — drag from the focused card to offer the card payload through
   the OLE drag pipeline.
6. **Video recording** — any region capture → `2` (or `M`, or Tab to the
   `Screenshot | Video` switch and use the arrow keys) → drag → `Enter` or
   **Record**. `1` returns to a screenshot. The chosen mode is a filled pill
   with a heavier icon stroke, and Video carries a record dot, so the state is
   not colour alone. The recording controls then offer Pause/Resume, Stop and
   Cancel.
7. **Overlay mode bar** — icon-only. Every control keeps an accessible name
   and a tooltip, the drag/Esc/Ctrl hints stay available to assistive
   technology as visually hidden text, and the edit toggle shows its pressed
   state with a fill and an inset ring.

## Accessibility properties of the v1 stack

- **Tauri shell** — the WebView inherits WebView2's accessibility tree. The
  application does not configure a custom focus-trap or intercept keyboard
  events at the OS level, so screen-reader and high-contrast announcements
  pass through unchanged.
- **Svelte components** — every button uses `<button>` rather than `<div>`,
  every icon-only control has either `aria-label` or a wrapping `<label>`,
  and the contextual toolbar uses `role="toolbar"` with
  `aria-orientation="horizontal"`.
- **Konva stage** — the canvas exposes its current selection as an
  `aria-live="polite"` region on a sibling element. The Konva scene itself
  is decorative — the canonical selection state lives in the Svelte store
  (`session.svelte.ts`) so a screen reader never has to interpret pixel
  layout from the canvas.
- **Escape behaviour** — Escape clears the active selection before
  dismissing the overlay. This protects a keyboard user from accidentally
  closing a session that contains a half-finished crop.
- **Tray menu** — every tray entry has a visible label that doubles as the
  accessible name. The hotkey hints show in the label so the user can
  reason about the shortcuts without hidden tooltips.
- **Settings surface** — every setting is a row with a visible label bound to
  its control, so the control's accessible name is the label the user can
  read. The corner picker is a group of toggle buttons, each with an
  accessible name ("Top left" and so on) and an `aria-pressed` state; the
  selected corner is also drawn as a filled shape, not only a colour change.
  Dependent controls stay in place and are disabled rather than hidden, so
  a keyboard user can reach them and discover that they are inactive.
  A preference that fails to load, save or flush is announced: the alert
  spans the settings grid and carries `role="alert"`.
  Controls are native elements, and the page declares `color-scheme`, so
  each platform renders them in its own theme.
- **Text scaling** — the settings surface is laid out to fit the default
  window without scrolling at 100% scaling. At 125%, 150% and 200% the rows
  grow and the pane scrolls; nothing is clipped or overlapped.

## Test seams

Accessibility expectations are enforced by the integration tests in two
places:

- `src/App.test.ts` asserts that every `<button>` in the main window has
  either text content or an `aria-label`. This is the first regression
  guard for the v1 surfaces.
- `src/lib/overlay/OverlayApp.svelte` is tested with `@testing-library/svelte`
  to confirm the selection bounding box reaches the live region.

Future tracers add per-tool assertions (text tool exposes both visible
label and `aria-label`, badge tool renders its number as accessible text,
etc.).

## Out of scope (today)

- Voice control — Windows Voice Access can drive the canvas toolbar via
  the keyboard layer described above, but we do not yet expose a dedicated
  Voice Access grammar.
- Custom screen-reader announcements for tray icon state changes — these
  arrive in tracer-15 once the accessibility test seam is hardened.
- High-contrast mode forced colours — placeholder asset — replaced when
  the designer hands off the v1 icon set.
