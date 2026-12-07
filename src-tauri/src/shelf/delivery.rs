//! Writing a shelf card's delivered file to a user-chosen location.
//!
//! Save As copies the card's file (a still capture's PNG or a recording's
//! MP4) beside the chosen target and renames it into place, so a failed or
//! interrupted copy never leaves a truncated file under the user's name.

use std::path::{Path, PathBuf};

use pixelgrab_contracts::{PlatformError, PlatformErrorKind, PlatformResult};

/// Copy `source` to `target` through a temporary sibling, replacing any
/// existing file. Returns the number of bytes written. Errors carry a
/// categorical message only, never either path.
pub fn save_delivery_file(source: &Path, target: &Path) -> PlatformResult<u64> {
    if !source.is_file() {
        return Err(PlatformError::new(
            PlatformErrorKind::Io,
            "save_as_read_failed",
        ));
    }
    let partial = partial_path(target)?;
    let written = std::fs::copy(source, &partial).map_err(|_| {
        let _ = std::fs::remove_file(&partial);
        PlatformError::new(PlatformErrorKind::Io, "save_as_write_failed")
    })?;
    std::fs::rename(&partial, target).map_err(|_| {
        let _ = std::fs::remove_file(&partial);
        PlatformError::new(PlatformErrorKind::Io, "save_as_write_failed")
    })?;
    Ok(written)
}

/// A hidden sibling of `target` in the same directory, so the final rename
/// stays on one volume and is atomic.
fn partial_path(target: &Path) -> PlatformResult<PathBuf> {
    let name = target
        .file_name()
        .ok_or_else(|| PlatformError::new(PlatformErrorKind::Io, "save_as_invalid_target"))?;
    let mut partial = std::ffi::OsString::from(".");
    partial.push(name);
    partial.push(".pixelgrab-partial");
    Ok(target.with_file_name(partial))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_file_is_a_hidden_sibling() {
        let partial = partial_path(Path::new("C:/out/clip.mp4")).unwrap();
        assert_eq!(partial, Path::new("C:/out/.clip.mp4.pixelgrab-partial"));
    }
}
