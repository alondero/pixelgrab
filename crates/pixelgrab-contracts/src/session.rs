//! Capture-session lifecycle states. See the parent spec section "capture-session
//! lifecycle".

use serde::{Deserialize, Serialize};

/// High-level state of the capture session. New capture requests must not
/// interleave with an active session; the orchestrator transitions sequentially
/// and rejects out-of-order transitions with `InvalidSessionState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// No overlay is shown. The overlay is pre-built and hidden.
    Idle,
    /// Native capture is running against all monitor framebuffers.
    Capturing,
    /// Frame captured, overlay is about to be shown.
    Ready,
    /// User is selecting a region and/or editing annotations.
    Selecting,
    /// Committing/cancelling cleanup is in progress.
    Committing,
    /// Cleanup in progress (overlay being hidden, locks released).
    Cleanup,
    /// A shelf entry is loaded into the editor for non-destructive
    /// editing. Tracer-10. The source entry holds a `Shelf` +
    /// `Editor` lock pair; the original card stays on the shelf.
    /// A new capture request is rejected with `InvalidSessionState`,
    /// matching the existing overlap guard.
    Reopening,
    /// A revision commit is in flight (the user accepted the edit).
    /// Same overlap guard as `Committing`: any second capture or
    /// second revision commit is rejected.
    RevisionCommitting,
    /// A region recording is writing frames. The freeze overlay is hidden
    /// and the still capture it showed has been released. Captures and
    /// shelf reopens are rejected until the recording ends.
    Recording,
    /// The active recording is suspended; frames are discarded and the
    /// elapsed time is frozen. Same overlap guard as `Recording`.
    Paused,
    /// The recording was stopped and its MP4 is being finalized and
    /// committed to the cache. Ends in `Cleanup` whether or not the commit
    /// succeeds.
    Finalizing,
}

impl SessionState {
    /// Whether the session is currently busy (not `Idle`).
    pub fn is_busy(&self) -> bool {
        !matches!(self, Self::Idle)
    }

    /// Whether a region recording owns the session (`Recording`, `Paused`,
    /// or `Finalizing`). Captures and reopens requested in these states are
    /// rejected with a notice on the recording bar.
    pub fn is_recording(&self) -> bool {
        matches!(self, Self::Recording | Self::Paused | Self::Finalizing)
    }

    /// Returns the legal next states for the current state.
    pub fn allowed_next(&self) -> &'static [SessionState] {
        match self {
            Self::Idle => &[Self::Capturing, Self::Reopening],
            Self::Capturing => &[Self::Ready, Self::Cleanup],
            Self::Ready => &[Self::Selecting, Self::Committing, Self::Cleanup],
            Self::Selecting => &[Self::Committing, Self::Cleanup, Self::Recording],
            Self::Committing => &[Self::Cleanup],
            Self::Cleanup => &[Self::Idle],
            Self::Reopening => &[Self::RevisionCommitting, Self::Cleanup, Self::Idle],
            Self::RevisionCommitting => &[Self::Cleanup, Self::Idle, Self::Reopening],
            Self::Recording => &[Self::Paused, Self::Finalizing, Self::Cleanup],
            Self::Paused => &[Self::Recording, Self::Finalizing, Self::Cleanup],
            Self::Finalizing => &[Self::Cleanup],
        }
    }
}

/// A concrete state transition request. The orchestrator validates that the
/// target state is in `allowed_next()` before applying.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTransition {
    /// Target state.
    pub to: SessionState,
    /// Monotonic reason code (e.g. user pressed Escape, IPC commit).
    pub reason: SessionTransitionReason,
}

/// Reason codes for session transitions. Stable for telemetry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionTransitionReason {
    /// Capture requested via tray or shortcut.
    CaptureRequested,
    /// Native capture finished.
    CaptureComplete,
    /// Native capture failed.
    CaptureFailed,
    /// Overlay shown to the user.
    OverlayShown,
    /// User pressed Escape without an active selection.
    Cancelled,
    /// User pressed Enter.
    CommitRequested,
    /// User selected commit-to-clipboard-only.
    ClipboardOnlyRequested,
    /// User selected Save As.
    SaveAsRequested,
    /// Cleanup complete.
    CleanupComplete,
    /// Internal invariant violation forced a reset.
    Reset,
    /// User directed the resident process to reopen a shelf entry.
    /// Tracer-10. Transitions `Idle -> Reopening`.
    ReopenRequested,
    /// User pressed Enter on a reopened shelf entry (commit the
    /// revision). Tracer-10. Transitions `Reopening -> RevisionCommitting`.
    RevisionCommitRequested,
    /// User cancelled the reopen session (Escape). Tracer-10.
    /// Transitions `Reopening -> Idle`.
    RevisionCancelled,
    RevisionResumed,
    /// User pressed Record on a selected region. `Selecting -> Recording`.
    RecordingStarted,
    /// User paused the active recording. `Recording -> Paused`.
    RecordingPaused,
    /// User resumed a paused recording. `Paused -> Recording`.
    RecordingResumed,
    /// User stopped the recording to keep it.
    /// `Recording | Paused -> Finalizing`.
    RecordingStopRequested,
    /// User discarded the recording. `Recording | Paused -> Cleanup`.
    RecordingCancelled,
    /// The finalized recording was committed to the cache.
    /// `Finalizing -> Cleanup`.
    RecordingFinalized,
    /// Starting, encoding, or committing the recording failed.
    /// `Recording | Paused | Finalizing -> Cleanup`.
    RecordingFailed,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_lifecycle_walks_selecting_through_finalizing_to_idle() {
        let path = [
            SessionState::Selecting,
            SessionState::Recording,
            SessionState::Paused,
            SessionState::Recording,
            SessionState::Finalizing,
            SessionState::Cleanup,
            SessionState::Idle,
        ];
        for pair in path.windows(2) {
            assert!(
                pair[0].allowed_next().contains(&pair[1]),
                "{:?} -> {:?} must be legal",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn active_recording_can_be_discarded_through_cleanup() {
        for state in [SessionState::Recording, SessionState::Paused] {
            assert!(state.allowed_next().contains(&SessionState::Cleanup));
        }
        assert_eq!(
            SessionState::Finalizing.allowed_next(),
            &[SessionState::Cleanup]
        );
    }

    #[test]
    fn recording_states_block_capture_and_reopen() {
        for state in [
            SessionState::Recording,
            SessionState::Paused,
            SessionState::Finalizing,
        ] {
            assert!(state.is_busy());
            assert!(state.is_recording());
            assert!(!state.allowed_next().contains(&SessionState::Capturing));
            assert!(!state.allowed_next().contains(&SessionState::Reopening));
        }
        for state in [
            SessionState::Idle,
            SessionState::Selecting,
            SessionState::Reopening,
        ] {
            assert!(!state.is_recording());
        }
    }

    #[test]
    fn recording_states_use_snake_case_wire_ids() {
        assert_eq!(
            serde_json::to_string(&SessionState::Recording).unwrap(),
            "\"recording\""
        );
        assert_eq!(
            serde_json::to_string(&SessionState::Paused).unwrap(),
            "\"paused\""
        );
        assert_eq!(
            serde_json::to_string(&SessionState::Finalizing).unwrap(),
            "\"finalizing\""
        );
    }
}
