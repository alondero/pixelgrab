# Research: Cross-Platform Screen Video Capture & MP4/H.264 Encoding Architecture

**Ticket:** [#79](https://github.com/alondero/pixelgrab/issues/79) (Parent map: [#78](https://github.com/alondero/pixelgrab/issues/78))  
**Date:** 2026-12-04  
**Status:** Complete

## Executive Summary & Recommendation

For PixelGrab's v1 Windows screen recording (single-monitor rectangular region at 30 fps, cursor capture, Pause/Resume, excluded border/control bar) and future macOS/Linux portability:

1. **Platform Seam:** Add `start_recording(&self, request: &RecordingRequest) -> PlatformResult<Box<dyn RecordingSession>>` to [`PixelGrabPlatform`](../../src-tauri/src/platform/contract.rs) (defaulting to `Unsupported`, matching `start_drag` in [ADR-0006](../adr/0006-external-drag.md)), paired with a sibling `RecordingSession: Send + Sync` trait (`pause`, `resume`, `stop`, `state`). `SyntheticPlatform` implements this with a deterministic `SyntheticRecordingSession` for `--features synthetic` CI tests.
2. **Windows v1 Capture + Encoding:** Use native **Windows Graphics Capture (`WGC`)** (`IGraphicsCaptureItemInterop::CreateForMonitor`, `Direct3D11CaptureFramePool::CreateFreeThreaded`, `IsCursorCaptureEnabled = true`) feeding **Media Foundation `IMFSinkWriter`** (`MFVideoFormat_H264` into `.mp4`, with `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS` + `MF_SINK_WRITER_D3D_MANAGER` for GPU-accelerated encoding and automatic fallback to Windows' inbox `CLSID_CMSH264EncoderMFT`).
3. **Why Not `xcap` / `openh264` / `ffmpeg`:**
   - `xcap` 0.7 (already used for still capture) has only experimental/WIP `video_recorder()` support and abstracts away direct D3D11 texture-to-`IMFSinkWriter` zero-copy, `IsCursorCaptureEnabled`, and `IsBorderRequired` control.
   - `openh264` (`openh264-rs`) compiles from bundled source by default (which lacks Cisco's MPEG-LA patent coverage unless dynamically downloading Cisco's prebuilt binary) and is CPU-only.
   - `ffmpeg-next` / bundled `ffmpeg` sidecar adds ~30–80+ MB to the installer (conflicting with PixelGrab's `opt-level = "z"`, `lto = true` release profile) and introduces GPLv2+ copyleft taint if built with `libx264`.
   - Native OS encoders (`IMFSinkWriter` on Windows, `AVAssetWriter`/VideoToolbox on macOS) add **0 bytes** of codec binary bloat, avoid GPL taint, and rely on OS-supplied H.264 licensing.
4. **Overlay Exclusion:** Apply `SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)` (`0x00000011`, Windows 10 2004+) to PixelGrab's region border and floating control bar windows so they remain visible on-screen but are omitted from WGC monitor frames.
5. **Pause/Resume Timing:** Drop frames while paused and subtract accumulated pause duration from monotonic `SystemRelativeTime` timestamps (`pts = (t_frame - t_start) - paused_total_hns`) so `IMFSinkWriter` (and future `AVAssetWriter`) writes a seamless, contiguous MP4 timeline.

---

## 1. Platform Abstraction Seam (`PixelGrabPlatform` + `RecordingSession`)

### Constraints from Existing Architecture
- [ADR-0002](../adr/0002-platform-contracts.md) establishes `PixelGrabPlatform: Send + Sync + Any` in [`src-tauri/src/platform/contract.rs`](../../src-tauri/src/platform/contract.rs) so the orchestrator can be wrapped in `Arc` and tested on any host via `SyntheticPlatform` (`--features synthetic` in [`src-tauri/Cargo.toml`](../../src-tauri/Cargo.toml)).
- [ADR-0006](../adr/0006-external-drag.md) established the pattern for optional/gradual capabilities: add a method on `PixelGrabPlatform` whose default implementation returns `PlatformErrorKind::Unsupported`, and keep wire/IPC types in `pixelgrab-contracts`.

### Recommended Trait Design
Unlike `capture()` (single-shot) or `start_drag()` (synchronous modal loop), screen recording is **long-lived and stateful** (`Idle -> Recording <-> Paused -> Finalizing -> Completed`). Putting `pause_recording()` / `stop_recording()` directly on `PixelGrabPlatform` would force every backend to manage global mutable session maps.

Instead, add one factory method to `PixelGrabPlatform` and a sibling session trait:

```rust
// In pixelgrab-contracts (serde-compatible wire types):
// RecordingRequest { monitor_id, region: PhysicalBounds, fps: u32, capture_cursor: bool, output_path: PathBuf }
// RecordingResult  { output_path: PathBuf, duration_ms: u64, frame_count: u64, width: u32, height: u32 }
// RecordingState   { Recording, Paused, Stopped }

pub trait RecordingSession: Send + Sync {
    fn pause(&self) -> PlatformResult<()>;
    fn resume(&self) -> PlatformResult<()>;
    fn stop(self: Box<Self>) -> PlatformResult<RecordingResult>;
    fn state(&self) -> RecordingState;
}

// On PixelGrabPlatform:
fn start_recording(&self, _request: &RecordingRequest) -> PlatformResult<Box<dyn RecordingSession>> {
    Err(PlatformError::new(
        PlatformErrorKind::Unsupported,
        "platform does not support video recording",
    ))
}
```

**Why this fits PixelGrab:**
- **RAII lifetime safety:** `stop(self: Box<Self>)` consumes the session; dropping an un-stopped `RecordingSession` (e.g., on app exit or panic) cleanly tears down the WGC `GraphicsCaptureSession` and finalizes/cleans up the `IMFSinkWriter`.
- **`SyntheticPlatform` testability:** `SyntheticPlatform` returns a `SyntheticRecordingSession` backed by `Arc<Mutex<...>>` state and an injected/monotonic clock, allowing CI (`pnpm ci:rust` with `--features synthetic`) to test start/pause/resume/stop state transitions, elapsed duration math (excluding paused intervals), and output file registration without a desktop session or GPU.
- **No future lock-in:** `start_recording` takes `RecordingRequest` and returns a boxed session, which works equally well for synchronous WGC/ScreenCaptureKit setup or future Linux portal negotiation.

---

## 2. Windows v1: Options Comparison

| Criterion | Native: WGC + `IMFSinkWriter` | Crates: `xcap` + `openh264` + `mp4` | `ffmpeg-next` (dynamic/static) | Bundled `ffmpeg` CLI Sidecar |
| :--- | :--- | :--- | :--- | :--- |
| **Binary Size Impact** | **~0 KB** (OS DLLs: `mfplat.dll`, `mfreadwrite.dll`, `d3d11.dll`) | ~2–4 MB (`openh264` C++ static build) | ~15–40+ MB (static) or DLL distribution | **~30–80+ MB** extra binary in installer |
| **H.264 Patent / Royalty** | **Covered by OS** (Windows inbox/driver MFT) | **Uncovered** if compiled from source via default `source` feature; covered only if using Cisco's runtime-downloaded binary | **Uncovered** (`libx264` has no patent license; `openh264` same as left) | **Uncovered** unless using OS MediaFoundation backend |
| **OSS License Compatibility (MIT)** | **MIT-safe** (system APIs) | **MIT/BSD-2-Clause** (`openh264` source) | **GPLv2+ taint** if `libx264` (`--enable-gpl`) is linked; LGPLv2.1+ otherwise | **GPLv2+ taint** if distributing `--enable-gpl` binary with `libx264` |
| **Hardware Acceleration** | **Yes** (DXGI/D3D11 GPU textures via `IMFDXGIDeviceManager` + inbox `CMSH264EncoderMFT` fallback) | **No** (CPU-only software encode + CPU frame copies) | Possible via `h264_mf` / `nvenc`, complex setup | Possible via `h264_mf`, extra IPC/pipe overhead |
| **30 fps Region + Cursor** | **Native** (`IsCursorCaptureEnabled = true` + GPU crop to region) | `xcap` `video_recorder` is WIP/experimental; cursor/region support varies by platform | Needs separate capture source (cannot capture screen alone cleanly without `gdigrab`/`ddagrab`) | `gdigrab` (misses cursor/layered windows or slow) / `ddagrab` (complex) |
| **Pause / Resume** | **Clean** (drop frames while paused, adjust `IMFSample` PTS) | Manual frame gating + muxer timestamp adjustment | Manual frame gating | Difficult over stdin/pipe without restarting or complex filtergraphs |
| **`WDA_EXCLUDEFROMCAPTURE`** | **Supported** (WGC honours display affinity natively) | Depends on underlying backend | `gdigrab` / `ddagrab` behaviour varies | Same as `ffmpeg-next` |

### Key Primary-Source Findings Behind the Comparison

1. **`xcap` 0.7 (currently in `src-tauri/Cargo.toml`):**
   - `xcap` provides `Monitor::capture_image()` for screenshots and an experimental/WIP `Monitor::video_recorder()` streaming `Frame` structs over an `mpsc::Receiver` ([docs.rs / crates.io `xcap`](https://crates.io/crates/xcap), [`nashaofu/xcap`](https://github.com/nashaofu/xcap)).
   - Using `xcap` for video would still require copying CPU `RGBA` frames into an encoder (`openh264` + `mp4`) and gives PixelGrab no direct control over `GraphicsCaptureSession.IsBorderRequired`, `IMFDXGIDeviceManager` GPU zero-copy, or WGC `SystemRelativeTime` timestamps.
2. **H.264 Licensing & `openh264` / `ffmpeg`:**
   - **OpenH264:** Cisco's source code is BSD 2-Clause, and Cisco pays MPEG-LA/Via LA royalties **only** for Cisco's precompiled binary downloaded directly from Cisco's servers with end-user control ([Cisco OpenH264](https://github.com/cisco/openh264), [OpenH264 Binary License](http://www.openh264.org/BINARY_LICENSE.txt)). However, the Rust `openh264` crate's `openh264-sys2` defaults to the `source` feature (compiling from bundled source via `cc`), which does **not** carry Cisco's binary royalty coverage unless switched to `libloading` + runtime download ([`openh264-rs`](https://github.com/ralfbiedert/openh264-rs)).
   - **FFmpeg + `libx264`:** FFmpeg is LGPLv2.1+ by default, but `libx264` is GPLv2+ and requires `--enable-gpl`, which places the entire combined work under the GPL ([FFmpeg Legal](https://ffmpeg.org/legal.html)). This is incompatible with PixelGrab's MIT license (`Cargo.toml`: `license = "MIT"`).
3. **Windows Media Foundation (`IMFSinkWriter`) H.264:**
   - Windows 8+ includes the inbox software H.264 encoder MFT (`CLSID_CMSH264EncoderMFT`, `{6CA50344-051A-4DED-9779-A43305165E35}`) ([Microsoft Learn: H.264 Video Encoder](https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-encoder)).
   - Setting `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS = TRUE` and `MF_SINK_WRITER_D3D_MANAGER` (`IMFDXGIDeviceManager`) on the `IMFSinkWriter` attribute store enables hardware-accelerated H.264 MFTs with zero-copy `ID3D11Texture2D` input via `MFCreateDXGISurfaceBuffer`, while automatically falling back to the inbox software MFT if no hardware encoder is available ([Microsoft Learn: `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS`](https://learn.microsoft.com/en-us/windows/win32/medfound/mf-readwrite-enable-hardware-transforms), [`MF_SINK_WRITER_D3D_MANAGER`](https://learn.microsoft.com/en-us/windows/win32/medfound/mf-sink-writer-d3d-manager), [`MFCreateDXGISurfaceBuffer`](https://learn.microsoft.com/en-us/windows/win32/api/mfapi/nf-mfapi-mfcreatedxgisurfacebuffer)).

---

## 3. Windows v1 Architecture Details

### A. Capture Pipeline (WGC)
1. **Monitor Target:** Resolve the target `HMONITOR` from `RecordingRequest::monitor_id` and create a `GraphicsCaptureItem` via `IGraphicsCaptureItemInterop::CreateForMonitor` (`IID_IGraphicsCaptureItemInterop = 3628E81B-3CAC-4C60-B7F4-23CE0E0C3356`) ([Microsoft Learn: `IGraphicsCaptureItemInterop`](https://learn.microsoft.com/en-us/windows/win32/api/windows.graphics.capture.interop/nn-windows-graphics-capture-interop-igraphicscaptureiteminterop)).
2. **Free-Threaded Frame Pool:** Call `Direct3D11CaptureFramePool::CreateFreeThreaded` with `DirectXPixelFormat::B8G8R8A8UIntNormalized` and `numberOfBuffers = 2` so `FrameArrived` runs on a background worker thread without requiring a WinRT `DispatcherQueue` ([Microsoft Learn: `Direct3D11CaptureFramePool.CreateFreeThreaded`](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.direct3d11captureframepool.createfreethreaded)).
3. **Cursor & Capture Border:**
   - Set `GraphicsCaptureSession.IsCursorCaptureEnabled = true` (Windows 10 2004+, Build 19041) ([Microsoft Learn: `IsCursorCaptureEnabled`](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.iscursorcaptureenabled)).
   - Note on Windows 11 yellow/colored capture border: `GraphicsCaptureSession.IsBorderRequired = false` (Build 20348+) requires the `graphicsCaptureWithoutBorder` capability in an MSIX `Package.appxmanifest` and `GraphicsCaptureAccess.RequestAccessAsync(Borderless)` ([Microsoft Learn: `IsBorderRequired`](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.isborderrequired)). For an unpackaged Win32/Tauri app, the OS capture border remains visible unless packaged with that capability.
4. **Region Cropping & Even Dimensions:**
   - WGC captures the full `HMONITOR` texture (`ID3D11Texture2D`). On each frame, crop to `RecordingRequest::region` on the GPU using `ID3D11DeviceContext::CopySubresourceRegion` into a staging/render-target `ID3D11Texture2D` sized to the region.
   - **Important H.264 constraint:** H.264 4:2:0 / NV12 requires **even** width and height. Clamp `(width & !1, height & !1)` (minimum 2x2) when configuring the output texture and `IMFSinkWriter` media types.

### B. Encoding Pipeline (`IMFSinkWriter`)
1. Initialize Media Foundation (`MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET)`).
2. Create an `IMFAttributes` store with:
   - `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS = TRUE`
   - `MF_SINK_WRITER_D3D_MANAGER = IMFDXGIDeviceManager` (bound to the same `ID3D11Device` used by WGC)
   - `MF_SINK_WRITER_DISABLE_THROTTLING = TRUE` so `WriteSample` does not block the WGC `FrameArrived` callback ([Microsoft Learn: `IMFSinkWriter::WriteSample`](https://learn.microsoft.com/en-us/windows/win32/api/mfreadwrite/nf-mfreadwrite-imfsinkwriter-writesample)).
3. Call `MFCreateSinkWriterFromURL` with a `.mp4` path ([Microsoft Learn: Sink Writer Tutorial](https://learn.microsoft.com/en-us/windows/win32/medfound/tutorial--using-the-sink-writer-to-encode-video)).
4. Configure output media type (`MFVideoFormat_H264`, `MF_MT_FRAME_SIZE`, `MF_MT_FRAME_RATE = 30/1`, `MF_MT_AVG_BITRATE`, `MF_MT_INTERLACE_MODE = Progressive`) and input media type (`MFVideoFormat_ARGB32` / `MFVideoFormat_RGB32` matching `B8G8R8A8` D3D11 texture; Media Foundation's Color Converter / Video Processor MFT handles BGRA→NV12 conversion).
5. On each frame, wrap the cropped `ID3D11Texture2D` with `MFCreateDXGISurfaceBuffer`, attach to an `IMFSample`, set `SetSampleTime` / `SetSampleDuration`, and call `WriteSample`. On `stop()`, call `IMFSinkWriter::Finalize()` to write the MP4 `moov` atom.

### C. FFI Policy Alignment (ADR-0006 & ADR-0011)
- [ADR-0006](../adr/0006-external-drag.md) and [ADR-0011](../adr/0011-v1-native-workflow-hardening.md) reject a direct `windows` crate dependency in `pixelgrab` due to `#[implement]` macro churn across `windows` crate versions, preferring hand-rolled COM vtable shims (as in [`src-tauri/src/platform/windows/drag.rs`](../../src-tauri/src/platform/windows/drag.rs)).
- **Classic COM (`IMFSinkWriter`, `IMFAttributes`, `IMFMediaType`, `IMFSample`, `IMFDXGIDeviceManager`, `ID3D11Device`):** Cleanly hand-rollable with raw `#[repr(C)]` vtables, identical in style to `drag.rs`.
- **WinRT (`WGC`):** `WGC` is a WinRT API (`IInspectable`, `RoGetActivationFactory`, `WindowsCreateStringReference`, plus a `TypedEventHandler` COM callback for `FrameArrived`). Hand-rolling the `WGC` + `TypedEventHandler` vtables is feasible (~500–700 lines) and preserves zero `windows` crate dependency in `src-tauri/Cargo.toml`. If WinRT delegate boilerplate becomes too error-prone during implementation, `windows-core` (ABI-only, without `#[implement]` macros) is the narrowest fallback, isolated strictly inside `platform::windows::recording`.

### D. Exclusion of Region Border & Floating Control Bar (`WDA_EXCLUDEFROMCAPTURE`)
- Call `SetWindowDisplayAffinity(hwnd, 0x00000011)` (`WDA_EXCLUDEFROMCAPTURE`, introduced in Windows 10 version 2004) on the Tauri/Win32 `HWND`s for the recording region border overlay and the floating control bar ([Microsoft Learn: `SetWindowDisplayAffinity`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity)).
- **Requirements & behaviour:**
  - The `HWND` must be a top-level window belonging to the current process (true for PixelGrab's Tauri windows).
  - The windows render normally on the physical monitor for the user, while WGC omits them completely from captured frames (underlying desktop content shows through).

### E. Pause/Resume Frame Timing
- Use 100-nanosecond (`hns`) units (`1s = 10_000_000 hns`; 30 fps frame duration = `333_333 hns`).
- Track `start_hns: Option<i64>`, `pause_started_hns: Option<i64>`, `paused_total_hns: i64`, and `last_pts_hns: i64`.
- **On `pause()`:** Record `pause_started_hns = Some(now_hns())`. Incoming frames are discarded (do not call `WriteSample`).
- **On `resume()`:** Add `now_hns() - pause_started_hns` to `paused_total_hns` and clear `pause_started_hns`.
- **On frame arrival (when `Recording`):**
  - `pts = (frame_time_hns - start_hns) - paused_total_hns`
  - Clamp `pts = pts.max(last_pts_hns + 1)` to guarantee strictly monotonic timestamps.
  - Rate-limit to 30 fps if WGC delivers faster (e.g., 60/144 Hz display) by dropping frames arriving earlier than `last_pts_hns + 333_333` (or `min_interval_hns`).
  - Call `sample.SetSampleTime(pts)` and `sample.SetSampleDuration(333_333)`.

---

## 4. Future Cross-Platform Portability (macOS & Linux)

The `PixelGrabPlatform::start_recording` + `RecordingSession` seam maps cleanly to both future targets without leaking Windows concepts:

### macOS (`ScreenCaptureKit` + `AVAssetWriter`)
- **Capture:** `SCStream` with `SCContentFilter` targeting the selected `SCDisplay` and `excludingWindows` containing PixelGrab's border/control-bar `NSWindow`s ([Apple Developer: `SCStreamConfiguration`](https://developer.apple.com/documentation/screencapturekit/scstreamconfiguration)).
- **Region, Cursor & FPS:** `SCStreamConfiguration` natively supports `sourceRect` (display-local rect), `showsCursor = true`, and `minimumFrameInterval = CMTime(value: 1, timescale: 30)`.
- **Encoding:** `AVAssetWriter` (`AVFileType.mp4`) + `AVAssetWriterInput` (`AVVideoCodecType.h264`, backed by hardware VideoToolbox) + `AVAssetWriterInputPixelBufferAdaptor` / pixel buffer receiver ([Apple Developer: `AVAssetWriter`](https://developer.apple.com/documentation/avfoundation/avassetwriter)).
- **Pause/Resume:** Identical monotonic `CMTime` subtraction (`pts = frame_pts - start_pts - paused_total`) while dropping paused frames.

### Linux (`xdg-desktop-portal` + `PipeWire`)
- **Capture:** `org.freedesktop.portal.ScreenCast` (`CreateSession` -> `SelectSources` with `cursor_mode = 2` for Embedded cursor -> `Start` -> `OpenPipeWireRemote`) ([XDG Desktop Portal: ScreenCast](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html)).
- **Region & Encoding:** PipeWire streams the selected monitor/window buffer; region cropping and H.264/MP4 encoding can run through a GStreamer pipeline (`pipewiresrc` -> `videocrop` -> `vah264enc` / `openh264enc` -> `mp4mux`) or direct `pipewire-rs` + VA-API/OpenH264.
- **Seam consideration:** Because Linux portals may show an OS permission/source-picker dialog on `Start`, `start_recording(&self, request)` must be allowed to block/await user confirmation or return `PlatformErrorKind::Cancelled` if the user dismisses the portal dialog.

---

## References

- [Microsoft Learn — `GraphicsCaptureSession.IsCursorCaptureEnabled`](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.iscursorcaptureenabled)
- [Microsoft Learn — `GraphicsCaptureSession.IsBorderRequired`](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.graphicscapturesession.isborderrequired)
- [Microsoft Learn — `Direct3D11CaptureFramePool.CreateFreeThreaded`](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.direct3d11captureframepool.createfreethreaded)
- [Microsoft Learn — `IGraphicsCaptureItemInterop`](https://learn.microsoft.com/en-us/windows/win32/api/windows.graphics.capture.interop/nn-windows-graphics-capture-interop-igraphicscaptureiteminterop)
- [Microsoft Learn — `SetWindowDisplayAffinity` (`WDA_EXCLUDEFROMCAPTURE`)](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity)
- [Microsoft Learn — Tutorial: Using the Sink Writer to Encode Video](https://learn.microsoft.com/en-us/windows/win32/medfound/tutorial--using-the-sink-writer-to-encode-video)
- [Microsoft Learn — H.264 Video Encoder (`CLSID_CMSH264EncoderMFT`)](https://learn.microsoft.com/en-us/windows/win32/medfound/h-264-video-encoder)
- [Microsoft Learn — `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS`](https://learn.microsoft.com/en-us/windows/win32/medfound/mf-readwrite-enable-hardware-transforms)
- [Microsoft Learn — `MF_SINK_WRITER_D3D_MANAGER`](https://learn.microsoft.com/en-us/windows/win32/medfound/mf-sink-writer-d3d-manager)
- [Microsoft Learn — `MFCreateDXGISurfaceBuffer`](https://learn.microsoft.com/en-us/windows/win32/api/mfapi/nf-mfapi-mfcreatedxgisurfacebuffer)
- [Microsoft Learn — `IMFSinkWriter::WriteSample`](https://learn.microsoft.com/en-us/windows/win32/api/mfreadwrite/nf-mfreadwrite-imfsinkwriter-writesample)
- [Apple Developer — `SCStreamConfiguration`](https://developer.apple.com/documentation/screencapturekit/scstreamconfiguration)
- [Apple Developer — `AVAssetWriter`](https://developer.apple.com/documentation/avfoundation/avassetwriter)
- [XDG Desktop Portal — `org.freedesktop.portal.ScreenCast`](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html)
- [Cisco OpenH264](https://github.com/cisco/openh264) & [OpenH264 Binary License](http://www.openh264.org/BINARY_LICENSE.txt)
- [`openh264-rs`](https://github.com/ralfbiedert/openh264-rs)
- [FFmpeg Legal](https://ffmpeg.org/legal.html)
- [`xcap` crate](https://crates.io/crates/xcap) / [`nashaofu/xcap`](https://github.com/nashaofu/xcap)
- Repo ADRs: [ADR-0002](../adr/0002-platform-contracts.md), [ADR-0006](../adr/0006-external-drag.md), [ADR-0011](../adr/0011-v1-native-workflow-hardening.md)
