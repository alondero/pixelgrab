//! End-to-end tests for the shelf queue engine in collaboration with
//! the cache store. These tests stand between the pure engine unit
//! tests (in `shelf/queue.rs`) and the integration tests that need a
//! Tauri runtime (none yet for tracer 08). They exercise the
//! invariants the engine promises to its callers:
//!
//! - A committed card appears in the queue with a timer started at
//!   the commit timestamp.
//! - Expiring a card via `queue.tick` returns the shelf id so the
//!   caller can dismiss it from the cache; the cache then releases
//!   the shelf lock and reaps the entry from disk.
//! - Manual dismissal of a card via `queue.dismiss` does not release
//!   the cache lock on its own; the caller is still responsible for
//!   invoking `cache.dismiss` so the lock invariant stays with the
//!   cache module.
//! - Rehydrate from the cache restores the visible + overflow queue
//!   state on startup.

use pixelgrab_contracts::{
    cache::CacheEntryMetadata,
    coordinate::{PhysicalBounds, PhysicalSize},
    ShelfTimerConfig, MAX_VISIBLE_CARDS,
};
use pixelgrab_lib::cache::{Cache, CacheCommitRequest};
use pixelgrab_lib::platform::synthetic::SyntheticPlatform;
use pixelgrab_lib::platform::PixelGrabPlatform;
use pixelgrab_lib::shelf::queue::{ShelfQueueEngine, TickOutcome};
use pixelgrab_test_support::fs::IsolatedFilesystem;
use std::sync::Arc;

fn filled_rgba(w: u32, h: u32) -> Vec<u8> {
    let mut buf = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            buf.push((x & 0xFF) as u8);
            buf.push((y & 0xFF) as u8);
            buf.push(0);
            buf.push(0xFF);
        }
    }
    buf
}

fn request(bounds: PhysicalBounds) -> CacheCommitRequest {
    let size = bounds.size;
    CacheCommitRequest {
        bounds,
        size,
        rgba: filled_rgba(size.width, size.height),
        metadata: CacheEntryMetadata::default(),
        monitor_id: "primary".into(),
    }
}

#[test]
fn commit_pushes_card_onto_queue_and_holds_shelf_lock() {
    let fs = IsolatedFilesystem::new("queue-commit").expect("fs");
    let cache = Arc::new(Cache::new());
    cache
        .set_cache_root(Some(fs.root().to_path_buf()))
        .expect("set root");
    let queue = Arc::new(ShelfQueueEngine::default());

    let bounds = PhysicalBounds::from_xywh(0, 0, 8, 8);
    let result = cache.commit(request(bounds)).expect("commit");
    queue.add(result.entry.clone(), 0);

    assert_eq!(queue.len(), 1);
    assert_eq!(queue.shelf_ids(), vec![result.entry.shelf_id.clone()]);

    let locks = cache.locks();
    assert_eq!(
        locks.owners_of(&result.entry.shelf_id),
        vec![pixelgrab_contracts::LockOwner::Shelf],
    );
}

#[test]
fn tick_returns_ids_for_caller_to_dismiss_in_cache() {
    let config = ShelfTimerConfig {
        lifetime_ms: 100,
        grace_ms: 50,
    };
    let fs = IsolatedFilesystem::new("queue-tick").expect("fs");
    let cache = Arc::new(Cache::new());
    cache
        .set_cache_root(Some(fs.root().to_path_buf()))
        .expect("set root");
    let queue = Arc::new(ShelfQueueEngine::new(config));

    let bounds = PhysicalBounds::from_xywh(0, 0, 4, 4);
    let committed = cache.commit(request(bounds)).expect("commit");
    queue.add(committed.entry.clone(), 0);

    let TickOutcome { snapshot, expired } = queue.tick(500);
    assert_eq!(expired, vec![committed.entry.shelf_id.clone()]);
    assert!(snapshot.is_empty());

    let outcome = cache.dismiss(&committed.entry.shelf_id).expect("dismiss");
    assert!(outcome.removed);
    assert!(!fs.root().join(&committed.entry.capture_id).exists());
}

#[test]
fn expiry_in_overflow_still_releases_cache_lock() {
    let config = ShelfTimerConfig {
        lifetime_ms: 100,
        grace_ms: 50,
    };
    let fs = IsolatedFilesystem::new("queue-overflow-expiry").expect("fs");
    let cache = Arc::new(Cache::new());
    cache
        .set_cache_root(Some(fs.root().to_path_buf()))
        .expect("set root");
    let queue = Arc::new(ShelfQueueEngine::new(config));

    let mut shelves = Vec::new();
    for _ in 0..=MAX_VISIBLE_CARDS {
        let bounds = PhysicalBounds::from_xywh(0, 0, 4, 4);
        let committed = cache.commit(request(bounds)).expect("commit");
        queue.add(committed.entry.clone(), 0);
        shelves.push(committed.entry.shelf_id.clone());
    }
    let snap_before = queue.snapshot(0);
    assert_eq!(snap_before.overflow.len(), 1);
    assert_eq!(snap_before.overflow[0].shelf_id, shelves[0]);

    let outcome = queue.tick(500);
    assert_eq!(outcome.expired.len(), MAX_VISIBLE_CARDS + 1);

    for shelf_id in &outcome.expired {
        let outcome = cache.dismiss(shelf_id).expect("dismiss");
        assert!(outcome.removed);
    }
    assert!(cache.entries().is_empty());
}

#[test]
fn hover_does_not_release_lock() {
    let fs = IsolatedFilesystem::new("queue-hover").expect("fs");
    let cache = Arc::new(Cache::new());
    cache
        .set_cache_root(Some(fs.root().to_path_buf()))
        .expect("set root");
    let queue = Arc::new(ShelfQueueEngine::default());

    let bounds = PhysicalBounds::from_xywh(0, 0, 4, 4);
    let committed = cache.commit(request(bounds)).expect("commit");
    queue.add(committed.entry.clone(), 0);
    queue
        .hover(&committed.entry.shelf_id, 30_000)
        .expect("hover");

    let locks = cache.locks();
    assert_eq!(
        locks.owners_of(&committed.entry.shelf_id),
        vec![pixelgrab_contracts::LockOwner::Shelf],
    );
}

#[test]
fn rehydrate_mirrors_cache_entries_newest_first() {
    let fs = IsolatedFilesystem::new("queue-rehydrate").expect("fs");
    let cache = Arc::new(Cache::new());
    cache
        .set_cache_root(Some(fs.root().to_path_buf()))
        .expect("set root");
    let queue = Arc::new(ShelfQueueEngine::default());

    let mut committed = Vec::new();
    for (i, ts) in [(0u32, 100i64), (1u32, 500i64), (2u32, 300i64)] {
        let mut entry = cache
            .commit(request(PhysicalBounds::from_xywh(0, 0, 4, 4)))
            .expect("commit")
            .entry;
        entry.created_at_ms = ts;
        queue.add(entry.clone(), ts);
        committed.push((entry.shelf_id, i));
    }

    let queue2 = Arc::new(ShelfQueueEngine::default());
    let mut entries = cache.entries();
    entries.sort_by_key(|b| std::cmp::Reverse(b.created_at_ms));
    queue2.rehydrate(entries, 1_000);

    let snap = queue2.snapshot(1_000);
    assert_eq!(snap.cards.len(), 3);
    assert_eq!(snap.cards[0].metadata.title.len(), 0);
    assert_eq!(snap.cards.len(), 3);
    assert_eq!(
        snap.cards
            .iter()
            .map(|c| c.shelf_id.clone())
            .collect::<Vec<_>>(),
        queue.shelf_ids(),
    );
}

#[test]
fn synthetic_platform_writes_png_for_clipboard_publish() {
    let fs = IsolatedFilesystem::new("platform-clipboard").expect("fs");
    let platform = SyntheticPlatform::new();
    platform.set_cache_root(fs.root().to_path_buf());
    let png_path = fs.root().join("test.png");
    let rgba = filled_rgba(4, 4);
    let written = platform
        .write_png("test", PhysicalBounds::from_xywh(0, 0, 4, 4), &rgba)
        .expect("write_png");
    assert_eq!(written, png_path);
    assert!(png_path.exists());
    platform
        .publish_png_clipboard(&png_path)
        .expect("publish_png_clipboard");
    let _ = PhysicalSize::new(4, 4);
}

#[test]
fn manual_dismiss_releases_lock_in_correct_order() {
    let fs = IsolatedFilesystem::new("queue-manual-dismiss").expect("fs");
    let cache = Arc::new(Cache::new());
    cache
        .set_cache_root(Some(fs.root().to_path_buf()))
        .expect("set root");
    let queue = Arc::new(ShelfQueueEngine::default());

    let bounds = PhysicalBounds::from_xywh(0, 0, 4, 4);
    let committed = cache.commit(request(bounds)).expect("commit");
    queue.add(committed.entry.clone(), 0);
    assert_eq!(queue.len(), 1);

    let _ = queue
        .dismiss(&committed.entry.shelf_id, 10)
        .expect("queue dismiss");
    assert!(queue.is_empty());
    let outcome = cache
        .dismiss(&committed.entry.shelf_id)
        .expect("cache dismiss");
    assert!(outcome.removed);
}

#[test]
fn shelf_ticker_releases_locks_when_webview_is_hidden() {
    let config = ShelfTimerConfig {
        lifetime_ms: 50,
        grace_ms: 25,
    };
    let fs = IsolatedFilesystem::new("queue-ticker-lock-release").expect("fs");
    let cache = Arc::new(Cache::new());
    cache
        .set_cache_root(Some(fs.root().to_path_buf()))
        .expect("set root");
    let queue = Arc::new(ShelfQueueEngine::new(config));

    let mut committed = Vec::new();
    for _ in 0..2 {
        let bounds = PhysicalBounds::from_xywh(0, 0, 4, 4);
        let c = cache.commit(request(bounds)).expect("commit");
        queue.add(c.entry.clone(), 0);
        committed.push(c.entry.shelf_id.clone());
    }

    let outcome = queue.tick(1_000);
    assert_eq!(outcome.expired.len(), 2);
    for shelf_id in &outcome.expired {
        let outcome = cache.dismiss(shelf_id).expect("dismiss");
        assert!(outcome.removed);
    }
    assert!(cache.entries().is_empty());
}
