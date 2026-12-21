//! Project model, edit operations, undo, `.room` read/write, and workspace state
//! (ported from `Editroom/Model/*`).
//!
//! All `.room` JSON field names and Swift `JSONEncoder` wire conventions (uppercase UUIDs,
//! Base64 bookmarks, Apple Reference Date timestamps, and alternating-array `captionFixes`)
//! match macOS Editroom 1.3.12 so projects open losslessly on both platforms.

pub mod captions;
pub mod color_grade;
pub mod editor;
pub mod equalizer;
pub mod ops;
pub mod project;
pub mod serde_swift;
pub mod speed_ramp;
pub mod zoom_move;

pub use captions::{CaptionAlign, CaptionBlock, CaptionFix, CaptionStyle, CaptionTrack, CaptionWord};
pub use color_grade::{ColorGrade, WheelPoint, BUILT_IN_LOOK_NAMES};
pub use editor::{
    standard_fps, ClipSection, Clipboard, DragPayload, EditorState, InspectorCopy, TabSummary,
    TransformAxis, WorkspaceState, STANDARD_FRAME_RATES,
};
pub use equalizer::{Equalizer, EqualizerBand, EqualizerPreset, EqualizerSpan};
pub use project::{
    db_to_linear, format_db, relative_slash_path, AudioCrossfade, BlendMode, ChromaKey, Clip,
    ClipBlend, ClipKind, ClipMask, FadeCurve, FilmGrain, HueRange, HueSaturation, HueShift,
    LevelsAdjust, MagicHistoryEntry, Marker, MarkerTint, MediaAsset, MediaFolder, MediaKind,
    Project, ReverseSource, Rgba, SavedDocument, TextOutline, TextShadow, TextStyle, Timecode,
    Track, TrackKind, TrackToken, Transition, TransitionEdge, TransitionKind, TransitionPlan,
    VoiceIsolation,
};
pub use speed_ramp::SpeedRamp;
pub use zoom_move::{AxisMove, ClipTransform, ZoomMode, ZoomMove};

/// File extensions an Editroom project can have (`room`, and `cutplay` from before the rename).
pub const PROJECT_EXTENSIONS: &[&str] = &["room", "cutplay"];

/// The Mac release this port follows.
pub const UPSTREAM_VERSION: &str = "1.3.12";

pub fn is_project_file(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| PROJECT_EXTENSIONS.iter().any(|&p| p.eq_ignore_ascii_case(ext)))
}
