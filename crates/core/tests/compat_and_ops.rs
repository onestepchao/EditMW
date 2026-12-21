use std::collections::HashSet;
use std::fs;

use editroom_core::*;
use uuid::Uuid;

fn temp_test_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("editroom_core_{tag}_{}", Uuid::new_v4().simple()));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

/// Realistic `.room` JSON matching exact macOS Swift `JSONEncoder` output (sorted keys, uppercase
/// UUIDs, Base64 `Data` bookmarks, Apple Reference Date float, `HueSaturation.shifts` object,
/// and `captionFixes` alternating `[UUID, [CaptionFix]]` flat array).
#[test]
fn mac_room_json_lossless_roundtrip() {
    let mac_json = r#"{
  "project": {
    "assets": [
      {
        "bookmark": "Ym9va21hcmstZGF0YQ==",
        "duration": 12.5,
        "fps": 30.0,
        "hasAudio": true,
        "height": 2160,
        "id": "11111111-2222-3333-4444-555555555555",
        "kind": "video",
        "name": "Beach.mov",
        "path": "/Users/alice/Movies/Trip/Media/Beach.mov",
        "relativePath": "Media/Beach.mov",
        "width": 3840
      }
    ],
    "audioTracks": [
      {
        "duckDB": -14.0,
        "gainDB": -2.5,
        "hidden": false,
        "id": "AAAAAAAA-0000-0000-0000-000000000001",
        "kind": "audio",
        "locked": false,
        "muted": false,
        "name": "Voice",
        "solo": true
      }
    ],
    "captionFixes": [
      "11111111-2222-3333-4444-555555555555",
      [
        {
          "start": 1.25,
          "text": "Editroom"
        },
        {
          "merged": true,
          "start": 1.6,
          "text": ""
        }
      ]
    ],
    "captions": {
      "hidden": false,
      "style": {
        "highlight": true,
        "highlightColor": { "a": 1.0, "b": 0.25, "g": 0.84, "r": 1.0 },
        "outline": true,
        "outlineColor": { "a": 1.0, "b": 0.0, "g": 0.0, "r": 0.0 },
        "size": 72.0,
        "textColor": { "a": 1.0, "b": 1.0, "g": 1.0, "r": 1.0 },
        "y": 0.8
      }
    },
    "clips": [
      {
        "assetID": "11111111-2222-3333-4444-555555555555",
        "color": { "a": 1.0, "b": 0.2, "g": 0.16, "r": 0.16 },
        "dropShadow": {
          "angle": 135.0,
          "blur": 16.0,
          "color": { "a": 1.0, "b": 0.0, "g": 0.0, "r": 0.0 },
          "distance": 8.0,
          "on": true,
          "opacity": 0.7
        },
        "duration": 6.0,
        "fadeIn": 0.5,
        "fadeInCurve": "smooth",
        "fadeOut": 0.25,
        "gainDB": 0.0,
        "grade": {
          "contrast": 12.0,
          "exposure": 0.4,
          "highlights": { "x": 0.1, "y": -0.05 },
          "highlightsLevel": -10.0,
          "look": "Warm Film",
          "lookIntensity": 0.8,
          "midtones": { "x": 0.0, "y": 0.0 },
          "midtonesLevel": 5.0,
          "off": false,
          "saturation": 8.0,
          "shadows": { "x": -0.05, "y": 0.02 },
          "shadowsLevel": 4.0,
          "temperature": 6.0,
          "tint": -2.0
        },
        "greenScreen": {
          "blue": false,
          "feather": 12.0,
          "on": true,
          "threshold": 42.0
        },
        "hueSaturation": {
          "on": true,
          "shifts": {
            "master": { "hue": 5.0, "lightness": 0.0, "saturation": 10.0 },
            "reds": { "hue": -8.0, "lightness": 2.0, "saturation": 15.0 }
          }
        },
        "id": "CCCCCCCC-0000-0000-0000-000000000001",
        "kind": "video",
        "levels": {
          "black": 8.0,
          "midtones": 1.15,
          "on": true,
          "white": 248.0
        },
        "linkID": "DDDDDDDD-0000-0000-0000-000000000001",
        "mask": {
          "corners": 25.0,
          "feather": 4.0,
          "height": 0.7,
          "keepOutside": false,
          "on": true,
          "rotation": 15.0,
          "shadow": 50.0,
          "width": 0.8,
          "x": 0.5,
          "y": 0.5
        },
        "ramp": {
          "endSpeed": 1.0,
          "inFrom": 1.0,
          "inTo": 2.0,
          "outFrom": 4.0,
          "outTo": 5.0,
          "startSpeed": 1.0
        },
        "sourceStart": 1.0,
        "speed": 0.5,
        "start": 0.0,
        "text": {
          "bold": true,
          "color": { "a": 1.0, "b": 1.0, "g": 1.0, "r": 1.0 },
          "fontName": "Helvetica",
          "size": 110.0,
          "string": "Text",
          "x": 0.5,
          "y": 0.5
        },
        "trackID": "BBBBBBBB-0000-0000-0000-000000000001",
        "transform": {
          "scale": 1.5,
          "x": 0.1,
          "xMove": {
            "from": 0.0,
            "mode": "in",
            "p1": 0.0,
            "p2": 1.5,
            "p3": 6.0,
            "p4": 6.0,
            "smooth": true
          },
          "y": -0.05,
          "zoom": {
            "from": 1.0,
            "mode": "inOut",
            "p1": 0.0,
            "p2": 1.0,
            "p3": 5.0,
            "p4": 6.0,
            "smooth": true
          }
        },
        "transitionIn": {
          "duration": 0.5,
          "kind": "dipToBlack"
        }
      },
      {
        "assetID": "11111111-2222-3333-4444-555555555555",
        "captioned": true,
        "color": { "a": 1.0, "b": 0.2, "g": 0.16, "r": 0.16 },
        "duration": 6.0,
        "fadeIn": 0.0,
        "fadeOut": 0.0,
        "gainDB": -3.0,
        "id": "CCCCCCCC-0000-0000-0000-000000000002",
        "kind": "audio",
        "linkID": "DDDDDDDD-0000-0000-0000-000000000001",
        "sourceStart": 1.0,
        "speed": 1.0,
        "start": 0.0,
        "text": {
          "bold": true,
          "color": { "a": 1.0, "b": 1.0, "g": 1.0, "r": 1.0 },
          "fontName": "Helvetica",
          "size": 110.0,
          "string": "Text",
          "x": 0.5,
          "y": 0.5
        },
        "trackID": "AAAAAAAA-0000-0000-0000-000000000001",
        "voiceIsolation": {
          "amount": 85.0,
          "on": true
        }
      }
    ],
    "exportName": "SummerCut",
    "folders": [
      {
        "bookmark": "Zm9sZGVyLWJvb2ttYXJr",
        "id": "EEEEEEEE-0000-0000-0000-000000000001",
        "path": "/Users/alice/Movies/Trip/Media",
        "relativePath": "Media"
      }
    ],
    "fps": 30.0,
    "hdr": true,
    "height": 2160,
    "inPoint": 0.5,
    "magicHistory": [
      {
        "date": 797000000.5,
        "tab": "claude",
        "text": "Cut to the beat"
      }
    ],
    "markers": [
      {
        "id": "FFFFFFFF-0000-0000-0000-000000000001",
        "name": "Intro",
        "time": 2.0,
        "tint": "yellow"
      }
    ],
    "outPoint": 5.5,
    "settingsLocked": true,
    "videoTracks": [
      {
        "duckDB": -12.0,
        "gainDB": 0.0,
        "hidden": false,
        "id": "BBBBBBBB-0000-0000-0000-000000000001",
        "kind": "video",
        "locked": false,
        "muted": false,
        "solo": false
      }
    ],
    "width": 3840
  },
  "version": 1
}"#;

    let doc1 = SavedDocument::from_json_str(mac_json).expect("decode Mac .room JSON");
    assert_eq!(doc1.version, 1);
    assert!(doc1.project.is_hdr());
    assert_eq!(doc1.project.width, 3840);
    assert_eq!(doc1.project.assets[0].bookmark.as_deref(), Some(b"bookmark-data".as_slice()));
    assert_eq!(doc1.project.audio_tracks[0].gain_db, -2.5);
    assert_eq!(doc1.project.audio_tracks[0].duck_db, -14.0);
    assert_eq!(doc1.project.audio_tracks[0].name.as_deref(), Some("Voice"));

    let asset_id = Uuid::parse_str("11111111-2222-3333-4444-555555555555").unwrap();
    let fixes = doc1
        .project
        .caption_fixes
        .as_ref()
        .and_then(|m| m.get(&asset_id))
        .expect("captionFixes decoded from Swift flat array");
    assert_eq!(fixes.len(), 2);
    assert_eq!(fixes[0].text, "Editroom");
    assert_eq!(fixes[1].merged, Some(true));

    // Re-serialize and verify Swift wire conventions
    let serialized = doc1.to_json_pretty().expect("serialize .room");
    assert!(serialized.contains("\"trackID\": \"BBBBBBBB-0000-0000-0000-000000000001\""));
    assert!(serialized.contains("\"assetID\": \"11111111-2222-3333-4444-555555555555\""));
    assert!(serialized.contains("\"linkID\": \"DDDDDDDD-0000-0000-0000-000000000001\""));
    assert!(serialized.contains("\"gainDB\": -2.5"));
    assert!(serialized.contains("\"duckDB\": -14.0"));
    assert!(serialized.contains("\"bookmark\": \"Ym9va21hcmstZGF0YQ==\""));
    assert!(serialized.contains("\"mode\": \"in\""));
    assert!(serialized.contains("\"mode\": \"inOut\""));

    // Verify `captionFixes` serialized as Swift's alternating flat array
    let raw: serde_json::Value = serde_json::from_str(&serialized).unwrap();
    assert!(raw["project"]["captionFixes"].is_array());
    assert_eq!(
        raw["project"]["captionFixes"][0].as_str(),
        Some("11111111-2222-3333-4444-555555555555")
    );
    // Verify `hueSaturation.shifts` serialized as JSON object
    assert!(raw["project"]["clips"][0]["hueSaturation"]["shifts"].is_object());

    // Roundtrip equality
    let doc2 = SavedDocument::from_json_str(&serialized).expect("re-parse Windows .room");
    assert_eq!(doc1, doc2);
}

#[test]
fn older_room_missing_new_fields_loads_with_defaults() {
    let old_json = r#"{
      "version": 1,
      "project": {
        "width": 1920,
        "height": 1080,
        "fps": 24,
        "videoTracks": [{"id": "00000000-0000-0000-0000-000000000001", "kind": "video"}],
        "audioTracks": [{"id": "00000000-0000-0000-0000-000000000002", "kind": "audio"}],
        "clips": [{
          "id": "00000000-0000-0000-0000-000000000003",
          "trackID": "00000000-0000-0000-0000-000000000001",
          "kind": "solid",
          "start": 0,
          "duration": 3,
          "grade": { "exposure": 0.5 }
        }],
        "assets": []
      }
    }"#;
    let doc = SavedDocument::from_json_str(old_json).expect("decode legacy .room");
    assert_eq!(doc.project.audio_tracks[0].duck_db, -12.0);
    assert_eq!(doc.project.clips[0].speed, 1.0);
    let g = doc.project.clips[0].grade.as_ref().unwrap();
    assert_eq!(g.exposure, 0.5);
    assert_eq!(g.look_intensity, 1.0);
    assert!(!g.off);
}

#[test]
fn resolve_moved_media_from_mac_to_windows() {
    let dir = temp_test_dir("relink");
    let media_dir = dir.join("Media");
    fs::create_dir_all(&media_dir).unwrap();
    let clip_file = media_dir.join("clip.mov");
    fs::write(&clip_file, b"fake-mov").unwrap();

    let mut p = Project::default();
    p.assets.push(MediaAsset {
        id: Uuid::new_v4(),
        path: "/Users/alice/Desktop/OldMac/Media/clip.mov".to_string(),
        relative_path: Some("Media/clip.mov".to_string()),
        playable_path: Some("/Users/alice/Library/Caches/proxy.mov".to_string()),
        name: "clip.mov".to_string(),
        kind: MediaKind::Video,
        duration: 5.0,
        width: 1920,
        height: 1080,
        fps: 30.0,
        has_audio: true,
        bookmark: None,
    });

    let found = p.resolve_moved_media(&dir);
    assert_eq!(found, 1);
    assert_eq!(std::path::Path::new(&p.assets[0].path), clip_file.as_path());
    assert!(p.assets[0].playable_path.is_none());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn speed_ramp_and_zoom_math() {
    let ramp = SpeedRamp::drawn(0.0, 10.0, (0.1, 0.3, 0.7, 0.9), 1.0, 1.0, 0.25).unwrap();
    let total_t = ramp.span(0.0, 10.0, 0.25);
    assert!(total_t > 10.0, "slow-mo middle should extend timeline duration");
    // Forward -> inverse roundtrip at several points
    for frac in [0.05, 0.25, 0.5, 0.8, 0.99] {
        let dt = total_t * frac;
        let s = ramp.source(0.0, dt, 0.25);
        let back = ramp.span(0.0, s, 0.25);
        assert!((back - dt).abs() < 1e-4, "dt={dt}, s={s}, back={back}");
    }

    // ZoomMove
    let mut tr = ClipTransform {
        scale: 2.0,
        x: 0.4,
        y: 0.0,
        zoom: Some(ZoomMove::starter(ZoomMode::InOut, 4.0)),
        x_move: None,
        y_move: None,
    };
    let mid = tr.at(2.0).expect("zoomed at midpoint");
    assert!((mid.scale - 2.0).abs() < 1e-6);
    assert!((mid.x - 0.4).abs() < 1e-6);
    assert!(tr.at(0.0).is_none(), "identity at t=0");
    tr.clamp_offsets();
    assert!((tr.x - 0.4).abs() < 1e-6);
}

#[test]
fn timeline_editing_ops_split_ripple_freeze_reverse_undo() {
    let mut ed = EditorState::new("main");
    let asset = MediaAsset {
        id: Uuid::new_v4(),
        path: "clip.mov".into(),
        relative_path: None,
        playable_path: None,
        name: "clip.mov".into(),
        kind: MediaKind::Video,
        duration: 10.0,
        width: 1920,
        height: 1080,
        fps: 30.0,
        has_audio: true,
        bookmark: None,
    };
    let aid = asset.id;
    ed.project.assets.push(asset);

    // 1) Add video+audio linked pair at playhead 0
    ed.add_at_playhead(DragPayload::Asset(aid));
    assert_eq!(ed.project.clips.len(), 2);
    let link0 = ed.project.clips[0].link_id.expect("video+audio linked");
    assert_eq!(ed.project.clips[1].link_id, Some(link0));

    // 2) Split at playhead 4.0 -> 4 clips, right pair has its own shared linkID
    ed.playhead = 4.0;
    let right_ids = ed.split_at_playhead();
    assert_eq!(right_ids.len(), 2);
    assert_eq!(ed.project.clips.len(), 4);
    let right_links: HashSet<Uuid> = right_ids
        .iter()
        .filter_map(|id| ed.project.clip(*id).and_then(|c| c.link_id))
        .collect();
    assert_eq!(right_links.len(), 1);
    assert!(!right_links.contains(&link0));

    // 3) Ripple delete left video clip -> removes linked left audio too and slides right clips to t=0
    let left_video = ed
        .project
        .clips
        .iter()
        .find(|c| c.kind == ClipKind::Video && c.start == 0.0)
        .unwrap()
        .id;
    ed.selection = [left_video].into_iter().collect();
    ed.delete_selection(true);
    assert_eq!(ed.project.clips.len(), 2);
    assert!((ed.project.clips[0].start - 0.0).abs() < 1e-6);
    assert!((ed.project.clips[0].source_start - 4.0).abs() < 1e-6);

    // 4) Freeze frame at t=2.0 for 2.0s
    let v_id = ed
        .project
        .clips
        .iter()
        .find(|c| c.kind == ClipKind::Video)
        .unwrap()
        .id;
    ed.selection = [v_id].into_iter().collect();
    ed.playhead = 2.0;
    let freeze_id = ed.freeze_frame(2.0).expect("freeze created");
    let fclip = ed.project.clip(freeze_id).unwrap();
    assert!(fclip.is_freeze());
    assert!((fclip.start - 2.0).abs() < 1e-6);
    assert!((fclip.duration - 2.0).abs() < 1e-6);
    assert!((fclip.source_start - 6.0).abs() < 1e-6);

    // 5) Undo freeze -> back to 2 clips; Redo -> freeze back
    assert!(ed.undo());
    assert_eq!(ed.project.clips.len(), 2);
    assert!(ed.redo());
    assert!(ed.project.clip(freeze_id).is_some());

    // 6) Reverse a clip and reverse back -> restores exact source_start
    ed.undo(); // back to single 6s video+audio pair starting at sourceStart=4.0
    let vid = ed
        .project
        .clips
        .iter()
        .find(|c| c.kind == ClipKind::Video)
        .unwrap()
        .id;
    ed.selection = [vid].into_iter().collect();
    ed.reverse_selection();
    assert!(ed.project.clip(vid).unwrap().plays_backwards());
    assert!((ed.project.clip(vid).unwrap().source_start - 0.0).abs() < 1e-6);
    ed.reverse_selection();
    assert!(!ed.project.clip(vid).unwrap().plays_backwards());
    assert!((ed.project.clip(vid).unwrap().source_start - 4.0).abs() < 1e-6);

    // 7) Live drag coalescing -> 3 live drags commit as 1 undo step
    let before_live = ed.project.clips[0].gain_db;
    ed.live(|p| p.clips[0].gain_db = -3.0);
    ed.live(|p| p.clips[0].gain_db = -6.0);
    ed.live(|p| p.clips[0].gain_db = -9.0);
    ed.commit_live();
    assert_eq!(ed.project.clips[0].gain_db, -9.0);
    ed.undo();
    assert_eq!(ed.project.clips[0].gain_db, before_live);

    // 8) Detach audio breaks linkID on both partners
    ed.selection = [vid].into_iter().collect();
    ed.detach_audio();
    assert!(ed.project.clips.iter().all(|c| c.link_id.is_none()));
}

#[test]
fn atomic_save_autosave_recovery_and_workspace_tabs() {
    let dir = temp_test_dir("workspace");
    let rec_dir = dir.join("recovery");
    let room_file = dir.join("demo.room");

    let mut ws = WorkspaceState::new(rec_dir.clone());
    ws.autosave_enabled = false;
    ws.active_mut().add_at_playhead(DragPayload::Text);
    assert!(ws.active().is_dirty);

    // Save untitled recovery snapshot
    assert!(ws.autosave_all().unwrap() == 1);
    assert!(ws.active().recovery_file_path(&rec_dir).exists());

    // Restore untitled recovery into a fresh editor
    let mut restored = EditorState::new("");
    assert!(restored.restore_recovery(&rec_dir, None).unwrap());
    assert_eq!(restored.project.clips.len(), 1);
    assert!(restored.is_dirty);

    // Save project atomically to demo.room -> clears recovery file & marks clean
    ws.active_mut().save_to(&room_file, Some(&rec_dir)).unwrap();
    assert!(!ws.active().is_dirty);
    assert!(!ws.active().recovery_file_path(&rec_dir).exists());

    // Opening same file in workspace focuses existing tab instead of duplicating
    ws.new_tab();
    assert_eq!(ws.tabs.len(), 2);
    assert_eq!(ws.active_index, 1);
    ws.open_project(&room_file).unwrap();
    assert_eq!(ws.tabs.len(), 2);
    assert_eq!(ws.active_index, 0);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn timecode_and_db_formatting() {
    assert_eq!(Timecode::full(5.5, 30.0), "00:00:05:15");
    assert_eq!(Timecode::simple(65.25), "1:05.25");
    assert_eq!(Timecode::parse("1000", 30.0, false), Some(10.0));
    assert_eq!(Timecode::parse("1:05.50", 30.0, true), Some(65.5));
    assert_eq!(db_to_linear(-60.0), 0.0);
    assert!((db_to_linear(0.0) - 1.0).abs() < 1e-9);
    assert_eq!(format_db(-60.0), "−∞ dB");
    assert_eq!(format_db(3.2), "+3.2 dB");
}

#[test]
fn overlaps_transitions_sticky_retime_locked_ripple_and_crop() {
    let mut p = Project::default();
    let v1 = p.video_tracks[0].id;
    let a1 = p.audio_tracks[0].id;
    let aid = Uuid::new_v4();
    p.assets.push(MediaAsset {
        id: aid,
        path: "a.mov".into(),
        relative_path: None,
        playable_path: None,
        name: "a.mov".into(),
        kind: MediaKind::Video,
        duration: 20.0,
        width: 1920,
        height: 1080,
        fps: 30.0,
        has_audio: true,
        bookmark: None,
    });

    // Two adjacent linked clips with headroom for dissolve + audio crossfade
    let link_a = Uuid::new_v4();
    let link_b = Uuid::new_v4();
    let mut ca_v = Clip::new(v1, ClipKind::Video, Some(aid), 0.0, 4.0);
    ca_v.link_id = Some(link_a);
    let mut ca_a = Clip::new(a1, ClipKind::Audio, Some(aid), 0.0, 4.0);
    ca_a.link_id = Some(link_a);

    let mut cb_v = Clip::new(v1, ClipKind::Video, Some(aid), 4.0, 4.0);
    cb_v.source_start = 2.0; // 2s headroom before in point
    cb_v.link_id = Some(link_b);
    cb_v.transition_in = Some(Transition {
        kind: TransitionKind::Dissolve,
        duration: 1.0,
    });
    let mut cb_a = Clip::new(a1, ClipKind::Audio, Some(aid), 4.0, 4.0);
    cb_a.source_start = 2.0;
    cb_a.link_id = Some(link_b);

    let cb_v_id = cb_v.id;
    let cb_a_id = cb_a.id;
    let ca_v_id = ca_v.id;
    p.clips.extend([ca_v, ca_a, cb_v, cb_a]);

    // Transition plan uses B's head room (fromHead = true -> lead_in = 1.0)
    let plan = p.transition_plan(p.clip(cb_v_id).unwrap());
    assert!((plan.lead_in - 1.0).abs() < 1e-6);
    assert!(plan.reveal.is_some());

    // Audio crossfade mirrors video dissolve with equal-power fade-in
    let xf = p.audio_crossfade(p.clip(cb_a_id).unwrap());
    assert!((xf.lead_in - 1.0).abs() < 1e-6);
    assert!(!xf.is_none());
    assert!((xf.gain(3.5) - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-4);

    // Sticky retime on clip A (2x speed -> duration shrinks 4s -> 2s) pulls touching clip B + its linked audio back to t=2.0
    let set_a: HashSet<Uuid> = [ca_v_id].into_iter().collect();
    p.set_speed(&set_a, 2.0, true);
    assert!((p.clip(ca_v_id).unwrap().duration - 2.0).abs() < 1e-6);
    assert!((p.clip(cb_v_id).unwrap().start - 2.0).abs() < 1e-6);
    assert!((p.clip(cb_a_id).unwrap().start - 2.0).abs() < 1e-6);

    // Locked audio track is protected during ripple_remove
    p.audio_tracks[0].locked = true;
    let all_tracks: HashSet<Uuid> = [v1, a1].into_iter().collect();
    let audio_before = p.clip(cb_a_id).unwrap().start;
    p.ripple_remove(0.5, 1.5, &all_tracks);
    assert!((p.clip(cb_v_id).unwrap().start - 1.0).abs() < 1e-6);
    assert!((p.clip(cb_a_id).unwrap().start - audio_before).abs() < 1e-6);

    // Cropping to [1.0, 3.0] shifts clips to start at 0 with max duration 2.0
    let cropped = p.cropped(1.0, 3.0);
    assert!((cropped.duration() - 2.0).abs() < 1e-6);
    assert!(cropped.in_point.is_none() && cropped.out_point.is_none());

    // Overwrite edit splitting a linked pair across both V1 and A1 re-links the two right halves
    let mut p2 = Project::default();
    let pv1 = p2.video_tracks[0].id;
    let pa1 = p2.audio_tracks[0].id;
    let l0 = Uuid::new_v4();
    let mut orig_v = Clip::new(pv1, ClipKind::Video, Some(aid), 0.0, 10.0);
    orig_v.link_id = Some(l0);
    let mut orig_a = Clip::new(pa1, ClipKind::Audio, Some(aid), 0.0, 10.0);
    orig_a.link_id = Some(l0);
    let ins_v = Clip::new(pv1, ClipKind::Solid, None, 3.0, 2.0);
    let ins_a = Clip::new(pa1, ClipKind::Audio, Some(aid), 3.0, 2.0);
    let keep: HashSet<Uuid> = [ins_v.id, ins_a.id].into_iter().collect();
    p2.clips.extend([orig_v, orig_a, ins_v, ins_a]);
    p2.resolve_overlaps(&keep);
    let right_v = p2
        .clips
        .iter()
        .find(|c| c.track_id == pv1 && (c.start - 5.0).abs() < 1e-6)
        .unwrap();
    let right_a = p2
        .clips
        .iter()
        .find(|c| c.track_id == pa1 && (c.start - 5.0).abs() < 1e-6)
        .unwrap();
    assert!(right_v.link_id.is_some());
    assert_eq!(right_v.link_id, right_a.link_id);
    assert_ne!(right_v.link_id, Some(l0));
}

#[test]
fn upstream_v1312_models_roundtrip_group_reverse_copy_paste_and_move_tab() {
    // 1) Bidirectional .room JSON roundtrip for Equalizer, FilmGrain, ClipBlend, lookIsLog, and CaptionStyle v1.3.12
    let json = r#"{
      "version": 1,
      "project": {
        "width": 1920,
        "height": 1080,
        "fps": 30,
        "videoTracks": [{"id": "00000000-0000-0000-0000-000000000001", "kind": "video"}],
        "audioTracks": [{"id": "00000000-0000-0000-0000-000000000002", "kind": "audio"}],
        "assets": [],
        "captions": {
          "hidden": false,
          "style": {
            "align": "left",
            "bold": false,
            "fontName": "Georgia",
            "highlight": true,
            "highlightColor": {"a": 1, "b": 0.25, "g": 0.84, "r": 1},
            "outline": false,
            "outlineColor": {"a": 1, "b": 0, "g": 0, "r": 0},
            "reveal": true,
            "shadow": {"angle": 90, "blur": 12, "color": {"a": 1, "b": 0, "g": 0, "r": 0}, "distance": 6, "on": true, "opacity": 0.65},
            "size": 120,
            "textColor": {"a": 1, "b": 1, "g": 1, "r": 1},
            "tracking": 4.5,
            "x": 0.15,
            "y": 0.78
          }
        },
        "clips": [
          {
            "id": "00000000-0000-0000-0000-000000000010",
            "trackID": "00000000-0000-0000-0000-000000000001",
            "kind": "solid",
            "start": 0,
            "duration": 4,
            "blend": { "mode": "overlay", "on": true, "opacity": 0.75 },
            "grain": { "amount": 35, "chroma": 40, "on": true, "roughness": 55, "size": 25 },
            "grade": { "look": "CustomLog.cube", "lookIntensity": 0.9, "lookIsLog": true, "off": false }
          },
          {
            "id": "00000000-0000-0000-0000-000000000011",
            "trackID": "00000000-0000-0000-0000-000000000002",
            "kind": "audio",
            "start": 0,
            "duration": 4,
            "eq": { "bass": -3.5, "cutRumble": true, "mid": 2.0, "on": true, "treble": 4.0 }
          }
        ]
      }
    }"#;

    let doc = SavedDocument::from_json_str(json).expect("decode v1.3.12 .room");
    let cs = &doc.project.captions.as_ref().unwrap().style;
    assert_eq!(cs.font_name.as_deref(), Some("Georgia"));
    assert_eq!(cs.bold, Some(false));
    assert_eq!(cs.align, Some(CaptionAlign::Left));
    assert_eq!(cs.x, Some(0.15));
    assert!(cs.reveals());
    assert!(cs.shows_shadow());
    assert_eq!(cs.tracking, Some(4.5));

    let vclip = &doc.project.clips[0];
    assert_eq!(vclip.blend.unwrap().mode, BlendMode::Overlay);
    assert_eq!(vclip.grain.unwrap().amount, 35.0);
    assert!(vclip.grade.as_ref().unwrap().keeps_log());

    let aclip = &doc.project.clips[1];
    assert!(aclip.eq.unwrap().cut_rumble);
    assert!(doc.project.uses_equalizer());

    let re = doc.to_json_pretty().unwrap();
    assert!(re.contains("\"cutRumble\": true"));
    assert!(re.contains("\"lookIsLog\": true"));
    assert!(re.contains("\"mode\": \"overlay\""));
    assert_eq!(SavedDocument::from_json_str(&re).unwrap(), doc);

    // 2) Copy/Paste individual section & all properties + Reset/Remove all effects
    let mut ed = EditorState::new("v1312");
    let v1 = ed.project.video_tracks[0].id;
    let mut c1 = Clip::new(v1, ClipKind::Solid, None, 0.0, 3.0);
    c1.grain = Some(FilmGrain {
        on: true,
        amount: 42.0,
        size: 30.0,
        roughness: 50.0,
        chroma: Some(20.0),
    });
    c1.blend = Some(ClipBlend {
        on: true,
        mode: BlendMode::Screen,
        opacity: 0.8,
    });
    let mut c2 = Clip::new(v1, ClipKind::Solid, None, 3.0, 3.0);
    let c1_id = c1.id;
    let c2_id = c2.id;
    c2.blend = None;
    ed.project.clips.extend([c1, c2]);

    ed.selection = [c1_id].into_iter().collect();
    let clip_copy = ed.copy_section(ClipSection::Grain, c1_id).expect("copy grain");
    ed.selection = [c2_id].into_iter().collect();
    assert!(ed.paste_section(&clip_copy, false));
    assert_eq!(ed.project.clip(c2_id).unwrap().grain.unwrap().amount, 42.0);
    assert!(ed.project.clip(c2_id).unwrap().blend.is_none());

    ed.selection = [c1_id].into_iter().collect();
    let all_copy = ed.copy_properties().expect("copy all");
    ed.selection = [c2_id].into_iter().collect();
    assert!(ed.paste_properties(&all_copy));
    assert_eq!(ed.project.clip(c2_id).unwrap().blend.unwrap().mode, BlendMode::Screen);

    ed.remove_all_effects();
    assert!(ed.project.clip(c2_id).unwrap().grain.is_none());
    assert!(ed.project.clip(c2_id).unwrap().blend.is_none());

    // 3) Reverse selection as group mirrors timeline order of multiple clips
    let aid = Uuid::new_v4();
    ed.project.assets.push(MediaAsset {
        id: aid,
        path: "g.mov".into(),
        relative_path: None,
        playable_path: None,
        name: "g.mov".into(),
        kind: MediaKind::Video,
        duration: 20.0,
        width: 1920,
        height: 1080,
        fps: 30.0,
        has_audio: false,
        bookmark: None,
    });
    let ga = Clip::new(v1, ClipKind::Video, Some(aid), 10.0, 2.0);
    let gb = Clip::new(v1, ClipKind::Video, Some(aid), 12.0, 4.0);
    let ga_id = ga.id;
    let gb_id = gb.id;
    ed.project.clips.extend([ga, gb]);
    ed.selection = [ga_id, gb_id].into_iter().collect();
    ed.reverse_selection_grouped(true);
    // Span was [10, 16]: gb (len 4) moves to 10.0, ga (len 2) moves to 14.0
    assert!((ed.project.clip(gb_id).unwrap().start - 10.0).abs() < 1e-6);
    assert!((ed.project.clip(ga_id).unwrap().start - 14.0).abs() < 1e-6);
    assert!(ed.project.clip(ga_id).unwrap().plays_backwards());
    assert!(ed.project.clip(gb_id).unwrap().plays_backwards());

    // 4) WorkspaceState::move_tab reorders tabs and keeps active tab focused
    let rec = temp_test_dir("move_tab");
    let mut ws = WorkspaceState::new(rec.clone());
    let id0 = ws.tabs[0].slot.clone();
    ws.new_tab();
    let id1 = ws.tabs[1].slot.clone();
    ws.new_tab();
    let id2 = ws.tabs[2].slot.clone();
    assert_eq!(ws.active_index, 2);
    ws.move_tab(2, 0);
    assert_eq!(ws.tabs[0].slot, id2);
    assert_eq!(ws.tabs[1].slot, id0);
    assert_eq!(ws.tabs[2].slot, id1);
    assert_eq!(ws.active_index, 0);
    let _ = fs::remove_dir_all(&rec);
}

#[test]
fn overlapping_audio_and_dragged_clips_move_to_free_track() {
    let mut ed = EditorState::new("no-stack");
    let a1 = ed.project.audio_tracks[0].id;
    let a2 = ed.project.audio_tracks[1].id;
    let c1 = Clip::new(a1, ClipKind::Audio, None, 0.0, 5.0);
    let c2 = Clip::new(a1, ClipKind::Audio, None, 6.0, 4.0);
    let c1_id = c1.id;
    let c2_id = c2.id;
    ed.project.clips.extend([c1, c2]);

    // 1) Drag c2 on A1 onto c1 (t=2.0..6.0) -> c1 stays on A1, c2 moves to free A2 on commit_live
    ed.live(|p| {
        p.clips.iter_mut().find(|c| c.id == c2_id).unwrap().start = 2.0;
    });
    ed.commit_live();
    assert_eq!(ed.project.clip(c1_id).unwrap().track_id, a1);
    assert_eq!(ed.project.clip(c2_id).unwrap().track_id, a2);
    assert!((ed.project.clip(c2_id).unwrap().start - 2.0).abs() < 1e-6);

    // 2) Add a third audio clip overlapping both A1 and A2 -> creates A3 automatically
    let c3 = Clip::new(a1, ClipKind::Audio, None, 3.0, 2.0);
    let c3_id = c3.id;
    ed.project.clips.push(c3);
    let moved = ed.project.separate_track_overlaps(&HashSet::new());
    assert_eq!(moved, 1);
    assert_eq!(ed.project.audio_tracks.len(), 3);
    let a3 = ed.project.audio_tracks[2].id;
    assert_eq!(ed.project.clip(c3_id).unwrap().track_id, a3);

    // 3) Opening a saved .room file that already has stacked A1 audio clips separates them cleanly
    let dir = temp_test_dir("open_overlap");
    let room = dir.join("stacked.room");
    let mut bad = Project::default();
    let ba1 = bad.audio_tracks[0].id;
    let ba2 = bad.audio_tracks[1].id;
    let x = Clip::new(ba1, ClipKind::Audio, None, 0.0, 4.0);
    let y = Clip::new(ba1, ClipKind::Audio, None, 1.0, 3.0);
    let x_id = x.id;
    let y_id = y.id;
    bad.clips.extend([x, y]);
    fs::write(&room, SavedDocument::new(bad).to_json_pretty().unwrap()).unwrap();

    let mut ws = WorkspaceState::new(dir.join("rec"));
    ws.open_project(&room).unwrap();
    assert_eq!(ws.active().project.clip(x_id).unwrap().track_id, ba1);
    assert_eq!(ws.active().project.clip(y_id).unwrap().track_id, ba2);
    assert!(ws.active().is_dirty);

    let _ = fs::remove_dir_all(&dir);
}
