import { describe, it, expect } from "vitest";
import { overlapArea, pickMonitorForRegion } from "./monitor";
import type { MonitorDescriptor, MonitorLayout, PhysicalBounds } from "$lib/ipc/types";

function bounds(x: number, y: number, width: number, height: number): PhysicalBounds {
  return { origin: { x, y }, size: { width, height } };
}

function monitor(
  id: string,
  x: number,
  y: number,
  width: number,
  height: number,
): MonitorDescriptor {
  return {
    id,
    label: id,
    isPrimary: false,
    bounds: bounds(x, y, width, height),
    scaleFactor: 1,
    workArea: bounds(x, y, width, height),
  };
}

function layout(monitors: MonitorDescriptor[]): MonitorLayout {
  return { monitors };
}

describe("overlapArea", () => {
  it("counts the pixels two rectangles share", () => {
    expect(overlapArea(bounds(0, 0, 100, 100), bounds(50, 50, 100, 100))).toBe(2500);
  });

  it("returns zero for disjoint rectangles", () => {
    expect(overlapArea(bounds(0, 0, 100, 100), bounds(200, 0, 100, 100))).toBe(0);
  });

  it("handles a negative origin", () => {
    expect(overlapArea(bounds(-100, 0, 100, 100), bounds(-50, 0, 100, 100))).toBe(5000);
  });
});

describe("pickMonitorForRegion", () => {
  it("picks the monitor that owns the selection", () => {
    const screens = layout([
      monitor("left", -1920, 0, 1920, 1080),
      monitor("right", 0, 0, 1920, 1080),
    ]);
    expect(pickMonitorForRegion(screens, bounds(100, 100, 320, 240))?.id).toBe("right");
  });

  it("picks the monitor with the larger overlap when a selection straddles two", () => {
    const screens = layout([
      monitor("left", -1920, 0, 1920, 1080),
      monitor("right", 0, 0, 1920, 1080),
    ]);
    // 100 pixels on the left monitor, 900 on the right one.
    expect(pickMonitorForRegion(screens, bounds(-100, 0, 1000, 200))?.id).toBe("right");
  });

  it("returns null when the selection touches no monitor", () => {
    const screens = layout([monitor("left", -1920, 0, 1920, 1080)]);
    expect(pickMonitorForRegion(screens, bounds(0, 0, 100, 100))).toBeNull();
  });
});
