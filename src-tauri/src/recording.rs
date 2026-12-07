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
    normalize_video_region, session::SessionTransitionReason, CacheEntry, PhysicalBounds,
    PlatformError, PlatformErrorKind, PlatformResult, RecordingRequest, RecordingState,
    RecordingStatus, SessionState, RECORDING_BUSY_NOTICE, VIDEO_FRAME_RATE,
};
use uuid::Uuid;

use crate::cache::{Cache, CacheVideoCommitRequest};
use crate::platform::{PixelGrabPlatform, RecordingSession};
use crate::session::state::SessionOrchestrator;

pub mod hud;

#[derive(Debug)]
struct ActiveRecording {
    recording_id: String,
    session: Option<Box<dyn RecordingSession>>,
    region: PhysicalBounds,
    monitor_id: String,
    staging_dir: std::path::PathBuf,
}

/// Coordinates one active video recording. Clone handles share the same
/// underlying active-session state.
///
/// The orchestrator is the only owner of the recording half of the session
/// lifecycle: every native step is paired with its `SessionState`
/// transition (`Selecting -> Recording <-> Paused -> Finalizing -> Cleanup
/// -> Idle`), so the session's overlap guard rejects captures and reopens
/// for exactly as long as a recording holds native resources.
#[derive(Debug, Clone)]
pub struct RecordingOrchestrator {
    platform: Arc<dyn PixelGrabPlatform>,
    cache: Arc<Cache>,
    session: Arc<SessionOrchestrator>,
    active: Arc<Mutex<Option<ActiveRecording>>>,
}

impl RecordingOrchestrator {
    /// Create an orchestrator over the platform seam, the durable cache,
    /// and the session whose state the recording drives.
    pub fn new(
        platform: Arc<dyn PixelGrabPlatform>,
        cache: Arc<Cache>,
        session: Arc<SessionOrchestrator>,
    ) -> Self {
        Self {
            platform,
            cache,
            session,
            active: Arc::new(Mutex::new(None)),
        }
    }

    /// Normalize `candidate` against the selected monitor and start a
    /// recording from the overlay's `Selecting` state.
    ///
    /// Only one recording may be active at a time. The session is claimed
    /// (`Selecting -> Recording`) before any native resource is acquired,
    /// and the active-slot lock is held across platform startup, so a
    /// concurrent caller is rejected with `InvalidSessionState` without
    /// touching the platform. A failure after the claim walks the session
    /// back to `Idle`.
    pub fn start(
        &self,
        candidate: PhysicalBounds,
        monitor_id: &str,
    ) -> PlatformResult<RecordingStatus> {
        let mut active_slot = self.active.lock();
        if active_slot.is_some() {
            return Err(PlatformError::new(
                PlatformErrorKind::InvalidSessionState,
                "a recording is already active",
            ));
        }
        self.session.begin_recording()?;
        match self.start_native(candidate, monitor_id) {
            Ok(active) => {
                let status = status_for(&active);
                *active_slot = Some(active);
                Ok(status)
            }
            Err(err) => {
                let _ = self
                    .session
                    .end_recording(SessionTransitionReason::RecordingFailed);
                Err(err)
            }
        }
    }

    fn start_native(
        &self,
        candidate: PhysicalBounds,
        monitor_id: &str,
    ) -> PlatformResult<ActiveRecording> {
        let layout = self.platform.monitor_layout()?;
        let monitor = resolve_monitor(&layout, monitor_id, &candidate)?;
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
        let staging_dir = root.join("recordings").join(&recording_id);
        let output_path = staging_dir.join("capture.mp4");
        let request = RecordingRequest {
            monitor_id: monitor_id.to_string(),
            monitor_bounds: monitor.bounds,
            region,
            frame_rate: VIDEO_FRAME_RATE,
            capture_cursor: true,
            output_path,
        };
        let session = self.platform.start_recording(&request)?;
        Ok(ActiveRecording {
            recording_id,
            session: Some(session),
            region,
            monitor_id: monitor_id.to_string(),
            staging_dir,
        })
    }

    /// Pause the active recording: `Recording -> Paused`.
    pub fn pause(&self) -> PlatformResult<RecordingStatus> {
        let active = self.active.lock();
        let Some(active) = active.as_ref() else {
            return Err(no_active_recording());
        };
        active.session.as_ref().expect("active session").pause()?;
        if self.session.current_state() == SessionState::Recording {
            self.session.pause_recording()?;
        }
        Ok(status_for(active))
    }

    /// Resume the active recording: `Paused -> Recording`.
    pub fn resume(&self) -> PlatformResult<RecordingStatus> {
        let active = self.active.lock();
        let Some(active) = active.as_ref() else {
            return Err(no_active_recording());
        };
        active.session.as_ref().expect("active session").resume()?;
        if self.session.current_state() == SessionState::Paused {
            self.session.resume_recording()?;
        }
        Ok(status_for(active))
    }

    /// Snapshot the active recording, or `None` when idle.
    pub fn status(&self) -> Option<RecordingStatus> {
        self.active.lock().as_ref().map(status_for)
    }

    /// Cancel the active recording and return the session to `Idle`.
    /// Dropping the platform session owns removal of partial capture
    /// artifacts.
    pub fn cancel(&self) -> PlatformResult<()> {
        let mut active = self.active.lock();
        if active.take().is_none() {
            return Err(no_active_recording());
        }
        self.session
            .end_recording(SessionTransitionReason::RecordingCancelled)
    }

    /// Stop and finalize the active recording, commit it to the cache, and
    /// remove the recording staging directory. The session is `Finalizing`
    /// while the MP4 is finalized and committed, and returns to `Idle`
    /// afterwards whether or not that succeeds. Failure after resource
    /// acquisition still releases the active session so the next operation
    /// can start; staging cleanup runs for finalization and cache-commit
    /// failures as well as for success.
    pub fn stop(&self) -> PlatformResult<CacheEntry> {
        let mut active_slot = self.active.lock();
        let Some(active) = active_slot.take() else {
            return Err(no_active_recording());
        };
        let staging_dir = active.staging_dir.clone();
        if let Err(err) = self.session.begin_finalizing() {
            log::warn!("recording stop: session was not recording ({:?})", err.kind);
        }
        let result = self.finalize(active);
        let _ = std::fs::remove_dir_all(&staging_dir);
        let reason = if result.is_ok() {
            SessionTransitionReason::RecordingFinalized
        } else {
            SessionTransitionReason::RecordingFailed
        };
        if let Err(err) = self.session.end_recording(reason) {
            log::warn!("recording stop: session did not end ({:?})", err.kind);
        }
        result
    }

    fn finalize(&self, mut active: ActiveRecording) -> PlatformResult<CacheEntry> {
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
        })?;
        Ok(commit.entry)
    }
}

/// Reject a capture or shelf reopen while a recording owns the session.
///
/// The recording is left untouched; the user is told on the recording HUD
/// (the only PixelGrab surface visible while recording) and the caller gets
/// `InvalidSessionState`. Callers must not raise other UI for this error.
pub fn reject_while_recording<R: tauri::Runtime>(
    session: &SessionOrchestrator,
    handle: &tauri::AppHandle<R>,
) -> PlatformResult<()> {
    if !session.current_state().is_recording() {
        return Ok(());
    }
    hud::notify(handle, RECORDING_BUSY_NOTICE);
    Err(PlatformError::new(
        PlatformErrorKind::InvalidSessionState,
        RECORDING_BUSY_NOTICE,
    ))
}

/// Resolve the monitor that owns a recording region.
///
/// The caller names the monitor it selected the region on. When that id
/// is unknown to the layout — a stale id from a hot-plugged display, or a
/// frontend that could not read the layout — the monitor with the largest
/// overlap wins. The region itself is authoritative about which display
/// the user pointed at, so a stale id must not fail the recording.
fn resolve_monitor<'a>(
    layout: &'a pixelgrab_contracts::monitor::MonitorLayout,
    monitor_id: &str,
    candidate: &PhysicalBounds,
) -> PlatformResult<&'a pixelgrab_contracts::monitor::MonitorDescriptor> {
    if let Some(monitor) = layout.monitors.iter().find(|m| m.id == monitor_id) {
        return Ok(monitor);
    }
    layout
        .monitors
        .iter()
        .filter(|monitor| overlap_area(&monitor.bounds, candidate) > 0)
        .max_by_key(|monitor| overlap_area(&monitor.bounds, candidate))
        .ok_or_else(|| {
            PlatformError::new(
                PlatformErrorKind::MonitorQueryFailed,
                format!("monitor id not found: {monitor_id}"),
            )
        })
}

/// Overlapping pixel area of two physical rectangles.
fn overlap_area(a: &PhysicalBounds, b: &PhysicalBounds) -> i64 {
    let overlap = a.intersect(b);
    if overlap.is_empty() {
        0
    } else {
        overlap.size.width as i64 * overlap.size.height as i64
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
        duration_ms: active
            .session
            .as_ref()
            .map(|session| session.duration_ms())
            .unwrap_or(0),
    }
}

fn no_active_recording() -> PlatformError {
    PlatformError::new(PlatformErrorKind::InvalidPayload, "no recording is active")
}
