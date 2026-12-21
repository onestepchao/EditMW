//! Magic AI editing engine: offline rule-based `LocalBrain` + beat-synced `AutoPlanner`
//! and Windows **Codex CLI** (`codex exec --json`) / optional Claude Code `MagicRunner`.

pub mod agent;
pub mod auto_planner;
pub mod local_brain;

pub use agent::{
    build_agent_brief, describe_tool_activity, parse_codex_jsonl_line, CodexStreamEvent,
    MagicNote, MagicPointers, MagicRunner, MagicStatus, MagicTab,
};
pub use auto_planner::{run_local_magic, MagicReplayStep};
pub use local_brain::{parse_local_recipe, FrameShape, LocalRecipe, MusicAction, Pace};

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_core::{ClipKind, Project};
    use editroom_media::MediaStore;
    use std::path::PathBuf;

    #[test]
    fn local_brain_parses_english_and_chinese_magic_prompts() {
        let r1 = parse_local_recipe(
            "Make a fast 12s vertical video with Warm film look and title \"Summer 2026\"",
            &[],
        );
        assert_eq!(r1.seconds, Some(12.0));
        assert_eq!(r1.pace, Pace::Fast);
        assert_eq!(r1.frame, FrameShape::Vertical);
        assert_eq!(r1.look.as_deref(), Some("Warm film"));
        assert_eq!(r1.title.as_deref(), Some("Summer 2026"));

        let r2 = parse_local_recipe("帮我做个10秒快节奏竖屏黑白风格，加标题「剪辑测试」", &[]);
        assert_eq!(r2.seconds, Some(10.0));
        assert_eq!(r2.pace, Pace::Fast);
        assert_eq!(r2.frame, FrameShape::Vertical);
        assert_eq!(r2.look.as_deref(), Some("Mono"));
        assert_eq!(r2.title.as_deref(), Some("剪辑测试"));

        let r3 = parse_local_recipe("slow motion 2x speed no music normalize audio", &[]);
        assert_eq!(r3.music, MusicAction::Off);
        assert!(r3.level_audio);
        assert_eq!(r3.speed, Some(0.5));
    }

    #[test]
    fn codex_jsonl_stream_parser_tracks_tools_messages_and_errors() {
        assert_eq!(
            parse_codex_jsonl_line(
                r#"{"type":"item.started","item":{"type":"mcp_tool_call","tool":"set_grade"}}"#
            ),
            CodexStreamEvent::ToolStarted("set_grade".into())
        );
        assert_eq!(
            parse_codex_jsonl_line(
                r#"{"type":"item.completed","item":{"type":"agent_message","text":"Applied Warm film and tightened the intro."}}"#
            ),
            CodexStreamEvent::AgentMessage("Applied Warm film and tightened the intro.".into())
        );
        assert_eq!(
            parse_codex_jsonl_line(r#"{"type":"turn.failed","error":{"message":"Not logged in"}}"#),
            CodexStreamEvent::Failed("Not logged in".into())
        );
    }

    #[test]
    fn local_magic_builds_auto_cut_and_focused_edits_from_test_media() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/media");
        if !dir.join("sdr_h264_1080p30.mov").exists() {
            return;
        }
        let store = MediaStore::new(48_000);
        let mut proj = Project::default();
        for name in ["sdr_h264_1080p30.mov", "hlg_hevc10_1080p30.mov", "photo_4032x3024.jpg"] {
            let p = dir.join(name);
            if p.exists() {
                proj.assets.push(store.import_file(&p, None).unwrap());
            }
        }

        // 1) Auto-cut from empty timeline with prompt
        let recipe = parse_local_recipe(
            "Make a fast 6s vertical video with Warm film look and title \"EditMW P6\"",
            &proj.assets,
        );
        let (cut, steps, note) = run_local_magic(&proj, &store, &recipe).expect("local auto cut");
        println!("Local Magic note: {note} ({} replay steps)", steps.len());
        assert_eq!((cut.width, cut.height), (1080, 1920));
        assert!(cut.clips.iter().any(|c| c.kind == ClipKind::Video));
        assert!(cut
            .clips
            .iter()
            .any(|c| c.kind == ClipKind::Text && c.text.string == "EditMW P6"));
        assert!(cut
            .clips
            .iter()
            .any(|c| c.grade.as_ref().and_then(|g| g.look.as_deref()) == Some("Warm film")));
        assert!(!steps.is_empty());

        // 2) Focused edit on existing cut: switch look to Mono
        let focused_recipe = parse_local_recipe("black and white", &cut.assets);
        let (mono_cut, mono_steps, mono_note) =
            run_local_magic(&cut, &store, &focused_recipe).expect("focused edit");
        println!("Focused Local Magic note: {mono_note}");
        assert!(mono_cut
            .clips
            .iter()
            .filter(|c| c.kind == ClipKind::Video)
            .all(|c| c.grade.as_ref().and_then(|g| g.look.as_deref()) == Some("Mono")));
        assert!(!mono_steps.is_empty());
    }
}
