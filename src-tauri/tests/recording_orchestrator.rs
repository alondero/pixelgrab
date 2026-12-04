//! Recording orchestrator lifecycle tests. The orchestrator owns staging,
//! single-active-session policy, cancellation cleanup, and handoff of a
//! finalized synthetic recording into the durable media cache.

use std::fs;
use std::sync::{Arc, Condvar, Mutex};

use pixelgrab_contracts::capture::{CaptureRequest, CaptureResolution};
use pixelgrab_contracts::coordinate::PhysicalBounds;
use pixelgrab_contracts::{MediaKind, PlatformResult, RecordingRequest, RecordingState};
use pixelgrab_lib::cache::Cache;
use pixelgrab_lib::platform::synthetic::SyntheticPlatform;
use pixelgrab_lib::platform::{PixelGrabPlatform, RecordingSession};
use pixelgrab_lib::recording::RecordingOrchestrator;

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
}

#[derive(Debug)]
struct BlockingState {
    entered: usize,
    release: bool,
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
        }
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
        PixelGrabPlatform::start_recording(&self.synthetic, request)
    }
}

fn orchestrator(root: &std::path::Path) -> (RecordingOrchestrator, Arc<Cache>) {
    let cache = Arc::new(Cache::new());
    cache
        .set_cache_root(Some(root.to_path_buf()))
        .expect("root");
    let platform = Arc::new(SyntheticPlatform::new());
    (RecordingOrchestrator::new(platform, cache.clone()), cache)
}

#[test]
fn stop_commits_video_cache_entry_and_cleans_recording_staging() {
    let root = root("stop");
    fs::create_dir_all(&root).expect("mkdir");
    let (recording, cache) = orchestrator(&root);
    let status = recording
        .start(PhysicalBounds::from_xywh(7, 9, 319, 181), "monitor-0")
        .expect("start");
    assert_eq!(status.state, RecordingState::Recording);
    assert_eq!(status.region.size.width % 2, 0);
    assert_eq!(status.region.size.height % 2, 0);
    assert!(status.region.size.width >= 64);
    assert!(status.region.size.height >= 64);

    recording.pause().expect("pause");
    assert_eq!(
        recording.status().expect("status").state,
        RecordingState::Paused
    );
    recording.resume().expect("resume");
    let entry = recording.stop().expect("stop");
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
    fs::remove_dir_all(&root).ok();
}

#[test]
fn single_active_recording_is_enforced_and_cancel_recovers() {
    let root = root("cancel");
    fs::create_dir_all(&root).expect("mkdir");
    let (recording, _) = orchestrator(&root);
    recording
        .start(PhysicalBounds::from_xywh(0, 0, 320, 180), "monitor-0")
        .expect("start");
    assert!(
        recording
            .start(PhysicalBounds::from_xywh(0, 0, 320, 180), "monitor-0")
            .is_err(),
        "a second concurrent recording is rejected"
    );
    recording.cancel().expect("cancel");
    assert!(recording.status().is_none());
    recording
        .start(PhysicalBounds::from_xywh(0, 0, 320, 180), "monitor-0")
        .expect("next recording can start");
    recording.cancel().expect("cancel second");
    fs::remove_dir_all(&root).ok();
}

#[test]
fn stop_failure_after_resources_start_releases_active_session() {
    let root = root("failure");
    fs::create_dir_all(&root).expect("mkdir");
    let cache = Arc::new(Cache::new());
    // Start with a valid root, then remove it before stop: resources were
    // acquired, but the cache commit cannot run. The orchestrator must still
    // become reusable.
    cache.set_cache_root(Some(root.clone())).expect("root");
    let platform = Arc::new(SyntheticPlatform::new());
    let recording = RecordingOrchestrator::new(platform, cache.clone());
    recording
        .start(PhysicalBounds::from_xywh(0, 0, 320, 180), "monitor-0")
        .expect("start");
    cache.set_cache_root(None).expect("clear root");
    assert!(recording.stop().is_err());
    assert!(recording.status().is_none());
    fs::remove_dir_all(&root).ok();
}

#[test]
fn stop_failure_removes_recording_staging_directory() {
    let root = root("stop-cleanup");
    fs::create_dir_all(&root).expect("mkdir");
    let (recording, _) = orchestrator(&root);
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
    fs::remove_dir_all(&root).ok();
}

#[test]
fn concurrent_starts_cannot_both_acquire_platform_sessions() {
    let root = root("start-race");
    fs::create_dir_all(&root).expect("mkdir");
    let cache = Arc::new(Cache::new());
    cache.set_cache_root(Some(root.clone())).expect("root");
    let platform = Arc::new(BlockingRecordingPlatform::new());
    let recording = Arc::new(RecordingOrchestrator::new(
        platform.clone() as Arc<dyn PixelGrabPlatform>,
        cache,
    ));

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
    recording.cancel().expect("cancel winner");
    fs::remove_dir_all(&root).ok();
}
