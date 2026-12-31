use pixelgrab_contracts::{PlatformError, PlatformErrorKind, PlatformResult};
use tauri::{AppHandle, Emitter, Manager, Runtime};

pub const REVEALED_EVENT: &str = "pixelgrab://companion-revealed";

pub fn reveal<R: Runtime>(handle: &AppHandle<R>) -> PlatformResult<()> {
    let window = handle
        .get_webview_window("main")
        .ok_or_else(|| PlatformError::new(PlatformErrorKind::Io, "editor_window_unavailable"))?;
    window
        .show()
        .and_then(|()| window.unminimize())
        .map_err(|_| PlatformError::new(PlatformErrorKind::Io, "editor_window_show_failed"))?;
    if window.set_focus().is_err() {
        log::warn!("companion window focus failed");
    }
    if let Err(err) = handle.emit(REVEALED_EVENT, ()) {
        log::warn!("companion reveal notification failed: {err}");
    }
    Ok(())
}
