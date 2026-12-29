//! Cache atomic-commit integration test. Drives the cache store
//! end-to-end via the synthetic platform and asserts:
//!
//! - Successful commits leave a manifest on disk and the cache holds a
//!   shelf lock.
//! - Failed commits (each stage injected) leave no manifest on disk
//!   and the cache has no entry.
//! - Restart after a partial commit reaps the partial directory.
//! - The cached PNG decodes to the same pixels as the input RGBA.
//!
//! The cache store exposes a one-shot fault-injection API
//! (`Cache::arm_failure`) so each commit stage can be exercised in
//! isolation. The helper is available in production builds because
//! the integration test crate compiles the cache as a regular
//! dependency; the cost is a single `Option` discriminant per
//! commit stage, and the field is never set outside tests.

use std::fs;
use std::sync::Arc;

use pixelgrab_contracts::{
    cache::CacheEntryMetadata,
    coordinate::{PhysicalBounds, PhysicalSize},
};
use pixelgrab_lib::cache::{Cache, CacheCommitRequest};

fn rgba(w: u32, h: u32) -> Vec<u8> {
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

fn test_request(w: u32, h: u32) -> CacheCommitRequest {
    CacheCommitRequest {
        bounds: PhysicalBounds::from_xywh(0, 0, w, h),
        size: PhysicalSize::new(w, h),
        rgba: rgba(w, h),
        metadata: CacheEntryMetadata::default(),
        monitor_id: "primary".into(),
    }
}

#[test]
fn commit_publishes_manifest_and_lock() {
    let cache = Cache::new();
    let tmp = std::env::temp_dir().join(format!("pixelgrab-cache-test-{}", {
        uuid::Uuid::new_v4().simple()
    }));
    cache.set_cache_root(Some(tmp.clone())).expect("set root");
    let result = cache.commit(test_request(4, 4)).expect("commit");
    let entry_dir = tmp.join(&result.entry.capture_id);
    assert!(
        entry_dir.join("manifest.json").exists(),
        "manifest must be durable",
    );
    assert!(
        entry_dir.join("capture.png").exists(),
        "capture.png must be durable",
    );
    assert!(
        entry_dir.join("metadata.json").exists(),
        "metadata.json must be durable",
    );
    let locks = cache.locks();
    let owners = locks.owners_of(&result.entry.shelf_id);
    assert_eq!(owners, vec![pixelgrab_contracts::LockOwner::Shelf]);
    fs::remove_dir_all(&tmp).ok();
}

#[test]
fn restart_reaps_partial_entry() {
    let cache = Cache::new();
    let tmp = std::env::temp_dir().join(format!("pixelgrab-cache-recover-{}", {
        uuid::Uuid::new_v4().simple()
    }));
    fs::create_dir_all(&tmp).expect("mkdir");
    let capture_id = "01234567-89ab-cdef-0123-456789abcdef";
    let entry_dir = tmp.join(capture_id);
    fs::create_dir_all(&entry_dir).expect("mkdir");
    fs::write(entry_dir.join("capture.png"), b"partial-bytes").expect("write png");
    fs::write(entry_dir.join("metadata.json"), b"{}").expect("write metadata");

    cache.set_cache_root(Some(tmp.clone())).expect("set root");
    cache.load_or_recover().expect("recover");
    assert!(!entry_dir.exists(), "partial entry must be reaped");
    assert!(cache.entries().is_empty());
    fs::remove_dir_all(&tmp).ok();
}

#[test]
fn restart_keeps_durable_entries() {
    let cache = Cache::new();
    let tmp = std::env::temp_dir().join(format!("pixelgrab-cache-load-{}", {
        uuid::Uuid::new_v4().simple()
    }));
    cache.set_cache_root(Some(tmp.clone())).expect("set root");
    let committed = cache.commit(test_request(4, 4)).expect("commit");
    let shelf_id = committed.entry.shelf_id.clone();

    let cache2 = Cache::new();
    cache2.set_cache_root(Some(tmp.clone())).expect("set root");
    cache2.load_or_recover().expect("recover");
    let entry = cache2.entry(&shelf_id).expect("entry restored");
    assert_eq!(entry.capture_id, committed.entry.capture_id);
    fs::remove_dir_all(&tmp).ok();
}

#[test]
fn dismiss_with_only_shelf_lock_reaps_entry() {
    let cache = Arc::new(Cache::new());
    let tmp = std::env::temp_dir().join(format!("pixelgrab-cache-dismiss-{}", {
        uuid::Uuid::new_v4().simple()
    }));
    cache.set_cache_root(Some(tmp.clone())).expect("set root");
    let committed = cache.commit(test_request(4, 4)).expect("commit");
    let entry_dir = tmp.join(&committed.entry.capture_id);
    assert!(entry_dir.exists());
    let outcome = cache.dismiss(&committed.entry.shelf_id).expect("dismiss");
    assert!(outcome.removed);
    assert_eq!(outcome.reason, "removed");
    assert!(!entry_dir.exists(), "entry directory must be reaped");
    assert!(cache.entries().is_empty());
    fs::remove_dir_all(&tmp).ok();
}

#[test]
fn shelf_owner_lock_protects_entry_on_disk() {
    let cache = Arc::new(Cache::new());
    let tmp = std::env::temp_dir().join(format!("pixelgrab-cache-shelf-protects-{}", {
        uuid::Uuid::new_v4().simple()
    }));
    cache.set_cache_root(Some(tmp.clone())).expect("set root");
    let committed = cache.commit(test_request(4, 4)).expect("commit");
    let entry_dir = tmp.join(&committed.entry.capture_id);
    assert!(
        entry_dir.exists(),
        "entry directory must be on disk after commit"
    );

    assert_eq!(
        cache.locks().try_cleanup(&committed.entry.shelf_id),
        pixelgrab_lib::cache::CleanupOutcome::StillLocked,
    );
    assert!(
        entry_dir.exists(),
        "entry directory must remain while the shelf lock is held",
    );

    let outcome = cache.dismiss(&committed.entry.shelf_id).expect("dismiss");
    assert!(outcome.removed, "shelf lock alone must allow dismissal");
    assert!(
        !entry_dir.exists(),
        "entry directory must be reaped after dismissal"
    );
    fs::remove_dir_all(&tmp).ok();
}

#[test]
fn failure_injection_at_create_dir_reaps_partial_and_surfaces_error() {
    use pixelgrab_contracts::PlatformErrorKind;
    let cache = Cache::new();
    let tmp = std::env::temp_dir().join(format!("pixelgrab-cache-fault-create-{}", {
        uuid::Uuid::new_v4().simple()
    }));
    cache.set_cache_root(Some(tmp.clone())).expect("set root");
    let io_err = pixelgrab_contracts::PlatformError::new(
        PlatformErrorKind::Io,
        "injected create_dir_all failure",
    );
    cache.arm_failure(pixelgrab_lib::cache::CommitStage::CreateDir, io_err);
    let result = cache.commit(test_request(4, 4));
    assert!(result.is_err(), "CreateDir failure must abort commit");
    let entry_dir = tmp.join("ignored");
    let is_empty = fs::read_dir(&tmp)
        .map(|mut d| d.next().is_none())
        .unwrap_or(true);
    assert!(
        is_empty,
        "no entry directory should exist after CreateDir failure"
    );
    let _ = entry_dir;
    fs::remove_dir_all(&tmp).ok();
}

#[test]
fn failure_injection_at_write_png_reaps_partial() {
    use pixelgrab_contracts::PlatformErrorKind;
    let cache = Cache::new();
    let tmp = std::env::temp_dir().join(format!("pixelgrab-cache-fault-png-{}", {
        uuid::Uuid::new_v4().simple()
    }));
    cache.set_cache_root(Some(tmp.clone())).expect("set root");
    let io_err = pixelgrab_contracts::PlatformError::new(
        PlatformErrorKind::Io,
        "injected PNG write failure",
    );
    cache.arm_failure(pixelgrab_lib::cache::CommitStage::WritePng, io_err);
    let result = cache.commit(test_request(4, 4));
    assert!(result.is_err(), "WritePng failure must abort commit");
    let entries: Vec<_> = fs::read_dir(&tmp)
        .map(|d| d.filter_map(|e| e.ok()).collect())
        .unwrap_or_default();
    assert!(
        entries.is_empty(),
        "partial directory should be reaped on WritePng failure, found {:?}",
        entries.iter().map(|e| e.path()).collect::<Vec<_>>()
    );
    assert!(
        cache.entries().is_empty(),
        "no in-memory entry on WritePng failure"
    );
    fs::remove_dir_all(&tmp).ok();
}

#[test]
fn failure_injection_at_write_metadata_reaps_partial() {
    use pixelgrab_contracts::PlatformErrorKind;
    let cache = Cache::new();
    let tmp = std::env::temp_dir().join(format!("pixelgrab-cache-fault-meta-{}", {
        uuid::Uuid::new_v4().simple()
    }));
    cache.set_cache_root(Some(tmp.clone())).expect("set root");
    let io_err = pixelgrab_contracts::PlatformError::new(
        PlatformErrorKind::Io,
        "injected metadata write failure",
    );
    cache.arm_failure(pixelgrab_lib::cache::CommitStage::WriteMetadata, io_err);
    let result = cache.commit(test_request(4, 4));
    assert!(result.is_err(), "WriteMetadata failure must abort commit");
    let entries: Vec<_> = fs::read_dir(&tmp)
        .map(|d| d.filter_map(|e| e.ok()).collect())
        .unwrap_or_default();
    assert!(
        entries.is_empty(),
        "partial directory should be reaped on WriteMetadata failure, found {:?}",
        entries.iter().map(|e| e.path()).collect::<Vec<_>>()
    );
    fs::remove_dir_all(&tmp).ok();
}

#[test]
fn image_equivalence_between_rgba_and_cached_png() {
    let cache = Cache::new();
    let tmp = std::env::temp_dir().join(format!("pixelgrab-cache-equiv-{}", {
        uuid::Uuid::new_v4().simple()
    }));
    cache.set_cache_root(Some(tmp.clone())).expect("set root");
    let original = rgba(4, 4);
    let result = cache
        .commit(CacheCommitRequest {
            bounds: PhysicalBounds::from_xywh(0, 0, 4, 4),
            size: PhysicalSize::new(4, 4),
            rgba: original.clone(),
            metadata: CacheEntryMetadata::default(),
            monitor_id: "primary".into(),
        })
        .expect("commit");
    let decoder = png::Decoder::new(std::fs::File::open(&result.entry.png_path).expect("png"));
    let mut reader = decoder.read_info().expect("png info");
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut buf).expect("png frame");
    let info = reader.info().clone();
    assert_eq!(info.width, 4);
    assert_eq!(info.height, 4);
    assert_eq!(info.color_type, png::ColorType::Rgba);
    let decoded = &buf[..frame.buffer_size()];
    assert_eq!(decoded, original.as_slice());
    fs::remove_dir_all(&tmp).ok();
}

#[test]
fn failure_injection_at_write_manifest_reaps_partial() {
    use pixelgrab_contracts::PlatformErrorKind;
    let cache = Cache::new();
    let tmp = std::env::temp_dir().join(format!("pixelgrab-cache-fault-manifest-{}", {
        uuid::Uuid::new_v4().simple()
    }));
    cache.set_cache_root(Some(tmp.clone())).expect("set root");
    let io_err = pixelgrab_contracts::PlatformError::new(
        PlatformErrorKind::Io,
        "injected manifest write failure",
    );
    cache.arm_failure(pixelgrab_lib::cache::CommitStage::WriteManifest, io_err);
    let result = cache.commit(test_request(4, 4));
    assert!(result.is_err(), "WriteManifest failure must abort commit");
    let entries: Vec<_> = fs::read_dir(&tmp)
        .map(|d| d.filter_map(|e| e.ok()).collect())
        .unwrap_or_default();
    assert!(
        entries.is_empty(),
        "WriteManifest failure must reap the partial directory, found {:?}",
        entries.iter().map(|e| e.path()).collect::<Vec<_>>()
    );
    fs::remove_dir_all(&tmp).ok();
}

fn titled(title: &str) -> CacheEntryMetadata {
    CacheEntryMetadata {
        title: title.into(),
        ..Default::default()
    }
}

fn title_after_restart(root: &std::path::Path, shelf_id: &str) -> String {
    let restarted = Cache::new();
    restarted
        .set_cache_root(Some(root.to_path_buf()))
        .expect("set root");
    restarted.load_or_recover().expect("recover");
    restarted
        .entry(shelf_id)
        .expect("card survives")
        .metadata
        .title
}

#[test]
fn metadata_edits_replace_the_stored_values_with_or_without_a_revision() {
    let root = tempfile::tempdir().expect("root");
    let cache = Cache::new();
    cache
        .set_cache_root(Some(root.path().to_path_buf()))
        .expect("set root");
    let entry = cache.commit(test_request(4, 4)).expect("commit").entry;
    for title in ["first", "second", "second"] {
        let updated = cache
            .update_metadata(&entry.shelf_id, titled(title))
            .expect("update");
        assert_eq!(updated.metadata.title, title);
        assert_eq!(title_after_restart(root.path(), &entry.shelf_id), title);
    }
    let revision = root.path().join(&entry.capture_id).join("revision.json");
    let _ = fs::remove_file(revision);
    cache
        .update_metadata(&entry.shelf_id, titled("third"))
        .expect("update without a revision");
    assert_eq!(title_after_restart(root.path(), &entry.shelf_id), "third");
}

#[test]
fn a_failed_metadata_edit_keeps_the_card_and_can_be_retried() {
    let root = tempfile::tempdir().expect("root");
    let cache = Cache::new();
    cache
        .set_cache_root(Some(root.path().to_path_buf()))
        .expect("set root");
    let entry = cache.commit(test_request(4, 4)).expect("commit").entry;
    let blocker = root
        .path()
        .join(&entry.capture_id)
        .join("manifest.json.tmp");
    fs::create_dir(&blocker).expect("block the manifest write");
    assert!(cache
        .update_metadata(&entry.shelf_id, titled("lost"))
        .is_err());
    assert_eq!(cache.entry(&entry.shelf_id).unwrap().metadata.title, "");
    fs::remove_dir(&blocker).expect("unblock");
    assert_eq!(title_after_restart(root.path(), &entry.shelf_id), "");
    cache
        .update_metadata(&entry.shelf_id, titled("kept"))
        .expect("retry succeeds");
}
