# ADR-0022: Test and build tooling implementation decisions

## Status

Accepted. Records implementation decisions previously held in code comments
(see [ADR-0016](0016-no-code-comments.md)). Refines, without changing,
[ADR-0004](0004-packaged-app-testing.md) (packaged and native acceptance).

## Context

PixelGrab builds one frontend with Vite and Svelte 5 and one Rust workspace,
and several data tables must be identical on both sides. Its frontend tests
run in Vitest under jsdom, which lacks the canvas and some browser timing
that Konva and Svelte rely on. Its acceptance layers drive the packaged
binary through WebdriverIO and, opt-in, a real Windows desktop.

Each of these tools has a behaviour that is not obvious from the call site
and that has already caused a shipped defect or a misleading test. Those
rules were recorded beside the code until code comments were removed. This
ADR is now their home.

## Decision

### Shared data files

Data that Rust and TypeScript must agree on is owned by the
`pixelgrab-contracts` crate under `crates/pixelgrab-contracts/data/`. Rust
embeds it at compile time: `hotkey.rs` reads `hotkey_modifiers.json` with
`include_str!`, and `raster.rs` embeds the annotation font with
`include_bytes!` and tests `fonts/coverage.json` against that font. The
frontend imports the same files through the `$contracts` alias in
`vite.config.ts`, with their types declared in `src/vite-env.d.ts`. A single
edit to the file therefore changes both sides; there is no copy to keep in
sync.

### Svelte runes only in compiled files

Svelte 5 compiles runes only in `.svelte` and `.svelte.ts` files. In a plain
`.ts` module, `$state(...)` survives into the bundle as a call to an
undefined global and the window throws when it loads. This shipped twice:
the shelf entrypoint, and the pin entrypoint, whose window then never
rendered. Any module that uses a rune is named `*.svelte.ts`, and
`src/runes.test.ts` fails if a rune appears in any other non-test `.ts`
file under `src/`.

### Vitest environment

- jsdom does not implement `HTMLCanvasElement.getContext`, and Konva calls it
  during construction. `src/test-setup.ts` stubs it globally to return
  `null` so Konva-based components can mount in unit tests.
- The Konva test double in `src/lib/overlay/KonvaStage.test.ts` reproduces
  `Stage.prototype._resizeDOM`: `Stage.size()` synchronously draws every
  layer. Tests therefore see the same draw ordering as production and catch
  a draw against a layer that is not yet initialised.
- A test that needs fake timers alongside Testing Library fakes only
  `setTimeout` and `clearTimeout` (`RecordingHud.test.ts`), and restores real
  timers in `finally`. Testing Library's `waitFor` polls with `setInterval`;
  faking every timer would stall it.
- After `vi.resetModules()`, a dynamically imported entrypoint runs against a
  fresh Svelte runtime instance. The test imports `flushSync` dynamically
  from that same instance (`src/pin.test.ts`); a statically imported
  `flushSync` would flush a different runtime and the assertions would see
  stale DOM.

### Redaction leak tests

Blur leak tests place a thin, one-column, high-contrast "secret" under the
blur region and assert that no pure-secret pixel survives the flatten
(`annotation::tests::joint_text_and_blur_export_path`). A uniform secret
block would average back to itself under any blur, so it cannot detect a
leak.

### Packaged WebDriver acceptance

As ADR-0004 states, `tests/e2e/wdio.conf.ts` drives the packaged binary
(`dist-build/pixelgrab.exe`), not a development build. tauri-driver reports
a window's Tauri label as its WebDriver window handle, so the e2e helpers
read the current window label with `browser.getWindowHandle()`.

### Native Windows acceptance

- `tests/native/acceptance.mjs` drives the packaged production binary with
  real IPC, real capture, the Windows clipboard, native dialogs and OLE drag.
  It is opt-in and never runs in CI: it refuses to start when `CI` is set,
  on any platform other than Windows, without a binary path, or without the
  explicit `--real-desktop` flag.
- Native drag acceptance only drops onto its own TopMost WinForms receiver,
  and first verifies that the receiver owns the window under the drop
  point. It never drops into the user's own applications. The receiver is
  TopMost because a newly started background process cannot take the
  foreground.
- Before the drag starts, the script waits until PixelGrab owns the window
  under the press point, because a Windows notification toast can cover the
  shelf's corner until it times out. If the point stays covered, the script
  fails naming the covering process instead of dragging from it.

## Consequences

- A new table shared by Rust and TypeScript belongs in the contracts crate's
  `data/` directory, embedded by Rust and imported through `$contracts`;
  copying it into `src/` reintroduces drift.
- Renaming a `*.svelte.ts` module to `.ts`, or adding a rune to a plain
  module, fails `src/runes.test.ts` rather than a packaged window.
- Test doubles for Konva must keep its synchronous resize draw, or
  initialisation-order bugs pass unit tests.
- Tests that use fake timers must keep the fake set narrow and restore real
  timers.
- Leak tests must use a non-uniform secret; a test that passes with a
  uniform block proves nothing about redaction.
- Native acceptance remains a manual, controlled-desktop step; its guards
  are part of the privacy rule that CI never captures a real desktop.

## Alternatives

The records did not capture rejected alternatives, except where noted:

- **Copy shared tables into the frontend.** One edit would no longer reach
  both sides; the alias exists to avoid this.
- **Fake all timers.** Rejected in the records: it stalls Testing Library's
  polling.
- **A uniform secret block in leak tests.** Rejected in the records: it
  averages back to itself and cannot reveal a leak.
- **Drop onto any window under a fixed point.** Rejected in the records: it
  could deliver test files into the user's own applications.
