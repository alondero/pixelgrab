#[cfg(test)]
mod workflow_tests {
    use pixelgrab_contracts::ipc::*;
    use pixelgrab_contracts::*;
    use pixelgrab_contracts::{
        Annotation, AnnotationColor, AnnotationStroke, CaptureIntent, PhysicalPoint, SessionState,
    };
    use pixelgrab_lib::{
        ipc::commands::{
            active_revision_context, active_revision_for_handle, cancel_revision_native,
            capture_native, commit_capture, commit_revision_native, now_ms, open_revision_context,
            open_revision_native, pin_action_native, start_region_recording_native,
            start_shelf_drag_native, update_shelf_preferences_native,
        },
        recording::hud::RECORDING_NOTICE_EVENT,
        PixelGrabApp,
    };
    use pixelgrab_test_support::capture::FramePattern;
    use std::sync::Arc;
    use tauri::Manager;

    fn fixture() -> (
        PixelGrabApp,
        tauri::App<tauri::test::MockRuntime>,
        tempfile::TempDir,
    ) {
        let monitor = MonitorDescriptor {
            id: "test".into(),
            label: "Test display".into(),
            bounds: PhysicalBounds::from_xywh(-40, 0, 80, 60),
            work_area: PhysicalBounds::from_xywh(-40, 0, 80, 60),
            scale_factor: 1.0,
            is_primary: true,
        };
        let platform = Arc::new(
            pixelgrab_lib::platform::synthetic::SyntheticPlatform::with_layout(
                MonitorLayout::new(vec![monitor]),
                FramePattern::GradientWithWatermark,
            ),
        );
        let app = PixelGrabApp::new(platform, pixelgrab_lib::hotkey::InMemoryBackend::new());
        let root = tempfile::tempdir().unwrap();
        app.cache()
            .set_cache_root(Some(root.path().to_path_buf()))
            .unwrap();
        let runtime = tauri::test::mock_builder()
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        (app, runtime, root)
    }

    /// A runtime with the app managed and the overlay window built, over a
    /// negative-origin monitor large enough for a video region.
    fn recording_fixture() -> (tauri::App<tauri::test::MockRuntime>, tempfile::TempDir) {
        let monitor = MonitorDescriptor {
            id: "test".into(),
            label: "Test display".into(),
            bounds: PhysicalBounds::from_xywh(-400, 0, 800, 600),
            work_area: PhysicalBounds::from_xywh(-400, 0, 800, 560),
            scale_factor: 1.0,
            is_primary: true,
        };
        let platform = Arc::new(
            pixelgrab_lib::platform::synthetic::SyntheticPlatform::with_layout(
                MonitorLayout::new(vec![monitor]),
                FramePattern::GradientWithWatermark,
            ),
        );
        let app = PixelGrabApp::new(platform, pixelgrab_lib::hotkey::InMemoryBackend::new());
        let root = tempfile::tempdir().unwrap();
        app.cache()
            .set_cache_root(Some(root.path().to_path_buf()))
            .unwrap();
        let runtime = tauri::test::mock_builder()
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        runtime.manage(app);
        tauri::WebviewWindowBuilder::new(
            &runtime,
            "overlay",
            tauri::WebviewUrl::App("overlay.html".into()),
        )
        .build()
        .unwrap();
        (runtime, root)
    }

    fn intent(intent: CaptureIntent, mode: CaptureMode) -> RequestCaptureIntent {
        RequestCaptureIntent { intent, mode }
    }

    #[test]
    fn captures_and_reopen_are_rejected_while_recording_without_disturbing_it() {
        use tauri::Listener;
        let (runtime, _root) = recording_fixture();
        let handle = runtime.handle();
        let app = runtime.state::<PixelGrabApp>();
        capture_native(
            &app,
            intent(CaptureIntent::FullScreen, CaptureMode::Image),
            handle,
        )
        .unwrap();
        let shelf_id = app.shelf_queue().snapshot(0).cards[0].shelf_id.clone();

        let notices = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = notices.clone();
        runtime.listen_any(RECORDING_NOTICE_EVENT, move |event| {
            sink.lock().unwrap().push(event.payload().to_string());
        });

        capture_native(
            &app,
            intent(CaptureIntent::Region, CaptureMode::Video),
            handle,
        )
        .unwrap();
        assert_eq!(app.session().current_state(), SessionState::Selecting);
        let status = tauri::async_runtime::block_on(start_region_recording_native(
            &app,
            StartRecordingRequest {
                monitor_id: "test".into(),
                region: PhysicalBounds::from_xywh(-300, 40, 321, 201),
            },
            handle,
        ))
        .unwrap();
        assert_eq!(app.session().current_state(), SessionState::Recording);

        for request in [
            intent(CaptureIntent::Region, CaptureMode::Image),
            intent(CaptureIntent::FullScreen, CaptureMode::Image),
            intent(CaptureIntent::Region, CaptureMode::Video),
        ] {
            let err = capture_native(&app, request, handle).expect_err("capture while recording");
            assert_eq!(err.kind, PlatformErrorKind::InvalidSessionState);
            assert_eq!(err.message, RECORDING_BUSY_NOTICE);
        }
        app.recording().pause().unwrap();
        let err = open_revision_native(
            &app,
            OpenRevisionIntent {
                shelf_id: shelf_id.clone(),
            },
            handle,
        )
        .expect_err("reopen while recording");
        assert_eq!(err.kind, PlatformErrorKind::InvalidSessionState);
        assert!(!app.cache().has_editor_lock(&shelf_id));
        pixelgrab_lib::singleton::forward_to_existing_instance(
            handle,
            SecondaryLaunchIntent::CaptureRegion,
        );

        assert_eq!(app.session().current_state(), SessionState::Paused);
        let active = app.recording().status().expect("recording still active");
        assert_eq!(active.recording_id, status.recording_id);
        assert_eq!(active.state, RecordingState::Paused);
        assert_eq!(app.shelf_queue().len(), 1, "no capture reached the shelf");
        assert!(runtime.get_webview_window("main").is_none());
        let notices = notices.lock().unwrap().clone();
        assert_eq!(
            notices.len(),
            5,
            "each rejection notifies the recording bar"
        );
        assert!(notices
            .iter()
            .all(|payload| payload.contains("Recording in progress")));

        app.recording().resume().unwrap();
        app.recording().stop().unwrap();
        assert_eq!(app.session().current_state(), SessionState::Idle);
        capture_native(
            &app,
            intent(CaptureIntent::FullScreen, CaptureMode::Image),
            handle,
        )
        .expect("capture works again after the recording ends");
    }

    #[test]
    fn failed_recording_start_dismisses_the_selection_session() {
        let (runtime, _root) = recording_fixture();
        let handle = runtime.handle();
        let app = runtime.state::<PixelGrabApp>();
        capture_native(
            &app,
            intent(CaptureIntent::Region, CaptureMode::Video),
            handle,
        )
        .unwrap();
        let response = tauri::async_runtime::block_on(start_region_recording_native(
            &app,
            StartRecordingRequest {
                monitor_id: "gone".into(),
                region: PhysicalBounds::from_xywh(90_000, 0, 320, 200),
            },
            handle,
        ));
        assert!(response.is_err());
        assert_eq!(app.session().current_state(), SessionState::Idle);
        assert!(app.recording().status().is_none());
        capture_native(
            &app,
            intent(CaptureIntent::FullScreen, CaptureMode::Image),
            handle,
        )
        .expect("next capture");
    }

    #[test]
    fn full_screen_delivers_without_overlay_and_next_capture_succeeds() {
        let (app, runtime, _root) = fixture();
        for _ in 0..2 {
            let result = capture_native(
                &app,
                RequestCaptureIntent {
                    intent: CaptureIntent::FullScreen,
                    mode: pixelgrab_contracts::ipc::CaptureMode::Image,
                },
                runtime.handle(),
            )
            .unwrap();
            assert_eq!(
                result.capture.bounds,
                PhysicalBounds::from_xywh(-40, 0, 80, 60)
            );
            assert_eq!(app.session().current_state(), SessionState::Idle);
        }
        let snapshot = app.shelf_queue().snapshot(0);
        assert_eq!(snapshot.cards.len(), 2);
        for card in snapshot.cards {
            assert!(std::path::Path::new(&card.png_path).is_file());
        }
        assert!(runtime.get_webview_window("overlay").is_none());
    }

    #[test]
    fn failed_immediate_delivery_leaves_no_card_and_can_retry() {
        let (app, runtime, _root) = fixture();
        app.cache().arm_failure(
            pixelgrab_lib::cache::CommitStage::WriteManifest,
            PlatformError::new(PlatformErrorKind::Io, "injected"),
        );
        assert!(capture_native(
            &app,
            RequestCaptureIntent {
                intent: CaptureIntent::FullScreen,
                mode: pixelgrab_contracts::ipc::CaptureMode::Image,
            },
            runtime.handle()
        )
        .is_err());
        assert_eq!(app.session().current_state(), SessionState::Idle);
        assert!(app.shelf_queue().is_empty());
        assert!(app.cache().entries().is_empty());
        capture_native(
            &app,
            RequestCaptureIntent {
                intent: CaptureIntent::FullScreen,
                mode: pixelgrab_contracts::ipc::CaptureMode::Image,
            },
            runtime.handle(),
        )
        .unwrap();
        assert_eq!(app.shelf_queue().len(), 1);
    }

    #[test]
    fn overlay_reveal_failure_releases_frozen_session_and_allows_next_capture() {
        let (app, runtime, _root) = fixture();
        assert!(capture_native(
            &app,
            RequestCaptureIntent {
                intent: CaptureIntent::Region,
                mode: pixelgrab_contracts::ipc::CaptureMode::Image,
            },
            runtime.handle()
        )
        .is_err());
        assert_eq!(app.session().current_state(), SessionState::Idle);
        assert!(app
            .session()
            .last_diagnostics()
            .unwrap()
            .failure_kind
            .is_some());
        assert!(app.shelf_queue().is_empty());
        capture_native(
            &app,
            RequestCaptureIntent {
                intent: CaptureIntent::FullScreen,
                mode: pixelgrab_contracts::ipc::CaptureMode::Image,
            },
            runtime.handle(),
        )
        .unwrap();
        assert_eq!(app.shelf_queue().len(), 1);
    }

    #[test]
    fn sharing_keeps_source_file_and_releases_only_the_temporary_drag_lock() {
        let (app, runtime, _root) = fixture();
        capture_native(
            &app,
            RequestCaptureIntent {
                intent: CaptureIntent::FullScreen,
                mode: pixelgrab_contracts::ipc::CaptureMode::Image,
            },
            runtime.handle(),
        )
        .unwrap();
        let card = app.shelf_queue().snapshot(0).cards[0].clone();
        start_shelf_drag_native(
            &app,
            &StartShelfDragIntent {
                shelf_id: card.shelf_id.clone(),
                dismiss_on_accepted: false,
            },
        )
        .unwrap();
        assert_eq!(app.shelf_queue().len(), 1);
        assert_eq!(
            app.cache().locks().owners_of(&card.shelf_id),
            vec![LockOwner::Shelf]
        );
        capture_native(
            &app,
            RequestCaptureIntent {
                intent: CaptureIntent::FullScreen,
                mode: pixelgrab_contracts::ipc::CaptureMode::Image,
            },
            runtime.handle(),
        )
        .unwrap();
        assert!(std::path::Path::new(&card.png_path).is_file());
        assert_eq!(app.shelf_queue().len(), 2);
    }

    #[test]
    fn accepted_share_extends_source_lifetime_for_delayed_path_consumers() {
        let (app, runtime, _root) = fixture();
        app.shelf_queue().apply_timer_config(ShelfTimerConfig {
            lifetime_ms: 1_000,
            grace_ms: 100,
        });
        capture_native(
            &app,
            RequestCaptureIntent {
                intent: CaptureIntent::FullScreen,
                mode: pixelgrab_contracts::ipc::CaptureMode::Image,
            },
            runtime.handle(),
        )
        .unwrap();
        let card = app.shelf_queue().snapshot(now_ms()).cards[0].clone();
        let platform =
            pixelgrab_lib::platform::synthetic::SyntheticPlatform::downcast(app.platform())
                .expect("synthetic platform");
        platform
            .drag_source()
            .set_script(pixelgrab_lib::platform::SyntheticDragScript::Cycle);

        let result = start_shelf_drag_native(
            &app,
            &StartShelfDragIntent {
                shelf_id: card.shelf_id.clone(),
                dismiss_on_accepted: false,
            },
        )
        .unwrap();
        assert_eq!(
            result.outcome,
            pixelgrab_contracts::drag::DragOutcome::Accepted
        );
        app.shelf_queue().unhover(&card.shelf_id, now_ms());

        let observed_at = now_ms();
        let card_after = app.shelf_queue().snapshot(observed_at).cards[0].clone();
        let remaining = card_after.timer.remaining_ms(observed_at);
        assert!(
            remaining >= 25_000,
            "accepted drags must keep the backing PNG available for delayed path consumers; remaining={remaining}"
        );
    }

    #[test]
    fn tray_hotkey_and_secondary_capture_dispatch_does_not_need_a_main_webview() {
        let (app, runtime, _root) = fixture();
        runtime.manage(app);
        tauri::WebviewWindowBuilder::new(
            &runtime,
            "overlay",
            tauri::WebviewUrl::App("overlay.html".into()),
        )
        .build()
        .unwrap();
        pixelgrab_lib::singleton::forward_to_existing_instance(
            runtime.handle(),
            SecondaryLaunchIntent::CaptureRegion,
        );
        let state = runtime.state::<PixelGrabApp>();
        assert_eq!(state.session().current_state(), SessionState::Selecting);
        assert_eq!(
            state.session().last_capture().unwrap().format,
            CaptureFormat::VirtualDesktop
        );
        state.session().cancel_session().unwrap();
        pixelgrab_lib::singleton::forward_to_existing_instance(
            runtime.handle(),
            SecondaryLaunchIntent::CaptureFullScreen,
        );
        assert_eq!(state.session().current_state(), SessionState::Idle);
        assert_eq!(state.shelf_queue().len(), 1);
        assert!(runtime.get_webview_window("main").is_none());
    }

    #[test]
    fn editor_reveal_failure_releases_session_and_lock_then_native_reopen_can_close() {
        let (app, runtime, _root) = fixture();
        capture_native(
            &app,
            RequestCaptureIntent {
                intent: CaptureIntent::FullScreen,
                mode: pixelgrab_contracts::ipc::CaptureMode::Image,
            },
            runtime.handle(),
        )
        .unwrap();
        let shelf_id = app.shelf_queue().snapshot(0).cards[0].shelf_id.clone();
        let intent = OpenRevisionIntent {
            shelf_id: shelf_id.clone(),
        };
        assert!(open_revision_native(&app, intent.clone(), runtime.handle()).is_err());
        assert_eq!(app.session().current_state(), SessionState::Idle);
        assert!(!app.cache().has_editor_lock(&shelf_id));
        tauri::WebviewWindowBuilder::new(
            &runtime,
            "main",
            tauri::WebviewUrl::App("index.html".into()),
        )
        .build()
        .unwrap();
        open_revision_native(&app, intent, runtime.handle()).unwrap();
        assert_eq!(app.session().current_state(), SessionState::Reopening);
        assert!(app.cache().has_editor_lock(&shelf_id));
        cancel_revision_native(&app, &shelf_id).unwrap();
        assert_eq!(app.session().current_state(), SessionState::Idle);
        assert!(!app.cache().has_editor_lock(&shelf_id));
        capture_native(
            &app,
            RequestCaptureIntent {
                intent: CaptureIntent::FullScreen,
                mode: pixelgrab_contracts::ipc::CaptureMode::Image,
            },
            runtime.handle(),
        )
        .unwrap();
    }

    #[test]
    fn active_revision_check_answers_with_no_edit_before_app_state_is_managed() {
        let (_app, runtime, _root) = fixture();
        let response = active_revision_for_handle(runtime.handle());
        assert!(matches!(response, IpcResponse::Ok { data: None }));
    }

    #[test]
    fn stale_reopening_session_without_an_editor_lock_returns_to_idle() {
        let (app, _runtime, _root) = fixture();
        app.session().request_reopen().unwrap();
        assert_eq!(app.session().current_state(), SessionState::Reopening);
        assert!(active_revision_context(&app).unwrap().is_none());
        assert_eq!(app.session().current_state(), SessionState::Idle);
    }

    #[test]
    fn companion_reveal_notifies_the_ui_to_reconcile_an_open_edit() {
        use tauri::Listener;
        let (_app, runtime, _root) = fixture();
        tauri::WebviewWindowBuilder::new(
            &runtime,
            "main",
            tauri::WebviewUrl::App("index.html".into()),
        )
        .build()
        .unwrap();
        let notifications = Arc::new(std::sync::Mutex::new(0_usize));
        let sink = notifications.clone();
        runtime.listen_any("pixelgrab://companion-revealed", move |_event| {
            *sink.lock().unwrap() += 1;
        });
        pixelgrab_lib::companion::reveal(runtime.handle()).unwrap();
        assert_eq!(*notifications.lock().unwrap(), 1);
    }

    #[test]
    fn editing_again_while_an_editor_is_open_presents_that_editor_instead_of_blocking() {
        use tauri::Listener;
        let (app, runtime, _root) = fixture();
        for _ in 0..2 {
            capture_native(
                &app,
                intent(CaptureIntent::FullScreen, CaptureMode::Image),
                runtime.handle(),
            )
            .unwrap();
        }
        tauri::WebviewWindowBuilder::new(
            &runtime,
            "main",
            tauri::WebviewUrl::App("index.html".into()),
        )
        .build()
        .unwrap();
        let opened = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = opened.clone();
        runtime.listen_any("pixelgrab://revision-opened", move |event| {
            let context: RevisionContext = serde_json::from_str(event.payload()).unwrap();
            sink.lock().unwrap().push(context.shelf_id);
        });
        let cards = app.shelf_queue().snapshot(0).cards;
        let (first, second) = (cards[0].shelf_id.clone(), cards[1].shelf_id.clone());
        let edit = |shelf_id: &str| {
            open_revision_native(
                &app,
                OpenRevisionIntent {
                    shelf_id: shelf_id.to_string(),
                },
                runtime.handle(),
            )
        };

        assert!(active_revision_context(&app).unwrap().is_none());
        edit(&first).unwrap();
        assert_eq!(edit(&first).unwrap().shelf_id, first);
        let err = edit(&second).expect_err("one editor at a time");
        assert!(err.message.contains("already open in the editor"));
        assert!(!app.cache().has_editor_lock(&second));
        assert_eq!(
            *opened.lock().unwrap(),
            [first.clone(), first.clone(), first.clone()]
        );
        assert_eq!(
            active_revision_context(&app).unwrap().unwrap().shelf_id,
            first
        );

        cancel_revision_native(&app, &first).unwrap();
        assert!(active_revision_context(&app).unwrap().is_none());
        assert_eq!(edit(&second).unwrap().shelf_id, second);
    }

    #[test]
    fn pin_copy_publishes_decoded_pixels_and_reset_updates_the_pin_window() {
        use tauri::Listener;
        let (_, runtime, root) = fixture();
        let platform = Arc::new(
            pixelgrab_lib::platform::synthetic::SyntheticPlatform::with_layout(
                MonitorLayout::new(vec![MonitorDescriptor {
                    id: "test".into(),
                    label: "Test display".into(),
                    bounds: PhysicalBounds::from_xywh(0, 0, 80, 60),
                    work_area: PhysicalBounds::from_xywh(0, 0, 80, 60),
                    scale_factor: 1.0,
                    is_primary: true,
                }]),
                FramePattern::GradientWithWatermark,
            ),
        );
        let app = PixelGrabApp::new(
            platform.clone(),
            pixelgrab_lib::hotkey::InMemoryBackend::new(),
        );
        app.cache()
            .set_cache_root(Some(root.path().to_path_buf()))
            .unwrap();
        capture_native(
            &app,
            intent(CaptureIntent::FullScreen, CaptureMode::Image),
            runtime.handle(),
        )
        .unwrap();
        let captured = platform.clipboard_images().remove(0);
        let card = app.shelf_queue().snapshot(0).cards[0].clone();
        let pin = app
            .pin_registry()
            .open(OpenPinRequest {
                capture_id: card.capture_id.clone(),
                png_path: card.png_path.clone(),
                bounds: card.bounds,
                initial_position: None,
            })
            .unwrap();

        pin_action_native(&app, runtime.handle(), &pin.id, PinAction::Copy).unwrap();
        assert!(platform.clipboard_images().last() == Some(&captured));

        let window = tauri::WebviewWindowBuilder::new(
            &runtime,
            format!("pin-{}", pin.id.as_str()),
            tauri::WebviewUrl::App("pin.html".into()),
        )
        .build()
        .unwrap();
        let views = Arc::new(std::sync::Mutex::new(Vec::<PinViewModel>::new()));
        let sink = views.clone();
        window.listen("pixelgrab://pin-viewmodel", move |event| {
            sink.lock()
                .unwrap()
                .push(serde_json::from_str(event.payload()).unwrap());
        });
        app.pin_registry()
            .apply(&pin.id, PinCommand::SetOpacity { opacity: 0.5 })
            .unwrap();
        pin_action_native(&app, runtime.handle(), &pin.id, PinAction::Reset).unwrap();
        assert_eq!(views.lock().unwrap().last().unwrap().transform.opacity, 1.0);
    }

    #[test]
    fn failed_revision_delivery_can_retry_without_changing_original_assets() {
        let (app, runtime, _root) = fixture();
        capture_native(
            &app,
            RequestCaptureIntent {
                intent: CaptureIntent::FullScreen,
                mode: pixelgrab_contracts::ipc::CaptureMode::Image,
            },
            runtime.handle(),
        )
        .unwrap();
        let shelf_id = app.shelf_queue().snapshot(0).cards[0].shelf_id.clone();
        let context = open_revision_context(
            &app,
            OpenRevisionIntent {
                shelf_id: shelf_id.clone(),
            },
        )
        .unwrap();
        let original = std::fs::read(&context.png_path).unwrap();
        let payload = CommitRevisionIntent {
            shelf_id: shelf_id.clone(),
            annotations: vec![],
            badge_counter: 1,
            active_tool: AnnotationTool::Select,
            active_color: AnnotationColor::Red,
            active_stroke: AnnotationStroke::Medium,
            metadata: CacheEntryMetadata::default(),
            to_clipboard: false,
        };
        app.cache().arm_failure(
            pixelgrab_lib::cache::CommitStage::WriteManifest,
            PlatformError::new(PlatformErrorKind::Io, "injected"),
        );
        assert!(commit_revision_native(&app, runtime.handle(), &payload).is_err());
        assert_eq!(app.session().current_state(), SessionState::Reopening);
        assert!(app.cache().has_editor_lock(&shelf_id));
        assert_eq!(std::fs::read(&context.png_path).unwrap(), original);
        assert!(capture_native(
            &app,
            RequestCaptureIntent {
                intent: CaptureIntent::FullScreen,
                mode: pixelgrab_contracts::ipc::CaptureMode::Image,
            },
            runtime.handle()
        )
        .is_err());
        commit_revision_native(&app, runtime.handle(), &payload).unwrap();
        assert_eq!(app.session().current_state(), SessionState::Idle);
        assert_eq!(app.shelf_queue().len(), 2);
    }

    #[test]
    fn edited_capture_can_remove_annotations_and_reopen_without_double_flattening() {
        let (app, runtime, _root) = fixture();
        let capture = app
            .session()
            .request_capture(&CaptureRequest {
                format: CaptureFormat::SingleMonitor,
                monitor_id: Some("test".into()),
                region: None,
            })
            .unwrap();
        let annotation = Annotation::rectangle(
            pixelgrab_contracts::AnnotationId(1),
            PhysicalPoint::new(5, 5),
            PhysicalSize::new(20, 20),
            AnnotationColor::Red,
            AnnotationStroke::Medium,
            0,
        );
        let first = commit_capture(
            &app,
            runtime.handle(),
            &CommitRequest {
                crop: capture.bounds,
                annotations: vec![annotation],
                to_shelf: true,
                to_clipboard: false,
                save_as: false,
            },
        )
        .unwrap();
        let shelf_id = first.shelf_id.unwrap();
        let context = open_revision_context(
            &app,
            OpenRevisionIntent {
                shelf_id: shelf_id.clone(),
            },
        )
        .unwrap();
        assert_eq!(context.loader_status, RevisionLoaderStatus::Full);
        assert_eq!(context.revision.annotations.len(), 1);
        let source = std::fs::read(&context.png_path).unwrap();
        let original = std::fs::read(first.png_path.unwrap()).unwrap();
        assert_ne!(source, original);
        let result = commit_revision_native(
            &app,
            runtime.handle(),
            &CommitRevisionIntent {
                shelf_id: shelf_id.clone(),
                annotations: vec![],
                badge_counter: 1,
                active_tool: pixelgrab_contracts::AnnotationTool::Select,
                active_color: AnnotationColor::Red,
                active_stroke: AnnotationStroke::Medium,
                metadata: CacheEntryMetadata::default(),
                to_clipboard: false,
            },
        )
        .unwrap();
        assert_eq!(std::fs::read(result.png_path.unwrap()).unwrap(), source);
        assert_eq!(
            std::fs::read(app.cache().entry(&shelf_id).unwrap().png_path).unwrap(),
            original
        );
        let reopened = open_revision_context(
            &app,
            OpenRevisionIntent {
                shelf_id: result.shelf_id.unwrap(),
            },
        )
        .unwrap();
        assert!(reopened.revision.annotations.is_empty());
        assert_eq!(std::fs::read(reopened.png_path).unwrap(), source);
        app.cache().release_editor_lock(&reopened.shelf_id);
        app.session().cancel_session().unwrap();
    }

    #[test]
    fn unsupported_scene_edits_the_visible_flattened_image_without_losing_baked_annotations() {
        let (app, runtime, _root) = fixture();
        let capture = app
            .session()
            .request_capture(&CaptureRequest {
                format: CaptureFormat::SingleMonitor,
                monitor_id: Some("test".into()),
                region: None,
            })
            .unwrap();
        let annotation = Annotation::rectangle(
            AnnotationId(1),
            PhysicalPoint::new(5, 5),
            PhysicalSize::new(20, 20),
            AnnotationColor::Red,
            AnnotationStroke::Medium,
            0,
        );
        let first = commit_capture(
            &app,
            runtime.handle(),
            &CommitRequest {
                crop: capture.bounds,
                annotations: vec![annotation],
                to_shelf: true,
                to_clipboard: false,
                save_as: false,
            },
        )
        .unwrap();
        let shelf_id = first.shelf_id.unwrap();
        let flat_path = first.png_path.unwrap();
        let flat = std::fs::read(&flat_path).unwrap();
        let mut scene = app.cache().read_revision(&shelf_id).unwrap();
        scene.schema_version += 1;
        let sidecar = std::path::Path::new(&flat_path)
            .parent()
            .unwrap()
            .join("revision.json");
        std::fs::write(sidecar, serde_json::to_vec(&scene).unwrap()).unwrap();
        let context = open_revision_context(
            &app,
            OpenRevisionIntent {
                shelf_id: shelf_id.clone(),
            },
        )
        .unwrap();
        assert_eq!(context.loader_status, RevisionLoaderStatus::FlatFallback);
        assert_eq!(context.png_path, flat_path);
        assert!(context.revision.annotations.is_empty());
        let result = commit_revision_native(
            &app,
            runtime.handle(),
            &CommitRevisionIntent {
                shelf_id,
                annotations: vec![],
                badge_counter: 1,
                active_tool: AnnotationTool::Select,
                active_color: AnnotationColor::Red,
                active_stroke: AnnotationStroke::Medium,
                metadata: CacheEntryMetadata::default(),
                to_clipboard: false,
            },
        )
        .unwrap();
        assert_eq!(std::fs::read(result.png_path.unwrap()).unwrap(), flat);
    }

    #[test]
    fn live_corner_preference_update_repositions_dock_and_updates_timer_without_apply() {
        let (app, runtime, _root) = fixture();
        capture_native(
            &app,
            RequestCaptureIntent {
                intent: CaptureIntent::FullScreen,
                mode: pixelgrab_contracts::ipc::CaptureMode::Image,
            },
            runtime.handle(),
        )
        .unwrap();
        let prefs = ShelfPreferences {
            corner: ShelfCorner::TopLeft,
            margin_px: 10,
            auto_dismiss_enabled: false,
            ..ShelfPreferences::default()
        };
        update_shelf_preferences_native(
            &app,
            UpdateShelfPreferencesRequest {
                preferences: prefs.into(),
                commit: false,
            },
            runtime.handle(),
        );
        assert_eq!(app.preferences().current().corner, ShelfCorner::TopLeft);
        assert_eq!(app.shelf_queue().config().lifetime_ms, 0);
        let monitor = app.platform().monitor_layout().unwrap().monitors[0].clone();
        let mut snap = app.shelf_queue().snapshot(0);
        pixelgrab_contracts::shelf_preferences::fit_shelf_snapshot(
            &mut snap,
            &app.preferences().current(),
            &monitor,
        );
        let pos = snap.position.expect("dock position");
        assert_eq!(pos.x, monitor.work_area.origin.x + 10);
        assert_eq!(pos.y, monitor.work_area.origin.y + 10);
    }
}
