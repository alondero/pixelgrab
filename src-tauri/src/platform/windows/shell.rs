//! Shell hand-off for shelf media (issue #84).
//!
//! A recording's MP4 opens in the user's default video player through the
//! shell's `open` verb, and is copied to the clipboard as a file list so
//! Explorer and file-aware applications paste the video itself.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use pixelgrab_contracts::{PlatformError, PlatformErrorKind, PlatformResult};

/// `SW_SHOWNORMAL`: activate and display the application's window.
const SW_SHOWNORMAL: i32 = 1;

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        hwnd: isize,
        operation: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show_command: i32,
    ) -> *mut c_void;
}

/// Open `path` with its default application. Errors are categorical and
/// never include the path.
///
/// Call this on a thread with COM initialised, such as Tauri's main thread,
/// because the shell may activate a COM handler for the file type.
pub fn open_with_default_app(path: &Path) -> PlatformResult<()> {
    require_file(path)?;
    let file = wide(path.as_os_str());
    let verb = wide(std::ffi::OsStr::new("open"));
    // SAFETY: `verb` and `file` are NUL-terminated UTF-16 buffers that
    // outlive the call; the remaining pointers are null, which the API
    // accepts, and the window handle is the "no owner" value 0.
    let result = unsafe {
        ShellExecuteW(
            0,
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // Values above 32 mean success; lower values are documented error codes.
    if result as isize > 32 {
        Ok(())
    } else {
        Err(PlatformError::new(PlatformErrorKind::Io, "open_failed"))
    }
}

/// Publish `path` to the clipboard as a one-entry file list (`CF_HDROP`).
pub fn publish_file_list(path: &Path) -> PlatformResult<()> {
    require_file(path)?;
    let mut clipboard = arboard::Clipboard::new().map_err(|_| {
        PlatformError::new(
            PlatformErrorKind::CaptureUnavailable,
            "clipboard unavailable",
        )
    })?;
    clipboard
        .set()
        .file_list(&[path])
        .map_err(|_| PlatformError::new(PlatformErrorKind::Io, "clipboard file write failed"))
}

fn require_file(path: &Path) -> PlatformResult<()> {
    if path.is_file() {
        Ok(())
    } else {
        Err(PlatformError::new(
            PlatformErrorKind::Io,
            "delivery_file_missing",
        ))
    }
}

fn wide(value: &std::ffi::OsStr) -> Vec<u16> {
    value.encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_files_are_refused_without_their_path() {
        let missing = Path::new("C:/definitely/not/here/capture.mp4");
        for err in [
            open_with_default_app(missing).unwrap_err(),
            publish_file_list(missing).unwrap_err(),
        ] {
            assert_eq!(err.kind, PlatformErrorKind::Io);
            assert!(!err.message.contains("definitely"));
        }
    }

    #[test]
    fn wide_strings_are_nul_terminated() {
        assert_eq!(wide(std::ffi::OsStr::new("ab")), vec![97, 98, 0]);
    }
}
