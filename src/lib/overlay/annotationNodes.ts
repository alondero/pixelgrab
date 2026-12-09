// Konva previews for annotations. Each builder mirrors a painter in
// `crates/pixelgrab-contracts/src/raster.rs` so what the user sees while
// editing is what the export contains: same arrowhead, same corner radii,
// same embedded font, a real blur of the pixels underneath.
//
// Geometry is in crop-local physical pixels; the owning layer applies the
// crop offset and the physical→CSS scale.

import Konva from "konva";
import type { Annotation, PhysicalPoint } from "$lib/ipc/types";
import {
  ANNOTATION_FONT_FAMILY,
  COLOR_HEX,
  STROKE_PX,
  TEXT_FONT_PX,
  TEXT_HALO_PX,
  TEXT_LINE_HEIGHT,
  arrowHead,
  badgeFontPx,
  contrastInk,
  printableText,
  textPadding,
} from "$lib/annotation/shapes";

/** Where blur previews sample from: the frozen image and the crop's place in it. */
export interface BlurSource {
  image: CanvasImageSource;
  /** Crop origin inside the image, in image pixels. */
  cropX: number;
  cropY: number;
  /** Image pixels per physical pixel (1 unless the image was downscaled). */
  scaleX: number;
  scaleY: number;
}

const blurCache = new Map<string, HTMLCanvasElement>();
const BLUR_CACHE_LIMIT = 48;
/** Above this many pixels a live blur preview is skipped while dragging. */
const LIVE_BLUR_PIXEL_BUDGET = 1_500_000;

function blurredCanvas(
  source: BlurSource,
  origin: PhysicalPoint,
  width: number,
  height: number,
  radius: number,
): HTMLCanvasElement | null {
  const key = `${source.cropX},${source.cropY},${origin.x},${origin.y},${width},${height},${radius}`;
  const cached = blurCache.get(key);
  if (cached) return cached;
  let canvas: HTMLCanvasElement;
  let context: CanvasRenderingContext2D | null;
  try {
    canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(width));
    canvas.height = Math.max(1, Math.round(height));
    context = canvas.getContext("2d");
  } catch {
    return null;
  }
  if (!context) return null;
  // Three box passes of `radius` approximate a Gaussian of this sigma.
  const sigma = Math.sqrt(((2 * radius + 1) ** 2 - 1) / 4);
  // Draw a margin of real neighbouring pixels so the blur does not fade
  // to transparent at the region's edges.
  const margin = Math.ceil(sigma * 3);
  context.filter = `blur(${sigma}px)`;
  context.drawImage(
    source.image,
    (origin.x - margin) * source.scaleX + source.cropX,
    (origin.y - margin) * source.scaleY + source.cropY,
    (width + margin * 2) * source.scaleX,
    (height + margin * 2) * source.scaleY,
    -margin,
    -margin,
    width + margin * 2,
    height + margin * 2,
  );
  if (blurCache.size >= BLUR_CACHE_LIMIT) blurCache.clear();
  blurCache.set(key, canvas);
  return canvas;
}

function hitRect(x: number, y: number, width: number, height: number): Konva.Rect {
  return new Konva.Rect({
    x,
    y,
    width: Math.max(width, 4),
    height: Math.max(height, 4),
    fill: "rgba(0,0,0,0.001)",
    listening: true,
  });
}

/** Build the preview node for one annotation. */
export function annotationNode(
  annotation: Annotation,
  isDraft: boolean,
  blurSource: BlurSource | null,
): Konva.Group {
  const strokeWidth = STROKE_PX[annotation.stroke];
  const color = COLOR_HEX[annotation.color];
  const group = new Konva.Group({ listening: !isDraft });
  const g = annotation.geometry;

  if (g.kind === "arrow") {
    const head = arrowHead(g.tail, g.tip, strokeWidth);
    if (!head) return group;
    if (head.hasShaft) {
      group.add(
        new Konva.Line({
          points: [g.tail.x, g.tail.y, head.shaftEnd.x, head.shaftEnd.y],
          stroke: color,
          strokeWidth,
          lineCap: "round",
          listening: false,
        }),
      );
    }
    group.add(
      new Konva.Line({
        points: [g.tip.x, g.tip.y, head.left.x, head.left.y, head.right.x, head.right.y],
        closed: true,
        fill: color,
        listening: false,
      }),
    );
    return group;
  }

  if (g.kind === "line") {
    group.add(
      new Konva.Line({
        points: [g.tail.x, g.tail.y, g.tip.x, g.tip.y],
        stroke: color,
        strokeWidth,
        lineCap: "round",
        listening: false,
      }),
    );
    return group;
  }

  if (g.kind === "freehand") {
    const points = g.points.flatMap((p) => [p.x, p.y]);
    // A single point still needs two coordinates pairs to draw a dot.
    if (g.points.length === 1) points.push(g.points[0].x, g.points[0].y);
    group.add(
      new Konva.Line({
        points,
        stroke: color,
        strokeWidth,
        lineCap: "round",
        lineJoin: "round",
        listening: false,
      }),
    );
    return group;
  }

  if (g.kind === "rectangle") {
    group.add(
      new Konva.Rect({
        x: g.origin.x,
        y: g.origin.y,
        width: g.size.width,
        height: g.size.height,
        stroke: color,
        strokeWidth,
        cornerRadius: Math.min(strokeWidth, g.size.width / 2, g.size.height / 2),
        listening: false,
      }),
    );
    return group;
  }

  if (g.kind === "ellipse") {
    group.add(
      new Konva.Ellipse({
        x: g.origin.x + g.size.width / 2,
        y: g.origin.y + g.size.height / 2,
        radiusX: Math.max(g.size.width / 2, 0.5),
        radiusY: Math.max(g.size.height / 2, 0.5),
        stroke: color,
        strokeWidth,
        listening: false,
      }),
    );
    return group;
  }

  if (g.kind === "highlight") {
    // Drawn on the multiply-blended highlight layer, so plain colour here
    // previews the exported marker exactly.
    group.add(
      new Konva.Rect({
        x: g.origin.x,
        y: g.origin.y,
        width: g.size.width,
        height: g.size.height,
        fill: color,
        cornerRadius: Math.min(3, g.size.width / 2, g.size.height / 2),
        listening: false,
      }),
    );
    return group;
  }

  if (g.kind === "numbered_badge") {
    const ink = contrastInk(color);
    const ring = Math.max(g.radius / 9, 1.5);
    group.add(
      new Konva.Circle({
        x: g.center.x,
        y: g.center.y,
        radius: g.radius,
        fill: color,
        listening: false,
      }),
    );
    group.add(
      new Konva.Circle({
        x: g.center.x,
        y: g.center.y,
        radius: Math.max(g.radius - ring / 2, 0),
        stroke: ink,
        strokeWidth: ring,
        listening: false,
      }),
    );
    if (annotation.number !== undefined) {
      const digits = String(annotation.number);
      const fontSize = badgeFontPx(g.radius, digits.length);
      group.add(
        new Konva.Text({
          x: g.center.x - g.radius,
          y: g.center.y - g.radius,
          width: g.radius * 2,
          height: g.radius * 2,
          text: digits,
          fontSize,
          fontFamily: `"${ANNOTATION_FONT_FAMILY}", Arial, sans-serif`,
          fontStyle: "bold",
          align: "center",
          verticalAlign: "middle",
          fill: ink,
          listening: false,
        }),
      );
    }
    return group;
  }

  if (g.kind === "text") {
    if (!g.text) return group;
    const pad = textPadding(annotation.stroke);
    group.add(
      new Konva.Text({
        x: g.origin.x + pad,
        y: g.origin.y + pad,
        text: printableText(g.text),
        fontSize: TEXT_FONT_PX[annotation.stroke],
        fontFamily: `"${ANNOTATION_FONT_FAMILY}", Arial, sans-serif`,
        fontStyle: "bold",
        lineHeight: TEXT_LINE_HEIGHT,
        fill: color,
        stroke: contrastInk(color),
        strokeWidth: TEXT_HALO_PX[annotation.stroke] * 2,
        lineJoin: "round",
        fillAfterStrokeEnabled: true,
        listening: false,
      }),
    );
    return group;
  }

  // Blur: show the real blurred pixels when the source is available.
  const width = Math.max(g.size.width, 1);
  const height = Math.max(g.size.height, 1);
  const affordable = !isDraft || width * height <= LIVE_BLUR_PIXEL_BUDGET;
  const blurred =
    blurSource && affordable ? blurredCanvas(blurSource, g.origin, width, height, g.radius) : null;
  if (blurred) {
    group.add(
      new Konva.Image({
        image: blurred,
        x: g.origin.x,
        y: g.origin.y,
        width,
        height,
        listening: false,
      }),
    );
  } else {
    group.add(
      new Konva.Rect({
        x: g.origin.x,
        y: g.origin.y,
        width,
        height,
        fill: "rgba(120, 124, 136, 0.82)",
        listening: false,
      }),
    );
  }
  if (isDraft) {
    group.add(
      new Konva.Rect({
        x: g.origin.x,
        y: g.origin.y,
        width,
        height,
        stroke: "rgba(255, 255, 255, 0.85)",
        strokeWidth: 1,
        dash: [4, 3],
        listening: false,
      }),
    );
  }
  group.add(hitRect(g.origin.x, g.origin.y, width, height));
  return group;
}
