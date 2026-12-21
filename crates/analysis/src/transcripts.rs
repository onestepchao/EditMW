//! Port of `Engine/Transcripts.swift`: word-level transcript model, sentence & pause
//! segmentation, phrase search (`says` / `snippet` / `occurrences`), disk cache,
//! offline `whisper.cpp` CLI runner (auto-detected if installed), and SRT sidecar import.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use editroom_export::write_wav_16bit_stereo;
use editroom_media::decode_audio_stereo;
use serde::{Deserialize, Serialize};

use crate::media_analyzer::{data_subdir, file_cache_key};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TranscriptWord {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub words: Vec<TranscriptWord>,
    pub language: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptSentence {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TranscriptOccurrence {
    pub start: f64,
    pub end: f64,
    pub context: String,
}

impl Transcript {
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    pub fn text(&self) -> String {
        self.words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Stretches of talking: words closer than `gap` seconds run together.
    pub fn speech(&self, gap: f64) -> Vec<(f64, f64)> {
        let mut out: Vec<(f64, f64)> = Vec::new();
        for w in &self.words {
            if let Some(last) = out.last_mut() {
                if w.start - last.1 < gap {
                    last.1 = last.1.max(w.end);
                    continue;
                }
            }
            out.push((w.start, w.end));
        }
        out
    }

    /// Sentences (or runs of talking separated by `gap` seconds).
    pub fn sentences(&self, gap: f64) -> Vec<TranscriptSentence> {
        let mut groups: Vec<(f64, f64, Vec<&str>)> = Vec::new();
        for w in &self.words {
            let prev_ends = groups
                .last()
                .and_then(|g| g.2.last())
                .map(|t| {
                    t.ends_with('.')
                        || t.ends_with('?')
                        || t.ends_with('!')
                        || t.ends_with('。')
                        || t.ends_with('？')
                        || t.ends_with('！')
                })
                .unwrap_or(true);
            if let Some(last) = groups.last_mut() {
                if !prev_ends && w.start - last.1 < gap {
                    last.1 = w.end;
                    last.2.push(&w.text);
                    continue;
                }
            }
            groups.push((w.start, w.end, vec![&w.text]));
        }
        groups
            .into_iter()
            .map(|(s, e, ws)| TranscriptSentence {
                start: s,
                end: e,
                text: ws.join(" "),
            })
            .collect()
    }

    pub fn tokens(s: &str) -> Vec<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric() && c != '\'')
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .collect()
    }

    pub fn says(&self, phrase: &str, typing: bool) -> bool {
        let want = Self::tokens(phrase);
        if want.is_empty() {
            return false;
        }
        let have = Self::tokens(&self.text());
        if have.len() < want.len() {
            return false;
        }
        for i in 0..=(have.len() - want.len()) {
            let run = &have[i..i + want.len()];
            let whole = run[..want.len() - 1]
                .iter()
                .zip(want[..want.len() - 1].iter())
                .all(|(a, b)| a == b);
            let last = if typing {
                run[want.len() - 1].starts_with(&want[want.len() - 1])
            } else {
                run[want.len() - 1] == want[want.len() - 1]
            };
            if whole && last {
                return true;
            }
        }
        false
    }

    pub fn occurrences(&self, phrase: &str) -> Vec<TranscriptOccurrence> {
        let want = Self::tokens(phrase);
        if want.is_empty() || self.words.len() < want.len() {
            return Vec::new();
        }
        let have: Vec<String> = self
            .words
            .iter()
            .map(|w| Self::tokens(&w.text).into_iter().next().unwrap_or_default())
            .collect();
        let mut out = Vec::new();
        for i in 0..=(self.words.len() - want.len()) {
            if have[i..i + want.len()] == want[..] {
                let from = i.saturating_sub(4);
                let to = (i + want.len() + 5).min(self.words.len());
                let ctx = self.words[from..to]
                    .iter()
                    .map(|w| w.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                out.push(TranscriptOccurrence {
                    start: self.words[i].start,
                    end: self.words[i + want.len() - 1].end,
                    context: ctx,
                });
            }
        }
        out
    }
}

fn cache_file(path: &Path) -> PathBuf {
    data_subdir("Transcripts").join(format!("{}.json", file_cache_key(path)))
}

pub fn load_cached_transcript(path: impl AsRef<Path>) -> Option<Transcript> {
    let bytes = fs::read(cache_file(path.as_ref())).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn save_cached_transcript(path: impl AsRef<Path>, t: &Transcript) {
    if let Ok(bytes) = serde_json::to_vec_pretty(t) {
        let _ = fs::write(cache_file(path.as_ref()), bytes);
    }
}

/// Discovers an installed `whisper-cli.exe` / `whisper.exe` binary and a `.bin` GGML model.
pub fn find_whisper_runtime() -> Option<(PathBuf, PathBuf)> {
    let model_dirs = [
        data_subdir("Models"),
        dirs::home_dir()
            .unwrap_or_default()
            .join(".cache")
            .join("whisper"),
    ];
    let mut model = None;
    for dir in &model_dirs {
        if let Ok(entries) = fs::read_dir(dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.extension().and_then(|s| s.to_str()) == Some("bin")
                    && p.file_name()
                        .and_then(|s| s.to_str())
                        .is_some_and(|n| n.to_lowercase().contains("ggml"))
                {
                    model = Some(p);
                    break;
                }
            }
        }
        if model.is_some() {
            break;
        }
    }
    let model = model?;

    let mut bins = vec![
        data_subdir("Models").join("whisper-cli.exe"),
        data_subdir("Models").join("whisper.exe"),
    ];
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            bins.push(dir.join("whisper-cli.exe"));
            bins.push(dir.join("whisper.exe"));
        }
    }
    let bin = bins.into_iter().find(|p| p.is_file())?;
    Some((bin, model))
}

/// Parses an `.srt` file into approximate word-level timings (used by `whisper-cli` output or sidecar `.srt`).
pub fn parse_srt_to_transcript(srt: &str, language: &str) -> Transcript {
    let parse_ts = |s: &str| -> Option<f64> {
        let s = s.trim().replace(',', ".");
        let parts: Vec<&str> = s.split(':').collect();
        if parts.len() != 3 {
            return None;
        }
        let h: f64 = parts[0].parse().ok()?;
        let m: f64 = parts[1].parse().ok()?;
        let sec: f64 = parts[2].parse().ok()?;
        Some(h * 3600.0 + m * 60.0 + sec)
    };

    let mut words = Vec::new();
    for block in srt.replace("\r\n", "\n").split("\n\n") {
        let lines: Vec<&str> = block.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let Some(ts_idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let mut ts_parts = lines[ts_idx].split("-->");
        let (Some(s0), Some(s1)) = (ts_parts.next().and_then(parse_ts), ts_parts.next().and_then(parse_ts)) else {
            continue;
        };
        let body = lines[ts_idx + 1..].join(" ");
        let raw_words: Vec<&str> = body.split_whitespace().collect();
        if raw_words.is_empty() {
            continue;
        }
        let span = (s1 - s0).max(0.05);
        let step = span / raw_words.len() as f64;
        for (i, w) in raw_words.iter().enumerate() {
            words.push(TranscriptWord {
                start: s0 + i as f64 * step,
                end: s0 + (i + 1) as f64 * step,
                text: (*w).to_string(),
            });
        }
    }
    Transcript {
        words,
        language: language.to_string(),
    }
}

/// Returns a cached transcript, loads an adjacent `.srt` if present, or runs offline `whisper-cli`
/// if installed. Returns `Ok(None)` when no speech recognition engine/model is installed yet.
pub fn transcribe_file(path: impl AsRef<Path>, language: Option<&str>) -> Result<Option<Transcript>, String> {
    let path = path.as_ref();
    if let Some(hit) = load_cached_transcript(path) {
        return Ok(Some(hit));
    }

    // Check for sidecar `.srt` beside the media file
    let sidecar_srt = path.with_extension("srt");
    if sidecar_srt.is_file() {
        if let Ok(text) = fs::read_to_string(&sidecar_srt) {
            let t = parse_srt_to_transcript(&text, language.unwrap_or("auto"));
            save_cached_transcript(path, &t);
            return Ok(Some(t));
        }
    }

    let Some((whisper_bin, model_path)) = find_whisper_runtime() else {
        return Ok(None);
    };

    // Convert audio to a temporary 16 kHz / 48 kHz WAV for whisper-cli
    let decoded = decode_audio_stereo(path, 16_000)?;
    let tmp_base = std::env::temp_dir().join(format!("editmw-whisper-{}", uuid::Uuid::new_v4()));
    let tmp_wav = tmp_base.with_extension("wav");
    write_wav_16bit_stereo(&tmp_wav, &decoded.samples, 16_000)?;

    let mut cmd = Command::new(&whisper_bin);
    cmd.arg("-m")
        .arg(&model_path)
        .arg("-f")
        .arg(&tmp_wav)
        .arg("-osrt")
        .arg("-of")
        .arg(&tmp_base);
    if let Some(lang) = language.filter(|l| !l.is_empty() && *l != "auto") {
        cmd.arg("-l").arg(lang);
    }
    let output = cmd
        .output()
        .map_err(|e| format!("failed to spawn whisper-cli: {e}"))?;
    let _ = fs::remove_file(&tmp_wav);

    let out_srt = tmp_base.with_extension("srt");
    if !output.status.success() || !out_srt.is_file() {
        let _ = fs::remove_file(&out_srt);
        return Err(format!(
            "whisper-cli failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let srt_text = fs::read_to_string(&out_srt).unwrap_or_default();
    let _ = fs::remove_file(&out_srt);

    let transcript = parse_srt_to_transcript(&srt_text, language.unwrap_or("auto"));
    save_cached_transcript(path, &transcript);
    Ok(Some(transcript))
}
