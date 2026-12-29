use pixelgrab_contracts::{PlatformError, PlatformErrorKind, PlatformResult};

pub fn i420_len(width: u32, height: u32) -> usize {
    let luma = width as usize * height as usize;
    luma + luma / 2
}

pub fn bgra_to_i420(src: &[u8], stride: usize, width: u32, height: u32) -> Vec<u8> {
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
            let luma = 0.256_788 * r + 0.504_129 * g + 0.097_906 * b + 16.0;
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
            let cb = -0.148_223 * r - 0.290_993 * g + 0.439_216 * b + 128.0;
            let cr = 0.439_216 * r - 0.367_788 * g - 0.071_427 * b + 128.0;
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

pub fn i420_to_rgba(src: &[u8], width: u32, height: u32) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let luma_size = w * h;
    let chroma_width = w / 2;
    let chroma_size = chroma_width * (h / 2);
    let mut out = Vec::with_capacity(luma_size * 4);
    for y in 0..h {
        for x in 0..w {
            let chroma = luma_size + (y / 2) * chroma_width + x / 2;
            let luma = 1.164_384 * (src[y * w + x] as f32 - 16.0);
            let cb = src[chroma] as f32 - 128.0;
            let cr = src[chroma + chroma_size] as f32 - 128.0;
            let r = luma + 1.596_027 * cr;
            let g = luma - 0.391_762 * cb - 0.812_968 * cr;
            let b = luma + 2.017_232 * cb;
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
            let back = i420_to_rgba(&rgba_to_i420(rgba.clone(), 4, 4), 4, 4);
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
