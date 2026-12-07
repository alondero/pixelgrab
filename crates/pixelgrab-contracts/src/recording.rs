//! Platform-neutral video-recording contracts and pure timing/geometry logic.
//!
//! The types in this module deliberately avoid Windows, macOS, Linux, and
//! encoder implementation details so the session orchestrator can use one
//! lifecycle across native backends and deterministic synthetic tests.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::coordinate::{PhysicalBounds, PhysicalSize};
use crate::monitor::MonitorDescriptor;

/// Minimum width or height accepted for an H.264 4:2:0 region recording.
pub const VIDEO_MIN_DIMENSION: u32 = 64;
/// v1 recording frame rate.
pub const VIDEO_FRAME_RATE: u32 = 30;
/// Maximum recorded media duration before automatic finalization.
pub const MAX_RECORDING_DURATION_MS: u64 = 600_000;
/// Minimum free bytes that must remain on the cache volume while recording.
pub const MIN_FREE_DISK_BYTES: u64 = 500 * 1024 * 1024;
/// Notice shown on the recording bar when a capture or shelf reopen is
/// requested while a recording owns the session. Also the message of the
/// `InvalidSessionState` error returned to that request.
pub const RECORDING_BUSY_NOTICE: &str = "Recording in progress — stop or cancel first";
/// Hundred-nanosecond units in one second, the Media Foundation timebase.
pub const HNS_PER_SECOND: i64 = 10_000_000;

/// Kind of media stored in a cache entry or shown on a shelf card.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    /// Still PNG capture.
    #[default]
    Image,
    /// MP4 video recording with a PNG first-frame thumbnail.
    Video,
}

impl MediaKind {
    /// File extension of the file this kind delivers, without the dot.
    pub fn file_extension(self) -> &'static str {
        match self {
            Self::Image => "png",
            Self::Video => "mp4",
        }
    }

    /// Human-readable file type, used as the Save As dialog filter name.
    pub fn file_type_label(self) -> &'static str {
        match self {
            Self::Image => "PNG image",
            Self::Video => "MP4 video",
        }
    }
}

/// Runtime state exposed by a platform recording session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingState {
    /// Frames are being captured and encoded.
    Recording,
    /// Capture is suspended; incoming frames are discarded and media time is frozen.
    Paused,
    /// The session has stopped or is otherwise no longer writable.
    Stopped,
}

/// Platform-independent request used to start one region recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingRequest {
    /// Stable monitor identifier from `MonitorDescriptor::id`.
    pub monitor_id: String,
    /// Physical bounds of the monitor the region belongs to. The
    /// platform uses it to map the region onto the captured frame, so
    /// the recorded area cannot silently drift to another display.
    pub monitor_bounds: PhysicalBounds,
    /// Even-sized single-monitor physical region to record.
    pub region: PhysicalBounds,
    /// Requested frame rate. v1 uses 30 fps.
    pub frame_rate: u32,
    /// Whether the platform should include the cursor in captured frames.
    pub capture_cursor: bool,
    /// Destination MP4 path inside the application's recording staging root.
    pub output_path: PathBuf,
}

/// Request from the overlay to start recording a candidate region. The
/// backend normalizes the candidate before it becomes a platform request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartRecordingRequest {
    /// Monitor containing the candidate region.
    pub monitor_id: String,
    /// Candidate physical region; even-size/minimum snapping is backend-owned.
    pub region: PhysicalBounds,
}

/// Public snapshot of an active recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingStatus {
    /// Opaque session identifier assigned by the orchestrator.
    pub recording_id: String,
    /// Current platform session state.
    pub state: RecordingState,
    /// Normalized physical region being recorded.
    pub region: PhysicalBounds,
    /// Monitor that owns the recorded region.
    pub monitor_id: String,
    /// Recorded media duration so far in milliseconds, excluding paused
    /// time. The recording HUD reads this to render the elapsed timer
    /// without keeping its own clock.
    #[serde(default)]
    pub duration_ms: u64,
}

/// Result produced after a recording session finalizes successfully.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingResult {
    /// Finalized MP4 path inside the application's recording staging root.
    pub output_path: PathBuf,
    /// First-frame PNG thumbnail path, when at least one frame was captured.
    pub thumbnail_path: Option<PathBuf>,
    /// Recorded media duration in milliseconds, excluding paused time.
    pub duration_ms: u64,
    /// Number of frames written to the container.
    pub frame_count: u64,
    /// Pixel dimensions of the encoded video.
    pub size: PhysicalSize,
}

/// Clamp a candidate physical region to one monitor and normalize it for
/// H.264 4:2:0 encoding. The result always has even dimensions of at least
/// 64×64 physical pixels and remains inside `monitor`.
///
/// Small or partly off-monitor selections are expanded only up to the
/// monitor's usable even dimensions. A disjoint selection, or a monitor too
/// small to contain a valid H.264 region, returns `None`.
pub fn normalize_video_region(
    region: PhysicalBounds,
    monitor: &MonitorDescriptor,
) -> Option<PhysicalBounds> {
    let max_width = monitor.bounds.size.width & !1;
    let max_height = monitor.bounds.size.height & !1;
    if max_width < VIDEO_MIN_DIMENSION || max_height < VIDEO_MIN_DIMENSION {
        return None;
    }
    let intersection = region.intersect(&monitor.bounds);
    if intersection.is_empty() {
        return None;
    }

    let width = (intersection.size.width & !1)
        .max(VIDEO_MIN_DIMENSION)
        .min(max_width);
    let height = (intersection.size.height & !1)
        .max(VIDEO_MIN_DIMENSION)
        .min(max_height);

    let right = monitor.bounds.origin.x + max_width as i32;
    let bottom = monitor.bounds.origin.y + max_height as i32;
    let mut x = intersection
        .origin
        .x
        .clamp(monitor.bounds.origin.x, right - width as i32);
    let mut y = intersection
        .origin
        .y
        .clamp(monitor.bounds.origin.y, bottom - height as i32);
    if x + width as i32 > right {
        x = right - width as i32;
    }
    if y + height as i32 > bottom {
        y = bottom - height as i32;
    }
    Some(PhysicalBounds::from_xywh(x, y, width, height))
}

/// Pause-aware media timeline for a recording session.
///
/// All input and output times use hundred-nanosecond units. Frames received
/// while paused produce no sample timestamp. When recording resumes, the
/// paused wall-clock interval is subtracted so the MP4 media timeline
/// continues without a frozen gap. Returned sample timestamps are strictly
/// monotonic even if a backend reports duplicate or slightly regressive
/// frame times.
#[derive(Debug, Clone)]
pub struct RecordingTimeline {
    frame_interval_hns: i64,
    start_hns: Option<i64>,
    pause_started_hns: Option<i64>,
    paused_total_hns: i64,
    last_pts_hns: Option<i64>,
}

impl RecordingTimeline {
    /// Create a timeline for a frame rate. Rates of zero are treated as one
    /// frame per second rather than causing division by zero.
    pub fn new(frame_rate: u32) -> Self {
        let fps = frame_rate.max(1) as i64;
        Self {
            frame_interval_hns: (HNS_PER_SECOND / fps).max(1),
            start_hns: None,
            pause_started_hns: None,
            paused_total_hns: 0,
            last_pts_hns: None,
        }
    }

    /// Frame interval in hundred-nanosecond units.
    pub fn frame_interval_hns(&self) -> i64 {
        self.frame_interval_hns
    }

    /// Mark the wall-clock recording start. The first frame at the same
    /// instant receives presentation time zero.
    pub fn begin(&mut self, now_hns: i64) {
        self.start_hns = Some(now_hns);
        self.pause_started_hns = None;
        self.paused_total_hns = 0;
        self.last_pts_hns = None;
    }

    /// Suspend writing at `now_hns`. Repeated pauses are idempotent.
    pub fn pause(&mut self, now_hns: i64) {
        if self.start_hns.is_some() && self.pause_started_hns.is_none() {
            self.pause_started_hns = Some(now_hns);
        }
    }

    /// Resume writing at `now_hns`, folding the paused interval into the
    /// accumulated pause total. Resume without a matching pause is a no-op.
    pub fn resume(&mut self, now_hns: i64) {
        if let Some(paused_at) = self.pause_started_hns.take() {
            self.paused_total_hns = self
                .paused_total_hns
                .saturating_add(now_hns.saturating_sub(paused_at).max(0));
        }
    }

    /// Return the media presentation timestamp for a frame, or `None` while
    /// paused. The first frame establishes time zero when `begin` was not
    /// called first.
    pub fn timestamp_for_frame(&mut self, frame_time_hns: i64) -> Option<i64> {
        if self.pause_started_hns.is_some() {
            return None;
        }
        if self.start_hns.is_none() {
            self.start_hns = Some(frame_time_hns);
        }
        let start = self.start_hns.unwrap_or(frame_time_hns);
        let elapsed = frame_time_hns
            .saturating_sub(start)
            .saturating_sub(self.paused_total_hns)
            .max(0);
        let pts = match self.last_pts_hns {
            Some(last) => elapsed.max(last.saturating_add(1)),
            None => elapsed,
        };
        self.last_pts_hns = Some(pts);
        Some(pts)
    }

    /// Current recorded media duration, excluding paused time. While paused
    /// the duration remains frozen at the pause instant.
    pub fn duration_hns(&self, now_hns: i64) -> i64 {
        let Some(start) = self.start_hns else {
            return 0;
        };
        let end = self.pause_started_hns.unwrap_or(now_hns);
        end.saturating_sub(start)
            .saturating_sub(self.paused_total_hns)
            .max(0)
    }
}

#[cfg(test)]
mod media_kind_tests {
    use super::*;

    #[test]
    fn media_kinds_name_their_delivered_file_type() {
        assert_eq!(MediaKind::Image.file_extension(), "png");
        assert_eq!(MediaKind::Image.file_type_label(), "PNG image");
        assert_eq!(MediaKind::Video.file_extension(), "mp4");
        assert_eq!(MediaKind::Video.file_type_label(), "MP4 video");
    }
}
