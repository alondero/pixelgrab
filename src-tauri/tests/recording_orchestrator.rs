//! Recording orchestrator lifecycle tests. The orchestrator owns staging,
//! single-active-session policy, cancellation cleanup, and handoff of a
//! finalized synthetic recording into the durable media cache.

use std::fs;
use std::sync::Arc;

use pixelgrab_contracts::coordinate::PhysicalBounds;
use pixelgrab_contracts::{MediaKind, RecordingState};
use pixelgrab_lib::cache::Cache;
use pixelgrab_lib::platform::synthetic::SyntheticPlatform;
use pixelgrab_lib::recording::RecordingOrchestrator;

fn root(label: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "pixelgrab-recording-orchestrator-{label}-{}",
        uuid::Uuid::new_v4().simple()
    ))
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
