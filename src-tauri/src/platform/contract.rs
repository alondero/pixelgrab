//! The platform contract. Every native capability the orchestrator depends on
//! is hidden behind this trait. Real Windows implementations live in
//! `platform::windows` (introduced in tracer-02). The synthetic implementation
//! lives in `platform::synthetic` and is what the tracer-01 build uses.

use pixelgrab_contracts::{
    capture::{CaptureRequest, CaptureResolution},
    coordinate::{PhysicalBounds, PhysicalSize},
    drag::{DragRequest, DragResult},
    monitor::MonitorLayout,
    PlatformResult, RecordingRequest, RecordingResult, RecordingState, VideoRenderRequest,
};
use std::ops::ControlFlow;
use std::path::Path;

/// Internal capture error. Maps to `PlatformError` at the IPC boundary.
#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    /// The requested capture format is not supported by this platform.
    #[error("format not supported: {0:?}")]
    UnsupportedFormat(pixelgrab_contracts::capture::CaptureFormat),
    /// The platform could not enumerate monitors.
    #[error("monitor enumeration failed: {0}")]
    MonitorEnumeration(String),
    /// One monitor's capture failed during the composite pipeline. The
    /// composite is rejected — the platform never commits a partial
    /// desktop as a complete capture.
    ///
    /// The `monitor_id` is included for diagnostics only; it is the
    /// caller-provided wire identifier, not a path or pixel payload.
    #[error("monitor capture failed for {monitor_id}: {reason}")]
    MonitorCaptureFailed {
        /// Stable monitor id (from `MonitorDescriptor::id`).
        monitor_id: String,
        /// Categorical failure kind.
        reason: String,
    },
    /// The underlying capture pipeline failed.
    #[error("capture pipeline failed: {0}")]
    Pipeline(String),
    /// The capture output was rejected (e.g. zero-byte frame).
    #[error("invalid capture output: {0}")]
    InvalidOutput(String),
    /// The crop lies outside the captured framebuffer.
    #[error("crop outside framebuffer: {0}")]
    CropOutOfBounds(String),
    /// A coordinate transform produced a non-finite value.
    #[error("coordinate transform failed: {0}")]
    CoordinateTransform(String),
    /// The captured framebuffer would exceed the engine's allocation
    /// guard. The cap exists so a malformed layout can never cause the
    /// process to allocate hundreds of GB.
    #[error("framebuffer too large: requested {width}x{height} bytes")]
    FramebufferTooLarge {
        /// Requested width in pixels.
        width: u32,
        /// Requested height in pixels.
        height: u32,
    },
}

impl From<CaptureError> for pixelgrab_contracts::PlatformError {
    fn from(err: CaptureError) -> Self {
        use pixelgrab_contracts::{PlatformError, PlatformErrorKind};
        let kind = match &err {
            CaptureError::UnsupportedFormat(_) => PlatformErrorKind::Unsupported,
            CaptureError::MonitorEnumeration(_) => PlatformErrorKind::MonitorQueryFailed,
            CaptureError::MonitorCaptureFailed { .. } => PlatformErrorKind::CaptureUnavailable,
            CaptureError::Pipeline(_) => PlatformErrorKind::CaptureUnavailable,
            CaptureError::InvalidOutput(_) => PlatformErrorKind::CaptureUnavailable,
            CaptureError::CropOutOfBounds(_) => PlatformErrorKind::CoordinateTransform,
            CaptureError::CoordinateTransform(_) => PlatformErrorKind::CoordinateTransform,
            CaptureError::FramebufferTooLarge { .. } => PlatformErrorKind::CaptureUnavailable,
        };
        PlatformError::new(kind, err.to_string())
    }
}

/// One active platform video-recording session. Dropping a session without
/// calling `stop` is cancellation: implementations must release capture and
/// encoder resources and must not publish a partial MP4.
pub trait RecordingSession: std::fmt::Debug + Send {
    /// Suspend frame writing. Repeated calls are idempotent.
    fn pause(&self) -> PlatformResult<()>;
    /// Resume frame writing after a pause. Repeated calls are idempotent.
    fn resume(&self) -> PlatformResult<()>;
    /// Finalize the recording and consume the session.
    fn stop(self: Box<Self>) -> PlatformResult<RecordingResult>;
    /// Current lifecycle state.
    fn state(&self) -> RecordingState;
    /// Media duration recorded so far in milliseconds, excluding paused
    /// time. The orchestrator publishes this on the recording status so
    /// the frontend never keeps its own clock.
    fn duration_ms(&self) -> u64;
}

/// The platform contract.
///
/// All methods are synchronously callable; the orchestrator is responsible for
/// dispatching them onto the appropriate runtime. The contract is intentionally
/// `Send + Sync` so the orchestrator can be wrapped in `Arc` and shared across
/// Tauri command handlers.
pub trait PixelGrabPlatform: std::fmt::Debug + Send + Sync + std::any::Any {
    /// Enumerate the current monitor layout.
    fn monitor_layout(&self) -> PlatformResult<MonitorLayout>;

    /// Invalidate the cached monitor layout. The next call to
    /// `monitor_layout` re-queries the OS instead of returning the cached
    /// value. Sessions that are about to start a capture should call this
    /// when the OS reports a display, DPI, resolution, work-area, or
    /// topology change so the next capture uses fresh geometry.
    ///
    /// The default implementation is a no-op (the synthetic adapter does
    /// not need to invalidate anything — it shares state with the test).
    /// Windows replaces it with a flag the capture engine checks.
    fn invalidate_layout(&self) {}

    /// Current cursor position in physical desktop coordinates. Used by
    /// cursor-monitor shelf targeting (issue #63): the shelf anchors to
    /// the monitor the pointer is over when the user selects "cursor"
    /// as the target display.
    ///
    /// Returns `None` when the platform has no interactive desktop
    /// session (CI, service context). The default implementation returns
    /// `None`; Windows queries `GetCursorPos`, and the synthetic adapter
    /// exposes a test-controlled value.
    fn cursor_position(&self) -> Option<pixelgrab_contracts::coordinate::PhysicalPoint> {
        None
    }

    /// Run a capture pipeline and return a `CaptureResolution`.
    fn capture(&self, request: &CaptureRequest) -> PlatformResult<CaptureResolution>;

    /// Start one region video recording. Platforms opt in explicitly;
    /// Windows implements the native recorder and the synthetic adapter
    /// provides deterministic CI.
    fn start_recording(
        &self,
        _request: &RecordingRequest,
    ) -> PlatformResult<Box<dyn RecordingSession>> {
        Err(pixelgrab_contracts::PlatformError::new(
            pixelgrab_contracts::PlatformErrorKind::Unsupported,
            "platform does not expose video recording",
        ))
    }

    fn render_video(
        &self,
        _request: &VideoRenderRequest,
        _on_progress: &mut dyn FnMut(u8) -> ControlFlow<()>,
    ) -> PlatformResult<Option<RecordingResult>> {
        Err(pixelgrab_contracts::PlatformError::new(
            pixelgrab_contracts::PlatformErrorKind::Unsupported,
            "platform does not expose video editing",
        ))
    }

    /// Tell the platform where the cache lives so each capture's freeze
    /// frame is written as a local file under `<root>/frames` (issue #63)
    /// rather than an inline base64 data URL. Called once at startup,
    /// before the first capture. Required: a platform without a frame
    /// transport must say so explicitly, so the fallback cannot be reached
    /// silently.
    fn set_cache_root(&self, root: std::path::PathBuf);

    /// Release immutable source pixels at the end of a capture session.
    /// Layout refresh and non-terminal exports must preserve them.
    fn release_capture(&self) {}

    /// Write the flattened PNG bytes for the given selection. Returns the
    /// absolute path the PNG was written to.
    fn write_png(
        &self,
        capture_id: &str,
        bounds: PhysicalBounds,
        rgba: &[u8],
    ) -> PlatformResult<std::path::PathBuf>;

    /// Flatten a physical crop from the most recent capture. Returns the
    /// RGBA pixel buffer and the resulting size. The flattened buffer is
    /// the single source from which the PNG and bitmap clipboard
    /// representations are derived (per the tracer-02 acceptance criteria).
    ///
    /// The default implementation rejects the call with `Unsupported` so the
    /// synthetic adapter (which has no captured pixels) does not need to
    /// override it; Windows replaces it with a frozen-framebuffer read.
    fn flatten_crop(
        &self,
        _capture_id: &str,
        _crop: PhysicalBounds,
    ) -> PlatformResult<(Vec<u8>, PhysicalSize)> {
        Err(pixelgrab_contracts::PlatformError::new(
            pixelgrab_contracts::PlatformErrorKind::Unsupported,
            "platform does not expose a frozen framebuffer",
        ))
    }

    /// Publish the flattened crop to the system clipboard as both PNG and
    /// a bitmap-compatible representation. Returns Ok when the platform
    /// does not own a clipboard (synthetic adapter).
    fn publish_clipboard(
        &self,
        _capture_id: &str,
        _rgba: &[u8],
        _size: PhysicalSize,
    ) -> PlatformResult<()> {
        Ok(())
    }

    /// Publish an existing on-disk PNG to the system clipboard. Tracer 08
    /// uses this for the shelf card Copy quick action: the cached PNG is
    /// re-published to the clipboard without re-flattening the crop.
    ///
    /// The default implementation reads the PNG bytes, decodes them via
    /// the `png` crate, and forwards the resulting RGBA buffer to
    /// `publish_clipboard`. Platforms that own a native clipboard (e.g.
    /// Windows via `arboard`) can override this to write the PNG bytes
    /// directly.
    fn publish_png_clipboard(&self, png_path: &Path) -> PlatformResult<()> {
        let bytes = std::fs::read(png_path).map_err(|err| {
            pixelgrab_contracts::PlatformError::new(
                pixelgrab_contracts::PlatformErrorKind::Io,
                format!("read png for clipboard: {err}"),
            )
        })?;
        let decoder = png::Decoder::new(bytes.as_slice());
        let mut reader = decoder.read_info().map_err(|e| {
            pixelgrab_contracts::PlatformError::new(
                pixelgrab_contracts::PlatformErrorKind::InvalidPayload,
                format!("decode png: {e}"),
            )
        })?;
        let mut buf = vec![0u8; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).map_err(|e| {
            pixelgrab_contracts::PlatformError::new(
                pixelgrab_contracts::PlatformErrorKind::InvalidPayload,
                format!("read png frame: {e}"),
            )
        })?;
        buf.truncate(info.buffer_size());
        let size = PhysicalSize::new(info.width, info.height);
        let capture_id = png_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("cached");
        self.publish_clipboard(capture_id, &buf, size)
    }

    /// Start an external drag-and-drop operation. The platform contract
    /// owns the OLE state for the full synchronous drag loop: it must
    /// hold the file handle for the backing PNG, the COM allocations, and
    /// any cache lock alive until `DoDragDrop` returns. The default
    /// implementation rejects the call with `Unsupported` so the synthetic
    /// adapter must opt in explicitly. The Windows adapter implements
    /// `IDataObject` / `IDropSource` and translates the terminal HRESULT
    /// into a `DragResult`.
    fn start_drag(&self, _request: &DragRequest) -> PlatformResult<DragResult> {
        Err(pixelgrab_contracts::PlatformError::new(
            pixelgrab_contracts::PlatformErrorKind::Unsupported,
            "platform does not expose an external drag implementation",
        ))
    }

    /// Publish an existing cached file, such as a recording's MP4, to the
    /// clipboard as a file list so Explorer and file-aware applications
    /// paste the file itself. The default rejects the call with
    /// `Unsupported`; errors never include the path.
    fn publish_file_clipboard(&self, _path: &Path) -> PlatformResult<()> {
        Err(pixelgrab_contracts::PlatformError::new(
            pixelgrab_contracts::PlatformErrorKind::Unsupported,
            "platform does not expose a file clipboard",
        ))
    }

    /// Open an existing cached file in the user's default application. The
    /// default rejects the call with `Unsupported`; errors never include the
    /// path.
    fn open_file(&self, _path: &Path) -> PlatformResult<()> {
        Err(pixelgrab_contracts::PlatformError::new(
            pixelgrab_contracts::PlatformErrorKind::Unsupported,
            "platform cannot open files",
        ))
    }
}
