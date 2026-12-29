use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use pixelgrab_contracts::{
    CacheEntry, ExportVideoIntent, PlatformError, PlatformErrorKind, PlatformResult,
    VideoExportDestination, VideoRenderRequest, VIDEO_FRAME_RATE,
};
use uuid::Uuid;

use crate::cache::{Cache, CacheVideoCommitRequest, VideoFootage};
use crate::platform::PixelGrabPlatform;
use crate::session::state::SessionOrchestrator;
use crate::session::SessionState;
use crate::shelf::delivery::save_delivery_file;

#[derive(Debug, Clone, PartialEq)]
pub enum VideoExport {
    Committed(Box<CacheEntry>),
    Saved(PathBuf),
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct VideoExportOrchestrator {
    platform: Arc<dyn PixelGrabPlatform>,
    cache: Arc<Cache>,
    session: Arc<SessionOrchestrator>,
    cancelled: Arc<Mutex<bool>>,
}

pub struct AcceptedExport {
    intent: ExportVideoIntent,
    source_entry: CacheEntry,
    request: VideoRenderRequest,
    staging_dir: PathBuf,
}

impl VideoExportOrchestrator {
    pub fn new(
        platform: Arc<dyn PixelGrabPlatform>,
        cache: Arc<Cache>,
        session: Arc<SessionOrchestrator>,
    ) -> Self {
        Self {
            platform,
            cache,
            session,
            cancelled: Arc::new(Mutex::new(false)),
        }
    }

    pub fn cancel(&self) {
        *self.cancelled.lock() = true;
    }

    pub fn recover_after_panic(&self) {
        if self.session.current_state() == SessionState::RevisionCommitting {
            self.resume_editor();
        }
    }

    pub fn accept(&self, intent: ExportVideoIntent) -> PlatformResult<AcceptedExport> {
        if !self.cache.has_editor_lock(&intent.shelf_id) {
            return Err(invalid("revision_no_active_session"));
        }
        let entry = self
            .cache
            .entry(&intent.shelf_id)
            .ok_or_else(|| invalid("revision_source_unavailable"))?;
        let source = self
            .cache
            .video_revision_source(&intent.shelf_id)
            .ok_or_else(|| invalid("revision_source_is_not_a_video"))?;
        let footage = self
            .cache
            .video_footage(&intent.shelf_id)
            .ok_or_else(|| invalid("revision_source_unavailable"))?;
        let edit = intent.edit_of(source.duration_ms)?;
        let staging_dir = self
            .cache
            .cache_root()
            .ok_or_else(|| {
                PlatformError::new(PlatformErrorKind::Io, "cache root is not configured")
            })?
            .join("recordings")
            .join(Uuid::new_v4().to_string());
        let request = VideoRenderRequest {
            source_path: footage.path,
            source_matrix: footage.matrix,
            output_path: staging_dir.join("capture.mp4"),
            thumbnail_path: staging_dir.join("thumb.png"),
            size: entry.size,
            frame_rate: VIDEO_FRAME_RATE,
            edit,
            annotations: intent.revision.annotations.clone(),
        };

        let mut cancelled = self.cancelled.lock();
        self.session.request_revision_commit()?;
        *cancelled = false;
        Ok(AcceptedExport {
            intent,
            source_entry: entry,
            request,
            staging_dir,
        })
    }

    pub fn run(
        &self,
        accepted: AcceptedExport,
        save_target: Option<&Path>,
        on_progress: &mut dyn FnMut(u8),
    ) -> PlatformResult<VideoExport> {
        let AcceptedExport {
            intent,
            source_entry,
            request,
            staging_dir,
        } = accepted;
        let staging = StagingDir(staging_dir);
        let result = std::fs::create_dir_all(&staging.0)
            .map_err(|_| PlatformError::new(PlatformErrorKind::Io, "video_export_staging_failed"))
            .and_then(|()| self.render(&request, on_progress))
            .and_then(|rendered| {
                if rendered {
                    self.deliver(&intent, &source_entry, &request, save_target)
                } else {
                    Ok(VideoExport::Cancelled)
                }
            });
        if matches!(result, Ok(VideoExport::Committed(_))) {
            self.cache.release_editor_lock(&intent.shelf_id);
            if let Err(err) = self.session.finish_revision() {
                log::warn!("video export: session did not finish ({:?})", err.kind);
            }
        } else {
            self.resume_editor();
        }
        result
    }

    fn render(
        &self,
        request: &VideoRenderRequest,
        on_progress: &mut dyn FnMut(u8),
    ) -> PlatformResult<bool> {
        let mut reported = None;
        let result = self.platform.render_video(request, &mut |percent| {
            if *self.cancelled.lock() {
                return ControlFlow::Break(());
            }
            if reported != Some(percent) {
                reported = Some(percent);
                on_progress(percent);
            }
            ControlFlow::Continue(())
        })?;
        Ok(result.is_some())
    }

    fn deliver(
        &self,
        intent: &ExportVideoIntent,
        source_entry: &CacheEntry,
        rendered: &VideoRenderRequest,
        save_target: Option<&Path>,
    ) -> PlatformResult<VideoExport> {
        if intent.destination == VideoExportDestination::File {
            let target = save_target.ok_or_else(|| invalid("save_as_invalid_target"))?;
            save_delivery_file(&rendered.output_path, target)?;
            return Ok(VideoExport::Saved(target.to_path_buf()));
        }
        let entry = self
            .cache
            .commit_video_editable(
                CacheVideoCommitRequest {
                    bounds: source_entry.bounds,
                    size: rendered.size,
                    mp4_path: rendered.output_path.clone(),
                    thumbnail_path: rendered.thumbnail_path.clone(),
                    duration_ms: rendered.edit.kept_duration_ms(),
                    metadata: intent.revision.metadata.clone(),
                    monitor_id: source_entry.monitor_id.clone(),
                },
                &VideoFootage {
                    path: rendered.source_path.clone(),
                    matrix: rendered.source_matrix,
                },
                intent.revision.clone(),
            )?
            .entry;
        if intent.destination == VideoExportDestination::Clipboard {
            let published = entry
                .delivery_file()
                .and_then(|file| self.platform.publish_file_clipboard(Path::new(&file.path)));
            if let Err(err) = published {
                let _ = self.cache.dismiss(&entry.shelf_id);
                return Err(err);
            }
        }
        Ok(VideoExport::Committed(Box::new(entry)))
    }

    fn resume_editor(&self) {
        if let Err(err) = self.session.resume_revision() {
            log::warn!("video export: editor did not resume ({:?})", err.kind);
        }
    }
}

struct StagingDir(PathBuf);

impl Drop for StagingDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn invalid(diagnostic: &str) -> PlatformError {
    PlatformError::new(PlatformErrorKind::InvalidPayload, diagnostic)
}
