// Pure annotation geometry shared by the store, the canvas preview and the
// tests. Every constant here mirrors the export rasterizer in
// `crates/pixelgrab-contracts/src/raster.rs`; change both together so the
// preview and the flattened image stay identical.
//
// All coordinates are crop-local physical pixels.

import fontCoverage from "$contracts/data/fonts/coverage.json";
import fontUrl from "$contracts/data/fonts/LiberationSans-Bold.ttf?url";
import type {
  Annotation,
  AnnotationColor,
  AnnotationGeometry,
  AnnotationStroke,
  PhysicalPoint,
  PhysicalSize,
} from "$lib/ipc/types";

export interface PhysicalRect {
  origin: PhysicalPoint;
  size: PhysicalSize;
}

/** Palette. Mirrors `AnnotationColor::rgba`. */
export const COLOR_HEX: Record<AnnotationColor, string> = {
  red: "#e53b3b",
  green: "#3be55c",
  blue: "#3b82e5",
  yellow: "#f6e33b",
  white: "#ffffff",
};

/** Stroke widths in physical pixels. Mirrors `AnnotationStroke::width_px`. */
export const STROKE_PX: Record<AnnotationStroke, number> = {
  thin: 2,
  medium: 4,
  thick: 8,
};

/** Text font size per stroke preset. Mirrors `text_font_px`. */
export const TEXT_FONT_PX: Record<AnnotationStroke, number> = {
  thin: 20,
  medium: 28,
  thick: 40,
};

/** Width of the contrast outline around text. Mirrors `text_halo_px`. */
export const TEXT_HALO_PX: Record<AnnotationStroke, number> = {
  thin: 2,
  medium: 2,
  thick: 3,
};

/** Mirrors `TEXT_LINE_HEIGHT`. */
export const TEXT_LINE_HEIGHT = 1.25;

/** Inset between a text box origin and its first glyph. Mirrors `text_padding_px`. */
export function textPadding(stroke: AnnotationStroke): number {
  return TEXT_HALO_PX[stroke] + 2;
}

/** Badge radius per stroke preset, so the size control also sizes badges. */
export const BADGE_RADIUS_BY_STROKE: Record<AnnotationStroke, number> = {
  thin: 14,
  medium: 18,
  thick: 24,
};

/** The font family the preview registers for the embedded annotation font. */
export const ANNOTATION_FONT_FAMILY = "PixelGrab Annotation";

const INK_DARK = "#141414";
const INK_LIGHT = "#ffffff";

/** The ink that reads cleanly on `hex`. Mirrors `contrast_ink`. */
export function contrastInk(hex: string): string {
  const h = hex.replace("#", "");
  const r = parseInt(h.slice(0, 2), 16) / 255;
  const g = parseInt(h.slice(2, 4), 16) / 255;
  const b = parseInt(h.slice(4, 6), 16) / 255;
  const lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
  return lum < 0.5 ? INK_LIGHT : INK_DARK;
}

/** Arrowhead geometry. Mirrors `paint_arrow`. */
export function arrowHead(
  tail: PhysicalPoint,
  tip: PhysicalPoint,
  strokeWidth: number,
): {
  shaftEnd: PhysicalPoint;
  left: PhysicalPoint;
  right: PhysicalPoint;
  hasShaft: boolean;
} | null {
  const dx = tail.x - tip.x;
  const dy = tail.y - tip.y;
  const length = Math.hypot(dx, dy);
  if (length <= 0) return null;
  const ux = dx / length;
  const uy = dy / length;
  const head = Math.min(6 + 3 * strokeWidth, length);
  const half = head * 0.42;
  const base = { x: tip.x + ux * head, y: tip.y + uy * head };
  return {
    shaftEnd: { x: tip.x + ux * head * 0.85, y: tip.y + uy * head * 0.85 },
    left: { x: base.x - uy * half, y: base.y + ux * half },
    right: { x: base.x + uy * half, y: base.y - ux * half },
    hasShaft: length > head,
  };
}

/** Badge numeral font size. Mirrors `paint_badge`. */
export function badgeFontPx(radius: number, digits: number): number {
  if (digits <= 1) return radius * 1.1;
  if (digits === 2) return radius * 0.92;
  return radius * 0.7;
}

// --- Embedded font -------------------------------------------------------

let fontReady: Promise<boolean> | null = null;

/**
 * Register the embedded annotation font with the document. Resolves `true`
 * once text can be measured and drawn with it, `false` where fonts cannot
 * load (tests, very old engines); callers then fall back to estimates.
 */
export function loadAnnotationFont(): Promise<boolean> {
  if (fontReady) return fontReady;
  fontReady = (async () => {
    try {
      if (typeof FontFace === "undefined" || !document.fonts) return false;
      const face = new FontFace(ANNOTATION_FONT_FAMILY, `url(${fontUrl})`, { weight: "700" });
      await face.load();
      document.fonts.add(face);
      return true;
    } catch {
      return false;
    }
  })();
  return fontReady;
}

const FONT_COVERAGE: Array<[number, number]> = fontCoverage;

function fontCovers(codePoint: number): boolean {
  let lo = 0;
  let hi = FONT_COVERAGE.length - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    const [first, last] = FONT_COVERAGE[mid];
    if (codePoint < first) hi = mid - 1;
    else if (codePoint > last) lo = mid + 1;
    else return true;
  }
  return false;
}

/**
 * The text as the export draws it: a character the embedded font has no
 * glyph for becomes `?`. Mirrors `raster::printable`, so the preview
 * never shows a system-font glyph the saved image will not contain.
 */
export function printableText(text: string): string {
  let out = "";
  for (const ch of text) {
    const cp = ch.codePointAt(0) ?? 0;
    out += ch === "\n" || fontCovers(cp) ? ch : "?";
  }
  return out;
}

let measureContext: CanvasRenderingContext2D | null | undefined;

function measureLine(line: string, fontPx: number): number {
  if (measureContext === undefined) {
    try {
      measureContext = document.createElement("canvas").getContext("2d");
    } catch {
      measureContext = null;
    }
  }
  if (!measureContext) return line.length * fontPx * 0.58;
  measureContext.font = `700 ${fontPx}px "${ANNOTATION_FONT_FAMILY}", Arial, sans-serif`;
  return measureContext.measureText(printableText(line)).width;
}

/** The box a text annotation occupies, including its outline padding. */
export function measureTextBox(text: string, stroke: AnnotationStroke): PhysicalSize {
  const fontPx = TEXT_FONT_PX[stroke];
  const lines = text.split("\n");
  const pad = textPadding(stroke);
  let width = 0;
  for (const line of lines) width = Math.max(width, measureLine(line, fontPx));
  return {
    width: Math.ceil(width) + pad * 2,
    height: Math.ceil(lines.length * fontPx * TEXT_LINE_HEIGHT) + pad * 2,
  };
}

// --- Geometry ------------------------------------------------------------

type BoxGeometry = Extract<AnnotationGeometry, { origin: PhysicalPoint; size: PhysicalSize }>;
type SegmentGeometry = Extract<AnnotationGeometry, { tail: PhysicalPoint; tip: PhysicalPoint }>;

/** Kinds described by an axis-aligned box. */
export function isBoxGeometry(g: AnnotationGeometry): g is BoxGeometry {
  return (
    g.kind === "rectangle" ||
    g.kind === "ellipse" ||
    g.kind === "highlight" ||
    g.kind === "blur" ||
    g.kind === "text"
  );
}

/** Kinds described by two endpoints. */
export function isSegmentGeometry(g: AnnotationGeometry): g is SegmentGeometry {
  return g.kind === "arrow" || g.kind === "line";
}

/** Axis-aligned bounds of an annotation's geometry. */
export function geometryBounds(g: AnnotationGeometry): PhysicalRect {
  if (isSegmentGeometry(g)) return boundsOfPoints([g.tail, g.tip]);
  if (isBoxGeometry(g)) {
    return { origin: { ...g.origin }, size: { ...g.size } };
  }
  if (g.kind === "freehand") return boundsOfPoints(g.points);
  return {
    origin: { x: g.center.x - g.radius, y: g.center.y - g.radius },
    size: { width: g.radius * 2, height: g.radius * 2 },
  };
}

function boundsOfPoints(points: PhysicalPoint[]): PhysicalRect {
  if (points.length === 0) return { origin: { x: 0, y: 0 }, size: { width: 0, height: 0 } };
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const p of points) {
    minX = Math.min(minX, p.x);
    minY = Math.min(minY, p.y);
    maxX = Math.max(maxX, p.x);
    maxY = Math.max(maxY, p.y);
  }
  return { origin: { x: minX, y: minY }, size: { width: maxX - minX, height: maxY - minY } };
}

/** A copy of `g` moved by `(dx, dy)`. */
export function translateGeometry(
  g: AnnotationGeometry,
  dx: number,
  dy: number,
): AnnotationGeometry {
  const move = (p: PhysicalPoint): PhysicalPoint => ({ x: p.x + dx, y: p.y + dy });
  if (isSegmentGeometry(g)) return { ...g, tail: move(g.tail), tip: move(g.tip) };
  if (isBoxGeometry(g)) return { ...g, origin: move(g.origin) };
  if (g.kind === "freehand") return { ...g, points: g.points.map(move) };
  return { ...g, center: move(g.center) };
}

export function distanceToSegment(p: PhysicalPoint, a: PhysicalPoint, b: PhysicalPoint): number {
  const dx = b.x - a.x;
  const dy = b.y - a.y;
  const len2 = dx * dx + dy * dy;
  if (len2 === 0) return Math.hypot(p.x - a.x, p.y - a.y);
  const t = Math.max(0, Math.min(1, ((p.x - a.x) * dx + (p.y - a.y) * dy) / len2));
  return Math.hypot(p.x - (a.x + t * dx), p.y - (a.y + t * dy));
}

function inRect(p: PhysicalPoint, rect: PhysicalRect, grow: number): boolean {
  return (
    p.x >= rect.origin.x - grow &&
    p.x <= rect.origin.x + rect.size.width + grow &&
    p.y >= rect.origin.y - grow &&
    p.y <= rect.origin.y + rect.size.height + grow
  );
}

/**
 * Whether `p` grabs `annotation`. Outlined shapes (rectangle, ellipse) are
 * hit on their stroke only, so the space inside a box stays free for
 * drawing more annotations. `tolerance` is the grab slop in physical pixels.
 */
export function hitsAnnotation(
  annotation: Annotation,
  p: PhysicalPoint,
  tolerance: number,
): boolean {
  const g = annotation.geometry;
  const reach = Math.max(tolerance, STROKE_PX[annotation.stroke] / 2 + 2);
  if (isSegmentGeometry(g)) return distanceToSegment(p, g.tail, g.tip) <= reach;
  if (g.kind === "freehand") {
    if (g.points.length === 1) return Math.hypot(p.x - g.points[0].x, p.y - g.points[0].y) <= reach;
    for (let i = 1; i < g.points.length; i += 1) {
      if (distanceToSegment(p, g.points[i - 1], g.points[i]) <= reach) return true;
    }
    return false;
  }
  if (g.kind === "numbered_badge") {
    return Math.hypot(p.x - g.center.x, p.y - g.center.y) <= g.radius + 2;
  }
  const rect = { origin: g.origin, size: g.size };
  if (g.kind === "rectangle") {
    if (!inRect(p, rect, reach)) return false;
    const inner =
      p.x > g.origin.x + reach &&
      p.x < g.origin.x + g.size.width - reach &&
      p.y > g.origin.y + reach &&
      p.y < g.origin.y + g.size.height - reach;
    return !inner;
  }
  if (g.kind === "ellipse") {
    const rx = Math.max(g.size.width / 2, 0.5);
    const ry = Math.max(g.size.height / 2, 0.5);
    const px = p.x - (g.origin.x + rx);
    const py = p.y - (g.origin.y + ry);
    const k1 = Math.hypot(px / rx, py / ry);
    const k2 = Math.hypot(px / (rx * rx), py / (ry * ry));
    if (k2 === 0) return Math.min(rx, ry) <= reach;
    return Math.abs((k1 * (k1 - 1)) / k2) <= reach;
  }
  // Highlight, blur and text are solid: anywhere inside grabs them.
  return inRect(p, rect, 0);
}

/** Snap `point` so the segment from `anchor` lies on a 45° increment. */
export function constrainToOctant(anchor: PhysicalPoint, point: PhysicalPoint): PhysicalPoint {
  const dx = point.x - anchor.x;
  const dy = point.y - anchor.y;
  const adx = Math.abs(dx);
  const ady = Math.abs(dy);
  if (adx > ady * 2.414) return { x: point.x, y: anchor.y };
  if (ady > adx * 2.414) return { x: anchor.x, y: point.y };
  const side = Math.max(adx, ady);
  return { x: anchor.x + Math.sign(dx) * side, y: anchor.y + Math.sign(dy) * side };
}

/** Snap `point` so the box from `anchor` is square. */
export function constrainToSquare(anchor: PhysicalPoint, point: PhysicalPoint): PhysicalPoint {
  const dx = point.x - anchor.x;
  const dy = point.y - anchor.y;
  const side = Math.max(Math.abs(dx), Math.abs(dy));
  return {
    x: anchor.x + (dx < 0 ? -side : side),
    y: anchor.y + (dy < 0 ? -side : side),
  };
}
