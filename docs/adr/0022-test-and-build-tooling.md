# ADR-0022: Test and build tooling implementation decisions

## Status

Accepted. Records implementation decisions previously held in code comments
(see [ADR-0016](0016-no-code-comments.md)). Refines, without changing,
[ADR-0004](0004-packaged-app-testing.md) (packaged and native acceptance).

## Context

The Svelte 5 frontend and the Rust workspace share data tables. Vitest runs
under jsdom, which lacks the canvas and some browser timing Konva and Svelte
rely on. Acceptance drives the packaged binary through WebdriverIO and,
opt-in, a real Windows desktop. Each tool has a non-obvious behaviour that
has already caused a shipped defect or a misleading test.

## Decision

- **Shared data** lives once, in `crates/pixelgrab-contracts/data/`: Rust
  embeds it at compile time and the frontend imports it through the
  `$contracts` alias (`vite.config.ts`, typed in `src/vite-env.d.ts`).
- **Runes only in compiled files.** In a plain `.ts` module `$state(...)`
  becomes an undefined global and the window throws on load (shipped twice,
  in the shelf and pin entrypoints). Rune modules are `*.svelte.ts`,
  enforced by `src/runes.test.ts`.
- **jsdom canvas.** `src/test-setup.ts` stubs `getContext` to return `null`
  because Konva calls it on construction.
- **Konva double.** `KonvaStage.test.ts` keeps `Stage.size()` drawing every
  layer synchronously, as production does, to catch draws against
  uninitialised layers.
- **Fake timers** beside Testing Library fake only `setTimeout` and
  `clearTimeout` and are restored in `finally`; `waitFor` polls with
  `setInterval`.
- **Fresh runtime.** After `vi.resetModules()`, `flushSync` is imported
  dynamically from the entrypoint's runtime (`src/pin.test.ts`); a static
  import flushes another runtime and sees stale DOM.
- **Redaction leak tests** use a thin, high-contrast, non-uniform secret
  (`annotation::tests::joint_text_and_blur_export_path`); a uniform block
  averages back to itself under any blur.
- **WebDriver handles.** tauri-driver reports a window's Tauri label as its
  handle, so `tests/e2e` helpers read labels with
  `browser.getWindowHandle()`.
- **Native acceptance** (`tests/native/acceptance.mjs`) drives the packaged
  production binary with real capture, clipboard, dialogs and OLE drag. It
  refuses to start under `CI`, off Windows, without a binary path or
  without `--real-desktop`. It drops only onto its own TopMost receiver
  (a new background process cannot take the foreground) after verifying it
  owns the drop point, never into the user's applications. Before dragging
  it waits for PixelGrab to own the press point, since a toast can cover the
  shelf, and otherwise fails naming the covering process.

## Consequences

New shared tables belong in contracts `data/`; copies in `src/` drift. Konva
doubles must keep the synchronous resize draw, fake-timer sets must stay
narrow, and leak tests must use a non-uniform secret.

Native acceptance stays a manual, controlled-desktop step; its guards are
part of the rule that CI never captures a real desktop.

## Alternatives

The records capture no others; the first is inferred from the alias:

- **Copy shared tables into the frontend:** one edit no longer reaches both.
- **Fake all timers:** stalls Testing Library polling.
- **Uniform secret block:** cannot reveal a leak.
- **Drop onto any window under a point:** could deliver test files into the
  user's applications.
