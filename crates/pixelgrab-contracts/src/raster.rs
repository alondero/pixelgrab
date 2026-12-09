//! Anti-aliased annotation rasterizer.
//!
//! Every painter here is pure and deterministic: shapes are evaluated as
//! signed distance fields at pixel centres, text uses one embedded font,
//! and blur uses integer fixed-point sums. Nothing depends on host fonts,
//! locale, or floating-point library functions beyond `sqrt`, so the same
//! annotation list always flattens to the same bytes.
//!
//! Coordinates follow the canvas convention used by the editor preview: an
//! integer physical coordinate names a pixel *corner*, so pixel `(x, y)`
//! is sampled at `(x + 0.5, y + 0.5)`.

use std::sync::OnceLock;

use ab_glyph::{Font, FontRef, Glyph, PxScale, ScaleFont};

use crate::annotation::{AnnotationStroke, PaintColor};
use crate::coordinate::{PhysicalPoint, PhysicalSize};

/// The single font used for text annotations and badge numbers. The editor
/// preview loads the same file so the canvas and the export agree.
static FONT_BYTES: &[u8] = include_bytes!("../data/fonts/LiberationSans-Bold.ttf");

/// Line height of a text annotation as a multiple of its font size.
pub const TEXT_LINE_HEIGHT: f32 = 1.25;

/// Longest text a single annotation renders. Longer input is truncated so
/// a pathological payload cannot stall an export.
const MAX_TEXT_CHARS: usize = 4_000;

/// Largest per-pass blur radius honoured by the rasterizer.
const MAX_BLUR_RADIUS: u32 = 64;

/// Near-black used for contrast outlines and dark numerals.
pub(crate) const INK_DARK: PaintColor = PaintColor {
    r: 0x14,
    g: 0x14,
    b: 0x14,
    a: 0xFF,
};

/// White used for contrast outlines and light numerals.
pub(crate) const INK_LIGHT: PaintColor = PaintColor {
    r: 0xFF,
    g: 0xFF,
    b: 0xFF,
    a: 0xFF,
};

fn font() -> &'static FontRef<'static> {
    static FONT: OnceLock<FontRef<'static>> = OnceLock::new();
    FONT.get_or_init(|| {
        FontRef::try_from_slice(FONT_BYTES).expect("embedded annotation font is a valid TrueType")
    })
}

/// Stand-in drawn for a character the embedded font has no glyph for.
pub const MISSING_GLYPH_FALLBACK: char = '?';

/// The character actually drawn for `ch`: itself when the embedded font
/// covers it, otherwise [`MISSING_GLYPH_FALLBACK`]. The preview applies
/// the same substitution from `data/fonts/coverage.json`, so what the
/// user sees while editing is what the export contains.
pub fn printable(ch: char) -> char {
    if font().glyph_id(ch).0 == 0 {
        MISSING_GLYPH_FALLBACK
    } else {
        ch
    }
}

/// Inclusive code point ranges the embedded font covers, ascending.
pub fn font_coverage_ranges() -> Vec<(u32, u32)> {
    let mut points: Vec<u32> = font().codepoint_ids().map(|(_, ch)| ch as u32).collect();
    points.sort_unstable();
    points.dedup();
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for point in points {
        match ranges.last_mut() {
            Some(last) if last.1 + 1 == point => last.1 = point,
            _ => ranges.push((point, point)),
        }
    }
    ranges
}

/// Font size in physical pixels for a text annotation's stroke preset.
pub const fn text_font_px(stroke: AnnotationStroke) -> u32 {
    match stroke {
        AnnotationStroke::Thin => 20,
        AnnotationStroke::Medium => 28,
        AnnotationStroke::Thick => 40,
    }
}

/// Width in physical pixels of the contrast outline around text.
pub const fn text_halo_px(stroke: AnnotationStroke) -> u32 {
    match stroke {
        AnnotationStroke::Thin | AnnotationStroke::Medium => 2,
        AnnotationStroke::Thick => 3,
    }
}

/// Inset between a text annotation's box origin and its first glyph, so
/// the outline is never clipped by the box.
pub const fn text_padding_px(stroke: AnnotationStroke) -> u32 {
    text_halo_px(stroke) + 2
}

/// The colour that reads cleanly against `fill`: white for dark fills and
/// near-black for bright ones (Rec. 709 relative luminance).
pub(crate) fn contrast_ink(fill: PaintColor) -> PaintColor {
    let lum = 0.2126 * (fill.r as f64 / 255.0)
        + 0.7152 * (fill.g as f64 / 255.0)
        + 0.0722 * (fill.b as f64 / 255.0);
    if lum < 0.5 {
        INK_LIGHT
    } else {
        INK_DARK
    }
}

// --- Coverage mask -------------------------------------------------------

/// A per-annotation coverage buffer over a clipped bounding box. Shapes are
/// unioned into the mask (maximum coverage) and composited once, so
/// overlapping parts of one annotation never double-blend.
struct Mask {
    x0: i32,
    y0: i32,
    width: usize,
    height: usize,
    data: Vec<u8>,
}

impl Mask {
    /// Allocate a mask covering `[min, max]` (continuous coordinates),
    /// padded by one pixel and clipped to the image. Returns `None` when the
    /// box lies entirely outside the image.
    fn new(size: PhysicalSize, min: (f32, f32), max: (f32, f32)) -> Option<Self> {
        let x0 = (min.0.floor() as i64 - 1).clamp(0, size.width as i64) as i32;
        let y0 = (min.1.floor() as i64 - 1).clamp(0, size.height as i64) as i32;
        let x1 = (max.0.ceil() as i64 + 1).clamp(0, size.width as i64) as i32;
        let y1 = (max.1.ceil() as i64 + 1).clamp(0, size.height as i64) as i32;
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let width = (x1 - x0) as usize;
        let height = (y1 - y0) as usize;
        Some(Self {
            x0,
            y0,
            width,
            height,
            data: vec![0; width * height],
        })
    }

    /// Union a signed-distance shape into the mask. `sdf` receives a pixel
    /// centre and returns the distance to the shape's edge (negative
    /// inside). Only the pixels inside `[min, max]` are evaluated.
    fn add(&mut self, min: (f32, f32), max: (f32, f32), sdf: impl Fn(f32, f32) -> f32) {
        let lx0 = ((min.0.floor() as i64 - 1).max(self.x0 as i64) - self.x0 as i64).max(0) as usize;
        let ly0 = ((min.1.floor() as i64 - 1).max(self.y0 as i64) - self.y0 as i64).max(0) as usize;
        let lx1 = ((max.0.ceil() as i64 + 1 - self.x0 as i64).max(0) as usize).min(self.width);
        let ly1 = ((max.1.ceil() as i64 + 1 - self.y0 as i64).max(0) as usize).min(self.height);
        for ly in ly0..ly1 {
            let py = (self.y0 + ly as i32) as f32 + 0.5;
            let row = ly * self.width;
            for lx in lx0..lx1 {
                let px = (self.x0 + lx as i32) as f32 + 0.5;
                let coverage = (0.5 - sdf(px, py)).clamp(0.0, 1.0);
                if coverage > 0.0 {
                    let value = (coverage * 255.0 + 0.5) as u8;
                    let cell = &mut self.data[row + lx];
                    if value > *cell {
                        *cell = value;
                    }
                }
            }
        }
    }

    /// Raise one pixel's coverage. Coordinates outside the mask are ignored.
    fn raise(&mut self, x: i32, y: i32, coverage: f32) {
        let lx = x - self.x0;
        let ly = y - self.y0;
        if lx < 0 || ly < 0 || lx as usize >= self.width || ly as usize >= self.height {
            return;
        }
        let value = (coverage.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        let cell = &mut self.data[ly as usize * self.width + lx as usize];
        if value > *cell {
            *cell = value;
        }
    }

    /// Grow the mask by `radius` pixels with a soft edge. Used for the
    /// contrast outline around text.
    fn dilated(&self, radius: f32) -> Mask {
        let reach = radius.ceil() as i32 + 1;
        let mut out = vec![0_u8; self.data.len()];
        // Precompute the disc weights once.
        let mut disc: Vec<(i32, i32, f32)> = Vec::new();
        for dy in -reach..=reach {
            for dx in -reach..=reach {
                let dist = ((dx * dx + dy * dy) as f32).sqrt();
                let weight = (radius + 0.5 - dist).clamp(0.0, 1.0);
                if weight > 0.0 {
                    disc.push((dx, dy, weight));
                }
            }
        }
        let w = self.width as i32;
        let h = self.height as i32;
        for y in 0..h {
            for x in 0..w {
                let source = self.data[(y * w + x) as usize];
                if source == 0 {
                    continue;
                }
                for &(dx, dy, weight) in &disc {
                    let nx = x + dx;
                    let ny = y + dy;
                    if nx < 0 || ny < 0 || nx >= w || ny >= h {
                        continue;
                    }
                    let value = (source as f32 * weight + 0.5) as u8;
                    let cell = &mut out[(ny * w + nx) as usize];
                    if value > *cell {
                        *cell = value;
                    }
                }
            }
        }
        Mask {
            x0: self.x0,
            y0: self.y0,
            width: self.width,
            height: self.height,
            data: out,
        }
    }

    /// Alpha-blend `color` through the mask onto `dst`.
    fn composite(&self, dst: &mut [u8], size: PhysicalSize, color: PaintColor) {
        self.for_each(|idx, alpha| {
            let idx = idx_of(size, idx);
            let inv = 255 - alpha;
            dst[idx] = blend_channel(dst[idx], color.r, alpha, inv);
            dst[idx + 1] = blend_channel(dst[idx + 1], color.g, alpha, inv);
            dst[idx + 2] = blend_channel(dst[idx + 2], color.b, alpha, inv);
            dst[idx + 3] = blend_channel(dst[idx + 3], 0xFF, alpha, inv);
        });
    }

    /// Multiply `color` through the mask onto `dst`, like a marker pen:
    /// dark content underneath stays dark instead of being washed out.
    fn composite_multiply(&self, dst: &mut [u8], size: PhysicalSize, color: PaintColor) {
        self.for_each(|idx, alpha| {
            let idx = idx_of(size, idx);
            let inv = 255 - alpha;
            for (offset, tint) in [(0, color.r), (1, color.g), (2, color.b)] {
                let base = dst[idx + offset];
                let multiplied = ((base as u32 * tint as u32 + 127) / 255) as u8;
                dst[idx + offset] = blend_channel(base, multiplied, alpha, inv);
            }
            dst[idx + 3] = blend_channel(dst[idx + 3], 0xFF, alpha, inv);
        });
    }

    fn for_each(&self, mut visit: impl FnMut((u32, u32), u32)) {
        for ly in 0..self.height {
            let row = ly * self.width;
            for lx in 0..self.width {
                let alpha = self.data[row + lx] as u32;
                if alpha > 0 {
                    visit(
                        (
                            (self.x0 as usize + lx) as u32,
                            (self.y0 as usize + ly) as u32,
                        ),
                        alpha,
                    );
                }
            }
        }
    }
}

fn idx_of(size: PhysicalSize, (x, y): (u32, u32)) -> usize {
    ((y * size.width + x) as usize) * 4
}

fn blend_channel(dst: u8, src: u8, alpha: u32, inv: u32) -> u8 {
    ((src as u32 * alpha + dst as u32 * inv + 127) / 255) as u8
}

// --- Signed distance helpers --------------------------------------------

fn point(p: PhysicalPoint) -> (f32, f32) {
    (p.x as f32, p.y as f32)
}

/// Distance from `p` to the segment `a`–`b`.
fn segment_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len_sq = dx * dx + dy * dy;
    let t = if len_sq <= f32::EPSILON {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len_sq).clamp(0.0, 1.0)
    };
    let (qx, qy) = (a.0 + t * dx - p.0, a.1 + t * dy - p.1);
    (qx * qx + qy * qy).sqrt()
}

/// Signed distance to a rounded box centred at `c` with half extents
/// `half` and corner radius `r`.
fn rounded_box_distance(p: (f32, f32), c: (f32, f32), half: (f32, f32), r: f32) -> f32 {
    let qx = (p.0 - c.0).abs() - (half.0 - r);
    let qy = (p.1 - c.1).abs() - (half.1 - r);
    let outside = (qx.max(0.0) * qx.max(0.0) + qy.max(0.0) * qy.max(0.0)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

/// Approximate signed distance to an ellipse centred at `c` with radii
/// `radii`. Accurate near the boundary, which is all a stroke needs.
fn ellipse_distance(p: (f32, f32), c: (f32, f32), radii: (f32, f32)) -> f32 {
    let (px, py) = (p.0 - c.0, p.1 - c.1);
    let (ax, ay) = (px / radii.0, py / radii.1);
    let (bx, by) = (ax / radii.0, ay / radii.1);
    let k1 = (ax * ax + ay * ay).sqrt();
    let k2 = (bx * bx + by * by).sqrt();
    if k2 <= f32::EPSILON {
        -radii.0.min(radii.1)
    } else {
        k1 * (k1 - 1.0) / k2
    }
}

/// Signed distance to a triangle (negative inside), as the maximum of its
/// edge half-plane distances.
fn triangle_distance(p: (f32, f32), tri: [(f32, f32); 3]) -> f32 {
    let area = (tri[1].0 - tri[0].0) * (tri[2].1 - tri[0].1)
        - (tri[1].1 - tri[0].1) * (tri[2].0 - tri[0].0);
    let sign = if area >= 0.0 { 1.0 } else { -1.0 };
    let mut distance = f32::NEG_INFINITY;
    for i in 0..3 {
        let a = tri[i];
        let b = tri[(i + 1) % 3];
        let (ex, ey) = (b.0 - a.0, b.1 - a.1);
        let len = (ex * ex + ey * ey).sqrt();
        if len <= f32::EPSILON {
            continue;
        }
        // Outward normal for a triangle with the given winding.
        let (nx, ny) = (sign * ey / len, -sign * ex / len);
        distance = distance.max((p.0 - a.0) * nx + (p.1 - a.1) * ny);
    }
    distance
}

fn bounds_of(points: &[(f32, f32)], pad: f32) -> ((f32, f32), (f32, f32)) {
    let mut min = (f32::INFINITY, f32::INFINITY);
    let mut max = (f32::NEG_INFINITY, f32::NEG_INFINITY);
    for p in points {
        min = (min.0.min(p.0), min.1.min(p.1));
        max = (max.0.max(p.0), max.1.max(p.1));
    }
    ((min.0 - pad, min.1 - pad), (max.0 + pad, max.1 + pad))
}

// --- Shape painters ------------------------------------------------------

/// Geometry of an arrowhead for a stroke width and arrow length. Shared
/// with the editor preview (mirrored in `annotationShapes.ts`).
pub(crate) fn arrow_head_length(stroke_width: u32, length: f32) -> f32 {
    ((6 + 3 * stroke_width) as f32).min(length)
}

/// Paint a straight stroke with round caps.
pub(crate) fn paint_line(
    dst: &mut [u8],
    size: PhysicalSize,
    a: PhysicalPoint,
    b: PhysicalPoint,
    stroke_width: u32,
    color: PaintColor,
) {
    let (a, b) = (point(a), point(b));
    let half = stroke_width as f32 / 2.0;
    let (min, max) = bounds_of(&[a, b], half);
    let Some(mut mask) = Mask::new(size, min, max) else {
        return;
    };
    mask.add(min, max, |x, y| segment_distance((x, y), a, b) - half);
    mask.composite(dst, size, color);
}

/// Paint an arrow: a round-capped shaft from `tail` and a filled head that
/// converges exactly on `tip`.
pub(crate) fn paint_arrow(
    dst: &mut [u8],
    size: PhysicalSize,
    tail: PhysicalPoint,
    tip: PhysicalPoint,
    stroke_width: u32,
    color: PaintColor,
) {
    let (tail, tip) = (point(tail), point(tip));
    let (dx, dy) = (tail.0 - tip.0, tail.1 - tip.1);
    let length = (dx * dx + dy * dy).sqrt();
    if length <= f32::EPSILON {
        return;
    }
    let (ux, uy) = (dx / length, dy / length);
    let head = arrow_head_length(stroke_width, length);
    let half_head = head * 0.42;
    let base = (tip.0 + ux * head, tip.1 + uy * head);
    let left = (base.0 - uy * half_head, base.1 + ux * half_head);
    let right = (base.0 + uy * half_head, base.1 - ux * half_head);
    // The shaft stops inside the head so its round cap never pokes past
    // the tip.
    let shaft_end = (tip.0 + ux * head * 0.85, tip.1 + uy * head * 0.85);
    let half = stroke_width as f32 / 2.0;
    let (min, max) = bounds_of(&[tail, tip, left, right], half);
    let Some(mut mask) = Mask::new(size, min, max) else {
        return;
    };
    if length > head {
        let (smin, smax) = bounds_of(&[tail, shaft_end], half);
        mask.add(smin, smax, |x, y| {
            segment_distance((x, y), tail, shaft_end) - half
        });
    }
    let triangle = [tip, left, right];
    let (tmin, tmax) = bounds_of(&triangle, 0.0);
    mask.add(tmin, tmax, |x, y| triangle_distance((x, y), triangle));
    mask.composite(dst, size, color);
}

/// Paint a stroked rectangle with softly rounded corners.
pub(crate) fn paint_rectangle(
    dst: &mut [u8],
    size: PhysicalSize,
    origin: PhysicalPoint,
    rect_size: PhysicalSize,
    stroke_width: u32,
    color: PaintColor,
) {
    let half = (rect_size.width as f32 / 2.0, rect_size.height as f32 / 2.0);
    let centre = (origin.x as f32 + half.0, origin.y as f32 + half.1);
    let stroke_half = stroke_width as f32 / 2.0;
    let radius = (stroke_width as f32).min(half.0).min(half.1);
    let min = (origin.x as f32 - stroke_half, origin.y as f32 - stroke_half);
    let max = (
        origin.x as f32 + rect_size.width as f32 + stroke_half,
        origin.y as f32 + rect_size.height as f32 + stroke_half,
    );
    let Some(mut mask) = Mask::new(size, min, max) else {
        return;
    };
    mask.add(min, max, |x, y| {
        rounded_box_distance((x, y), centre, half, radius).abs() - stroke_half
    });
    mask.composite(dst, size, color);
}

/// Paint a stroked ellipse inscribed in the box `origin`/`box_size`.
pub(crate) fn paint_ellipse(
    dst: &mut [u8],
    size: PhysicalSize,
    origin: PhysicalPoint,
    box_size: PhysicalSize,
    stroke_width: u32,
    color: PaintColor,
) {
    let radii = (
        (box_size.width as f32 / 2.0).max(0.5),
        (box_size.height as f32 / 2.0).max(0.5),
    );
    let centre = (origin.x as f32 + radii.0, origin.y as f32 + radii.1);
    let stroke_half = stroke_width as f32 / 2.0;
    let min = (
        centre.0 - radii.0 - stroke_half,
        centre.1 - radii.1 - stroke_half,
    );
    let max = (
        centre.0 + radii.0 + stroke_half,
        centre.1 + radii.1 + stroke_half,
    );
    let Some(mut mask) = Mask::new(size, min, max) else {
        return;
    };
    mask.add(min, max, |x, y| {
        ellipse_distance((x, y), centre, radii).abs() - stroke_half
    });
    mask.composite(dst, size, color);
}

/// Paint a translucent marker over `origin`/`box_size`. The colour is
/// multiplied into the pixels underneath so highlighted text stays crisp.
pub(crate) fn paint_highlight(
    dst: &mut [u8],
    size: PhysicalSize,
    origin: PhysicalPoint,
    box_size: PhysicalSize,
    color: PaintColor,
) {
    let half = (box_size.width as f32 / 2.0, box_size.height as f32 / 2.0);
    let centre = (origin.x as f32 + half.0, origin.y as f32 + half.1);
    let radius = 3.0_f32.min(half.0).min(half.1);
    let min = (origin.x as f32, origin.y as f32);
    let max = (
        origin.x as f32 + box_size.width as f32,
        origin.y as f32 + box_size.height as f32,
    );
    let Some(mut mask) = Mask::new(size, min, max) else {
        return;
    };
    mask.add(min, max, |x, y| {
        rounded_box_distance((x, y), centre, half, radius)
    });
    mask.composite_multiply(dst, size, color);
}

/// Paint a freehand stroke through `points` with round joins and caps.
pub(crate) fn paint_freehand(
    dst: &mut [u8],
    size: PhysicalSize,
    points: &[PhysicalPoint],
    stroke_width: u32,
    color: PaintColor,
) {
    if points.is_empty() {
        return;
    }
    let pts: Vec<(f32, f32)> = points.iter().copied().map(point).collect();
    let half = stroke_width as f32 / 2.0;
    let (min, max) = bounds_of(&pts, half);
    let Some(mut mask) = Mask::new(size, min, max) else {
        return;
    };
    if pts.len() == 1 {
        let p = pts[0];
        mask.add(min, max, |x, y| segment_distance((x, y), p, p) - half);
    }
    for pair in pts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (smin, smax) = bounds_of(&[a, b], half);
        mask.add(smin, smax, |x, y| segment_distance((x, y), a, b) - half);
    }
    mask.composite(dst, size, color);
}

/// Paint a numbered badge: a filled disc, a thin contrast ring, and the
/// number centred in the disc.
pub(crate) fn paint_badge(
    dst: &mut [u8],
    size: PhysicalSize,
    center: PhysicalPoint,
    radius: u32,
    color: PaintColor,
    number: u32,
) {
    let c = point(center);
    let r = radius as f32;
    let min = (c.0 - r, c.1 - r);
    let max = (c.0 + r, c.1 + r);
    let ink = contrast_ink(color);
    let disc_distance = move |x: f32, y: f32| {
        let (dx, dy) = (x - c.0, y - c.1);
        (dx * dx + dy * dy).sqrt() - r
    };
    if let Some(mut disc) = Mask::new(size, min, max) {
        disc.add(min, max, disc_distance);
        disc.composite(dst, size, color);
    }
    let ring_width = (r / 9.0).max(1.5);
    if let Some(mut ring) = Mask::new(size, min, max) {
        ring.add(min, max, |x, y| {
            let d = disc_distance(x, y);
            // Annulus [r - ring_width, r].
            d.max(-d - ring_width)
        });
        ring.composite(dst, size, ink);
    }
    let digits = number.to_string();
    let font_px = match digits.len() {
        1 => r * 1.1,
        2 => r * 0.92,
        _ => r * 0.7,
    };
    paint_centered_label(dst, size, c, &digits, font_px, ink);
}

// --- Text ----------------------------------------------------------------

struct LaidOutGlyph {
    glyph: Glyph,
}

/// Lay `line` out from `(x, baseline)` and return the glyphs plus the
/// advance width.
fn layout_line(line: &str, x: f32, baseline: f32, scale: PxScale) -> (Vec<LaidOutGlyph>, f32) {
    let scaled = font().as_scaled(scale);
    let mut glyphs = Vec::new();
    let mut cursor = x;
    let mut previous = None;
    for ch in line.chars() {
        if ch.is_control() {
            continue;
        }
        let id = scaled.glyph_id(printable(ch));
        if let Some(prev) = previous {
            cursor += scaled.kern(prev, id);
        }
        glyphs.push(LaidOutGlyph {
            glyph: id.with_scale_and_position(scale, ab_glyph::point(cursor, baseline)),
        });
        cursor += scaled.h_advance(id);
        previous = Some(id);
    }
    (glyphs, cursor - x)
}

/// Convert a CSS-style font size (pixels per em) to the font's `PxScale`.
fn em_scale(font_px: f32) -> PxScale {
    let f = font();
    let units = f.units_per_em().unwrap_or(2048.0);
    PxScale::from(font_px * f.height_unscaled() / units)
}

fn rasterize_glyphs(mask: &mut Mask, glyphs: Vec<LaidOutGlyph>) {
    for item in glyphs {
        if let Some(outlined) = font().outline_glyph(item.glyph) {
            let bounds = outlined.px_bounds();
            let (ox, oy) = (bounds.min.x as i32, bounds.min.y as i32);
            outlined.draw(|gx, gy, coverage| {
                mask.raise(ox + gx as i32, oy + gy as i32, coverage);
            });
        }
    }
}

/// Measure the advance width of `line` at `font_px` pixels per em.
pub fn measure_text_line(line: &str, font_px: f32) -> f32 {
    layout_line(line, 0.0, 0.0, em_scale(font_px)).1
}

/// Paint a text annotation whose box starts at `origin`. Lines break only
/// on `\n`; the text is drawn in `color` with a contrast outline so it
/// stays legible on any background.
pub(crate) fn paint_text(
    dst: &mut [u8],
    size: PhysicalSize,
    origin: PhysicalPoint,
    text: &str,
    color: PaintColor,
    stroke: AnnotationStroke,
) {
    let truncated: String = text.chars().take(MAX_TEXT_CHARS).collect();
    if truncated.trim().is_empty() {
        return;
    }
    let font_px = text_font_px(stroke) as f32;
    let halo = text_halo_px(stroke) as f32;
    let padding = text_padding_px(stroke) as f32;
    let scale = em_scale(font_px);
    let scaled = font().as_scaled(scale);
    let line_height = font_px * TEXT_LINE_HEIGHT;
    // Same baseline rule as the canvas preview: the font's ascent/descent
    // box is centred in the line box.
    let baseline_offset = line_height / 2.0 + (scaled.ascent() + scaled.descent()) / 2.0;
    let left = origin.x as f32 + padding;
    let top = origin.y as f32 + padding;

    let mut glyphs = Vec::new();
    let mut max_width = 0.0_f32;
    let mut line_count = 0_usize;
    for (index, line) in truncated.split('\n').enumerate() {
        let baseline = top + index as f32 * line_height + baseline_offset;
        let (line_glyphs, width) = layout_line(line, left, baseline, scale);
        glyphs.extend(line_glyphs);
        max_width = max_width.max(width);
        line_count = index + 1;
    }
    let pad = halo + 2.0;
    let min = (left - pad, top - pad);
    let max = (
        left + max_width + pad,
        top + line_count as f32 * line_height + pad,
    );
    let Some(mut mask) = Mask::new(size, min, max) else {
        return;
    };
    rasterize_glyphs(&mut mask, glyphs);
    mask.dilated(halo).composite(dst, size, contrast_ink(color));
    mask.composite(dst, size, color);
}

/// Paint `label` centred on `centre` (used for badge numbers).
fn paint_centered_label(
    dst: &mut [u8],
    size: PhysicalSize,
    centre: (f32, f32),
    label: &str,
    font_px: f32,
    color: PaintColor,
) {
    let scale = em_scale(font_px);
    // Lay out at the origin, measure the inked bounds, then shift so the
    // ink (not the advance box) is centred.
    let (probe, _) = layout_line(label, 0.0, 0.0, scale);
    let mut min = (f32::INFINITY, f32::INFINITY);
    let mut max = (f32::NEG_INFINITY, f32::NEG_INFINITY);
    for item in &probe {
        if let Some(outlined) = font().outline_glyph(item.glyph.clone()) {
            let b = outlined.px_bounds();
            min = (min.0.min(b.min.x), min.1.min(b.min.y));
            max = (max.0.max(b.max.x), max.1.max(b.max.y));
        }
    }
    if !min.0.is_finite() {
        return;
    }
    let shift_x = (centre.0 - (min.0 + max.0) / 2.0).round();
    let shift_y = (centre.1 - (min.1 + max.1) / 2.0).round();
    let (glyphs, _) = layout_line(label, shift_x, shift_y, scale);
    let mask_min = (min.0 + shift_x, min.1 + shift_y);
    let mask_max = (max.0 + shift_x, max.1 + shift_y);
    let Some(mut mask) = Mask::new(size, mask_min, mask_max) else {
        return;
    };
    rasterize_glyphs(&mut mask, glyphs);
    mask.composite(dst, size, color);
}

// --- Blur ----------------------------------------------------------------

/// Redact a region with a strong, smooth blur. Three box-blur passes of
/// `radius` approximate a Gaussian; every sample comes from the
/// **immutable source** so the redaction cannot be defeated by z-order or
/// by re-flattening. Alpha is forced opaque.
pub(crate) fn paint_blur(
    src: &[u8],
    dst: &mut [u8],
    size: PhysicalSize,
    origin: PhysicalPoint,
    blur_size: PhysicalSize,
    radius: u32,
) {
    let x0 = (origin.x as i64).max(0);
    let y0 = (origin.y as i64).max(0);
    let x1 = (origin.x as i64 + blur_size.width as i64).min(size.width as i64);
    let y1 = (origin.y as i64 + blur_size.height as i64).min(size.height as i64);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let radius = radius.clamp(1, MAX_BLUR_RADIUS) as i64;
    const PASSES: i64 = 3;
    // Work on the region plus the full support of the blur kernel, so
    // every output pixel sees exactly the samples a whole-image blur would.
    let reach = radius * PASSES;
    let wx0 = (x0 - reach).max(0);
    let wy0 = (y0 - reach).max(0);
    let wx1 = (x1 + reach).min(size.width as i64);
    let wy1 = (y1 + reach).min(size.height as i64);
    let ww = (wx1 - wx0) as usize;
    let wh = (wy1 - wy0) as usize;
    let mut plane = vec![0_u16; ww * wh];
    let mut scratch = vec![0_u16; ww * wh];
    let mut prefix = vec![0_u32; ww.max(wh) + 1];

    for channel in 0..3 {
        // 10.6 fixed point keeps sub-pixel precision across the passes.
        for wy in 0..wh {
            let src_row = ((wy0 as usize + wy) * size.width as usize + wx0 as usize) * 4;
            for wx in 0..ww {
                plane[wy * ww + wx] = (src[src_row + wx * 4 + channel] as u16) << 6;
            }
        }
        for _ in 0..PASSES {
            // Horizontal pass: plane -> scratch.
            for wy in 0..wh {
                let row = wy * ww;
                prefix[0] = 0;
                for wx in 0..ww {
                    prefix[wx + 1] = prefix[wx] + plane[row + wx] as u32;
                }
                for wx in 0..ww {
                    let lo = (wx as i64 - radius).max(0) as usize;
                    let hi = (wx as i64 + radius + 1).min(ww as i64) as usize;
                    let count = (hi - lo) as u32;
                    scratch[row + wx] = ((prefix[hi] - prefix[lo] + count / 2) / count) as u16;
                }
            }
            // Vertical pass: scratch -> plane.
            for wx in 0..ww {
                prefix[0] = 0;
                for wy in 0..wh {
                    prefix[wy + 1] = prefix[wy] + scratch[wy * ww + wx] as u32;
                }
                for wy in 0..wh {
                    let lo = (wy as i64 - radius).max(0) as usize;
                    let hi = (wy as i64 + radius + 1).min(wh as i64) as usize;
                    let count = (hi - lo) as u32;
                    plane[wy * ww + wx] = ((prefix[hi] - prefix[lo] + count / 2) / count) as u16;
                }
            }
        }
        for y in y0..y1 {
            let wy = (y - wy0) as usize;
            for x in x0..x1 {
                let wx = (x - wx0) as usize;
                let value = ((plane[wy * ww + wx] + 32) >> 6).min(255) as u8;
                dst[idx_of(size, (x as u32, y as u32)) + channel] = value;
            }
        }
    }
    for y in y0..y1 {
        for x in x0..x1 {
            dst[idx_of(size, (x as u32, y as u32)) + 3] = 0xFF;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_table_shared_with_the_preview_matches_the_embedded_font() {
        let table: Vec<(u32, u32)> =
            serde_json::from_str(include_str!("../data/fonts/coverage.json"))
                .expect("coverage.json is a list of [first, last] pairs");
        assert_eq!(table, font_coverage_ranges());
    }

    #[test]
    fn characters_without_a_glyph_draw_the_fallback() {
        assert_eq!(printable('A'), 'A');
        assert_eq!(printable('é'), 'é');
        assert_eq!(printable('\u{1F600}'), MISSING_GLYPH_FALLBACK);
        assert!(
            measure_text_line("\u{1F600}", 28.0) > 0.0,
            "an uncovered character still occupies the fallback's width"
        );
    }
}
