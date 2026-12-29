use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::annotation::Annotation;
use crate::cache::ShelfId;
use crate::coordinate::PhysicalSize;
use crate::ipc::CommitOutcome;
use crate::recording::HNS_PER_SECOND;
use crate::revision::RevisionMetadata;
use crate::{PlatformError, PlatformErrorKind, PlatformResult};

const HNS_PER_MS: i64 = HNS_PER_SECOND / 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeSpan {
    pub start_ms: u64,
    pub end_ms: u64,
}

impl TimeSpan {
    pub fn new(start_ms: u64, end_ms: u64) -> Self {
        Self { start_ms, end_ms }
    }

    pub fn contains(&self, time_ms: u64) -> bool {
        (self.start_ms..self.end_ms).contains(&time_ms)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoClip {
    pub start_ms: u64,
    pub end_ms: u64,
    #[serde(default)]
    pub removed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoEdit {
    pub duration_ms: u64,
    pub clips: Vec<VideoClip>,
}

impl VideoEdit {
    pub fn whole(duration_ms: u64) -> Self {
        Self {
            duration_ms,
            clips: vec![VideoClip {
                start_ms: 0,
                end_ms: duration_ms,
                removed: false,
            }],
        }
    }

    pub fn is_valid(&self) -> bool {
        let mut cursor = 0;
        for clip in &self.clips {
            if clip.start_ms != cursor || clip.end_ms <= clip.start_ms {
                return false;
            }
            cursor = clip.end_ms;
        }
        cursor == self.duration_ms && self.kept_duration_ms() > 0
    }

    pub fn kept_duration_ms(&self) -> u64 {
        self.kept().map(|clip| clip.end_ms - clip.start_ms).sum()
    }

    pub fn kept_end_ms(&self) -> u64 {
        self.kept().last().map_or(0, |clip| clip.end_ms)
    }

    pub fn clamp_ms(&self, source_hns: i64) -> u64 {
        ((source_hns.max(0) / HNS_PER_MS) as u64).min(self.duration_ms.saturating_sub(1))
    }

    pub fn output_hns(&self, source_hns: i64) -> Option<i64> {
        let time_ms = self.clamp_ms(source_hns);
        let mut kept_before_ms = 0;
        for clip in &self.clips {
            if (clip.start_ms..clip.end_ms).contains(&time_ms) {
                let into_clip = source_hns.max(0) - clip.start_ms as i64 * HNS_PER_MS;
                return (!clip.removed).then_some(kept_before_ms as i64 * HNS_PER_MS + into_clip);
            }
            if !clip.removed {
                kept_before_ms += clip.end_ms - clip.start_ms;
            }
        }
        None
    }

    fn kept(&self) -> impl Iterator<Item = &VideoClip> {
        self.clips.iter().filter(|clip| !clip.removed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoRevisionSource {
    pub media_path: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoMatrix {
    Bt601,
    Bt709,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VideoRenderRequest {
    pub source_path: PathBuf,
    pub source_matrix: VideoMatrix,
    pub output_path: PathBuf,
    pub thumbnail_path: PathBuf,
    pub size: PhysicalSize,
    pub frame_rate: u32,
    pub edit: VideoEdit,
    pub annotations: Vec<Annotation>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlannedFrame {
    pub output_hns: i64,
    pub annotations: Vec<Annotation>,
}

impl VideoRenderRequest {
    pub fn plan_frame(&self, source_hns: i64) -> Option<PlannedFrame> {
        let output_hns = self.edit.output_hns(source_hns)?;
        let time_ms = self.edit.clamp_ms(source_hns);
        Some(PlannedFrame {
            output_hns,
            annotations: self
                .annotations
                .iter()
                .filter(|annotation| annotation.visible_at(time_ms))
                .cloned()
                .collect(),
        })
    }

    pub fn is_finished_at(&self, source_hns: i64) -> bool {
        self.edit.clamp_ms(source_hns) >= self.edit.kept_end_ms()
    }

    pub fn percent_at(&self, source_hns: i64) -> u8 {
        let end = self.edit.kept_end_ms().max(1);
        (self.edit.clamp_ms(source_hns).min(end) * 100 / end) as u8
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoExportDestination {
    Shelf,
    Clipboard,
    File,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportVideoIntent {
    pub shelf_id: ShelfId,
    pub revision: RevisionMetadata,
    pub destination: VideoExportDestination,
}

impl ExportVideoIntent {
    pub fn edit_of(&self, source_duration_ms: u64) -> PlatformResult<VideoEdit> {
        self.revision
            .video
            .clone()
            .filter(|edit| edit.duration_ms == source_duration_ms && edit.is_valid())
            .ok_or_else(|| {
                PlatformError::new(PlatformErrorKind::InvalidPayload, "video_edit_invalid")
            })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ExportVideoResult {
    Committed { outcome: CommitOutcome },
    Saved { path: String },
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoExportProgress {
    pub shelf_id: ShelfId,
    pub percent: u8,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotation::{AnnotationColor, AnnotationId, AnnotationStroke};
    use crate::coordinate::PhysicalPoint;

    fn clip(start_ms: u64, end_ms: u64, removed: bool) -> VideoClip {
        VideoClip {
            start_ms,
            end_ms,
            removed,
        }
    }

    fn middle_cut() -> VideoEdit {
        VideoEdit {
            duration_ms: 25_000,
            clips: vec![
                clip(0, 10_000, false),
                clip(10_000, 15_000, true),
                clip(15_000, 25_000, false),
            ],
        }
    }

    fn arrow(id: u64, span: Option<TimeSpan>) -> Annotation {
        let mut annotation = Annotation::arrow(
            AnnotationId(id),
            PhysicalPoint::new(0, 0),
            PhysicalPoint::new(20, 20),
            AnnotationColor::Red,
            AnnotationStroke::Medium,
            0,
        );
        annotation.span = span;
        annotation
    }

    fn at(seconds: i64) -> i64 {
        seconds * HNS_PER_SECOND
    }

    #[test]
    fn cutting_the_middle_joins_the_kept_ends() {
        let edit = middle_cut();
        assert!(edit.is_valid());
        assert_eq!(edit.kept_duration_ms(), 20_000);
        assert_eq!(edit.output_hns(at(9)), Some(at(9)));
        assert_eq!(edit.output_hns(at(10)), None);
        assert_eq!(edit.output_hns(at(15) - 1), None);
        assert_eq!(edit.output_hns(at(15)), Some(at(10)));
        assert_eq!(edit.output_hns(at(24)), Some(at(19)));
    }

    #[test]
    fn a_final_frame_past_the_recorded_duration_follows_the_last_clip() {
        assert_eq!(
            middle_cut().output_hns(at(25) + 10),
            Some(at(20) + 10),
            "container timestamps may round past the recorded duration"
        );
        let trimmed = VideoEdit {
            duration_ms: 2_000,
            clips: vec![clip(0, 1_000, false), clip(1_000, 2_000, true)],
        };
        assert_eq!(trimmed.output_hns(at(3)), None);
    }

    #[test]
    fn timed_annotations_keep_their_footage_when_earlier_material_is_cut() {
        let request = VideoRenderRequest {
            source_path: PathBuf::new(),
            source_matrix: VideoMatrix::Bt709,
            output_path: PathBuf::new(),
            thumbnail_path: PathBuf::new(),
            size: PhysicalSize::new(64, 64),
            frame_rate: 30,
            edit: middle_cut(),
            annotations: vec![
                arrow(1, Some(TimeSpan::new(5_000, 8_000))),
                arrow(2, Some(TimeSpan::new(16_000, 18_000))),
                arrow(3, None),
            ],
        };
        let ids = |seconds: i64| {
            request
                .plan_frame(at(seconds))
                .map(|frame| frame.annotations.iter().map(|a| a.id.0).collect::<Vec<_>>())
        };
        assert_eq!(ids(4), Some(vec![3]));
        assert_eq!(ids(5), Some(vec![1, 3]));
        assert_eq!(ids(8), Some(vec![3]));
        assert_eq!(ids(12), None);
        assert_eq!(ids(16), Some(vec![2, 3]));
        assert_eq!(request.plan_frame(at(16)).unwrap().output_hns, at(11));
    }

    #[test]
    fn rendering_stops_after_the_last_kept_clip() {
        let mut edit = middle_cut();
        edit.clips[2].removed = true;
        let request = VideoRenderRequest {
            source_path: PathBuf::new(),
            source_matrix: VideoMatrix::Bt709,
            output_path: PathBuf::new(),
            thumbnail_path: PathBuf::new(),
            size: PhysicalSize::new(64, 64),
            frame_rate: 30,
            edit,
            annotations: Vec::new(),
        };
        assert!(!request.is_finished_at(at(9)));
        assert!(request.is_finished_at(at(10)));
        assert_eq!(request.percent_at(at(5)), 50);
        assert_eq!(request.percent_at(at(30)), 100);
    }

    #[test]
    fn edits_with_gaps_overlaps_or_nothing_left_are_invalid() {
        let edit = |clips| VideoEdit {
            duration_ms: 1_000,
            clips,
        };
        assert!(VideoEdit::whole(1_000).is_valid());
        for clips in [
            vec![],
            vec![clip(0, 1_000, true)],
            vec![clip(0, 900, false)],
            vec![clip(0, 400, false), clip(500, 1_000, false)],
            vec![clip(0, 600, false), clip(500, 1_000, false)],
            vec![clip(0, 0, false), clip(0, 1_000, false)],
        ] {
            assert!(!edit(clips.clone()).is_valid(), "{clips:?}");
        }
        assert!(!VideoEdit::whole(0).is_valid());
    }
}
