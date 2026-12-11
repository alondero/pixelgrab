# ADR-0023: App shell, settings presentation and cross-platform theming

## Status

Accepted. Refines, without changing, [ADR-0021](0021-frontend-ui-annotation-preview-and-pin-window.md)
(frontend UI) and [ADR-0018](0018-cache-shelf-preferences-and-revision-decisions.md)
(shelf preferences).

## Context

The main window conflated two jobs. It was the capture library — the gallery
of recent screenshots you reopen, edit and drag out — and it also hosted the
settings, reached through a "Settings" / "Back to screenshots" button that
swapped the whole page. The settings surface itself was built from the
browser's form idiom: `fieldset` and `legend` boxes, hard-coded light
colours, a full-width blue corner button, a paragraph above a native
dropdown, and a 320 x 180 placement preview that owned more space than the
settings it illustrated.

Measured against the shipped 840 x 680 window, the settings view was 1572px
tall: 2.3 screens of content, so roughly 892px of scrolling to see settings
that were on screen by default. The controls also ignored the host
operating system entirely, because nothing declared a colour scheme and
every colour was a literal.

The frontend is shared. Tauri renders it in WebView2 on Windows, WKWebView
on macOS and WebKitGTK on Linux, and the architecture already treats macOS
and Linux as supported targets (see [ADR-0002](0002-platform-contracts.md)).
Styling that assumes Windows would have to be undone for every other
platform.

## Decision

### One shell, one purpose per destination

The main window gains a persistent left navigation rail with two
destinations, "Captures" and "Settings". The window keeps its single
purpose as the capture library; settings gets a permanent home instead of a
mode toggle. The rail replaces the "Settings" / "Back to screenshots"
button and the topbar.

### Grouped cards and rows, not form fieldsets

The settings surface is a grid of cards. Each card is a group ("Shelf
placement", "Card behaviour", "Hotkeys") and each setting is a row: a label
with an optional hint on the left, the control on the right. The
`pg-card` / `pg-row` primitives live in `src/lib/ui/theme.css` so both
the preferences and the hotkey feature render identical rows. The shared
page header (page width, title, subtitle) lives there as well, so the
shell and the settings page present their titles the same way.

The corner picker is a visual control: four miniature screen diagrams, each
with the shelf drawn flush against the edge it anchors to, so top and bottom
are distinguishable by shape and not only by colour. The placement preview
becomes a small inline thumbnail beside the picker instead of a 320 x 180
panel.

Dependent controls stay visible but disabled. The lifetime presets and
slider are always rendered and are disabled while auto-dismiss is off, so
the layout does not shift and the settings remain discoverable.

### Native controls, platform-neutral styling

Controls stay native — `<select>`, `<input type="range">`,
`<input type="checkbox">` — and the page declares `color-scheme: light
dark` and `accent-color`. Each platform therefore renders its own
widgets in its own theme, and no vendor-prefixed control styling is used,
because the styling would not survive the move to another webview.

Theming is token-driven from `src/lib/ui/theme.css`: a system font stack,
light and dark palettes selected by `prefers-color-scheme`, and one brand
accent. There are no Windows-only APIs in the settings surface.

### Failures are visible

The preferences store keeps the last failure and the settings surface
renders it as an alert that spans the settings grid, so a load, save or
flush failure is never silent. A successful write clears the error. The
alert carries `role="alert"` so assistive technology announces it.

The alert occupies one grid row, so a visible failure pushes the last card
past the bottom of the default window and the pane scrolls. The no-scroll
guarantee covers the default surface; a failure state is allowed to scroll,
and the surface before this change scrolled at all times.

### Apply as you go

Every control applies immediately, which the Rust core already did: it
updates the in-memory preferences, reapplies shelf placement and timer
configuration to the live shelf, and schedules a debounced disk write. The
Apply button is therefore removed — it is a web-form habit, not a desktop
one. The shell flushes the preferences document when the user leaves the
Settings view, so an immediate exit cannot lose a change.

The main window's default size is 1080 x 740 with a minimum of 640 x 520.
The minimum is 640 rather than the previous 320 because the navigation rail
is a fixed 168px; below that the content column cannot hold a settings row.

## Consequences

The settings surface fits without scrolling at the default window size and
100% text scaling. Below a 940px viewport the two-column grid collapses to
one column and the pane scrolls, which is the correct behaviour for a
window that small.

New settings are not free. Every added row increases the height of its
card, and the no-scroll guarantee holds only while the tallest card plus
the page header still fits the viewport. A setting that does not fit should
join an existing row rather than start a new card.

Text scaling above 100% increases row heights, so the no-scroll guarantee
covers 100% scaling only. The surface must not clip or overlap at 125%,
150% and 200% ([docs/ACCESSIBILITY.md](../ACCESSIBILITY.md)).

`SettingsPage` owns the grid; the preferences and hotkey components own
their rows and use `display: contents` so their cards become grid items
rather than being nested inside one grid cell.

`displayChord` in the hotkey store renders platform-appropriate modifier
names, so a binding reads "Ctrl+Shift+S" on Windows and "Cmd+Shift+S" on
macOS instead of exposing the canonical "CommandOrControl" token. It
covers the canonical "Super" modifier as well as the legacy "Meta"
spelling, and the rebind preview runs the same mapping, so the preview
reads "Ctrl+Shift+S" instead of the canonical token. The canonical token
is still what is stored and what the registry receives.

## Alternatives

- **A separate Settings window.** Rejected: it adds a second window
  lifecycle, focus rule and close policy to a tray-resident app, and
  duplicates the shell the rail already provides. It would also leave the
  main window as a one-page gallery, which is a smaller surface than a
  shell with two destinations.
- **Restyling the existing single column in place.** Rejected: the content
  is 2.3 screens tall. Only a multi-column layout with grouped cards makes
  it fit, and that needs the width the window now has.
- **Windows Fluent styling (Segoe UI Variable, Mica backdrop, the system
  accent colour).** Rejected: the frontend is shared with the macOS and
  Linux webviews, so system-specific backdrops and font stacks would have
  to be conditional per platform. The system font stack plus
  `prefers-color-scheme` achieves the same native feel everywhere.
- **Hiding the lifetime controls while auto-dismiss is off.** Rejected:
  hiding rows makes the surface jump and hides settings the user may want
  to configure in advance. Disabling keeps the layout stable.
- **Keeping the Apply button.** Rejected: the settings already apply, so
  the button only forced a disk flush. That flush now happens when the user
  leaves the settings view.
