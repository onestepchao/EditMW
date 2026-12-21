//! Offline media analysis, beat detection, transcripts, visual scene tags,
//! AI media notes, and Voice Isolation stem rendering.

pub mod audio_enhancer;
pub mod fft;
pub mod media_analyzer;
pub mod notes;
pub mod scene_tags;
pub mod transcripts;

pub use audio_enhancer::{ensure_voice_stems, isolate_voice_buffer, EnhancedStems};
pub use media_analyzer::{
    analyze_clip, analyze_music, data_subdir, detect_beats, file_cache_key, ClipAnalysis,
    ClipSample, MusicAnalysis,
};
pub use notes::{load_note, save_note, MediaNote};
pub use scene_tags::{
    analyze_scene_tags, load_cached_scene_tags, save_cached_scene_tags, SceneTag, SceneTags,
};
pub use transcripts::{
    find_whisper_runtime, load_cached_transcript, parse_srt_to_transcript, save_cached_transcript,
    transcribe_file, Transcript, TranscriptOccurrence, TranscriptSentence, TranscriptWord,
};

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_core::MediaKind;
    use std::f32::consts::TAU;
    use std::path::PathBuf;

    #[test]
    fn beat_detector_locks_onto_120_bpm_click_track() {
        let rate = 22_050.0f64;
        let dur_sec = 10.0;
        let len = (rate * dur_sec) as usize;
        let mut mono = vec![0.0f32; len];

        // Synthesize a 120 BPM (0.5 s period) kick + click track with strong downbeat every 4 beats
        let period_samples = (rate * 0.5) as usize;
        let mut beat_idx = 0usize;
        let mut pos = (rate * 0.25) as usize;
        while pos + 2000 < len {
            let accent = if beat_idx % 4 == 0 { 1.0f32 } else { 0.65f32 };
            for i in 0..1800 {
                let t = i as f32 / rate as f32;
                let env = (-t * 28.0).exp();
                let freq = 110.0 * (-t * 10.0).exp() + 55.0;
                mono[pos + i] += accent * env * (TAU * freq * t).sin();
            }
            pos += period_samples;
            beat_idx += 1;
        }

        let m = detect_beats(&mono, rate).expect("120 BPM music analysis");
        println!(
            "Detected BPM = {:.2}, beats = {}, bar_phase = {}",
            m.bpm,
            m.beats.len(),
            m.bar_phase
        );
        assert!(
            (m.bpm - 120.0).abs() <= 2.0,
            "expected ~120 BPM, got {:.2}",
            m.bpm
        );
        assert!(m.beats.len() >= 15);
    }

    #[test]
    fn transcript_scene_tags_notes_and_voice_isolation_work() {
        // 1) Transcript sentences, pauses, and occurrence search
        let srt = "1\n00:00:01,000 --> 00:00:02,500\nHello world from EditMW.\n\n2\n00:00:04,000 --> 00:00:05,200\nCutting video fast!\n";
        let tr = parse_srt_to_transcript(srt, "en");
        assert_eq!(tr.sentences(0.8).len(), 2);
        assert!(tr.says("hello world", false));
        assert!(tr.says("cut", true));
        let hits = tr.occurrences("from editmw");
        assert_eq!(hits.len(), 1);
        assert!(hits[0].start >= 1.0 && hits[0].end <= 2.6);

        // 2) SceneTags alias + stem matching
        let tags = SceneTags {
            tags: vec![
                SceneTag { name: "swimming pool".into(), confidence: 0.9, times: vec![1.0] },
                SceneTag { name: "laughing".into(), confidence: 0.85, times: vec![2.5] },
            ],
        };
        assert!(tags.shows("pool", false));
        assert!(tags.shows("laughter", false));
        assert_eq!(tags.matching("swim").len(), 1);

        // 3) Voice isolation preserves speech-band 500 Hz tone while attenuating 40 Hz rumble
        let sr = 48_000u32;
        let frames = sr as usize; // 1.0s
        let mut stereo = vec![0.0f32; frames * 2];
        for i in 0..frames {
            let t = i as f32 / sr as f32;
            let rumble = 0.25 * (TAU * 40.0 * t).sin();
            let speech = if (0.3..=0.7).contains(&t) {
                0.35 * (TAU * 500.0 * t).sin()
            } else {
                0.0
            };
            let s = rumble + speech;
            stereo[i * 2] = s;
            stereo[i * 2 + 1] = s;
        }
        let (voice, rest) = isolate_voice_buffer(&stereo, sr);
        assert_eq!(voice.len(), stereo.len());
        assert_eq!(rest.len(), stereo.len());
        let rms = |buf: &[f32], a: usize, b: usize| -> f32 {
            let slice = &buf[a * 2..b * 2];
            (slice.iter().map(|&v| v * v).sum::<f32>() / slice.len().max(1) as f32).sqrt()
        };
        let voice_quiet = rms(&voice, 4800, 12000);
        let voice_active = rms(&voice, 18000, 30000);
        println!("Voice isolation: rumble-only RMS={voice_quiet:.4}, speech RMS={voice_active:.4}");
        assert!(
            voice_active > voice_quiet * 3.0,
            "voice stem should suppress 40 Hz rumble while keeping 500 Hz speech"
        );

        // 4) Real clip analysis + scene tags + media notes roundtrip on test media if available
        let clip = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/media/sdr_h264_1080p30.mov");
        if clip.exists() {
            let ca = analyze_clip(&clip, MediaKind::Video).expect("analyze SDR clip");
            assert!(!ca.samples.is_empty());
            let st = analyze_scene_tags(&clip, MediaKind::Video).expect("scene tags");
            assert!(st.shows("landscape", false));
            assert!(st.shows("colorful", false));
            let saved = save_note(&clip, "Test colour bars 0-4s", Some("Codex")).unwrap();
            let loaded = load_note(&clip).unwrap();
            assert_eq!(saved.text, loaded.text);
        }
    }
}
