# ADR-0013: Video region recording

## Status

Proposed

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
