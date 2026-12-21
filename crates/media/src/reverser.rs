//! Port of `Engine/Reverser.swift`: instant reversed playback via mirrored source timestamps
//! for video, and sample-exact reversed stereo PCM buffer for audio.

use std::sync::Arc;

use crate::decoder::DecodedAudio;

/// Maps a reversed clip's source time `s` onto the original file's timeline (`length - s`).
pub fn mirrored_source_time(file_duration: f64, source_time: f64, fps: f64) -> f64 {
    let frame = 1.0 / fps.max(1.0);
    (file_duration - source_time - frame * 0.5).clamp(0.0, (file_duration - 1e-4).max(0.0))
}

/// Reverses interleaved stereo `[L, R, L, R, ...]` samples frame-by-frame so L stays L and R stays R.
pub fn reverse_audio_stereo(audio: &DecodedAudio) -> DecodedAudio {
    let frames = audio.frames();
    let mut rev = Vec::with_capacity(frames * 2);
    for f in (0..frames).rev() {
        rev.push(audio.samples[f * 2]);
        rev.push(audio.samples[f * 2 + 1]);
    }
    DecodedAudio {
        sample_rate: audio.sample_rate,
        samples: Arc::new(rev),
    }
}
