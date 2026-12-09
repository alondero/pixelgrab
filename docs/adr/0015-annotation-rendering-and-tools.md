# ADR-0015 — Anti-aliased annotation rendering, embedded font, and the wider tool set

## Status

Accepted. Amends the rendering decisions of
[ADR-0008](0008-text-blur-and-save-as.md) (text plate, bitmap glyphs, box
blur). ADR-0008's leak guard, Save As flow, and flatten entry point are
unchanged.

## Context

A UX audit against Shottr
([2026-12-09](../validation/2026-12-09-shottr-ux-audit.md)) found that the
exported image was the weakest part of the product:

- Arrows and rectangles were drawn with integer line stepping, so every
  diagonal was jagged.
- Text was a 5×7 ASCII bitmap on a solid plate. Any non-ASCII character
  exported as a blank, and the preview showed a different font and size.
- Blur was a single 9×9 box filter, which leaves text legible on a
  high-DPI capture, and the preview showed a dark rectangle instead of
  the blurred pixels.
- Step badges above 9 all exported as `9`.
- Only five tools existed; line, ellipse, highlighter, and pen were missing.

The preview is drawn by Konva in the WebView and the export by Rust. Any
fix has to keep those two renderers producing the same picture.

## Decision

### One rasterizer module, coverage masks

`pixelgrab_contracts::raster` owns all annotation painting. Each annotation
is rasterized into a per-annotation coverage mask from a signed distance to
its shape, and the mask is composited once in the annotation's colour.
Overlapping parts of one annotation (an arrow's shaft and head, a pen
stroke crossing itself) take the maximum coverage, so they never
double-blend. `annotation::flatten_annotations` keeps its signature and
remains the only export entry point (ADR-0008, ADR-0009).

### Embedded font

Annotation text and badge digits use Liberation Sans Bold (SIL OFL 1.1),
embedded in the contracts crate at `data/fonts/` with its licence and
rendered with `ab_glyph`. The WebView registers the same file as a
`FontFace`, so glyph shapes and advance widths agree. Text is drawn in the
annotation's colour with a contrast outline; the solid plate is gone.

The font does not cover every character. `data/fonts/coverage.json` lists
the covered code point ranges. Rust (`raster::printable`) and the preview
(`printableText`) both substitute `?` for anything outside it, and a Rust
test asserts the table matches the font. The preview therefore never shows
a system-font glyph that the export would not contain.

A text annotation's `size` is the measured box of its content, not a
user-dragged rectangle. Lines break only where the user pressed
Shift+Enter.

### Blur

Blur is three passes of a box filter (a close approximation of a Gaussian),
always sampled from the immutable frozen source, with the radius clamped to
1–64 physical pixels. The default radius is 12. The preview applies a
canvas blur of the equivalent sigma to the same source pixels.

### New geometry

`AnnotationGeometry` gains `Line`, `Ellipse`, `Highlight`, and `Freehand`;
`AnnotationTool` gains the matching variants. All coordinates remain
crop-local physical pixels (ADR-0003). Revision metadata keeps
`schemaVersion: 1`: the additions are new enum variants, and no existing
variant changed shape.

Highlights multiply into the image and always flatten beneath every other
annotation kind, whatever their z-order, so a marker never tints an arrow
or a label. The preview keeps highlights on their own multiply-blended
layer for the same result.

### Shared constants

Stroke widths, font sizes, outline widths, line height, arrowhead
proportions, and badge sizes are defined in `raster.rs` and mirrored in
`src/lib/annotation/shapes.ts`. Each file points at the other.

## Consequences

- Exports are anti-aliased and match the preview; a browser-driven
  comparison is recorded in the audit.
- The contracts crate gains a 400 KB font and the `ab_glyph` dependency.
- A revision containing the new geometry kinds cannot be opened by an
  older build. No such build has shipped a v1 sign-off.
- Characters outside the embedded font (CJK, emoji) render as `?`. This is
  a visible limitation rather than a silent blank.
- Two renderers still exist. Parity depends on the mirrored constants and
  on the comparison being re-run when either side changes.

## Alternatives

- **Export the Konva canvas as the final image.** One renderer, but the
  export would depend on WebView scale, the redaction guarantee would move
  into the frontend, and ADR-0008's rule that every export passes through
  the Rust flatten pipeline would be lost.
- **Use the system font through DirectWrite.** Better coverage, but
  platform-specific code in the pure contracts crate, different output per
  machine, and no deterministic tests off Windows.
- **Bundle a full-coverage font (Noto).** Tens of megabytes for the CJK
  ranges. Deferred until there is demand.
