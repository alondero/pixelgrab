//! PixelGrab binary entrypoint. The composition root lives in `lib.rs`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    pixelgrab_lib::run();
}
