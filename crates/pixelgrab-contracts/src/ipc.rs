//! Typed IPC payloads exchanged between the Rust core and the Svelte frontend.
//!
//! The wire shape is duplicated in `src/lib/ipc/types.ts` and the contract
//! tests verify the two stay in sync.

use serde::{Deserialize, Serialize};

use crate::annotation::Annotation;
use crate::cache::{
    CacheEntryMetadata, CachePolicy, CacheStats, LockOwner, ShelfId, ShelfPosition, SweepOutcome,
};
use crate::capture::CaptureResolution;
use crate::coordinate::PhysicalBounds;
use crate::drag::{DragDiagnostics, DragOutcome};
use crate::error::PlatformError;
use crate::revision::{AnnotationTool, RevisionContext, RevisionMetadata};
use crate::session::SessionState;
use crate::shelf_preferences::ShelfPreferences;

/// Frontend-friendly DTO mirroring `CaptureResolution`. Used as the wire
/// shape for the `request_capture` response; the field names match the
/// TypeScript declaration in `src/lib/ipc/types.ts`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureResolutionDto {
    /// Format used.
    pub format: String,
    /// Physical bounds.
    pub bounds: PhysicalBounds,
    /// Asset URL.
    pub asset_url: String,
    /// Capture id.
    pub capture_id: String,
    /// Timestamp.
    pub captured_at_ms: i64,
    /// Which product this capture produces. The overlay reads it to
    /// decide whether releasing a selection starts a recording or
    /// commits a still. Defaults to a still image.
    #[serde(default)]
    pub mode: CaptureMode,
}

impl CaptureResolutionDto {
    /// Build the wire shape of a capture for a specific product.
    pub fn with_mode(c: CaptureResolution, mode: CaptureMode) -> Self {
        Self {
            format: format!("{:?}", c.format).to_lowercase(),
            bounds: c.bounds,
            asset_url: c.asset_url,
            capture_id: c.capture_id,
            captured_at_ms: c.captured_at_ms,
            mode,
        }
    }
}

impl From<CaptureResolution> for CaptureResolutionDto {
    fn from(c: CaptureResolution) -> Self {
        Self::with_mode(c, CaptureMode::Image)
    }
}

/// Wire shape for the response to `request_commit`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitResponse {
    /// The commit outcome.
    pub outcome: CommitOutcome,
}

/// Wrapper for typed IPC responses. The error variant is the wire shape for
/// `PlatformError` and the success variant carries a payload type.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum IpcResponse<T> {
    /// Success.
    Ok {
        /// Payload.
        data: T,
    },
    /// Failure.
    Err {
        /// Wire-shaped error.
        error: PlatformError,
    },
}

impl<T> IpcResponse<T> {
    /// Convert a `Result` into the wire shape.
    pub fn from_result(result: Result<T, PlatformError>) -> Self {
        match result {
            Ok(data) => Self::Ok { data },
            Err(error) => Self::Err { error },
        }
    }
}

/// IPC error sentinel used for protocol-level errors (e.g. unknown command).
/// Distinct from [`PlatformError`] which describes application failures.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IpcError {
    /// The command name is not registered.
    UnknownCommand,
    /// The payload could not be deserialised.
    BadPayload,
    /// The command exists but is not enabled in this build (e.g. a Linux stub).
    NotAvailable,
}

impl std::fmt::Display for IpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let label = match self {
            Self::UnknownCommand => "unknown command",
            Self::BadPayload => "bad payload",
            Self::NotAvailable => "not available",
        };
        f.write_str(label)
    }
}

impl std::error::Error for IpcError {}

/// User-driven intent captured by the tray or global shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureIntent {
    /// Capture a region the user selects on the overlay.
    Region,
    /// Capture the full virtual desktop.
    FullScreen,
}

/// Which product a capture request produces.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    /// A still PNG capture. The default for every existing entry point.
    #[default]
    Image,
    /// A region video recording (issue #84).
    Video,
}

/// Wire shape for `RequestCapture` IPC.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestCaptureIntent {
    /// Which capture to initiate.
    pub intent: CaptureIntent,
    /// Which product the capture produces. Defaults to a still image so
    /// older callers keep their behaviour.
    #[serde(default)]
    pub mode: CaptureMode,
}

/// Wire shape for `RequestCommit` IPC - the frontend confirms the commit
/// policy (clipboard, shelf, save-as) and the Rust core returns the
/// `CommitOutcome`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestCommitIntent {
    /// Final physical crop.
    pub crop: PhysicalBounds,
    /// Final annotation list to flatten onto the frozen framebuffer.
    /// Empty when the user committed without annotations.
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    /// Whether to retain the capture on the shelf.
    pub to_shelf: bool,
    /// Whether to copy the flattened PNG to the clipboard.
    pub to_clipboard: bool,
    /// Whether to invoke the native Save As dialog.
    #[serde(default)]
    pub save_as: bool,
}

/// Wire shape for `RequestCommit` IPC - the Rust core confirms the commit
/// policy and returns the outcome.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitRequest {
    /// Final physical crop.
    pub crop: PhysicalBounds,
    /// Final annotation list to flatten onto the frozen framebuffer.
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    /// Whether to retain the capture on the shelf.
    pub to_shelf: bool,
    /// Whether to copy the flattened PNG to the clipboard.
    pub to_clipboard: bool,
    /// Whether to invoke the native Save As dialog.
    #[serde(default)]
    pub save_as: bool,
}

/// Outcome of a commit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitOutcome {
    /// Capture id (UUID v4) assigned by the Rust core.
    pub capture_id: String,
    /// Shelf entry id, if `to_shelf` was true and the commit succeeded.
    /// When the commit fails the field is `None`; the shelf never sees
    /// a card for a failed commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shelf_id: Option<String>,
    /// Path the PNG was written to, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub png_path: Option<String>,
    /// PNG byte length, for diagnostics.
    pub png_bytes: u64,
    /// Total cache-entry size on disk (PNG + bitmap + metadata +
    /// manifest). Populated only when the entry was published.
    #[serde(default)]
    pub size_bytes: u64,
    /// Wall-clock millis when the cache entry became durable.
    #[serde(default)]
    pub created_at_ms: i64,
}

/// Wire shape for `update_cache_metadata` IPC. The frontend sends the
/// shelf id and the new editable metadata; the Rust core rewrites the
/// `metadata.json` file atomically and updates the in-memory snapshot.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCacheMetadataRequest {
    /// Shelf card id whose metadata should be replaced.
    pub shelf_id: ShelfId,
    /// New metadata body.
    pub metadata: CacheEntryMetadata,
}

/// Wire shape for `dismiss_cache_entry` IPC. Removes a shelf card and
/// attempts to delete the underlying cache entry. The Rust core rejects
/// the dismissal when the entry has any active locks other than the
/// `Shelf` owner the dismissal itself releases.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DismissCacheEntryRequest {
    /// Shelf card id to dismiss.
    pub shelf_id: ShelfId,
}

/// Wire shape for `dismiss_cache_entry` IPC response.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DismissCacheEntryResponse {
    /// True when the entry was fully removed from the cache.
    pub removed: bool,
    /// Diagnostic string. One of `"removed"`, `"still_locked"`,
    /// `"unknown_shelf_id"`.
    pub reason: String,
}

/// Snapshot of the current shelf state returned by `get_shelf_snapshot`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ShelfSnapshot {
    /// Most-recently-committed cache entry, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<crate::cache::CacheEntry>,
    /// Computed placement for the shelf window. Always populated when
    /// an entry is present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<ShelfPosition>,
    /// Active lock owners on the current entry. Empty when no card is
    /// visible.
    #[serde(default)]
    pub locks: Vec<LockOwner>,
}

/// A snapshot of the current session state for the UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshot {
    /// Current session state.
    pub state: SessionState,
    /// Last capture resolution, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_capture: Option<CaptureResolution>,
    /// Selection the overlay most recently reported, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<PhysicalBounds>,
}

/// Wire shape for the `request_capture` response. Carries the capture
/// metadata and the structured diagnostics record for telemetry.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureResponse {
    /// Capture resolution (DTO shape for the frontend).
    pub capture: CaptureResolutionDto,
    /// Diagnostics record for the capture. `None` if the orchestrator has
    /// not stamped a record yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<CaptureDiagnostics>,
}

/// Wire shape for the `request_cancel` response. The `action` field is a
/// stable string the frontend uses to drive the visual state.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelOutcome {
    /// Stable action label - one of "selection_cleared", "session_cancelled",
    /// or "noop".
    pub action: String,
    /// Updated session snapshot after the cancel has been processed.
    pub snapshot: SessionSnapshot,
}

/// Wire shape for the `start_shelf_drag` IPC. The frontend only names
/// the shelf card being dragged (issue #63); the Rust core resolves the
/// committed cache entry and builds the OLE `DragRequest` itself, so
/// the heavy PNG / BGRA bytes never cross the IPC boundary. The Rust
/// side retains the file handle for the full synchronous OLE drag loop.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartShelfDragIntent {
    /// Shelf id of the card being dragged. Must reference a committed
    /// cache entry; the entry holds a `Drag` lock for the duration of
    /// the synchronous drag loop.
    pub shelf_id: ShelfId,
    /// Whether to dismiss the originating shelf card on a successful
    /// drop. The default is `true` so the tray does not accumulate
    /// accepted cards.
    #[serde(default = "default_dismiss")]
    pub dismiss_on_accepted: bool,
}

fn default_dismiss() -> bool {
    true
}

/// Wire shape for the `start_shelf_drag` response. Carries the terminal
/// outcome of the OLE drag and the diagnostics record. The
/// `should_dismiss` field is the frontend's hint — the Rust side
/// computes it from the configured policy and the outcome.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartShelfDragResult {
    /// Terminal outcome.
    pub outcome: DragOutcome,
    /// Diagnostics record. Always present so the UI can log telemetry.
    pub diagnostics: DragDiagnostics,
    /// Whether the originating shelf card should be dismissed. Only
    /// `true` when the policy was `dismiss_on_accepted` and the outcome
    /// was `Accepted`.
    pub should_dismiss: bool,
}

/// Structured capture diagnostics. Returned alongside the
/// `CaptureResolution` so the frontend can drive its loading spinner and the
/// telemetry layer can attribute latency without inspecting log lines.
///
/// The struct never includes captured pixel bytes, clipboard content, or
/// file paths outside the application cache root.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureDiagnostics {
    /// Stable capture id (matches `CaptureResolution::capture_id`).
    pub capture_id: String,
    /// Wall-clock millisecond timestamp at which the capture request started.
    pub capture_started_at_ms: i64,
    /// Wall-clock millisecond timestamp at which the capture pipeline returned.
    pub capture_completed_at_ms: i64,
    /// Elapsed milliseconds from request start to capture complete.
    pub capture_duration_ms: i64,
    /// Wall-clock millisecond timestamp at which the overlay became visible.
    pub overlay_visible_at_ms: Option<i64>,
    /// Total latency (capture complete -> overlay visible). Populated after
    /// the overlay is shown; None during the capturing phase.
    pub capture_to_overlay_ms: Option<i64>,
    /// Identifier of the monitor captured (or "virtual-desktop" if stitched).
    pub monitor_id: String,
    /// Resolution the capture pipeline reported.
    pub bounds: PhysicalBounds,
    /// Stable failure discriminant, if the capture failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_kind: Option<String>,
}

impl CaptureDiagnostics {
    /// Build a fresh diagnostics record at capture-request time.
    pub fn started(
        capture_id: impl Into<String>,
        monitor_id: impl Into<String>,
        bounds: PhysicalBounds,
        started_at_ms: i64,
    ) -> Self {
        Self {
            capture_id: capture_id.into(),
            capture_started_at_ms: started_at_ms,
            capture_completed_at_ms: 0,
            capture_duration_ms: 0,
            overlay_visible_at_ms: None,
            capture_to_overlay_ms: None,
            monitor_id: monitor_id.into(),
            bounds,
            failure_kind: None,
        }
    }

    /// Mark the capture as completed and compute the duration.
    pub fn completed(mut self, completed_at_ms: i64) -> Self {
        self.capture_completed_at_ms = completed_at_ms;
        self.capture_duration_ms = completed_at_ms.saturating_sub(self.capture_started_at_ms);
        self
    }

    /// Mark the overlay as visible and compute the capture-to-overlay
    /// latency.
    pub fn overlay_visible(mut self, overlay_at_ms: i64) -> Self {
        self.overlay_visible_at_ms = Some(overlay_at_ms);
        if self.capture_completed_at_ms > 0 {
            self.capture_to_overlay_ms =
                Some(overlay_at_ms.saturating_sub(self.capture_completed_at_ms));
        }
        self
    }

    /// Record a failure discriminant. Use only the categorical kind string
    /// (e.g. `"capture_unavailable"`) - never the raw error message.
    pub fn failed(mut self, kind: impl Into<String>) -> Self {
        self.failure_kind = Some(kind.into());
        self
    }
}

/// Wire shape for the shelf preferences snapshot returned by
/// `get_shelf_preferences`. Mirrors [`ShelfPreferences`] exactly so the
/// frontend can hold an exact replica in its settings store.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfPreferencesDto {
    /// Schema version.
    pub schema_version: u32,
    /// Anchor corner.
    pub corner: crate::shelf_preferences::ShelfCorner,
    /// Optional target monitor id.
    #[serde(default)]
    pub target_monitor_id: Option<String>,
    /// Inset from the work-area edges in physical pixels.
    pub margin_px: u32,
    /// Whether cards auto-dismiss.
    pub auto_dismiss_enabled: bool,
    /// Per-card lifetime in seconds.
    pub lifetime_seconds: u64,
    /// Visible card count.
    pub visible_card_count: u32,
    /// Whether the per-card countdown is shown.
    pub show_countdown: bool,
}

impl From<ShelfPreferences> for ShelfPreferencesDto {
    fn from(p: ShelfPreferences) -> Self {
        Self {
            schema_version: p.schema_version,
            corner: p.corner,
            target_monitor_id: p.target_monitor_id,
            margin_px: p.margin_px,
            auto_dismiss_enabled: p.auto_dismiss_enabled,
            lifetime_seconds: p.lifetime_seconds,
            visible_card_count: p.visible_card_count,
            show_countdown: p.show_countdown,
        }
    }
}

impl From<ShelfPreferencesDto> for ShelfPreferences {
    fn from(p: ShelfPreferencesDto) -> Self {
        Self {
            schema_version: p.schema_version,
            corner: p.corner,
            target_monitor_id: p.target_monitor_id,
            margin_px: p.margin_px,
            auto_dismiss_enabled: p.auto_dismiss_enabled,
            lifetime_seconds: p.lifetime_seconds,
            visible_card_count: p.visible_card_count,
            show_countdown: p.show_countdown,
        }
    }
}

/// Wire shape for the `update_shelf_preferences` IPC. The frontend
/// sends the new full preferences body; the Rust core sanitizes and
/// persists.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateShelfPreferencesRequest {
    /// New preferences. Sanitized on receipt so out-of-range numbers
    /// are clamped and unknown enum variants fall back to the
    /// default.
    pub preferences: ShelfPreferencesDto,
    /// When true, the new settings are applied to running shelves
    /// without waiting for the debounced disk write. The frontend
    /// sets this when the user releases a slider (live preview is
    /// already in place via the `corner` change; commit triggers the
    /// persistence).
    #[serde(default)]
    pub commit: bool,
}

// ---------------------------------------------------------------------------
// Tracer 14: hotkey bindings + status payload, plus the secondary-
// launch intent that the single-instance plugin re-emits on the
// resident window when a second copy of the binary is launched.
// ---------------------------------------------------------------------------

/// Wire shape for the persisted hotkey bindings document. Mirrors
/// [`crate::hotkey::HotkeyBindings`] exactly so the frontend can
/// hold an exact replica in its settings store.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyBindingsDto {
    /// Schema version. Bumped when the wire shape changes
    /// incompatibly.
    pub schema_version: u32,
    /// Region-capture shortcut. `None` = unbound.
    pub region_capture: Option<String>,
    /// Full-screen capture shortcut. `None` = unbound.
    pub full_screen_capture: Option<String>,
    /// Shelf-toggle shortcut. `None` = unbound.
    pub shelf_toggle: Option<String>,
    /// Whether the user has paused global shortcuts. Persisted so
    /// a paused app boots back into the paused state.
    #[serde(default)]
    pub paused: bool,
}

/// Wire shape for the `update_hotkey_bindings` IPC. The frontend
/// sends the full new bindings body; the Rust core sanitizes and
/// persists.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateHotkeyBindingsRequest {
    /// New bindings body. Sanitized on receipt so malformed strings
    /// round-trip to `None`.
    pub bindings: HotkeyBindingsDto,
    /// When true, the new bindings are applied to the running
    /// registry without waiting for the debounced disk write. The
    /// frontend sets this when the user releases a hotkey-capture
    /// input.
    #[serde(default)]
    pub commit: bool,
}

/// Wire shape for the registry status returned by
/// `get_hotkey_status`. Surfaces paused state and the most recent
/// registration error so the settings UI can render an actionable
/// message.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyRegistryStatusDto {
    /// Whether global shortcuts are currently registered. False
    /// when paused OR after a registration failure.
    pub active: bool,
    /// Whether the user has paused global shortcuts.
    pub paused: bool,
    /// Most recent registration error message. `None` when the
    /// registry is happy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    /// Conflicting action id when `last_error` is a bind conflict.
    /// One of `"region_capture"`, `"full_screen_capture"`,
    /// `"shelf_toggle"`. `None` when no specific action is to blame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflicting_action: Option<String>,
}

/// Intent that the secondary launch sends to the resident
/// instance. The Rust core maps each variant onto the same
/// handlers the tray menu and global shortcuts use, so all entry
/// points reach the same workflow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SecondaryLaunchIntent {
    /// Default activation: no specific intent. The resident
    /// instance just focuses its window.
    Default,
    /// Trigger a region capture workflow in the resident instance.
    CaptureRegion,
    /// Trigger a full-screen capture workflow in the resident
    /// instance.
    CaptureFullScreen,
    /// Trigger a region video recording workflow in the resident
    /// instance (issue #84).
    RecordRegion,
    /// Show the shelf history in the resident instance.
    ShelfHistory,
    /// Open the settings panel in the resident instance.
    OpenSettings,
}

// ---------------------------------------------------------------------------
// Tracer 13: cache policy, statistics, and clear-cache IPC.
// ---------------------------------------------------------------------------

/// Wire shape for the cache policy snapshot returned by
/// `get_cache_policy`. Mirrors [`CachePolicy`] exactly so the frontend
/// can hold an exact replica in its settings store.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CachePolicyDto {
    /// Schema version.
    pub schema_version: u32,
    /// Upper bound on total cache bytes.
    pub max_bytes: u64,
    /// Upper bound on entry count.
    pub max_entries: u32,
    /// Upper bound on entry age in milliseconds.
    pub max_age_ms: i64,
    /// Hysteresis ratio, in `(0, 1]`.
    pub low_water_ratio: f32,
    /// Periodic sweep interval in milliseconds.
    pub sweep_interval_ms: i64,
    /// Whether the cache is purged on graceful exit.
    pub purge_on_exit: bool,
}

impl From<CachePolicy> for CachePolicyDto {
    fn from(p: CachePolicy) -> Self {
        Self {
            schema_version: p.schema_version,
            max_bytes: p.max_bytes,
            max_entries: p.max_entries,
            max_age_ms: p.max_age_ms,
            low_water_ratio: p.low_water_ratio,
            sweep_interval_ms: p.sweep_interval_ms,
            purge_on_exit: p.purge_on_exit,
        }
    }
}

impl From<CachePolicyDto> for CachePolicy {
    fn from(p: CachePolicyDto) -> Self {
        Self {
            schema_version: p.schema_version,
            max_bytes: p.max_bytes,
            max_entries: p.max_entries,
            max_age_ms: p.max_age_ms,
            low_water_ratio: p.low_water_ratio,
            sweep_interval_ms: p.sweep_interval_ms,
            purge_on_exit: p.purge_on_exit,
        }
    }
}

/// Wire shape for the `update_cache_policy` IPC. The frontend sends the
/// new full policy body; the Rust core sanitizes and persists.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCachePolicyRequest {
    /// New policy. Sanitized on receipt so out-of-range numbers are
    /// clamped and unknown fields fall back to the default.
    pub policy: CachePolicyDto,
}

/// Wire shape for the `get_cache_stats` IPC response. The struct
/// contains the in-memory snapshot of the cache's usage.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheStatsResponse {
    /// Statistics payload.
    pub stats: CacheStats,
}

/// Wire shape for the `clear_cache` IPC. Returns the sweep outcome so
/// the UI can show "reclaimed N bytes" feedback.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClearCacheResponse {
    /// Outcome of the manual clear pass.
    pub outcome: SweepOutcome,
}

// ---------------------------------------------------------------------------
// Tracer 05: native Save As IPC (Ctrl+S).
// ---------------------------------------------------------------------------

/// Wire shape for the `save_capture_as` IPC. The frontend assembles
/// the request from the active crop + annotation list + a suggested
/// filename. The Rust core flattens the crop + annotations, opens
/// the native Save As dialog, and writes the PNG to the user-chosen
/// path. Categorical kind strings only — never raw file paths (see
/// AGENTS.md §9).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveCaptureAsRequest {
    /// Active revision source, when saving from the screenshot editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_shelf_id: Option<String>,
    /// Final physical crop. Required for a capture-session save; must be
    /// absent for a revision save, which always exports the whole source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<PhysicalBounds>,
    /// Annotations to flatten onto the frozen crop before encoding.
    /// Empty list yields the bare framebuffer (no text / blur / arrows).
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    /// Default filename suggested in the dialog (e.g. `capture.png`).
    pub suggested_filename: String,
}

/// Where a save-as request takes its pixels from. Built by
/// [`SaveCaptureAsRequest::source`], which is the only place the
/// shelf-id / crop combination rules live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveAsSource {
    /// The in-progress capture session, cropped to `crop`.
    Session {
        /// Physical crop to export.
        crop: PhysicalBounds,
    },
    /// The full image of a revision open in the editor.
    Revision {
        /// Shelf id of the revision; the id is copied from the request.
        shelf_id: String,
    },
}

impl SaveCaptureAsRequest {
    /// Resolve which pixels this request exports, rejecting combinations
    /// that would otherwise be silently ignored (a crop sent with a
    /// revision, or a session save with no usable crop).
    pub fn source(&self) -> Result<SaveAsSource, PlatformError> {
        use crate::error::PlatformErrorKind;
        match (&self.source_shelf_id, self.crop) {
            (Some(shelf_id), None) => Ok(SaveAsSource::Revision {
                shelf_id: shelf_id.clone(),
            }),
            (Some(_), Some(_)) => Err(PlatformError::new(
                PlatformErrorKind::InvalidPayload,
                "crop is not supported for revision saves",
            )),
            (None, Some(crop)) => {
                crop.validate().map_err(|_| {
                    PlatformError::new(PlatformErrorKind::InvalidPayload, "empty save-as bounds")
                })?;
                Ok(SaveAsSource::Session { crop })
            }
            (None, None) => Err(PlatformError::new(
                PlatformErrorKind::InvalidPayload,
                "save-as needs a crop when no revision is open",
            )),
        }
    }
}

/// Wire shape for the `save_capture_as` IPC response. Mirrors the
/// `SaveShelfCardAsResponse` so the frontend can share the feedback
/// surface. `path` is `None` when the user cancelled the dialog;
/// `png_bytes` is `0` in that case.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveCaptureAsResponse {
    /// Absolute path the user chose. `None` when the dialog was
    /// cancelled. Set only in the success variant — categorical
    /// error kinds never expose the path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Number of PNG bytes written. Zero on cancel.
    pub png_bytes: u64,
}

// ---------------------------------------------------------------------------
// Tracer 10: reopen / non-destructive revision IPC.
// ---------------------------------------------------------------------------

/// Wire shape for the `open_revision` IPC. The frontend sends the
/// shelf id of the entry to reopen; the Rust core acquires the
/// `Editor` lock, reads `revision.json` (or falls back to the flat
/// PNG when the sidecar is missing / unparseable), and returns a
/// `RevisionContext` for the editor to seed itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenRevisionIntent {
    /// Shelf card id of the entry to reopen.
    pub shelf_id: ShelfId,
}

/// Wire shape for the `open_revision` IPC response. Mirrors the
/// `RevisionContext` exactly so the frontend can hold an exact
/// replica in its editor store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenRevisionResult {
    /// The restored editor scene (PNG path + revision metadata +
    /// locks + loader status).
    pub context: RevisionContext,
}

/// Wire shape for the `commit_revision` IPC. The frontend assembles
/// the final annotation list + style state + badge counter and the
/// Rust core re-runs the two-phase commit to produce a new cache
/// entry whose `capture_id` is distinct from the source. The
/// source entry's assets remain untouched — the issue's
/// "Cancellation does not mutate original assets" and "Commit
/// creates a distinct revised capture and card" acceptance
/// criteria.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitRevisionIntent {
    /// Shelf id of the source entry (the one being revised).
    pub shelf_id: ShelfId,
    /// Final annotation list to flatten onto the source PNG.
    /// Empty when the user committed without changes.
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    /// Badge counter at the moment of commit. The source entry's
    /// `revision.json` is updated with this value so a future
    /// reopen starts at the same point.
    pub badge_counter: u32,
    /// Active draw tool at the moment of commit. Persisted to
    /// the source entry's `revision.json`.
    pub active_tool: AnnotationTool,
    /// Active color at the moment of commit.
    pub active_color: crate::annotation::AnnotationColor,
    /// Active stroke width at the moment of commit.
    pub active_stroke: crate::annotation::AnnotationStroke,
    /// Updated user-authored metadata (title / note / tags). The
    /// Rust core persists this to `metadata.json` on the source
    /// entry on commit success.
    pub metadata: CacheEntryMetadata,
    /// Whether to copy the revised PNG to the clipboard.
    #[serde(default)]
    pub to_clipboard: bool,
}

/// Wire shape for the `commit_revision` IPC response. Mirrors
/// `CommitResponse` so the frontend can share the same toast /
/// shelf-update flow. The `shelf_id` is the **new** entry's id —
/// the source entry keeps its original shelf id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitRevisionResult {
    /// The new entry's commit outcome (shelves it on the queue,
    /// publishes the `pixelgrab://shelf-queue-updated` event).
    pub outcome: CommitOutcome,
}

/// Wire shape for the `cancel_revision` IPC. The frontend sends the
/// shelf id of the entry whose `Editor` lock should be released; the
/// Rust core releases the lock and returns to `Idle`. The source
/// entry's assets remain untouched.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelRevisionIntent {
    /// Shelf id of the entry whose reopen session should be
    /// cancelled.
    pub shelf_id: ShelfId,
}

/// Wire shape for the `cancel_revision` IPC response. The `cancelled`
/// flag is `true` when an `Editor` lock was released; `false` when
/// no reopen session was active for the given shelf id. The
/// `reason` carries a stable categorical label.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelRevisionResult {
    /// True when the `Editor` lock was released.
    pub cancelled: bool,
    /// Stable diagnostic label. One of `"cancelled"`,
    /// `"no_active_revision"`.
    pub reason: String,
}

/// Wire shape for the `update_revision` IPC. Optional path for
/// persisting the in-progress editor scene to the source entry's
/// `revision.json` without committing. Used when the user wants
/// to save their work-in-progress and resume later. The frontend
/// drives this from a debounced handler on every annotation
/// change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRevisionIntent {
    /// Shelf id of the entry whose in-progress revision is being
    /// written.
    pub shelf_id: ShelfId,
    /// New revision metadata to persist.
    pub revision: RevisionMetadata,
}

/// Wire shape for the `update_revision` IPC response. Returns the
/// persisted revision metadata so the frontend can confirm the
/// write succeeded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRevisionResult {
    /// The persisted revision metadata (sanitized so the
    /// schema_version is the current one).
    pub revision: RevisionMetadata,
}

#[cfg(test)]
mod save_as_source_tests {
    use super::*;
    use crate::error::PlatformErrorKind;

    fn request(shelf: Option<&str>, crop: Option<PhysicalBounds>) -> SaveCaptureAsRequest {
        SaveCaptureAsRequest {
            source_shelf_id: shelf.map(str::to_string),
            crop,
            annotations: vec![],
            suggested_filename: "capture.png".to_string(),
        }
    }

    #[test]
    fn revision_save_takes_the_whole_source_and_no_crop() {
        let source = request(Some("shelf-1"), None)
            .source()
            .expect("revision source");
        assert_eq!(
            source,
            SaveAsSource::Revision {
                shelf_id: "shelf-1".into()
            }
        );
    }

    #[test]
    fn revision_save_rejects_a_crop_it_would_silently_ignore() {
        let crop = PhysicalBounds::from_xywh(0, 0, 10, 10);
        let err = request(Some("shelf-1"), Some(crop))
            .source()
            .expect_err("crop must not be accepted for revision saves");
        assert_eq!(err.kind, PlatformErrorKind::InvalidPayload);
    }

    #[test]
    fn session_save_uses_its_crop() {
        let crop = PhysicalBounds::from_xywh(5, 6, 20, 30);
        let source = request(None, Some(crop)).source().expect("session source");
        assert_eq!(source, SaveAsSource::Session { crop });
    }

    #[test]
    fn session_save_requires_a_crop() {
        let err = request(None, None)
            .source()
            .expect_err("session saves need a crop");
        assert_eq!(err.kind, PlatformErrorKind::InvalidPayload);
    }

    #[test]
    fn session_save_rejects_an_empty_crop() {
        let crop = PhysicalBounds::from_xywh(0, 0, 0, 10);
        let err = request(None, Some(crop))
            .source()
            .expect_err("empty crop must be rejected");
        assert_eq!(err.kind, PlatformErrorKind::InvalidPayload);
    }
}
