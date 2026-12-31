//! Tauri command handlers. Each command is a thin wrapper that translates
//! the WebView payload into the platform capture flow and returns the typed
//! result.

use std::sync::OnceLock;
use std::time::Instant;

use pixelgrab_contracts::{
    cache::CacheEntryMetadata,
    capture::{CaptureFormat, CaptureRequest},
    coordinate::{PhysicalBounds, PhysicalSize},
    ipc::{
        CachePolicyDto, CacheStatsResponse, CancelOutcome, CancelRevisionIntent,
        CancelRevisionResult, CaptureResponse, ClearCacheResponse, CommitRequest, CommitResponse,
        CommitRevisionIntent, CommitRevisionResult, DismissCacheEntryRequest,
        DismissCacheEntryResponse, HotkeyBindingsDto, HotkeyRegistryStatusDto, IpcResponse,
        OpenRevisionIntent, OpenRevisionResult, RequestCaptureIntent, RequestCommitIntent,
        SaveAsSource, SaveCaptureAsRequest, SaveCaptureAsResponse, SessionSnapshot, ShelfSnapshot,
        StartShelfDragIntent, StartShelfDragResult, UpdateCacheMetadataRequest,
        UpdateCachePolicyRequest, UpdateRevisionIntent, UpdateRevisionResult,
        UpdateShelfPreferencesRequest,
    },
    revision::{RevisionContext, RevisionLoaderStatus, RevisionMetadata, REVISION_SCHEMA_VERSION},
    shelf_queue::{
        CopyShelfCardRequest, CopyShelfCardResponse, SaveShelfCardAsRequest,
        SaveShelfCardAsResponse, ShelfQueueSnapshot,
    },
    CaptureDiagnostics, ExportVideoIntent, ExportVideoResult, MediaKind, MonitorDescriptor,
    MonitorLayout, OpenPinRequest, PinAction, PinActionOutcome, PinCommand, PinId, PinViewModel,
    PlatformError, PlatformErrorKind, PlatformResult, RecordingStatus, ShelfId, ShelfPreferences,
    StartRecordingRequest, VideoEdit, VideoExportDestination, VideoExportProgress,
};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use crate::video_export::VideoExport;
use crate::PixelGrabApp;

use super::super::hotkey::{status_to_dto, HotkeyConflict};

type AppState<'a> = State<'a, PixelGrabApp>;

/// Monotonic epoch used by the shelf queue timer. Captured lazily on
/// first use so the queue's `added_at_elapsed_ms` and
/// `deadline_at_elapsed_ms` fields are relative to a stable point in
/// the process lifetime rather than the wall-clock — a user
/// NTP-syncing their clock mid-session must not be able to reset a
/// card's countdown.
fn monotonic_epoch() -> &'static Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now)
}

/// Current monotonic millis since process start (relative to
/// [`monotonic_epoch`]). The shelf queue engine treats this as the
/// authoritative "now" so timers cannot be defeated by clock changes.
pub fn now_ms() -> i64 {
    monotonic_epoch().elapsed().as_millis() as i64
}

/// Resolve the shelf position for the queue's current visible card
/// count. Uses the user preferences to pick the corner, monitor,
/// margin, and visible-card count; falls back to the primary monitor
/// (and the default placement) when the named monitor is missing.
/// Returns an error only when no monitor is available at all.
/// Reserved `target_monitor_id` that anchors the shelf to whichever
/// monitor currently contains the pointer (issue #63).
pub const CURSOR_MONITOR_ID: &str = "cursor";

/// Resolve the monitor the shelf should anchor to. Honours the user's
/// `target_monitor_id` when the named monitor is present; the reserved
/// id `"cursor"` resolves to the monitor containing the pointer at
/// resolution time. Otherwise falls back to the primary monitor (or
/// the first one when no monitor claims primary). The preference is
/// intentionally NOT cleared on a miss — the user's selection survives
/// a temporary disconnect (cable unplugged) and is re-applied when the
/// monitor reappears.
pub fn resolve_preferred_monitor<'a>(
    prefs: &ShelfPreferences,
    layout: &'a MonitorLayout,
    cursor_position: Option<pixelgrab_contracts::PhysicalPoint>,
) -> Option<&'a MonitorDescriptor> {
    if let Some(id) = prefs.target_monitor_id.as_ref() {
        if id == CURSOR_MONITOR_ID {
            if let Some(position) = cursor_position {
                if let Some(m) = layout.monitor_containing(position) {
                    return Some(m);
                }
            }
        } else if let Some(m) = layout.monitors.iter().find(|m| m.id == *id) {
            return Some(m);
        }
    }
    layout
        .monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| layout.monitors.first())
}

/// Emit the shelf-queue-updated event with the latest snapshot. The
/// frontend listener is idempotent and re-renders the queue from the
/// payload alone.
fn emit_shelf_queue_updated<R: tauri::Runtime>(
    handle: &AppHandle<R>,
    snapshot: ShelfQueueSnapshot,
) {
    let _ = handle.emit("pixelgrab://shelf-queue-updated", &snapshot);
}

/// Keep the native shelf window's bounds in lockstep with the queue event.
/// The webview can render a new card count, but its native outer window must
/// also be resized and moved or cards are clipped / left at the old anchor.
pub(crate) fn sync_shelf_window<R: tauri::Runtime>(
    handle: &AppHandle<R>,
    snapshot: &ShelfQueueSnapshot,
) {
    if snapshot.is_empty() {
        if let Err(err) = crate::shelf::hide_card(handle) {
            log::warn!("shelf hide failed: {err}");
        }
    } else if let Some(position) = snapshot.position.as_ref() {
        if let Err(err) = crate::shelf::show_queue(handle, position) {
            log::warn!("shelf reposition failed: {err}");
        }
    }
}

/// Build a snapshot with the position field populated. Used by every
/// event-emit path so the frontend never has to compute window
/// geometry itself. The mutation-only `with_position` variant is
/// kept as a thin alias for the few call sites that already hold a
/// snapshot they want to decorate.
pub(crate) fn snapshot_with_position(app: &PixelGrabApp) -> ShelfQueueSnapshot {
    with_position(app.shelf_queue().snapshot(now_ms()), app)
}

/// Shared tail of every "queue snapshot + resolved window position"
/// path (IPC, background ticker, display watcher). Resolves the
/// preferred monitor — honouring cursor targeting — against the live
/// layout and stamps the computed [`pixelgrab_contracts::ShelfPosition`]
/// onto the snapshot. Kept in exactly one place so a change to the
/// placement policy cannot drift between the three emitters.
pub(crate) fn snapshot_with_resolved_position(
    queue: &crate::shelf::queue::ShelfQueueEngine,
    prefs: &ShelfPreferences,
    platform: &dyn crate::platform::PixelGrabPlatform,
) -> ShelfQueueSnapshot {
    let mut snap = queue.snapshot(now_ms());
    if let Ok(layout) = platform.monitor_layout() {
        if let Some(monitor) = resolve_preferred_monitor(prefs, &layout, platform.cursor_position())
        {
            pixelgrab_contracts::shelf_preferences::fit_shelf_snapshot(&mut snap, prefs, monitor);
        }
    }
    snap
}

/// Start recording a normalized single-monitor region. The overlay supplies
/// the candidate physical bounds; the backend owns even-dimension snapping,
/// staging, single-active enforcement, and platform capture startup.
///
/// The command is `async` because it builds the recording HUD window:
/// building a webview inside a synchronous command deadlocks WebView2 on
/// Windows. The async macro needs a `Result` return when inputs borrow,
/// so the response is always the `Ok` variant.
#[tauri::command]
pub async fn start_region_recording(
    app: AppState<'_>,
    handle: AppHandle,
    payload: StartRecordingRequest,
) -> Result<IpcResponse<RecordingStatus>, PlatformError> {
    Ok(IpcResponse::from_result(
        start_region_recording_native(&app, payload, &handle).await,
    ))
}

/// Hide the overlay, start the recording, and show its HUD.
///
/// The overlay is hidden before the native recorder starts, so the
/// selection surface never appears inside the recording it produces. The
/// recording claims the overlay's `Selecting` session; if it cannot start,
/// the selection session is dismissed so the next capture can run.
pub async fn start_region_recording_native<R: Runtime>(
    app: &PixelGrabApp,
    payload: StartRecordingRequest,
    handle: &AppHandle<R>,
) -> PlatformResult<RecordingStatus> {
    let _ = crate::overlay::hide(handle);
    let status = match app.recording().start(payload.region, &payload.monitor_id) {
        Ok(status) => status,
        Err(err) => {
            if app.session().current_state() == pixelgrab_contracts::SessionState::Selecting {
                let _ = app.session().cancel_session();
            }
            return Err(err);
        }
    };
    if let Ok(layout) = app.platform().monitor_layout() {
        if let Err(err) = crate::recording::hud::show(handle, &status, &layout) {
            log::warn!("recording hud unavailable: {err}");
        }
    }
    let _ = handle.emit("pixelgrab://recording-started", &status);
    Ok(status)
}

/// Current monitor layout. The overlay needs the monitor ids to start a
/// recording against the display the user selected on.
#[tauri::command]
pub fn get_monitor_layout(app: AppState<'_>) -> IpcResponse<MonitorLayout> {
    IpcResponse::from_result(app.platform().monitor_layout())
}

/// Pause the active recording.
#[tauri::command]
pub fn pause_region_recording(
    app: AppState<'_>,
    handle: AppHandle,
) -> IpcResponse<RecordingStatus> {
    let result = app.recording().pause();
    if let Ok(status) = &result {
        let _ = handle.emit("pixelgrab://recording-state", status);
    }
    IpcResponse::from_result(result)
}

/// Resume the active recording.
#[tauri::command]
pub fn resume_region_recording(
    app: AppState<'_>,
    handle: AppHandle,
) -> IpcResponse<RecordingStatus> {
    let result = app.recording().resume();
    if let Ok(status) = &result {
        let _ = handle.emit("pixelgrab://recording-state", status);
    }
    IpcResponse::from_result(result)
}

/// Return the active recording snapshot, or `None` when idle.
#[tauri::command]
pub fn get_region_recording_status(app: AppState<'_>) -> IpcResponse<Option<RecordingStatus>> {
    IpcResponse::Ok {
        data: app.recording().status(),
    }
}

/// Cancel the active recording and discard partial staged media.
#[tauri::command]
pub fn cancel_region_recording(app: AppState<'_>, handle: AppHandle) -> IpcResponse<()> {
    let result = app.recording().cancel();
    crate::recording::hud::hide(&handle);
    let _ = handle.emit("pixelgrab://recording-cancelled", ());
    IpcResponse::from_result(result)
}

/// Stop the active recording, finalize the MP4, publish a video shelf card,
/// and remove recording staging.
#[tauri::command]
pub fn stop_region_recording(
    app: AppState<'_>,
    handle: AppHandle,
) -> IpcResponse<pixelgrab_contracts::CacheEntry> {
    let result = app.recording().stop();
    if result.is_ok() {
        crate::recording::hud::hide(&handle);
    }
    let _ = handle.emit("pixelgrab://recording-stopped", ());
    if let Ok(entry) = &result {
        app.shelf_queue().add(entry.clone(), now_ms());
        let snapshot = snapshot_with_position(&app);
        sync_shelf_window(&handle, &snapshot);
        emit_shelf_queue_updated(&handle, snapshot);
    }
    IpcResponse::from_result(result)
}

/// Begin a capture from the tray or shortcut. The orchestrator refuses the
/// call when the session is already busy; an overlapping capture request
/// cannot replace or corrupt the in-flight session.
///
/// `intent.region` captures the full virtual desktop (the overlay shows
/// the user a freeze frame over the whole desktop and asks them to drag a
/// region). `intent.full_screen` resolves the target monitor (primary by
/// default, or the monitor under the pointer when the platform provides
/// cursor coordinates) and captures that monitor at native resolution.
///
/// The overlay reveal contract (issue #60) is collapsed into the single
/// `show_over_virtual_desktop` seam: positioning, showing, and the
/// `Ready -> Selecting` transition happen here so the frontend's
/// `OverlayApp.svelte` only has to render the freeze frame.
#[tauri::command]
pub fn request_capture(
    app: AppState<'_>,
    payload: RequestCaptureIntent,
    handle: AppHandle,
) -> IpcResponse<CaptureResponse> {
    let result = capture_native(&app, payload, &handle);
    if result.is_err() && !app.session().current_state().is_recording() {
        if let Err(err) = crate::companion::reveal(&handle) {
            log::warn!("companion reveal after a failed capture failed: {err}");
        }
    }
    IpcResponse::from_result(result)
}

/// Own capture, reveal, and immediate full-screen delivery in one native operation.
pub fn capture_native<R: Runtime>(
    app: &PixelGrabApp,
    payload: RequestCaptureIntent,
    handle: &AppHandle<R>,
) -> PlatformResult<CaptureResponse> {
    crate::recording::reject_while_recording(&app.session(), handle)?;
    if app.session().current_state().is_busy()
        && app.session().current_state() != pixelgrab_contracts::SessionState::Ready
    {
        return Err(PlatformError::new(
            PlatformErrorKind::InvalidSessionState,
            "Finish the current screenshot before taking another.",
        ));
    }
    if payload.mode == pixelgrab_contracts::ipc::CaptureMode::Video
        && payload.intent == pixelgrab_contracts::ipc::CaptureIntent::FullScreen
    {
        return Err(PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            "a recording needs a region; full-screen capture produces a still image",
        ));
    }
    let request = match resolve_capture_request(app, payload.intent) {
        Ok(req) => req,
        Err(err) => {
            return Err(err);
        }
    };
    if matches!(
        app.session().current_state(),
        pixelgrab_contracts::session::SessionState::Ready
    ) {
        log::info!("request_capture: recovering from stuck Ready state");
        app.session().reset();
    }
    if let Some(window) = handle.get_webview_window("main") {
        let _ = window.hide();
    }
    let _ = crate::shelf::hide_card(handle);
    let started_at = now_ms();
    let result = app.session().request_capture(&request);
    let capture = match result {
        Ok(capture) => capture,
        Err(err) => {
            let diag = CaptureDiagnostics::started(
                "<rejected>",
                monitor_id_for_format(request.format),
                pixelgrab_contracts::PhysicalBounds::EMPTY,
                started_at,
            )
            .completed(now_ms())
            .failed(format!("{:?}", err.kind));
            app.session().store_diagnostics(diag);
            if let Some(tray) = handle.try_state::<crate::tray::TrayState>() {
                tray.show_capture_error();
            }
            sync_shelf_window(handle, &snapshot_with_position(app));
            return Err(err);
        }
    };
    let monitor_id = monitor_id_for(&capture);
    app.session().store_diagnostics(
        CaptureDiagnostics::started(&capture.capture_id, &monitor_id, capture.bounds, started_at)
            .completed(capture.captured_at_ms),
    );
    if matches!(
        payload.intent,
        pixelgrab_contracts::ipc::CaptureIntent::FullScreen
    ) {
        if let Err(err) = commit_capture(
            app,
            handle,
            &CommitRequest {
                crop: capture.bounds,
                annotations: Vec::new(),
                to_shelf: true,
                to_clipboard: true,
                save_as: false,
            },
        ) {
            if let Some(diag) = app.session().last_diagnostics() {
                app.session()
                    .store_diagnostics(diag.failed(format!("{:?}", err.kind)));
            }
            if let Some(tray) = handle.try_state::<crate::tray::TrayState>() {
                tray.show_capture_error();
            }
            return Err(err);
        }
        return Ok(CaptureResponse {
            capture: capture.into(),
            diagnostics: app.session().last_diagnostics(),
        });
    }
    let reveal = match capture.format {
        CaptureFormat::VirtualDesktop => {
            if let Ok(layout) = app.platform().monitor_layout() {
                crate::overlay::show_over_virtual_desktop(handle, &layout, &app.session()).or_else(
                    |_| crate::overlay::show_over_bounds(handle, &capture.bounds, &app.session()),
                )
            } else {
                crate::overlay::show_over_bounds(handle, &capture.bounds, &app.session())
            }
        }
        CaptureFormat::SingleMonitor | CaptureFormat::PhysicalRegion => {
            crate::overlay::show_over_bounds(handle, &capture.bounds, &app.session())
        }
    };
    if let Err(err) = reveal {
        let _ = crate::overlay::hide(handle);
        let _ = app.session().cancel_session();
        sync_shelf_window(handle, &snapshot_with_position(app));
        if let Some(diag) = app.session().last_diagnostics() {
            app.session()
                .store_diagnostics(diag.failed(format!("{:?}", err.kind)));
        }
        if let Some(tray) = handle.try_state::<crate::tray::TrayState>() {
            tray.show_capture_error();
        }
        return Err(err);
    }
    let response = CaptureResponse {
        capture: pixelgrab_contracts::ipc::CaptureResolutionDto::with_mode(capture, payload.mode),
        diagnostics: app.session().last_diagnostics(),
    };
    let _ = handle.emit("pixelgrab://capture-ready", &response);
    Ok(response)
}

/// Resolve the IPC intent into a concrete `CaptureRequest`. The
/// `Region` intent captures the full virtual desktop so the overlay can
/// show a freeze frame covering every monitor. The `FullScreen` intent
/// resolves the target monitor using the platform's monitor layout and
/// issues a `SingleMonitor` capture at the monitor's native resolution.
fn resolve_capture_request(
    app: &PixelGrabApp,
    intent: pixelgrab_contracts::ipc::CaptureIntent,
) -> Result<CaptureRequest, pixelgrab_contracts::PlatformError> {
    use pixelgrab_contracts::PlatformError;
    use pixelgrab_contracts::PlatformErrorKind;
    match intent {
        pixelgrab_contracts::ipc::CaptureIntent::Region => Ok(CaptureRequest {
            format: CaptureFormat::VirtualDesktop,
            monitor_id: None,
            region: None,
        }),
        pixelgrab_contracts::ipc::CaptureIntent::FullScreen => {
            let layout = app.platform().monitor_layout()?;
            let monitor = app
                .platform()
                .cursor_position()
                .and_then(|position| layout.monitor_containing(position))
                .or_else(|| layout.monitors.iter().find(|m| m.is_primary))
                .or_else(|| layout.monitors.first())
                .ok_or_else(|| {
                    PlatformError::new(
                        PlatformErrorKind::MonitorQueryFailed,
                        "no monitor available for full-screen capture",
                    )
                })?;
            Ok(CaptureRequest {
                format: CaptureFormat::SingleMonitor,
                monitor_id: Some(monitor.id.clone()),
                region: None,
            })
        }
    }
}

/// Map a `CaptureFormat` to the diagnostics monitor id used by the
/// `CaptureDiagnostics` record. The capture pipeline tracks this label
/// even for stitched captures so the telemetry stream can group
/// captures by intent.
fn monitor_id_for_format(format: CaptureFormat) -> &'static str {
    match format {
        CaptureFormat::VirtualDesktop => "virtual-desktop",
        CaptureFormat::SingleMonitor => "single-monitor",
        CaptureFormat::PhysicalRegion => "physical-region",
    }
}

/// Cancel the active session. Honours the staged Escape behaviour.
#[tauri::command]
pub fn request_cancel(app: AppState<'_>, handle: AppHandle) -> IpcResponse<CancelOutcome> {
    let action = match app.session().handle_escape() {
        Ok(action) => action,
        Err(err) => return IpcResponse::from_result(Err(err)),
    };
    let outcome = match action {
        crate::session::state::EscapeAction::SelectionCleared => CancelOutcome {
            action: "selection_cleared".into(),
            snapshot: app.session().snapshot(),
        },
        crate::session::state::EscapeAction::SessionCancelled => {
            if let Err(err) = crate::overlay::hide(&handle) {
                log::warn!("overlay hide after cancellation failed: {err}");
            }
            sync_shelf_window(&handle, &snapshot_with_position(&app));
            CancelOutcome {
                action: "session_cancelled".into(),
                snapshot: app.session().snapshot(),
            }
        }
        crate::session::state::EscapeAction::NoOp => CancelOutcome {
            action: "noop".into(),
            snapshot: app.session().snapshot(),
        },
    };
    IpcResponse::from_result(Ok(outcome))
}

/// Open a shelf entry for non-destructive editing. Acquires the
/// `Editor` lock on the source entry, reads the `revision.json`
/// sidecar, and returns the restored editor scene. Falls back to
/// the flattened PNG + empty scene when the sidecar is missing,
/// unparseable, or carries an unsupported version — the
/// "Unsupported or missing metadata degrades safely to
/// flattened-image editing" acceptance criterion.
#[tauri::command]
pub fn open_revision(
    app: AppState<'_>,
    payload: OpenRevisionIntent,
    handle: AppHandle,
) -> IpcResponse<OpenRevisionResult> {
    IpcResponse::from_result(
        open_revision_native(&app, payload, &handle).map(|context| OpenRevisionResult { context }),
    )
}

/// Restore an editor scene, reveal its native window, and deliver it directly.
/// A missing window or failed reveal rolls back the editor lock and session.
pub fn open_revision_native<R: Runtime>(
    app: &PixelGrabApp,
    payload: OpenRevisionIntent,
    handle: &AppHandle<R>,
) -> PlatformResult<RevisionContext> {
    crate::recording::reject_while_recording(&app.session(), handle)?;
    if let Some(active) = active_revision_context(app)? {
        present_editor(handle, &active)?;
        if active.shelf_id == payload.shelf_id {
            return Ok(active);
        }
        return Err(PlatformError::new(
            PlatformErrorKind::InvalidSessionState,
            "Finish or close the capture already open in the editor first.",
        ));
    }
    let context = open_revision_context(app, payload)?;
    if let Err(err) = present_editor(handle, &context) {
        let _ = cancel_revision_native(app, &context.shelf_id);
        return Err(err);
    }
    Ok(context)
}

fn present_editor<R: Runtime>(
    handle: &AppHandle<R>,
    context: &RevisionContext,
) -> PlatformResult<()> {
    crate::companion::reveal(handle)?;
    handle
        .emit("pixelgrab://revision-opened", context)
        .map_err(|_| PlatformError::new(PlatformErrorKind::Io, "editor_scene_delivery_failed"))
}

#[tauri::command]
pub fn get_active_revision(handle: AppHandle) -> IpcResponse<Option<RevisionContext>> {
    active_revision_for_handle(&handle)
}

pub fn active_revision_for_handle<R: Runtime>(
    handle: &AppHandle<R>,
) -> IpcResponse<Option<RevisionContext>> {
    match handle.try_state::<PixelGrabApp>() {
        Some(app) => IpcResponse::from_result(active_revision_context(&app)),
        None => IpcResponse::Ok { data: None },
    }
}

pub fn active_revision_context(app: &PixelGrabApp) -> PlatformResult<Option<RevisionContext>> {
    if app.session().current_state() != pixelgrab_contracts::SessionState::Reopening {
        return Ok(None);
    }
    let Some(shelf_id) = app.cache().editing_shelf_id() else {
        let _ = app.session().cancel_session();
        return Ok(None);
    };
    match load_revision_context(app, &shelf_id) {
        Ok(context) => Ok(Some(context)),
        Err(err) => {
            log::warn!("active revision could not be restored: {err}");
            app.cache().release_editor_lock(&shelf_id);
            let _ = app.session().cancel_session();
            Ok(None)
        }
    }
}

/// Acquire the editor session and restore the immutable source and scene.
pub fn open_revision_context(
    app: &PixelGrabApp,
    payload: OpenRevisionIntent,
) -> PlatformResult<RevisionContext> {
    app.session().request_reopen()?;
    load_revision_context(app, &payload.shelf_id).inspect_err(|_| {
        let _ = app.session().cancel_session();
    })
}

fn load_revision_context(app: &PixelGrabApp, shelf_id: &str) -> PlatformResult<RevisionContext> {
    let (entry, revision) = app.cache().acquire_editor_lock(shelf_id)?;
    if entry.media_kind == MediaKind::Video {
        return load_video_revision_context(app, &entry, revision).inspect_err(|_| {
            app.cache().release_editor_lock(shelf_id);
        });
    }
    let source_path = app.cache().revision_source(shelf_id).filter(|_| {
        revision
            .as_ref()
            .is_some_and(|scene| scene.schema_version == REVISION_SCHEMA_VERSION)
    });
    let (revision, loader_status) = match revision {
        Some(r) if r.schema_version == REVISION_SCHEMA_VERSION && source_path.is_some() => {
            (r, RevisionLoaderStatus::Full)
        }
        previous => {
            let mut fallback = RevisionMetadata::empty(
                entry.shelf_id.clone(),
                entry.capture_id.clone(),
                entry.bounds,
                entry.size,
            );
            fallback.metadata = previous
                .map(|r| r.metadata)
                .unwrap_or_else(|| entry.metadata.clone());
            (fallback, RevisionLoaderStatus::FlatFallback)
        }
    };
    let locks = app.cache().locks().owners_of(&entry.shelf_id);
    let context = RevisionContext {
        shelf_id: entry.shelf_id.clone(),
        capture_id: entry.capture_id.clone(),
        png_path: source_path.unwrap_or_else(|| entry.png_path.clone()),
        revision,
        locks,
        video: None,
        loader_status,
    };
    Ok(context)
}

fn load_video_revision_context(
    app: &PixelGrabApp,
    entry: &pixelgrab_contracts::CacheEntry,
    revision: Option<RevisionMetadata>,
) -> PlatformResult<RevisionContext> {
    let source = app
        .cache()
        .video_revision_source(&entry.shelf_id)
        .filter(|source| std::path::Path::new(&source.media_path).is_file())
        .ok_or_else(|| PlatformError::new(PlatformErrorKind::Io, "video_source_missing"))?;
    let previous = revision.filter(|scene| {
        scene
            .video
            .as_ref()
            .is_some_and(|edit| edit.duration_ms == source.duration_ms)
    });
    let rendered_from_lost_source =
        previous.is_none() && app.cache().has_video_source_asset(&entry.shelf_id);
    let revision = previous.unwrap_or_else(|| {
        let mut scene = RevisionMetadata::empty(
            entry.shelf_id.clone(),
            entry.capture_id.clone(),
            entry.bounds,
            entry.size,
        );
        scene.metadata = entry.metadata.clone();
        scene.video = Some(VideoEdit::whole(source.duration_ms));
        scene
    });
    Ok(RevisionContext {
        shelf_id: entry.shelf_id.clone(),
        capture_id: entry.capture_id.clone(),
        png_path: entry.png_path.clone(),
        revision,
        locks: app.cache().locks().owners_of(&entry.shelf_id),
        video: Some(source),
        loader_status: if rendered_from_lost_source {
            RevisionLoaderStatus::FlatFallback
        } else {
            RevisionLoaderStatus::Full
        },
    })
}

#[tauri::command]
pub async fn export_video_revision(
    app: AppState<'_>,
    payload: ExportVideoIntent,
    handle: AppHandle,
    window: tauri::WebviewWindow,
) -> Result<IpcResponse<ExportVideoResult>, PlatformError> {
    let target = if payload.destination == VideoExportDestination::File {
        match choose_save_target(
            handle.clone(),
            window,
            "edited-recording.mp4".to_string(),
            MediaKind::Video,
        )
        .await
        {
            Ok(Some(target)) => Some(target),
            Ok(None) => return Ok(IpcResponse::from_result(Ok(ExportVideoResult::Cancelled))),
            Err(err) => return Ok(IpcResponse::from_result(Err(err))),
        }
    } else {
        None
    };
    let exporter = app.video_export();
    let recovery = exporter.clone();
    let shelf_id = payload.shelf_id.clone();
    let progress_handle = handle.clone();
    let accepted = match exporter.accept(payload) {
        Ok(accepted) => accepted,
        Err(err) => return Ok(IpcResponse::from_result(Err(err))),
    };
    let result = tauri::async_runtime::spawn_blocking(move || {
        exporter.run(accepted, target.as_deref(), &mut |percent| {
            let _ = progress_handle.emit(
                "pixelgrab://video-export-progress",
                VideoExportProgress {
                    shelf_id: shelf_id.clone(),
                    percent,
                },
            );
        })
    })
    .await
    .unwrap_or_else(|_| {
        recovery.recover_after_panic();
        Err(PlatformError::new(
            PlatformErrorKind::Internal,
            "video_export_worker_failed",
        ))
    });
    Ok(IpcResponse::from_result(
        result.map(|export| publish_video_export(&app, &handle, export)),
    ))
}

pub fn publish_video_export<R: Runtime>(
    app: &PixelGrabApp,
    handle: &AppHandle<R>,
    export: VideoExport,
) -> ExportVideoResult {
    let entry = match export {
        VideoExport::Committed(entry) => *entry,
        VideoExport::Saved(path) => {
            return ExportVideoResult::Saved {
                path: path.to_string_lossy().to_string(),
            }
        }
        VideoExport::Cancelled => return ExportVideoResult::Cancelled,
    };
    let outcome = pixelgrab_contracts::CommitOutcome {
        capture_id: entry.capture_id.clone(),
        shelf_id: Some(entry.shelf_id.clone()),
        png_path: Some(entry.png_path.clone()),
        png_bytes: std::fs::metadata(&entry.png_path).map_or(0, |file| file.len()),
        size_bytes: entry.size_bytes,
        created_at_ms: entry.created_at_ms,
    };
    app.shelf_queue().add(entry, now_ms());
    if let Some(window) = handle.get_webview_window("main") {
        let _ = window.hide();
    }
    let snapshot = snapshot_with_position(app);
    sync_shelf_window(handle, &snapshot);
    emit_shelf_queue_updated(handle, snapshot);
    ExportVideoResult::Committed { outcome }
}

#[tauri::command]
pub fn cancel_video_export(app: AppState<'_>) -> IpcResponse<()> {
    app.video_export().cancel();
    IpcResponse::from_result(Ok(()))
}

/// Persist the in-progress editor scene to the source entry's
/// `revision.json` without committing. Used by the frontend's
/// debounced handler so the user can resume work on a subsequent
/// reopen without having to commit first.
#[tauri::command]
pub fn update_revision(
    app: AppState<'_>,
    payload: UpdateRevisionIntent,
) -> IpcResponse<UpdateRevisionResult> {
    if !app.cache().has_editor_lock(&payload.shelf_id) {
        return IpcResponse::from_result(Err(PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            "revision_no_active_session",
        )));
    }
    let result = app
        .cache()
        .write_revision(&payload.shelf_id, &payload.revision);
    IpcResponse::from_result(match result {
        Ok(revision) => Ok(UpdateRevisionResult { revision }),
        Err(err) => Err(err),
    })
}

/// Commit the editor scene as a revised capture. Routes through the
/// existing two-phase commit pipeline with a fresh `capture_id`
/// (the source entry retains its original identity). Releases the
/// editor lock on success and rolls back to `Idle` on failure.
///
/// The source entry's assets are untouched on every outcome:
/// - On success, `Cache::commit` writes a brand-new entry dir; the
///   source entry's PNG + metadata remain byte-for-byte identical.
/// - On failure, the partial new entry is reaped by the existing
///   two-phase commit invariant.
#[tauri::command]
pub fn commit_revision(
    app: AppState<'_>,
    payload: CommitRevisionIntent,
    handle: AppHandle,
) -> IpcResponse<CommitRevisionResult> {
    IpcResponse::from_result(
        commit_revision_native(&app, &handle, &payload)
            .map(|outcome| CommitRevisionResult { outcome }),
    )
}

/// Read the immutable pixels used by both revision commit and Save As.
fn revision_source_pixels(
    app: &PixelGrabApp,
    shelf_id: &str,
) -> PlatformResult<(Vec<u8>, pixelgrab_contracts::PhysicalSize)> {
    if !app.cache().has_editor_lock(shelf_id) {
        return Err(PlatformError::new(
            PlatformErrorKind::InvalidSessionState,
            "revision_no_active_session",
        ));
    }
    let source_entry = app.cache().entry(shelf_id).ok_or_else(|| {
        PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            format!("unknown shelf id: {}", shelf_id),
        )
    })?;
    if source_entry.media_kind == MediaKind::Video {
        return Err(PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            "revision_source_is_a_video",
        ));
    }
    let source_path = app
        .cache()
        .revision_source(shelf_id)
        .filter(|_| {
            app.cache()
                .read_revision(shelf_id)
                .is_some_and(|scene| scene.schema_version == REVISION_SCHEMA_VERSION)
        })
        .unwrap_or_else(|| source_entry.png_path.clone());
    let png_bytes = std::fs::read(&source_path).map_err(|_err| {
        PlatformError::new(PlatformErrorKind::Io, "revision_read_source_png_failed")
    })?;
    let (source_rgba, size) = decode_png_to_rgba(&png_bytes, source_entry.size)?;
    Ok((source_rgba, size))
}

/// Commit an editor session and restore its retryable state after a failed delivery.
pub fn commit_revision_native<R: Runtime>(
    app: &PixelGrabApp,
    handle: &AppHandle<R>,
    payload: &CommitRevisionIntent,
) -> PlatformResult<pixelgrab_contracts::CommitOutcome> {
    let outcome = match commit_revision_inner(app, handle, payload) {
        Ok(outcome) => outcome,
        Err(err) => {
            if app.session().current_state() == pixelgrab_contracts::SessionState::Idle
                && app.cache().has_editor_lock(&payload.shelf_id)
            {
                let _ = app.session().request_reopen();
            }
            return Err(err);
        }
    };
    if let Some(window) = handle.get_webview_window("main") {
        let _ = window.hide();
    }
    sync_shelf_window(handle, &snapshot_with_position(app));
    Ok(outcome)
}

/// Commit body: extractable so the session-state invariants are
/// testable without a full Tauri runtime. Mirrors the regular
/// `commit()` helper's pattern — every side effect runs inside a
/// closure so `session.finish_revision()` runs exactly once.
fn commit_revision_inner<R: Runtime>(
    app: &PixelGrabApp,
    handle: &AppHandle<R>,
    payload: &CommitRevisionIntent,
) -> PlatformResult<pixelgrab_contracts::CommitOutcome> {
    use crate::cache::CacheCommitRequest;
    if !app.cache().has_editor_lock(&payload.shelf_id) {
        return Err(PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            "revision_no_active_session",
        ));
    }
    let source_entry = app.cache().entry(&payload.shelf_id).ok_or_else(|| {
        PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            "revision_source_unavailable",
        )
    })?;
    let (source_rgba, size) = revision_source_pixels(app, &payload.shelf_id)?;
    let expected_len = (size.width as usize) * (size.height as usize) * 4;
    if source_rgba.len() != expected_len {
        return Err(PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            format!(
                "revision source PNG decode: {} bytes for {}x{}, expected {}",
                source_rgba.len(),
                size.width,
                size.height,
                expected_len
            ),
        ));
    }
    let flat = pixelgrab_contracts::flatten_annotations(&source_rgba, size, &payload.annotations);
    app.session().request_revision_commit()?;
    let commit_result: Result<pixelgrab_contracts::CommitOutcome, PlatformError> = (|| {
        if payload.to_clipboard {
            let source_capture_id = source_entry.capture_id.clone();
            app.platform()
                .publish_clipboard(&source_capture_id, &flat, size)?;
        }
        let primary_monitor_id =
            crate::cache::Cache::primary_monitor_id(&app.platform().monitor_layout()?)?;
        let mut revision =
            RevisionMetadata::empty(String::new(), String::new(), source_entry.bounds, size);
        revision.annotations = payload.annotations.clone();
        revision.badge_counter = payload.badge_counter;
        revision.active_tool = payload.active_tool;
        revision.active_color = payload.active_color;
        revision.active_stroke = payload.active_stroke;
        let commit = app.cache().commit_editable(
            CacheCommitRequest {
                bounds: source_entry.bounds,
                size,
                rgba: flat.clone(),
                metadata: payload.metadata.clone(),
                monitor_id: primary_monitor_id.clone(),
            },
            source_rgba.clone(),
            revision,
        );
        let commit = match commit {
            Ok(c) => c,
            Err(err) => {
                log::warn!("commit_revision: cache commit failed: {err}");
                return Err(err);
            }
        };
        let outcome = pixelgrab_contracts::CommitOutcome {
            capture_id: commit.entry.capture_id.clone(),
            shelf_id: Some(commit.entry.shelf_id.clone()),
            png_path: Some(commit.entry.png_path.clone()),
            png_bytes: commit.png_bytes,
            size_bytes: commit.entry.size_bytes,
            created_at_ms: commit.entry.created_at_ms,
        };
        app.shelf_queue().add(commit.entry.clone(), now_ms());
        let snapshot = snapshot_with_position(app);
        if let Some(position) = snapshot.position.as_ref() {
            if let Err(err) = crate::shelf::show_queue(handle, position) {
                log::warn!("shelf window show failed: {err}");
            }
        }
        emit_shelf_queue_updated(handle, snapshot);
        app.cache().release_editor_lock(&payload.shelf_id);
        Ok(outcome)
    })();
    if let Err(err) = app.session().finish_revision() {
        log::warn!("commit_revision: session.finish_revision failed: {err}");
    }
    commit_result
}

/// Decode PNG bytes into an RGBA buffer. Uses the `png` crate so
/// the path is portable across the synthetic and Windows
/// adapters. The decoded length is validated against the
/// declared size — the source entry's `size` is the single
/// source of truth.
fn decode_png_to_rgba(
    bytes: &[u8],
    declared: PhysicalSize,
) -> PlatformResult<(Vec<u8>, PhysicalSize)> {
    let decoder = png::Decoder::new(bytes);
    let mut reader = decoder.read_info().map_err(|_e| {
        PlatformError::new(PlatformErrorKind::Io, "revision_png_decode_header_failed")
    })?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|_e| {
        PlatformError::new(PlatformErrorKind::Io, "revision_png_decode_frame_failed")
    })?;
    let bytes = &buf[..info.buffer_size()];
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return Err(PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            "revision_png_decode_unsupported_color_type",
        ));
    }
    let size = PhysicalSize::new(info.width, info.height);
    if size != declared {
        return Err(PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            "revision_png_decode_size_mismatch",
        ));
    }
    Ok((bytes.to_vec(), size))
}

/// Cancel a reopen session. Releases the editor lock on the
/// source entry and resets the session to `Idle`. The source
/// entry's assets remain untouched.
#[tauri::command]
pub fn cancel_revision(
    app: AppState<'_>,
    payload: CancelRevisionIntent,
    handle: AppHandle,
) -> IpcResponse<CancelRevisionResult> {
    let result = cancel_revision_native(&app, &payload.shelf_id);
    if result.is_ok() {
        if let Some(window) = handle.get_webview_window("main") {
            let _ = window.hide();
        }
        sync_shelf_window(&handle, &snapshot_with_position(&app));
    }
    IpcResponse::from_result(result)
}

/// Close an editor session without changing any source assets.
pub fn cancel_revision_native(
    app: &PixelGrabApp,
    shelf_id: &str,
) -> PlatformResult<CancelRevisionResult> {
    if app.session().current_state() == pixelgrab_contracts::SessionState::RevisionCommitting {
        return Err(PlatformError::new(
            PlatformErrorKind::InvalidSessionState,
            "revision_export_in_progress",
        ));
    }
    let result = if app.cache().has_editor_lock(shelf_id) {
        app.cache().release_editor_lock(shelf_id);
        app.session().cancel_session()?;
        CancelRevisionResult {
            cancelled: true,
            reason: "cancelled".to_string(),
        }
    } else {
        CancelRevisionResult {
            cancelled: false,
            reason: "no_active_revision".to_string(),
        }
    };
    Ok(result)
}

/// Commit the current selection. Returns the commit outcome. The flattened
/// crop is the single source from which both the on-disk PNG (via the
/// cache store's two-phase commit) and the clipboard bitmap
/// representation are derived.
///
/// `to_shelf` and `to_clipboard` both default to true so the press of
/// Enter covers the full tracer-07 commitment (atomic cache + clipboard +
/// shelf card). When either is false the corresponding effect is skipped
/// (e.g. the tray's "copy only" command).
#[tauri::command]
pub fn request_commit(
    app: AppState<'_>,
    payload: RequestCommitIntent,
    handle: AppHandle,
) -> IpcResponse<CommitResponse> {
    let commit_request = CommitRequest {
        crop: payload.crop,
        annotations: payload.annotations,
        to_shelf: payload.to_shelf,
        to_clipboard: payload.to_clipboard,
        save_as: payload.save_as,
    };
    let result = match commit_capture(&app, &handle, &commit_request) {
        Ok(outcome) => Ok(CommitResponse { outcome }),
        Err(err) => Err(err),
    };
    IpcResponse::from_result(result)
}

/// Update the editable metadata for a shelf card. The cache rewrites
/// `metadata.json` atomically and refreshes the manifest's
/// `last_access_at_ms`.
#[tauri::command]
pub fn update_cache_metadata(
    app: AppState<'_>,
    payload: UpdateCacheMetadataRequest,
    handle: AppHandle,
) -> IpcResponse<pixelgrab_contracts::CacheEntry> {
    let result = app
        .cache()
        .update_metadata(&payload.shelf_id, payload.metadata.clone());
    if result.is_ok() {
        if let Ok(entry) = &result {
            emit_shelf_updated(&handle, entry);
        }
    }
    IpcResponse::from_result(result)
}

/// Dismiss a shelf card. Removes the card from the queue, releases
/// the `Shelf` lock, and reaps the entry from disk when no other
/// owners hold it. The shelf window hides itself when the queue is
/// empty afterwards.
#[tauri::command]
pub fn dismiss_cache_entry(
    app: AppState<'_>,
    payload: DismissCacheEntryRequest,
    handle: AppHandle,
) -> IpcResponse<DismissCacheEntryResponse> {
    let queue_entry = app.cache().entry(&payload.shelf_id);
    app.shelf_queue().dismiss(&payload.shelf_id, now_ms());
    let result = match app.cache().dismiss(&payload.shelf_id) {
        Ok(outcome) => {
            let snapshot = snapshot_with_position(&app);
            sync_shelf_window(&handle, &snapshot);
            emit_shelf_queue_updated(&handle, snapshot);
            if outcome.removed {
                let event = crate::shelf::ShelfClearedEvent {
                    shelf_id: payload.shelf_id.clone(),
                };
                let _ = handle.emit("pixelgrab://shelf-cleared", &event);
            }
            Ok(DismissCacheEntryResponse {
                removed: outcome.removed,
                reason: outcome.reason.to_string(),
            })
        }
        Err(err) => {
            if let Some(entry) = queue_entry {
                app.shelf_queue().add(entry, now_ms());
                let snapshot = snapshot_with_position(&app);
                sync_shelf_window(&handle, &snapshot);
                emit_shelf_queue_updated(&handle, snapshot);
            }
            Err(err)
        }
    };
    IpcResponse::from_result(result)
}

/// Copy a shelf card's flattened PNG to the system clipboard. Reads
/// the PNG bytes from the cache root and forwards them to the
/// platform's native clipboard.
#[tauri::command]
pub fn copy_shelf_card(
    app: AppState<'_>,
    payload: CopyShelfCardRequest,
) -> IpcResponse<CopyShelfCardResponse> {
    IpcResponse::from_result(copy_shelf_card_native(&app, &payload))
}

/// Resolve the file a shelf card delivers: its PNG, or a recording's MP4.
/// Unknown cards fail with a categorical message.
fn shelf_delivery_file(
    app: &PixelGrabApp,
    shelf_id: &str,
) -> PlatformResult<pixelgrab_contracts::DeliveryFile> {
    app.cache()
        .entry(shelf_id)
        .ok_or_else(|| PlatformError::new(PlatformErrorKind::InvalidPayload, "unknown_shelf_card"))?
        .delivery_file()
}

/// Copy a shelf card to the clipboard without a Tauri runtime. A still
/// capture is published as an image; a recording is published as its MP4
/// file so Explorer and file-aware applications paste the video.
pub fn copy_shelf_card_native(
    app: &PixelGrabApp,
    payload: &CopyShelfCardRequest,
) -> PlatformResult<CopyShelfCardResponse> {
    let file = shelf_delivery_file(app, &payload.shelf_id)?;
    let path = std::path::Path::new(&file.path);
    match file.media_kind {
        pixelgrab_contracts::MediaKind::Image => app.platform().publish_png_clipboard(path)?,
        pixelgrab_contracts::MediaKind::Video => app.platform().publish_file_clipboard(path)?,
    }
    let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    Ok(CopyShelfCardResponse { png_bytes: bytes })
}

/// Open a shelf card's delivered file in the default application, such as
/// a recording in the default video player.
#[tauri::command]
pub fn open_shelf_media(
    app: AppState<'_>,
    payload: pixelgrab_contracts::OpenShelfMediaRequest,
) -> IpcResponse<()> {
    IpcResponse::from_result(open_shelf_media_native(&app, &payload))
}

/// Open a shelf card's media without a Tauri runtime.
pub fn open_shelf_media_native(
    app: &PixelGrabApp,
    payload: &pixelgrab_contracts::OpenShelfMediaRequest,
) -> PlatformResult<()> {
    let file = shelf_delivery_file(app, &payload.shelf_id)?;
    app.platform().open_file(std::path::Path::new(&file.path))
}

/// Save a shelf card's file (a PNG, or a recording's MP4) to a user-chosen
/// location via the native Save As dialog, filtered to that file type. Returns `path = None` when the user cancels. The
/// blocking dialog call is dispatched onto a worker thread so the
/// async command future is `'static`-friendly. Tauri's async command
/// macro requires a `Result` return when the inputs contain
/// references, so the inner `IpcResponse` is wrapped in `Ok` here and
/// surfaced as the Ok variant.
#[tauri::command]
pub async fn save_shelf_card_as(
    app: AppState<'_>,
    payload: SaveShelfCardAsRequest,
    handle: AppHandle,
    window: tauri::WebviewWindow,
) -> Result<IpcResponse<SaveShelfCardAsResponse>, PlatformError> {
    let file = match shelf_delivery_file(&app, &payload.shelf_id) {
        Ok(file) => file,
        Err(err) => return Ok(IpcResponse::from_result(Err(err))),
    };
    let source = std::path::PathBuf::from(&file.path);
    let result = save_copy_with_dialog(handle, window, source, file.media_kind)
        .await
        .map(|saved| match saved {
            Some((path, written)) => SaveShelfCardAsResponse {
                path: Some(path.to_string_lossy().to_string()),
                png_bytes: written,
            },
            None => SaveShelfCardAsResponse {
                path: None,
                png_bytes: 0,
            },
        });
    Ok(IpcResponse::from_result(result))
}

async fn save_copy_with_dialog(
    handle: AppHandle,
    window: tauri::WebviewWindow,
    source: std::path::PathBuf,
    kind: pixelgrab_contracts::MediaKind,
) -> PlatformResult<Option<(std::path::PathBuf, u64)>> {
    let suggested = source
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| format!("capture.{}", kind.file_extension()));
    let Some(target) = choose_save_target(handle, window, suggested, kind).await? else {
        return Ok(None);
    };
    let written = crate::shelf::delivery::save_delivery_file(&source, &target)?;
    Ok(Some((target, written)))
}

async fn choose_save_target(
    handle: AppHandle,
    window: tauri::WebviewWindow,
    suggested: String,
    kind: MediaKind,
) -> PlatformResult<Option<std::path::PathBuf>> {
    use tauri_plugin_dialog::DialogExt;
    let chosen = tauri::async_runtime::spawn_blocking(move || {
        handle
            .dialog()
            .file()
            .set_parent(&window)
            .add_filter(kind.file_type_label(), &[kind.file_extension()])
            .set_file_name(&suggested)
            .blocking_save_file()
    })
    .await
    .unwrap_or(None);
    chosen
        .map(|target| {
            target
                .into_path()
                .map_err(|_| PlatformError::new(PlatformErrorKind::Io, "save_as_invalid_target"))
        })
        .transpose()
}

/// Save the active capture (crop + annotations) to a user-chosen
/// location via the native Save As dialog. Mirrors `save_shelf_card_as`
/// but operates on the **in-progress** session, not a committed shelf
/// card — this is the Ctrl+S path that lets the user save before
/// committing.
///
/// The flattening pipeline is the same one the commit pipeline uses
/// (`flatten_crop` → `flatten_annotations`), so blur redaction +
/// text glyphs + arrows + rectangles + badges all land in the
/// exported PNG. Categorical kind strings only — never raw paths.
#[tauri::command]
pub async fn save_capture_as(
    app: AppState<'_>,
    payload: SaveCaptureAsRequest,
    handle: AppHandle,
    window: tauri::WebviewWindow,
) -> Result<IpcResponse<SaveCaptureAsResponse>, PlatformError> {
    use tauri_plugin_dialog::DialogExt;
    let (rgba, size) = match payload.source()? {
        SaveAsSource::Revision { shelf_id } => revision_source_pixels(&app, &shelf_id)?,
        SaveAsSource::Session { crop } => {
            let capture_id = app
                .session()
                .last_capture()
                .map(|c| c.capture_id)
                .ok_or_else(|| {
                    PlatformError::new(
                        PlatformErrorKind::InvalidSessionState,
                        "no active capture to save",
                    )
                })?;
            app.platform().flatten_crop(&capture_id, crop)?
        }
    };
    let flat = pixelgrab_contracts::flatten_annotations(&rgba, size, &payload.annotations);
    let mut buf = Vec::with_capacity(flat.len() / 2);
    {
        let mut encoder = png::Encoder::new(&mut buf, size.width, size.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = match encoder.write_header() {
            Ok(w) => w,
            Err(_e) => {
                return Ok(IpcResponse::from_result(Err(PlatformError::new(
                    PlatformErrorKind::Io,
                    "save_as_encode_header_failed",
                ))));
            }
        };
        {
            use std::io::Write;
            let mut stream = match writer.stream_writer() {
                Ok(s) => s,
                Err(_e) => {
                    return Ok(IpcResponse::from_result(Err(PlatformError::new(
                        PlatformErrorKind::Io,
                        "save_as_encode_stream_failed",
                    ))));
                }
            };
            if stream.write_all(&flat).is_err() {
                return Ok(IpcResponse::from_result(Err(PlatformError::new(
                    PlatformErrorKind::Io,
                    "save_as_encode_write_failed",
                ))));
            }
            if stream.finish().is_err() {
                return Ok(IpcResponse::from_result(Err(PlatformError::new(
                    PlatformErrorKind::Io,
                    "save_as_encode_finish_failed",
                ))));
            }
        }
    }
    let suggested = if payload.suggested_filename.is_empty() {
        "capture.png".to_string()
    } else {
        payload.suggested_filename
    };
    let chosen = tauri::async_runtime::spawn_blocking(move || {
        handle
            .dialog()
            .file()
            .set_parent(&window)
            .add_filter("PNG image", &["png"])
            .set_file_name(&suggested)
            .blocking_save_file()
    })
    .await
    .unwrap_or(None);
    let Some(target) = chosen else {
        return Ok(IpcResponse::from_result(Ok(SaveCaptureAsResponse {
            path: None,
            png_bytes: 0,
        })));
    };
    let target_path = match target.into_path() {
        Ok(p) => p,
        Err(_err) => {
            return Ok(IpcResponse::from_result(Err(PlatformError::new(
                PlatformErrorKind::Io,
                "save_as_invalid_target",
            ))));
        }
    };
    let target_path = match target_path.extension().and_then(|e| e.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("png") => target_path,
        _ => {
            let mut p = target_path.into_os_string();
            p.push(".png");
            std::path::PathBuf::from(p)
        }
    };
    if let Err(_err) = std::fs::write(&target_path, &buf) {
        return Ok(IpcResponse::from_result(Err(PlatformError::new(
            PlatformErrorKind::Io,
            "save_as_write_failed",
        ))));
    }
    let written = buf.len() as u64;
    Ok(IpcResponse::from_result(Ok(SaveCaptureAsResponse {
        path: Some(target_path.to_string_lossy().to_string()),
        png_bytes: written,
    })))
}

/// Mark a shelf card as hovered at the current monotonic millis.
/// Only the targeted card's timer pauses.
#[tauri::command]
pub fn hover_shelf_card(
    app: AppState<'_>,
    payload: HoverShelfCardRequest,
    handle: AppHandle,
) -> IpcResponse<ShelfQueueSnapshot> {
    let result = match app.shelf_queue().hover(&payload.shelf_id, now_ms()) {
        Some(snapshot) => {
            let snapshot = with_position(snapshot, &app);
            sync_shelf_window(&handle, &snapshot);
            emit_shelf_queue_updated(&handle, snapshot.clone());
            Ok(snapshot)
        }
        None => Err(PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            format!("unknown shelf id: {}", payload.shelf_id),
        )),
    };
    IpcResponse::from_result(result)
}

/// Mark a shelf card as un-hovered at the current monotonic millis.
/// Resumes the timer with a three-second grace period when the
/// remaining time is small.
#[tauri::command]
pub fn unhover_shelf_card(
    app: AppState<'_>,
    payload: UnhoverShelfCardRequest,
    handle: AppHandle,
) -> IpcResponse<ShelfQueueSnapshot> {
    if app
        .cache()
        .locks()
        .owners_of(&payload.shelf_id)
        .contains(&pixelgrab_contracts::LockOwner::Drag)
    {
        return IpcResponse::from_result(Ok(snapshot_with_position(&app)));
    }
    let result = match app.shelf_queue().unhover(&payload.shelf_id, now_ms()) {
        Some(snapshot) => {
            let snapshot = with_position(snapshot, &app);
            sync_shelf_window(&handle, &snapshot);
            emit_shelf_queue_updated(&handle, snapshot.clone());
            Ok(snapshot)
        }
        None => Err(PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            format!("unknown shelf id: {}", payload.shelf_id),
        )),
    };
    IpcResponse::from_result(result)
}

/// Tick the queue. Removes expired cards and dismisses each one from
/// the cache so the shelf lock is released and the entry reaped.
/// Triggered by the frontend after a countdown animation reaches zero,
/// and periodically by the background ticker installed in
/// `PixelGrabApp::install_shelf_ticker` so a hidden or throttled
/// webview cannot strand the shelf lock.
#[tauri::command]
pub fn tick_shelf_queue(app: AppState<'_>, handle: AppHandle) -> IpcResponse<ShelfQueueSnapshot> {
    let outcome = app.shelf_queue().tick(now_ms());
    for shelf_id in &outcome.expired {
        if let Err(_err) = app.cache().dismiss(shelf_id) {
            log::warn!("tick_shelf_queue: cache.dismiss failed for shelf_id");
        }
    }
    let snapshot = with_position(outcome.snapshot, &app);
    sync_shelf_window(&handle, &snapshot);
    emit_shelf_queue_updated(&handle, snapshot.clone());
    IpcResponse::from_result(Ok(snapshot))
}

/// Wire payload for the `hover_shelf_card` IPC.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HoverShelfCardRequest {
    /// Shelf card id to mark as hovered.
    pub shelf_id: ShelfId,
}

/// Wire payload for the `unhover_shelf_card` IPC.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnhoverShelfCardRequest {
    /// Shelf card id to mark as un-hovered.
    pub shelf_id: ShelfId,
}

/// Fill in the position field on a freshly-built snapshot. Pulled out
/// so the hover / unhover / tick handlers can stay focused on their
/// event semantics.
fn with_position(mut snapshot: ShelfQueueSnapshot, app: &PixelGrabApp) -> ShelfQueueSnapshot {
    if snapshot.is_empty() {
        snapshot.position = None;
    } else if let Ok(layout) = app.platform().monitor_layout() {
        let prefs = app.preferences().current();
        if let Some(monitor) =
            resolve_preferred_monitor(&prefs, &layout, app.platform().cursor_position())
        {
            pixelgrab_contracts::shelf_preferences::fit_shelf_snapshot(
                &mut snapshot,
                &prefs,
                monitor,
            );
        }
    }
    snapshot
}

/// Snapshot of the current shelf queue. Used by the frontend to
/// rehydrate the queue UI on startup. Introduced by tracer 08.
#[tauri::command]
pub fn get_shelf_queue_snapshot(app: AppState<'_>) -> IpcResponse<ShelfQueueSnapshot> {
    IpcResponse::from_result(Ok(snapshot_with_position(&app)))
}

/// Show the current shelf history without mutating it. Tray, hotkey, and
/// secondary-launch intents use this command so an existing queue becomes
/// visible even when its native window was hidden or moved off-screen.
#[tauri::command]
pub fn show_shelf_queue(app: AppState<'_>, handle: AppHandle) -> IpcResponse<ShelfQueueSnapshot> {
    IpcResponse::from_result(show_shelf_queue_native(&app, &handle))
}

/// Present the shelf directly from a native caller such as the tray or
/// single-instance handler. WebView IPC callers use `show_shelf_queue`, but
/// native callers should not bounce through the hidden companion window.
pub(crate) fn show_shelf_queue_native<R: Runtime>(
    app: &PixelGrabApp,
    handle: &AppHandle<R>,
) -> PlatformResult<ShelfQueueSnapshot> {
    let snapshot = snapshot_with_position(app);
    let result = (|| {
        if snapshot.is_empty() {
            crate::shelf::hide_card(handle).map_err(|_err| {
                PlatformError::new(
                    PlatformErrorKind::Internal,
                    "shelf history presentation failed",
                )
            })?;
        } else {
            let position = snapshot.position.as_ref().ok_or_else(|| {
                PlatformError::new(
                    PlatformErrorKind::MonitorQueryFailed,
                    "shelf history has no available placement",
                )
            })?;
            if handle.get_webview_window("shelf").is_none() {
                return Err(PlatformError::new(
                    PlatformErrorKind::Internal,
                    "shelf history window is unavailable",
                ));
            }
            crate::shelf::show_queue(handle, position).map_err(|_err| {
                PlatformError::new(
                    PlatformErrorKind::Internal,
                    "shelf history presentation failed",
                )
            })?;
            crate::shelf::focus_queue(handle).map_err(|_err| {
                PlatformError::new(PlatformErrorKind::Internal, "shelf history focus failed")
            })?;
        }
        emit_shelf_queue_updated(handle, snapshot.clone());
        if !snapshot.is_empty() {
            let _ = handle.emit("pixelgrab://shelf-focus-requested", ());
        }
        Ok(snapshot)
    })();
    result
}

/// Snapshot of the current shelf state. Used by the frontend to
/// rehydrate the shelf UI on startup.
#[tauri::command]
pub fn get_shelf_snapshot(app: AppState<'_>) -> IpcResponse<ShelfSnapshot> {
    let entries = app.cache().entries();
    let layout = app.platform().monitor_layout();
    let locks = app.cache().locks();
    let snapshot = match layout {
        Ok(layout) => {
            let entry = entries.last().cloned();
            let position = entry
                .as_ref()
                .and_then(|e| app.cache().shelf_position(&e.shelf_id, &layout).ok());
            let lock_owners = match &entry {
                Some(e) => locks.owners_of(&e.shelf_id),
                None => Vec::new(),
            };
            ShelfSnapshot {
                entry,
                position,
                locks: lock_owners,
            }
        }
        Err(err) => {
            return IpcResponse::from_result(Err(err));
        }
    };
    IpcResponse::from_result(Ok(snapshot))
}

/// Read the current session snapshot.
#[tauri::command]
pub fn get_session_snapshot(app: AppState<'_>) -> IpcResponse<SessionSnapshot> {
    IpcResponse::from_result(Ok(app.session().snapshot()))
}

/// Return the current persisted shelf preferences. The frontend
/// loads this on startup so the settings UI can render the user's
/// choices, and on every change to mirror the post-update state.
#[tauri::command]
pub fn get_shelf_preferences(
    app: AppState<'_>,
) -> IpcResponse<pixelgrab_contracts::ShelfPreferencesDto> {
    IpcResponse::from_result(Ok(app.preferences().current().into()))
}

/// Replace the persisted shelf preferences. The Rust core sanitizes
/// the payload, updates the in-memory state immediately, schedules
/// a debounced disk write, and immediately reapplies placement and
/// timer configuration to the live corner dock. When `commit = true`,
/// the pending disk write is also flushed synchronously so a process
/// exit immediately afterwards cannot lose the change.
#[tauri::command]
pub fn update_shelf_preferences(
    app: AppState<'_>,
    payload: UpdateShelfPreferencesRequest,
    handle: AppHandle,
) -> IpcResponse<pixelgrab_contracts::ShelfPreferencesDto> {
    IpcResponse::from_result(Ok(update_shelf_preferences_native(&app, payload, &handle)))
}

/// Apply a shelf preference update directly against the app state and native
/// shelf window. Extracted so native workflow tests can verify live corner
/// and timer updates without a full WebView runtime.
pub fn update_shelf_preferences_native<R: Runtime>(
    app: &PixelGrabApp,
    payload: UpdateShelfPreferencesRequest,
    handle: &AppHandle<R>,
) -> pixelgrab_contracts::ShelfPreferencesDto {
    let prefs: ShelfPreferences = payload.preferences.into();
    let sanitized = prefs.sanitize();
    let prefs_for_apply = sanitized.clone();
    app.preferences().update(sanitized.clone(), None);
    app.shelf_queue()
        .apply_visible_card_count(prefs_for_apply.visible_card_count);
    let cfg = pixelgrab_contracts::ShelfTimerConfig {
        lifetime_ms: prefs_for_apply.lifetime().as_millis() as i64,
        grace_ms: pixelgrab_contracts::DEFAULT_HOVER_GRACE_MS,
    };
    app.shelf_queue().apply_timer_config(cfg);
    if payload.commit {
        if let Err(_err) = app.preferences().flush_blocking() {
            log::warn!("update_shelf_preferences: flush_blocking failed");
        }
    }
    let snapshot = snapshot_with_position(app);
    sync_shelf_window(handle, &snapshot);
    let _ = handle.emit("pixelgrab://shelf-queue-updated", &snapshot);
    let dto: pixelgrab_contracts::ShelfPreferencesDto = sanitized.into();
    let _ = handle.emit("pixelgrab://shelf-preferences-updated", &dto);
    dto
}

/// Return the current cache policy. The frontend loads this on
/// startup so the settings UI can render the user's choices, and on
/// every change to mirror the post-update state.
#[tauri::command]
pub fn get_cache_policy(app: AppState<'_>) -> IpcResponse<CachePolicyDto> {
    IpcResponse::from_result(Ok(app.cache_policy().current().into()))
}

/// Replace the persisted cache policy. The Rust core sanitizes the
/// payload, updates the in-memory state immediately, and schedules
/// a debounced disk write. The sweeper reads the policy via the store
/// on every tick so a new policy takes effect on the next sweep
/// without restarting the worker thread.
#[tauri::command]
pub fn update_cache_policy(
    app: AppState<'_>,
    payload: UpdateCachePolicyRequest,
) -> IpcResponse<CachePolicyDto> {
    let policy: pixelgrab_contracts::CachePolicy = payload.policy.into();
    let sanitized = policy.sanitize();
    app.cache_policy().update(sanitized.clone());
    IpcResponse::from_result(Ok(sanitized.into()))
}

/// Return the live cache statistics. Reads are cheap (single
/// `BTreeMap` snapshot) so the frontend can poll on every settings
/// panel open without provisioning.
#[tauri::command]
pub fn get_cache_stats(app: AppState<'_>) -> IpcResponse<CacheStatsResponse> {
    IpcResponse::from_result(Ok(CacheStatsResponse {
        stats: app.cache().stats(),
    }))
}

/// Manually clear every unlocked entry. Locked entries (editor,
/// drag, pin) are not touched. The returned outcome records the
/// reclaimed bytes so the frontend can show "reclaimed N MB"
/// feedback.
#[tauri::command]
pub fn clear_cache(app: AppState<'_>) -> IpcResponse<ClearCacheResponse> {
    let outcome = app.cache().clear_unlocked_entries();
    IpcResponse::from_result(Ok(ClearCacheResponse { outcome }))
}

/// Internal helper: emit a shelf-updated event to the frontend.
/// The shelf id is part of the view so the trait doesn't need it as
/// a separate parameter.
fn emit_shelf_updated<R: tauri::Runtime>(
    handle: &AppHandle<R>,
    entry: &pixelgrab_contracts::CacheEntry,
) {
    let view = crate::shelf::ShelfCardView::from(entry);
    let _ = handle.emit("pixelgrab://shelf-updated", &view);
}

/// Show and focus the companion when the UI needs to surface a result/error.
/// Revision opening owns its own native reveal; the tray is the resident UI.
#[tauri::command]
pub fn show_main_window(handle: AppHandle) -> IpcResponse<()> {
    IpcResponse::from_result(crate::companion::reveal(&handle))
}

/// Minimum lifetime granted after an accepted drop so terminal and other
/// delayed path consumers can still read the backing PNG after OLE returns.
const ACCEPTED_DRAG_RETENTION_MS: i64 = 30_000;

fn unhover_after_drag(
    app: &PixelGrabApp,
    shelf_id: &str,
    result: &PlatformResult<StartShelfDragResult>,
) {
    let accepted = result
        .as_ref()
        .map(|outcome| outcome.outcome == pixelgrab_contracts::drag::DragOutcome::Accepted)
        .unwrap_or(false);
    if accepted {
        app.shelf_queue().unhover_with_minimum_remaining(
            shelf_id,
            now_ms(),
            ACCEPTED_DRAG_RETENTION_MS,
        );
    } else {
        app.shelf_queue().unhover(shelf_id, now_ms());
    }
}

/// Start an external drag from a shelf card. The IPC layer hands the
/// payload to the platform contract, which owns the PNG bytes for the
/// full synchronous OLE drag loop. The terminal outcome and the
/// diagnostics record are returned alongside the dismiss hint.
///
/// Issue #63: when the drag originates from a shelf card the entry
/// holds a `LockOwner::Drag` lock for the full synchronous
/// `start_drag` call, so the sweeper cannot evict the offered PNG
/// mid-loop (the AGENTS.md §14 invariant). The RAII guard releases on
/// drop, covering every outcome including early error returns. A drag
/// that does not originate from a shelf card (`shelf_id = None`) skips
/// the lock — there is no entry to protect.
#[tauri::command]
pub async fn start_shelf_drag(
    app: AppState<'_>,
    payload: StartShelfDragIntent,
    handle: AppHandle,
) -> Result<IpcResponse<StartShelfDragResult>, PlatformError> {
    let result = start_shelf_drag_async(&app, &payload, &handle).await;
    Ok(IpcResponse::from_result(result))
}

/// Async native drag entrypoint used by the Tauri command handler. Decodes the
/// cached PNG off the UI thread and dispatches the blocking Win32 `DoDragDrop`
/// loop onto the main STA thread via `run_on_main_thread` so it never runs
/// re-entrantly inside WebView2's `WebMessageReceived` callback.
async fn start_shelf_drag_async<R: Runtime>(
    app: &PixelGrabApp,
    payload: &StartShelfDragIntent,
    handle: &AppHandle<R>,
) -> PlatformResult<StartShelfDragResult> {
    let _guard = app.cache().acquire_drag_lock(&payload.shelf_id)?;
    app.shelf_queue().hover(&payload.shelf_id, now_ms());
    let result = async {
        let entry = app.cache().entry(&payload.shelf_id).ok_or_else(|| {
            PlatformError::new(PlatformErrorKind::InvalidPayload, "drag_source_unavailable")
        })?;
        let request = tauri::async_runtime::spawn_blocking(move || build_drag_request(&entry))
            .await
            .map_err(|_| {
                PlatformError::new(
                    PlatformErrorKind::Internal,
                    "drag request build task failed",
                )
            })??;
        let platform = app.platform();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        handle
            .run_on_main_thread(move || {
                let _ = tx.send(platform.start_drag(&request));
            })
            .map_err(|_| {
                PlatformError::new(
                    PlatformErrorKind::Internal,
                    "drag main-thread dispatch failed",
                )
            })?;
        let drag_result = tauri::async_runtime::spawn_blocking(move || rx.recv())
            .await
            .map_err(|_| PlatformError::new(PlatformErrorKind::Internal, "drag wait task failed"))?
            .map_err(|_| {
                PlatformError::new(
                    PlatformErrorKind::Internal,
                    "drag channel closed before completion",
                )
            })??;
        Ok(StartShelfDragResult {
            should_dismiss: payload.dismiss_on_accepted && drag_result.outcome.dismiss_card(),
            outcome: drag_result.outcome,
            diagnostics: drag_result.diagnostics,
        })
    }
    .await;
    unhover_after_drag(app, &payload.shelf_id, &result);
    result
}

/// Offer a durable screenshot while protecting its file and pausing its timer.
/// Delivery keeps the reusable shelf entry and releases only the Drag guard.
pub fn start_shelf_drag_native(
    app: &PixelGrabApp,
    payload: &StartShelfDragIntent,
) -> PlatformResult<StartShelfDragResult> {
    let _guard = app.cache().acquire_drag_lock(&payload.shelf_id)?;
    app.shelf_queue().hover(&payload.shelf_id, now_ms());
    let result = (|| {
        let entry = app.cache().entry(&payload.shelf_id).ok_or_else(|| {
            PlatformError::new(PlatformErrorKind::InvalidPayload, "drag_source_unavailable")
        })?;
        let request = build_drag_request(&entry)?;
        app.platform()
            .start_drag(&request)
            .map(|drag_result| StartShelfDragResult {
                should_dismiss: payload.dismiss_on_accepted && drag_result.outcome.dismiss_card(),
                outcome: drag_result.outcome,
                diagnostics: drag_result.diagnostics,
            })
    })();
    unhover_after_drag(app, &payload.shelf_id, &result);
    result
}

/// Build the platform `DragRequest` for a shelf card. Reads the
/// committed PNG and decodes it into the BGRA bitmap representation the
/// OLE pipeline offers as `CF_DIBV5`, so every offered image format derives
/// from the same stable on-disk bytes.
fn build_drag_request(
    entry: &pixelgrab_contracts::CacheEntry,
) -> PlatformResult<pixelgrab_contracts::drag::DragRequest> {
    use pixelgrab_contracts::drag::DragRequest;
    let file = entry.delivery_file()?;
    if file.media_kind == pixelgrab_contracts::MediaKind::Video {
        let request = DragRequest {
            capture_id: entry.capture_id.clone(),
            shelf_id: Some(entry.shelf_id.clone()),
            png_path: file.path,
            bgra_pixels: Vec::new(),
            width: 0,
            height: 0,
            media_kind: pixelgrab_contracts::MediaKind::Video,
        };
        request.validate()?;
        return Ok(request);
    }
    let png_bytes = std::fs::read(&entry.png_path)
        .map_err(|_| PlatformError::new(PlatformErrorKind::Io, "read cached png failed"))?;
    let decoder = png::Decoder::new(std::io::Cursor::new(&png_bytes));
    let mut reader = decoder.read_info().map_err(|_| {
        PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            "cached png is unreadable",
        )
    })?;
    let mut rgba = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut rgba).map_err(|_| {
        PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            "cached png cannot be decoded",
        )
    })?;
    let width = info.width;
    let height = info.height;
    let mut bgra = rgba;
    for chunk in bgra.chunks_exact_mut(4) {
        chunk.swap(0, 2);
    }
    let request = DragRequest {
        capture_id: entry.capture_id.clone(),
        shelf_id: Some(entry.shelf_id.clone()),
        png_path: entry.png_path.clone(),
        bgra_pixels: bgra,
        width,
        height,
        media_kind: pixelgrab_contracts::MediaKind::Image,
    };
    request.validate()?;
    Ok(request)
}

/// Deliver a frozen crop and always release the capture session and overlay.
pub fn commit_capture<R: Runtime>(
    app: &PixelGrabApp,
    handle: &AppHandle<R>,
    request: &CommitRequest,
) -> Result<pixelgrab_contracts::ipc::CommitOutcome, PlatformError> {
    let result = commit_body(app, handle, request);
    if let Err(err) = app.session().finish() {
        log::warn!("session.finish failed: {err}");
    }
    if let Err(err) = crate::overlay::hide(handle) {
        log::warn!("overlay hide after commit failed: {err}");
    }
    sync_shelf_window(handle, &snapshot_with_position(app));
    result
}

fn commit_body<R: Runtime>(
    app: &PixelGrabApp,
    handle: &AppHandle<R>,
    request: &CommitRequest,
) -> Result<pixelgrab_contracts::ipc::CommitOutcome, PlatformError> {
    use pixelgrab_contracts::ipc::CommitOutcome;
    let bbox = request.crop;
    bbox.validate().map_err(|_| {
        PlatformError::new(PlatformErrorKind::InvalidPayload, "empty commit bounds")
    })?;

    let capture_id = app
        .session()
        .last_capture()
        .map(|c| c.capture_id)
        .ok_or_else(|| {
            PlatformError::new(
                PlatformErrorKind::InvalidSessionState,
                "no active capture to commit",
            )
        })?;

    let (rgba, size) = app.platform().flatten_crop(&capture_id, bbox)?;
    let expected_len = (size.width as usize) * (size.height as usize) * 4;
    if rgba.len() != expected_len {
        return Err(PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            format!(
                "flatten_crop returned {} bytes for {}x{}; expected {}",
                rgba.len(),
                size.width,
                size.height,
                expected_len
            ),
        ));
    }

    let source_rgba = rgba;
    let rgba = pixelgrab_contracts::flatten_annotations(&source_rgba, size, &request.annotations);

    let mut outcome = CommitOutcome {
        capture_id: capture_id.clone(),
        shelf_id: None,
        png_path: None,
        png_bytes: 0,
        size_bytes: 0,
        created_at_ms: 0,
    };

    let commit_result: Result<(), PlatformError> = (|| {
        if request.to_clipboard {
            app.platform().publish_clipboard(&capture_id, &rgba, size)?;
        }

        if request.to_shelf {
            let primary_monitor_id =
                crate::cache::Cache::primary_monitor_id(&app.platform().monitor_layout()?)?;
            let mut revision = RevisionMetadata::empty(String::new(), String::new(), bbox, size);
            revision.annotations = request.annotations.clone();
            revision.badge_counter = request
                .annotations
                .iter()
                .filter_map(|a| a.number)
                .max()
                .unwrap_or(0)
                .saturating_add(1);
            let commit = app.cache().commit_editable(
                crate::cache::CacheCommitRequest {
                    bounds: bbox,
                    size,
                    rgba: rgba.clone(),
                    metadata: CacheEntryMetadata::default(),
                    monitor_id: primary_monitor_id.clone(),
                },
                source_rgba.clone(),
                revision,
            );
            match commit {
                Ok(commit_result) => {
                    let entry = commit_result.entry;
                    outcome.shelf_id = Some(entry.shelf_id.clone());
                    outcome.png_path = Some(entry.png_path.clone());
                    outcome.png_bytes = commit_result.png_bytes;
                    outcome.size_bytes = entry.size_bytes;
                    outcome.created_at_ms = entry.created_at_ms;

                    app.shelf_queue().add(entry.clone(), now_ms());
                    let snapshot = snapshot_with_position(app);
                    if let Some(position) = snapshot.position.as_ref() {
                        if let Err(err) = crate::shelf::show_queue(handle, position) {
                            log::warn!("shelf window show failed: {err}");
                        }
                    }
                    emit_shelf_queue_updated(handle, snapshot);
                }
                Err(err) => {
                    log::warn!("cache commit failed: {err}");
                    return Err(err);
                }
            }
        }

        if request.save_as {
            let path = app.platform().write_png(&capture_id, bbox, &rgba)?;
            if outcome.png_path.is_none() {
                outcome.png_path = Some(path.to_string_lossy().to_string());
                let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                outcome.png_bytes = bytes;
            }
        }

        if !request.to_shelf && !request.save_as {
            outcome.png_bytes = rgba.len() as u64;
        }

        Ok(())
    })();

    commit_result.map(|_| outcome)
}

/// Derive a diagnostic monitor id from a capture resolution.
fn monitor_id_for(capture: &pixelgrab_contracts::capture::CaptureResolution) -> String {
    use pixelgrab_contracts::capture::CaptureFormat;
    match capture.format {
        CaptureFormat::VirtualDesktop => "virtual-desktop".into(),
        CaptureFormat::SingleMonitor => "single-monitor".into(),
        CaptureFormat::PhysicalRegion => "physical-region".into(),
    }
}

/// Open a new pin from the supplied capture metadata. The registry acquires
/// a `Pin` lock on the source entry through the cache's shared lock
/// registry; a borderless TopMost webview window (`pin-{pinId}`) is
/// created for the returned view model (issue #63).
///
/// Issue #63: the request must reference a committed cache entry — a
/// pin whose PNG is not backed by the cache would hold no lock and its
/// pixels could be swept mid-session.
///
/// The command is `async` because it builds the pin window: building a
/// webview inside a synchronous command deadlocks WebView2 on Windows
/// (the pin page never leaves `about:blank` and the call never returns).
#[tauri::command]
pub async fn open_pin(
    app: AppState<'_>,
    request: OpenPinRequest,
    handle: AppHandle,
) -> Result<IpcResponse<PinViewModel>, PlatformError> {
    if app.cache().entry_by_capture(&request.capture_id).is_none() {
        return Ok(IpcResponse::from_result(Err(PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            "pin open: capture id does not match a committed shelf entry",
        ))));
    }
    let view = match app.pin_registry().open(request) {
        Ok(view) => view,
        Err(err) => return Ok(IpcResponse::from_result(Err(err))),
    };
    if let Err(reason) = crate::pin::window::create_pin_window(&handle, &view) {
        let _ = app.pin_registry().close(&view.id);
        return Ok(IpcResponse::from_result(Err(PlatformError::new(
            PlatformErrorKind::Internal,
            reason,
        ))));
    }
    Ok(IpcResponse::from_result(Ok(view)))
}

/// Close a pin. Releases the cache lock and destroys the native
/// TopMost window.
#[tauri::command]
pub fn close_pin(app: AppState<'_>, pin_id: PinId, handle: AppHandle) -> IpcResponse<()> {
    let result = app.pin_registry().close(&pin_id);
    if result.is_ok() {
        crate::pin::window::destroy_pin_window(&handle, &pin_id);
    }
    IpcResponse::from_result(result)
}

/// Apply a drag/zoom/opacity/reset/anchor command to a pin and sync
/// the native window's position + size to the updated transform.
#[tauri::command]
pub fn apply_pin_command(
    app: AppState<'_>,
    pin_id: PinId,
    command: PinCommand,
    handle: AppHandle,
) -> IpcResponse<PinViewModel> {
    let result = app.pin_registry().apply(&pin_id, command);
    if let Ok(view) = &result {
        if let Err(reason) = crate::pin::window::sync_window_to_view(&handle, view) {
            return IpcResponse::from_result(Err(PlatformError::new(
                PlatformErrorKind::Internal,
                reason,
            )));
        }
        crate::pin::window::emit_view(&handle, view);
    }
    IpcResponse::from_result(result)
}

/// Read the view model for one pin.
#[tauri::command]
pub fn get_pin(app: AppState<'_>, pin_id: PinId) -> IpcResponse<PinViewModel> {
    IpcResponse::from_result(app.pin_registry().view(&pin_id))
}

/// List all open pins.
#[tauri::command]
pub fn list_pins(app: AppState<'_>) -> IpcResponse<Vec<PinViewModel>> {
    IpcResponse::from_result(Ok(app.pin_registry().list()))
}

/// Apply a context-menu action to a pin. Copy / SaveAs / Reset / Close.
/// The Close route also destroys the native TopMost window (issue #63).
#[tauri::command]
pub async fn pin_action(
    app: AppState<'_>,
    pin_id: PinId,
    action: PinAction,
    handle: AppHandle,
    window: tauri::WebviewWindow,
) -> Result<IpcResponse<PinActionOutcome>, PlatformError> {
    let result = if action == PinAction::SaveAs {
        save_pin_as(&app, pin_id, handle, window).await
    } else {
        pin_action_native(&app, &handle, &pin_id, action)
    };
    Ok(IpcResponse::from_result(result))
}

async fn save_pin_as(
    app: &PixelGrabApp,
    pin_id: PinId,
    handle: AppHandle,
    window: tauri::WebviewWindow,
) -> PlatformResult<PinActionOutcome> {
    let view = app.pin_registry().view(&pin_id)?;
    let source = pin_source_path(&view)?.to_path_buf();
    let saved = save_copy_with_dialog(
        handle,
        window,
        source,
        pixelgrab_contracts::MediaKind::Image,
    )
    .await?;
    Ok(PinActionOutcome {
        pin_id,
        action: PinAction::SaveAs,
        bytes: saved.map(|(_, written)| written),
        png_path: view.source.png_path,
    })
}

/// Notify the registry that the monitor layout has changed. The registry
/// re-anchors any orphan pin into the new work area without resetting
/// zoom or opacity.
#[tauri::command]
pub fn notify_pin_display_change(app: AppState<'_>, work_area: PhysicalBounds) -> IpcResponse<()> {
    app.pin_registry().handle_display_change(work_area);
    IpcResponse::from_result(Ok(()))
}

pub fn pin_action_native<R: Runtime>(
    app: &PixelGrabApp,
    handle: &AppHandle<R>,
    pin_id: &PinId,
    action: PinAction,
) -> PlatformResult<PinActionOutcome> {
    let view = app.pin_registry().view(pin_id)?;
    let mut outcome = PinActionOutcome {
        pin_id: pin_id.clone(),
        action,
        bytes: None,
        png_path: view.source.png_path.clone(),
    };
    match action {
        PinAction::Copy => {
            let path = pin_source_path(&view)?;
            app.platform().publish_png_clipboard(path)?;
            outcome.bytes = std::fs::metadata(path).map(|m| m.len()).ok();
        }
        PinAction::SaveAs => {
            return Err(PlatformError::new(
                PlatformErrorKind::InvalidPayload,
                "pin_save_as_needs_a_dialog",
            ));
        }
        PinAction::Reset => {
            let view = app.pin_registry().apply(pin_id, PinCommand::Reset)?;
            crate::pin::window::sync_window_to_view(handle, &view)
                .map_err(|reason| PlatformError::new(PlatformErrorKind::Internal, reason))?;
            crate::pin::window::emit_view(handle, &view);
        }
        PinAction::Close => {
            app.pin_registry().close(pin_id)?;
            crate::pin::window::destroy_pin_window(handle, pin_id);
            outcome.png_path = None;
        }
    }
    Ok(outcome)
}

fn pin_source_path(view: &PinViewModel) -> PlatformResult<&std::path::Path> {
    view.source
        .png_path
        .as_deref()
        .map(std::path::Path::new)
        .ok_or_else(|| {
            PlatformError::new(
                PlatformErrorKind::InvalidPayload,
                "pin source has no png_path",
            )
        })
}

/// Return the persisted hotkey bindings. Mirrors the
/// `get_shelf_preferences` flow: load on startup so the settings
/// UI renders with the user's actual choices, and on every change
/// to keep the post-update state.
#[tauri::command]
pub fn get_hotkey_bindings(app: AppState<'_>) -> IpcResponse<HotkeyBindingsDto> {
    let bindings = app.hotkeys().current_bindings();
    IpcResponse::from_result(Ok(bindings.into()))
}

/// Replace the persisted hotkey bindings. The candidate is
/// registered with the OS backend first; only on success does the
/// in-memory copy mutate. A backend rejection is reported as a
/// typed `PlatformError` so the frontend can show the conflicting
/// action without leaking OS-internal paths.
#[tauri::command]
pub fn update_hotkey_bindings(
    app: AppState<'_>,
    handle: AppHandle,
    payload: pixelgrab_contracts::ipc::UpdateHotkeyBindingsRequest,
) -> IpcResponse<HotkeyBindingsDto> {
    let new: pixelgrab_contracts::HotkeyBindings = payload.bindings.into();
    let outcome = app.hotkeys().apply_replacements(&new);
    if let Some(tray) = handle.try_state::<crate::tray::TrayState>() {
        crate::tray::refresh_tray(&tray, &app.hotkeys());
    }
    match outcome {
        Ok(()) => {
            if let Err(err) = app.hotkey_store().update(app.hotkeys().current_bindings()) {
                return IpcResponse::from_result(Err(err));
            }
            let bindings = app.hotkeys().current_bindings();
            IpcResponse::from_result(Ok(bindings.into()))
        }
        Err(conflict) => IpcResponse::from_result(Err(describe_conflict(&conflict))),
    }
}

/// Return the latest registry status payload (paused flag +
/// registration error). Surfaced to the settings UI as the live
/// status text.
#[tauri::command]
pub fn get_hotkey_status(app: AppState<'_>) -> IpcResponse<HotkeyRegistryStatusDto> {
    let status = app.hotkeys().status();
    IpcResponse::from_result(Ok(status_to_dto(&status)))
}

/// Toggle the paused state. The frontend calls this from the
/// tray's "Pause Global Hotkeys" entry as well as the settings
/// toggle so the in-memory state and the persisted file stay in
/// sync. After every successful toggle the tray icon is
/// refreshed so the blue / amber / red state follows the
/// underlying registry — `TrayState::update_status` is the only
/// path that calls `set_icon`, and it does not get invoked on
/// its own when the registry mutates internally (issue #46).
#[tauri::command]
pub fn set_hotkey_paused(
    app: AppState<'_>,
    handle: AppHandle,
    paused: bool,
) -> IpcResponse<HotkeyRegistryStatusDto> {
    if app.hotkeys().set_paused(paused) {
        if let Err(err) = app.hotkey_store().set_paused(paused) {
            return IpcResponse::from_result(Err(err));
        }
        if let Some(tray) = handle.try_state::<crate::tray::TrayState>() {
            crate::tray::refresh_tray(&tray, &app.hotkeys());
        }
    }
    let status = app.hotkeys().status();
    IpcResponse::from_result(Ok(status_to_dto(&status)))
}

/// Format a `HotkeyConflict` into an IPC error. Used by every
/// bulk-replace path so the wire shape stays consistent.
fn describe_conflict(conflict: &HotkeyConflict) -> PlatformError {
    let action_id = conflict.action.as_id().to_string();
    let binding = pixelgrab_contracts::display_binding(&conflict.binding);
    let msg = format!("{} ({})", conflict.reason, binding);
    PlatformError::new(
        PlatformErrorKind::InvalidPayload,
        format!("{msg} [action={action_id}]"),
    )
}
