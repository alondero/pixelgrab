import type { MonitorDescriptor, MonitorLayout, PhysicalBounds } from "$lib/ipc/types";

/// Pick the monitor that owns most of a physical region.
///
/// A recording always lives inside one monitor: the backend normalizes
/// the region against it. The monitor with the largest overlap wins, so
/// a selection that straddles two displays records the larger part.
export function pickMonitorForRegion(
  layout: MonitorLayout,
  region: PhysicalBounds,
): MonitorDescriptor | null {
  let best: MonitorDescriptor | null = null;
  let bestArea = 0;
  for (const monitor of layout.monitors) {
    const area = overlapArea(monitor.bounds, region);
    if (area > bestArea) {
      bestArea = area;
      best = monitor;
    }
  }
  return best;
}

/// Overlapping pixel area of two physical rectangles.
export function overlapArea(a: PhysicalBounds, b: PhysicalBounds): number {
  const left = Math.max(a.origin.x, b.origin.x);
  const top = Math.max(a.origin.y, b.origin.y);
  const right = Math.min(a.origin.x + a.size.width, b.origin.x + b.size.width);
  const bottom = Math.min(a.origin.y + a.size.height, b.origin.y + b.size.height);
  if (right <= left || bottom <= top) return 0;
  return (right - left) * (bottom - top);
}
