//! Video-cache and synthetic recording-session integration tests.
//!
//! These tests define the platform-neutral recording seam before the native
//! Windows implementation lands: synthetic sessions must be deterministic,
//! cancellation must clean staging assets, and a stopped recording must commit
//! as a video cache entry with a durable MP4 plus first-frame thumbnail.

use std::fs;

use pixelgrab_contracts::{
    cache::CacheEntryMetadata,
    coordinate::{PhysicalBounds, PhysicalSize},
    LockOwner, MediaKind, RecordingRequest, RecordingState, ShelfQueueCard, ShelfTimerConfig,
    VIDEO_FRAME_RATE,
};
use pixelgrab_lib::cache::{Cache, CacheVideoCommitRequest};
use pixelgrab_lib::platform::synthetic::SyntheticPlatform;
use pixelgrab_lib::platform::PixelGrabPlatform;
use pixelgrab_lib::shelf::queue::ShelfQueueEngine;

fn temp_root(label: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "pixelgrab-{label}-{}",
        uuid::Uuid::new_v4().simple()
    ))
}

fn recording_request(root: &std::path::Path) -> RecordingRequest {
    RecordingRequest {
        monitor_id: "monitor-0".into(),
        monitor_bounds: PhysicalBounds::from_xywh(0, 0, 1920, 1080),
        region: PhysicalBounds::from_xywh(10, 10, 320, 180),
        frame_rate: VIDEO_FRAME_RATE,
        capture_cursor: true,
        output_path: root
            .join("recordings")
            .join("test-session")
            .join("capture.mp4"),
    }
}

#[test]
fn synthetic_recording_lifecycle_pauses_resumes_and_finalizes() {
    let root = temp_root("recording-lifecycle");
    fs::create_dir_all(&root).expect("mkdir");
    let platform = SyntheticPlatform::new();
    let session = platform
        .start_recording(&recording_request(&root))
        .expect("start recording");
    assert_eq!(session.state(), RecordingState::Recording);

    session.pause().expect("pause");
    assert_eq!(session.state(), RecordingState::Paused);
    session.pause().expect("pause is idempotent");
    session.resume().expect("resume");
    assert_eq!(session.state(), RecordingState::Recording);

    let result = session.stop().expect("stop");
    assert!(result.output_path.exists(), "synthetic mp4 must exist");
    let mp4 = fs::read(&result.output_path).expect("read mp4");
    assert!(
        mp4.windows(8).any(|w| w == b"ftypisom"),
        "synthetic container carries an MP4 file-type box"
    );
    let thumb = result.thumbnail_path.expect("thumbnail");
    assert!(thumb.exists());
    assert_eq!(result.size, PhysicalSize::new(320, 180));
    assert!(result.duration_ms > 0);
    assert!(result.frame_count > 0);
    fs::remove_dir_all(&root).ok();
}

#[test]
fn dropped_synthetic_recording_cancels_partial_staging_files() {
    let root = temp_root("recording-cancel");
    fs::create_dir_all(&root).expect("mkdir");
    let platform = SyntheticPlatform::new();
    let request = recording_request(&root);
    let output = request.output_path.clone();
    let session = platform.start_recording(&request).expect("start");
    drop(session);
    assert!(
        !output.exists(),
        "drop-before-stop is cancellation and must not publish an MP4"
    );
    assert!(
        !output.parent().expect("parent").exists(),
        "empty staging directory is reaped"
    );
    fs::remove_dir_all(&root).ok();
}

#[test]
fn invalid_recording_geometry_is_rejected_before_resources_start() {
    let root = temp_root("recording-invalid");
    fs::create_dir_all(&root).expect("mkdir");
    let platform = SyntheticPlatform::new();
    let mut request = recording_request(&root);
    request.region = PhysicalBounds::from_xywh(0, 0, 63, 64);
    assert!(platform.start_recording(&request).is_err());
    request.region = PhysicalBounds::from_xywh(0, 0, 64, 65);
    assert!(platform.start_recording(&request).is_err());
    request.region = PhysicalBounds::from_xywh(0, 0, 64, 64);
    request.monitor_id = "missing".into();
    assert!(platform.start_recording(&request).is_err());
    fs::remove_dir_all(&root).ok();
}

#[test]
fn video_shelf_card_carries_media_identity_on_the_wire() {
    let root = temp_root("video-card");
    let staging = root.join("recordings").join("session-card");
    fs::create_dir_all(&staging).expect("mkdir");
    fs::write(staging.join("capture.mp4"), b"\0\0\0\x18ftypisom-video").expect("mp4");
    fs::write(staging.join("thumb.png"), b"png-bytes").expect("thumb");
    let cache = Cache::new();
    cache.set_cache_root(Some(root.clone())).expect("root");
    let committed = cache
        .commit_video(CacheVideoCommitRequest {
            bounds: PhysicalBounds::from_xywh(10, 10, 320, 180),
            size: PhysicalSize::new(320, 180),
            mp4_path: staging.join("capture.mp4"),
            thumbnail_path: staging.join("thumb.png"),
            duration_ms: 2_500,
            metadata: CacheEntryMetadata::default(),
            monitor_id: "monitor-0".into(),
        })
        .expect("commit video");

    let queue = ShelfQueueEngine::new(ShelfTimerConfig::default());
    let snapshot = queue.add(committed.entry.clone(), 0);
    let card = serde_json::to_value(&snapshot.cards[0]).expect("serialize card");

    assert_eq!(card["mediaKind"], "video");
    assert_eq!(card["durationMs"], 2_500);
    assert!(card["mediaPath"]
        .as_str()
        .expect("media path")
        .ends_with("capture.mp4"));
    fs::remove_dir_all(&root).ok();
}

#[test]
fn still_shelf_card_defaults_to_image_without_video_fields() {
    let card: ShelfQueueCard = serde_json::from_value(serde_json::json!({
        "shelfId": "s", "captureId": "c", "pngPath": "p.png", "sizeBytes": 1,
        "createdAtMs": 0,
        "bounds": { "origin": { "x": 0, "y": 0 }, "size": { "width": 1, "height": 1 } },
        "metadata": { "title": "", "note": "", "tags": [] },
        "timer": { "addedAtElapsedMs": 0, "deadlineAtElapsedMs": 1 }
    }))
    .expect("cards from older snapshots still parse");
    assert_eq!(card.media_kind, MediaKind::Image);
    let wire = serde_json::to_value(&card).expect("serialize");
    assert!(wire.get("mediaPath").is_none());
    assert!(wire.get("durationMs").is_none());
}

#[test]
fn commit_video_publishes_mp4_thumbnail_duration_and_recording_safe_media_kind() {
    let root = temp_root("video-cache");
    let staging = root.join("recordings").join("session-a");
    fs::create_dir_all(&staging).expect("mkdir");
    fs::write(staging.join("capture.mp4"), b"\0\0\0\x18ftypisom-video").expect("mp4");
    // 1×1 transparent PNG fixture; the cache copies bytes verbatim and does
    // not need to decode the thumbnail during commit.
    fs::write(staging.join("thumb.png"), b"png-bytes").expect("thumb");

    let cache = Cache::new();
    cache.set_cache_root(Some(root.clone())).expect("root");
    let result = cache
        .commit_video(CacheVideoCommitRequest {
            bounds: PhysicalBounds::from_xywh(10, 10, 320, 180),
            size: PhysicalSize::new(320, 180),
            mp4_path: staging.join("capture.mp4"),
            thumbnail_path: staging.join("thumb.png"),
            duration_ms: 4_250,
            metadata: CacheEntryMetadata::default(),
            monitor_id: "monitor-0".into(),
        })
        .expect("commit video");

    assert_eq!(result.entry.media_kind, MediaKind::Video);
    assert_eq!(result.entry.duration_ms, Some(4_250));
    let media_path = result.entry.media_path.clone().expect("media path");
    assert!(media_path.ends_with("capture.mp4"));
    assert!(std::path::Path::new(&media_path).exists());
    assert!(result.entry.png_path.ends_with("thumb.png"));
    assert!(std::path::Path::new(&result.entry.png_path).exists());
    assert_eq!(
        cache.locks().owners_of(&result.entry.shelf_id),
        vec![LockOwner::Shelf]
    );

    // Restart: video manifests reload with their media identity and assets.
    let reloaded = Cache::new();
    reloaded.set_cache_root(Some(root.clone())).expect("root");
    reloaded.load_or_recover().expect("recover");
    let entry = reloaded.entry(&result.entry.shelf_id).expect("reload");
    assert_eq!(entry.media_kind, MediaKind::Video);
    assert_eq!(entry.duration_ms, Some(4_250));
    assert!(entry.media_path.is_some());
    fs::remove_dir_all(&root).ok();
}

#[test]
fn startup_reaps_orphaned_recording_staging_directories() {
    let root = temp_root("recording-reap");
    let orphan = root.join("recordings").join("orphaned-session");
    fs::create_dir_all(&orphan).expect("mkdir");
    fs::write(orphan.join("capture.mp4"), b"partial").expect("partial");

    let cache = Cache::new();
    cache.set_cache_root(Some(root.clone())).expect("root");
    cache.load_or_recover().expect("recover");
    assert!(!orphan.exists(), "orphaned recording staging is removed");
    fs::remove_dir_all(&root).ok();
}

#[test]
fn debris_sweep_preserves_active_recording_staging() {
    let root = temp_root("recording-debris-preserve");
    let active = root.join("recordings").join("active-session");
    fs::create_dir_all(&active).expect("mkdir");
    fs::write(active.join("capture.mp4"), b"active").expect("active mp4");

    let cache = Cache::new();
    cache.set_cache_root(Some(root.clone())).expect("root");
    let outcome = cache.recover_debris().expect("debris sweep");
    assert!(
        active.join("capture.mp4").exists(),
        "periodic debris recovery must not delete an active recording staging tree"
    );
    assert_eq!(outcome.unindexed_dirs_removed, 0);
    fs::remove_dir_all(&root).ok();
}

#[test]
fn video_entry_on_disk_size_and_clear_reclaimed_bytes_include_mp4() {
    let root = temp_root("video-size-accounting");
    let staging = root.join("recordings").join("session-size");
    fs::create_dir_all(&staging).expect("mkdir");
    let mp4_bytes = b"\x00\x00\x00\x18ftypisom-video-size";
    let thumb_bytes = b"thumb-bytes";
    fs::write(staging.join("capture.mp4"), mp4_bytes).expect("mp4");
    fs::write(staging.join("thumb.png"), thumb_bytes).expect("thumb");

    let cache = Cache::new();
    cache.set_cache_root(Some(root.clone())).expect("root");
    let result = cache
        .commit_video(CacheVideoCommitRequest {
            bounds: PhysicalBounds::from_xywh(0, 0, 320, 180),
            size: PhysicalSize::new(320, 180),
            mp4_path: staging.join("capture.mp4"),
            thumbnail_path: staging.join("thumb.png"),
            duration_ms: 1_000,
            metadata: CacheEntryMetadata::default(),
            monitor_id: "monitor-0".into(),
        })
        .expect("commit video");
    let expected = (mp4_bytes.len() + thumb_bytes.len()) as u64;
    assert_eq!(
        cache.entry_on_disk_size(&result.entry.shelf_id),
        Some(expected),
        "video eviction accounting must include both thumbnail and MP4 bytes"
    );
    let outcome = cache.clear_unlocked_entries();
    assert_eq!(outcome.bytes_reclaimed, expected);
    fs::remove_dir_all(&root).ok();
}

#[test]
fn synthetic_stop_failure_cleans_partial_finalization_files() {
    let root = temp_root("synthetic-stop-failure");
    fs::create_dir_all(&root).expect("mkdir");
    let platform = SyntheticPlatform::new();
    let request = recording_request(&root);
    let staging = request.output_path.parent().expect("parent").to_path_buf();
    let session = platform.start_recording(&request).expect("start");
    fs::create_dir(staging.join("thumb.png")).expect("make thumbnail path unusable");

    assert!(session.stop().is_err());
    assert!(
        !request.output_path.exists(),
        "a failed finalize must not strand the partial MP4"
    );
    assert!(
        !staging.exists(),
        "the empty staging directory is removed after failed finalization"
    );
    fs::remove_dir_all(&root).ok();
}
