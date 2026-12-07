//! Window display affinity (issue #84).
//!
//! The recording controls must never appear inside the recording they
//! control. `WDA_EXCLUDEFROMCAPTURE` asks Windows to leave a window out of
//! Windows Graphics Capture and DXGI duplication. Windows 10 releases
//! before 2004 ignore the flag; that is a platform limitation.

/// `WDA_EXCLUDEFROMCAPTURE`: the window is excluded from screen capture.
const WDA_EXCLUDEFROMCAPTURE: u32 = 0x0000_0011;

#[link(name = "user32")]
extern "system" {
    fn SetWindowDisplayAffinity(hwnd: isize, dwaffinity: u32) -> i32;
}

/// Exclude a window from screen capture. Returns `false` when Windows
/// refuses the flag, for example when called off the window's own thread.
///
/// Call this on the thread that owns `hwnd`, which for Tauri windows is the
/// main thread.
pub fn exclude_from_capture(hwnd: isize) -> bool {
    // SAFETY: `SetWindowDisplayAffinity` takes the handle by value and only
    // sets a flag on it; a stale or foreign handle makes the call fail with
    // an error code rather than touching memory.
    unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0 }
}
