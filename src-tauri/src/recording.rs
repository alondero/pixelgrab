//! Video-recording orchestration.
//!
//! This module owns the platform-neutral part of a recording lifecycle:
//! single-active-session policy, region normalization, staging paths under
//! the cache root, cancellation cleanup, and handoff of a finalized recording
//! to the durable cache. Native capture/encoding stays behind
//! `PixelGrabPlatform::start_recording`.

use std::sync::Arc;

use parking_lot::Mutex;
use pixelgrab_contracts::{
    normalize_video_region, CacheEntry, PhysicalBounds, PlatformError, PlatformErrorKind,
    PlatformResult, RecordingRequest, RecordingState, RecordingStatus, VIDEO_FRAME_RATE,
};
use uuid::Uuid;

use crate::cache::{Cache, CacheVideoCommitRequest};
use crate::platform::{PixelGrabPlatform, RecordingSession};

#[derive(Debug)]
struct ActiveRecording {
    recording_id: String,
    session: Option<Box<dyn RecordingSession>>,
    region: PhysicalBounds,
    monitor_id: String,
}

/// Coordinates one active video recording. Clone handles share the same
/// underlying active-session state.
#[derive(Debug, Clone)]
pub struct RecordingOrchestrator {
    platform: Arc<dyn PixelGrabPlatform>,
    cache: Arc<Cache>,
    active: Arc<Mutex<Option<ActiveRecording>>>,
}

impl RecordingOrchestrator {
    /// Create an orchestrator over the platform seam and durable cache.
    pub fn new(platform: Arc<dyn PixelGrabPlatform>, cache: Arc<Cache>) -> Self {
        Self {
            platform,
            cache,
            active: Arc::new(Mutex::new(None)),
        }
    }

    /// Normalize `candidate` against the selected monitor and start a
    /// recording. Only one recording may be active at a time.
    pub fn start(
        &self,
        candidate: PhysicalBounds,
        monitor_id: &str,
    ) -> PlatformResult<RecordingStatus> {
        if self.active.lock().is_some() {
            return Err(PlatformError::new(
                PlatformErrorKind::InvalidPayload,
                "a recording is already active",
            ));
        }
        let layout = self.platform.monitor_layout()?;
        let monitor = layout
            .monitors
            .iter()
            .find(|monitor| monitor.id == monitor_id)
            .ok_or_else(|| {
                PlatformError::new(
                    PlatformErrorKind::MonitorQueryFailed,
                    format!("monitor id not found: {monitor_id}"),
                )
            })?;
        let region = normalize_video_region(candidate, monitor).ok_or_else(|| {
            PlatformError::new(
                PlatformErrorKind::InvalidPayload,
                "selection cannot produce a video region on the selected monitor",
            )
        })?;
        let root = self.cache.cache_root().ok_or_else(|| {
            PlatformError::new(PlatformErrorKind::Io, "cache root is not configured")
        })?;
        let recording_id = Uuid::new_v4().to_string();
        let output_path = root
            .join("recordings")
            .join(&recording_id)
            .join("capture.mp4");
        let request = RecordingRequest {
            monitor_id: monitor_id.to_string(),
            region,
            frame_rate: VIDEO_FRAME_RATE,
            capture_cursor: true,
            output_path,
        };
        let session = self.platform.start_recording(&request)?;
        let active = ActiveRecording {
            recording_id: recording_id.clone(),
            session: Some(session),
            region,
            monitor_id: monitor_id.to_string(),
        };
        *self.active.lock() = Some(active);
        Ok(RecordingStatus {
            recording_id,
            state: RecordingState::Recording,
            region,
            monitor_id: monitor_id.to_string(),
        })
    }

    /// Pause the active recording.
    pub fn pause(&self) -> PlatformResult<RecordingStatus> {
        let active = self.active.lock();
        let Some(active) = active.as_ref() else {
            return Err(no_active_recording());
        };
        active.session.as_ref().expect("active session").pause()?;
        Ok(status_for(active))
    }

    /// Resume the active recording.
    pub fn resume(&self) -> PlatformResult<RecordingStatus> {
        let active = self.active.lock();
        let Some(active) = active.as_ref() else {
            return Err(no_active_recording());
        };
        active.session.as_ref().expect("active session").resume()?;
        Ok(status_for(active))
    }

    /// Snapshot the active recording, or `None` when idle.
    pub fn status(&self) -> Option<RecordingStatus> {
        self.active.lock().as_ref().map(status_for)
    }

    /// Cancel the active recording. Dropping the platform session owns
    /// removal of partial capture artifacts.
    pub fn cancel(&self) -> PlatformResult<()> {
        let mut active = self.active.lock();
        if active.take().is_none() {
            return Err(no_active_recording());
        }
        Ok(())
    }

    /// Stop and finalize the active recording, commit it to the cache, and
    /// remove the recording staging directory. Failure after resource
    /// acquisition still releases the active session so the next operation can
    /// start; the platform session's drop path owns native cleanup.
    pub fn stop(&self) -> PlatformResult<CacheEntry> {
        let mut active_slot = self.active.lock();
        let Some(mut active) = active_slot.take() else {
            return Err(no_active_recording());
        };
        let session = active.session.take().ok_or_else(|| {
            PlatformError::new(
                PlatformErrorKind::InvalidPayload,
                "recording session missing",
            )
        })?;
        let result = session.stop()?;
        let thumbnail_path = result.thumbnail_path.clone().ok_or_else(|| {
            PlatformError::new(
                PlatformErrorKind::InvalidPayload,
                "recording finalized without a first-frame thumbnail",
            )
        })?;
        let commit = self.cache.commit_video(CacheVideoCommitRequest {
            bounds: active.region,
            size: result.size,
            mp4_path: result.output_path.clone(),
            thumbnail_path,
            duration_ms: result.duration_ms,
            metadata: Default::default(),
            monitor_id: active.monitor_id.clone(),
        });
        if let Some(parent) = result.output_path.parent() {
            let _ = std::fs::remove_dir_all(parent);
        }
        Ok(commit?.entry)
    }
}

fn status_for(active: &ActiveRecording) -> RecordingStatus {
    RecordingStatus {
        recording_id: active.recording_id.clone(),
        state: active
            .session
            .as_ref()
            .map(|session| session.state())
            .unwrap_or(RecordingState::Stopped),
        region: active.region,
        monitor_id: active.monitor_id.clone(),
    }
}

fn no_active_recording() -> PlatformError {
    PlatformError::new(PlatformErrorKind::InvalidPayload, "no recording is active")
}
