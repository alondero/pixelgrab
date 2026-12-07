//! Deterministic synthetic video-recording session used by CI.

use std::path::PathBuf;

use parking_lot::Mutex;
use pixelgrab_contracts::{
    PlatformError, PlatformErrorKind, PlatformResult, RecordingRequest, RecordingResult,
    RecordingState,
};

use super::contract::RecordingSession;

/// Deterministic synthetic recording session. It writes a small MP4-shaped
/// fixture (file-type box plus deterministic metadata) and a valid PNG
/// thumbnail. It does not encode real video frames; native codec behavior is
/// covered by packaged Windows acceptance rather than CI.
#[derive(Debug)]
pub struct SyntheticRecordingSession {
    request: RecordingRequest,
    state: Mutex<RecordingState>,
    finished: Mutex<bool>,
}

impl SyntheticRecordingSession {
    /// Acquire the staging file resource and enter the recording state.
    pub fn start(request: RecordingRequest) -> PlatformResult<Self> {
        if let Some(parent) = request.output_path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| {
                PlatformError::new(
                    PlatformErrorKind::Io,
                    format!("create recording staging: {err}"),
                )
            })?;
        }
        std::fs::write(&request.output_path, []).map_err(|err| {
            PlatformError::new(
                PlatformErrorKind::Io,
                format!("create synthetic recording: {err}"),
            )
        })?;
        Ok(Self {
            request,
            state: Mutex::new(RecordingState::Recording),
            finished: Mutex::new(false),
        })
    }

    fn transition(&self, expected: RecordingState, next: RecordingState) -> PlatformResult<()> {
        let mut state = self.state.lock();
        if *state == RecordingState::Stopped {
            return Err(PlatformError::new(
                PlatformErrorKind::InvalidPayload,
                "recording session is stopped",
            ));
        }
        if *state == expected {
            *state = next;
        }
        Ok(())
    }

    fn thumbnail_path(&self) -> PathBuf {
        self.request
            .output_path
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join("thumb.png")
    }
}

impl RecordingSession for SyntheticRecordingSession {
    fn pause(&self) -> PlatformResult<()> {
        self.transition(RecordingState::Recording, RecordingState::Paused)
    }

    fn resume(&self) -> PlatformResult<()> {
        self.transition(RecordingState::Paused, RecordingState::Recording)
    }

    fn stop(self: Box<Self>) -> PlatformResult<RecordingResult> {
        *self.state.lock() = RecordingState::Stopped;

        let mut mp4 = Vec::new();
        mp4.extend_from_slice(&[0, 0, 0, 0x18]);
        mp4.extend_from_slice(b"ftypisom");
        mp4.extend_from_slice(&0x200u32.to_be_bytes());
        mp4.extend_from_slice(b"isomiso2avc1mp41");
        mp4.extend_from_slice(b"pixelgrab-synthetic-recording\0");
        mp4.extend_from_slice(&self.request.region.size.width.to_be_bytes());
        mp4.extend_from_slice(&self.request.region.size.height.to_be_bytes());
        std::fs::write(&self.request.output_path, &mp4).map_err(|err| {
            PlatformError::new(
                PlatformErrorKind::Io,
                format!("finalize synthetic recording: {err}"),
            )
        })?;

        let size = self.request.region.size;
        let png = encode_thumbnail_png(size.width, size.height)?;
        let thumbnail_path = self.thumbnail_path();
        std::fs::write(&thumbnail_path, png).map_err(|err| {
            PlatformError::new(
                PlatformErrorKind::Io,
                format!("write recording thumbnail: {err}"),
            )
        })?;
        *self.finished.lock() = true;

        Ok(RecordingResult {
            output_path: self.request.output_path.clone(),
            thumbnail_path: Some(thumbnail_path),
            duration_ms: 1_000,
            frame_count: 30,
            size,
        })
    }

    fn state(&self) -> RecordingState {
        *self.state.lock()
    }

    /// The synthetic session encodes a fixed one-second fixture, so the
    /// published duration is deterministic for every consumer.
    fn duration_ms(&self) -> u64 {
        1_000
    }
}

impl Drop for SyntheticRecordingSession {
    fn drop(&mut self) {
        if *self.finished.lock() {
            return;
        }
        let _ = std::fs::remove_file(&self.request.output_path);
        if let Some(parent) = self.request.output_path.parent() {
            let _ = std::fs::remove_file(parent.join("thumb.png"));
            let _ = std::fs::remove_dir_all(parent);
        }
    }
}

fn encode_thumbnail_png(width: u32, height: u32) -> PlatformResult<Vec<u8>> {
    let mut buf = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buf, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|err| {
            PlatformError::new(
                PlatformErrorKind::Io,
                format!("thumbnail png header: {err}"),
            )
        })?;
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                rgba.push((x & 0xff) as u8);
                rgba.push((y & 0xff) as u8);
                rgba.push(96);
                rgba.push(255);
            }
        }
        use std::io::Write;
        let mut stream = writer.stream_writer().map_err(|err| {
            PlatformError::new(
                PlatformErrorKind::Io,
                format!("thumbnail png stream: {err}"),
            )
        })?;
        stream.write_all(&rgba).map_err(|err| {
            PlatformError::new(PlatformErrorKind::Io, format!("thumbnail png write: {err}"))
        })?;
        stream.finish().map_err(|err| {
            PlatformError::new(
                PlatformErrorKind::Io,
                format!("thumbnail png finish: {err}"),
            )
        })?;
    }
    Ok(buf)
}
