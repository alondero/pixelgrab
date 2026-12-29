use pixelgrab_contracts::{PlatformError, PlatformErrorKind, PlatformResult, VideoMatrix};

const LUMA_RANGE: f32 = 219.0 / 255.0;
const CHROMA_RANGE: f32 = 224.0 / 255.0;

struct LumaWeights {
    red: f32,
    green: f32,
    blue: f32,
}

impl LumaWeights {
    fn of(matrix: VideoMatrix) -> Self {
        let (red, blue) = match matrix {
            VideoMatrix::Bt601 => (0.299, 0.114),
            VideoMatrix::Bt709 => (0.2126, 0.0722),
        };
        Self {
            red,
            green: 1.0 - red - blue,
            blue,
        }
    }

    fn luma(&self, r: f32, g: f32, b: f32) -> f32 {
        self.red * r + self.green * g + self.blue * b
    }

    fn cb_scale(&self) -> f32 {
        2.0 * (1.0 - self.blue)
    }

    fn cr_scale(&self) -> f32 {
        2.0 * (1.0 - self.red)
    }
}

pub fn i420_len(width: u32, height: u32) -> usize {
    let luma = width as usize * height as usize;
    luma + luma / 2
}

pub fn bgra_to_i420(src: &[u8], stride: usize, width: u32, height: u32) -> Vec<u8> {
    let weights = LumaWeights::of(VideoMatrix::Bt709);
    let w = width as usize;
    let h = height as usize;
    let luma_size = w * h;
    let chroma_width = w / 2;
    let chroma_size = chroma_width * (h / 2);
    let mut out = vec![0u8; luma_size + 2 * chroma_size];
    for y in 0..h {
        for x in 0..w {
            let pixel = &src[y * stride + x * 4..];
            let (r, g, b) = (pixel[2] as f32, pixel[1] as f32, pixel[0] as f32);
            let luma = LUMA_RANGE * weights.luma(r, g, b) + 16.0;
            out[y * w + x] = luma.round().clamp(0.0, 255.0) as u8;
        }
    }
    for cy in 0..(h / 2) {
        for cx in 0..chroma_width {
            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            for dy in 0..2 {
                for dx in 0..2 {
                    let pixel = &src[(cy * 2 + dy) * stride + (cx * 2 + dx) * 4..];
                    r += pixel[2] as f32;
                    g += pixel[1] as f32;
                    b += pixel[0] as f32;
                }
            }
            r /= 4.0;
            g /= 4.0;
            b /= 4.0;
            let luma = weights.luma(r, g, b);
            let cb = CHROMA_RANGE * (b - luma) / weights.cb_scale() + 128.0;
            let cr = CHROMA_RANGE * (r - luma) / weights.cr_scale() + 128.0;
            out[luma_size + cy * chroma_width + cx] = cb.round().clamp(0.0, 255.0) as u8;
            out[luma_size + chroma_size + cy * chroma_width + cx] =
                cr.round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn unsupported_layout() -> PlatformError {
    PlatformError::new(
        PlatformErrorKind::InvalidPayload,
        "video_frame_layout_unsupported",
    )
}

pub fn positive_stride(raw: u32) -> PlatformResult<usize> {
    match i32::from_ne_bytes(raw.to_ne_bytes()) {
        stride @ 1.. => Ok(stride as usize),
        _ => Err(unsupported_layout()),
    }
}

pub fn nv12_to_i420(
    src: &[u8],
    stride: usize,
    coded_height: usize,
    width: u32,
    height: u32,
) -> PlatformResult<Vec<u8>> {
    let w = width as usize;
    let h = height as usize;
    let chroma_start = stride
        .checked_mul(coded_height)
        .ok_or_else(unsupported_layout)?;
    let needed = stride
        .checked_mul(coded_height / 2)
        .and_then(|chroma| chroma.checked_add(chroma_start))
        .ok_or_else(unsupported_layout)?;
    if w > stride || h > coded_height || src.len() < needed {
        return Err(unsupported_layout());
    }
    let mut out = Vec::with_capacity(i420_len(width, height));
    for row in src.chunks_exact(stride).take(h) {
        out.extend_from_slice(&row[..w]);
    }
    for channel in 0..2 {
        for row in src[chroma_start..].chunks_exact(stride).take(h / 2) {
            out.extend(row[..w].iter().skip(channel).step_by(2));
        }
    }
    Ok(out)
}

pub fn i420_to_rgba(src: &[u8], width: u32, height: u32, matrix: VideoMatrix) -> Vec<u8> {
    let weights = LumaWeights::of(matrix);
    let w = width as usize;
    let h = height as usize;
    let luma_size = w * h;
    let chroma_width = w / 2;
    let chroma_size = chroma_width * (h / 2);
    let mut out = Vec::with_capacity(luma_size * 4);
    for y in 0..h {
        for x in 0..w {
            let chroma = luma_size + (y / 2) * chroma_width + x / 2;
            let luma = (src[y * w + x] as f32 - 16.0) / LUMA_RANGE;
            let cb = (src[chroma] as f32 - 128.0) / CHROMA_RANGE;
            let cr = (src[chroma + chroma_size] as f32 - 128.0) / CHROMA_RANGE;
            let r = luma + weights.cr_scale() * cr;
            let b = luma + weights.cb_scale() * cb;
            let g = (luma - weights.red * r - weights.blue * b) / weights.green;
            out.extend([r, g, b].map(|value| value.round().clamp(0.0, 255.0) as u8));
            out.push(255);
        }
    }
    out
}

pub fn rgba_to_i420(mut rgba: Vec<u8>, width: u32, height: u32) -> Vec<u8> {
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    bgra_to_i420(&rgba, width as usize * 4, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 3] = [255, 0, 0];
    const GREEN: [u8; 3] = [0, 255, 0];
    const BLUE: [u8; 3] = [0, 0, 255];
    const WHITE: [u8; 3] = [255, 255, 255];
    const BLACK: [u8; 3] = [0, 0, 0];
    const GREY: [u8; 3] = [128, 128, 128];

    const BT709: [([u8; 3], [u8; 3]); 6] = [
        (RED, [63, 102, 240]),
        (GREEN, [173, 42, 26]),
        (BLUE, [32, 240, 118]),
        (WHITE, [235, 128, 128]),
        (BLACK, [16, 128, 128]),
        (GREY, [126, 128, 128]),
    ];

    const BT601: [([u8; 3], [u8; 3]); 6] = [
        (RED, [81, 90, 240]),
        (GREEN, [145, 54, 34]),
        (BLUE, [41, 240, 110]),
        (WHITE, [235, 128, 128]),
        (BLACK, [16, 128, 128]),
        (GREY, [126, 128, 128]),
    ];

    fn planes([y, cb, cr]: [u8; 3]) -> Vec<u8> {
        vec![y, y, y, y, cb, cr]
    }

    fn assert_close(actual: &[u8], expected: &[u8], tolerance: u8) {
        assert_eq!(actual.len(), expected.len());
        for (a, e) in actual.iter().zip(expected) {
            assert!(a.abs_diff(*e) <= tolerance, "{actual:?} vs {expected:?}");
        }
    }

    #[test]
    fn known_colours_encode_to_bt709_limited_range() {
        for ([r, g, b], yuv) in BT709 {
            let bgra = [b, g, r, 255].repeat(4);
            assert_eq!(bgra_to_i420(&bgra, 8, 2, 2), planes(yuv));
        }
    }

    #[test]
    fn known_planes_decode_with_their_own_matrix() {
        for (matrix, table) in [(VideoMatrix::Bt709, BT709), (VideoMatrix::Bt601, BT601)] {
            for ([r, g, b], yuv) in table {
                let rgba = i420_to_rgba(&planes(yuv), 2, 2, matrix);
                assert_close(&rgba, &[r, g, b, 255].repeat(4), 2);
            }
        }
    }

    #[test]
    fn legacy_bt601_footage_is_re_encoded_as_bt709() {
        for ((_, legacy), (_, current)) in BT601.into_iter().zip(BT709) {
            let rgba = i420_to_rgba(&planes(legacy), 2, 2, VideoMatrix::Bt601);
            assert_close(&rgba_to_i420(rgba, 2, 2), &planes(current), 1);
        }
    }

    #[test]
    fn colours_survive_the_round_trip_through_video_planes() {
        let colours = [
            [229u8, 59, 59],
            [59, 229, 92],
            [59, 130, 229],
            [246, 227, 59],
            [255, 255, 255],
            [0, 0, 0],
        ];
        for [r, g, b] in colours {
            let rgba: Vec<u8> = [r, g, b, 255].repeat(16);
            let back = i420_to_rgba(&rgba_to_i420(rgba.clone(), 4, 4), 4, 4, VideoMatrix::Bt709);
            for (actual, expected) in back.iter().zip(&rgba) {
                assert!(actual.abs_diff(*expected) <= 3, "{actual} vs {expected}");
            }
        }
    }

    #[test]
    fn nv12_padding_is_cropped_and_chroma_is_split() {
        let (stride, coded_height) = (6, 4);
        let mut nv12 = vec![99u8; stride * coded_height * 3 / 2];
        for y in 0..2 {
            for x in 0..4 {
                nv12[y * stride + x] = (y * 4 + x) as u8;
            }
        }
        nv12[stride * coded_height..][..4].copy_from_slice(&[10, 20, 11, 21]);
        assert_eq!(
            nv12_to_i420(&nv12, stride, coded_height, 4, 2).unwrap(),
            vec![0, 1, 2, 3, 4, 5, 6, 7, 10, 11, 20, 21]
        );
    }

    #[test]
    fn a_short_or_narrow_frame_is_rejected() {
        assert!(nv12_to_i420(&[0; 10], 4, 4, 4, 4).is_err());
        assert!(nv12_to_i420(&[0; 24], 4, 4, 6, 4).is_err());
    }

    #[test]
    fn bottom_up_and_overflowing_layouts_are_rejected() {
        assert_eq!(positive_stride(1920).unwrap(), 1920);
        assert!(positive_stride(0).is_err());
        assert!(positive_stride((-1920i32) as u32).is_err());
        assert!(nv12_to_i420(&[0; 24], usize::MAX, 4, 4, 4).is_err());
        assert!(nv12_to_i420(&[0; 24], usize::MAX / 4, 4, 4, 4).is_err());
    }
}
