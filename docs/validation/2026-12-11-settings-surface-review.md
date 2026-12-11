# Settings surface review - 2026-12-11

## Scope

The main window's settings surface and the app shell that hosts it. The
request was that the settings stop looking like a web form, read as a
professional desktop surface, and show every setting without scrolling.

Change base: branch `sharper-morbid-hexagon`. Scope covers
`src/App.svelte`, `src/lib/settings/`, `src/lib/ui/`,
`src/lib/preferences/SettingsPanel.svelte`,
`src/lib/hotkey/HotkeyPanel.svelte`, `src/lib/hotkey/store.svelte.ts`,
`src-tauri/tauri.conf.json` and the documentation that describes them. The
decisions are recorded in
[ADR-0023](../adr/0023-app-shell-settings-and-cross-platform-theming.md).

## Before and after

Both measurements come from the same harness: the production binary is
launched with an isolated `LOCALAPPDATA`, Playwright connects to the
WebView2 debugging port, and the settings view is opened through the real
`pixelgrab://secondary-launch` path. The harness is committed at
`tests/native/settings-layout.mjs` and can be re-run with:

```powershell
pnpm test:native:layout target/release/pixelgrab.exe
```

| Measurement               | Before                  | After           |
| ------------------------- | ----------------------- | --------------- |
| Settings content height   | 1572px                  | 685px           |
| Pane viewport height      | 680px                   | 740px           |
| Screens of content        | 2.3                     | 0.93            |
| Space below the last card | none; the pane scrolled | 55px            |
| Horizontal overflow       | none                    | none            |
| Settings groups           | 7 `fieldset` boxes      | 3 grouped cards |
| Apply button              | present                 | removed         |

The before state was a single 640px column of `fieldset`/`legend` boxes
with hard-coded light colours, a full-width blue corner button, a
paragraph above a native dropdown and a 320 x 180 placement preview.

The two heights are measured the same way: from the top of the pane to the
bottom of the last card. Before, the document itself scrolled, so the
content height was the document scroll height. After, the pane scrolls
internally and the navigation rail stays fixed, so the content height is
the offset of the last card inside the pane.

## Behaviour checked

- Clicking a corner in the visual picker updates the persisted preference
  and the live placement preview. Driven through the real binary: the
  picker moved `bottom_right` to `top_left` and the preview followed,
  proving the path from the click through `update_shelf_preferences` to
  the Rust store and back to the view. Re-run against the final binary of
  this round: the corner stored by the Rust core moved from `bottom_right`
  to `top_left`, the preview followed, the button reported
  `aria-pressed="true"`, and no error banner appeared.
- Every setting that was visible before is still visible. The lifetime
  presets and slider were previously hidden while auto-dismiss was off;
  they are now always rendered and disabled, so the layout does not shift.
- Leaving the settings view flushes the preferences document to disk. The
  shell calls `commitPreferences` on every navigation away, including the
  `revision-opened` event.
- The corner picker exposes each corner as a toggle button with an
  accessible name and an `aria-pressed` state, and the selected corner is
  drawn as a filled shape as well as a colour change.
- The window resizes without horizontal overflow at 1080px, 1000px, 960px
  and the 640px minimum. Below 940px the grid collapses to one column and
  the content pane scrolls; the navigation rail stays fixed.
- Text scaling was measured by setting the root font size to 125%, 150%
  and 200% of the browser default. Rows grow and the pane scrolls; nothing
  overlaps, is clipped, or overflows horizontally. The rail wordmark
  truncates rather than overflowing.

## Review round

An independent review of the pull request returned `REQUEST_CHANGES` with
three blocking findings and two advisories. All five were addressed in the
same branch.

| Finding                                                                    | Fix                                                                                                                                                                               |
| -------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| The lifetime slider had no accessible name                                 | The row label is now a `<label for="lifetime-slider">`, and the panel test asserts `getByRole("slider", { name: /lifetime/i })`                                                   |
| Preference load, save and flush failures were invisible                    | The store keeps the last error and clears it on a successful write; the panel renders it as a `role="alert"` banner that spans the settings grid                                  |
| The rebind preview showed the canonical chord instead of the keys          | The preview runs through `displayChord`, which now maps the canonical `Super` modifier as well as the legacy `Meta` spelling, and unit tests cover the Windows and Apple branches |
| The layout harness skipped the child-overflow check when the pane scrolled | The check now excludes only the scrolling `.content` pane and fails on any other overflowing element                                                                              |
| The shared page header styles were duplicated in two components            | `.page`, `.page-head h1` and `.page-sub` moved into `src/lib/ui/theme.css`                                                                                                        |

The refined harness check immediately caught a real clip. The rail logo was
a fixed 26px box, so at 150% and 200% text scaling the glyph was cut off and
the brand block overflowed. The logo now scales with the root font size, and
the harness passes at 1080, 1000, 960 and 640 pixels and at 125%, 150% and
200% root font size, with no overflowing element and no horizontal overflow.

The failure banner was rendered against the production binary with a seeded
failure. It spans both columns of the settings grid and sits above the shelf
placement card, so it is never a half-width item.

The error banner is only visible when a preference operation has failed, so
the no-scroll measurement above was taken in the healthy state, where 35px
of the 740px pane are unused. The banner occupies one grid row, so a visible
failure scrolls the pane; the measured cost is 34px at the default window
size.

## Commands run

| Check                                              | Result                                                                                      | What remains unproven                                       |
| -------------------------------------------------- | ------------------------------------------------------------------------------------------- | ----------------------------------------------------------- |
| `pnpm install --frozen-lockfile`                   | Passed                                                                                      | -                                                           |
| `pnpm ci:check`                                    | Passed; 27 files, 317 tests                                                                 | -                                                           |
| `pnpm ci:rust`                                     | Passed; workspace suite, no failures                                                        | -                                                           |
| `pnpm licenses:check`                              | Passed; 31 dependencies                                                                     | -                                                           |
| `pnpm build`                                       | Passed                                                                                      | -                                                           |
| `pnpm tauri:build`                                 | Passed; MSI and NSIS bundles                                                                | -                                                           |
| `pnpm test:native:layout`                          | Passed; the layout harness exits zero at every size and scale                               | -                                                           |
| Settings layout against the production binary      | Passed; 685px in a 740px pane, no overflow                                                  | Visual review on a physical desktop at each display scale   |
| Corner picker against the production binary        | Passed; preference and preview both updated                                                 | -                                                           |
| Text scaling at 125/150/200% root font size        | Passed; no overlap, clip or horizontal overflow                                             | Scaling as applied by Windows DPI rather than the root font |
| Child overflow check against the production binary | Passed; no overflowing element at 1080, 1000, 960 or 640 pixels, or at 125/150/200% scaling | -                                                           |

## Remaining acceptance limits

- The macOS and Linux webviews were not exercised. The styling avoids
  Windows-only APIs and uses a system font stack, `color-scheme` and
  `prefers-color-scheme`, but that is a design argument, not a
  measurement. `displayChord` shows "Cmd" on Apple platforms and "Ctrl"
  elsewhere; the Apple branch is covered by unit tests, but no Apple
  build was launched.
- Windows display scaling changes the device pixel ratio, not the CSS
  viewport, so the layout is expected to be unchanged. That was not
  measured on hardware.
- The failure banner scrolls the pane by 34px at the default window size.
  The healthy surface leaves 35px of the 740px pane unused, which is less
  than the 55px a banner row costs, so the failure state cannot preserve
  the no-scroll guarantee. ADR-0023 records that as the intended behaviour.
- The measurement harness is committed at
  `tests/native/settings-layout.mjs` and fails the build if the settings
  surface stops fitting the default window, starts overflowing
  horizontally, or if any element other than the scrolling pane overflows
  its own box. It drives the production binary, so it needs a built
  executable. It writes its profile and its artifacts to the operating
  system temporary directory by default, so a run leaves nothing in the
  repository; `--out` redirects the artifacts. The `fixtures/local/**`
  path stays excluded from ESLint so that scratch artifacts cannot fail
  `pnpm lint`.
- The "Could not load recent screenshots" message visible in the captured
  gallery comes from a cold, isolated cache root in the harness profile.
  It is the shelf data path and is unchanged by this work.
- Packaged acceptance against Explorer and the user's target applications
  is still governed by
  [the checked-in workflow review](2026-10-02-shottr-workflow-review.md)
  and is not re-established here.
