//! Normalized annotation entities + deterministic flatten pipeline.
//!
//! Tracer 04 ships three annotation primitives: Arrow, Rectangle, and a
//! fixed-size Numbered Badge. Each annotation is a typed entity with a
//! stable id, geometry, style, and z-order. The Rust core flattens the
//! entities into an RGBA buffer at the physical crop resolution before
//! the buffer is published to the clipboard or written to the cache.
//!
//! See `docs/adr/0003-physical-coordinate-ownership.md` for the
//! coordinate conventions. Annotations use the same physical-pixel space
//! as `PhysicalBounds`: the origin is the physical crop's top-left corner
//! and the axes extend rightward and downward.
//!
//! The flatten pipeline is a pure function so it can be unit-tested with
//! deterministic golden buffers. The synthetic and Windows platforms
//! share the same code path.

use serde::{Deserialize, Serialize};

/// Stable, frontend-generated annotation id. The id is unique within a
/// capture session and is preserved across undo / redo so a badge number
/// is bound to the same badge even after the user redoes a deletion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AnnotationId(pub u64);

/// The annotation geometry. Discriminated by [`AnnotationKind`]. Every
/// coordinate is in physical pixels relative to the active crop's
/// top-left corner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AnnotationGeometry {
    /// Arrow: a stroked line from `tail` to `tip` plus a filled
    /// arrowhead at the tip.
    Arrow {
        /// Tail point in physical pixels.
        tail: PhysicalPoint,
        /// Tip point in physical pixels.
        tip: PhysicalPoint,
    },
    /// Line: a straight round-capped stroke from `tail` to `tip`.
    Line {
        /// Start point in physical pixels.
        tail: PhysicalPoint,
        /// End point in physical pixels.
        tip: PhysicalPoint,
    },
    /// Rectangle: a stroked axis-aligned rectangle with softly rounded
    /// corners.
    Rectangle {
        /// Top-left corner.
        origin: PhysicalPoint,
        /// Width / height.
        size: PhysicalSize,
    },
    /// Ellipse: a stroked ellipse inscribed in the box `origin`/`size`.
    Ellipse {
        /// Top-left corner of the bounding box.
        origin: PhysicalPoint,
        /// Bounding box extent.
        size: PhysicalSize,
    },
    /// Highlight: a translucent marker. The colour is multiplied into
    /// the pixels underneath, and highlights always flatten beneath the
    /// other annotation kinds so they mark the screenshot itself.
    Highlight {
        /// Top-left corner.
        origin: PhysicalPoint,
        /// Width / height.
        size: PhysicalSize,
    },
    /// Freehand: a round-joined stroke through `points`, in order.
    Freehand {
        /// Stroke vertices in physical pixels.
        points: Vec<PhysicalPoint>,
    },
    /// Numbered badge: a fixed-size filled circle with a centred digit.
    /// The geometry is the centre point and the radius in physical
    /// pixels. The badge number is carried by [`Annotation::number`].
    NumberedBadge {
        /// Centre of the badge.
        center: PhysicalPoint,
        /// Radius in physical pixels (typically `BADGE_RADIUS_PX`).
        radius: u32,
    },
    /// Text label. The rasterizer draws the text in the annotation
    /// colour with a contrast outline, at a font size chosen by the
    /// stroke preset, breaking lines only on `\n`.
    Text {
        /// Top-left of the text box, in physical pixels.
        origin: PhysicalPoint,
        /// Box extent as measured by the editor. Used for selection and
        /// hit-testing; the rasterizer does not wrap or clip to it.
        size: PhysicalSize,
        /// User-authored text. Embedded `\n` starts a new line.
        text: String,
    },
    /// Blur/redaction. Rasterizer samples the **immutable source
    /// framebuffer** (not the in-flight output buffer) so the
    /// redaction cannot be defeated by reordering the z-order or
    /// rerunning the flatten pipeline without blur.
    Blur {
        /// Top-left of the blur region.
        origin: PhysicalPoint,
        /// Blur region extent.
        size: PhysicalSize,
        /// Half-extent of one box-blur pass. The rasterizer runs three
        /// passes, which approximates a Gaussian with a standard
        /// deviation close to `radius`.
        radius: u32,
    },
}

/// Annotation style. The palette and stroke presets live in
/// [`AnnotationColor`] and [`AnnotationStroke`]; both are typed enums
/// rather than free-form values so the toolbar can bind shortcuts to a
/// finite set of choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationColor {
    /// Red.
    Red,
    /// Green.
    Green,
    /// Blue.
    Blue,
    /// Yellow.
    Yellow,
    /// White.
    White,
}

impl AnnotationColor {
    /// Resolve to an `(R, G, B, A)` tuple. Alpha is `0xFF` — annotations
    /// are opaque.
    pub const fn rgba(self) -> (u8, u8, u8, u8) {
        match self {
            Self::Red => (0xE5, 0x3B, 0x3B, 0xFF),
            Self::Green => (0x3B, 0xE5, 0x5C, 0xFF),
            Self::Blue => (0x3B, 0x82, 0xE5, 0xFF),
            Self::Yellow => (0xF6, 0xE3, 0x3B, 0xFF),
            Self::White => (0xFF, 0xFF, 0xFF, 0xFF),
        }
    }

    /// Resolve to a packed [`PaintColor`]. The struct form is what the
    /// internal rasterizer consumes so the paint functions can stay
    /// under clippy's argument-count limit.
    pub const fn paint(self) -> PaintColor {
        let (r, g, b, a) = self.rgba();
        PaintColor { r, g, b, a }
    }
}

/// Packed RGBA color used by the internal rasterizer. Decoupled from
/// [`AnnotationColor`] so paint helpers can take a single value rather
/// than four bytes (which would push them past clippy's argument
/// count threshold).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaintColor {
    /// Red channel.
    pub r: u8,
    /// Green channel.
    pub g: u8,
    /// Blue channel.
    pub b: u8,
    /// Alpha channel.
    pub a: u8,
}

/// Stroke width presets. The set is closed: the toolbar binds the three
/// preset buttons rather than offering a free-form slider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationStroke {
    /// 2 px stroke.
    Thin,
    /// 4 px stroke.
    Medium,
    /// 8 px stroke.
    Thick,
}

impl AnnotationStroke {
    /// Resolve to a width in physical pixels.
    pub const fn width_px(self) -> u32 {
        match self {
            Self::Thin => 2,
            Self::Medium => 4,
            Self::Thick => 8,
        }
    }
}

/// Default radius (in physical pixels) for the numbered badge. The
/// spec requires a fixed-size badge; this constant is the single source
/// of truth so the toolbar and the rasterizer agree.
pub const BADGE_RADIUS_PX: u32 = 18;

/// A normalized annotation entity. The id, geometry, style, and z-order
/// are all the rasterizer needs to flatten; the badge number lives on
/// the entity (not the geometry) so an id ↔ number binding is stable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Annotation {
    /// Stable id.
    pub id: AnnotationId,
    /// Geometry variant + payload.
    pub geometry: AnnotationGeometry,
    /// Stroke color.
    pub color: AnnotationColor,
    /// Stroke width.
    pub stroke: AnnotationStroke,
    /// Z-order: lower numbers paint first. Two annotations with the same
    /// z-order are rendered in insertion order so the output stays
    /// deterministic across runs.
    pub z_order: i32,
    /// Populated for [`AnnotationGeometry::NumberedBadge`]; `None` for
    /// every other variant. Kept on the outer struct so the wire shape
    /// mirrors the editor store 1:1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
}

impl Annotation {
    /// Build a straight line annotation.
    pub fn line(
        id: AnnotationId,
        tail: PhysicalPoint,
        tip: PhysicalPoint,
        color: AnnotationColor,
        stroke: AnnotationStroke,
        z_order: i32,
    ) -> Self {
        Self {
            id,
            geometry: AnnotationGeometry::Line { tail, tip },
            color,
            stroke,
            z_order,
            number: None,
        }
    }

    /// Build a stroked ellipse inscribed in `origin`/`size`.
    pub fn ellipse(
        id: AnnotationId,
        origin: PhysicalPoint,
        size: PhysicalSize,
        color: AnnotationColor,
        stroke: AnnotationStroke,
        z_order: i32,
    ) -> Self {
        Self {
            id,
            geometry: AnnotationGeometry::Ellipse { origin, size },
            color,
            stroke,
            z_order,
            number: None,
        }
    }

    /// Build a translucent highlight over `origin`/`size`.
    pub fn highlight(
        id: AnnotationId,
        origin: PhysicalPoint,
        size: PhysicalSize,
        color: AnnotationColor,
        z_order: i32,
    ) -> Self {
        Self {
            id,
            geometry: AnnotationGeometry::Highlight { origin, size },
            color,
            stroke: AnnotationStroke::Medium,
            z_order,
            number: None,
        }
    }

    /// Build a freehand stroke through `points`.
    pub fn freehand(
        id: AnnotationId,
        points: Vec<PhysicalPoint>,
        color: AnnotationColor,
        stroke: AnnotationStroke,
        z_order: i32,
    ) -> Self {
        Self {
            id,
            geometry: AnnotationGeometry::Freehand { points },
            color,
            stroke,
            z_order,
            number: None,
        }
    }

    /// Convenience constructor for an arrow.
    pub fn arrow(
        id: AnnotationId,
        tail: PhysicalPoint,
        tip: PhysicalPoint,
        color: AnnotationColor,
        stroke: AnnotationStroke,
        z_order: i32,
    ) -> Self {
        Self {
            id,
            geometry: AnnotationGeometry::Arrow { tail, tip },
            color,
            stroke,
            z_order,
            number: None,
        }
    }

    /// Convenience constructor for a rectangle.
    pub fn rectangle(
        id: AnnotationId,
        origin: PhysicalPoint,
        size: PhysicalSize,
        color: AnnotationColor,
        stroke: AnnotationStroke,
        z_order: i32,
    ) -> Self {
        Self {
            id,
            geometry: AnnotationGeometry::Rectangle { origin, size },
            color,
            stroke,
            z_order,
            number: None,
        }
    }

    /// Convenience constructor for a numbered badge.
    pub fn numbered_badge(
        id: AnnotationId,
        center: PhysicalPoint,
        radius: u32,
        number: u32,
        color: AnnotationColor,
        stroke: AnnotationStroke,
        z_order: i32,
    ) -> Self {
        Self {
            id,
            geometry: AnnotationGeometry::NumberedBadge { center, radius },
            color,
            stroke,
            z_order,
            number: Some(number),
        }
    }

    /// Convenience constructor for a text annotation.
    pub fn text(
        id: AnnotationId,
        origin: PhysicalPoint,
        size: PhysicalSize,
        text: String,
        color: AnnotationColor,
        stroke: AnnotationStroke,
        z_order: i32,
    ) -> Self {
        Self {
            id,
            geometry: AnnotationGeometry::Text { origin, size, text },
            color,
            stroke,
            z_order,
            number: None,
        }
    }

    /// Convenience constructor for a blur/redaction annotation.
    pub fn blur(
        id: AnnotationId,
        origin: PhysicalPoint,
        size: PhysicalSize,
        radius: u32,
        z_order: i32,
    ) -> Self {
        // Color + stroke are ignored by the blur rasterizer but kept
        // on the wire for shape uniformity with the other variants.
        Self {
            id,
            geometry: AnnotationGeometry::Blur {
                origin,
                size,
                radius,
            },
            color: AnnotationColor::White,
            stroke: AnnotationStroke::Medium,
            z_order,
            number: None,
        }
    }
}

// Re-export the physical types from the coordinate module so this file
// is self-contained for downstream callers.
pub use crate::coordinate::{PhysicalPoint, PhysicalSize};
use crate::raster;

/// Flatten a list of annotations into the source RGBA buffer in
/// deterministic z-order. Returns the annotated RGBA. The buffer is
/// always copied into a fresh `Vec<u8>` so callers do not need to
/// pre-allocate; the source slice is left untouched.
///
/// Determinism: highlights are painted first, then everything else; within
/// each group annotations are sorted by `(z_order, id)` and rasterized in
/// that order. Two annotations sharing `z_order` and `id` paint the
/// same pixels every time, so the export PNG and the clipboard bitmap
/// stay byte-identical across rebakes.
///
/// Source vs. destination: the input slice is the *immutable* source
/// framebuffer (the frozen crop pixels). The output buffer is a fresh
/// copy of the source; blur samples the original `src` and every painter
/// writes to `dst`. This split is what makes the blur
/// leak guard structural: a pipeline that forgets to flatten loses
/// the blur along with the export.
pub fn flatten_annotations(rgba: &[u8], size: PhysicalSize, annotations: &[Annotation]) -> Vec<u8> {
    assert_eq!(
        rgba.len(),
        (size.width as usize) * (size.height as usize) * 4,
        "flatten_annotations: rgba buffer length does not match declared size",
    );
    let mut sorted: Vec<&Annotation> = annotations.iter().collect();
    // Highlights mark the screenshot itself, so they flatten beneath
    // every other kind regardless of z-order.
    sorted.sort_by_key(|a| {
        let above_highlights = !matches!(a.geometry, AnnotationGeometry::Highlight { .. });
        (above_highlights, a.z_order, a.id.0)
    });
    let mut out = rgba.to_vec();
    for annotation in sorted {
        paint_annotation(rgba, &mut out, size, annotation);
    }
    out
}

/// Paint a single annotation. The `src` slice is the immutable source
/// framebuffer; the `dst` slice is the running output buffer (already
/// a copy of `src`). Blur reads from `src`; every other variant blends
/// onto `dst` only.
pub fn paint_annotation(src: &[u8], dst: &mut [u8], size: PhysicalSize, annotation: &Annotation) {
    let color = annotation.color.paint();
    let stroke_width = annotation.stroke.width_px();
    match annotation.geometry {
        AnnotationGeometry::Arrow { tail, tip } => {
            raster::paint_arrow(dst, size, tail, tip, stroke_width, color);
        }
        AnnotationGeometry::Line { tail, tip } => {
            raster::paint_line(dst, size, tail, tip, stroke_width, color);
        }
        AnnotationGeometry::Rectangle {
            origin,
            size: rect_size,
        } => {
            raster::paint_rectangle(dst, size, origin, rect_size, stroke_width, color);
        }
        AnnotationGeometry::Ellipse {
            origin,
            size: box_size,
        } => {
            raster::paint_ellipse(dst, size, origin, box_size, stroke_width, color);
        }
        AnnotationGeometry::Highlight {
            origin,
            size: box_size,
        } => {
            raster::paint_highlight(dst, size, origin, box_size, color);
        }
        AnnotationGeometry::Freehand { ref points } => {
            raster::paint_freehand(dst, size, points, stroke_width, color);
        }
        AnnotationGeometry::NumberedBadge { center, radius } => {
            let number = annotation.number.unwrap_or(0);
            raster::paint_badge(dst, size, center, radius, color, number);
        }
        AnnotationGeometry::Text {
            origin, ref text, ..
        } => {
            raster::paint_text(dst, size, origin, text, color, annotation.stroke);
        }
        AnnotationGeometry::Blur {
            origin,
            size: blur_size,
            radius,
        } => {
            raster::paint_blur(src, dst, size, origin, blur_size, radius);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_rgba(w: u32, h: u32) -> Vec<u8> {
        vec![0u8; (w as usize) * (h as usize) * 4]
    }

    fn pixel_at(rgba: &[u8], w: u32, x: u32, y: u32) -> (u8, u8, u8, u8) {
        let idx = ((y * w + x) as usize) * 4;
        (rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3])
    }

    #[test]
    fn flatten_sorts_by_z_order_then_id() {
        let size = PhysicalSize::new(10, 10);
        let rgba = empty_rgba(10, 10);
        let a1 = Annotation::arrow(
            AnnotationId(1),
            PhysicalPoint::new(0, 0),
            PhysicalPoint::new(1, 0),
            AnnotationColor::Red,
            AnnotationStroke::Thin,
            5,
        );
        let a2 = Annotation::rectangle(
            AnnotationId(2),
            PhysicalPoint::new(2, 2),
            PhysicalSize::new(3, 3),
            AnnotationColor::Blue,
            AnnotationStroke::Thin,
            0, // earlier z_order
        );
        let a3 = Annotation::arrow(
            AnnotationId(3),
            PhysicalPoint::new(5, 5),
            PhysicalPoint::new(6, 5),
            AnnotationColor::Green,
            AnnotationStroke::Thin,
            5,
        );
        // Insert out of order: a1 (z=5), a2 (z=0), a3 (z=5).
        let out = flatten_annotations(&rgba, size, &[a1.clone(), a2.clone(), a3.clone()]);
        // The rectangle's blue stroke must appear in the output — i.e.
        // z=0 paints first. The 5x5 area around (2,2) should now contain
        // non-zero bytes.
        let (r, _, _, _) = pixel_at(&out, 10, 2, 2);
        assert!(
            r > 0 || pixel_at(&out, 10, 2, 2).1 > 0,
            "rectangle with z=0 must be rasterized"
        );
        // Determinism: rerun yields the same bytes.
        let again = flatten_annotations(&rgba, size, &[a1, a2, a3]);
        assert_eq!(out, again);
    }

    #[test]
    fn flatten_is_deterministic_for_identical_input() {
        let size = PhysicalSize::new(20, 20);
        let rgba = empty_rgba(20, 20);
        let annotations = vec![
            Annotation::arrow(
                AnnotationId(1),
                PhysicalPoint::new(1, 1),
                PhysicalPoint::new(10, 5),
                AnnotationColor::Yellow,
                AnnotationStroke::Medium,
                0,
            ),
            Annotation::rectangle(
                AnnotationId(2),
                PhysicalPoint::new(5, 5),
                PhysicalSize::new(8, 4),
                AnnotationColor::White,
                AnnotationStroke::Thin,
                0,
            ),
            Annotation::numbered_badge(
                AnnotationId(3),
                PhysicalPoint::new(15, 15),
                BADGE_RADIUS_PX,
                7,
                AnnotationColor::Red,
                AnnotationStroke::Thin,
                0,
            ),
        ];
        let first = flatten_annotations(&rgba, size, &annotations);
        let second = flatten_annotations(&rgba, size, &annotations);
        assert_eq!(
            first, second,
            "identical input must produce identical output"
        );
        // Output must differ from the input (annotations actually painted).
        assert_ne!(first, rgba);
    }

    #[test]
    fn rectangle_paints_stroke_around_bounds() {
        let size = PhysicalSize::new(20, 20);
        let src = empty_rgba(20, 20);
        let mut rgba = src.clone();
        let ann = Annotation::rectangle(
            AnnotationId(1),
            PhysicalPoint::new(2, 3),
            PhysicalSize::new(6, 4),
            AnnotationColor::Red,
            AnnotationStroke::Thin,
            0,
        );
        paint_annotation(&src, &mut rgba, size, &ann);
        // Top-left corner (2,3) should be red; interior (4,4) should
        // remain transparent because tracer-04 ships unfilled rectangles.
        let (r, g, b, a) = pixel_at(&rgba, 20, 2, 3);
        assert_eq!((r, g, b, a), (0xE5, 0x3B, 0x3B, 0xFF));
        let (_, _, _, a_mid) = pixel_at(&rgba, 20, 4, 4);
        assert_eq!(a_mid, 0, "interior must stay unfilled");
    }

    #[test]
    fn arrow_paints_line_and_head() {
        let size = PhysicalSize::new(30, 30);
        let src = empty_rgba(30, 30);
        let mut rgba = src.clone();
        let ann = Annotation::arrow(
            AnnotationId(1),
            PhysicalPoint::new(2, 2),
            PhysicalPoint::new(20, 20),
            AnnotationColor::Green,
            AnnotationStroke::Medium,
            0,
        );
        paint_annotation(&src, &mut rgba, size, &ann);
        // A pixel mid-line should be painted (line passes through (10, 10)).
        let (_, g, _, _) = pixel_at(&rgba, 30, 10, 10);
        assert!(g > 0, "mid-line must be painted green");
        // A pixel at the arrowhead should also be painted.
        let (_, g_tip, _, _) = pixel_at(&rgba, 30, 20, 20);
        assert!(g_tip > 0, "tip pixel must be painted");
    }

    #[test]
    fn badge_paints_filled_circle_with_digit() {
        let size = PhysicalSize::new(60, 60);
        let src = empty_rgba(60, 60);
        let mut rgba = src.clone();
        let ann = Annotation::numbered_badge(
            AnnotationId(1),
            PhysicalPoint::new(30, 30),
            BADGE_RADIUS_PX,
            1,
            AnnotationColor::Blue,
            AnnotationStroke::Thin,
            0,
        );
        paint_annotation(&src, &mut rgba, size, &ann);
        // The disc body is the badge colour.
        assert_eq!(
            pixel_at(&rgba, 60, 18, 30),
            AnnotationColor::Blue.rgba(),
            "badge body must be the fill colour"
        );
        // The ring just inside the disc boundary contrasts with the fill:
        // white on the dark blue badge.
        let (r, g, b, _) = pixel_at(&rgba, 60, 30, 30 + BADGE_RADIUS_PX - 2);
        assert_eq!((r, g, b), (0xFF, 0xFF, 0xFF), "badge ring must contrast");
        // The numeral is drawn in the same contrast ink near the centre.
        let mut numeral_pixels = 0;
        for y in 22..38 {
            for x in 22..38 {
                let (r, g, b, _) = pixel_at(&rgba, 60, x, y);
                if (r, g, b) == (0xFF, 0xFF, 0xFF) {
                    numeral_pixels += 1;
                }
            }
        }
        assert!(numeral_pixels > 10, "badge numeral must be painted");
        // Outside the disc nothing is touched.
        assert_eq!(pixel_at(&rgba, 60, 2, 2), (0, 0, 0, 0));
    }

    /// Badges above nine render every digit instead of saturating.
    #[test]
    fn badge_renders_multi_digit_numbers() {
        let size = PhysicalSize::new(60, 60);
        let src = empty_rgba(60, 60);
        let paint = |number: u32| {
            let mut rgba = src.clone();
            let ann = Annotation::numbered_badge(
                AnnotationId(1),
                PhysicalPoint::new(30, 30),
                BADGE_RADIUS_PX,
                number,
                AnnotationColor::Red,
                AnnotationStroke::Thin,
                0,
            );
            paint_annotation(&src, &mut rgba, size, &ann);
            rgba
        };
        assert_ne!(paint(9), paint(12), "12 must not render as 9");
        assert_ne!(paint(12), paint(13));
    }

    #[test]
    fn empty_annotation_list_returns_source_buffer() {
        let size = PhysicalSize::new(4, 4);
        let mut rgba = vec![0xAAu8; 4 * 4 * 4];
        // Add a sentinel value to prove identity.
        rgba[10] = 0x77;
        let out = flatten_annotations(&rgba, size, &[]);
        assert_eq!(out, rgba);
    }

    // --- Tracer-05 text + blur tests --------------------------------

    /// Build an RGBA buffer where the interior of the `text_box` is
    /// uniformly bright (white) and the rest is uniformly dark
    /// (black). Used by the plate-contrast tests so the source
    /// luminance is unambiguous.
    fn two_tone_rgba(w: u32, h: u32, box_origin: PhysicalPoint, box_size: PhysicalSize) -> Vec<u8> {
        let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) as usize) * 4;
                rgba[idx + 3] = 0xFF; // alpha opaque
                if x >= box_origin.x as u32
                    && x < (box_origin.x + box_size.width as i32) as u32
                    && y >= box_origin.y as u32
                    && y < (box_origin.y + box_size.height as i32) as u32
                {
                    rgba[idx] = 0xFF;
                    rgba[idx + 1] = 0xFF;
                    rgba[idx + 2] = 0xFF;
                }
            }
        }
        rgba
    }

    /// Box covering the entire buffer — used to verify contrast rules
    /// without region-clipping ambiguity.
    fn full_box(w: u32, h: u32) -> (PhysicalPoint, PhysicalSize) {
        (PhysicalPoint::new(0, 0), PhysicalSize::new(w, h))
    }

    fn opaque(w: u32, h: u32, value: u8) -> Vec<u8> {
        let mut rgba = vec![value; (w as usize) * (h as usize) * 4];
        for chunk in rgba.chunks_exact_mut(4) {
            chunk[3] = 0xFF;
        }
        rgba
    }

    fn text_annotation(text: &str, color: AnnotationColor, stroke: AnnotationStroke) -> Annotation {
        Annotation::text(
            AnnotationId(1),
            PhysicalPoint::new(4, 4),
            PhysicalSize::new(100, 40),
            text.to_string(),
            color,
            stroke,
            0,
        )
    }

    fn count_pixels(rgba: &[u8], matches: impl Fn((u8, u8, u8)) -> bool) -> usize {
        rgba.chunks_exact(4)
            .filter(|px| matches((px[0], px[1], px[2])))
            .count()
    }

    /// Text is drawn in the annotation colour with a contrast outline, so
    /// it stays legible whatever is underneath.
    #[test]
    fn text_paints_colour_with_contrast_outline() {
        let size = PhysicalSize::new(160, 60);
        // Red is a dark fill: white outline, even on a white background.
        let src = opaque(160, 60, 0x80);
        let ann = text_annotation("Hi", AnnotationColor::Red, AnnotationStroke::Medium);
        let out = flatten_annotations(&src, size, &[ann]);
        let (r, g, b, _) = AnnotationColor::Red.rgba();
        assert!(
            count_pixels(&out, |px| px == (r, g, b)) > 40,
            "glyph interior must be the annotation colour"
        );
        assert!(
            count_pixels(&out, |(r, g, b)| r > 0xD0 && g > 0xD0 && b > 0xD0) > 40,
            "dark text needs a light outline"
        );

        // Yellow is a bright fill: dark outline.
        let ann = text_annotation("Hi", AnnotationColor::Yellow, AnnotationStroke::Medium);
        let out = flatten_annotations(&src, size, &[ann]);
        assert!(
            count_pixels(&out, |(r, g, b)| r < 0x40 && g < 0x40 && b < 0x40) > 40,
            "bright text needs a dark outline"
        );
    }

    /// Lines break on `\n` only, and each line is painted below the last.
    #[test]
    fn text_honours_explicit_newlines() {
        let size = PhysicalSize::new(160, 90);
        let src = opaque(160, 90, 0x80);
        let ann = text_annotation("one\ntwo", AnnotationColor::Red, AnnotationStroke::Thin);
        let out = flatten_annotations(&src, size, &[ann]);
        let row_has_ink = |y: u32| {
            (0..160).any(|x| {
                let (r, g, b, _) = pixel_at(&out, 160, x, y);
                (r, g, b) != (0x80, 0x80, 0x80)
            })
        };
        // 20 px font, 25 px line height, 4 px origin + 4 px padding.
        assert!((8..33).any(&row_has_ink), "first line must paint");
        assert!((36..58).any(&row_has_ink), "second line must paint");
        assert!(!(70..90).any(&row_has_ink), "nothing below the second line");
    }

    /// The stroke preset selects the font size.
    #[test]
    fn text_size_follows_stroke_preset() {
        let size = PhysicalSize::new(200, 80);
        let src = opaque(200, 80, 0x80);
        let ink = |stroke| {
            let ann = text_annotation("Size", AnnotationColor::Red, stroke);
            let out = flatten_annotations(&src, size, &[ann]);
            count_pixels(&out, |px| px != (0x80, 0x80, 0x80))
        };
        let (thin, medium, thick) = (
            ink(AnnotationStroke::Thin),
            ink(AnnotationStroke::Medium),
            ink(AnnotationStroke::Thick),
        );
        assert!(
            thin < medium && medium < thick,
            "{thin} < {medium} < {thick}"
        );
    }

    /// Accented and non-Latin letters render as real glyphs, not blanks.
    #[test]
    fn text_renders_beyond_ascii() {
        let size = PhysicalSize::new(200, 60);
        let src = opaque(200, 60, 0x80);
        for text in ["é", "Ж", "ß"] {
            let ann = text_annotation(text, AnnotationColor::Red, AnnotationStroke::Medium);
            let out = flatten_annotations(&src, size, &[ann]);
            assert_ne!(out, src, "{text} must paint");
        }
    }

    /// Empty or whitespace-only text leaves the image untouched.
    #[test]
    fn blank_text_paints_nothing() {
        let size = PhysicalSize::new(100, 40);
        let src = opaque(100, 40, 0x80);
        for text in ["", "  ", "\n"] {
            let ann = text_annotation(text, AnnotationColor::Red, AnnotationStroke::Medium);
            assert_eq!(flatten_annotations(&src, size, &[ann]), src);
        }
    }

    /// Text placed partly or wholly outside the image clips without
    /// panicking.
    #[test]
    fn text_clips_to_the_image() {
        let size = PhysicalSize::new(40, 20);
        let src = opaque(40, 20, 0x80);
        for origin in [(-30, -10), (30, 10), (500, 500), (-500, -500)] {
            let ann = Annotation::text(
                AnnotationId(1),
                PhysicalPoint::new(origin.0, origin.1),
                PhysicalSize::new(100, 40),
                "clipped text".to_string(),
                AnnotationColor::Red,
                AnnotationStroke::Thick,
                0,
            );
            let out = flatten_annotations(&src, size, &[ann]);
            assert_eq!(out.len(), src.len());
        }
    }

    /// Blur averages the source pixels inside the blur region. The
    /// leak-guard invariant: a high-contrast secret line under the
    /// blur must NOT survive in pure form. The pattern is a single
    /// column of magenta pixels (a thin secret) over a uniform dark
    /// background; the 9×9 blur kernel samples mostly gray plus one
    /// column of magenta, so the output cannot contain pure magenta.
    #[test]
    fn blur_leak_guard_removes_source_pixels() {
        let w = 30u32;
        let h = 20u32;
        let size = PhysicalSize::new(w, h);
        let mut src = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) as usize) * 4;
                src[idx + 3] = 0xFF;
                if x == 10 && (5..15).contains(&y) {
                    // Single-column "secret" — only one pixel wide.
                    src[idx] = 0xFF;
                    src[idx + 1] = 0x00;
                    src[idx + 2] = 0xFF;
                } else {
                    src[idx] = 0x40;
                    src[idx + 1] = 0x40;
                    src[idx + 2] = 0x40;
                }
            }
        }
        let mut rgba = src.clone();
        let ann = Annotation::blur(
            AnnotationId(1),
            PhysicalPoint::new(5, 5),
            PhysicalSize::new(10, 10),
            4, // 9×9 kernel
            0,
        );
        paint_annotation(&src, &mut rgba, size, &ann);
        // No pixel in the blur region may be the pure-secret magenta.
        // The blur kernel's mean of (1 magenta + 80 gray) / 81 ≈ gray,
        // so the output's R channel stays near 0x40.
        for y in 5..15 {
            for x in 5..15 {
                let (r, g, b, _) = pixel_at(&rgba, w, x, y);
                assert!(
                    !(r == 0xFF && g == 0x00 && b == 0xFF),
                    "secret pixel at ({x},{y}) must not leak through blur"
                );
            }
        }
    }

    /// Blur region that extends past the source right edge averages
    /// only the in-bounds pixels — no wrap-around, no panic.
    #[test]
    fn blur_bounds_clip_to_source() {
        let w = 20u32;
        let h = 10u32;
        let size = PhysicalSize::new(w, h);
        // All bright source for an unambiguous mean.
        let src = vec![0xFFu8; (w * h * 4) as usize];
        let mut rgba = src.clone();
        // Blur extends to x=30 (past the right edge).
        let ann = Annotation::blur(
            AnnotationId(1),
            PhysicalPoint::new(15, 0),
            PhysicalSize::new(15, 10),
            1,
            0,
        );
        paint_annotation(&src, &mut rgba, size, &ann);
        // The right-edge pixels (x=19) must average bright source +
        // out-of-bounds (clipped). They should be bright (R=0xFF)
        // because every in-bounds sample is bright.
        let (r, _, _, _) = pixel_at(&rgba, w, 19, 5);
        assert_eq!(r, 0xFF, "clipped average of bright pixels must be bright");
    }

    /// Blur samples from the immutable source, not from the in-flight
    /// output buffer. If the blur rasterizer were rewired to read
    /// from `dst`, an earlier arrow painted under the blur region
    /// would survive in the output — the leak guard. This test
    /// inverts the invariant: paint an arrow at z=0, a blur at z=1,
    /// and assert the arrow does NOT survive inside the blur region.
    #[test]
    fn blur_samples_from_source_not_in_flight_output() {
        let w = 30u32;
        let h = 20u32;
        let size = PhysicalSize::new(w, h);
        let src = vec![0u8; (w * h * 4) as usize];
        let annotations = vec![
            // An arrow at z=0 that lies *under* the blur region.
            Annotation::arrow(
                AnnotationId(1),
                PhysicalPoint::new(2, 10),
                PhysicalPoint::new(28, 10),
                AnnotationColor::Green,
                AnnotationStroke::Medium,
                0,
            ),
            // A blur at z=1 covering the arrow.
            Annotation::blur(
                AnnotationId(2),
                PhysicalPoint::new(0, 0),
                PhysicalSize::new(w, h),
                2,
                1,
            ),
        ];
        let out = flatten_annotations(&src, size, &annotations);
        // No green pixel (the arrow colour) may survive inside the
        // blur region. The arrow's green is at the centre column; the
        // blur region covers the entire buffer.
        for y in 0..h {
            for x in 0..w {
                let (_r, g, _b, _) = pixel_at(&out, w, x, y);
                assert_eq!(
                    g, 0,
                    "arrow green must not survive blur; leaked at ({x},{y})"
                );
            }
        }
    }

    /// Identical inputs produce identical outputs across two runs for
    /// text + blur (the determinism invariant).
    #[test]
    fn flatten_is_deterministic_for_text_and_blur() {
        let size = PhysicalSize::new(40, 20);
        let (origin, box_size) = full_box(40, 20);
        let src = two_tone_rgba(40, 20, origin, box_size);
        let annotations = vec![
            Annotation::text(
                AnnotationId(1),
                PhysicalPoint::new(2, 2),
                PhysicalSize::new(30, 14),
                "label".to_string(),
                AnnotationColor::Red,
                AnnotationStroke::Thin,
                0,
            ),
            Annotation::blur(
                AnnotationId(2),
                PhysicalPoint::new(0, 0),
                PhysicalSize::new(40, 20),
                2,
                1,
            ),
        ];
        let first = flatten_annotations(&src, size, &annotations);
        let second = flatten_annotations(&src, size, &annotations);
        assert_eq!(first, second, "text + blur flatten must be deterministic");
    }

    /// The text + blur geometry variants round-trip via JSON so the
    /// TypeScript mirror can decode them. Companion to the IPC
    /// contract tests in `src-tauri/tests/ipc_contracts.rs`.
    #[test]
    fn text_and_blur_round_trip_via_json() {
        let text = Annotation::text(
            AnnotationId(7),
            PhysicalPoint::new(10, 20),
            PhysicalSize::new(120, 40),
            "hello\nworld".to_string(),
            AnnotationColor::Yellow,
            AnnotationStroke::Medium,
            3,
        );
        let json = serde_json::to_string(&text).expect("serialize text");
        assert!(json.contains("\"kind\":\"text\""));
        assert!(json.contains("\"text\":\"hello\\nworld\""));
        let parsed: Annotation = serde_json::from_str(&json).expect("deserialize text");
        assert_eq!(parsed, text);

        let blur = Annotation::blur(
            AnnotationId(8),
            PhysicalPoint::new(5, 5),
            PhysicalSize::new(40, 40),
            4,
            5,
        );
        let json = serde_json::to_string(&blur).expect("serialize blur");
        assert!(json.contains("\"kind\":\"blur\""));
        assert!(json.contains("\"radius\":4"));
        let parsed: Annotation = serde_json::from_str(&json).expect("deserialize blur");
        assert_eq!(parsed, blur);
    }

    /// Adversarial multi-size leak guard. Spec validation asks for
    /// secrets at several sizes; this exercises 1-, 2-, and 4-pixel
    /// wide secret columns under blur regions of varying radius so
    /// a regression that happens to satisfy one geometry is caught.
    #[test]
    fn blur_leak_guard_at_multiple_secret_widths() {
        // (src_w, src_h, blur_x, blur_y, blur_w, blur_h, blur_radius,
        //  secret_x, secret_width)
        type Case = (u32, u32, u32, u32, u32, u32, u32, u32, u32);
        let cases: [Case; 4] = [
            (30, 20, 5, 5, 10, 10, 4, 10, 1),
            (40, 30, 5, 5, 20, 20, 2, 15, 2),
            (60, 40, 10, 10, 30, 30, 6, 25, 4),
            (80, 60, 0, 0, 70, 50, 3, 35, 2),
        ];
        for (src_w, src_h, bx, by, bw, bh, radius, secret_x, secret_w) in cases {
            let size = PhysicalSize::new(src_w, src_h);
            // Source: dark gray background with a high-contrast
            // magenta block spanning the blur region. We pick the
            // blur centre as the secret so the average stays magenta
            // — every test pixel must show a non-magenta average
            // *because* the blur replaces the source in `dst`, never
            // because the surrounding gray dilutes a thin line.
            // The blur rasterizer sampling from `src` and writing
            // to `dst` is what we're guarding: the surrounding
            // background is part of the test that the blur region
            // gets replaced.
            let cy = by + bh / 2;
            let mut src = vec![0u8; (src_w * src_h * 4) as usize];
            for y in 0..src_h {
                for x in 0..src_w {
                    let idx = ((y * src_w + x) as usize) * 4;
                    src[idx + 3] = 0xFF;
                    let in_blur = x >= bx && x < bx + bw && y >= by && y < by + bh;
                    let is_secret = in_blur
                        && x >= secret_x
                        && x < secret_x + secret_w
                        && (by..cy + 1).contains(&y);
                    if is_secret {
                        src[idx] = 0xFF;
                        src[idx + 1] = 0x00;
                        src[idx + 2] = 0xFF;
                    } else {
                        src[idx] = 0x40;
                        src[idx + 1] = 0x40;
                        src[idx + 2] = 0x40;
                    }
                }
            }
            let mut rgba = src.clone();
            let ann = Annotation::blur(
                AnnotationId(1),
                PhysicalPoint::new(bx as i32, by as i32),
                PhysicalSize::new(bw, bh),
                radius,
                0,
            );
            paint_annotation(&src, &mut rgba, size, &ann);
            // No pixel inside the blur region may be pure magenta.
            for y in by..by + bh {
                for x in bx..bx + bw {
                    let (r, g, b, _) = pixel_at(&rgba, src_w, x, y);
                    assert!(
                        !(r == 0xFF && g == 0x00 && b == 0xFF),
                        "secret pixel leaked at ({x},{y}) for geometry {src_w}x{src_h} blur={bx},{by}+{bw}x{bh} r={radius} secret_w={secret_w}"
                    );
                }
            }
        }
    }

    /// Joint text + blur export path (mirrors the `save_capture_as`
    /// flatten pipeline). A blur covering part of the source + a
    /// text annotation elsewhere must both appear in the output and
    /// the blur region must still not leak.
    #[test]
    fn joint_text_and_blur_export_path() {
        let size = PhysicalSize::new(80, 60);
        // Thin magenta "secret" line under the blur region so the
        // 9×9 box-blur kernel averages mostly gray plus one column
        // of magenta. The pure-magenta leak detection still holds
        // because a uniform-secret block would simply average back
        // to itself (no leak to detect).
        let mut src = vec![0u8; (80 * 60 * 4) as usize];
        for y in 0..60u32 {
            for x in 0..80u32 {
                let idx = ((y * 80 + x) as usize) * 4;
                src[idx + 3] = 0xFF;
                if x == 45 && (20..40).contains(&y) {
                    src[idx] = 0xFF;
                    src[idx + 1] = 0x00;
                    src[idx + 2] = 0xFF;
                } else {
                    src[idx] = 0x40;
                    src[idx + 1] = 0x40;
                    src[idx + 2] = 0x40;
                }
            }
        }
        let annotations = vec![
            Annotation::blur(
                AnnotationId(1),
                PhysicalPoint::new(30, 20),
                PhysicalSize::new(30, 20),
                4,
                0,
            ),
            Annotation::text(
                AnnotationId(2),
                PhysicalPoint::new(5, 5),
                PhysicalSize::new(50, 14),
                "label".to_string(),
                AnnotationColor::Red,
                AnnotationStroke::Thin,
                1,
            ),
        ];
        let out = flatten_annotations(&src, size, &annotations);
        // Blur region: no pure magenta survives.
        for y in 20..40 {
            for x in 30..60 {
                let (r, g, b, _) = pixel_at(&out, 80, x, y);
                assert!(
                    !(r == 0xFF && g == 0x00 && b == 0xFF),
                    "secret pixel leaked at ({x},{y})"
                );
            }
        }
        // Text region must contain non-zero bytes (text actually
        // painted). The plate + glyphs leave a fingerprint even
        // when the source is uniform gray.
        let mut text_nonzero = 0;
        for y in 5..19u32 {
            for x in 5..55u32 {
                let (r, g, b, _) = pixel_at(&out, 80, x, y);
                if (r, g, b) != (0x40, 0x40, 0x40) {
                    text_nonzero += 1;
                }
            }
        }
        assert!(
            text_nonzero > 0,
            "text annotation must leave a visible footprint on the output"
        );
    }

    /// A resized rectangle (tracer-06 8-handle drag) flattens to the
    /// new boundary. The test paints a 4×4 rectangle, resizes it to
    /// 10×6, and asserts the new top-right corner is painted while the
    /// old top-right corner is not.
    #[test]
    fn resize_then_flatten_matches_new_rectangle() {
        let size = PhysicalSize::new(20, 20);
        let src = vec![0u8; (20 * 20 * 4) as usize];
        let resized = Annotation::rectangle(
            AnnotationId(1),
            PhysicalPoint::new(2, 3),
            PhysicalSize::new(10, 6),
            AnnotationColor::Red,
            AnnotationStroke::Thin,
            0,
        );
        // The renderer reads the geometry verbatim, so the same
        // bytes come out whether the rectangle was drawn at 10×6
        // or grown via the "se" handle.
        let out = flatten_annotations(&src, size, &[resized]);
        // The new right edge (x = 12) must be painted mid-height, clear
        // of the rounded corners.
        let idx = (6 * 20 + 12) as usize * 4;
        let r = out[idx];
        let g = out[idx + 1];
        let b = out[idx + 2];
        let a = out[idx + 3];
        assert_eq!((r, g, b, a), (0xE5, 0x3B, 0x3B, 0xFF));
    }

    /// A translated arrow (tracer-06 body-drag) flattens to the new
    /// endpoints. The test seeds an arrow, mutates its tail/tip to
    /// simulate a translate, and asserts the new mid-point is painted.
    #[test]
    fn translate_then_flatten_matches_new_arrow() {
        let size = PhysicalSize::new(40, 40);
        let src = vec![0u8; (40 * 40 * 4) as usize];
        let mut arrow = Annotation::arrow(
            AnnotationId(1),
            PhysicalPoint::new(0, 0),
            PhysicalPoint::new(10, 10),
            AnnotationColor::Green,
            AnnotationStroke::Medium,
            0,
        );
        // Tracer-06 translate: move the arrow 20 px right and down.
        match &mut arrow.geometry {
            AnnotationGeometry::Arrow { tail, tip } => {
                tail.x += 20;
                tail.y += 20;
                tip.x += 20;
                tip.y += 20;
            }
            _ => unreachable!(),
        }
        let out = flatten_annotations(&src, size, &[arrow]);
        // The new mid-point (25, 25) should be painted green.
        let idx = ((25 * 40 + 25) as usize) * 4;
        assert!(
            out[idx + 1] > 0,
            "translated arrow must paint the new mid-point"
        );
    }

    /// A translated numbered badge (tracer-06 strict-translate handle
    /// contract) flattens to the new centre.
    #[test]
    fn translate_then_flatten_matches_new_badge() {
        let size = PhysicalSize::new(60, 60);
        let src = vec![0u8; (60 * 60 * 4) as usize];
        let mut badge = Annotation::numbered_badge(
            AnnotationId(1),
            PhysicalPoint::new(20, 20),
            BADGE_RADIUS_PX,
            5,
            AnnotationColor::Blue,
            AnnotationStroke::Thin,
            0,
        );
        // Tracer-06: only the body's translate handle is exposed for
        // badges. Moving the centre must shift the painted pixel.
        match &mut badge.geometry {
            AnnotationGeometry::NumberedBadge { center, .. } => {
                center.x += 20;
                center.y += 20;
            }
            _ => unreachable!(),
        }
        let out = flatten_annotations(&src, size, &[badge]);
        // Old centre (20, 20) should NOT be painted.
        let old_idx = ((20 * 60 + 20) as usize) * 4;
        let or = out[old_idx];
        let og = out[old_idx + 1];
        let ob = out[old_idx + 2];
        assert_eq!(
            (or, og, ob),
            (0, 0, 0),
            "old badge centre must be empty after translate"
        );
        // New centre (40, 40) must be painted (blue).
        let new_idx = ((40 * 60 + 40) as usize) * 4;
        let nb = out[new_idx + 2];
        assert!(nb > 0, "new badge centre must be painted blue");
    }

    /// A resized blur region still flattens with the leak guard.
    /// The test pattern is a high-contrast secret column under the
    /// blur region; the resize changes the blur bounds but the
    /// blur's source-pixel sampling must still prevent the secret
    /// from leaking.
    #[test]
    fn resize_then_flatten_preserves_blur_leak_guard() {
        let w = 40u32;
        let h = 30u32;
        let size = PhysicalSize::new(w, h);
        let mut src = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) as usize) * 4;
                src[idx + 3] = 0xFF;
                if x == 20 && (10..20).contains(&y) {
                    src[idx] = 0xFF;
                    src[idx + 1] = 0x00;
                    src[idx + 2] = 0xFF;
                } else {
                    src[idx] = 0x40;
                    src[idx + 1] = 0x40;
                    src[idx + 2] = 0x40;
                }
            }
        }
        let mut blur = Annotation::blur(
            AnnotationId(1),
            PhysicalPoint::new(10, 5),
            PhysicalSize::new(20, 20),
            4,
            0,
        );
        // Tracer-06 resize: shrink the blur region to 12×12 so the
        // secret column is still under the kernel.
        match &mut blur.geometry {
            AnnotationGeometry::Blur {
                size: blur_size, ..
            } => {
                blur_size.width = 12;
                blur_size.height = 12;
            }
            _ => unreachable!(),
        }
        let out = flatten_annotations(&src, size, &[blur]);
        // No pure magenta survives inside the resized blur region.
        for y in 5..17 {
            for x in 10..22 {
                let idx = ((y * w + x) as usize) * 4;
                let (r, g, b, _) = (out[idx], out[idx + 1], out[idx + 2], out[idx + 3]);
                assert!(
                    !(r == 0xFF && g == 0x00 && b == 0xFF),
                    "secret pixel leaked at ({x},{y}) after resize"
                );
            }
        }
    }

    /// Repeated transforms (multiple handle drags) produce the same
    /// flatten output as a single equivalent transform. The test
    /// asserts the determinism invariant holds when the geometry
    /// has been mutated by multiple discrete drag gestures.
    #[test]
    fn repeated_transforms_flatten_byte_identically() {
        let size = PhysicalSize::new(30, 30);
        let src = vec![0u8; (30 * 30 * 4) as usize];
        let mut a = Annotation::rectangle(
            AnnotationId(1),
            PhysicalPoint::new(2, 2),
            PhysicalSize::new(10, 8),
            AnnotationColor::Red,
            AnnotationStroke::Thin,
            0,
        );
        // Two growth steps: 10×8 → 14×10 → 18×12.
        for w in [14u32, 18u32] {
            match &mut a.geometry {
                AnnotationGeometry::Rectangle { size, .. } => {
                    size.width = w;
                    size.height = w - 6;
                }
                _ => unreachable!(),
            }
        }
        let out_a = flatten_annotations(&src, size, &[a.clone()]);
        // Match against a freshly-constructed rectangle with the same
        // final geometry — proves the rasterizer consumes the
        // geometry verbatim regardless of how it was produced.
        let b = Annotation::rectangle(
            AnnotationId(1),
            PhysicalPoint::new(2, 2),
            PhysicalSize::new(18, 12),
            AnnotationColor::Red,
            AnnotationStroke::Thin,
            0,
        );
        let out_b = flatten_annotations(&src, size, &[b]);
        assert_eq!(
            out_a, out_b,
            "transformed geometry must flatten identically to a fresh one"
        );
    }

    /// Mutating z-order in-place (tracer-06 raise/lower/bring-to-front
    /// /send-to-back) does not perturb the deterministic rasterizer
    /// order. Two annotations with explicit z-orders must flatten in
    /// (z, id) order regardless of how the order was assigned.
    #[test]
    fn z_order_mutations_flatten_in_resolved_order() {
        let size = PhysicalSize::new(20, 20);
        let src = vec![0u8; (20 * 20 * 4) as usize];
        // Build two arrows then re-order via the bring-to-front
        // semantic: a.zOrder starts low, b.zOrder starts high; after
        // bring-to-front, the rasterizer must still paint the
        // (id, z) pair in the same order.
        let mut a = Annotation::arrow(
            AnnotationId(1),
            PhysicalPoint::new(0, 0),
            PhysicalPoint::new(5, 0),
            AnnotationColor::Red,
            AnnotationStroke::Thin,
            0,
        );
        let mut b = Annotation::arrow(
            AnnotationId(2),
            PhysicalPoint::new(10, 0),
            PhysicalPoint::new(15, 0),
            AnnotationColor::Green,
            AnnotationStroke::Thin,
            10,
        );
        // Simulate "bring to front" by raising z beyond the max.
        a.z_order = 20;
        b.z_order = 5;
        let out = flatten_annotations(&src, size, &[a.clone(), b.clone()]);
        // The lower z-order arrow (b at z=5) must paint first.
        // The pixels at x=11..15 (b's line) should be green, not red.
        let mut found_green = false;
        for x in 10u32..16u32 {
            let idx = (x as usize) * 4;
            let (_, g, _, _) = (out[idx], out[idx + 1], out[idx + 2], out[idx + 3]);
            if g > 0 {
                found_green = true;
                break;
            }
        }
        assert!(
            found_green,
            "green (z=5) arrow must paint at the resolved z-order"
        );
    }

    // --- Shape quality and the newer annotation kinds --------------------

    /// Strokes are anti-aliased: a diagonal line has partially covered
    /// edge pixels instead of a hard staircase.
    #[test]
    fn diagonal_strokes_are_anti_aliased() {
        let size = PhysicalSize::new(60, 60);
        let src = opaque(60, 60, 0x00);
        let ann = Annotation::line(
            AnnotationId(1),
            PhysicalPoint::new(8, 10),
            PhysicalPoint::new(50, 47),
            AnnotationColor::White,
            AnnotationStroke::Medium,
            0,
        );
        let out = flatten_annotations(&src, size, &[ann]);
        let solid = count_pixels(&out, |px| px == (0xFF, 0xFF, 0xFF));
        let soft = count_pixels(&out, |(r, _, _)| r > 0 && r < 0xFF);
        assert!(solid > 100, "stroke body must be solid ({solid})");
        assert!(soft > 40, "stroke edges must be blended ({soft})");
    }

    /// An arrow's head converges on the tip and is wider than the shaft.
    #[test]
    fn arrow_head_is_wider_than_the_shaft_and_ends_at_the_tip() {
        let size = PhysicalSize::new(120, 40);
        let src = opaque(120, 40, 0x00);
        let ann = Annotation::arrow(
            AnnotationId(1),
            PhysicalPoint::new(10, 20),
            PhysicalPoint::new(100, 20),
            AnnotationColor::White,
            AnnotationStroke::Medium,
            0,
        );
        let out = flatten_annotations(&src, size, &[ann]);
        let column_height = |x: u32| {
            (0..40)
                .filter(|&y| pixel_at(&out, 120, x, y).0 > 0x80)
                .count()
        };
        assert_eq!(column_height(40), 4, "shaft is the stroke width");
        assert!(column_height(84) > 8, "head is wider than the shaft");
        assert_eq!(column_height(102), 0, "nothing is painted past the tip");
    }

    /// An ellipse strokes its outline and leaves the interior untouched.
    #[test]
    fn ellipse_strokes_outline_only() {
        let size = PhysicalSize::new(80, 60);
        let src = opaque(80, 60, 0x00);
        let ann = Annotation::ellipse(
            AnnotationId(1),
            PhysicalPoint::new(10, 10),
            PhysicalSize::new(60, 40),
            AnnotationColor::Green,
            AnnotationStroke::Medium,
            0,
        );
        let out = flatten_annotations(&src, size, &[ann]);
        let (r, g, b, _) = AnnotationColor::Green.rgba();
        // Leftmost and topmost points of the outline.
        assert_eq!(pixel_at(&out, 80, 10, 30), (r, g, b, 0xFF));
        assert_eq!(pixel_at(&out, 80, 40, 10), (r, g, b, 0xFF));
        // Centre and bounding-box corner stay untouched.
        assert_eq!(pixel_at(&out, 80, 40, 30), (0, 0, 0, 0xFF));
        assert_eq!(pixel_at(&out, 80, 11, 11), (0, 0, 0, 0xFF));
    }

    /// A highlight multiplies its colour into the image: white paper takes
    /// the marker colour while dark ink underneath stays dark.
    #[test]
    fn highlight_multiplies_instead_of_covering() {
        let size = PhysicalSize::new(40, 20);
        let mut src = opaque(40, 20, 0xFF);
        // A black "glyph" pixel under the highlight.
        let idx = (10 * 40 + 20) * 4;
        src[idx..idx + 3].copy_from_slice(&[0, 0, 0]);
        let ann = Annotation::highlight(
            AnnotationId(1),
            PhysicalPoint::new(5, 5),
            PhysicalSize::new(30, 10),
            AnnotationColor::Yellow,
            0,
        );
        let out = flatten_annotations(&src, size, &[ann]);
        let (r, g, b, _) = AnnotationColor::Yellow.rgba();
        assert_eq!(pixel_at(&out, 40, 12, 10), (r, g, b, 0xFF));
        assert_eq!(pixel_at(&out, 40, 20, 10), (0, 0, 0, 0xFF));
        assert_eq!(pixel_at(&out, 40, 2, 2), (0xFF, 0xFF, 0xFF, 0xFF));
    }

    /// Highlights flatten beneath other kinds whatever their z-order, so a
    /// marker never tints an arrow drawn over the same spot.
    #[test]
    fn highlights_flatten_beneath_other_annotations() {
        let size = PhysicalSize::new(40, 20);
        let src = opaque(40, 20, 0xFF);
        let line = Annotation::line(
            AnnotationId(1),
            PhysicalPoint::new(5, 10),
            PhysicalPoint::new(35, 10),
            AnnotationColor::Blue,
            AnnotationStroke::Medium,
            0,
        );
        let highlight = Annotation::highlight(
            AnnotationId(2),
            PhysicalPoint::new(0, 0),
            PhysicalSize::new(40, 20),
            AnnotationColor::Yellow,
            99,
        );
        let out = flatten_annotations(&src, size, &[line, highlight]);
        let (r, g, b, _) = AnnotationColor::Blue.rgba();
        assert_eq!(pixel_at(&out, 40, 20, 10), (r, g, b, 0xFF));
    }

    /// A freehand stroke passes through every vertex and blends joints
    /// once, so the body is exactly the stroke colour.
    #[test]
    fn freehand_paints_through_every_point() {
        let size = PhysicalSize::new(60, 60);
        let src = opaque(60, 60, 0x00);
        let points = vec![
            PhysicalPoint::new(10, 10),
            PhysicalPoint::new(30, 40),
            PhysicalPoint::new(50, 12),
        ];
        let ann = Annotation::freehand(
            AnnotationId(1),
            points.clone(),
            AnnotationColor::Red,
            AnnotationStroke::Thick,
            0,
        );
        let out = flatten_annotations(&src, size, &[ann]);
        let (r, g, b, _) = AnnotationColor::Red.rgba();
        for p in points {
            assert_eq!(
                pixel_at(&out, 60, p.x as u32, p.y as u32),
                (r, g, b, 0xFF),
                "vertex {p:?} must be painted"
            );
        }
        assert_eq!(pixel_at(&out, 60, 30, 10), (0, 0, 0, 0xFF));
    }

    /// Degenerate and off-image shapes never panic.
    #[test]
    fn degenerate_shapes_do_not_panic() {
        let size = PhysicalSize::new(20, 20);
        let src = opaque(20, 20, 0x10);
        let p = PhysicalPoint::new;
        let s = PhysicalSize::new;
        let (c, w) = (AnnotationColor::Red, AnnotationStroke::Thick);
        let shapes = vec![
            Annotation::arrow(AnnotationId(1), p(5, 5), p(5, 5), c, w, 0),
            Annotation::line(AnnotationId(2), p(-50, -50), p(-10, -10), c, w, 0),
            Annotation::rectangle(AnnotationId(3), p(3, 3), s(0, 0), c, w, 0),
            Annotation::ellipse(AnnotationId(4), p(3, 3), s(0, 0), c, w, 0),
            Annotation::highlight(AnnotationId(5), p(100, 100), s(10, 10), c, 0),
            Annotation::freehand(AnnotationId(6), vec![], c, w, 0),
            Annotation::freehand(AnnotationId(7), vec![p(4, 4)], c, w, 0),
            Annotation::blur(AnnotationId(8), p(-5, -5), s(400, 400), 0, 0),
            Annotation::numbered_badge(AnnotationId(9), p(19, 19), 0, 1234, c, w, 0),
        ];
        let out = flatten_annotations(&src, size, &shapes);
        assert_eq!(out.len(), src.len());
    }

    /// The newer kinds use stable snake_case wire tags.
    #[test]
    fn newer_kinds_round_trip_via_json() {
        let p = PhysicalPoint::new;
        let s = PhysicalSize::new;
        let (c, w) = (AnnotationColor::Blue, AnnotationStroke::Thin);
        let cases = [
            (
                Annotation::line(AnnotationId(1), p(1, 2), p(3, 4), c, w, 0),
                "line",
            ),
            (
                Annotation::ellipse(AnnotationId(2), p(1, 2), s(3, 4), c, w, 0),
                "ellipse",
            ),
            (
                Annotation::highlight(AnnotationId(3), p(1, 2), s(3, 4), c, 0),
                "highlight",
            ),
            (
                Annotation::freehand(AnnotationId(4), vec![p(1, 2), p(3, 4)], c, w, 0),
                "freehand",
            ),
        ];
        for (annotation, tag) in cases {
            let json = serde_json::to_value(&annotation).expect("serialize");
            assert_eq!(json["geometry"]["kind"], tag);
            let back: Annotation = serde_json::from_value(json).expect("deserialize");
            assert_eq!(back, annotation);
        }
    }
}
