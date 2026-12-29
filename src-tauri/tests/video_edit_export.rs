use std::path::{Path, PathBuf};
use std::sync::Arc;

use pixelgrab_contracts::{
    coordinate::{PhysicalBounds, PhysicalPoint},
    Annotation, AnnotationColor, AnnotationId, AnnotationStroke, CacheEntry, CacheEntryMetadata,
    CommitRevisionIntent, ExportVideoIntent, ExportVideoResult, OpenRevisionIntent, PlatformError,
    PlatformErrorKind, RevisionContext, RevisionLoaderStatus, SessionState, TimeSpan, VideoClip,
    VideoEdit, VideoExportDestination, VideoMatrix,
};
use pixelgrab_lib::ipc::commands::{
    cancel_revision_native, commit_revision_native, now_ms, open_revision_context,
    publish_video_export,
};
use pixelgrab_lib::platform::synthetic::SyntheticPlatform;
use pixelgrab_lib::video_export::VideoExport;
use pixelgrab_lib::PixelGrabApp;

struct Fixture {
    app: PixelGrabApp,
    platform: Arc<SyntheticPlatform>,
    root: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let platform = Arc::new(SyntheticPlatform::new());
        let app = PixelGrabApp::new(
            platform.clone(),
            pixelgrab_lib::hotkey::InMemoryBackend::new(),
        );
        let root = tempfile::tempdir().unwrap();
        app.cache()
            .set_cache_root(Some(root.path().to_path_buf()))
            .unwrap();
        Self {
            app,
            platform,
            root,
        }
    }

    fn recording(&self, duration_ms: u64) -> CacheEntry {
        let staged = tempfile::tempdir().unwrap();
        let mp4_path = staged.path().join("capture.mp4");
        let thumbnail_path = staged.path().join("thumb.png");
        std::fs::write(&mp4_path, b"original footage").unwrap();
        std::fs::write(&thumbnail_path, b"thumb").unwrap();
        self.app
            .cache()
            .commit_video(pixelgrab_lib::cache::CacheVideoCommitRequest {
                bounds: PhysicalBounds::from_xywh(-100, 40, 64, 48),
                size: pixelgrab_contracts::PhysicalSize::new(64, 48),
                mp4_path,
                thumbnail_path,
                duration_ms,
                metadata: Default::default(),
                monitor_id: "monitor-0".into(),
            })
            .unwrap()
            .entry
    }

    fn open(&self, shelf_id: &str) -> RevisionContext {
        open_revision_context(
            &self.app,
            OpenRevisionIntent {
                shelf_id: shelf_id.to_string(),
            },
        )
        .expect("video opens in the editor")
    }

    fn export(
        &self,
        intent: &ExportVideoIntent,
        target: Option<&Path>,
    ) -> Result<VideoExport, PlatformError> {
        let exporter = self.app.video_export();
        exporter.run(exporter.accept(intent.clone())?, target, &mut |_| {})
    }

    fn assert_editor_can_retry(&self, shelf_id: &str) {
        assert_eq!(self.app.session().current_state(), SessionState::Reopening);
        assert!(self.app.cache().has_editor_lock(shelf_id));
        let staged = std::fs::read_dir(self.root.path().join("recordings"))
            .map(|dir| dir.count())
            .unwrap_or(0);
        assert_eq!(staged, 0, "no partial render is left behind");
    }
}

fn arrow_between(start_ms: u64, end_ms: u64) -> Annotation {
    let mut arrow = Annotation::arrow(
        AnnotationId(1),
        PhysicalPoint::new(4, 4),
        PhysicalPoint::new(30, 30),
        AnnotationColor::Red,
        AnnotationStroke::Medium,
        0,
    );
    arrow.span = Some(TimeSpan::new(start_ms, end_ms));
    arrow
}

fn middle_cut_intent(
    context: &RevisionContext,
    destination: VideoExportDestination,
) -> ExportVideoIntent {
    let clip = |start_ms, end_ms, removed| VideoClip {
        start_ms,
        end_ms,
        removed,
    };
    let mut revision = context.revision.clone();
    revision.video = Some(VideoEdit {
        duration_ms: 25_000,
        clips: vec![
            clip(0, 10_000, false),
            clip(10_000, 15_000, true),
            clip(15_000, 25_000, false),
        ],
    });
    revision.annotations = vec![arrow_between(5_000, 8_000)];
    ExportVideoIntent {
        shelf_id: context.shelf_id.clone(),
        revision,
        destination,
    }
}

fn committed(export: VideoExport) -> CacheEntry {
    match export {
        VideoExport::Committed(entry) => *entry,
        other => panic!("expected a new card, got {other:?}"),
    }
}

#[test]
fn a_cut_recording_becomes_a_new_card_that_can_be_re_edited() {
    let fixture = Fixture::new();
    let original = fixture.recording(25_000);
    let context = fixture.open(&original.shelf_id);
    assert_eq!(context.loader_status, RevisionLoaderStatus::Full);
    assert_eq!(context.revision.video, Some(VideoEdit::whole(25_000)));
    assert_eq!(
        context.video.as_ref().unwrap().media_path,
        original.media_path.clone().unwrap()
    );

    let intent = middle_cut_intent(&context, VideoExportDestination::Shelf);
    let card = committed(fixture.export(&intent, None).expect("export"));
    assert_eq!(card.duration_ms, Some(20_000));
    assert_ne!(card.shelf_id, original.shelf_id);
    assert_eq!(fixture.app.session().current_state(), SessionState::Idle);
    assert!(!fixture.app.cache().has_editor_lock(&original.shelf_id));
    assert_eq!(
        std::fs::read(original.media_path.unwrap()).unwrap(),
        b"original footage"
    );

    fixture.app.cache().dismiss(&original.shelf_id).unwrap();
    let again = fixture.open(&card.shelf_id);
    assert_eq!(again.loader_status, RevisionLoaderStatus::Full);
    assert_eq!(again.revision.video, intent.revision.video);
    assert_eq!(again.revision.annotations, intent.revision.annotations);
    let source = again.video.unwrap();
    assert_eq!(source.duration_ms, 25_000);
    assert_eq!(
        std::fs::read(source.media_path).unwrap(),
        b"original footage"
    );
}

#[test]
fn an_edited_card_keeps_its_source_and_size_after_a_restart() {
    let fixture = Fixture::new();
    let original = fixture.recording(25_000);
    let context = fixture.open(&original.shelf_id);
    let intent = middle_cut_intent(&context, VideoExportDestination::Shelf);
    let card = committed(fixture.export(&intent, None).unwrap());

    let restarted = pixelgrab_lib::cache::Cache::new();
    restarted
        .set_cache_root(Some(fixture.root.path().to_path_buf()))
        .unwrap();
    restarted.load_or_recover().unwrap();
    assert_eq!(
        restarted.entry(&card.shelf_id).unwrap().size_bytes,
        card.size_bytes
    );
    assert_eq!(
        restarted
            .video_revision_source(&card.shelf_id)
            .unwrap()
            .duration_ms,
        25_000
    );
}

fn make_legacy(entry: &CacheEntry) {
    let path = Path::new(&entry.png_path).with_file_name("manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let removed = manifest.as_object_mut().unwrap().remove("videoMatrices");
    assert!(removed.is_some());
    std::fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
}

fn footage_matrix(fixture: &Fixture, shelf_id: &str) -> VideoMatrix {
    let footage = fixture.app.cache().video_footage(shelf_id);
    footage.unwrap().unwrap().matrix
}

fn titled(title: &str) -> CacheEntryMetadata {
    CacheEntryMetadata {
        title: title.into(),
        ..Default::default()
    }
}

#[test]
fn a_metadata_edit_keeps_the_matrices_of_a_card_made_from_legacy_footage() {
    let fixture = Fixture::new();
    let original = fixture.recording(25_000);
    make_legacy(&original);
    let context = fixture.open(&original.shelf_id);
    let intent = middle_cut_intent(&context, VideoExportDestination::Shelf);
    let card = committed(fixture.export(&intent, None).unwrap());

    for (shelf_id, title) in [
        (&original.shelf_id, "legacy"),
        (&card.shelf_id, "first"),
        (&card.shelf_id, "second"),
    ] {
        fixture
            .app
            .cache()
            .update_metadata(shelf_id, titled(title))
            .expect("metadata is replaced");
    }

    assert_eq!(
        footage_matrix(&fixture, &original.shelf_id),
        VideoMatrix::Bt601
    );
    let context = fixture.open(&card.shelf_id);
    let intent = middle_cut_intent(&context, VideoExportDestination::Shelf);
    committed(fixture.export(&intent, None).unwrap());
    assert_eq!(
        fixture.platform.video_renders()[1].source_matrix,
        VideoMatrix::Bt601
    );

    std::fs::write(
        Path::new(&card.png_path).with_file_name("revision.json"),
        b"broken",
    )
    .unwrap();
    assert_eq!(footage_matrix(&fixture, &card.shelf_id), VideoMatrix::Bt709);
}

#[test]
fn an_unreadable_manifest_is_reported_as_an_io_failure() {
    let fixture = Fixture::new();
    let original = fixture.recording(25_000);
    let context = fixture.open(&original.shelf_id);
    let intent = middle_cut_intent(&context, VideoExportDestination::Shelf);
    let manifest = Path::new(&original.png_path).with_file_name("manifest.json");
    let intact = std::fs::read(&manifest).unwrap();

    std::fs::write(&manifest, b"broken").unwrap();
    let err = fixture.export(&intent, None).unwrap_err();
    assert_eq!(err.kind, PlatformErrorKind::Io);
    assert!(fixture.platform.video_renders().is_empty());
    fixture.assert_editor_can_retry(&original.shelf_id);

    std::fs::write(&manifest, intact).unwrap();
    committed(fixture.export(&intent, None).expect("retry succeeds"));
}

#[test]
fn a_new_recording_is_rendered_as_bt709() {
    let fixture = Fixture::new();
    let original = fixture.recording(25_000);
    let context = fixture.open(&original.shelf_id);
    let intent = middle_cut_intent(&context, VideoExportDestination::Shelf);
    committed(fixture.export(&intent, None).unwrap());
    assert_eq!(
        fixture.platform.video_renders()[0].source_matrix,
        VideoMatrix::Bt709
    );
}

#[test]
fn a_recording_from_before_the_matrix_was_stored_is_always_decoded_as_bt601() {
    let fixture = Fixture::new();
    let original = fixture.recording(25_000);
    make_legacy(&original);

    let context = fixture.open(&original.shelf_id);
    let intent = middle_cut_intent(&context, VideoExportDestination::Shelf);
    let card = committed(fixture.export(&intent, None).unwrap());
    let context = fixture.open(&card.shelf_id);
    let intent = middle_cut_intent(&context, VideoExportDestination::Shelf);
    committed(fixture.export(&intent, None).unwrap());

    let matrices: Vec<_> = fixture
        .platform
        .video_renders()
        .iter()
        .map(|render| render.source_matrix)
        .collect();
    assert_eq!(matrices, [VideoMatrix::Bt601, VideoMatrix::Bt601]);
}

#[test]
fn a_flat_fallback_uses_the_matrix_of_the_rendered_video() {
    let fixture = Fixture::new();
    let original = fixture.recording(25_000);
    make_legacy(&original);
    let context = fixture.open(&original.shelf_id);
    let intent = middle_cut_intent(&context, VideoExportDestination::Shelf);
    let card = committed(fixture.export(&intent, None).unwrap());
    assert_eq!(footage_matrix(&fixture, &card.shelf_id), VideoMatrix::Bt601);

    std::fs::write(
        Path::new(&card.png_path).with_file_name("revision.json"),
        b"broken",
    )
    .unwrap();
    assert_eq!(footage_matrix(&fixture, &card.shelf_id), VideoMatrix::Bt709);
}

#[test]
fn an_unreadable_scene_falls_back_to_the_rendered_video() {
    let fixture = Fixture::new();
    let original = fixture.recording(25_000);
    let context = fixture.open(&original.shelf_id);
    let intent = middle_cut_intent(&context, VideoExportDestination::Shelf);
    let card = committed(fixture.export(&intent, None).unwrap());
    std::fs::write(
        Path::new(&card.png_path).with_file_name("revision.json"),
        b"broken",
    )
    .unwrap();

    let reopened = fixture.open(&card.shelf_id);
    assert_eq!(reopened.loader_status, RevisionLoaderStatus::FlatFallback);
    assert_eq!(reopened.revision.video, Some(VideoEdit::whole(20_000)));
    assert_eq!(reopened.video.unwrap().media_path, card.media_path.unwrap());
}

#[test]
fn copying_an_edit_puts_the_new_video_file_on_the_clipboard() {
    let fixture = Fixture::new();
    let original = fixture.recording(25_000);
    let context = fixture.open(&original.shelf_id);
    let intent = middle_cut_intent(&context, VideoExportDestination::Clipboard);
    let card = committed(fixture.export(&intent, None).unwrap());
    assert_eq!(
        fixture.platform.clipboard_files(),
        vec![PathBuf::from(card.media_path.unwrap())]
    );
}

#[test]
fn a_clipboard_failure_leaves_no_extra_card_and_can_be_retried() {
    let fixture = Fixture::new();
    let original = fixture.recording(25_000);
    let context = fixture.open(&original.shelf_id);
    let intent = middle_cut_intent(&context, VideoExportDestination::Clipboard);
    fixture
        .platform
        .fail_next_file_clipboard(PlatformError::new(PlatformErrorKind::Io, "clipboard_busy"));
    assert!(fixture.export(&intent, None).is_err());
    fixture.assert_editor_can_retry(&original.shelf_id);
    assert_eq!(fixture.app.cache().entries().len(), 1);
    committed(fixture.export(&intent, None).expect("retry succeeds"));
}

#[test]
fn saving_a_file_keeps_the_editor_open() {
    let fixture = Fixture::new();
    let original = fixture.recording(25_000);
    let context = fixture.open(&original.shelf_id);
    let intent = middle_cut_intent(&context, VideoExportDestination::File);
    let folder = tempfile::tempdir().unwrap();
    let target = folder.path().join("demo.mp4");
    assert_eq!(
        fixture.export(&intent, Some(&target)).unwrap(),
        VideoExport::Saved(target.clone())
    );
    assert!(std::fs::metadata(target).unwrap().len() > 0);
    fixture.assert_editor_can_retry(&original.shelf_id);
    assert_eq!(fixture.app.cache().entries().len(), 1);
}

#[test]
fn a_failed_render_keeps_the_scene_open_for_retry() {
    let fixture = Fixture::new();
    let original = fixture.recording(25_000);
    let context = fixture.open(&original.shelf_id);
    let intent = middle_cut_intent(&context, VideoExportDestination::Shelf);
    fixture.platform.fail_next_video_render(PlatformError::new(
        PlatformErrorKind::CaptureUnavailable,
        "video_decode_failed",
    ));
    assert!(fixture.export(&intent, None).is_err());
    fixture.assert_editor_can_retry(&original.shelf_id);
    committed(fixture.export(&intent, None).expect("retry succeeds"));
}

#[test]
fn cancelling_mid_render_returns_to_the_editor() {
    let fixture = Fixture::new();
    let original = fixture.recording(25_000);
    let context = fixture.open(&original.shelf_id);
    let intent = middle_cut_intent(&context, VideoExportDestination::Shelf);
    let exporter = fixture.app.video_export();
    let mut seen = Vec::new();
    let accepted = exporter.accept(intent.clone()).unwrap();
    let export = exporter
        .run(accepted, None, &mut |percent| {
            seen.push(percent);
            assert!(
                cancel_revision_native(&fixture.app, &original.shelf_id).is_err(),
                "the editor cannot be closed underneath a render"
            );
            assert!(exporter.accept(intent.clone()).is_err());
            if percent == 40 {
                exporter.cancel();
            }
        })
        .unwrap();
    assert_eq!(export, VideoExport::Cancelled);
    assert_eq!(seen.last(), Some(&40));
    fixture.assert_editor_can_retry(&original.shelf_id);
    assert_eq!(fixture.app.cache().entries().len(), 1);
}

#[test]
fn cancelling_an_accepted_export_before_it_starts_is_honoured() {
    let fixture = Fixture::new();
    let original = fixture.recording(25_000);
    let context = fixture.open(&original.shelf_id);
    let intent = middle_cut_intent(&context, VideoExportDestination::Shelf);
    let exporter = fixture.app.video_export();
    let accepted = exporter.accept(intent.clone()).unwrap();
    exporter.cancel();
    assert!(exporter.accept(intent.clone()).is_err());
    assert_eq!(
        exporter.run(accepted, None, &mut |_| {}).unwrap(),
        VideoExport::Cancelled
    );
    fixture.assert_editor_can_retry(&original.shelf_id);
    committed(
        fixture
            .export(&intent, None)
            .expect("a retry is not cancelled"),
    );
}

#[test]
fn an_edit_that_does_not_match_the_footage_is_never_rendered() {
    let fixture = Fixture::new();
    let original = fixture.recording(24_000);
    let context = fixture.open(&original.shelf_id);
    let intent = middle_cut_intent(&context, VideoExportDestination::Shelf);
    let err = fixture.export(&intent, None).unwrap_err();
    assert_eq!(err.kind, PlatformErrorKind::InvalidPayload);
    assert!(fixture.platform.video_renders().is_empty());
    fixture.assert_editor_can_retry(&original.shelf_id);
}

#[test]
fn a_committed_export_is_added_to_the_shelf() {
    let fixture = Fixture::new();
    let runtime = tauri::test::mock_builder()
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let original = fixture.recording(25_000);
    let context = fixture.open(&original.shelf_id);
    let intent = middle_cut_intent(&context, VideoExportDestination::Shelf);
    let export = fixture.export(&intent, None).unwrap();
    let result = publish_video_export(&fixture.app, runtime.handle(), export);
    let ExportVideoResult::Committed { outcome } = result else {
        panic!("expected a committed outcome");
    };
    let snapshot = fixture.app.shelf_queue().snapshot(now_ms());
    assert_eq!(Some(snapshot.cards[0].shelf_id.clone()), outcome.shelf_id);
}

#[test]
fn the_image_commit_refuses_to_flatten_a_video_thumbnail() {
    let fixture = Fixture::new();
    let runtime = tauri::test::mock_builder()
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();
    let original = fixture.recording(25_000);
    let context = fixture.open(&original.shelf_id);
    let err = commit_revision_native(
        &fixture.app,
        runtime.handle(),
        &CommitRevisionIntent {
            shelf_id: context.shelf_id.clone(),
            annotations: Vec::new(),
            badge_counter: 0,
            active_tool: context.revision.active_tool,
            active_color: context.revision.active_color,
            active_stroke: context.revision.active_stroke,
            metadata: Default::default(),
            to_clipboard: false,
        },
    )
    .unwrap_err();
    assert_eq!(err.message, "revision_source_is_a_video");
    fixture.assert_editor_can_retry(&original.shelf_id);
}
