//! FFmpeg media layer: probing, decoding, thumbnails, waveforms, scrub caches, hover strips,
//! HDR/Log colour conversion, reversal, and playback-yielding read guards.

pub mod decoder;
pub mod read_guard;
pub mod reverser;
pub mod scrub;
pub mod scrub_strips;
pub mod source_color;
pub mod store;
pub mod waveform;

pub use decoder::{decode_audio_stereo, DecodedAudio, PixelKind, VideoDecoder, VideoInfo, YuvFrame};
pub use read_guard::{PlaybackGate, PlaybackGuard};
pub use reverser::{mirrored_source_time, reverse_audio_stereo};
pub use scrub::{ScrubCache, SCRUB_MAX_SIDE, SCRUB_RATE};
pub use scrub_strips::{ScrubStrip, StripFrame, STRIP_MAX_SIDE};
pub use source_color::{CameraAdjust, SourceColor};
pub use store::{
    encode_png_rgba, ensure_supported_media_path, grab_rgba_frame, grab_thumbnail_png,
    is_supported_media_path, probe_media, MediaRuntime, MediaStore, ProbedMedia,
};

/// 与导入对话框一致的媒体扩展名；JSON / `.room` 等非媒体文件不得交给 FFmpeg。
pub const SUPPORTED_MEDIA_EXTENSIONS: &[&str] = &[
    "mp4", "mov", "mkv", "webm", "mxf", "avi", "wav", "m4a", "mp3", "aac", "flac", "jpg", "jpeg",
    "png", "webp",
];
pub use waveform::{
    duck_gain, envelope_db, peak_db, track_activity, Waveform, DEFAULT_PEAKS_PER_SECOND,
};

use std::ffi::{c_char, CStr};

unsafe extern "C" {
    fn av_version_info() -> *const c_char;
}

/// Version string reported by the linked LGPL `avutil` DLL (e.g. `n9.1-...`).
pub fn ffmpeg_version() -> &'static str {
    // SAFETY: `av_version_info` returns a static NUL-terminated ASCII string owned by avutil.
    unsafe {
        let ptr = av_version_info();
        if ptr.is_null() {
            "unknown"
        } else {
            CStr::from_ptr(ptr).to_str().unwrap_or("unknown")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editroom_core::MediaKind;
    use std::path::PathBuf;
    use std::time::Instant;

    fn media_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/media")
    }

    #[test]
    fn links_and_reports_ffmpeg_version() {
        let ver = ffmpeg_version();
        assert!(!ver.is_empty() && ver != "unknown", "unexpected version: {ver}");
    }

    #[test]
    fn decodes_4k_video_and_scrub_cache() {
        let clip = media_dir().join("sdr_h264_2160p30.mov");
        if !clip.exists() {
            return;
        }
        let mut dec = VideoDecoder::open(&clip, true).expect("open 4K clip");
        assert_eq!(dec.info().width, 3840);
        assert_eq!(dec.info().height, 2160);

        let t0 = Instant::now();
        let mut count = 0usize;
        while let Some(f) = dec.next_frame().expect("decode frame") {
            assert_eq!(f.width, 3840);
            assert_eq!(f.height, 2160);
            count += 1;
        }
        let elapsed = t0.elapsed().as_secs_f64();
        assert!(count >= 100, "expected >=100 frames, got {count}");
        println!(
            "Decoded {count} 4K frames (hw={}) in {:.3}s ({:.1} fps)",
            dec.info().using_hw,
            elapsed,
            count as f64 / elapsed
        );

        let cache = ScrubCache::build(&clip).expect("build scrub cache");
        assert!(!cache.is_empty());
        let f = cache.frame_at(2.35).expect("scrub frame");
        assert!(f.pts_sec > 1.5);
    }

    #[test]
    fn decodes_stereo_audio_and_reverse() {
        let wav = media_dir().join("tone_220hz_-6db.wav");
        if !wav.exists() {
            return;
        }
        let audio = decode_audio_stereo(&wav, 48_000).expect("decode audio");
        assert!(audio.duration_sec() > 10.0);
        let rev = reverse_audio_stereo(&audio);
        assert_eq!(rev.frames(), audio.frames());
        assert_eq!(rev.samples[0], audio.samples[audio.samples.len() - 2]);
        assert_eq!(rev.samples[1], audio.samples[audio.samples.len() - 1]);
    }

    #[test]
    fn probes_and_imports_all_formats_mxf_mkv_webm_hdr_log_portrait_photo() {
        let dir = media_dir();
        if !dir.join("sdr_h264_1080p30.mov").exists() {
            return;
        }
        let store = MediaStore::new(48_000);

        // 1) MXF broadcast container
        let mxf = store.import_file(dir.join("broadcast_mpeg2_1080p25.mxf"), None).expect("import MXF");
        assert_eq!(mxf.kind, MediaKind::Video);
        assert_eq!((mxf.width, mxf.height), (1920, 1080));
        assert!(mxf.has_audio);
        let rt_mxf = store.get(mxf.id).unwrap();
        assert!(rt_mxf.thumbnail_png.is_some());
        assert!(rt_mxf.waveform.as_ref().is_some_and(|w| !w.is_empty()));

        // 2) MKV & WebM
        let mkv = store.import_file(dir.join("mpeg2_pcm_1080p25.mkv"), None).expect("import MKV");
        assert_eq!(mkv.kind, MediaKind::Video);
        assert!(mkv.has_audio);
        let webm = store.import_file(dir.join("vp9_opus_720p25.webm"), None).expect("import WebM");
        assert_eq!(webm.kind, MediaKind::Video);
        assert_eq!((webm.width, webm.height), (1280, 720));

        // 3) Portrait rotated 90° MOV -> display dimensions swapped to 1080x1920
        let port = store.import_file(dir.join("portrait_rot90_1080x1920.mov"), None).expect("import portrait");
        let rt_port = store.get(port.id).unwrap();
        assert_eq!(rt_port.probed.rotation_deg, 90);
        assert_eq!((port.width, port.height), (1080, 1920));

        // 4) HDR HLG, PQ, AppleLog detection
        let hlg = store.import_file(dir.join("hlg_hevc10_1080p30.mov"), None).expect("import HLG");
        assert_eq!(store.get(hlg.id).unwrap().probed.source_color, SourceColor::Hlg);

        let pq = store.import_file(dir.join("pq_hevc10_1080p30.mov"), None).expect("import PQ");
        assert_eq!(store.get(pq.id).unwrap().probed.source_color, SourceColor::Pq);

        let alog = store.import_file(dir.join("applelog_prores_1080p30.mov"), None).expect("import AppleLog");
        assert_eq!(store.get(alog.id).unwrap().probed.source_color, SourceColor::AppleLog);

        // 5) Still photo & audio-only
        let photo = store.import_file(dir.join("photo_4032x3024.jpg"), None).expect("import photo");
        assert_eq!(photo.kind, MediaKind::Image);
        assert_eq!((photo.width, photo.height), (4032, 3024));
        assert!(store.get(photo.id).unwrap().still_frame.is_some());

        let m4a = store.import_file(dir.join("pinknoise.m4a"), None).expect("import m4a");
        assert_eq!(m4a.kind, MediaKind::Audio);
        assert!(m4a.duration > 10.0);

        // 6) Hover-scrub strip (ScrubStrips) on SDR clip
        let sdr = store.import_file(dir.join("sdr_h264_1080p30.mov"), None).expect("import SDR");
        let strip = store.build_scrub_strip(sdr.id).expect("build scrub strip");
        assert_eq!(strip.frames.len(), 24);
        assert!(strip.frame_at_fraction(0.5).unwrap().png_bytes.len() > 100);
    }

    #[test]
    fn source_color_curves_convert_hlg_pq_and_apple_log_accurately() {
        // Test white (235/255 sRGB ~ 0.83 linear) encoded into HLG / PQ / AppleLog comes back near expected range
        let red_lin = [0.5776, 0.0212, 0.0212];
        // Rec.709 -> Rec.2020 linear
        let m = [[0.6274, 0.3293, 0.0433], [0.0691, 0.9195, 0.0114], [0.0164, 0.0880, 0.8956]];
        let r2020 = [0, 1, 2].map(|i| m[i][0] * red_lin[0] + m[i][1] * red_lin[1] + m[i][2] * red_lin[2]);

        // AppleLog OETF -> SourceColor::AppleLog -> sRGB should recover red ~(200, 40, 40) within tight tolerance!
        let apple_oetf = |e: f64| {
            let (r0, rt, c, b, g, be) = (-0.05641088, 0.01, 47.28711236, 0.00964052, 0.08550479, 0.69336945);
            if e >= rt { g * (e + b).log2() + be } else if e >= r0 { c * (e - r0) * (e - r0) } else { 0.0 }
        };
        let enc = r2020.map(apple_oetf);
        let dec = SourceColor::AppleLog.convert_to_srgb(enc[0], enc[1], enc[2], CameraAdjust::default());
        let rgb = dec.map(|v| (v * 255.0).round());
        assert!((rgb[0] - 200.0).abs() <= 4.0 && (rgb[1] - 40.0).abs() <= 4.0 && (rgb[2] - 40.0).abs() <= 4.0,
            "AppleLog roundtrip red patch RGB={rgb:?}");

        // HLG diffuse white (0.75) maps smoothly into SDR without clipping
        let hlg_w = SourceColor::Hlg.convert_to_srgb(0.75, 0.75, 0.75, CameraAdjust::default());
        assert!(hlg_w[0] > 0.55 && hlg_w[0] < 0.85, "HLG diffuse white={hlg_w:?}");

        // PQ 203 nits (~0.58) maps into SDR without clipping
        let pq_w = SourceColor::Pq.convert_to_srgb(0.58, 0.58, 0.58, CameraAdjust::default());
        assert!(pq_w[0] > 0.55 && pq_w[0] < 0.85, "PQ 203-nit white={pq_w:?}");
    }
}
