//! Port of `Engine/SceneTags.swift`: searchable visual scene tags, upstream alias table,
//! stem/singular matching, disk cache, and lightweight offline visual cue tagging.

use std::fs;
use std::path::{Path, PathBuf};

use editroom_core::MediaKind;
use editroom_media::{grab_rgba_frame, probe_media};
use serde::{Deserialize, Serialize};

use crate::media_analyzer::{data_subdir, file_cache_key};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneTag {
    pub name: String,
    pub confidence: f64,
    pub times: Vec<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SceneTags {
    pub tags: Vec<SceneTag>,
}

impl SceneTags {
    pub fn top(&self, n: usize) -> Vec<String> {
        let mut sorted = self.tags.clone();
        sorted.sort_by(|a, b| {
            b.confidence
                .partial_cmp(&a.confidence)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        sorted.into_iter().take(n).map(|t| t.name).collect()
    }

    pub fn singular(w: &str) -> String {
        if w.len() > 4 && w.ends_with("ies") {
            return format!("{}y", &w[..w.len() - 3]);
        }
        if w.len() > 4 && (w.ends_with("es") && (w.ends_with("ches") || w.ends_with("shes") || w.ends_with("xes"))) {
            return w[..w.len() - 2].to_string();
        }
        if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") {
            return w[..w.len() - 1].to_string();
        }
        w.to_string()
    }

    pub fn same_stem(a: &str, b: &str) -> bool {
        if a.len() < 5 || b.len() < 5 {
            return false;
        }
        let stem = |w: &str| -> String {
            let mut s = w.to_string();
            for end in ["ing", "ter", "ers", "er", "ed", "es", "s"] {
                if s.len() > end.len() + 3 && s.ends_with(end) {
                    s.truncate(s.len() - end.len());
                    break;
                }
            }
            if s.ends_with('e') && s.len() > 4 {
                s.pop();
            }
            s
        };
        stem(a) == stem(b)
    }

    fn aliases(tag: &str) -> &'static [&'static str] {
        match tag {
            "portal" => &["door", "doorway", "entrance", "gate"],
            "people" => &["person", "man", "woman", "guy", "girl", "friends", "crowd"],
            "adult" => &["person", "man", "woman", "guy", "girl"],
            "child" => &["kid", "kids", "boy", "girl", "baby"],
            "structure" => &["building", "architecture"],
            "housing" => &["house", "home", "building"],
            "building" => &["house"],
            "sky" => &["clouds"],
            "water body" => &["water", "lake", "sea", "ocean"],
            "swimming pool" => &["pool", "swim"],
            "automobile" => &["car", "vehicle"],
            "vehicle" => &["car"],
            "aircraft" => &["plane", "airplane", "helicopter", "vehicle"],
            "foliage" => &["plants", "leaves", "trees"],
            "food" => &["meal", "eating", "dinner", "lunch", "breakfast"],
            "drink" => &["drinks", "cocktail", "bar"],
            "sunset sunrise" => &["sunset", "sunrise", "golden hour"],
            "beach" => &["sand", "ocean", "sea"],
            "dog" => &["puppy"],
            "cat" => &["kitten"],
            "cityscape" => &["city", "skyline", "downtown", "urban"],
            "night" => &["dark", "evening", "lowlight"],
            "bright" => &["daylight", "sunny", "well-lit"],
            "colorful" => &["vibrant", "saturated", "color", "bars"],
            "monochrome" => &["bw", "grayscale", "black", "white"],
            "vertical" => &["portrait", "tall", "mobile"],
            "landscape" => &["horizontal", "widescreen"],
            "warm" => &["golden", "orange", "sunset"],
            "cool" => &["blue", "cold"],
            _ => &[],
        }
    }

    pub fn shows(&self, word: &str, typing: bool) -> bool {
        let w = Self::singular(&word.to_lowercase());
        if w.len() < 2 {
            return false;
        }
        self.tags.iter().any(|tag| {
            tag.name
                .split_whitespace()
                .chain(Self::aliases(&tag.name).iter().copied())
                .any(|p| {
                    let p_low = p.to_lowercase();
                    p_low == w
                        || Self::singular(&p_low) == w
                        || (typing && p_low.starts_with(&w))
                        || Self::same_stem(&p_low, &w)
                })
        })
    }

    pub fn matching(&self, word: &str) -> Vec<SceneTag> {
        let w = Self::singular(&word.to_lowercase());
        if w.len() < 2 {
            return Vec::new();
        }
        self.tags
            .iter()
            .filter(|tag| {
                tag.name
                    .split_whitespace()
                    .chain(Self::aliases(&tag.name).iter().copied())
                    .any(|p| {
                        let p_low = p.to_lowercase();
                        p_low == w || Self::singular(&p_low) == w || Self::same_stem(&p_low, &w)
                    })
            })
            .cloned()
            .collect()
    }
}

fn cache_file(path: &Path) -> PathBuf {
    data_subdir("SceneTags").join(format!("{}.json", file_cache_key(path)))
}

pub fn load_cached_scene_tags(path: impl AsRef<Path>) -> Option<SceneTags> {
    let bytes = fs::read(cache_file(path.as_ref())).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn save_cached_scene_tags(path: impl AsRef<Path>, tags: &SceneTags) {
    if let Ok(bytes) = serde_json::to_vec(tags) {
        let _ = fs::write(cache_file(path.as_ref()), bytes);
    }
}

/// Lightweight offline visual cue tagger (brightness, colourfulness, orientation, dominant colour,
/// filename cues) so `search_media(shows=...)` works immediately offline without large ML downloads.
pub fn analyze_scene_tags(path: impl AsRef<Path>, kind: MediaKind) -> Option<SceneTags> {
    let path = path.as_ref();
    if let Some(hit) = load_cached_scene_tags(path) {
        return Some(hit);
    }
    if kind == MediaKind::Audio {
        return None;
    }
    let probed = probe_media(path).ok()?;
    let times = if kind == MediaKind::Image || probed.duration_sec <= 1.0 {
        vec![0.0]
    } else {
        let n = 4usize;
        (0..n)
            .map(|i| (i as f64 + 0.5) * probed.duration_sec / n as f64)
            .collect()
    };

    let mut map: std::collections::HashMap<String, (f64, Vec<f64>)> =
        std::collections::HashMap::new();
    let mut add = |name: &str, conf: f64, t: f64| {
        let entry = map.entry(name.to_string()).or_insert((0.0, Vec::new()));
        if conf > entry.0 {
            entry.0 = conf;
        }
        if !entry.1.iter().any(|&x| (x - t).abs() < 0.05) {
            entry.1.push(t);
        }
    };

    if probed.height > probed.width {
        add("vertical", 0.95, 0.0);
    } else if probed.width > probed.height {
        add("landscape", 0.95, 0.0);
    }
    if kind == MediaKind::Image {
        add("photo", 0.9, 0.0);
    }

    for &t in &times {
        if let Ok((w, h, rgba)) = grab_rgba_frame(path, &probed, t, 160) {
            let count = (w * h).max(1) as f64;
            let (mut r_sum, mut g_sum, mut b_sum, mut sat_sum, mut green_px) =
                (0.0, 0.0, 0.0, 0.0, 0usize);
            for px in rgba.chunks_exact(4) {
                let r = px[0] as f64 / 255.0;
                let g = px[1] as f64 / 255.0;
                let b = px[2] as f64 / 255.0;
                r_sum += r;
                g_sum += g;
                b_sum += b;
                let mx = r.max(g).max(b);
                let mn = r.min(g).min(b);
                sat_sum += if mx > 1e-4 { (mx - mn) / mx } else { 0.0 };
                if g > 0.55 && g > r * 1.35 && g > b * 1.35 {
                    green_px += 1;
                }
            }
            let mr = r_sum / count;
            let mg = g_sum / count;
            let mb = b_sum / count;
            let luma = 0.299 * mr + 0.587 * mg + 0.114 * mb;
            let sat = sat_sum / count;

            if luma < 0.25 {
                add("night", 0.85, t);
            } else if luma > 0.62 {
                add("bright", 0.85, t);
            }
            if sat < 0.08 {
                add("monochrome", 0.88, t);
            } else if sat > 0.42 {
                add("colorful", 0.86, t);
            }
            if mr > mb + 0.12 {
                add("warm", 0.78, t);
            } else if mb > mr + 0.12 {
                add("cool", 0.78, t);
            }
            if green_px as f64 / count > 0.35 {
                add("green screen", 0.82, t);
            }
        }
    }

    let mut tags: Vec<SceneTag> = map
        .into_iter()
        .map(|(name, (confidence, times))| SceneTag {
            name,
            confidence,
            times,
        })
        .collect();
    tags.sort_by(|a, b| {
        b.confidence
            .partial_cmp(&a.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let res = SceneTags { tags };
    save_cached_scene_tags(path, &res);
    Some(res)
}
