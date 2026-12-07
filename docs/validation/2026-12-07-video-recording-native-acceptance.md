# Video region recording native acceptance - 2026-12-07

## Scope

Review base: `2b9863d` plus the uncommitted video recording work in this
worktree (issue #84, ADR-0013). The goal was a recording path that works on
a real Windows desktop, not only against the synthetic session, and video
shelf cards that hand the MP4 to other applications.

Environment (sanitised): Windows 11 build 28120, one 3840x2160 monitor at
150% scaling, WebView2 158. Build: `pnpm build`, then `cargo build --release
--features custom-protocol`.

## Defects found by running the real path

Each defect below had a failing test before its fix.

| Defect                                                                                          | Effect                                                                                 | Test                                                                   |
| ----------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- | ---------------------------------------------------------------------- |
| `MONITORENUMPROC` callback took the device context as the monitor                               | Monitor enumeration was always empty; every recording failed, and work areas were lost | `work_area::tests::native_enumeration_finds_every_capture_monitor`     |
| Sink writer stream declared as raw I420, a wrong I420 GUID, buffers sized from the media type   | First frame write failed with `E_INVALIDARG`; no H.264 stream                          | `recording::tests::encoder_writes_a_playable_h264_mp4` (ignored in CI) |
| A frame was encoded only when the screen changed                                                | A still screen produced a near-empty video                                             | `frame_due` unit tests; native `mvhd` duration assertion               |
| `ShelfQueueCard` carried no media fields                                                        | Video cards reached the shelf as images                                                | `recording_cache::video_shelf_card_carries_media_identity_on_the_wire` |
| Pin window and recording controls were built inside synchronous commands                        | WebView2 deadlocked; the pin page stayed on `about:blank`                              | `window_config::commands_that_create_windows_are_async`                |
| `src/pin.ts` used `$state` outside a Svelte module                                              | Pin window threw on load and rendered nothing                                          | `src/pin.test.ts`, `src/runes.test.ts`                                 |
| Pressing the pin's close button started a pointer-captured window drag                          | The close button and context-menu items never received their click                     | `PinWindow.test.ts` pointer handling                                   |
| Recording controls hid failures, had no Cancel or text state, and were sized in physical pixels | A failed recording vanished silently; controls clipped at 150%                         | `RecordingHud.test.ts`, `recording::hud::tests`                        |
| Copy, Save As and drag on a video card read the card's thumbnail                                | Users received a still PNG instead of their recording                                  | `video_delivery.rs`; native Copy check                                 |

## Native harness defects

The OLE drag block had never passed on this branch. Three harness faults
hid each other, and the app was not at fault:

- The `drag` fixture was DPI-unaware, so physical coordinates were clamped
  to the logical screen and the press missed the shelf.
- Helpers start with `windowsHide`, and Windows applied that `SW_HIDE` to
  the receiver form's first show, so the form was invisible and another
  application received the drop. The fixture now shows the form explicitly
  and makes it topmost.
- The harness now refuses to drag unless PixelGrab owns the press point
  and the receiver owns the drop point, so a test drop cannot reach the
  user's own applications.

## Evidence

| Behaviour                                       | Command or procedure                                                      | Result                                                                                           |
| ----------------------------------------------- | ------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| Rust format, clippy, synthetic tests            | `pnpm ci:rust`                                                            | Passed: 594 tests in 27 suites                                                                   |
| Frontend format, lint, types, tests             | `pnpm ci:check`; `pnpm exec eslint .`                                     | Passed: 261 tests, 0 type errors, no lint warnings                                               |
| Frontend build, licences, agent infrastructure  | `pnpm build`, `pnpm licenses:check`, `node scripts/check-agent-infra.mjs` | Passed                                                                                           |
| Real Media Foundation H.264 encoding            | `cargo test -p pixelgrab --features synthetic --lib -- --ignored encoder` | Passed                                                                                           |
| Full native acceptance, all blocks in one run   | `pnpm test:native <exe> --real-desktop` (build before video delivery)     | Passed: still capture, editor, pins, OLE drag to an external window, recording cancel and record |
| Record, pause, resume, stop; cancel             | same run                                                                  | 4003 ms wall with 1538 ms paused gave a 2667 ms video; cancel left no card                       |
| Independent decode of a recorded MP4            | `ffprobe -count_frames`, `ffmpeg -f null`, frame sampling                 | H.264, 480x330, 30 fps, 81 frames 33.3 ms apart, clean decode, coral pixels                      |
| Video card Copy places the MP4 on the clipboard | `pnpm test:native <exe> --real-desktop --only=recording`                  | Failed before the fix (no file list); passed after: one file, the MP4                            |

One earlier full run failed once at "Recording controls did not open" and
did not recur in the next run; the harness now reports the overlay text,
recording status, and open pages if it happens again.

## Remaining gaps

- Native drag of a video card was not completed: the run stopped at the
  harness guard because another window covered the shelf while the desktop
  was in use. Rerun `--only=recording` on an idle desktop.
- Open in the default player is covered by synthetic tests only; the
  harness does not launch a media player.
- Issue #84 surface not delivered: region border window, `Ctrl+Alt+R` stop
  hotkey, recording-aware tray menu, session-state integration and the
  concurrent-capture notice, auto-stop safeguards (duration, disk space,
  display change), finalize-on-exit, Ready-to-record handles, and the
  1 GiB quota.
- The encoder is the sink writer's default (software) transform; hardware
  encoding through `IMFDXGIDeviceManager` is not configured.
- The H.264 stream does not carry BT.709 colour tags; players assume them.
- Multiple monitors, mixed scaling and negative monitor origins were covered
  by unit tests only.
