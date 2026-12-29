# ADR-0013: Video region recording

## Status

Accepted

## Context

Issue #84 extends region capture from still images to silent MP4 video. The
feature crosses the same boundaries as still capture, but adds a time-based
platform resource, pause-aware timestamps, larger durable assets, cancellation
cleanup, and media-aware shelf behavior.

## Decision

Recording uses the existing platform seam rather than frontend-native capture:
`PixelGrabPlatform::start_recording` returns a `RecordingSession` with
`pause`, `resume`, `stop`, and `state`. Dropping a session without stopping it
is cancellation and must not publish partial media.

A backend `RecordingOrchestrator` owns the single-active-session policy,
single-monitor region normalization, staging under `<cache_root>/recordings/`,
stop/commit handoff, and recovery after failure. Video cache entries contain
`capture.mp4`, `thumb.png`, `metadata.json`, and the usual `manifest.json`
publish sentinel. `CacheEntry::media_kind` distinguishes image and video while
`png_path` remains the preview asset path; video adds `media_path` and
`duration_ms`. Still images and videos share one cache quota, with a 1 GiB
default.

Windows native recording should use Windows Graphics Capture for frames and
Media Foundation `IMFSinkWriter` for silent H.264 MP4 encoding. The older
`xcap` 0.7 recorder does not expose the required pause/timestamp/region
control and its Windows video path is DXGI duplication rather than the required
WGC path, so the native implementation should use direct `windows` crate APIs
or a carefully evaluated newer capture dependency rather than treating xcap's
recorder as the owning abstraction. Frame timestamps must exclude paused time
and remain monotonic.

Synthetic CI uses a deterministic `SyntheticRecordingSession`. It validates
the same lifecycle and filesystem/cache contracts but deliberately does not
prove codec correctness; real WGC/Media Foundation playback remains packaged
native acceptance.

### Shipped implementation

The Windows recorder lives in
`src-tauri/src/platform/windows/recording.rs` and uses the `windows` crate
(0.61, already in `Cargo.lock` through `xcap`, so no new download):
Windows Graphics Capture for the frames, a D3D11 staging texture for the
region crop, and Media Foundation `IMFSinkWriter` for the H.264 MP4.

Colour is BT.709 limited range throughout. `platform/yuv.rs` converts frames
to planar I420 with the BT.709 luma weights (0.2126, 0.7152, 0.0722).
`COLOUR_TAGS` in the recorder sets the BT.709 matrix, primaries and transfer
function and the 16–235 nominal range on both the H.264 output type and the
I420 input type. Tagging the input type alone left the finished stream
untagged. The transfer function is the conventional tag for desktop video;
sRGB sample values are not re-encoded to the BT.709 curve.
`encoder_writes_a_playable_h264_mp4` reads the tags back from the finished
MP4. It needs Media Foundation, so it is ignored by default and the Windows CI
job runs it explicitly.

Recordings made before the conversion was corrected hold BT.601 samples in
an untagged stream. They are never rewritten. The private cache manifest
stores the matrix of `capture.mp4` and `source.mp4` as `videoMatrices`, and a
manifest without it means BT.601. A manifest that cannot be read fails the
export instead of guessing, and a metadata edit carries the matrices over.
[ADR-0024](0024-video-editing.md) describes how such footage is exported.

The sink writer is configured in the standard Media Foundation order:
`AddStream` declares the encoded H.264 output type (frame size, rate and an
average bitrate scaled to the region), `SetInputMediaType` declares the
I420 frames written to it, and the sink writer inserts the platform H.264
encoder between them. Every media-type GUID and attribute comes from the
`windows` crate; none is spelled out locally.

Windows Graphics Capture delivers a frame only when the screen changes, so
the recorder keeps the latest frame and encodes it on every frame interval.
A still screen therefore records for its real duration.

The recording control window and the pin window are created from `async`
IPC commands. Building a webview inside a synchronous command deadlocks
WebView2 on Windows; `src-tauri/tests/window_config.rs` guards this.

Recording is driven from one overlay: the overlay collects the region and
the backend hides the overlay before the native capture starts, so the
selection surface never appears inside the recording. The recording then
takes over the overlay's session (see "Session ownership" below). A small always-on-top control window (`recorder.html`),
sized in logical pixels for the recorded monitor, shows a `REC`/`PAUSED`
label, the elapsed time and the Pause/Resume, Stop and Cancel actions; it
sets `WDA_EXCLUDEFROMCAPTURE` (on the main thread, which owns the window) so
it stays out of the recording it controls.

A recorder whose worker exits without a stop request has failed; the
session then reports `Stopped`, the control window collects the outcome
through `stop`, and on a failed stop the backend leaves the window open
showing "Recording failed" until the user closes it. The capture monitor id
is the `HMONITOR` value, which the recorder matches against
`EnumDisplayMonitors`; `work_area.rs` tests that both enumerations agree.

### Choosing video in the overlay

Every region capture opens the same overlay with a `Screenshot | Video`
switch (`role="radiogroup"`) centred at the top of the primary display.
The entrypoint only picks the starting mode: the region hotkey, tray
"Capture Region" and the companion's Capture area start in Screenshot;
tray "Record Video", the companion's Record video button and
`--record-region` start in Video. `1` chooses Screenshot, `2` chooses
Video and `M` toggles, unless text is being typed or a modifier is held;
arrow keys move within the switch. Each new capture starts in its
entrypoint's mode; the overlay does not remember the last choice.

The mode is a frontend choice: the backend stamps the entrypoint's mode
on the capture, but `start_region_recording` accepts any selecting
session, so switching needs no IPC. In Video mode the stage runs with
`recordMode`: a release frames the area in **Ready-to-record** (red
frame, handles and move, arrow nudges) and nothing records until the
Record button or `Enter`. Annotation gestures, tool keys, `Ctrl+C` and
`Ctrl+S` do nothing. `Enter` on the focused mode switch also records (or
finishes a screenshot), because clicking the switch leaves focus there.
Switching keeps the selection; a still's annotations are hidden in Video
mode, not discarded, and return when the user switches back. Clearing the
area (`Esc` or right-click) discards them, as a recrop does in Screenshot
mode, because annotations are crop-local and cannot follow a new area;
while any are hidden, the Ready-to-record bar says that reselecting
discards them. Single-monitor clamping and even-dimension snapping
stay in `RecordingOrchestrator::start` (`normalize_video_region`); the
overlay does not yet clamp the frame live to one monitor.

### Session ownership

A recording is part of the single capture session, not a parallel one.
`SessionState` has three recording states, driven only by
`RecordingOrchestrator`, which pairs each native step with its transition:

```text
Selecting -> Recording <-> Paused -> Finalizing -> Cleanup -> Idle
Recording | Paused -> Cleanup -> Idle      (cancel, or a failed start)
```

`start` claims the session (`Selecting -> Recording`) before it acquires any
native resource, and releases the frozen still frame the overlay showed. A
start that fails after the claim walks the session back to `Idle`; one
refused before the claim leaves the overlay's selection to the caller, which
dismisses it because the overlay is already hidden. `stop` holds
`Finalizing` while the MP4 is finalized and committed, and always ends in
`Idle`, whether the commit succeeds or fails. `cancel_session` refuses the
recording states, because only the recording orchestrator can release the
native session and its staging files.

Because the recording states are busy, the existing overlap guard rejects a
capture or shelf reopen for exactly as long as a recording holds native
resources. `recording::reject_while_recording` runs first in
`capture_native` (every capture entrypoint: tray, global hotkeys, second
launches, the companion button) and in `open_revision_native`. It returns
`InvalidSessionState` with `RECORDING_BUSY_NOTICE` and sends that notice to
the recording control window (`pixelgrab://recording-notice`), which shows it
for a few seconds without taking focus. Callers do not raise the companion or
the tray error icon for this refusal.

### Shelf delivery

A video card delivers its MP4, never its thumbnail. `CacheEntry::delivery_file`
names the file every delivery path uses (the PNG of a still capture, the MP4
of a recording), and a video entry without its media path is an error.

- **Open** (`open_shelf_media`): the card's thumbnail, Enter, or its Open
  button hand the MP4 to the shell's `open` verb, so it plays in the default
  player. The synchronous command runs on Tauri's main thread, where COM is
  initialised for shell handlers.
- **Copy**: `PixelGrabPlatform::publish_file_clipboard` places the MP4 on
  the clipboard as a file list (`CF_HDROP`), which Explorer pastes as a copy.
- **Save As**: the dialog filters to MP4, and the file is copied to a hidden
  sibling and renamed into place, so a failure never leaves a truncated file.
- **Drag**: file formats only (ADR-0006).
- Pin is hidden on video cards. Edit opens the video editor
  ([ADR-0024](0024-video-editing.md)).

## Consequences

The backend can test lifecycle, cancellation, atomic cache publication, quota,
and restart recovery without a desktop or codec. The frontend has one stable
IPC lifecycle. Cache migration is additive because old image manifests default
to `media_kind = image`.

The Windows implementation is more complex than wrapping xcap: WGC capture,
format conversion, encoder fallback, and finalization must be implemented and
tested on real hardware. The UI must treat recording as a distinct active
operation so still-capture sessions and recording teardown cannot race.

## Alternatives

- Use xcap 0.7 `VideoRecorder`: rejected because it lacks pause/resume,
  timestamps, region control, encoding, and the required WGC implementation.
- Encode with ffmpeg or a bundled external process: rejected for v1 because it
  adds a large binary distribution, process lifecycle, and licensing/support
  surface when Media Foundation is available on Windows.
- Store videos outside the cache: rejected because shelf durability, quota,
  locks, eviction, and crash recovery would fork rather than reuse the cache
  invariants.
