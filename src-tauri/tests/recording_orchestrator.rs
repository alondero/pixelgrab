//! Recording orchestrator lifecycle tests. The orchestrator owns staging,
//! single-active-session policy, cancellation cleanup, and handoff of a
//! finalized synthetic recording into the durable media cache.

use std::fs;
use std::sync::{Arc, Condvar, Mutex};

use pixelgrab_contracts::capture::{CaptureFormat, CaptureRequest, CaptureResolution};
use pixelgrab_contracts::coordinate::PhysicalBounds;
use pixelgrab_contracts::{
    MediaKind, PlatformErrorKind, PlatformResult, RecordingRequest, RecordingState, SessionState,
};
use pixelgrab_lib::cache::Cache;
use pixelgrab_lib::platform::synthetic::SyntheticPlatform;
use pixelgrab_lib::platform::{PixelGrabPlatform, RecordingSession};
use pixelgrab_lib::recording::RecordingOrchestrator;
use pixelgrab_lib::SessionOrchestrator;

fn root(label: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "pixelgrab-recording-orchestrator-{label}-{}",
        uuid::Uuid::new_v4().simple()
    ))
}

#[derive(Debug)]
struct BlockingRecordingPlatform {
    synthetic: SyntheticPlatform,
    state: Mutex<BlockingState>,
    condvar: Condvar,
    stop_gate: Arc<StopGate>,
}

#[derive(Debug)]
struct BlockingState {
    entered: usize,
    release: bool,
}

/// Holds `RecordingSession::stop` until the test releases it, so the test
/// can observe the session while finalization is in flight.
#[derive(Debug, Default)]
struct StopGate {
    state: Mutex<StopGateState>,
    condvar: Condvar,
}

#[derive(Debug, Default)]
struct StopGateState {
    armed: bool,
    stopping: bool,
    released: bool,
}

#[derive(Debug)]
struct GatedRecordingSession {
    inner: Box<dyn RecordingSession>,
    gate: Arc<StopGate>,
}

impl RecordingSession for GatedRecordingSession {
    fn pause(&self) -> PlatformResult<()> {
        self.inner.pause()
    }

    fn resume(&self) -> PlatformResult<()> {
        self.inner.resume()
    }

    fn stop(self: Box<Self>) -> PlatformResult<pixelgrab_contracts::RecordingResult> {
        {
            let mut state = self.gate.state.lock().expect("gate");
            if state.armed {
                state.stopping = true;
                self.gate.condvar.notify_all();
                while !state.released {
                    state = self.gate.condvar.wait(state).expect("gate");
                }
            }
        }
        self.inner.stop()
    }

    fn state(&self) -> RecordingState {
        self.inner.state()
    }

    fn duration_ms(&self) -> u64 {
        self.inner.duration_ms()
    }
}

impl BlockingRecordingPlatform {
    fn new() -> Self {
        Self {
            synthetic: SyntheticPlatform::new(),
            state: Mutex::new(BlockingState {
                entered: 0,
                release: false,
            }),
            condvar: Condvar::new(),
            stop_gate: Arc::new(StopGate::default()),
        }
    }

    fn block_next_stop(&self) {
        self.stop_gate.state.lock().expect("gate").armed = true;
    }

    fn wait_until_stopping(&self) {
        let mut state = self.stop_gate.state.lock().expect("gate");
        while !state.stopping {
            let (next, timeout) = self
                .stop_gate
                .condvar
                .wait_timeout(state, std::time::Duration::from_secs(2))
                .expect("gate");
            assert!(!timeout.timed_out(), "stop did not reach the platform seam");
            state = next;
        }
    }

    fn release_stop(&self) {
        self.stop_gate.state.lock().expect("gate").released = true;
        self.stop_gate.condvar.notify_all();
    }

    fn wait_until_entered(&self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            if self.state.lock().expect("state").entered > 0 {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "first recording did not reach the platform seam"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn release(&self) {
        self.state.lock().expect("state").release = true;
        self.condvar.notify_all();
    }

    fn entered_count(&self) -> usize {
        self.state.lock().expect("state").entered
    }
}

impl PixelGrabPlatform for BlockingRecordingPlatform {
    fn monitor_layout(&self) -> PlatformResult<pixelgrab_contracts::MonitorLayout> {
        PixelGrabPlatform::monitor_layout(&self.synthetic)
    }

    fn capture(&self, request: &CaptureRequest) -> PlatformResult<CaptureResolution> {
        PixelGrabPlatform::capture(&self.synthetic, request)
    }

    fn set_cache_root(&self, root: std::path::PathBuf) {
        self.synthetic.set_cache_root(root);
    }

    fn write_png(
        &self,
        capture_id: &str,
        bounds: PhysicalBounds,
        rgba: &[u8],
    ) -> PlatformResult<std::path::PathBuf> {
        PixelGrabPlatform::write_png(&self.synthetic, capture_id, bounds, rgba)
    }

    fn start_recording(
        &self,
        request: &RecordingRequest,
    ) -> PlatformResult<Box<dyn RecordingSession>> {
        {
            let mut state = self.state.lock().expect("state");
            state.entered += 1;
            self.condvar.notify_all();
            while !state.release {
                state = self.condvar.wait(state).expect("state");
            }
        }
        let inner = PixelGrabPlatform::start_recording(&self.synthetic, request)?;
        Ok(Box::new(GatedRecordingSession {
            inner,
            gate: self.stop_gate.clone(),
        }))
    }
}

/// Walk a session into `Selecting`, the state the overlay is in when the
/// user presses Record.
fn select_region(session: &SessionOrchestrator) {
    session
        .request_capture(&CaptureRequest {
            format: CaptureFormat::VirtualDesktop,
            monitor_id: None,
            region: None,
        })
        .expect("capture");
    session.overlay_mounted().expect("overlay mounted");
    assert_eq!(session.current_state(), SessionState::Selecting);
}

struct Fixture {
    recording: RecordingOrchestrator,
    session: Arc<SessionOrchestrator>,
    cache: Arc<Cache>,
}

fn fixture_with(root: &std::path::Path, platform: Arc<dyn PixelGrabPlatform>) -> Fixture {
    let cache = Arc::new(Cache::new());
    cache
        .set_cache_root(Some(root.to_path_buf()))
        .expect("root");
    let session = Arc::new(SessionOrchestrator::new(platform.clone()));
    Fixture {
        recording: RecordingOrchestrator::new(platform, cache.clone(), session.clone()),
        session,
        cache,
    }
}

fn fixture(root: &std::path::Path) -> Fixture {
    fixture_with(root, Arc::new(SyntheticPlatform::new()))
}

#[test]
fn stop_commits_video_cache_entry_and_cleans_recording_staging() {
    let root = root("stop");
    fs::create_dir_all(&root).expect("mkdir");
    let Fixture {
        recording,
        session,
        cache,
    } = fixture(&root);
    select_region(&session);
    let status = recording
        .start(PhysicalBounds::from_xywh(7, 9, 319, 181), "monitor-0")
        .expect("start");
    assert_eq!(status.state, RecordingState::Recording);
    assert_eq!(session.current_state(), SessionState::Recording);
    assert!(
        session.last_capture().is_none(),
        "the frozen still frame is released once recording starts"
    );
    assert_eq!(status.region.size.width % 2, 0);
    assert_eq!(status.region.size.height % 2, 0);
    assert!(status.region.size.width >= 64);
    assert!(status.region.size.height >= 64);

    recording.pause().expect("pause");
    assert_eq!(
        recording.status().expect("status").state,
        RecordingState::Paused
    );
    assert_eq!(session.current_state(), SessionState::Paused);
    recording.resume().expect("resume");
    assert_eq!(session.current_state(), SessionState::Recording);
    let entry = recording.stop().expect("stop");
    assert_eq!(session.current_state(), SessionState::Idle);
    assert_eq!(entry.media_kind, MediaKind::Video);
    assert!(entry.media_path.expect("media").ends_with("capture.mp4"));
    assert!(cache.entry(&entry.shelf_id).is_some());
    assert!(recording.status().is_none());
    assert!(
        !root.join("recordings").exists()
            || fs::read_dir(root.join("recordings"))
                .expect("recordings")
                .next()
                .is_none(),
        "staging session directories are removed after commit"
    );
    select_region(&session);
    fs::remove_dir_all(&root).ok();
}

#[test]
fn single_active_recording_is_enforced_and_cancel_recovers() {
    let root = root("cancel");
    fs::create_dir_all(&root).expect("mkdir");
    let Fixture {
        recording, session, ..
    } = fixture(&root);
    select_region(&session);
    recording
        .start(PhysicalBounds::from_xywh(0, 0, 320, 180), "monitor-0")
        .expect("start");
    let second = recording
        .start(PhysicalBounds::from_xywh(0, 0, 320, 180), "monitor-0")
        .expect_err("a second concurrent recording is rejected");
    assert_eq!(second.kind, PlatformErrorKind::InvalidSessionState);
    assert_eq!(session.current_state(), SessionState::Recording);
    recording.pause().expect("pause");
    recording.cancel().expect("cancel");
    assert!(recording.status().is_none());
    assert_eq!(session.current_state(), SessionState::Idle);
    select_region(&session);
    recording
        .start(PhysicalBounds::from_xywh(0, 0, 320, 180), "monitor-0")
        .expect("next recording can start");
    recording.cancel().expect("cancel second");
    assert_eq!(session.current_state(), SessionState::Idle);
    fs::remove_dir_all(&root).ok();
}

#[test]
fn start_requires_an_active_selection_and_leaves_platform_untouched() {
    let root = root("no-selection");
    fs::create_dir_all(&root).expect("mkdir");
    let platform = Arc::new(BlockingRecordingPlatform::new());
    platform.release();
    let Fixture {
        recording, session, ..
    } = fixture_with(&root, platform.clone());
    let err = recording
        .start(PhysicalBounds::from_xywh(0, 0, 320, 180), "monitor-0")
        .expect_err("a recording cannot start without a selection");
    assert_eq!(err.kind, PlatformErrorKind::InvalidSessionState);
    assert_eq!(platform.entered_count(), 0);
    assert_eq!(session.current_state(), SessionState::Idle);
    assert!(recording.status().is_none());
    fs::remove_dir_all(&root).ok();
}

#[test]
fn start_failure_after_claiming_the_session_returns_it_to_idle() {
    let root = root("start-failure");
    fs::create_dir_all(&root).expect("mkdir");
    let Fixture {
        recording, session, ..
    } = fixture(&root);
    select_region(&session);
    // The region touches no monitor and the id is unknown, so monitor
    // resolution fails after the session has been claimed.
    assert!(recording
        .start(PhysicalBounds::from_xywh(90_000, 90_000, 320, 180), "gone")
        .is_err());
    assert_eq!(session.current_state(), SessionState::Idle);
    assert!(recording.status().is_none());
    select_region(&session);
    recording
        .start(PhysicalBounds::from_xywh(0, 0, 320, 180), "monitor-0")
        .expect("a later recording starts");
    recording.cancel().expect("cancel");
    fs::remove_dir_all(&root).ok();
}

#[test]
fn stop_failure_after_resources_start_releases_active_session() {
    let root = root("failure");
    fs::create_dir_all(&root).expect("mkdir");
    // Start with a valid root, then remove it before stop: resources were
    // acquired, but the cache commit cannot run. The orchestrator must still
    // become reusable.
    let Fixture {
        recording,
        session,
        cache,
    } = fixture(&root);
    select_region(&session);
    recording
        .start(PhysicalBounds::from_xywh(0, 0, 320, 180), "monitor-0")
        .expect("start");
    cache.set_cache_root(None).expect("clear root");
    assert!(recording.stop().is_err());
    assert!(recording.status().is_none());
    assert_eq!(session.current_state(), SessionState::Idle);
    fs::remove_dir_all(&root).ok();
}

#[test]
fn stop_failure_removes_recording_staging_directory() {
    let root = root("stop-cleanup");
    fs::create_dir_all(&root).expect("mkdir");
    let Fixture {
        recording, session, ..
    } = fixture(&root);
    select_region(&session);
    let status = recording
        .start(PhysicalBounds::from_xywh(0, 0, 320, 180), "monitor-0")
        .expect("start");
    let staging = root.join("recordings").join(&status.recording_id);
    fs::create_dir(staging.join("thumb.png")).expect("make thumbnail path unusable");

    assert!(recording.stop().is_err());
    assert!(
        !staging.exists(),
        "stop failure after finalization starts must remove the session staging directory"
    );
    assert!(recording.status().is_none());
    assert_eq!(session.current_state(), SessionState::Idle);
    fs::remove_dir_all(&root).ok();
}

#[test]
fn session_is_finalizing_while_the_recording_is_being_committed() {
    let root = root("finalizing");
    fs::create_dir_all(&root).expect("mkdir");
    let platform = Arc::new(BlockingRecordingPlatform::new());
    platform.release();
    let Fixture {
        recording, session, ..
    } = fixture_with(&root, platform.clone());
    select_region(&session);
    recording
        .start(PhysicalBounds::from_xywh(0, 0, 320, 180), "monitor-0")
        .expect("start");
    platform.block_next_stop();
    let stopping = recording.clone();
    let stop = std::thread::spawn(move || stopping.stop());
    platform.wait_until_stopping();
    assert_eq!(session.current_state(), SessionState::Finalizing);
    assert!(session.is_busy());
    platform.release_stop();
    stop.join().expect("stop thread").expect("stop");
    assert_eq!(session.current_state(), SessionState::Idle);
    fs::remove_dir_all(&root).ok();
}

#[test]
fn concurrent_starts_cannot_both_acquire_platform_sessions() {
    let root = root("start-race");
    fs::create_dir_all(&root).expect("mkdir");
    let platform = Arc::new(BlockingRecordingPlatform::new());
    let Fixture {
        recording, session, ..
    } = fixture_with(&root, platform.clone());
    select_region(&session);
    let recording = Arc::new(recording);

    let first_recording = recording.clone();
    let first = std::thread::spawn(move || {
        first_recording.start(PhysicalBounds::from_xywh(0, 0, 320, 180), "monitor-0")
    });
    platform.wait_until_entered();
    let second_recording = recording.clone();
    let second = std::thread::spawn(move || {
        second_recording.start(PhysicalBounds::from_xywh(0, 0, 320, 180), "monitor-0")
    });
    // Give the second caller enough time to enter the platform seam when the
    // orchestrator mistakenly releases its active-session guard during start.
    std::thread::sleep(std::time::Duration::from_millis(100));
    platform.release();

    let first = first.join().expect("first thread");
    let second = second.join().expect("second thread");
    let successes = usize::from(first.is_ok()) + usize::from(second.is_ok());
    assert_eq!(successes, 1, "exactly one concurrent start may succeed");
    assert_eq!(
        platform.entered_count(),
        1,
        "the losing caller must be rejected before acquiring platform resources"
    );
    assert_eq!(session.current_state(), SessionState::Recording);
    recording.cancel().expect("cancel winner");
    assert_eq!(session.current_state(), SessionState::Idle);
    fs::remove_dir_all(&root).ok();
}
