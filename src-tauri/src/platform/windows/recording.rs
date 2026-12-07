//! Native Windows region video recording (ADR-0013).
//!
//! Frames come from Windows Graphics Capture (WGC) and are encoded to
//! silent H.264/MP4 by Media Foundation's `IMFSinkWriter`:
//!
//! ```text
//! monitor ──▶ WGC frame pool ──▶ D3D11 staging texture ──▶ BGRA crop
//!                                                                │
//!                                        BT.709 I420 conversion ◀──┘
//!                                                 │
//!                                                 ▼
//!                                    IMFSinkWriter ──▶ capture.mp4
//! ```
//!
//! The recorder owns one worker thread. The IPC thread only flips the
//! pause and stop flags, so a slow encode can never block the UI.
//!
//! Design notes:
//!
//! - The capture pool addresses the monitor by `HMONITOR`. The monitor
//!   id the rest of the app carries is the `xcap` monitor id, which on
//!   Windows is the `HMONITOR` handle value rendered as a decimal
//!   string, so the handle is recovered from the id.
//! - Frame timestamps come from the shared
//!   [`RecordingTimeline`](pixelgrab_contracts::RecordingTimeline), so
//!   paused time never reaches the container.
//! - The capture pool may deliver frames faster than the recording
//!   frame rate. Frames that arrive inside the frame interval are
//!   dropped before the timeline advances, so the container always
//!   plays back at the requested rate.
//! - Every error crossing the platform boundary is a categorical kind
//!   plus an HRESULT. Native error text can embed the container path,
//!   so it is never surfaced.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use pixelgrab_contracts::{
    coordinate::{PhysicalBounds, PhysicalSize},
    PlatformError, PlatformErrorKind, PlatformResult, RecordingRequest, RecordingResult,
    RecordingState, RecordingTimeline, VIDEO_MIN_DIMENSION,
};
use windows::core::{Interface, PCWSTR};
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BOX,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFByteStream, IMFMediaType, IMFSinkWriter, MFCreateMediaType,
    MFCreateMemoryBuffer, MFCreateSample, MFCreateSinkWriterFromURL, MFMediaType_Video, MFStartup,
    MFVideoFormat_H264, MFVideoFormat_I420, MFVideoInterlace_Progressive, MFVideoPrimaries_BT709,
    MFVideoTransferMatrix_BT709, MFSTARTUP_FULL, MF_MT_ALL_SAMPLES_INDEPENDENT, MF_MT_AVG_BITRATE,
    MF_MT_FIXED_SIZE_SAMPLES, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
    MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SAMPLE_SIZE, MF_MT_SUBTYPE,
    MF_MT_VIDEO_PRIMARIES, MF_MT_YUV_MATRIX, MF_VERSION,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

use super::super::contract::RecordingSession;
use super::capture::encode_png;

/// Frame buffers the capture pool keeps in flight.
const CAPTURE_POOL_BUFFERS: i32 = 2;

/// Hundred-nanosecond units in one millisecond.
const HNS_PER_MILLISECOND: i64 = 10_000;

/// Minimum capture interval between two recorded frames, in
/// hundred-nanosecond units (1/30 s).
const CAPTURE_INTERVAL_HNS: i64 = 333_333;

/// Encoded bits per pixel per frame. Screen content is mostly flat
/// colour and text, so 0.125 keeps text legible at a modest file size.
const BITS_PER_PIXEL_FRAME_DENOMINATOR: u64 = 8;

/// Lowest H.264 bitrate requested, in bits per second.
const MIN_BITRATE: u64 = 500_000;

/// Highest H.264 bitrate requested, in bits per second.
const MAX_BITRATE: u64 = 40_000_000;

// ---------------------------------------------------------------------------
// Pure helpers. These carry the geometry and colour policy, so they are
// unit tested without a desktop.
// ---------------------------------------------------------------------------

/// Texel rectangle of the recorded region inside a captured monitor frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameCrop {
    /// Left edge of the crop in source texels.
    pub left: u32,
    /// Top edge of the crop in source texels.
    pub top: u32,
    /// Width of the crop in source texels.
    pub width: u32,
    /// Height of the crop in source texels.
    pub height: u32,
}

/// Map a physical-desktop region onto the texels of a captured monitor
/// frame.
///
/// The capture pool records the monitor at its native pixel size, which
/// matches the monitor's physical desktop rectangle. A display whose
/// reported rectangle differs is handled by scaling the region into the
/// frame, so the crop can never leave the texture.
fn compute_crop(
    region: &PhysicalBounds,
    monitor: &MonitorTarget,
    frame_width: u32,
    frame_height: u32,
) -> Option<FrameCrop> {
    if frame_width == 0 || frame_height == 0 || monitor.width == 0 || monitor.height == 0 {
        return None;
    }
    let scale_x = frame_width as f64 / monitor.width as f64;
    let scale_y = frame_height as f64 / monitor.height as f64;
    let left = (((region.origin.x - monitor.left) as f64) * scale_x)
        .floor()
        .max(0.0) as i64;
    let top = (((region.origin.y - monitor.top) as f64) * scale_y)
        .floor()
        .max(0.0) as i64;
    let width = ((region.size.width as f64) * scale_x).round() as i64;
    let height = ((region.size.height as f64) * scale_y).round() as i64;
    let left = left.min(frame_width as i64 - 2).max(0);
    let top = top.min(frame_height as i64 - 2).max(0);
    let mut width = width.max(MIN_EDGE as i64).min(frame_width as i64 - left);
    let mut height = height.max(MIN_EDGE as i64).min(frame_height as i64 - top);
    // H.264 4:2:0 needs even dimensions.
    width &= !1;
    height &= !1;
    if width < MIN_EDGE as i64 || height < MIN_EDGE as i64 {
        return None;
    }
    Some(FrameCrop {
        left: left as u32,
        top: top as u32,
        width: width as u32,
        height: height as u32,
    })
}

/// Smallest recording edge, in pixels.
const MIN_EDGE: u32 = VIDEO_MIN_DIMENSION;

/// Convert a BGRA8 crop into planar I420 samples (Y plane, then U, then V).
///
/// The coefficients are the BT.709 studio-swing digital conversion, so
/// the encoded stream matches the BT.709 matrix and primaries the
/// encoder is told about.
fn bgra_to_i420(src: &[u8], stride: usize, width: u32, height: u32) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let luma_size = w * h;
    let chroma_width = w / 2;
    let chroma_size = chroma_width * (h / 2);
    let mut out = vec![0u8; luma_size + 2 * chroma_size];
    for y in 0..h {
        for x in 0..w {
            let pixel = &src[y * stride + x * 4..];
            let (r, g, b) = (pixel[2] as f32, pixel[1] as f32, pixel[0] as f32);
            let luma = 0.256_788 * r + 0.504_129 * g + 0.097_906 * b + 16.0;
            out[y * w + x] = luma.round().clamp(0.0, 255.0) as u8;
        }
    }
    for cy in 0..(h / 2) {
        for cx in 0..chroma_width {
            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            for dy in 0..2 {
                for dx in 0..2 {
                    let pixel = &src[(cy * 2 + dy) * stride + (cx * 2 + dx) * 4..];
                    r += pixel[2] as f32;
                    g += pixel[1] as f32;
                    b += pixel[0] as f32;
                }
            }
            r /= 4.0;
            g /= 4.0;
            b /= 4.0;
            let cb = -0.148_223 * r - 0.290_993 * g + 0.439_216 * b + 128.0;
            let cr = 0.439_216 * r - 0.367_788 * g - 0.071_427 * b + 128.0;
            out[luma_size + cy * chroma_width + cx] = cb.round().clamp(0.0, 255.0) as u8;
            out[luma_size + chroma_size + cy * chroma_width + cx] =
                cr.round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

/// Convert a BGRA8 crop into RGBA, the layout the PNG encoder expects.
fn bgra_to_rgba(src: &[u8], stride: usize, width: u32, height: u32) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let pixel = &src[y * stride + x * 4..];
            let target = &mut out[(y * w + x) * 4..];
            target[0] = pixel[2];
            target[1] = pixel[1];
            target[2] = pixel[0];
            target[3] = 255;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Session.
// ---------------------------------------------------------------------------

/// The monitor a recording captures.
#[derive(Debug, Clone, Copy)]
struct MonitorTarget {
    /// Raw `HMONITOR` handle value.
    handle: isize,
    /// Rectangle of the monitor in physical desktop coordinates.
    left: i32,
    /// Rectangle of the monitor in physical desktop coordinates.
    top: i32,
    /// Width of the monitor in physical pixels.
    width: u32,
    /// Height of the monitor in physical pixels.
    height: u32,
}

/// Recorder state shared between the IPC thread and the capture worker.
#[derive(Debug)]
struct Shared {
    state: Mutex<SharedState>,
}

/// Mutable recorder state.
#[derive(Debug)]
struct SharedState {
    /// Whether frame writing is suspended.
    paused: bool,
    /// Whether the worker should wind down.
    stopped: bool,
    /// Pause-aware media timeline.
    timeline: RecordingTimeline,
    /// Wall-clock time of the last written frame.
    last_write_hns: Option<i64>,
    /// Number of frames written to the container.
    frames_written: u64,
}

/// What the worker reports back when the recording finalizes.
#[derive(Debug, Clone, Copy)]
struct RecordingArtifact {
    /// Recorded media duration in milliseconds, excluding paused time.
    duration_ms: u64,
    /// Number of frames written to the container.
    frame_count: u64,
    /// Pixel dimensions of the encoded video.
    size: PhysicalSize,
}

/// A live Windows region recording.
///
/// Dropping the session without calling [`RecordingSession::stop`] is
/// cancellation: the worker is wound down and the partial container is
/// removed, so a cancelled recording never publishes media.
pub struct WindowsRecordingSession {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<PlatformResult<RecordingArtifact>>>,
    output_path: PathBuf,
    thumbnail_path: PathBuf,
    finalized: bool,
}

impl std::fmt::Debug for WindowsRecordingSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = self.shared.state.lock();
        f.debug_struct("WindowsRecordingSession")
            .field("output_path", &self.output_path)
            .field("paused", &state.paused)
            .field("stopped", &state.stopped)
            .field("frames_written", &state.frames_written)
            .finish()
    }
}

impl WindowsRecordingSession {
    /// Wind the worker down and collect its result.
    fn finish(&mut self) -> PlatformResult<RecordingArtifact> {
        {
            let mut state = self.shared.state.lock();
            state.stopped = true;
        }
        let Some(worker) = self.worker.take() else {
            return Err(PlatformError::new(
                PlatformErrorKind::InvalidSessionState,
                "recording worker already finished",
            ));
        };
        match worker.join() {
            Ok(result) => result,
            Err(_) => Err(PlatformError::new(
                PlatformErrorKind::Internal,
                "recording worker panicked",
            )),
        }
    }
}

impl RecordingSession for WindowsRecordingSession {
    fn pause(&self) -> PlatformResult<()> {
        let mut state = self.shared.state.lock();
        if state.stopped {
            return Err(PlatformError::new(
                PlatformErrorKind::InvalidSessionState,
                "recording session is stopped",
            ));
        }
        if state.paused {
            return Ok(());
        }
        state.paused = true;
        state.timeline.pause(now_hns());
        Ok(())
    }

    fn resume(&self) -> PlatformResult<()> {
        let mut state = self.shared.state.lock();
        if state.stopped {
            return Err(PlatformError::new(
                PlatformErrorKind::InvalidSessionState,
                "recording session is stopped",
            ));
        }
        if !state.paused {
            return Ok(());
        }
        state.paused = false;
        state.timeline.resume(now_hns());
        Ok(())
    }

    fn stop(mut self: Box<Self>) -> PlatformResult<RecordingResult> {
        let artifact = self.finish()?;
        self.finalized = true;
        let duration_ms = artifact.duration_ms;
        let frame_count = artifact.frame_count;
        let size = artifact.size;
        Ok(RecordingResult {
            output_path: self.output_path.clone(),
            thumbnail_path: Some(self.thumbnail_path.clone()),
            duration_ms,
            frame_count,
            size,
        })
    }

    fn state(&self) -> RecordingState {
        let worker_running = self
            .worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished());
        let state = self.shared.state.lock();
        reported_state(state.stopped, state.paused, worker_running)
    }

    fn duration_ms(&self) -> u64 {
        let state = self.shared.state.lock();
        let duration = state.timeline.duration_hns(now_hns());
        (duration / HNS_PER_MILLISECOND).max(0) as u64
    }
}

impl Drop for WindowsRecordingSession {
    fn drop(&mut self) {
        if self.finalized {
            return;
        }
        // Cancellation: release the native resources and remove the
        // partial container. A cancelled recording must not publish
        // media.
        let _ = self.finish();
        let _ = std::fs::remove_file(&self.output_path);
        let _ = std::fs::remove_file(&self.thumbnail_path);
    }
}

/// Start a native Windows region recording.
///
/// The worker thread owns every native resource. The returned session
/// only flips pause and stop flags.
pub fn start_recording(request: RecordingRequest) -> PlatformResult<Box<dyn RecordingSession>> {
    validate_region(&request)?;
    let staging_dir = request
        .output_path
        .parent()
        .map(|parent| parent.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&staging_dir).map_err(|err| {
        PlatformError::new(
            PlatformErrorKind::Io,
            format!("create recording staging: {err}"),
        )
    })?;
    let thumbnail_path = staging_dir.join("thumb.png");
    let shared = Arc::new(Shared {
        state: Mutex::new(SharedState {
            paused: false,
            stopped: false,
            timeline: RecordingTimeline::new(request.frame_rate),
            last_write_hns: None,
            frames_written: 0,
        }),
    });
    let worker_shared = Arc::clone(&shared);
    let worker_request = request.clone();
    let worker_thumbnail = thumbnail_path.clone();
    let worker = std::thread::Builder::new()
        .name("pixelgrab-recorder".to_string())
        .spawn(move || run_recording(worker_request, worker_shared, worker_thumbnail))
        .map_err(|err| {
            PlatformError::new(
                PlatformErrorKind::Internal,
                format!("spawn recording worker: {err}"),
            )
        })?;
    Ok(Box::new(WindowsRecordingSession {
        shared,
        worker: Some(worker),
        output_path: request.output_path.clone(),
        thumbnail_path,
        finalized: false,
    }))
}

/// Reject regions the encoder cannot represent.
fn validate_region(request: &RecordingRequest) -> PlatformResult<()> {
    let size = request.region.size;
    if size.width < VIDEO_MIN_DIMENSION
        || size.height < VIDEO_MIN_DIMENSION
        || size.width % 2 != 0
        || size.height % 2 != 0
    {
        return Err(PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            "recording region must have even dimensions of at least 64x64",
        ));
    }
    Ok(())
}

/// Recover the monitor handle and rectangle a recording captures.
///
/// The monitor id carried by the request is the `xcap` monitor id. On
/// Windows `xcap` reports the `HMONITOR` handle value, so the handle is
/// recovered from the id and checked against the live enumeration. A
/// monitor that cannot be resolved is an error: recording a different
/// display would produce a video of something the user never selected.
fn resolve_monitor(request: &RecordingRequest) -> PlatformResult<MonitorTarget> {
    let handles = super::work_area::ffi::query_monitor_handles();
    let wanted = request.monitor_id.parse::<u32>().ok();
    let found = wanted
        .and_then(|value| handles.iter().find(|h| h.handle as u32 == value))
        .ok_or_else(|| {
            PlatformError::new(
                PlatformErrorKind::MonitorQueryFailed,
                "the recorded monitor is no longer attached",
            )
        })?;
    let bounds = request.monitor_bounds;
    if bounds.size.width == 0 || bounds.size.height == 0 {
        return Err(PlatformError::new(
            PlatformErrorKind::MonitorQueryFailed,
            "the recorded monitor has no usable bounds",
        ));
    }
    Ok(MonitorTarget {
        handle: found.handle,
        left: bounds.origin.x,
        top: bounds.origin.y,
        width: bounds.size.width,
        height: bounds.size.height,
    })
}

/// Wall-clock time in hundred-nanosecond units.
fn now_hns() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as i64 / 100)
        .unwrap_or(0)
}

/// Turn a native error into a categorical platform error.
///
/// The HRESULT is kept because Media Foundation and WGC messages embed
/// the container path, which must not cross the IPC boundary.
fn win_err(context: &str, err: windows::core::Error) -> PlatformError {
    PlatformError::new(
        PlatformErrorKind::CaptureUnavailable,
        format!("{context} (hr=0x{:08x})", err.code().0 as u32),
    )
}

/// Undoes the COM apartment initialization of the worker thread.
struct ApartmentGuard;

impl Drop for ApartmentGuard {
    fn drop(&mut self) {
        // SAFETY: balances the `CoInitializeEx` performed by the worker
        // before any COM or WinRT object was created on this thread.
        unsafe { CoUninitialize() };
    }
}

/// Initialize the worker thread's COM apartment.
fn init_apartment() -> ApartmentGuard {
    // SAFETY: the worker thread is fresh, so the multi-threaded
    // apartment is initialized exactly once for it. The matching
    // `CoUninitialize` runs in `ApartmentGuard::drop`.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    ApartmentGuard
}

/// Start Media Foundation for the calling thread's recording.
fn start_media_foundation() -> PlatformResult<()> {
    // SAFETY: `MFStartup` is process wide and reference counted; the
    // matching `MFShutdown` is not required for correctness because the
    // process outlives every recording.
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }
        .map_err(|err| win_err("start media foundation", err))
}

/// H.264 bitrate for a recording, in bits per second, clamped to a range
/// every platform encoder accepts.
fn bitrate_for(width: u32, height: u32, frame_rate: u32) -> u32 {
    let raw =
        width as u64 * height as u64 * frame_rate.max(1) as u64 / BITS_PER_PIXEL_FRAME_DENOMINATOR;
    raw.clamp(MIN_BITRATE, MAX_BITRATE) as u32
}

/// The worker body: capture, encode, finalize.
fn run_recording(
    request: RecordingRequest,
    shared: Arc<Shared>,
    thumbnail_path: PathBuf,
) -> PlatformResult<RecordingArtifact> {
    let _apartment = init_apartment();
    start_media_foundation()?;

    let monitor = resolve_monitor(&request)?;
    let (device, context) = create_d3d11_device()?;
    let winrt_device = winrt_device_from_d3d11(&device)?;
    let item = capture_item_for_monitor(monitor.handle)?;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        &winrt_device,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        CAPTURE_POOL_BUFFERS,
        SizeInt32 {
            Width: monitor.width as i32,
            Height: monitor.height as i32,
        },
    )
    .map_err(|err| win_err("create capture frame pool", err))?;
    let session = pool
        .CreateCaptureSession(&item)
        .map_err(|err| win_err("create capture session", err))?;
    let _ = session.SetIsCursorCaptureEnabled(request.capture_cursor);
    // The capture border is a Windows 11 feature; older builds reject
    // the call, which is harmless.
    let _ = session.SetIsBorderRequired(false);
    let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan {
        Duration: CAPTURE_INTERVAL_HNS,
    });
    session
        .StartCapture()
        .map_err(|err| win_err("start capture", err))?;

    let mut encoder: Option<VideoEncoder> = None;
    let mut staging: Option<ID3D11Texture2D> = None;
    let mut staging_size: (u32, u32) = (0, 0);
    // Windows Graphics Capture only delivers a frame when the screen
    // changes, so the most recent frame is re-encoded on every interval;
    // a still screen still records for its real duration.
    let mut latest: Option<Vec<u8>> = None;

    loop {
        if shared.state.lock().stopped {
            break;
        }
        if let Ok(frame) = pool.TryGetNextFrame() {
            if let Some(captured) = read_frame(
                &frame,
                &request.region,
                &monitor,
                &device,
                &context,
                &mut staging,
                &mut staging_size,
            )? {
                if encoder.is_none() {
                    encoder = Some(VideoEncoder::start(
                        &request.output_path,
                        request.frame_rate,
                        captured.width,
                        captured.height,
                    )?);
                    write_thumbnail(
                        &thumbnail_path,
                        &captured.rgba,
                        captured.width,
                        captured.height,
                    )?;
                }
                latest = Some(captured.i420);
            }
        }

        // The recorder lock is released before the encoder write so a
        // slow encode can never stall the pause and status paths.
        let now = now_hns();
        let pts = {
            let mut state = shared.state.lock();
            let due = latest.is_some()
                && !state.paused
                && frame_due(state.last_write_hns, now, CAPTURE_INTERVAL_HNS);
            match due
                .then(|| state.timeline.timestamp_for_frame(now))
                .flatten()
            {
                Some(pts) => {
                    state.last_write_hns = Some(now);
                    state.frames_written += 1;
                    Some(pts)
                }
                None => None,
            }
        };
        match (pts, encoder.as_ref(), latest.as_ref()) {
            (Some(pts), Some(encoder), Some(i420)) => encoder.write_frame(i420, pts)?,
            // Nothing to write yet: yield before polling the pool again.
            _ => std::thread::sleep(Duration::from_millis(2)),
        }
    }

    let artifact = {
        let state = shared.state.lock();
        RecordingArtifact {
            duration_ms: (state.timeline.duration_hns(now_hns()) / HNS_PER_MILLISECOND).max(0)
                as u64,
            frame_count: state.frames_written,
            size: PhysicalSize::new(staging_size.0, staging_size.1),
        }
    };
    if let Some(encoder) = encoder.as_ref() {
        encoder.finalize()?;
    }
    if artifact.frame_count == 0 {
        return Err(PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            "recording captured no frames",
        ));
    }
    Ok(artifact)
}

/// The state a session reports. A worker that exited without a stop
/// request has failed, so the session reports `Stopped` and the caller
/// collects the failure through `stop`.
fn reported_state(stopped: bool, paused: bool, worker_running: bool) -> RecordingState {
    if stopped || !worker_running {
        RecordingState::Stopped
    } else if paused {
        RecordingState::Paused
    } else {
        RecordingState::Recording
    }
}

/// Whether the next recorded frame is due, given when the last one was
/// written. Frames closer together than `interval` are skipped so the
/// container plays back at the requested rate.
fn frame_due(last_write_hns: Option<i64>, now_hns: i64, interval_hns: i64) -> bool {
    last_write_hns.map_or(true, |last| now_hns - last >= interval_hns)
}

/// Write the first recorded frame as the shelf card's PNG thumbnail.
fn write_thumbnail(path: &Path, rgba: &[u8], width: u32, height: u32) -> PlatformResult<()> {
    let png = encode_png(rgba, PhysicalSize::new(width, height))?;
    std::fs::write(path, png)
        .map_err(|_| PlatformError::new(PlatformErrorKind::Io, "write recording thumbnail failed"))
}

/// One recorded region, converted for the encoder and the thumbnail.
struct CapturedFrame {
    i420: Vec<u8>,
    rgba: Vec<u8>,
    width: u32,
    height: u32,
}

/// Copy the selected region of one capture frame to the CPU and convert
/// it to I420 for the encoder and RGBA for the thumbnail. Returns `None`
/// when the frame does not cover the region.
fn read_frame(
    frame: &windows::Graphics::Capture::Direct3D11CaptureFrame,
    region: &PhysicalBounds,
    monitor: &MonitorTarget,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    staging: &mut Option<ID3D11Texture2D>,
    staging_size: &mut (u32, u32),
) -> PlatformResult<Option<CapturedFrame>> {
    let content = frame
        .ContentSize()
        .map_err(|err| win_err("read capture frame size", err))?;
    let frame_width = content.Width.max(0) as u32;
    let frame_height = content.Height.max(0) as u32;
    let Some(crop) = compute_crop(region, monitor, frame_width, frame_height) else {
        return Ok(None);
    };
    let surface = frame
        .Surface()
        .map_err(|err| win_err("read capture frame surface", err))?;
    let access: IDirect3DDxgiInterfaceAccess = surface
        .cast()
        .map_err(|err| win_err("query capture frame surface access", err))?;
    // SAFETY: the surface owns the Direct3D texture for the lifetime
    // of the frame; the interop hands back a reference to it.
    let texture: ID3D11Texture2D = unsafe { access.GetInterface() }
        .map_err(|err| win_err("read capture frame texture", err))?;
    if *staging_size != (crop.width, crop.height) {
        *staging = Some(create_staging_texture(device, crop.width, crop.height)?);
        *staging_size = (crop.width, crop.height);
    }
    let staging_texture = staging.as_ref().ok_or_else(|| {
        PlatformError::new(PlatformErrorKind::Internal, "missing staging texture")
    })?;
    let crop_box = D3D11_BOX {
        left: crop.left,
        top: crop.top,
        right: crop.left + crop.width,
        bottom: crop.top + crop.height,
        front: 0,
        back: 1,
    };
    // SAFETY: the crop box lies inside the frame texture and the
    // staging texture was created with the crop's dimensions, so the
    // copy stays inside both resources.
    unsafe {
        context.CopySubresourceRegion(staging_texture, 0, 0, 0, 0, &texture, 0, Some(&crop_box));
    }
    let mapped = map_staging(context, staging_texture)?;
    let converted = {
        // SAFETY: `mapped.pData` points at the staging texture's
        // memory, which stays mapped until `unmap_staging` runs
        // below. The slice is bounded by the texture's row pitch.
        let pixels = unsafe {
            std::slice::from_raw_parts(
                mapped.pData as *const u8,
                mapped.RowPitch as usize * crop.height as usize,
            )
        };
        let pitch = mapped.RowPitch as usize;
        CapturedFrame {
            i420: bgra_to_i420(pixels, pitch, crop.width, crop.height),
            rgba: bgra_to_rgba(pixels, pitch, crop.width, crop.height),
            width: crop.width,
            height: crop.height,
        }
    };
    unmap_staging(context, staging_texture);
    Ok(Some(converted))
}

/// Create the hardware D3D11 device and its immediate context.
fn create_d3d11_device() -> PlatformResult<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    // SAFETY: the out parameters receive freshly created COM objects;
    // `None` asks for the default adapter and feature level.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE(std::ptr::null_mut()),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
    }
    .map_err(|err| win_err("create d3d11 device", err))?;
    Ok((
        device.ok_or_else(|| {
            PlatformError::new(PlatformErrorKind::Internal, "d3d11 device was not created")
        })?,
        context.ok_or_else(|| {
            PlatformError::new(PlatformErrorKind::Internal, "d3d11 context was not created")
        })?,
    ))
}

/// Bridge the D3D11 device into the WinRT device the capture pool needs.
fn winrt_device_from_d3d11(device: &ID3D11Device) -> PlatformResult<IDirect3DDevice> {
    let dxgi: IDXGIDevice = device
        .cast()
        .map_err(|err| win_err("query dxgi device", err))?;
    // SAFETY: the DXGI device is a live COM object for the duration of
    // the call; the factory keeps its own reference on the result.
    let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
        .map_err(|err| win_err("create winrt d3d11 device", err))?;
    inspectable
        .cast::<IDirect3DDevice>()
        .map_err(|err| win_err("query winrt d3d11 device", err))
}

/// Create the Windows Graphics Capture item for one monitor.
fn capture_item_for_monitor(handle: isize) -> PlatformResult<GraphicsCaptureItem> {
    let interop: IGraphicsCaptureItemInterop =
        windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|err| win_err("query capture item interop", err))?;
    // SAFETY: the monitor handle was enumerated from the live display
    // list, so it addresses an attached monitor.
    unsafe { interop.CreateForMonitor(HMONITOR(handle as *mut core::ffi::c_void)) }
        .map_err(|err| win_err("create capture item", err))
}

/// Create the CPU-readable staging texture a crop is copied into.
fn create_staging_texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> PlatformResult<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut texture: Option<ID3D11Texture2D> = None;
    // SAFETY: the descriptor describes the texture the device creates;
    // the out parameter receives the created object.
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }
        .map_err(|err| win_err("create staging texture", err))?;
    texture.ok_or_else(|| {
        PlatformError::new(
            PlatformErrorKind::Internal,
            "staging texture was not created",
        )
    })
}

/// Map the staging texture for reading.
fn map_staging(
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
) -> PlatformResult<D3D11_MAPPED_SUBRESOURCE> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: the staging texture is a CPU-readable copy; mapping it
    // yields a pointer that stays valid until `unmap_staging`.
    unsafe { context.Map(texture, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }
        .map_err(|err| win_err("map staging texture", err))?;
    Ok(mapped)
}

/// Release the staging texture mapping.
fn unmap_staging(context: &ID3D11DeviceContext, texture: &ID3D11Texture2D) {
    // SAFETY: balances the `Map` in `map_staging`.
    unsafe { context.Unmap(texture, 0) };
}

// ---------------------------------------------------------------------------
// Encoder.
// ---------------------------------------------------------------------------

/// Media Foundation sink writer that encodes I420 frames into H.264/MP4.
struct VideoEncoder {
    writer: IMFSinkWriter,
    stream: u32,
    frame_bytes: u32,
    frame_interval_hns: i64,
}

/// Create a video media type with the attributes shared by the encoded
/// output stream and the raw input frames.
///
/// # Safety
///
/// Calls Media Foundation attribute setters on a media type this function
/// creates and returns; no caller memory is touched.
unsafe fn video_media_type(
    subtype: &windows::core::GUID,
    width: u32,
    height: u32,
    frame_rate: u32,
) -> PlatformResult<IMFMediaType> {
    let media_type = MFCreateMediaType().map_err(|err| win_err("create media type", err))?;
    let set = |err| win_err("set media type", err);
    media_type
        .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
        .map_err(set)?;
    media_type.SetGUID(&MF_MT_SUBTYPE, subtype).map_err(set)?;
    media_type
        .SetUINT64(&MF_MT_FRAME_SIZE, pack_u64(width as u64, height as u64))
        .map_err(set)?;
    media_type
        .SetUINT64(&MF_MT_FRAME_RATE, pack_u64(frame_rate.max(1) as u64, 1))
        .map_err(set)?;
    media_type
        .SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u64(1, 1))
        .map_err(set)?;
    media_type
        .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
        .map_err(set)?;
    Ok(media_type)
}

impl VideoEncoder {
    /// Create the sink writer with an H.264 output stream fed by I420
    /// frames.
    ///
    /// `AddStream` declares the stream's encoded format and
    /// `SetInputMediaType` the format of the samples written to it; the sink
    /// writer inserts the platform H.264 encoder between the two.
    fn start(path: &Path, frame_rate: u32, width: u32, height: u32) -> PlatformResult<Self> {
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let pcwstr = PCWSTR(wide.as_ptr());
        // SAFETY: the wide string is null terminated and outlives the
        // call; the byte stream and attributes are optional.
        let writer = unsafe {
            MFCreateSinkWriterFromURL(pcwstr, None::<&IMFByteStream>, None::<&IMFAttributes>)
        }
        .map_err(|err| win_err("create mp4 sink writer", err))?;

        let frame_bytes = width * height * 3 / 2;
        // SAFETY: both media types are created here and only receive
        // attribute writes; the writer keeps its own references.
        let stream = unsafe {
            let output = video_media_type(&MFVideoFormat_H264, width, height, frame_rate)?;
            output
                .SetUINT32(&MF_MT_AVG_BITRATE, bitrate_for(width, height, frame_rate))
                .map_err(|err| win_err("set output media type", err))?;
            let stream = writer
                .AddStream(&output)
                .map_err(|err| win_err("add mp4 video stream", err))?;

            let input = video_media_type(&MFVideoFormat_I420, width, height, frame_rate)?;
            let set = |err| win_err("set input media type", err);
            input
                .SetUINT32(&MF_MT_SAMPLE_SIZE, frame_bytes)
                .map_err(set)?;
            input.SetUINT32(&MF_MT_FIXED_SIZE_SAMPLES, 1).map_err(set)?;
            input
                .SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)
                .map_err(set)?;
            // The frames are converted with the BT.709 studio-swing
            // coefficients, so the stream is tagged BT.709 as well.
            input
                .SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)
                .map_err(set)?;
            input
                .SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)
                .map_err(set)?;
            writer
                .SetInputMediaType(stream, &input, None::<&IMFAttributes>)
                .map_err(|err| win_err("set mp4 input media type", err))?;
            writer
                .BeginWriting()
                .map_err(|err| win_err("begin mp4 writing", err))?;
            stream
        };

        Ok(Self {
            writer,
            stream,
            frame_bytes,
            frame_interval_hns: pixelgrab_contracts::HNS_PER_SECOND / frame_rate.max(1) as i64,
        })
    }

    /// Write one I420 frame at the given presentation timestamp.
    fn write_frame(&self, i420: &[u8], pts_hns: i64) -> PlatformResult<()> {
        if i420.len() != self.frame_bytes as usize {
            return Err(PlatformError::new(
                PlatformErrorKind::Internal,
                "video frame does not match the stream size",
            ));
        }
        // SAFETY: every object below is created by this call or owned by
        // the encoder, and stays alive until the sample has been written.
        // The buffer is allocated with exactly `frame_bytes` of capacity and
        // the frame length was checked above, so the copy stays inside it.
        unsafe {
            let sample = MFCreateSample().map_err(|err| win_err("create media sample", err))?;
            let buffer = MFCreateMemoryBuffer(self.frame_bytes)
                .map_err(|err| win_err("create media buffer", err))?;
            let mut raw: *mut u8 = std::ptr::null_mut();
            buffer
                .Lock(&mut raw, None, None)
                .map_err(|err| win_err("lock media buffer", err))?;
            std::ptr::copy_nonoverlapping(i420.as_ptr(), raw, i420.len());
            buffer
                .Unlock()
                .map_err(|err| win_err("unlock media buffer", err))?;
            buffer
                .SetCurrentLength(self.frame_bytes)
                .map_err(|err| win_err("set media buffer length", err))?;
            sample
                .AddBuffer(&buffer)
                .map_err(|err| win_err("attach media buffer", err))?;
            sample
                .SetSampleTime(pts_hns)
                .map_err(|err| win_err("set sample time", err))?;
            sample
                .SetSampleDuration(self.frame_interval_hns)
                .map_err(|err| win_err("set sample duration", err))?;
            self.writer
                .WriteSample(self.stream, &sample)
                .map_err(|err| win_err("write video sample", err))?;
        }
        Ok(())
    }

    /// Finalize the container so the file becomes playable.
    fn finalize(&self) -> PlatformResult<()> {
        // SAFETY: the writer is owned by this encoder and the call only
        // flushes the container it has been filling.
        unsafe { self.writer.Finalize() }.map_err(|err| win_err("finalize mp4 container", err))
    }
}

/// Pack a pair of 32-bit values into the 64-bit attribute Media
/// Foundation uses for frame size and frame rate.
fn pack_u64(high: u64, low: u64) -> u64 {
    (high << 32) | (low & 0xffff_ffff)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(left: i32, top: i32, width: u32, height: u32) -> MonitorTarget {
        MonitorTarget {
            handle: 0,
            left,
            top,
            width,
            height,
        }
    }

    fn region(x: i32, y: i32, width: u32, height: u32) -> PhysicalBounds {
        PhysicalBounds::from_xywh(x, y, width, height)
    }

    #[test]
    fn crop_maps_desktop_region_onto_monitor_texels() {
        let crop = compute_crop(
            &region(100, 50, 320, 220),
            &target(0, 0, 1920, 1080),
            1920,
            1080,
        )
        .expect("crop");
        assert_eq!(crop.left, 100);
        assert_eq!(crop.top, 50);
        assert_eq!(crop.width, 320);
        assert_eq!(crop.height, 220);
    }

    #[test]
    fn crop_accounts_for_a_negative_monitor_origin() {
        let crop = compute_crop(
            &region(-1820, 50, 200, 200),
            &target(-1920, 0, 1920, 1080),
            1920,
            1080,
        )
        .expect("crop");
        assert_eq!(crop.left, 100);
        assert_eq!(crop.top, 50);
        assert_eq!(crop.width, 200);
    }

    #[test]
    fn crop_scales_into_a_frame_that_differs_from_the_monitor_rect() {
        let crop = compute_crop(
            &region(0, 0, 100, 100),
            &target(0, 0, 1920, 1080),
            3840,
            2160,
        )
        .expect("crop");
        assert_eq!(crop.left, 0);
        assert_eq!(crop.top, 0);
        assert_eq!(crop.width, 200);
        assert_eq!(crop.height, 200);
    }

    #[test]
    fn crop_never_leaves_the_texture() {
        let crop = compute_crop(
            &region(1800, 1000, 400, 300),
            &target(0, 0, 1920, 1080),
            1920,
            1080,
        )
        .expect("crop");
        assert!(crop.left + crop.width <= 1920);
        assert!(crop.top + crop.height <= 1080);
    }

    #[test]
    fn crop_grows_a_small_region_to_the_encoder_minimum() {
        // The orchestrator already normalizes a region to at least
        // 64x64, so this only guards the frame geometry.
        let crop = compute_crop(&region(0, 0, 32, 32), &target(0, 0, 1920, 1080), 1920, 1080)
            .expect("crop");
        assert_eq!(crop.width, 64);
        assert_eq!(crop.height, 64);
    }

    #[test]
    fn crop_rejects_a_frame_smaller_than_the_encoder_minimum() {
        assert!(compute_crop(&region(0, 0, 32, 32), &target(0, 0, 1920, 1080), 32, 32).is_none());
    }

    #[test]
    fn crop_produces_even_dimensions() {
        let crop = compute_crop(
            &region(10, 10, 101, 101),
            &target(0, 0, 1920, 1080),
            1920,
            1080,
        )
        .expect("crop");
        assert_eq!(crop.width % 2, 0);
        assert_eq!(crop.height % 2, 0);
    }

    #[test]
    fn i420_conversion_produces_three_planes() {
        let width = 4u32;
        let height = 4u32;
        let stride = width as usize * 4;
        let mut pixels = vec![0u8; stride * height as usize];
        for pixel in pixels.chunks_exact_mut(4) {
            pixel[0] = 0; // blue
            pixel[1] = 128; // green
            pixel[2] = 255; // red
            pixel[3] = 255;
        }
        let i420 = bgra_to_i420(&pixels, stride, width, height);
        assert_eq!(i420.len(), (width * height * 3 / 2) as usize);
        // Pure red: luma sits inside the studio range and the chroma
        // planes differ from each other.
        assert!((16..=235).contains(&i420[0]));
        assert_ne!(i420[16], i420[20]);
    }

    #[test]
    fn rgba_conversion_swaps_the_blue_and_red_channels() {
        let pixels = [10u8, 20, 30, 40];
        let rgba = bgra_to_rgba(&pixels, 4, 1, 1);
        assert_eq!(rgba, vec![30, 20, 10, 255]);
    }

    #[test]
    fn packed_attributes_keep_the_high_word_first() {
        assert_eq!(pack_u64(1920, 1080), (1920u64 << 32) | 1080);
    }

    #[test]
    fn a_session_whose_worker_exited_reports_stopped() {
        assert_eq!(
            reported_state(false, false, true),
            RecordingState::Recording
        );
        assert_eq!(reported_state(false, true, true), RecordingState::Paused);
        assert_eq!(reported_state(false, false, false), RecordingState::Stopped);
        assert_eq!(reported_state(false, true, false), RecordingState::Stopped);
        assert_eq!(reported_state(true, false, true), RecordingState::Stopped);
    }

    #[test]
    fn first_frame_is_always_due() {
        assert!(frame_due(None, 0, CAPTURE_INTERVAL_HNS));
    }

    #[test]
    fn frames_inside_the_interval_are_skipped_and_the_next_is_due_on_time() {
        let last = Some(1_000_000);
        assert!(!frame_due(
            last,
            1_000_000 + CAPTURE_INTERVAL_HNS - 1,
            CAPTURE_INTERVAL_HNS
        ));
        assert!(frame_due(
            last,
            1_000_000 + CAPTURE_INTERVAL_HNS,
            CAPTURE_INTERVAL_HNS
        ));
    }

    #[test]
    fn bitrate_scales_with_area_and_rate_within_encoder_limits() {
        assert_eq!(bitrate_for(1920, 1080, 30), 1920 * 1080 * 30 / 8);
        assert_eq!(bitrate_for(64, 64, 30), MIN_BITRATE as u32);
        assert_eq!(bitrate_for(7680, 4320, 60), MAX_BITRATE as u32);
        assert_eq!(bitrate_for(640, 480, 0), bitrate_for(640, 480, 1));
    }

    /// Find a top-level or nested MP4 box by its four-character type.
    fn has_box(mp4: &[u8], kind: &[u8; 4]) -> bool {
        mp4.windows(4).any(|window| window == kind)
    }

    /// Encodes synthetic frames through the real Media Foundation sink
    /// writer, without screen capture. Ignored by default because Windows
    /// Server images (CI) do not always ship the Media Foundation feature;
    /// run it with `cargo test --features synthetic -- --ignored encoder`.
    #[test]
    #[ignore = "needs the Windows Media Foundation H.264 encoder"]
    fn encoder_writes_a_playable_h264_mp4() {
        let _apartment = init_apartment();
        start_media_foundation().expect("media foundation starts");
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("capture.mp4");
        let (width, height, frames) = (320u32, 240u32, 30i64);
        let encoder = VideoEncoder::start(&path, 30, width, height).expect("encoder starts");
        for index in 0..frames {
            let shade = (index * 8) as u8;
            let bgra: Vec<u8> = (0..width * height)
                .flat_map(|_| [shade, 127, 255 - shade, 255])
                .collect();
            let i420 = bgra_to_i420(&bgra, width as usize * 4, width, height);
            encoder
                .write_frame(&i420, index * encoder.frame_interval_hns)
                .expect("frame is encoded");
        }
        encoder.finalize().expect("container is finalized");
        drop(encoder);

        let mp4 = std::fs::read(&path).expect("mp4 exists");
        assert_eq!(&mp4[4..8], b"ftyp", "mp4 starts with an ftyp box");
        assert!(has_box(&mp4, b"moov"), "mp4 has a movie box");
        assert!(has_box(&mp4, b"avc1"), "mp4 video track is H.264");
        assert!(has_box(&mp4, b"mdat"), "mp4 has media data");
        let raw_frame_bytes = (width * height * 3 / 2) as usize * frames as usize;
        assert!(
            mp4.len() < raw_frame_bytes / 4,
            "frames are compressed, not stored raw: {} bytes",
            mp4.len()
        );
    }
}
