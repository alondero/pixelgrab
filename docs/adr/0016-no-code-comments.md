# ADR-0016: No code comments

## Status

Accepted. Supersedes the CLAUDE.md rule that public Rust APIs carry `///`
docs, and removes `#![deny(missing_docs)]` from every crate.

## Context

An audit of every ordinary code comment (Rust `//` and `/* */`, TypeScript
and JavaScript `//` and `/* */`, Svelte markup and style comments) found
about 1,260 comment blocks spanning roughly 3,000 lines. Each was put in
one of four categories:

| Category        | Blocks | Meaning                                                                             |
| --------------- | -----: | ----------------------------------------------------------------------------------- |
| Tautology       |    847 | Restated what the code already said.                                                |
| Stale           |     86 | Described code, issues, or behaviour that no longer exist.                          |
| Excuse          |    116 | Justified a shortcut (swallowed errors, sleeps, duplicated mirrors, vacuous tests). |
| Decision record |    208 | Explained a non-obvious decision.                                                   |

Two thirds of the comments (847 of 1,257) added nothing, and a fifth of the rest were
wrong. The excuses did harm: a comment such as "best effort", "keep in
sync", or "for tests" let a shortcut survive review, and later changes
copied the pattern. The genuine decisions were scattered across files where
nobody looking at the architecture would find them.

Doc comments (`///`, `//!`, `/** */`) were not deleted in the same pass,
but the same reasoning applies to them. About 5,300 doc comments remain:
5,194 Rust doc blocks and about 110 TypeScript/JavaScript ones.

## Decision

### Comments are banned

New code carries no comments, doc comments included. Their content goes
where it belongs:

- A decision, platform quirk, ordering constraint, or invariant goes in an
  ADR. ADRs 0017–0022 hold the decision records found by the audit, grouped
  by boundary.
- A shortcut is filed as an issue and fixed, rather than explained. The
  audit's 116 excuse comments became issues #104–#119.
- Anything else is said by the code: names, types, tests, and smaller
  functions.

Only two kinds of comment are exempt:

- `// SAFETY:` blocks on `unsafe`, which CLAUDE.md still requires. Only plain
  `//` line comments qualify. A `SAFETY:` comment written as a doc comment
  (`///`, `//!`) or a block comment (`/* */`) is counted. Plain `//` lines
  directly following a `// SAFETY:` line count as part of its block.
- Comments that a tool reads as an instruction: `@ts-expect-error`,
  `@ts-nocheck`, `@ts-check`, `prettier-ignore`, `@vitest-environment`,
  `svelte-ignore`, `/// <reference …>`, single-tag JSDoc `@type {…}` or
  `@satisfies {…}` annotations, and shebangs.

ESLint directive comments (`eslint-disable*`, `eslint-enable`, `global`,
`exported`) are not exempt. The ESLint config sets
`linterOptions.noInlineConfig`, so inline directives have no effect, and an
`eslint-disable` comment cannot turn this rule off. Lint behaviour changes
only in `eslint.config.js`, where review sees it.

### Enforcement is a ratchet

Existing comments are counted per file and frozen. A file may lose comments
but never gain them. Both checks fail when a file holds more comments than
its baseline, and also when it holds fewer and the baseline has not been
lowered, so the baseline can only shrink.

- **TypeScript, JavaScript, Svelte:** the ESLint rule
  `pixelgrab/no-comments` (`scripts/lint/no-comments.mjs`) reports every
  comment, including Svelte markup and `<style>` comments. Existing
  violations are recorded with ESLint bulk suppressions in
  `eslint-suppressions.json`. ESLint itself rejects unused suppressions.
- **Rust:** clippy cannot express this lint, so
  `scripts/lint/check-rust-comments.mjs` lexes every tracked `.rs` file. It
  handles strings, raw strings, byte strings, char literals versus
  lifetimes, and nested block comments. Its baseline is
  `rust-comment-suppressions.json`, which uses the same shape as ESLint's
  file. CI runs it as the "Rust comment ratchet" step, and `pnpm lint` runs
  it locally.

After deleting comments, run `pnpm lint:prune-comments` to lower both
baselines. `--suppress-all` regenerates a baseline from scratch and exists
only for bootstrapping. Raising a count by hand defeats the ratchet and
should be rejected in review.

### Doc comments are ratcheted, not exempt

`#![deny(missing_docs)]` is removed from `pixelgrab-contracts`,
`pixelgrab-test-support`, and `pixelgrab` (src-tauri) so that doc comments
can be deleted. They are deleted with the same four-way audit as ordinary
comments: a doc comment that states a contract the signature cannot express
moves into an ADR or becomes a test. The rest are deleted.

## Consequences

- Reviewers no longer weigh comment accuracy, and code cannot rely on a
  comment to excuse itself.
- Rationale lives in `docs/adr/`, so changing a recorded decision means
  editing an ADR, which is visible in review.
- `cargo doc` output loses prose as doc comments are removed. PixelGrab
  publishes no library API, so nothing outside the repository depends on it.
- Two excuse comments remain because each is the only statement in an empty
  `catch` block, where ESLint's `no-empty` rule requires something. They
  remain until #108 is fixed. Two `SAFETY` blocks in
  `platform/windows/drag.rs` and `platform/windows/recording.rs` also
  contain decision text. That text should move to ADR-0019 when those
  blocks are next touched.
- HTML entry files, Markdown, YAML, and TOML are not linted for comments.

## Alternatives

- **Exempt doc comments.** Rejected by the owner. Doc comments had the same
  tautology rate as ordinary ones.
- **Delete every comment in one change.** Rejected: the diff would be too
  large to review, and the doc-comment audit needs the same care as the
  ordinary one.
- **A custom clippy lint via dylint.** Rejected: it would add a nightly
  toolchain and a build step to CI to do what a 200-line lexer already does.
- **One script for every language.** Rejected for TypeScript and Svelte,
  because an ESLint rule also reports comments in the editor and ESLint
  already implements bulk suppressions.
