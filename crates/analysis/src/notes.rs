//! Port of `Magic/MediaNotes.swift`: per-file notes written by AI agents via `note_media`
//! and returned on subsequent `list_media` calls, cached in `%APPDATA%\EditMW\Notes`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::media_analyzer::{data_subdir, file_cache_key};

pub const MAX_NOTE_LEN: usize = 800;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaNote {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    pub date_unix: f64,
}

fn note_file(path: &Path) -> PathBuf {
    data_subdir("Notes").join(format!("{}.json", file_cache_key(path)))
}

pub fn load_note(path: impl AsRef<Path>) -> Option<MediaNote> {
    let bytes = fs::read(note_file(path.as_ref())).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn save_note(path: impl AsRef<Path>, text: &str, by: Option<&str>) -> Option<MediaNote> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let clipped: String = trimmed.chars().take(MAX_NOTE_LEN).collect();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let note = MediaNote {
        text: clipped,
        by: by.map(str::to_string),
        date_unix: now,
    };
    if let Ok(bytes) = serde_json::to_vec_pretty(&note) {
        let _ = fs::write(note_file(path.as_ref()), bytes);
    }
    Some(note)
}
