use std::ops::ControlFlow;
use std::os::windows::ffi::OsStrExt;

use pixelgrab_contracts::{
    flatten_annotations, PlatformError, PlatformErrorKind, PlatformResult, RecordingResult,
    VideoMatrix, VideoRenderRequest,
};
use windows::core::PCWSTR;
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFSample, IMFSourceReader, MFCreateMediaType, MFCreateSourceReaderFromURL,
    MFMediaType_Video, MFVideoFormat_NV12, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE,
    MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM,
};

use super::super::yuv::{i420_to_rgba, nv12_to_i420, positive_stride, rgba_to_i420};
use super::recording::{
    init_apartment, start_media_foundation, win_err, write_thumbnail, VideoEncoder,
};

const VIDEO_STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

pub fn render_video(
    request: &VideoRenderRequest,
    on_progress: &mut dyn FnMut(u8) -> ControlFlow<()>,
) -> PlatformResult<Option<RecordingResult>> {
    let _apartment = init_apartment();
    start_media_foundation()?;
    let mut decoder = VideoDecoder::open(request)?;
    let size = request.size;
    let encoder = VideoEncoder::start(
        &request.output_path,
        request.frame_rate,
        size.width,
        size.height,
    )?;
    let mut frame_count = 0;
    while let Some((sample, source_hns)) = decoder.next_sample()? {
        if on_progress(request.percent_at(source_hns)).is_break() {
            return Ok(None);
        }
        if request.is_finished_at(source_hns) {
            break;
        }
        let Some(plan) = request.plan_frame(source_hns) else {
            continue;
        };
        let mut i420 = decoder.read_i420(&sample, size.width, size.height)?;
        let re_encode = !plan.annotations.is_empty() || request.source_matrix != VideoMatrix::Bt709;
        if frame_count == 0 || re_encode {
            let rgba = i420_to_rgba(&i420, size.width, size.height, request.source_matrix);
            let flat = if plan.annotations.is_empty() {
                rgba
            } else {
                flatten_annotations(&rgba, size, &plan.annotations)
            };
            if frame_count == 0 {
                write_thumbnail(&request.thumbnail_path, &flat, size.width, size.height)?;
            }
            if re_encode {
                i420 = rgba_to_i420(flat, size.width, size.height);
            }
        }
        encoder.write_frame(&i420, plan.output_hns)?;
        frame_count += 1;
    }
    if frame_count == 0 {
        return Err(PlatformError::new(
            PlatformErrorKind::InvalidPayload,
            "video_export_has_no_frames",
        ));
    }
    encoder.finalize()?;
    Ok(Some(RecordingResult {
        output_path: request.output_path.clone(),
        thumbnail_path: Some(request.thumbnail_path.clone()),
        duration_ms: request.edit.kept_duration_ms(),
        frame_count,
        size,
    }))
}

struct VideoDecoder {
    reader: IMFSourceReader,
    stride: usize,
    coded_height: usize,
}

impl VideoDecoder {
    fn open(request: &VideoRenderRequest) -> PlatformResult<Self> {
        let wide: Vec<u16> = request
            .source_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: the path buffer is NUL terminated and outlives the call, and
        // the media type is created here and only receives attribute writes.
        let reader = unsafe {
            let reader = MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), None::<&IMFAttributes>)
                .map_err(|err| win_err("open source video", err))?;
            reader
                .SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)
                .and_then(|()| reader.SetStreamSelection(VIDEO_STREAM, true))
                .map_err(|err| win_err("select source video stream", err))?;
            let output =
                MFCreateMediaType().map_err(|err| win_err("create decoder media type", err))?;
            output
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .and_then(|()| output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12))
                .and_then(|()| reader.SetCurrentMediaType(VIDEO_STREAM, None, &output))
                .map_err(|err| win_err("select decoded video format", err))?;
            reader
        };
        let mut decoder = Self {
            reader,
            stride: 0,
            coded_height: 0,
        };
        decoder.read_layout()?;
        Ok(decoder)
    }

    fn read_layout(&mut self) -> PlatformResult<()> {
        // SAFETY: the reader is a live COM object owned by this decoder and the
        // returned media type is only read.
        let (frame_size, stride) = unsafe {
            let current = self
                .reader
                .GetCurrentMediaType(VIDEO_STREAM)
                .map_err(|err| win_err("read decoded video format", err))?;
            let frame_size = current
                .GetUINT64(&MF_MT_FRAME_SIZE)
                .map_err(|err| win_err("read decoded frame size", err))?;
            (frame_size, current.GetUINT32(&MF_MT_DEFAULT_STRIDE).ok())
        };
        self.stride = positive_stride(stride.unwrap_or((frame_size >> 32) as u32))?;
        self.coded_height = (frame_size & 0xffff_ffff) as usize;
        Ok(())
    }

    fn next_sample(&mut self) -> PlatformResult<Option<(IMFSample, i64)>> {
        loop {
            let mut flags = 0u32;
            let mut timestamp = 0i64;
            let mut sample: Option<IMFSample> = None;
            // SAFETY: every out pointer addresses a live local for the
            // duration of this synchronous call.
            unsafe {
                self.reader.ReadSample(
                    VIDEO_STREAM,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut timestamp),
                    Some(&mut sample),
                )
            }
            .map_err(|err| win_err("decode source video", err))?;
            if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                return Err(PlatformError::new(
                    PlatformErrorKind::CaptureUnavailable,
                    "video_decode_failed",
                ));
            }
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                self.read_layout()?;
            }
            if let Some(sample) = sample {
                return Ok(Some((sample, timestamp)));
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(None);
            }
        }
    }

    fn read_i420(&self, sample: &IMFSample, width: u32, height: u32) -> PlatformResult<Vec<u8>> {
        // SAFETY: the buffer stays locked while the slice borrowed from it is
        // converted, its length is the one reported by `Lock`, and it is
        // unlocked before the result is returned.
        unsafe {
            let buffer = sample
                .ConvertToContiguousBuffer()
                .map_err(|err| win_err("read decoded frame", err))?;
            let mut raw: *mut u8 = std::ptr::null_mut();
            let mut length = 0u32;
            buffer
                .Lock(&mut raw, None, Some(&mut length))
                .map_err(|err| win_err("lock decoded frame", err))?;
            let pixels = std::slice::from_raw_parts(raw, length as usize);
            let converted = nv12_to_i420(pixels, self.stride, self.coded_height, width, height);
            buffer
                .Unlock()
                .map_err(|err| win_err("unlock decoded frame", err))?;
            converted
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelgrab_contracts::{
        Annotation, AnnotationColor, AnnotationId, PhysicalPoint, PhysicalSize, TimeSpan,
        VideoClip, VideoEdit,
    };

    #[test]
    #[ignore = "needs the Windows Media Foundation H.264 codecs"]
    fn encoder_output_is_cut_and_re_rendered() {
        let dir = tempfile::tempdir().expect("temp dir");
        let source_path = dir.path().join("source.mp4");
        let size = PhysicalSize::new(320, 242);
        {
            let _apartment = init_apartment();
            start_media_foundation().expect("media foundation starts");
            let encoder =
                VideoEncoder::start(&source_path, 30, size.width, size.height).expect("encoder");
            for index in 0..60i64 {
                let shade = if index < 30 { 40 } else { 200 };
                let rgba = [shade, shade, shade, 255].repeat((size.width * size.height) as usize);
                encoder
                    .write_frame(
                        &rgba_to_i420(rgba, size.width, size.height),
                        index * 333_333,
                    )
                    .expect("frame");
            }
            encoder.finalize().expect("finalize");
        }
        let mut highlight = Annotation::highlight(
            AnnotationId(1),
            PhysicalPoint::new(96, 64),
            PhysicalSize::new(128, 96),
            AnnotationColor::Red,
            1,
        );
        highlight.span = Some(TimeSpan::new(1_200, 1_600));
        let request = VideoRenderRequest {
            source_path,
            source_matrix: VideoMatrix::Bt709,
            output_path: dir.path().join("out.mp4"),
            thumbnail_path: dir.path().join("thumb.png"),
            size,
            frame_rate: 30,
            edit: VideoEdit {
                duration_ms: 2_000,
                clips: vec![
                    VideoClip {
                        start_ms: 0,
                        end_ms: 1_000,
                        removed: true,
                    },
                    VideoClip {
                        start_ms: 1_000,
                        end_ms: 2_000,
                        removed: false,
                    },
                ],
            },
            annotations: vec![highlight],
        };
        let result = render_video(&request, &mut |_| ControlFlow::Continue(()))
            .expect("render")
            .expect("not cancelled");
        assert!((29..=31).contains(&result.frame_count));

        let replay = VideoRenderRequest {
            source_path: result.output_path,
            ..request
        };
        let _apartment = init_apartment();
        let mut decoder = VideoDecoder::open(&replay).expect("output decodes");
        let mut first_ms = None;
        let (mut highlighted, mut plain) = (0, 0);
        while let Some((sample, output_hns)) = decoder.next_sample().unwrap() {
            let output_ms = output_hns / 10_000;
            first_ms.get_or_insert(output_ms);
            let i420 = decoder
                .read_i420(&sample, size.width, size.height)
                .expect("pixels");
            let rgba = i420_to_rgba(&i420, size.width, size.height, VideoMatrix::Bt709);
            let pixel = |x: usize, y: usize| {
                let at = (y * size.width as usize + x) * 4;
                [rgba[at], rgba[at + 1], rgba[at + 2]]
            };
            let near = |actual: [u8; 3], expected: [u8; 3]| {
                actual.iter().zip(expected).all(|(a, e)| a.abs_diff(e) < 16)
            };
            assert!(
                near(pixel(20, 20), [200; 3]),
                "only the kept half remains, unmarked outside the highlight: {:?} at {output_ms} ms",
                pixel(20, 20)
            );
            let centre = pixel(160, 112);
            match output_ms {
                240..=560 => {
                    highlighted += 1;
                    assert!(near(centre, [180, 46, 46]), "{centre:?} at {output_ms} ms");
                }
                0..=160 | 640.. => {
                    plain += 1;
                    assert!(near(centre, [200; 3]), "{centre:?} at {output_ms} ms");
                }
                _ => {}
            }
        }
        assert!(first_ms.is_some_and(|ms| ms < 40));
        assert!(highlighted >= 8, "{highlighted} highlighted frames");
        assert!(plain >= 12, "{plain} plain frames");
    }
}
