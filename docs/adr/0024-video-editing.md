# ADR-0024: Editing recordings: cuts, timed annotations and re-rendered export

## Status

Accepted. Extends [ADR-0009](0009-revision-metadata.md),
[ADR-0012](0012-quick-capture-and-editable-sources.md) and
[ADR-0015](0015-annotation-rendering-and-tools.md) to recordings. Amends
[ADR-0013](0013-video-region-recording.md): video cards now offer Edit.

## Context

A recording could only be played, copied or saved. People need to remove
stretches of it and point at things for part of it, with the tools they already
use on screenshots. Screenshot edits keep an immutable source, store the scene
beside it, and publish a new card; a second model for video would split the
tools, the shortcuts and the export rules.

## Decision

### Scene

- A video edit is a revision scene with two additions. `RevisionMetadata.video`
  holds contiguous clips covering the whole source, each kept or removed.
  `Annotation.span` holds when an annotation is on screen; no span means the
  whole video.
- All times are source milliseconds. Cutting earlier footage therefore never
  moves an annotation off the footage it describes. Ends are exclusive, and the
  final frame counts as the last millisecond. `video_edit.rs` and
  `src/lib/video/timeline.ts` implement the same rule.
- Clips cannot be reordered, and other media cannot be imported.

### Source and cache

- An exported card keeps its original footage as `source.mp4` beside the
  rendered `capture.mp4`, so it can be re-edited after the first card is
  dismissed. The source is hard-linked when the volume allows it and copied
  otherwise. Neither file is ever rewritten.
- `source.mp4` is used only while `revision.json` is readable. Otherwise the
  rendered video opens as a new source with the `flat_fallback` status, as a
  screenshot does.
- `size_bytes` sums every known asset, for new and reloaded entries alike.

### Export

- `VideoExportOrchestrator` owns the ordered workflow: check the editor lock
  and the edit, claim the session, render to `<cache_root>/recordings/<uuid>/`,
  then commit a card, copy its file, or save to a chosen path. The staging
  directory is removed on every path. An export is accepted, which clears any
  earlier cancellation, before it is queued, so a cancel is never overwritten.
- A committed export ends the editing session. A saved file, cancellation or
  failure returns the session from `RevisionCommitting` to `Reopening`, so the
  edit stays open. The editor cannot be closed underneath a render.
- An edit that does not match the source duration is refused. It is never
  replaced by an uncut render.
- `PixelGrabPlatform::render_video` decodes each kept frame with a Media
  Foundation source reader and writes it through the recording encoder. Frames
  with an annotation on screen go through `flatten_annotations`; other frames
  keep their decoded samples. `platform/yuv.rs` derives both colour conversions
  from one set of luma weights so they stay inverses.
- Exports are always BT.709. `VideoRenderRequest::source_matrix` names the
  matrix of the footage, read from the cache manifest
  ([ADR-0013](0013-video-region-recording.md)). Every kept frame of BT.601
  footage is decoded with that matrix and re-encoded as BT.709, annotated or
  not. The new card records that its `source.mp4` is still BT.601. The manifest
  is used rather than the stream's own tags, because old streams have none and
  a decoder may report a default.

### Editor

- `RevisionEditor` gains a timeline when the scene has a video. The stage draws
  the `<video>` element and shows, selects and hits only annotations visible at
  the playhead. Selection survives scrubbing so timing can be set from another
  moment, but Delete, nudge, duplicate, reorder, restyle and Select all act only
  on what is shown. Drawing pauses playback.
- A new annotation runs from the playhead to the end. `[` and `]` start or end
  the selected annotation, or the last one drawn, at the playhead.
- Playback skips removed clips. Seeking into one while paused shows the footage
  with a label, so a cut can be checked and restored.
- Cuts and spans share the annotation undo history. One drag is one step.
- The editor's selection is a reactive set, because the timeline must follow
  selection changes that touch nothing else.
- The content policy gains `media-src` for the asset protocol.

## Consequences

- Every export re-encodes the kept footage, so it takes time and loses a little
  quality. Re-editing starts from the original footage, so loss does not build
  up over successive edits.
- Export length follows the source, and a large recording with a full-frame
  annotation is the slowest case.
- CI covers the workflow with the synthetic renderer and the colour conversions
  directly. The Media Foundation encoder and renderer have ignored round-trip
  tests over generated frames, which the Windows CI job runs explicitly.

## Alternatives

- Cutting at key frames without re-encoding is faster, but cuts would land away
  from the chosen time and annotations still need rendering.
- Times relative to the edited output would shift every annotation on each cut.
- Rendering in the WebView would tie export to a visible window and bypass the
  shared flatten pipeline.
