use std::ffi::{c_char, c_int, c_void, CString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[repr(C)]
struct ErVideoDecoder {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn er_video_open(path: *const c_char, prefer_hw: c_int) -> *mut ErVideoDecoder;
    fn er_video_close(d: *mut ErVideoDecoder);
    fn er_video_info(
        d: *const ErVideoDecoder,
        out_w: *mut c_int,
        out_h: *mut c_int,
        out_fps: *mut f64,
        out_duration_sec: *mut f64,
        out_using_hw: *mut c_int,
    );
    fn er_video_seek_keyframe(d: *mut ErVideoDecoder, target_sec: f64) -> c_int;
    fn er_video_next_frame(
        d: *mut ErVideoDecoder,
        out_w: c_int,
        out_h: c_int,
        out_buf: *mut u8,
        out_pts_sec: *mut f64,
        out_pix_kind: *mut c_int,
        out_full_range: *mut c_int,
    ) -> c_int;
    fn er_video_decode_at(
        d: *mut ErVideoDecoder,
        target_sec: f64,
        out_w: c_int,
        out_h: c_int,
        out_buf: *mut u8,
        out_pts_sec: *mut f64,
        out_pix_kind: *mut c_int,
        out_full_range: *mut c_int,
    ) -> c_int;
    fn er_decode_audio_stereo_f32(
        path: *const c_char,
        target_rate: c_int,
        out_samples: *mut *mut f32,
        out_frames: *mut usize,
    ) -> c_int;
    fn er_free_buffer(ptr: *mut c_void);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelKind {
    /// Planar Y (w*h), U (w/2 * h/2), V (w/2 * h/2).
    I420 = 0,
    /// Planar Y (w*h), interleaved UV (w * h/2).
    Nv12 = 1,
    /// Packed straight-alpha RGBA8 (w * h * 4) for videos/images with transparency.
    Rgba = 2,
}

#[derive(Clone, Debug)]
pub struct YuvFrame {
    pub width: u32,
    pub height: u32,
    pub pts_sec: f64,
    pub kind: PixelKind,
    pub full_range: bool,
    pub data: Arc<Vec<u8>>,
}

impl YuvFrame {
    pub fn y_plane(&self) -> &[u8] {
        let y_len = (self.width * self.height) as usize;
        &self.data[..y_len]
    }

    pub fn u_or_uv_plane(&self) -> &[u8] {
        let y_len = (self.width * self.height) as usize;
        match self.kind {
            PixelKind::I420 => {
                let u_len = ((self.width / 2) * (self.height / 2)) as usize;
                &self.data[y_len..y_len + u_len]
            }
            PixelKind::Nv12 => {
                let uv_len = (self.width * (self.height / 2)) as usize;
                &self.data[y_len..y_len + uv_len]
            }
            PixelKind::Rgba => &[],
        }
    }

    pub fn v_plane(&self) -> Option<&[u8]> {
        match self.kind {
            PixelKind::I420 => {
                let y_len = (self.width * self.height) as usize;
                let u_len = ((self.width / 2) * (self.height / 2)) as usize;
                Some(&self.data[y_len + u_len..y_len + u_len * 2])
            }
            PixelKind::Nv12 | PixelKind::Rgba => None,
        }
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct VideoInfo {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration_sec: f64,
    pub using_hw: bool,
}

pub struct VideoDecoder {
    raw: *mut ErVideoDecoder,
    info: VideoInfo,
}

// SAFETY: Each `VideoDecoder` owns an independent `AVFormatContext` + `AVCodecContext` and is not aliased across threads concurrently without synchronization.
unsafe impl Send for VideoDecoder {}

impl VideoDecoder {
    pub fn open(path: impl AsRef<Path>, prefer_hw: bool) -> Result<Self, String> {
        let path_ref = path.as_ref();
        crate::ensure_supported_media_path(path_ref)?;
        let path_str = path_ref
            .to_str()
            .ok_or_else(|| format!("non-UTF8 path: {}", path_ref.display()))?;
        let c_path = CString::new(path_str).map_err(|e| e.to_string())?;

        // SAFETY: `c_path` is a valid NUL-terminated UTF-8 path.
        let raw = unsafe { er_video_open(c_path.as_ptr(), i32::from(prefer_hw)) };
        if raw.is_null() {
            return Err(format!("failed to open video decoder for {}", path_ref.display()));
        }

        let (mut w, mut h, mut using_hw) = (0, 0, 0);
        let (mut fps, mut dur) = (0.0, 0.0);
        unsafe {
            er_video_info(raw, &mut w, &mut h, &mut fps, &mut dur, &mut using_hw);
        }

        Ok(Self {
            raw,
            info: VideoInfo {
                path: path_ref.to_path_buf(),
                width: (w.max(2) as u32) & !1,
                height: (h.max(2) as u32) & !1,
                fps: if fps > 0.5 { fps } else { 30.0 },
                duration_sec: dur.max(0.0),
                using_hw: using_hw != 0,
            },
        })
    }

    pub fn info(&self) -> &VideoInfo {
        &self.info
    }

    pub fn seek_start(&mut self) -> Result<(), String> {
        let rc = unsafe { er_video_seek_keyframe(self.raw, 0.0) };
        if rc < 0 {
            Err("failed to seek video to start".into())
        } else {
            Ok(())
        }
    }

    pub fn next_frame(&mut self) -> Result<Option<YuvFrame>, String> {
        self.next_frame_scaled(self.info.width, self.info.height)
    }

    pub fn next_frame_scaled(&mut self, out_w: u32, out_h: u32) -> Result<Option<YuvFrame>, String> {
        let w = (out_w.max(2)) & !1;
        let h = (out_h.max(2)) & !1;
        let max_byte_len = (w as usize) * (h as usize) * 4;
        let mut buf = vec![0u8; max_byte_len + 64];
        let mut pts = 0.0;
        let mut pix_kind = 0;
        let mut full_range = 0;

        let rc = unsafe {
            er_video_next_frame(
                self.raw,
                w as c_int,
                h as c_int,
                buf.as_mut_ptr(),
                &mut pts,
                &mut pix_kind,
                &mut full_range,
            )
        };
        if rc == 0 {
            return Ok(None);
        }
        if rc < 0 {
            return Err(format!("video decode failed (code {rc})"));
        }
        let kind = match pix_kind {
            1 => PixelKind::Nv12,
            2 => PixelKind::Rgba,
            _ => PixelKind::I420,
        };
        let actual_len = if kind == PixelKind::Rgba {
            max_byte_len
        } else {
            (w as usize) * (h as usize) * 3 / 2
        };
        buf.truncate(actual_len);
        Ok(Some(YuvFrame {
            width: w,
            height: h,
            pts_sec: pts,
            kind,
            full_range: full_range != 0,
            data: Arc::new(buf),
        }))
    }

    pub fn decode_at(&mut self, target_sec: f64) -> Result<Option<YuvFrame>, String> {
        self.decode_at_scaled(target_sec, self.info.width, self.info.height)
    }

    pub fn decode_at_scaled(
        &mut self,
        target_sec: f64,
        out_w: u32,
        out_h: u32,
    ) -> Result<Option<YuvFrame>, String> {
        let w = (out_w.max(2)) & !1;
        let h = (out_h.max(2)) & !1;
        let max_byte_len = (w as usize) * (h as usize) * 4;
        let mut buf = vec![0u8; max_byte_len + 64];
        let mut pts = 0.0;
        let mut pix_kind = 0;
        let mut full_range = 0;

        let rc = unsafe {
            er_video_decode_at(
                self.raw,
                target_sec,
                w as c_int,
                h as c_int,
                buf.as_mut_ptr(),
                &mut pts,
                &mut pix_kind,
                &mut full_range,
            )
        };
        if rc == 0 {
            return Ok(None);
        }
        if rc < 0 {
            return Err(format!("decode_at({target_sec:.3}) failed (code {rc})"));
        }
        let kind = match pix_kind {
            1 => PixelKind::Nv12,
            2 => PixelKind::Rgba,
            _ => PixelKind::I420,
        };
        let actual_len = if kind == PixelKind::Rgba {
            max_byte_len
        } else {
            (w as usize) * (h as usize) * 3 / 2
        };
        buf.truncate(actual_len);
        Ok(Some(YuvFrame {
            width: w,
            height: h,
            pts_sec: pts,
            kind,
            full_range: full_range != 0,
            data: Arc::new(buf),
        }))
    }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { er_video_close(self.raw) };
            self.raw = std::ptr::null_mut();
        }
    }
}

#[derive(Clone)]
pub struct DecodedAudio {
    pub sample_rate: u32,
    /// Interleaved stereo `[L, R, L, R, ...]`.
    pub samples: Arc<Vec<f32>>,
}

impl DecodedAudio {
    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }

    pub fn duration_sec(&self) -> f64 {
        self.frames() as f64 / self.sample_rate.max(1) as f64
    }
}

pub fn decode_audio_stereo(path: impl AsRef<Path>, sample_rate: u32) -> Result<DecodedAudio, String> {
    let path_ref = path.as_ref();
    crate::ensure_supported_media_path(path_ref)?;
    let path_str = path_ref
        .to_str()
        .ok_or_else(|| format!("non-UTF8 path: {}", path_ref.display()))?;
    let c_path = CString::new(path_str).map_err(|e| e.to_string())?;

    let mut ptr: *mut f32 = std::ptr::null_mut();
    let mut frames: usize = 0;
    let rc = unsafe {
        er_decode_audio_stereo_f32(c_path.as_ptr(), sample_rate as c_int, &mut ptr, &mut frames)
    };
    if rc < 0 || ptr.is_null() {
        return Err(format!("failed to decode audio from {}", path_ref.display()));
    }

    let len = frames * 2;
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    let vec = slice.to_vec();
    unsafe { er_free_buffer(ptr as *mut c_void) };

    Ok(DecodedAudio {
        sample_rate,
        samples: Arc::new(vec),
    })
}
