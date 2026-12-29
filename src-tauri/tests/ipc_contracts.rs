//! Cross-check the IPC payload shapes serialize to the expected JSON.
//! This is the Rust-side companion to `src/lib/ipc/types.test.ts`.

use pixelgrab_contracts::capture::{CaptureFormat, CaptureResolution};
use pixelgrab_contracts::coordinate::{PhysicalBounds, PhysicalSize};
use pixelgrab_contracts::drag::{
    DragDiagnostics, DragFormat, DragOutcome, DragRequest, DragTargetEffect, DragTargetKind,
};
use pixelgrab_contracts::ipc::{
    CaptureResolutionDto, CommitRequest, CommitResponse, IpcResponse, RequestCaptureIntent,
    RequestCommitIntent, SessionSnapshot, StartShelfDragIntent, StartShelfDragResult,
};
use pixelgrab_contracts::pin::{OpenPinRequest, PinCommand, PinSource, PinTransform, PinViewModel};
use pixelgrab_contracts::session::SessionState;
use pixelgrab_contracts::LockOwner;

#[test]
fn capture_resolution_dto_round_trips() {
    let dto = CaptureResolutionDto {
        format: "virtual_desktop".to_string(),
        bounds: PhysicalBounds::from_xywh(0, 0, 1920, 1080),
        asset_url: "data:image/png;base64,AAA".to_string(),
        capture_id: "id-1".to_string(),
        captured_at_ms: 1_700_000_000_000,
        mode: pixelgrab_contracts::ipc::CaptureMode::Image,
    };
    let json = serde_json::to_string(&dto).expect("serialize");
    assert!(json.contains("\"assetUrl\""));
    assert!(json.contains("\"captureId\""));
    let parsed: CaptureResolutionDto = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(parsed.capture_id, "id-1");
}

#[test]
fn ipc_response_ok_serializes() {
    let env: IpcResponse<u32> = IpcResponse::Ok { data: 42 };
    let json = serde_json::to_string(&env).expect("serialize");
    assert!(json.contains("\"status\":\"ok\""));
    assert!(json.contains("\"data\":42"));
}

#[test]
fn ipc_response_err_serializes() {
    let env: IpcResponse<u32> = IpcResponse::Err {
        error: pixelgrab_contracts::PlatformError::new(
            pixelgrab_contracts::PlatformErrorKind::InvalidPayload,
            "bad",
        ),
    };
    let json = serde_json::to_string(&env).expect("serialize");
    assert!(json.contains("\"status\":\"err\""));
    assert!(json.contains("\"kind\":\"invalid_payload\""));
}

#[test]
fn commit_request_carries_commit_flags() {
    let req = CommitRequest {
        crop: PhysicalBounds::from_xywh(10, 20, 300, 400),
        annotations: vec![],
        to_shelf: true,
        to_clipboard: true,
        save_as: false,
    };
    let json = serde_json::to_string(&req).expect("serialize");
    assert!(json.contains("\"toShelf\":true"));
    assert!(json.contains("\"toClipboard\":true"));
    assert!(json.contains("\"saveAs\":false"));
}

#[test]
fn request_intent_serialises_camel_case() {
    let intent = RequestCaptureIntent {
        intent: pixelgrab_contracts::ipc::CaptureIntent::Region,
        mode: pixelgrab_contracts::ipc::CaptureMode::Image,
    };
    let json = serde_json::to_string(&intent).expect("serialize");
    assert!(json.contains("\"intent\":\"region\""));
}

/// Mirrors `SESSION_STATES` in `src/lib/ipc/types.ts`.
#[test]
fn session_state_wire_ids_match_the_typescript_mirror() {
    let states = [
        SessionState::Idle,
        SessionState::Capturing,
        SessionState::Ready,
        SessionState::Selecting,
        SessionState::Committing,
        SessionState::Cleanup,
        SessionState::Reopening,
        SessionState::RevisionCommitting,
        SessionState::Recording,
        SessionState::Paused,
        SessionState::Finalizing,
    ];
    let wire: Vec<String> = states
        .iter()
        .map(|state| serde_json::to_value(state).expect("serialize"))
        .map(|value| value.as_str().expect("string").to_string())
        .collect();
    assert_eq!(
        wire,
        [
            "idle",
            "capturing",
            "ready",
            "selecting",
            "committing",
            "cleanup",
            "reopening",
            "revision_committing",
            "recording",
            "paused",
            "finalizing",
        ]
    );
}

#[test]
fn session_snapshot_serialises_state() {
    let snapshot = SessionSnapshot {
        state: SessionState::Selecting,
        last_capture: None,
        selection: Some(PhysicalBounds::from_xywh(1, 2, 30, 40)),
    };
    let json = serde_json::to_string(&snapshot).expect("serialize");
    assert!(json.contains("\"state\":\"selecting\""));
    assert!(json.contains("\"width\":30"));
}

#[test]
fn commit_intent_serialises_with_crop() {
    let intent = RequestCommitIntent {
        crop: PhysicalBounds::from_xywh(0, 0, 800, 600),
        annotations: vec![],
        to_shelf: false,
        to_clipboard: true,
        save_as: false,
    };
    let json = serde_json::to_string(&intent).expect("serialize");
    assert!(json.contains("\"crop\""));
    assert!(json.contains("\"toClipboard\":true"));
}

#[test]
fn commit_intent_carries_annotation_list() {
    use pixelgrab_contracts::annotation::{
        Annotation, AnnotationColor, AnnotationGeometry, AnnotationId, AnnotationStroke,
    };
    let intent = RequestCommitIntent {
        crop: PhysicalBounds::from_xywh(0, 0, 100, 100),
        annotations: vec![
            Annotation::arrow(
                AnnotationId(1),
                pixelgrab_contracts::PhysicalPoint::new(0, 0),
                pixelgrab_contracts::PhysicalPoint::new(50, 50),
                AnnotationColor::Red,
                AnnotationStroke::Medium,
                0,
            ),
            Annotation::rectangle(
                AnnotationId(2),
                pixelgrab_contracts::PhysicalPoint::new(10, 10),
                pixelgrab_contracts::PhysicalSize::new(20, 20),
                AnnotationColor::Blue,
                AnnotationStroke::Thin,
                1,
            ),
            Annotation::numbered_badge(
                AnnotationId(3),
                pixelgrab_contracts::PhysicalPoint::new(80, 80),
                pixelgrab_contracts::BADGE_RADIUS_PX,
                1,
                AnnotationColor::Yellow,
                AnnotationStroke::Thin,
                2,
            ),
        ],
        to_shelf: false,
        to_clipboard: true,
        save_as: false,
    };
    let json = serde_json::to_string(&intent).expect("serialize");
    let parsed: RequestCommitIntent = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(parsed.annotations.len(), 3);
    assert!(matches!(
        parsed.annotations[0].geometry,
        AnnotationGeometry::Arrow { .. }
    ));
    assert!(matches!(
        parsed.annotations[1].geometry,
        AnnotationGeometry::Rectangle { .. }
    ));
    assert!(matches!(
        parsed.annotations[2].geometry,
        AnnotationGeometry::NumberedBadge { .. }
    ));
    assert_eq!(parsed.annotations[2].number, Some(1));
    assert!(json.contains("\"zOrder\""));
    assert!(json.contains("\"color\":\"red\""));
}

/// Pin the palette + stroke widths on the Rust side. The frontend
/// mirror in `src/lib/overlay/KonvaStage.svelte::COLOR_HEX` and
/// `src/lib/annotation/AnnotationToolbar.svelte::COLORS/STROKES`
/// MUST agree with these values; a contract test on the TS side
/// covers the frontend half.
#[test]
fn annotation_palette_and_stroke_widths_are_pinned() {
    use pixelgrab_contracts::annotation::{AnnotationColor, AnnotationStroke};
    assert_eq!(AnnotationColor::Red.rgba(), (0xE5, 0x3B, 0x3B, 0xFF));
    assert_eq!(AnnotationColor::Green.rgba(), (0x3B, 0xE5, 0x5C, 0xFF));
    assert_eq!(AnnotationColor::Blue.rgba(), (0x3B, 0x82, 0xE5, 0xFF));
    assert_eq!(AnnotationColor::Yellow.rgba(), (0xF6, 0xE3, 0x3B, 0xFF));
    assert_eq!(AnnotationColor::White.rgba(), (0xFF, 0xFF, 0xFF, 0xFF));
    assert_eq!(AnnotationStroke::Thin.width_px(), 2);
    assert_eq!(AnnotationStroke::Medium.width_px(), 4);
    assert_eq!(AnnotationStroke::Thick.width_px(), 8);
    assert_eq!(pixelgrab_contracts::BADGE_RADIUS_PX, 18);
}

/// Tracer-05: Text + Blur annotations round-trip via JSON so the
/// TypeScript mirror can decode them.
#[test]
fn text_and_blur_annotations_round_trip_via_json() {
    use pixelgrab_contracts::annotation::{
        Annotation, AnnotationColor, AnnotationGeometry, AnnotationId, AnnotationStroke,
    };
    let text = Annotation::text(
        AnnotationId(11),
        pixelgrab_contracts::PhysicalPoint::new(10, 20),
        PhysicalSize::new(120, 40),
        "hello\nworld".to_string(),
        AnnotationColor::Yellow,
        AnnotationStroke::Medium,
        3,
    );
    let json = serde_json::to_string(&text).expect("serialize text");
    assert!(json.contains("\"kind\":\"text\""));
    assert!(json.contains("\"text\":\"hello\\nworld\""));
    let parsed: Annotation = serde_json::from_str(&json).expect("deserialize text");
    match parsed.geometry {
        AnnotationGeometry::Text { origin, size, text } => {
            assert_eq!(origin, pixelgrab_contracts::PhysicalPoint::new(10, 20));
            assert_eq!(size, PhysicalSize::new(120, 40));
            assert_eq!(text, "hello\nworld");
        }
        other => panic!("expected Text geometry, got {other:?}"),
    }

    let blur = Annotation::blur(
        AnnotationId(12),
        pixelgrab_contracts::PhysicalPoint::new(5, 5),
        PhysicalSize::new(40, 40),
        4,
        5,
    );
    let json = serde_json::to_string(&blur).expect("serialize blur");
    assert!(json.contains("\"kind\":\"blur\""));
    assert!(json.contains("\"radius\":4"));
    let parsed: Annotation = serde_json::from_str(&json).expect("deserialize blur");
    match parsed.geometry {
        AnnotationGeometry::Blur { radius, .. } => assert_eq!(radius, 4),
        other => panic!("expected Blur geometry, got {other:?}"),
    }
}

/// Tracer-05: the SaveCaptureAs IPC request carries crop +
/// annotations + a suggested filename.
#[test]
fn save_capture_as_request_round_trips() {
    use pixelgrab_contracts::ipc::SaveCaptureAsRequest;
    let req = SaveCaptureAsRequest {
        source_shelf_id: Some("editor-source".into()),
        crop: None,
        annotations: vec![],
        suggested_filename: "capture.png".to_string(),
    };
    let json = serde_json::to_string(&req).expect("serialize");
    assert!(!json.contains("\"crop\""));
    assert!(json.contains("\"suggestedFilename\":\"capture.png\""));
    let parsed: SaveCaptureAsRequest = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(parsed.suggested_filename, "capture.png");
    assert_eq!(parsed.source_shelf_id.as_deref(), Some("editor-source"));
    assert!(parsed.crop.is_none());

    let session = SaveCaptureAsRequest {
        source_shelf_id: None,
        crop: Some(PhysicalBounds::from_xywh(0, 0, 200, 100)),
        annotations: vec![],
        suggested_filename: "capture.png".to_string(),
    };
    let parsed: SaveCaptureAsRequest =
        serde_json::from_str(&serde_json::to_string(&session).expect("serialize"))
            .expect("deserialize");
    assert_eq!(
        parsed.crop.map(|c| c.size),
        Some(PhysicalSize::new(200, 100))
    );
}

#[test]
fn commit_response_round_trips() {
    let response = CommitResponse {
        outcome: pixelgrab_contracts::ipc::CommitOutcome {
            capture_id: "abc".to_string(),
            shelf_id: None,
            png_path: Some("/tmp/abc.png".to_string()),
            png_bytes: 1024,
            size_bytes: 4096,
            created_at_ms: 1_700_000_000_000,
        },
    };
    let json = serde_json::to_string(&response).expect("serialize");
    assert!(json.contains("\"captureId\":\"abc\""));
    assert!(json.contains("\"pngPath\":\"/tmp/abc.png\""));
    assert!(json.contains("\"pngBytes\":1024"));
    assert!(json.contains("\"sizeBytes\":4096"));
    assert!(json.contains("\"createdAtMs\":1700000000000"));
}

#[test]
fn capture_resolution_known_format() {
    let resolution = CaptureResolution {
        format: CaptureFormat::VirtualDesktop,
        bounds: PhysicalBounds::from_xywh(0, 0, 1920, 1080),
        asset_url: "data:".to_string(),
        capture_id: "id".to_string(),
        captured_at_ms: 1,
    };
    let _ = PhysicalSize::new(1920, 1080);
    let json = serde_json::to_string(&resolution).expect("serialize");
    assert!(json.contains("\"assetUrl\""));
    assert!(json.contains("\"captureId\""));
    assert!(json.contains("\"capturedAtMs\""));
}

#[test]
fn open_revision_intent_serialises_camel_case() {
    use pixelgrab_contracts::ipc::OpenRevisionIntent;
    let intent = OpenRevisionIntent {
        shelf_id: "shelf-1".to_string(),
    };
    let json = serde_json::to_string(&intent).expect("serialize");
    assert!(json.contains("\"shelfId\":\"shelf-1\""));
    let parsed: OpenRevisionIntent = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed.shelf_id, "shelf-1");
}

#[test]
fn revision_metadata_dto_round_trips() {
    use pixelgrab_contracts::annotation::{AnnotationColor, AnnotationStroke};
    use pixelgrab_contracts::revision::{
        AnnotationTool, RevisionMetadata, REVISION_SCHEMA_VERSION,
    };
    let meta = RevisionMetadata {
        schema_version: REVISION_SCHEMA_VERSION,
        source_shelf_id: "shelf-1".to_string(),
        source_capture_id: "cap-1".to_string(),
        crop: PhysicalBounds::from_xywh(0, 0, 100, 100),
        size: PhysicalSize::new(100, 100),
        annotations: vec![],
        badge_counter: 5,
        draft: None,
        active_tool: AnnotationTool::Rectangle,
        active_color: AnnotationColor::Green,
        active_stroke: AnnotationStroke::Thick,
        metadata: pixelgrab_contracts::CacheEntryMetadata::default(),
        video: None,
    };
    let json = serde_json::to_string(&meta).expect("serialize");
    assert!(json.contains("\"schemaVersion\":1"));
    assert!(json.contains("\"badgeCounter\":5"));
    assert!(json.contains("\"activeTool\":\"rectangle\""));
    let parsed: RevisionMetadata = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, meta);
}

#[test]
fn revision_context_dto_round_trips() {
    use pixelgrab_contracts::revision::{
        RevisionContext, RevisionLoaderStatus, REVISION_SCHEMA_VERSION,
    };
    let context = RevisionContext {
        shelf_id: "shelf-1".to_string(),
        capture_id: "cap-1".to_string(),
        png_path: "/tmp/cap-1/capture.png".to_string(),
        revision: pixelgrab_contracts::RevisionMetadata::empty(
            "shelf-1".to_string(),
            "cap-1".to_string(),
            PhysicalBounds::from_xywh(0, 0, 100, 100),
            PhysicalSize::new(100, 100),
        ),
        locks: vec![LockOwner::Shelf, LockOwner::Editor],
        loader_status: RevisionLoaderStatus::Full,
        video: None,
    };
    let json = serde_json::to_string(&context).expect("serialize");
    assert!(json.contains("\"shelfId\":\"shelf-1\""));
    assert!(json.contains("\"captureId\":\"cap-1\""));
    assert!(json.contains("\"pngPath\":"));
    assert!(json.contains("\"loaderStatus\":\"full\""));
    assert!(json.contains("\"locks\":[\"shelf\",\"editor\"]"));
    let parsed: RevisionContext = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, context);
    assert_eq!(parsed.revision.schema_version, REVISION_SCHEMA_VERSION);
}

#[test]
fn commit_revision_intent_carrying_annotations_serialises() {
    use pixelgrab_contracts::annotation::{AnnotationColor, AnnotationStroke};
    use pixelgrab_contracts::ipc::CommitRevisionIntent;
    use pixelgrab_contracts::revision::AnnotationTool;
    let intent = CommitRevisionIntent {
        shelf_id: "shelf-1".to_string(),
        annotations: vec![pixelgrab_contracts::annotation::Annotation::arrow(
            pixelgrab_contracts::annotation::AnnotationId(1),
            pixelgrab_contracts::PhysicalPoint::new(0, 0),
            pixelgrab_contracts::PhysicalPoint::new(50, 50),
            AnnotationColor::Red,
            AnnotationStroke::Medium,
            0,
        )],
        badge_counter: 3,
        active_tool: AnnotationTool::Arrow,
        active_color: AnnotationColor::Red,
        active_stroke: AnnotationStroke::Medium,
        metadata: pixelgrab_contracts::CacheEntryMetadata {
            title: "edited".to_string(),
            note: "note".to_string(),
            tags: vec!["a".to_string()],
        },
        to_clipboard: true,
    };
    let json = serde_json::to_string(&intent).expect("serialize");
    assert!(json.contains("\"shelfId\":\"shelf-1\""));
    assert!(json.contains("\"badgeCounter\":3"));
    assert!(json.contains("\"activeTool\":\"arrow\""));
    assert!(json.contains("\"toClipboard\":true"));
    let parsed: CommitRevisionIntent = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed.shelf_id, "shelf-1");
    assert_eq!(parsed.annotations.len(), 1);
    assert_eq!(parsed.metadata.title, "edited");
}

#[test]
fn cancel_revision_intent_serialises_camel_case() {
    use pixelgrab_contracts::ipc::{CancelRevisionIntent, CancelRevisionResult};
    let intent = CancelRevisionIntent {
        shelf_id: "shelf-1".to_string(),
    };
    let json = serde_json::to_string(&intent).expect("serialize");
    assert!(json.contains("\"shelfId\":\"shelf-1\""));
    let parsed: CancelRevisionIntent = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed.shelf_id, "shelf-1");
    let result = CancelRevisionResult {
        cancelled: true,
        reason: "cancelled".to_string(),
    };
    let json = serde_json::to_string(&result).expect("serialize");
    assert!(json.contains("\"cancelled\":true"));
    assert!(json.contains("\"reason\":\"cancelled\""));
}

#[test]
fn update_revision_intent_serialises_camel_case() {
    use pixelgrab_contracts::ipc::{UpdateRevisionIntent, UpdateRevisionResult};
    let meta = pixelgrab_contracts::RevisionMetadata::empty(
        "shelf-1".to_string(),
        "cap-1".to_string(),
        PhysicalBounds::from_xywh(0, 0, 100, 100),
        PhysicalSize::new(100, 100),
    );
    let intent = UpdateRevisionIntent {
        shelf_id: "shelf-1".to_string(),
        revision: meta.clone(),
    };
    let json = serde_json::to_string(&intent).expect("serialize");
    assert!(json.contains("\"shelfId\":\"shelf-1\""));
    assert!(json.contains("\"revision\":"));
    let parsed: UpdateRevisionIntent = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed.shelf_id, "shelf-1");
    let result = UpdateRevisionResult { revision: meta };
    let json = serde_json::to_string(&result).expect("serialize");
    assert!(json.contains("\"revision\":"));
}

#[test]
fn revision_metadata_tolerates_unknown_fields_on_wire() {
    let json = r#"{
        "schemaVersion": 1,
        "sourceShelfId": "shelf-1",
        "sourceCaptureId": "cap-1",
        "crop": {"origin": {"x": 0, "y": 0}, "size": {"width": 100, "height": 100}},
        "size": {"width": 100, "height": 100},
        "annotations": [],
        "badgeCounter": 3,
        "activeTool": "select",
        "activeColor": "red",
        "activeStroke": "medium",
        "metadata": {"title": "x", "note": "", "tags": []},
        "futureField": "ignored"
    }"#;
    let parsed: pixelgrab_contracts::RevisionMetadata = serde_json::from_str(json).expect("parse");
    assert_eq!(parsed.badge_counter, 3);
    assert!(parsed.draft.is_none());
}

#[test]
fn loader_status_serialises_snake_case() {
    use pixelgrab_contracts::revision::RevisionLoaderStatus;
    let json = serde_json::to_string(&RevisionLoaderStatus::Full).expect("serialize");
    assert_eq!(json, "\"full\"");
    let json = serde_json::to_string(&RevisionLoaderStatus::FlatFallback).expect("serialize");
    assert_eq!(json, "\"flat_fallback\"");
}

#[test]
fn commit_revision_result_carries_commit_outcome() {
    use pixelgrab_contracts::ipc::{CommitOutcome, CommitRevisionResult};
    let result = CommitRevisionResult {
        outcome: CommitOutcome {
            capture_id: "new-cap".to_string(),
            shelf_id: Some("new-shelf".to_string()),
            png_path: Some("/tmp/new.png".to_string()),
            png_bytes: 4096,
            size_bytes: 8192,
            created_at_ms: 1_700_000_000_000,
        },
    };
    let json = serde_json::to_string(&result).expect("serialize");
    assert!(json.contains("\"outcome\":"));
    assert!(json.contains("\"captureId\":\"new-cap\""));
    assert!(json.contains("\"shelfId\":\"new-shelf\""));
    let parsed: CommitRevisionResult = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed.outcome.capture_id, "new-cap");
    assert_eq!(parsed.outcome.shelf_id.as_deref(), Some("new-shelf"));
}

#[test]
fn shelf_card_view_round_trips() {
    let entry = pixelgrab_contracts::CacheEntry {
        capture_id: "capture-id".to_string(),
        shelf_id: "shelf-id".to_string(),
        png_path: "/cache/capture/capture.png".to_string(),
        media_kind: pixelgrab_contracts::MediaKind::Image,
        media_path: None,
        duration_ms: None,
        bitmap_path: None,
        bounds: PhysicalBounds::from_xywh(0, 0, 320, 240),
        size: PhysicalSize::new(320, 240),
        size_bytes: 4096,
        metadata: pixelgrab_contracts::CacheEntryMetadata {
            title: "Example".to_string(),
            note: "first commit".to_string(),
            tags: vec!["tracer-07".to_string()],
        },
        created_at_ms: 1_700_000_000_000,
        last_access_at_ms: 1_700_000_000_000,
        monitor_id: "primary".to_string(),
    };
    let view: pixelgrab_lib::shelf::ShelfCardView = (&entry).into();
    let json = serde_json::to_string(&view).expect("serialize");
    assert!(json.contains("\"shelfId\""));
    assert!(json.contains("\"captureId\""));
    assert!(json.contains("\"pngPath\""));
    assert!(json.contains("\"sizeBytes\":4096"));
    assert!(json.contains("\"createdAtMs\":1700000000000"));
    assert!(json.contains("\"bounds\""));
    assert!(json.contains("\"metadata\""));
    assert!(!json.contains("\"bitmapPath\""));
    assert!(!json.contains("\"lastAccessAtMs\""));
    assert!(!json.contains("\"monitorId\""));
    let parsed: pixelgrab_lib::shelf::ShelfCardView =
        serde_json::from_str(&json).expect("deserialize");
    assert_eq!(parsed.shelf_id, view.shelf_id);
    assert_eq!(parsed.metadata.title, "Example");
    assert_eq!(parsed.bounds.size.width, 320);
}

#[test]
fn shelf_cleared_event_round_trips() {
    let event = pixelgrab_lib::shelf::ShelfClearedEvent {
        shelf_id: "shelf-id".to_string(),
    };
    let json = serde_json::to_string(&event).expect("serialize");
    assert!(json.contains("\"shelfId\":\"shelf-id\""));
    let parsed: pixelgrab_lib::shelf::ShelfClearedEvent =
        serde_json::from_str(&json).expect("deserialize");
    assert_eq!(parsed.shelf_id, event.shelf_id);
}

#[test]
fn start_shelf_drag_intent_serialises_camel_case() {
    let intent = StartShelfDragIntent {
        shelf_id: "shelf-1".into(),
        dismiss_on_accepted: true,
    };
    let json = serde_json::to_string(&intent).expect("serialize");
    assert!(json.contains("\"shelfId\":\"shelf-1\""));
    assert!(json.contains("\"dismissOnAccepted\":true"));
}

#[test]
fn start_shelf_drag_result_serialises_terminal_outcome() {
    let diag = DragDiagnostics::started("cap", Some("shelf".to_string()), 1_000)
        .completed(1_500)
        .with_target_effect(DragTargetEffect::Copy)
        .with_target_kind(DragTargetKind::Chromium);
    let result = StartShelfDragResult {
        outcome: DragOutcome::Accepted,
        diagnostics: diag,
        should_dismiss: true,
    };
    let json = serde_json::to_string(&result).expect("serialize");
    assert!(json.contains("\"outcome\":\"accepted\""));
    assert!(json.contains("\"shouldDismiss\":true"));
    assert!(json.contains("\"targetEffect\":\"copy\""));
    assert!(json.contains("\"targetKind\":\"chromium\""));
    assert!(json.contains("\"durationMs\":500"));
}

#[test]
fn drag_request_validates_buffer_length() {
    let req = DragRequest {
        capture_id: "cap".into(),
        shelf_id: None,
        png_path: "C:/cache/cap.png".into(),
        bgra_pixels: vec![0u8; 8],
        width: 4,
        height: 4,
        media_kind: pixelgrab_contracts::MediaKind::Image,
    };
    let result = req.validate();
    assert!(result.is_err());
}

#[test]
fn drag_outcome_dismiss_card_only_for_accepted() {
    assert!(DragOutcome::Accepted.dismiss_card());
    assert!(!DragOutcome::Rejected.dismiss_card());
    assert!(!DragOutcome::Cancelled.dismiss_card());
    assert!(!DragOutcome::Failed.dismiss_card());
}

#[test]
fn drag_format_labels_are_stable() {
    assert_eq!(DragFormat::Hdrop.as_label(), "hdrop");
    assert_eq!(DragFormat::RegisteredPng.as_label(), "registered_png");
    assert_eq!(DragFormat::DibV5.as_label(), "dib_v5");
    assert_eq!(DragFormat::UnicodeText.as_label(), "unicode_text");
    assert_eq!(
        DragFormat::PreferredDropEffect.as_label(),
        "preferred_drop_effect"
    );
    assert_eq!(
        serde_json::to_string(&DragFormat::PreferredDropEffect).expect("serialize drag format"),
        "\"preferred_drop_effect\""
    );
}

#[test]
fn pin_view_model_carries_camel_case_fields() {
    let view = PinViewModel {
        id: pixelgrab_contracts::PinId::new("p-1"),
        transform: PinTransform {
            position: pixelgrab_contracts::PhysicalPoint::new(0, 0),
            window_size: PhysicalSize::new(200, 100),
            source_size: PhysicalSize::new(200, 100),
            zoom: 1.0,
            opacity: 0.8,
        },
        source: PinSource {
            capture_id: "c-1".to_string(),
            png_path: Some("/cache/c-1.png".to_string()),
            bounds: PhysicalBounds::from_xywh(0, 0, 200, 100),
        },
    };
    let json = serde_json::to_string(&view).expect("serialize");
    assert!(json.contains("\"windowSize\""));
    assert!(json.contains("\"sourceSize\""));
    assert!(json.contains("\"captureId\""));
    assert!(json.contains("\"pngPath\""));
    let parsed: PinViewModel = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(parsed.id.as_str(), "p-1");
    assert_eq!(parsed.transform.zoom, 1.0);
}

#[test]
fn pin_command_carries_tag() {
    let cmd = PinCommand::Drag { dx: 10, dy: 20 };
    let json = serde_json::to_string(&cmd).expect("serialize");
    assert!(json.contains("\"kind\":\"drag\""));
    assert!(json.contains("\"dx\":10"));
    assert!(json.contains("\"dy\":20"));
}

#[test]
fn pin_open_request_serialises_round_trip() {
    let req = OpenPinRequest {
        capture_id: "c-1".to_string(),
        png_path: "/cache/c-1.png".to_string(),
        bounds: PhysicalBounds::from_xywh(0, 0, 200, 100),
        initial_position: Some(pixelgrab_contracts::PhysicalPoint::new(40, 40)),
    };
    let json = serde_json::to_string(&req).expect("serialize");
    assert!(json.contains("\"captureId\""));
    assert!(json.contains("\"pngPath\""));
    assert!(json.contains("\"initialPosition\""));
    let parsed: OpenPinRequest = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(parsed.capture_id, "c-1");
    assert_eq!(parsed.png_path, "/cache/c-1.png");
    assert_eq!(
        parsed.initial_position,
        Some(pixelgrab_contracts::PhysicalPoint::new(40, 40))
    );
}

#[test]
fn open_shelf_media_request_uses_camel_case_shelf_id() {
    let request: pixelgrab_contracts::OpenShelfMediaRequest =
        serde_json::from_value(serde_json::json!({ "shelfId": "shelf-video" })).unwrap();
    assert_eq!(request.shelf_id, "shelf-video");
    assert_eq!(
        serde_json::to_value(&request).unwrap(),
        serde_json::json!({ "shelfId": "shelf-video" })
    );
}

#[test]
fn video_edit_wire_shapes_match_the_frontend_mirror() {
    use pixelgrab_contracts::{
        ExportVideoIntent, ExportVideoResult, RevisionMetadata, VideoClip, VideoEdit,
        VideoExportDestination, VideoExportProgress,
    };
    let mut revision = RevisionMetadata::empty(
        "shelf".into(),
        "capture".into(),
        pixelgrab_contracts::PhysicalBounds::from_xywh(0, 0, 10, 10),
        pixelgrab_contracts::PhysicalSize::new(10, 10),
    );
    let still = serde_json::to_value(&revision).unwrap();
    assert!(still.get("video").is_none());
    revision.video = Some(VideoEdit {
        duration_ms: 3_000,
        clips: vec![VideoClip {
            start_ms: 0,
            end_ms: 3_000,
            removed: false,
        }],
    });
    let intent = ExportVideoIntent {
        shelf_id: "shelf".into(),
        revision,
        destination: VideoExportDestination::Clipboard,
    };
    let json = serde_json::to_value(&intent).unwrap();
    assert_eq!(json["destination"], "clipboard");
    assert_eq!(
        json["revision"]["video"],
        serde_json::json!({
            "durationMs": 3_000,
            "clips": [{ "startMs": 0, "endMs": 3_000, "removed": false }]
        })
    );
    assert_eq!(
        serde_json::from_value::<ExportVideoIntent>(json).unwrap(),
        intent
    );
    assert_eq!(
        serde_json::to_value(ExportVideoResult::Saved {
            path: "demo.mp4".into()
        })
        .unwrap(),
        serde_json::json!({ "status": "saved", "path": "demo.mp4" })
    );
    assert_eq!(
        serde_json::to_value(ExportVideoResult::Cancelled).unwrap(),
        serde_json::json!({ "status": "cancelled" })
    );
    assert_eq!(
        serde_json::to_value(VideoExportProgress {
            shelf_id: "shelf".into(),
            percent: 42
        })
        .unwrap(),
        serde_json::json!({ "shelfId": "shelf", "percent": 42 })
    );
}
