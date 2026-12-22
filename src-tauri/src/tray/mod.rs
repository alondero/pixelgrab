//! Resident tray setup. Tracer 14 establishes the core menu's
//! promised entries (Capture Region, Capture Full Screen, Shelf
//! History, Pause Global Hotkeys, Settings, Exit) and turns the
//! shortcut hints into live labels that mirror the persisted
//! `HotkeyBindings`.
//!
//! ## State machine
//!
//! The tray owns a [`TrayState`] handle that the binary installs
//! during the Tauri setup hook. The handle holds stable
//! references to each menu item and to the tray icon itself, so
//! status changes (pause toggle, registration error, rebind) can
//! update the labels and tooltip in place without rebuilding the
//! menu.
//!
//! ## Single source of truth
//!
//! Capture and shelf actions use the same native dispatcher as global
//! shortcuts and secondary launches. Recent screenshots reveals the companion
//! gallery. The wiring lives in [`crate::singleton`] and [`crate::ipc`].

use std::sync::Arc;

use parking_lot::Mutex;
use tauri::{
    image::Image,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, Runtime, Wry,
};

use pixelgrab_contracts::{
    display_binding, HotkeyAction, HotkeyBindings, HotkeyRegistryStatus, SecondaryLaunchIntent,
};

use crate::hotkey::HotkeyRegistry;

/// Tray menu state. Cheap to clone: every field is pinned behind
/// an `Arc`, so cloning the handle is the same as cloning the
/// installed menu + icon set.
#[derive(Clone)]
pub struct TrayState {
    inner: Arc<TrayInner>,
}

struct TrayInner {
    /// Snapshot of the configured bindings at the moment each
    /// label was rendered. Useful for the diff-based test that
    /// pins "refresh re-renders only on a real change".
    last_bindings: Mutex<HotkeyBindings>,
    /// Strong handle to every menu item the installer created.
    /// Tauri 2 lets a `MenuItem` outlive the parent menu — the
    /// `Arc` here pins it for the process lifetime.
    items: TrayItems,
    /// Strong handle to the tray icon (for `set_tooltip`).
    icon: TrayIcon<Wry>,
}

/// Stable handles to every menu entry the tray installer created.
/// Field order matches `HotkeyAction::ALL` for symmetry with the
/// shortcut-hint code.
struct TrayItems {
    region_capture: MenuItem<Wry>,
    region_recording: MenuItem<Wry>,
    full_screen_capture: MenuItem<Wry>,
    shelf_toggle: MenuItem<Wry>,
    recent_captures: MenuItem<Wry>,
    pause: MenuItem<Wry>,
    settings: MenuItem<Wry>,
    exit: MenuItem<Wry>,
}

/// Install the resident tray icon and menu, then return the
/// handle the rest of the app can use to drive status updates.
/// Free-function form used by the binary's setup hook. Delegates
/// to [`TrayState::install_with_bindings`].
pub fn install_with_bindings(
    app: &AppHandle<Wry>,
    bindings: &HotkeyBindings,
) -> tauri::Result<TrayState> {
    TrayState::install_with_bindings(app, bindings)
}

impl TrayState {
    /// Install the resident tray icon and menu, then return the
    /// handle the rest of the app can use to drive status updates.
    /// Returns the concrete runtime `Wry` items since the binary
    /// always uses Tauri's default runtime.
    pub fn install_with_bindings(
        app: &AppHandle<Wry>,
        bindings: &HotkeyBindings,
    ) -> tauri::Result<TrayState> {
        let items = build_menu(app)?;
        let menu = Menu::with_items(
            app,
            &[
                &items.region_capture,
                &items.region_recording,
                &items.full_screen_capture,
                &items.shelf_toggle,
                &items.recent_captures,
                &items.pause,
                &items.settings,
                &PredefinedMenuItem::separator(app)?,
                &items.exit,
            ],
        )?;
        let tray = TrayIconBuilder::with_id("pixelgrab-tray")
            .icon(icons::idle())
            .tooltip(initial_tooltip(bindings))
            .menu(&menu)
            .on_menu_event(|app, event| match event.id.as_ref() {
                "capture_region" => forward_intent(app, SecondaryLaunchIntent::CaptureRegion),
                "record_region" => forward_intent(app, SecondaryLaunchIntent::RecordRegion),
                "capture_full" => forward_intent(app, SecondaryLaunchIntent::CaptureFullScreen),
                "shelf_history" => forward_intent(app, SecondaryLaunchIntent::ShelfHistory),
                "recent_captures" => {
                    focus_main_window(app);
                    let _ = app.emit("pixelgrab://show-recent", ());
                }
                "pause_hotkeys" => handle_pause_hotkey(app),
                "settings" => forward_intent(app, SecondaryLaunchIntent::OpenSettings),
                "exit" => app.exit(0),
                _ => log::debug!("tray menu ignored: {:?}", event.id),
            })
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click {
                    button,
                    button_state,
                    ..
                } = event
                {
                    if should_capture_from_tray_click(button, button_state) {
                        forward_intent(tray.app_handle(), SecondaryLaunchIntent::CaptureRegion);
                    }
                }
            })
            .build(app)?;
        let state = TrayState {
            inner: Arc::new(TrayInner {
                last_bindings: Mutex::new(bindings.clone()),
                items,
                icon: tray,
            }),
        };
        state.refresh_labels(bindings, &initial_status(bindings));
        Ok(state)
    }

    /// Refresh the menu labels + tooltip from a status snapshot.
    /// Called by the IPC layer after every rebind, pause, or
    /// resume so the UI mirrors the latest binding.
    pub fn update_status(&self, bindings: &HotkeyBindings, status: &HotkeyRegistryStatus) {
        self.refresh_labels(bindings, status);
    }

    /// Surface a failed background capture without showing or focusing the
    /// companion window. The next hotkey/tray status refresh restores the
    /// normal tooltip and icon.
    pub fn show_capture_error(&self) {
        let _ = self.inner.icon.set_tooltip(Some(
            "PixelGrab - capture failed; open PixelGrab for details",
        ));
        let _ = self.inner.icon.set_icon(Some(icon_for_capture_error()));
    }

    /// Explicit "hide this tray" call used during shutdown so the
    /// icon disappears before the process exits.
    pub fn shutdown(&self) {
        let _ = self.inner.icon.set_tooltip(Some(""));
        let _ = self.inner.icon.set_visible(false);
    }

    fn refresh_labels(&self, bindings: &HotkeyBindings, status: &HotkeyRegistryStatus) {
        let label = |action: HotkeyAction, kind: &str| {
            let binding = bindings.get(action).map(display_binding);
            match binding {
                Some(hint) => format!("{kind}\u{2003}\u{2014}\u{2003}{hint}"),
                None => kind.to_string(),
            }
        };
        set_item_text(
            &self.inner.items.region_capture,
            &label(HotkeyAction::RegionCapture, "Capture Region"),
        );
        set_item_text(
            &self.inner.items.full_screen_capture,
            &label(HotkeyAction::FullScreenCapture, "Capture Full Screen"),
        );
        set_item_text(
            &self.inner.items.shelf_toggle,
            &label(HotkeyAction::ShelfToggle, "Shelf History"),
        );
        set_item_text(
            &self.inner.items.pause,
            if status.paused {
                "Resume Global Hotkeys"
            } else {
                "Pause Global Hotkeys"
            },
        );
        set_item_text(&self.inner.items.settings, "Settings");
        set_item_text(&self.inner.items.exit, "Exit");
        let tooltip = compose_tooltip(bindings, status);
        let _ = self.inner.icon.set_tooltip(Some(&tooltip));
        let _ = self.inner.icon.set_icon(Some(icon_for_status(status)));
        *self.inner.last_bindings.lock() = bindings.clone();
    }
}

/// Return whether a native tray click should start a region capture. Keeping
/// this predicate separate makes the pointer contract testable without a
/// live Windows notification-area icon.
pub(crate) fn should_capture_from_tray_click(
    button: MouseButton,
    button_state: MouseButtonState,
) -> bool {
    matches!(
        (button, button_state),
        (MouseButton::Left, MouseButtonState::Down)
    )
}

fn set_item_text<R: Runtime>(item: &MenuItem<R>, text: &str) {
    if let Err(err) = item.set_text(text) {
        log::debug!("tray menu: set_text failed for {text:?}: {err:?}");
    }
}

/// Forward a tray-initiated intent to the frontend listener.
/// Capture and shelf actions run in the shared native intent dispatcher.
/// Settings presentation is delivered to the companion's UI listener.
fn forward_intent<R: Runtime>(app: &AppHandle<R>, intent: SecondaryLaunchIntent) {
    crate::singleton::forward_to_existing_instance(app, intent);
}

/// Internal: open the settings panel from the tray. The frontend
/// focuses the panel via the `pixelgrab://secondary-launch` event;
/// this helper exists so a future "first-run wizard" path can wire
/// through the same hook without re-typing the channel name.
fn handle_pause_hotkey<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.emit(PAUSE_TOGGLE_EVENT, ());
    }
}

/// Convenience: bring the main window to the foreground. A tray
/// click is always followed by a focus so the user sees their
/// action landing immediately.
fn focus_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Build a fresh menu (items returned so the caller can stash
/// them in the `TrayState`). Each `with_id` call panics on a
/// duplicate id, so the ids below must remain unique.
fn build_menu(app: &AppHandle<Wry>) -> tauri::Result<TrayItems> {
    let region_capture =
        MenuItem::with_id(app, "capture_region", "Capture Region", true, None::<&str>)?;
    let region_recording =
        MenuItem::with_id(app, "record_region", "Record Video", true, None::<&str>)?;
    let full_screen_capture = MenuItem::with_id(
        app,
        "capture_full",
        "Capture Full Screen",
        true,
        None::<&str>,
    )?;
    let shelf_toggle =
        MenuItem::with_id(app, "shelf_history", "Shelf History", true, None::<&str>)?;
    let recent_captures = MenuItem::with_id(
        app,
        "recent_captures",
        "Recent screenshots",
        true,
        None::<&str>,
    )?;
    let pause = MenuItem::with_id(
        app,
        "pause_hotkeys",
        "Pause Global Hotkeys",
        true,
        None::<&str>,
    )?;
    let settings = MenuItem::with_id(app, "settings", "Settings", true, None::<&str>)?;
    let exit = MenuItem::with_id(app, "exit", "Exit", true, None::<&str>)?;
    Ok(TrayItems {
        region_capture,
        region_recording,
        full_screen_capture,
        shelf_toggle,
        recent_captures,
        pause,
        settings,
        exit,
    })
}

/// Initial tooltip used during the install call. The real tooltip
/// arrives with the first `update_status`; this string just keeps
/// the tray readable for the brief moment between install and
/// first refresh.
fn initial_tooltip(bindings: &HotkeyBindings) -> String {
    compose_tooltip(bindings, &initial_status(bindings))
}

fn initial_status(bindings: &HotkeyBindings) -> HotkeyRegistryStatus {
    HotkeyRegistryStatus {
        active: !bindings.paused && HotkeyAction::ALL.iter().any(|a| bindings.get(*a).is_some()),
        paused: bindings.paused,
        last_error: None,
        conflicting_action: None,
    }
}

fn compose_tooltip(bindings: &HotkeyBindings, status: &HotkeyRegistryStatus) -> String {
    if let Some(action) = status.conflicting_action {
        let label = bindings
            .get(action)
            .map(display_binding)
            .unwrap_or_else(|| "<unset>".to_string());
        return format!(
            "PixelGrab \u{2014} registration failed for {} ({label}). Open Settings to recover.",
            action.label()
        );
    }
    if status.paused {
        return "PixelGrab \u{2014} global hotkeys paused".to_string();
    }
    "PixelGrab \u{2014} capture ready".to_string()
}

fn icon_for_capture_error() -> Image<'static> {
    icons::conflict()
}

/// Stable name for the tray-driven pause toggle event. The
/// frontend forwards this to `set_paused` via the IPC.
pub const PAUSE_TOGGLE_EVENT: &str = "pixelgrab://pause-hotkeys-toggled";

/// Apply a registry status to the tray. Convenience wrapper so
/// the binary does not need to know about `TrayState`'s
/// internals.
pub fn refresh_tray(tray: &TrayState, registry: &HotkeyRegistry) {
    let bindings = registry.current_bindings();
    let status = registry.status();
    tray.update_status(&bindings, &status);
}

/// Validate that a menu id is one of the canonical six. Avoids a
/// typo in the IPC layer silently dropping tray clicks.
#[allow(dead_code)]
pub(crate) fn known_menu_id(id: &str) -> bool {
    matches!(
        id,
        "capture_region"
            | "record_region"
            | "capture_full"
            | "shelf_history"
            | "pause_hotkeys"
            | "settings"
            | "exit"
    )
}

mod icons {
    use super::Image;

    pub fn idle() -> Image<'static> {
        tauri::include_image!("./icons/tray-idle.png")
    }

    pub fn paused() -> Image<'static> {
        tauri::include_image!("./icons/tray-paused.png")
    }

    pub fn conflict() -> Image<'static> {
        tauri::include_image!("./icons/tray-conflict.png")
    }
}

/// Pick the icon that matches the current registry status and
/// push it onto the tray. Called from `refresh_labels` after the
/// tooltip is composed so the icon always matches the text.
fn icon_for_status(status: &HotkeyRegistryStatus) -> Image<'static> {
    if status.conflicting_action.is_some() {
        return icons::conflict();
    }
    if status.paused {
        return icons::paused();
    }
    icons::idle()
}

/// Validate that a transition between two statuses is well-formed.
/// Pulled out so the integration tests can pin the rule.
#[allow(dead_code)]
pub(crate) fn compose_shortcut_hints(bindings: &HotkeyBindings) -> Vec<String> {
    HotkeyAction::ALL
        .iter()
        .map(|a| {
            let label = a.label();
            match bindings.get(*a) {
                Some(canonical) => format!("{label}: {}", display_binding(canonical)),
                None => format!("{label}: (unbound)"),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_shortcut_hints_lists_three_labels() {
        let hints = compose_shortcut_hints(&HotkeyBindings::defaults());
        assert_eq!(hints.len(), 3);
        assert!(hints.iter().any(|l| l.contains("Capture Region")));
        assert!(hints.iter().any(|l| l.contains("Capture Full Screen")));
        assert!(hints.iter().any(|l| l.contains("Toggle Shelf")));
    }

    #[test]
    fn initial_status_mirrors_paused_flag() {
        let bindings = HotkeyBindings::defaults();
        assert!(initial_status(&bindings).active);
        let mut paused = HotkeyBindings::defaults();
        paused.paused = true;
        assert!(!initial_status(&paused).active);
    }

    #[test]
    fn compose_tooltip_changes_for_paused_and_error() {
        let bindings = HotkeyBindings::defaults();
        let happy = compose_tooltip(&bindings, &initial_status(&bindings));
        assert!(happy.contains("capture ready"));
        let paused_status = HotkeyRegistryStatus {
            active: false,
            paused: true,
            last_error: None,
            conflicting_action: None,
        };
        let paused = compose_tooltip(&bindings, &paused_status);
        assert!(paused.contains("paused"));
        let error_status = HotkeyRegistryStatus {
            active: false,
            paused: false,
            last_error: Some("held".into()),
            conflicting_action: Some(HotkeyAction::ShelfToggle),
        };
        let with_error = compose_tooltip(&bindings, &error_status);
        assert!(with_error.contains("registration failed"));
    }

    #[test]
    fn known_menu_id_accepts_every_six_label() {
        for id in [
            "capture_region",
            "record_region",
            "capture_full",
            "shelf_history",
            "pause_hotkeys",
            "settings",
            "exit",
        ] {
            assert!(known_menu_id(id), "{id} must be accepted");
        }
        assert!(!known_menu_id("nope"));
    }

    fn status(paused: bool, conflicting_action: Option<HotkeyAction>) -> HotkeyRegistryStatus {
        HotkeyRegistryStatus {
            active: !paused && conflicting_action.is_none(),
            paused,
            last_error: None,
            conflicting_action,
        }
    }

    fn all_status_icons() -> [Image<'static>; 3] {
        [
            icon_for_status(&status(false, None)),
            icon_for_status(&status(true, None)),
            icon_for_status(&status(false, Some(HotkeyAction::ShelfToggle))),
        ]
    }

    #[test]
    fn tray_icons_are_brand_art_rather_than_solid_squares() {
        for icon in all_status_icons() {
            assert_eq!((icon.width(), icon.height()), (32, 32));
            assert_eq!(icon.rgba()[3], 0, "tile corner must be transparent");
            let colours: std::collections::HashSet<&[u8]> = icon.rgba().chunks_exact(4).collect();
            assert!(colours.len() > 8, "found {} colours", colours.len());
        }
    }

    #[test]
    fn tray_status_icons_differ_in_shape_as_well_as_colour() {
        let [idle, paused, conflict] = all_status_icons().map(|icon| {
            icon.rgba()
                .chunks_exact(4)
                .map(|p| {
                    let luma = 299 * p[0] as u32 + 587 * p[1] as u32 + 114 * p[2] as u32;
                    luma > 160_000 && p[3] > 128
                })
                .collect::<Vec<bool>>()
        });
        assert_ne!(idle, paused);
        assert_ne!(idle, conflict);
        assert_ne!(paused, conflict);
    }

    #[test]
    fn embedded_tray_icons_match_the_png_files_on_disk() {
        let icons_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("icons");
        for (icon, name) in all_status_icons()
            .iter()
            .zip(["idle", "paused", "conflict"])
        {
            let file = image::open(icons_dir.join(format!("tray-{name}.png"))).unwrap();
            assert!(
                icon.rgba() == file.to_rgba8().as_raw().as_slice(),
                "embedded tray-{name}.png is stale"
            );
        }
    }

    #[test]
    fn tray_status_badges_stay_inside_the_tile_border() {
        let [idle, paused, conflict] = all_status_icons().map(|icon| {
            icon.rgba()
                .chunks_exact(4)
                .enumerate()
                .filter(|(i, _)| [0, 31].contains(&(i % 32)) || [0, 31].contains(&(i / 32)))
                .map(|(i, p)| (i % 32, i / 32, p.to_vec()))
                .collect::<Vec<_>>()
        });
        assert_eq!(paused, idle);
        assert_eq!(conflict, idle);
    }

    #[test]
    fn left_tray_press_starts_region_capture_only() {
        assert!(should_capture_from_tray_click(
            MouseButton::Left,
            MouseButtonState::Down
        ));
        assert!(!should_capture_from_tray_click(
            MouseButton::Right,
            MouseButtonState::Down
        ));
        assert!(!should_capture_from_tray_click(
            MouseButton::Left,
            MouseButtonState::Up
        ));
    }
}
