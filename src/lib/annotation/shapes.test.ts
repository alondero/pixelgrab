// Geometry shared by the store and the canvas: hit-testing, bounds,
// translation, and the Shift constraints.

import { describe, it, expect } from "vitest";
import type { Annotation, AnnotationGeometry } from "$lib/ipc/types";
import {
  arrowHead,
  badgeFontPx,
  constrainToOctant,
  constrainToSquare,
  contrastInk,
  distanceToSegment,
  geometryBounds,
  hitsAnnotation,
  printableText,
  translateGeometry,
} from "./shapes";

function annotation(geometry: AnnotationGeometry): Annotation {
  return { id: 1, geometry, color: "red", stroke: "medium", zOrder: 1 };
}

describe("hitsAnnotation", () => {
  const box = { origin: { x: 100, y: 100 }, size: { width: 200, height: 100 } };

  it("outlined shapes are hit on the stroke, not the interior", () => {
    // Drawing inside a rectangle must stay possible, so the interior
    // does not capture the pointer.
    for (const kind of ["rectangle", "ellipse"] as const) {
      const a = annotation({ kind, ...box });
      expect(hitsAnnotation(a, { x: 200, y: 150 }, 6)).toBe(false);
      expect(hitsAnnotation(a, { x: 100, y: 150 }, 6)).toBe(true);
      expect(hitsAnnotation(a, { x: 300, y: 152 }, 6)).toBe(true);
    }
  });

  it("filled shapes are hit anywhere inside", () => {
    expect(hitsAnnotation(annotation({ kind: "highlight", ...box }), { x: 200, y: 150 }, 6)).toBe(
      true,
    );
    expect(
      hitsAnnotation(annotation({ kind: "blur", ...box, radius: 12 }), { x: 200, y: 150 }, 6),
    ).toBe(true);
    expect(
      hitsAnnotation(annotation({ kind: "text", ...box, text: "hi" }), { x: 200, y: 150 }, 6),
    ).toBe(true);
    expect(hitsAnnotation(annotation({ kind: "highlight", ...box }), { x: 400, y: 150 }, 6)).toBe(
      false,
    );
  });

  it("segments are hit within reach of the line", () => {
    for (const kind of ["arrow", "line"] as const) {
      const a = annotation({ kind, tail: { x: 0, y: 0 }, tip: { x: 100, y: 0 } });
      expect(hitsAnnotation(a, { x: 50, y: 5 }, 6)).toBe(true);
      expect(hitsAnnotation(a, { x: 50, y: 20 }, 6)).toBe(false);
      expect(hitsAnnotation(a, { x: 120, y: 0 }, 6)).toBe(false);
    }
  });

  it("a pen stroke is hit along any of its segments", () => {
    const a = annotation({
      kind: "freehand",
      points: [
        { x: 0, y: 0 },
        { x: 50, y: 0 },
        { x: 50, y: 50 },
      ],
    });
    expect(hitsAnnotation(a, { x: 52, y: 30 }, 6)).toBe(true);
    expect(hitsAnnotation(a, { x: 20, y: 30 }, 6)).toBe(false);
  });

  it("a badge is hit inside its disc", () => {
    const a = annotation({ kind: "numbered_badge", center: { x: 50, y: 50 }, radius: 18 });
    expect(hitsAnnotation(a, { x: 60, y: 55 }, 2)).toBe(true);
    expect(hitsAnnotation(a, { x: 90, y: 50 }, 2)).toBe(false);
  });
});

describe("geometry helpers", () => {
  it("bounds cover each geometry kind, including negative coordinates", () => {
    expect(
      geometryBounds({ kind: "line", tail: { x: 30, y: -10 }, tip: { x: -20, y: 40 } }),
    ).toEqual({ origin: { x: -20, y: -10 }, size: { width: 50, height: 50 } });
    expect(
      geometryBounds({ kind: "numbered_badge", center: { x: 50, y: 50 }, radius: 18 }),
    ).toEqual({ origin: { x: 32, y: 32 }, size: { width: 36, height: 36 } });
    expect(
      geometryBounds({
        kind: "freehand",
        points: [
          { x: 5, y: 9 },
          { x: -5, y: 20 },
          { x: 15, y: 0 },
        ],
      }),
    ).toEqual({ origin: { x: -5, y: 0 }, size: { width: 20, height: 20 } });
  });

  it("translate moves every point of every kind", () => {
    expect(
      translateGeometry({ kind: "arrow", tail: { x: 0, y: 0 }, tip: { x: 10, y: 10 } }, 5, -5),
    ).toEqual({ kind: "arrow", tail: { x: 5, y: -5 }, tip: { x: 15, y: 5 } });
    expect(
      translateGeometry(
        { kind: "ellipse", origin: { x: 0, y: 0 }, size: { width: 10, height: 10 } },
        5,
        -5,
      ),
    ).toEqual({ kind: "ellipse", origin: { x: 5, y: -5 }, size: { width: 10, height: 10 } });
    expect(
      translateGeometry(
        {
          kind: "freehand",
          points: [
            { x: 0, y: 0 },
            { x: 1, y: 1 },
          ],
        },
        2,
        3,
      ),
    ).toEqual({
      kind: "freehand",
      points: [
        { x: 2, y: 3 },
        { x: 3, y: 4 },
      ],
    });
    expect(
      translateGeometry({ kind: "numbered_badge", center: { x: 1, y: 1 }, radius: 14 }, 2, 3),
    ).toEqual({ kind: "numbered_badge", center: { x: 3, y: 4 }, radius: 14 });
  });

  it("distanceToSegment clamps to the endpoints", () => {
    expect(distanceToSegment({ x: 5, y: 3 }, { x: 0, y: 0 }, { x: 10, y: 0 })).toBe(3);
    expect(distanceToSegment({ x: 13, y: 4 }, { x: 0, y: 0 }, { x: 10, y: 0 })).toBe(5);
    expect(distanceToSegment({ x: 3, y: 4 }, { x: 0, y: 0 }, { x: 0, y: 0 })).toBe(5);
  });

  it("Shift snaps a segment to horizontal, vertical, or 45 degrees", () => {
    const anchor = { x: 10, y: 10 };
    expect(constrainToOctant(anchor, { x: 110, y: 20 })).toEqual({ x: 110, y: 10 });
    expect(constrainToOctant(anchor, { x: 15, y: -90 })).toEqual({ x: 10, y: -90 });
    const diagonal = constrainToOctant(anchor, { x: 110, y: 90 });
    expect(Math.abs(diagonal.x - anchor.x)).toBe(Math.abs(diagonal.y - anchor.y));
  });

  it("Shift squares a box in the drag direction", () => {
    expect(constrainToSquare({ x: 0, y: 0 }, { x: -80, y: 50 })).toEqual({ x: -80, y: 80 });
  });

  it("the arrowhead grows with the stroke and stops the shaft inside the head", () => {
    const thin = arrowHead({ x: 0, y: 0 }, { x: 100, y: 0 }, 2)!;
    const thick = arrowHead({ x: 0, y: 0 }, { x: 100, y: 0 }, 8)!;
    expect(thick.left.x).toBeLessThan(thin.left.x);
    expect(thin.shaftEnd.x).toBeGreaterThan(thin.left.x);
    expect(thin.shaftEnd.x).toBeLessThan(100);
    expect(thin.left.y).toBeCloseTo(-thin.right.y);
    // A zero-length arrow has no direction to point in.
    expect(arrowHead({ x: 5, y: 5 }, { x: 5, y: 5 }, 2)).toBeNull();
  });

  it("badge digits shrink to stay inside the disc", () => {
    expect(badgeFontPx(18, 1)).toBeGreaterThan(badgeFontPx(18, 2));
    expect(badgeFontPx(18, 2)).toBeGreaterThan(badgeFontPx(18, 3));
  });

  it("contrast ink is dark on yellow and white, light on blue and red", () => {
    expect(contrastInk("#f6e33b")).toBe("#141414");
    expect(contrastInk("#ffffff")).toBe("#141414");
    expect(contrastInk("#3b82e5")).toBe("#ffffff");
    expect(contrastInk("#e53b3b")).toBe("#ffffff");
  });

  it("characters the embedded font lacks show as the export draws them", () => {
    expect(printableText("Großes Café\n1 → 2")).toBe("Großes Café\n1 → 2");
    expect(printableText("ok 😀 ✓")).toBe("ok ? ?");
  });
});
