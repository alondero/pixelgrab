//! Static window-declaration contract tests.
//!
//! Regression guard for the missing `overlay.html` URL (found while
//! validating issue #63): the static `overlay` window in
//! `tauri.conf.json` declared no `url`, so Tauri loaded the default
//! `index.html` into it. Because `overlay::preallocate` early-returns
//! when a window with that label already exists, the real overlay
//! entrypoint was NEVER mounted — pressing the capture hotkey revealed
//! a fullscreen copy of the companion UI with no Konva stage and no
//! region dragging.
//!
//! These tests pin every statically-declared window to its expected
//! entrypoint so the failure mode is caught at test time instead of on
//! a user's desktop.

use serde_json::Value;

fn window_config(label: &str) -> Option<Value> {
    let raw = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/tauri.conf.json"));
    let config: Value = serde_json::from_str(raw).expect("tauri.conf.json parses");
    config["app"]["windows"]
        .as_array()
        .expect("app.windows is an array")
        .iter()
        .find(|w| w["label"].as_str() == Some(label))
        .cloned()
}

#[test]
fn overlay_static_window_declares_the_overlay_entrypoint() {
    let overlay = window_config("overlay").expect("overlay window is declared");
    assert_eq!(
        overlay["url"].as_str(),
        Some("overlay.html"),
        "the static overlay window must load overlay.html; without it \
         preallocate() reuses a window showing index.html and the capture \
         flow has no region selection"
    );
}

#[test]
fn shelf_static_window_declares_the_shelf_entrypoint() {
    let shelf = window_config("shelf").expect("shelf window is declared");
    assert_eq!(shelf["url"].as_str(), Some("shelf.html"));
    assert_eq!(shelf["transparent"].as_bool(), Some(true));
    assert_eq!(shelf["shadow"].as_bool(), Some(false));
    assert_eq!(shelf["alwaysOnTop"].as_bool(), Some(true));
    assert_eq!(shelf["dragDropEnabled"].as_bool(), Some(false));
}

/// Calls that build a webview window while the app is running. Tauri
/// documents that `WebviewWindowBuilder::build` deadlocks on Windows when
/// it runs inside a synchronous command: the new WebView2 never leaves
/// `about:blank` and the command never returns. Native acceptance hit
/// exactly that for the pin window, so every command reaching one of
/// these must be `async`.
const RUNTIME_WINDOW_BUILDERS: &[&str] = &["create_pin_window(", "recording::hud::show("];

/// Files allowed to call `WebviewWindowBuilder::new`, and why each is safe:
/// startup preallocation runs in `setup`, not a command; the runtime
/// builders are listed in [`RUNTIME_WINDOW_BUILDERS`].
const WINDOW_BUILDER_FILES: &[&str] = &[
    "overlay/mod.rs",
    "shelf/mod.rs",
    "pin/window.rs",
    "recording/hud.rs",
];

#[test]
fn commands_that_create_windows_are_async() {
    let source = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/ipc/commands.rs"));
    let mut offenders = Vec::new();
    for chunk in source.split("#[tauri::command]").skip(1) {
        let item = chunk.split("\n}\n").next().unwrap_or(chunk);
        let signature = item
            .lines()
            .find(|line| line.contains("fn "))
            .unwrap_or_default();
        let builds_window = RUNTIME_WINDOW_BUILDERS
            .iter()
            .any(|builder| item.contains(builder));
        if builds_window && !signature.contains("async fn") {
            offenders.push(signature.trim().to_string());
        }
    }
    assert!(
        offenders.is_empty(),
        "synchronous commands that build a window deadlock WebView2 on Windows; \
         make them async: {offenders:?}"
    );
}

#[test]
fn every_window_builder_is_accounted_for() {
    fn visit(dir: &std::path::Path, root: &std::path::Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("source dir is readable") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                visit(&path, root, found);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path).expect("source is readable");
                if text.contains("WebviewWindowBuilder::new") {
                    let relative = path.strip_prefix(root).expect("under src");
                    found.push(relative.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Vec::new();
    visit(&root, &root, &mut found);
    found.sort();
    let mut expected: Vec<String> = WINDOW_BUILDER_FILES.iter().map(|s| s.to_string()).collect();
    expected.sort();
    assert_eq!(
        found, expected,
        "a new window builder must be preallocated at startup or listed in \
         RUNTIME_WINDOW_BUILDERS so its commands are checked for async"
    );
}

#[test]
fn main_static_window_is_hidden_at_boot() {
    let main = window_config("main").expect("main window is declared");
    assert_eq!(main["visible"].as_bool(), Some(false));
}

#[test]
fn static_windows_are_deferred_until_app_state_is_managed() {
    for label in ["main", "overlay", "shelf"] {
        let window = window_config(label).expect("window is declared");
        assert_eq!(
            window["create"].as_bool(),
            Some(false),
            "{label} must be created by setup after PixelGrabApp is managed so startup IPC cannot race state registration"
        );
    }
}
