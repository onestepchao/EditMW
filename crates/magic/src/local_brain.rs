//! Port of `Magic/LocalBrain.swift`: offline deterministic natural-language rule parser
//! that turns a user's Magic prompt (English or Chinese) into a structured `LocalRecipe`.

use editroom_core::MediaAsset;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Pace {
    #[default]
    Unchanged,
    Calm,
    Fast,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MusicAction {
    #[default]
    Unchanged,
    Off,
    Add,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FrameShape {
    #[default]
    Unchanged,
    Vertical,
    Horizontal,
    Square,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LocalRecipe {
    pub seconds: Option<f64>,
    pub pace: Pace,
    /// Built-in look name, or `"none"` to remove looks, or `None` to leave colour alone.
    pub look: Option<String>,
    pub music: MusicAction,
    pub frame: FrameShape,
    pub speed: Option<f64>,
    pub shots: Option<usize>,
    pub every: bool,
    pub whole_library: bool,
    pub title: Option<String>,
    pub title_at_end: bool,
    pub level_audio: bool,
    pub keep_only: Vec<Uuid>,
    pub take_out: Vec<Uuid>,
    pub is_general_improve: bool,
}

impl LocalRecipe {
    pub fn is_empty(&self) -> bool {
        self.seconds.is_none()
            && self.pace == Pace::Unchanged
            && self.look.is_none()
            && self.music == MusicAction::Unchanged
            && self.frame == FrameShape::Unchanged
            && self.speed.is_none()
            && self.shots.is_none()
            && !self.every
            && !self.whole_library
            && self.title.is_none()
            && !self.level_audio
            && self.keep_only.is_empty()
            && self.take_out.is_empty()
    }

    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(s) = self.seconds {
            parts.push(format!("{}s", s.round() as i64));
        }
        match self.pace {
            Pace::Fast => parts.push("fast".into()),
            Pace::Calm => parts.push("calm".into()),
            Pace::Unchanged => {}
        }
        if let Some(lk) = &self.look {
            parts.push(if lk == "none" { "no look".into() } else { lk.clone() });
        }
        match self.music {
            MusicAction::Off => parts.push("no music".into()),
            MusicAction::Add => parts.push("music added".into()),
            MusicAction::Unchanged => {}
        }
        match self.frame {
            FrameShape::Vertical => parts.push("vertical 9:16".into()),
            FrameShape::Horizontal => parts.push("horizontal 16:9".into()),
            FrameShape::Square => parts.push("square 1:1".into()),
            FrameShape::Unchanged => {}
        }
        if let Some(sp) = self.speed {
            parts.push(format!("speed ×{sp:.2}"));
        }
        if self.level_audio {
            parts.push("audio levelled".into());
        }
        if let Some(t) = &self.title {
            parts.push(if t.is_empty() {
                "title".into()
            } else {
                format!("title \"{t}\"")
            });
        }
        parts.join(", ")
    }
}

/// Parses a natural-language prompt (English or Chinese) into a `LocalRecipe`.
pub fn parse_local_recipe(request: &str, media: &[MediaAsset]) -> LocalRecipe {
    let trimmed = request.trim();
    if trimmed.is_empty() {
        return LocalRecipe {
            is_general_improve: true,
            ..Default::default()
        };
    }
    let t = trimmed.to_lowercase();
    let has_any = |words: &[&str]| words.iter().any(|w| t.contains(w));

    let mut r = LocalRecipe::default();

    // 1) Duration ("15s", "30 seconds", "1:30", "15秒")
    r.seconds = parse_duration(&t);

    // 2) Pace
    if has_any(&["fast", "quick", "snappy", "punchy", "energetic", "快节奏", "紧凑"]) {
        r.pace = Pace::Fast;
    } else if has_any(&["calm", "gentle", "relax", "chill", "slow pace", "慢节奏", "舒缓"]) {
        r.pace = Pace::Calm;
    }

    // 3) Built-in Look
    if has_any(&["no look", "remove grade", "reset color", "no grade", "去掉调色", "恢复原色"]) {
        r.look = Some("none".into());
    } else if has_any(&["warm film", "warm", "温暖", "胶片暖"]) {
        r.look = Some("Warm film".into());
    } else if has_any(&["golden hour", "golden", "sunset", "日落", "黄金时刻"]) {
        r.look = Some("Golden hour".into());
    } else if has_any(&["film print", "kodak", "cinematic", "电影感"]) {
        r.look = Some("Film print".into());
    } else if has_any(&["teal and orange", "teal", "青橙"]) {
        r.look = Some("Teal and orange".into());
    } else if has_any(&["pastel", "soft", "粉彩", "清新"]) {
        r.look = Some("Pastel".into());
    } else if has_any(&["bleach bypass", "bleach", "gritty", "漂白"]) {
        r.look = Some("Bleach bypass".into());
    } else if has_any(&["mono", "black and white", "b&w", "grayscale", "黑白"]) {
        r.look = Some("Mono".into());
    } else if has_any(&["cool night", "cool", "night", "moody", "冷夜", "冷色调"]) {
        r.look = Some("Cool night".into());
    }

    // 4) Frame aspect
    if has_any(&["vertical", "portrait", "9:16", "tiktok", "reels", "shorts", "竖屏", "抖音"]) {
        r.frame = FrameShape::Vertical;
    } else if has_any(&["square", "1:1", "方形", "正方形"]) {
        r.frame = FrameShape::Square;
    } else if has_any(&["horizontal", "landscape", "16:9", "widescreen", "youtube", "横屏"]) {
        r.frame = FrameShape::Horizontal;
    }

    // 5) Music
    if has_any(&["no music", "without music", "remove music", "mute music", "不要音乐", "去掉音乐"]) {
        r.music = MusicAction::Off;
    } else if has_any(&["add music", "with music", "add a song", "加音乐", "配乐"]) {
        r.music = MusicAction::Add;
    }

    // 6) Speed
    r.speed = parse_speed(&t);

    // 7) Title
    if has_any(&["title", "heading", "add text", "put text", "标题", "文字"])
        && !has_any(&["no title", "without title", "no text", "不要标题"])
    {
        r.title = Some(extract_quoted(trimmed).unwrap_or_default());
        r.title_at_end = has_any(&["at the end", "outro", "结尾", "片尾"]);
    }

    // 8) Audio levelling
    let about_audio = has_any(&["audio", "sound", "volume", "level", "voice", "音频", "音量", "响度"]);
    let even_audio = has_any(&["equaliz", "normaliz", "even out", "same volume", "balance", "统一", "均衡", "标准化"]);
    if about_audio && even_audio {
        r.level_audio = true;
    }

    // 9) Shot counts / whole library / general improve
    r.shots = parse_shot_count(&t);
    r.every = has_any(&["every clip", "all clips", "all videos", "every shot", "所有素材", "全部素材"]);
    r.whole_library = r.every
        || has_any(&[
            "from scratch",
            "start over",
            "new cut",
            "new edit",
            "montage",
            "whole library",
            "auto edit",
            "重新剪辑",
            "自动剪辑",
        ]);
    r.is_general_improve = has_any(&[
        "improve", "better", "tighten", "polish", "clean", "best", "beat", "rhythm", "magic",
        "优化", "精剪", "卡点",
    ]);

    // 10) Named media assets
    let named: Vec<Uuid> = media
        .iter()
        .filter(|a| {
            let low = a.name.to_lowercase();
            let stem = low.rsplit_once('.').map(|(s, _)| s).unwrap_or(&low);
            stem.len() >= 3 && t.contains(stem)
        })
        .map(|a| a.id)
        .collect();
    if !named.is_empty() {
        if has_any(&["remove", "without", "delete", "drop", "take out", "删除", "去掉"]) {
            r.take_out = named;
        } else if has_any(&["only", "just ", "keep ", "只用", "仅保留"]) {
            r.keep_only = named;
        }
    }

    r
}

fn extract_quoted(s: &str) -> Option<String> {
    for (open, close) in [('"', '"'), ('“', '”'), ('「', '」'), ('\'', '\'')] {
        if let Some(a) = s.find(open) {
            let rest = &s[a + open.len_utf8()..];
            if let Some(b) = rest.find(close) {
                let inner = rest[..b].trim();
                if !inner.is_empty() && inner.len() <= 120 {
                    return Some(inner.to_string());
                }
            }
        }
    }
    None
}

fn parse_duration(t: &str) -> Option<f64> {
    // Match `m:ss` (avoiding aspect ratios like 16:9 / 9:16 / 1:1 / 4:5)
    for tok in t.split_whitespace() {
        let clean = tok.trim_matches(|c: char| !c.is_ascii_digit() && c != ':');
        if let Some((m_s, s_s)) = clean.split_once(':') {
            if s_s.len() == 2 {
                if let (Ok(m), Ok(s)) = (m_s.parse::<f64>(), s_s.parse::<f64>()) {
                    if s < 60.0 {
                        return Some((m * 60.0 + s).clamp(2.0, 600.0));
                    }
                }
            }
        }
    }
    // Match `<num>s`, `<num> sec`, `<num> seconds`, `<num> min`, `<num>秒`
    let bytes = t.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            if let Ok(num) = t[start..i].parse::<f64>() {
                let rest = t[i..].trim_start();
                if rest.starts_with("sec")
                    || rest.starts_with("秒")
                    || (rest.starts_with('s')
                        && rest
                            .as_bytes()
                            .get(1)
                            .is_none_or(|b| !b.is_ascii_alphabetic()))
                {
                    return Some(num.clamp(2.0, 600.0));
                }
                if rest.starts_with("min") || rest.starts_with("分钟") {
                    return Some((num * 60.0).clamp(2.0, 600.0));
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

fn parse_speed(t: &str) -> Option<f64> {
    if t.contains("slow motion") || t.contains("slow-mo") || t.contains("slowmo") || t.contains("慢动作") {
        return Some(0.5);
    }
    if t.contains("double speed") || t.contains("twice as fast") || t.contains("二倍速") || t.contains("2倍速") {
        return Some(2.0);
    }
    if t.contains("half speed") || t.contains("半速") {
        return Some(0.5);
    }
    let about = ["speed", "faster", "slower", "timelapse", "倍速", "加速", "减速"]
        .iter()
        .any(|w| t.contains(w));
    let bytes = t.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            if let Ok(num) = t[start..i].parse::<f64>() {
                let rest = t[i..].trim_start();
                if rest.starts_with('x')
                    && rest
                        .as_bytes()
                        .get(1)
                        .is_none_or(|b| !b.is_ascii_alphabetic())
                {
                    return Some(num.clamp(0.05, 100.0));
                }
                if about && rest.starts_with('%') {
                    return Some((num / 100.0).clamp(0.05, 100.0));
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

fn parse_shot_count(t: &str) -> Option<usize> {
    let words: Vec<&str> = t.split_whitespace().collect();
    for w in words.windows(2) {
        if let Ok(n) = w[0].trim_end_matches('+').parse::<usize>() {
            let noun = w[1].trim_matches(|c: char| !c.is_alphanumeric());
            if matches!(noun, "clip" | "clips" | "shot" | "shots" | "cut" | "cuts" | "scene" | "scenes")
                && (2..=200).contains(&n)
            {
                return Some(n);
            }
        }
    }
    None
}
