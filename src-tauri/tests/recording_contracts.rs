//! Contract tests for video recording geometry, timing, and wire types.

use pixelgrab_contracts::coordinate::PhysicalBounds;
use pixelgrab_contracts::monitor::{MonitorDescriptor, MonitorLayout};
use pixelgrab_contracts::recording::{
    normalize_video_region, RecordingTimeline, VIDEO_MIN_DIMENSION,
};

fn test_monitor(
    id: &str,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    scale: f32,
) -> MonitorDescriptor {
    MonitorDescriptor {
        id: id.into(),
        label: id.into(),
        is_primary: false,
        bounds: PhysicalBounds::from_xywh(x, y, width, height),
        scale_factor: scale,
        work_area: PhysicalBounds::from_xywh(x, y, width, height),
    }
}

#[test]
fn normalize_video_region_snaps_to_even_minimum_and_monitor() {
    let monitor = test_monitor("left", -1920, -40, 1920, 1080, 1.5);
    let region = PhysicalBounds::from_xywh(-1901, -31, 65, 65);
    let normalized = normalize_video_region(region, &monitor).expect("normalizes");
    assert_eq!(normalized.size.width % 2, 0);
    assert_eq!(normalized.size.height % 2, 0);
    assert!(normalized.size.width >= VIDEO_MIN_DIMENSION);
    assert!(normalized.size.height >= VIDEO_MIN_DIMENSION);
    assert!(normalized.origin.x >= monitor.bounds.origin.x);
    assert!(normalized.origin.y >= monitor.bounds.origin.y);
    assert!(normalized.right() <= monitor.bounds.right());
    assert!(normalized.bottom() <= monitor.bounds.bottom());
}

#[test]
fn normalize_video_region_expands_small_selection_inside_monitor_edges() {
    let monitor = test_monitor("primary", 0, 0, 1920, 1080, 1.0);
    let region = PhysicalBounds::from_xywh(1918, 1076, 3, 3);
    let normalized = normalize_video_region(region, &monitor).expect("normalizes");
    assert_eq!(normalized.size.width, VIDEO_MIN_DIMENSION);
    assert_eq!(normalized.size.height, VIDEO_MIN_DIMENSION);
    assert_eq!(normalized.right(), monitor.bounds.right());
    assert_eq!(normalized.bottom(), monitor.bounds.bottom());
}

#[test]
fn normalize_video_region_rejects_disjoint_or_tiny_monitor() {
    let monitor = test_monitor("primary", 0, 0, 1920, 1080, 1.0);
    assert!(
        normalize_video_region(PhysicalBounds::from_xywh(5000, 0, 100, 100), &monitor).is_none()
    );
    let tiny = test_monitor("tiny", 0, 0, 32, 32, 1.0);
    assert!(normalize_video_region(PhysicalBounds::from_xywh(0, 0, 100, 100), &tiny).is_none());
}

#[test]
fn recording_timeline_excludes_paused_time_and_stays_monotonic() {
    let mut timeline = RecordingTimeline::new(30);
    timeline.begin(1_000_000);
    assert_eq!(timeline.timestamp_for_frame(1_000_000), Some(0));
    assert_eq!(timeline.timestamp_for_frame(1_333_333), Some(333_333));

    timeline.pause(1_500_000);
    assert_eq!(timeline.timestamp_for_frame(1_800_000), None);
    timeline.resume(2_500_000);

    // One millisecond of paused wall clock is removed from the media timeline.
    assert_eq!(timeline.timestamp_for_frame(2_500_000), Some(500_000));
    // Duplicate/early frame times are clamped strictly monotonic rather than
    // producing a non-increasing sample time.
    assert_eq!(timeline.timestamp_for_frame(2_500_000), Some(500_001));
    assert_eq!(timeline.duration_hns(2_533_333), 533_333);
}

#[test]
fn monitor_layout_lookup_uses_physical_points_with_negative_origins() {
    let layout = MonitorLayout::new(vec![
        test_monitor("primary", 0, 0, 1920, 1080, 1.0),
        test_monitor("left", -1920, -200, 1920, 1080, 1.5),
    ]);
    let found = layout
        .monitor_containing(pixelgrab_contracts::PhysicalPoint::new(-1, -1))
        .expect("monitor");
    assert_eq!(found.id, "left");
}
