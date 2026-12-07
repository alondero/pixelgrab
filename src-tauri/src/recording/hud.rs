//! Recording control window (issue #84).
//!
//! The HUD is a small always-on-top webview that shows the elapsed
//! recording time and the pause / resume / stop controls. It is created
//! when a recording starts and closed when the recording stops, so the
//! user always has a way to end a recording that started from the tray.
//!
//! The window is excluded from screen capture through
//! `WDA_EXCLUDEFROMCAPTURE`, so the controls never appear inside the
//! recording they control.
//!
//! Privacy (AGENTS.md): the HUD reports categorical failures only. The
//! raw Tauri error `Display` can embed window titles and URLs, so it is
//! discarded at the boundary.

use pixelgrab_contracts::{MonitorLayout, PhysicalBounds, RecordingStatus};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewUrl,
    WebviewWindowBuilder,
};

/// Stable label of the recording HUD window.
pub const HUD_LABEL: &str = "recorder";

/// Event carrying a short, non-error notice for the recording HUD to show,
/// such as a capture rejected while recording. The payload is the notice
/// text. `src/lib/recorder/RecordingHud.svelte` mirrors this name.
pub const RECORDING_NOTICE_EVENT: &str = "pixelgrab://recording-notice";

/// Width of the HUD window in logical pixels.
const HUD_WIDTH_LOGICAL: f32 = 320.0;

/// Height of the HUD window in logical pixels.
const HUD_HEIGHT_LOGICAL: f32 = 52.0;

/// Distance between the HUD and the edge of the monitor work area, in
/// logical pixels.
const HUD_MARGIN_LOGICAL: f32 = 16.0;

/// Show the recording HUD for an active recording.
///
/// The window is created on demand and reused for every later recording,
/// so a second recording does not pay the window-creation cost.
pub fn show<R: Runtime>(
    app: &AppHandle<R>,
    status: &RecordingStatus,
    layout: &MonitorLayout,
) -> Result<(), String> {
    let place = placement(status, layout);
    let window = match app.get_webview_window(HUD_LABEL) {
        Some(existing) => existing,
        None => WebviewWindowBuilder::new(app, HUD_LABEL, WebviewUrl::App("recorder.html".into()))
            .title("PixelGrab Recording")
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .visible(false)
            .resizable(false)
            .shadow(false)
            .inner_size(HUD_WIDTH_LOGICAL as f64, HUD_HEIGHT_LOGICAL as f64)
            .build()
            .map_err(|_| "recording hud window creation failed".to_string())?,
    };
    window
        .set_position(PhysicalPosition::new(place.origin.x, place.origin.y))
        .map_err(|_| "recording hud move failed".to_string())?;
    window
        .set_size(PhysicalSize::new(place.size.width, place.size.height))
        .map_err(|_| "recording hud resize failed".to_string())?;
    exclude_from_capture(app, &window);
    window
        .show()
        .map_err(|_| "recording hud show failed".to_string())?;
    Ok(())
}

/// Show a brief notice on the recording HUD without focusing it.
pub fn notify<R: Runtime>(app: &AppHandle<R>, notice: &str) {
    let _ = app.emit_to(HUD_LABEL, RECORDING_NOTICE_EVENT, notice);
}

/// Close the recording HUD. No-op when the window does not exist.
pub fn hide<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(HUD_LABEL) {
        let _ = window.close();
    }
}

/// Physical rectangle of the HUD: bottom-right of the recorded monitor's
/// work area, so it stays visible without covering the recorded region,
/// sized in logical pixels for that monitor's scale factor.
fn placement(status: &RecordingStatus, layout: &MonitorLayout) -> PhysicalBounds {
    let recorded = layout
        .monitors
        .iter()
        .find(|monitor| monitor.id == status.monitor_id);
    let scale = recorded
        .map(|monitor| monitor.scale_factor)
        .filter(|scale| scale.is_finite() && *scale > 0.0)
        .unwrap_or(1.0);
    let width = (HUD_WIDTH_LOGICAL * scale).round() as u32;
    let height = (HUD_HEIGHT_LOGICAL * scale).round() as u32;
    let margin = (HUD_MARGIN_LOGICAL * scale).round() as i32;
    let area = recorded
        .map(|monitor| monitor.work_area)
        .or_else(|| layout.virtual_bounds().map(|b| b.as_top_left_bounds()))
        .unwrap_or_else(|| PhysicalBounds::from_xywh(0, 0, width, height));
    let x = area.origin.x + area.size.width as i32 - width as i32 - margin;
    let y = area.origin.y + area.size.height as i32 - height as i32 - margin;
    PhysicalBounds::from_xywh(x.max(area.origin.x), y.max(area.origin.y), width, height)
}

/// Ask Windows to keep the window out of screen captures.
///
/// The flag is set on the main thread, which owns every Tauri window; the
/// HUD is built from an async command running on a worker thread.
fn exclude_from_capture<R: Runtime>(app: &AppHandle<R>, window: &tauri::WebviewWindow<R>) {
    #[cfg(target_os = "windows")]
    {
        if let Ok(hwnd) = window.hwnd() {
            let hwnd = hwnd.0 as isize;
            let _ = app.run_on_main_thread(move || {
                if !crate::platform::windows::display_affinity::exclude_from_capture(hwnd) {
                    log::warn!("recording hud could not be excluded from capture");
                }
            });
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (app, window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelgrab_contracts::{MonitorDescriptor, RecordingState};

    fn monitor(id: &str, work_area: PhysicalBounds, scale_factor: f32) -> MonitorDescriptor {
        MonitorDescriptor {
            id: id.into(),
            label: id.into(),
            is_primary: false,
            bounds: work_area,
            scale_factor,
            work_area,
        }
    }

    fn status(monitor_id: &str) -> RecordingStatus {
        RecordingStatus {
            recording_id: "rec".into(),
            state: RecordingState::Recording,
            region: PhysicalBounds::from_xywh(0, 0, 64, 64),
            monitor_id: monitor_id.into(),
            duration_ms: 0,
        }
    }

    #[test]
    fn hud_is_sized_in_logical_pixels_for_the_recorded_monitor() {
        let layout = MonitorLayout::new(vec![
            monitor("a", PhysicalBounds::from_xywh(0, 0, 1920, 1040), 1.0),
            monitor("b", PhysicalBounds::from_xywh(1920, 0, 3840, 2100), 1.5),
        ]);
        let place = placement(&status("b"), &layout);
        assert_eq!(place.size.width, (HUD_WIDTH_LOGICAL * 1.5).round() as u32);
        assert_eq!(place.size.height, (HUD_HEIGHT_LOGICAL * 1.5).round() as u32);
        // Bottom-right of monitor b's work area, inset by the scaled margin.
        let margin = (HUD_MARGIN_LOGICAL * 1.5).round() as i32;
        assert_eq!(
            place.origin.x + place.size.width as i32,
            1920 + 3840 - margin
        );
        assert_eq!(place.origin.y + place.size.height as i32, 2100 - margin);
    }

    #[test]
    fn hud_stays_on_a_monitor_left_of_the_primary() {
        let layout = MonitorLayout::new(vec![monitor(
            "left",
            PhysicalBounds::from_xywh(-1920, -200, 1920, 1080),
            1.0,
        )]);
        let place = placement(&status("left"), &layout);
        assert!(place.origin.x >= -1920 && place.origin.x + place.size.width as i32 <= 0);
        assert!(place.origin.y >= -200 && place.origin.y + place.size.height as i32 <= 880);
    }

    #[test]
    fn unknown_monitor_falls_back_to_the_desktop_at_unit_scale() {
        let layout = MonitorLayout::new(vec![monitor(
            "a",
            PhysicalBounds::from_xywh(0, 0, 1920, 1080),
            2.0,
        )]);
        let place = placement(&status("gone"), &layout);
        assert_eq!(place.size.width, HUD_WIDTH_LOGICAL.round() as u32);
    }
}
