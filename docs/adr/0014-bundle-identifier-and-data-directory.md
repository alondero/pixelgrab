# ADR-0014: Bundle identifier and per-app data directory rename

## Status

Accepted.

Amends the on-disk root path detail in
[ADR-0005](0005-cache-and-shelf.md) and
[ADR-0007](0007-cache-bounds-and-recovery.md); the cache layout,
persistence, and recovery decisions in those records are unchanged.

## Context

The Tauri bundle identifier was `com.pixelgrab.app`. Tauri warns
that an identifier ending in `.app` collides with the macOS
application bundle extension, so every `pnpm tauri:build` printed
the warning. The per-app data directory under `%LOCALAPPDATA%` was
hardcoded to the same string, independently of the Tauri
identifier.

## Decision

- The bundle identifier is `com.alondero.pixelgrab` (reverse-DNS
  from the project owner's handle).
- The per-app data directory is renamed to match:
  `%LOCALAPPDATA%\com.alondero.pixelgrab`. The cache, shelf
  preferences, hotkey bindings, and cache policy all resolve under
  this root exactly as before; only the directory name changed.
- The development launcher derives per-worktree identifiers from
  `com.alondero.pixelgrab.dev.<hash>` so dev builds still cannot
  collide with the resident production instance.

## Consequences

- Data written under `%LOCALAPPDATA%\com.pixelgrab.app` by earlier
  builds is orphaned: settings, shelf preferences, and cached
  captures are not migrated. This was accepted because the project
  is pre-release with a single user.
- The Windows installer identity changes, so builds from before
  and after this ADR must not be installed side by side; uninstall
  the old build first.

## Alternatives

- **Keep the data directory named `com.pixelgrab.app`.** Rejected:
  the owner preferred the on-disk root match the bundle identifier.
- **Migrate the old directory on startup.** Rejected: pre-release,
  single-user; a rename-with-fallback would add a permanent code
  path for a one-time event.
