# Research: Video Cache, Asset Protocol & Shelf Delivery Mechanics

- **Ticket:** [#80](https://github.com/alondero/pixelgrab/issues/80) (Parent map: [#78](https://github.com/alondero/pixelgrab/issues/78))
- **Status:** Complete
- **Scope:** Durable cache (`CacheEntry`, `CacheManifest`, `CacheSweeper`, `LockOwner`, `CachePolicy`), Tauri 2 `asset:` protocol & CSP, thumbnail extraction, Windows clipboard `Copy` for `.mp4`, and OLE `DoDragDrop` for video assets.

---

## Executive Summary

PixelGrab's existing cache, shelf, and Windows delivery pipeline is tightly coupled to PNG still captures (`png_path`, `capture.png`, `CF_DIBV5`, `RegisteredPng`). Extending it cleanly for `.mp4` video recordings requires:

1. **Cache & Manifest:** Add a `MediaKind` discriminator (`Image` | `Video`, defaulting to `Image` for backwards compatibility), store `capture.mp4` alongside a first-frame `thumb.png` in `<cache_root>/<capture_id>/`, sum all asset sizes in `entry_on_disk_size`, stage active recordings under `<cache_root>/recordings/<session_id>/` (exempted from runtime `recover_debris` like `frames/`, reaped on `recover_startup`), add `LockOwner::Recording`, and raise `DEFAULT_MAX_BYTES` from `250 MiB` to at least `1 GiB` (`1024 * 1024 * 1024`).
2. **Asset Protocol & CSP:** `src-tauri/tauri.conf.json` already enables `assetProtocol` (`scope: ["**"]`) and `img-src` includes `asset: http://asset.localhost`, but `media-src` is absent. Render shelf cards as `<img>` using `thumb.png` (zero video-decode overhead in the shelf webview) and open the `.mp4` in the default OS media player via `tauri-plugin-opener` (`openPath`), optionally adding `media-src 'self' asset: http://asset.localhost` if inline `<video>` preview is later desired.
3. **Thumbnail Extraction:** Capture frame 0's raw RGBA/BGRA buffer at recording start (`t = 0`) and encode it to `thumb.png` via the existing `png` crate (`encode_png`), avoiding any extra video-decoder dependency.
4. **Windows Clipboard (`Copy`) & OLE `DoDragDrop`:** Replace `arboard::Clipboard::set_image` for video entries with Win32 `OpenClipboard` + `SetClipboardData(CF_HDROP)` (`DROPFILES` with `fWide = 1`, `clean_windows_path`) + `Preferred DropEffect` (`DROPEFFECT_COPY = 1`). For OLE `DoDragDrop`, offer **only `CF_HDROP` + `CF_UNICODETEXT`** (omitting `CF_DIBV5` and `RegisteredPng`) so Chromium, Electron, Explorer, and IDEs receive the `.mp4` file rather than a static image.

---

## 1. Durable Cache (`CacheEntry`, `CacheManifest`, `CacheSweeper`)

### 1.1 Current State in Repo

- **Contracts (`crates/pixelgrab-contracts/src/cache.rs`):**
  - `CacheEntry` (lines 58–88) assumes a single still asset: `png_path: String`, `bitmap_path: Option<String>`, `bounds: PhysicalBounds`, `size: PhysicalSize`, `size_bytes: u64`.
  - `LockOwner` (lines 106–115) is a closed enum: `Shelf`, `Editor`, `Drag`, `Pin`.
  - `DEFAULT_MAX_BYTES` (line 216) is `250 * 1024 * 1024` (250 MiB); `DEFAULT_MAX_ENTRIES` (line 218) is `500`; `DEFAULT_MAX_AGE_MS` (line 221) is `24 * 60 * 60 * 1000` (24 hours); `DEFAULT_LOW_WATER_RATIO` (line 226) is `0.8`.
- **Store (`src-tauri/src/cache/store.rs`):**
  - `file_names` (lines 65–81) defines `capture.png`, `source.png`, `bitmap.png`, `metadata.json`, `revision.json`, `manifest.json`.
  - `CacheManifest` (lines 87–101) mirrors `CacheEntry` on disk with relative paths.
  - `load_manifest` (lines 1330–1371) hardcodes `CAPTURE_PNG` for `png_path` and sums `capture.png + metadata.json + revision.json + source.png + manifest.json`.
  - `entry_on_disk_size` (lines 1064–1073) only stats `entry.png_path`.
  - `recover_debris` (lines 1119–1200) deletes manifest-less directories as partial commits, **explicitly exempting `frames/`** (line 1189) so live capture frames are not deleted during a periodic sweep.
  - `reap_zero_byte_assets` (lines 1421–1445) and `reap_empty_assets` (lines 1451–1462) only inspect `CAPTURE_PNG` and `METADATA_JSON`.
- **Sweeper (`src-tauri/src/cache/sweeper.rs`):**
  - `recover_startup` (lines 166–176) calls `recover_debris()`, reaps all `frames/` via `reap_frame_assets(None, now_ms)`, and evicts TTL-expired entries.
  - `sweep_once` (lines 179–201) evicts TTL-expired entries, reaps `frames/` older than `sweep_interval_ms`, and runs `evict_for_quota` if `total_bytes > low_water_bytes` or `entry_count > low_water_entries`.
  - `is_protected_from_sweeper` (`store.rs:1085–1088`) protects any entry with a non-`Shelf` `LockOwner` (`Editor`, `Drag`, `Pin`).

### 1.2 Recommended Extensions

1. **Media-kind discrimination:**
   - Introduce `MediaKind` (`Image` | `Video`) with `#[serde(rename_all = "snake_case")]` and `#[serde(default)]` (defaulting to `Image`) on both `CacheManifest` and `CacheEntry` (and projected onto `ShelfCardView` / `ShelfQueueCard`). Existing `manifest.json` files without `mediaKind` deserialize cleanly as `Image`.
   - For `Video` entries:
     - Store `capture.mp4` (`file_names::CAPTURE_MP4 = "capture.mp4"`) and `thumb.png` (`file_names::THUMB_PNG = "thumb.png"`) inside `<cache_root>/<capture_id>/`.
     - Add `video_path: Option<String>` and `duration_ms: Option<u64>` (both `#[serde(default, skip_serializing_if = "Option::is_none")]`) to `CacheEntry` / `CacheManifest`, and point `thumb_path` (or `png_path` for backwards-compatible shelf rendering) at `thumb.png`.
   - Update `entry_on_disk_size` (`store.rs:1064`) to sum all present asset files (`capture.png`, `capture.mp4`, `thumb.png`, `bitmap.png`, `source.png`, `metadata.json`, `revision.json`, `manifest.json`) so `CacheStats::total_bytes` and `SweepOutcome::bytes_reclaimed` reflect actual disk usage for multi-megabyte MP4s.

2. **`LockOwner` protection during active recording & startup recovery:**
   - **Staging directory:** Write the in-progress `.mp4` to `<cache_root>/recordings/<session_id>/capture.mp4.part` (or `capture.mp4`) and exempt `"recordings"` in `Cache::recover_debris` (`store.rs:1189`, mirroring `"frames"`). On `recover_startup`, reap all leftover files in `recordings/` (an unfinalized MP4 from a crashed process lacks a valid `moov` atom unless fragmented MP4 is used, and cannot be resumed).
   - **Commit & `LockOwner::Recording`:** Add `LockOwner::Recording` to `pixelgrab_contracts::LockOwner` (`crates/pixelgrab-contracts/src/cache.rs:106`). If an entry directory is pre-registered in `Cache` before encoding finishes (e.g., to show a recording indicator), hold `LockOwner::Recording` in `ActiveLockSet`; `is_protected_from_sweeper` automatically protects any non-`Shelf` owner (`store.rs:1085`). Once encoding finishes, finalize `capture.mp4` -> `thumb.png` -> `metadata.json` -> `manifest.json` (two-phase commit), release `Recording`, and acquire `Shelf`.
   - **Zero-byte / empty asset checks:** Extend `reap_zero_byte_assets` and `reap_empty_assets` (`store.rs:1421, 1451`) to include `CAPTURE_MP4` and `THUMB_PNG` so a zero-byte `capture.mp4` is self-healed on startup.

3. **Cache quota & TTL sizing vs. 250 MiB cap:**
   - A 1080p/60fps H.264 MP4 at ~8–15 Mbps consumes ~1.0–1.9 MiB/s (~60–112 MiB/min). Under the current `DEFAULT_MAX_BYTES = 250 MiB` (`crates/pixelgrab-contracts/src/cache.rs:216`) and `DEFAULT_LOW_WATER_RATIO = 0.8` (`200 MiB` low-water target), a single 2–3 minute recording immediately exceeds the low-water mark and forces `CacheSweeper::evict_for_quota` to evict all prior captures.
   - **Recommendation:** Increase `DEFAULT_MAX_BYTES` to `1024 * 1024 * 1024` (**1 GiB**, low-water `819 MiB`) or `2 * 1024 * 1024 * 1024` (**2 GiB**) in `CachePolicy`, keeping `DEFAULT_MAX_ENTRIES = 500` and `DEFAULT_MAX_AGE_MS = 24h`. Keep `CachePolicy::sanitize` clamping from `MIN_MAX_BYTES` (1 MiB) upward so existing user policies are respected.

---

## 2. Tauri 2 `asset:` Protocol & CSP

### 2.1 Current Configuration

- `src-tauri/Cargo.toml:36` already enables `tauri = { workspace = true, features = ["protocol-asset"] }`.
- `src-tauri/tauri.conf.json:61–65`:
  ```json
  "security": {
    "csp": "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' asset: http://asset.localhost data:; font-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost",
    "assetProtocol": {
      "enable": true,
      "scope": ["**"]
    }
  }
  ```

### 2.2 Findings from Tauri 2 Documentation

- **CSP `media-src`:** Tauri 2 enforces CSP on WebView2 (`http://asset.localhost` on Windows, `asset://` on other platforms). Because `media-src` is omitted in `tauri.conf.json`, `<video>` elements fall back to `default-src 'self'` and are blocked from loading `asset:` / `http://asset.localhost` URLs ([Tauri 2 CSP docs](https://v2.tauri.app/security/csp/)). Adding `media-src 'self' asset: http://asset.localhost;` permits `<video src={convertFileSrc(videoPath)}>`.
- **Range requests & WebView2 caveats:** Tauri's `asset:` protocol supports HTTP `Range` requests for seeking, but multi-gigabyte files or sequential seek bursts can hit performance overhead compared to a dedicated HTTP range server ([Tauri 2 Asset Protocol](https://v2.tauri.app/reference/javascript/api/namespacecore/#convertfilesrc)). Additionally, Shelf cards are small (`188x126` logical px in `ShelfPosition::QUEUE_CARD_WIDTH`/`HEIGHT`, `crates/pixelgrab-contracts/src/cache.rs:192–194`) and should not spin up a `<video>` decoder per card.
- **Recommended Shelf UX:**
  1. Render the shelf card preview in `src/lib/shelf/ShelfCard.svelte` as an `<img>` pointing to `thumb.png` via `convertFileSrc(card.thumbPath)` (already covered by `img-src 'self' asset: http://asset.localhost`) with a duration badge overlay.
  2. Clicking the card (or an "Open" action) opens `capture.mp4` in the user's default OS media player via Tauri 2's `opener` plugin (`openPath` from `@tauri-apps/plugin-opener`, configured with `opener:allow-open-path` capability scoped to the cache root; [Tauri 2 Opener Plugin](https://v2.tauri.app/plugin/opener/)). This avoids WebView2 codec/Range-request issues and gives native scrub/playback controls.
  3. Add `media-src 'self' asset: http://asset.localhost;` to `tauri.conf.json` CSP if an optional inline `<video>` preview modal is added later.

---

## 3. Thumbnail Extraction Options

| Option | Mechanism | Pros | Cons |
| :--- | :--- | :--- | :--- |
| **A. Capture-time first-frame encode (Recommended)** | Copy frame 0's raw RGBA/BGRA buffer when recording starts (`t = 0`) and encode to `thumb.png` using the existing `png` crate (`encode_png` in `src-tauri/src/cache/store.rs:1378`). | Zero new dependencies; instant; deterministic; works even before MP4 muxing finishes. | Requires keeping or downscaling frame 0 at recording start. |
| **B. Post-encode Media Foundation decode** | Use Win32 `IMFSourceReader` (`MFCreateSourceReaderFromURL` -> `ReadSample` at timestamp 0) to decode the first keyframe of `capture.mp4` into BGRA, then encode `thumb.png`. | Works on any existing `.mp4` without capture-time state. | Extra COM/MF setup, slower, and unnecessary when the raw frame is already in memory at `t = 0`. |

**Recommendation:** Use **Option A** (capture-time frame 0 -> `encode_png` -> `thumb.png` written atomically during the commit's asset phase).

---

## 4. Windows `Copy` for `.mp4` & OLE `DoDragDrop`

### 4.1 Windows Clipboard `Copy` for `.mp4`

- **Current state:** `copy_shelf_card` (`src-tauri/src/ipc/commands.rs:956–977`) calls `platform.publish_png_clipboard(&png_path)`, which decodes the PNG and calls `arboard::Clipboard::set_image` (`CF_DIB` bitmap) in `src-tauri/src/platform/windows/platform.rs:185–201`.
- **Requirement for `.mp4`:** `arboard` 3.6 does not support file-drop clipboard formats, and `.mp4` files cannot be represented as `CF_DIB`. Windows Explorer, Slack, Discord, Teams, and IDEs expect **`CF_HDROP`** ([Microsoft Learn: Shell Clipboard Formats](https://learn.microsoft.com/en-us/windows/win32/shell/clipboard-formats)):
  1. Allocate an `HGLOBAL` (`GMEM_MOVEABLE | GMEM_ZEROINIT`) containing a 20-byte `DROPFILES` struct (`pFiles = 20`, `pt = (0, 0)`, `fNC = FALSE`, `fWide = TRUE`) followed by the double-NUL-terminated UTF-16LE path (normalized via `clean_windows_path` to strip any `\\?\` verbatim prefix) ([Microsoft Learn: DROPFILES](https://learn.microsoft.com/en-us/windows/win32/api/shlobj_core/ns-shlobj_core-dropfiles)).
  2. Pair with **`Preferred DropEffect`** (`RegisterClipboardFormatW("Preferred DropEffect")`) containing a 4-byte `DWORD` = `DROPEFFECT_COPY` (`1`) so Explorer and file targets treat the paste as a copy rather than a move ([Microsoft Learn: Shell Clipboard Formats](https://learn.microsoft.com/en-us/windows/win32/shell/clipboard-formats)).
  3. Optionally include `CF_UNICODETEXT` with the clean file path for plain-text targets.
  4. Call `OpenClipboard` -> `EmptyClipboard` -> `SetClipboardData(CF_HDROP, hdrop)` -> `SetClipboardData(cf_preferred_drop_effect, h_effect)` -> `CloseClipboard`. Per Win32 contract, once `SetClipboardData` succeeds, the system owns the `HGLOBAL` handles and the caller must **not** call `GlobalFree` ([Microsoft Learn: SetClipboardData](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setclipboarddata)).

### 4.2 OLE `DoDragDrop` for `.mp4` (`CF_HDROP` + `CF_UNICODETEXT` without `CF_DIBV5`)

- **Current state (`src-tauri/src/platform/windows/drag.rs`):**
  - `OleState::new` (`drag.rs:291–318`) validates `DragRequest`, reads the entire `png_path` into `registered_png_bytes`, and stores `bgra_pixels`.
  - `OleState::classify` (`drag.rs:322–337`) offers 4 formats: `CF_HDROP`, `CF_DIBV5`, `CF_UNICODETEXT`, and `RegisteredPng`.
  - `encode_hdrop` (`drag.rs:371–391`) already builds a compliant 20-byte `DROPFILES` header (`pFiles = 20`, `fWide = 1` at offset `16..20`, UTF-16LE path stripped of `\\?\`, double-NUL-terminated).
- **Required changes for `.mp4`:**
  1. **Offer only `CF_HDROP` and `CF_UNICODETEXT` for video entries:** Omit `CF_DIBV5` and `RegisteredPng` from `IEnumFORMATETC` and `IDataObject::QueryGetData` / `GetData` when `media_kind == Video`. Offering `CF_DIBV5` or `RegisteredPng` causes Chromium/Electron apps (Discord, Slack, Chrome, VS Code) to prefer the embedded image format over `CF_HDROP`, dropping a static frame instead of the `.mp4` file.
  2. **Avoid reading the `.mp4` into memory:** `CF_HDROP` transfers the file path only; do not read `capture.mp4` into a `Vec<u8>` in `OleState::new`. Make `bgra_pixels` / `width` / `height` optional (or split `DragPayload::Image` vs `DragPayload::File`) in `DragRequest`.
  3. **Target compatibility:**
     - **Windows Explorer:** Consumes `CF_HDROP` via `DragQueryFile` and copies/moves the `.mp4` ([Microsoft Learn: DoDragDrop](https://learn.microsoft.com/en-us/windows/win32/api/ole2/nf-ole2-dodragdrop)).
     - **Chromium / Electron (Chrome, Edge, Slack, Discord, VS Code):** Consumes `CF_HDROP` as a `File` drop in `DataTransfer.files` when no image format is advertised.
     - **Terminals / Plain-text editors:** Fall back to `CF_UNICODETEXT` (the clean Windows path without `\\?\`).
  4. **Lock lifetime:** Keep `LockOwner::Drag` acquired around `DoDragDrop` (per `drag.rs:25–28`) so `CacheSweeper` cannot evict `capture.mp4` while the drop target reads it.
