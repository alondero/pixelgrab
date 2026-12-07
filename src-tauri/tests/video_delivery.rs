//! Video shelf cards deliver their MP4, never their first-frame thumbnail.
//!
//! Each test records a synthetic video through the production orchestrator,
//! publishes its shelf card, and drives a delivery entrypoint: Copy, drag,
//! Open and Save As. Still captures keep their PNG behaviour.

use std::sync::Arc;

use pixelgrab_contracts::{
    coordinate::PhysicalBounds, drag::DragFormat, ipc::CaptureMode, CacheEntry, CaptureIntent,
    CopyShelfCardRequest, MediaKind, OpenShelfMediaRequest, RequestCaptureIntent,
    StartShelfDragIntent,
};
use pixelgrab_lib::ipc::commands::{
    capture_native, copy_shelf_card_native, now_ms, open_shelf_media_native,
    start_shelf_drag_native,
};
use pixelgrab_lib::platform::synthetic::SyntheticPlatform;
use pixelgrab_lib::shelf::delivery::save_delivery_file;
use pixelgrab_lib::PixelGrabApp;

struct Fixture {
    app: PixelGrabApp,
    platform: Arc<SyntheticPlatform>,
    _root: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let platform = Arc::new(SyntheticPlatform::new());
    let app = PixelGrabApp::new(
        platform.clone(),
        pixelgrab_lib::hotkey::InMemoryBackend::new(),
    );
    let root = tempfile::tempdir().unwrap();
    app.cache()
        .set_cache_root(Some(root.path().to_path_buf()))
        .unwrap();
    Fixture {
        app,
        platform,
        _root: root,
    }
}

/// Record and stop a synthetic video, then publish its card as the stop IPC does.
fn record_video(fixture: &Fixture) -> CacheEntry {
    // A recording starts from the overlay's selection.
    let session = fixture.app.session();
    session
        .request_capture(&pixelgrab_contracts::capture::CaptureRequest {
            format: pixelgrab_contracts::capture::CaptureFormat::VirtualDesktop,
            monitor_id: None,
            region: None,
        })
        .expect("capture");
    session.overlay_mounted().expect("overlay mounted");
    let recording = fixture.app.recording();
    recording
        .start(PhysicalBounds::from_xywh(100, 100, 320, 180), "monitor-0")
        .expect("start recording");
    let entry = recording.stop().expect("stop recording");
    fixture.app.shelf_queue().add(entry.clone(), now_ms());
    entry
}

fn mp4_path(entry: &CacheEntry) -> std::path::PathBuf {
    std::path::PathBuf::from(entry.media_path.clone().expect("video media path"))
}

#[test]
fn copying_a_video_publishes_the_mp4_file_not_the_thumbnail() {
    let fixture = fixture();
    let entry = record_video(&fixture);
    let response = copy_shelf_card_native(
        &fixture.app,
        &CopyShelfCardRequest {
            shelf_id: entry.shelf_id.clone(),
        },
    )
    .expect("copy video");
    assert_eq!(fixture.platform.clipboard_files(), vec![mp4_path(&entry)]);
    assert_eq!(
        response.png_bytes,
        std::fs::metadata(mp4_path(&entry)).unwrap().len()
    );
}

#[test]
fn dragging_a_video_offers_the_mp4_as_a_file_only() {
    let fixture = fixture();
    let entry = record_video(&fixture);
    start_shelf_drag_native(
        &fixture.app,
        &StartShelfDragIntent {
            shelf_id: entry.shelf_id.clone(),
            dismiss_on_accepted: false,
        },
    )
    .expect("drag video");
    let request = fixture
        .platform
        .drag_source()
        .last_request()
        .expect("drag request");
    assert_eq!(request.media_kind, MediaKind::Video);
    assert_eq!(
        std::path::PathBuf::from(&request.png_path),
        mp4_path(&entry)
    );
    assert!(
        request.bgra_pixels.is_empty(),
        "no bitmap is decoded for a video"
    );
    assert!(!request.offered_formats().contains(&DragFormat::DibV5));
    assert!(!request
        .offered_formats()
        .contains(&DragFormat::RegisteredPng));
}

#[test]
fn dragging_a_still_capture_still_offers_its_png_bitmap() {
    let fixture = fixture();
    let runtime = tauri::test::mock_builder()
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    capture_native(
        &fixture.app,
        RequestCaptureIntent {
            intent: CaptureIntent::FullScreen,
            mode: CaptureMode::Image,
        },
        runtime.handle(),
    )
    .expect("capture");
    let card = fixture.app.shelf_queue().snapshot(0).cards[0].clone();
    start_shelf_drag_native(
        &fixture.app,
        &StartShelfDragIntent {
            shelf_id: card.shelf_id,
            dismiss_on_accepted: false,
        },
    )
    .expect("drag still");
    let request = fixture.platform.drag_source().last_request().unwrap();
    assert_eq!(request.media_kind, MediaKind::Image);
    assert_eq!(request.png_path, card.png_path);
    assert!(!request.bgra_pixels.is_empty());
}

#[test]
fn opening_a_video_hands_the_mp4_to_the_default_player() {
    let fixture = fixture();
    let entry = record_video(&fixture);
    open_shelf_media_native(
        &fixture.app,
        &OpenShelfMediaRequest {
            shelf_id: entry.shelf_id.clone(),
        },
    )
    .expect("open video");
    assert_eq!(fixture.platform.opened_files(), vec![mp4_path(&entry)]);
}

#[test]
fn opening_an_unknown_card_fails_without_touching_the_platform() {
    let fixture = fixture();
    let err = open_shelf_media_native(
        &fixture.app,
        &OpenShelfMediaRequest {
            shelf_id: "missing".into(),
        },
    )
    .unwrap_err();
    assert_eq!(
        err.kind,
        pixelgrab_contracts::PlatformErrorKind::InvalidPayload
    );
    assert!(fixture.platform.opened_files().is_empty());
}

#[test]
fn saving_a_video_copies_the_mp4_and_leaves_no_partial_file() {
    let fixture = fixture();
    let entry = record_video(&fixture);
    let out = tempfile::tempdir().unwrap();
    let target = out.path().join("clip.mp4");
    let written = save_delivery_file(&mp4_path(&entry), &target).expect("save");
    assert_eq!(
        std::fs::read(&target).unwrap(),
        std::fs::read(mp4_path(&entry)).unwrap()
    );
    assert_eq!(written, std::fs::metadata(&target).unwrap().len());
    let names: Vec<_> = std::fs::read_dir(out.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, vec![std::ffi::OsString::from("clip.mp4")]);
}

#[test]
fn saving_over_an_existing_file_replaces_it() {
    let fixture = fixture();
    let entry = record_video(&fixture);
    let out = tempfile::tempdir().unwrap();
    let target = out.path().join("clip.mp4");
    std::fs::write(&target, b"old").unwrap();
    save_delivery_file(&mp4_path(&entry), &target).expect("save");
    assert_eq!(
        std::fs::read(&target).unwrap(),
        std::fs::read(mp4_path(&entry)).unwrap()
    );
}

#[test]
fn saving_a_missing_source_fails_without_a_path_or_partial_file() {
    let out = tempfile::tempdir().unwrap();
    let target = out.path().join("clip.mp4");
    let err = save_delivery_file(&out.path().join("gone.mp4"), &target).unwrap_err();
    assert!(!err
        .message
        .contains(&out.path().to_string_lossy().to_string()));
    assert_eq!(std::fs::read_dir(out.path()).unwrap().count(), 0);
}
