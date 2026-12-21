use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use editroom_audio::AudioEngine;
use editroom_media::{decode_audio_stereo, ScrubCache, VideoDecoder, YuvFrame};
use editroom_render::{Compositor, LayerPlacement, ViewportRect};
use parking_lot::{Condvar, Mutex};
use serde::Serialize;

struct TrackState {
    playing: bool,
    play_target_sec: f64,
    pending_exact_seek: Option<f64>,
    queue: VecDeque<YuvFrame>,
    exact_frame: Option<YuvFrame>,
    shutdown: bool,
}

struct TrackHandle {
    sync: Arc<(Mutex<TrackState>, Condvar)>,
    scrub: Arc<ScrubCache>,
    duration_sec: f64,
    fps: f64,
}

impl TrackHandle {
    fn spawn(path: PathBuf, render_wake: Arc<(Mutex<bool>, Condvar)>) -> Result<Self, String> {
        let scrub = Arc::new(ScrubCache::build(&path)?);
        let probe = VideoDecoder::open(&path, true)?;
        let info = probe.info().clone();
        drop(probe);

        let sync = Arc::new((
            Mutex::new(TrackState {
                playing: false,
                play_target_sec: 0.0,
                pending_exact_seek: Some(0.0),
                queue: VecDeque::with_capacity(6),
                exact_frame: None,
                shutdown: false,
            }),
            Condvar::new(),
        ));

        let sync_bg = Arc::clone(&sync);
        std::thread::Builder::new()
            .name(format!(
                "decode-{}",
                path.file_stem().and_then(|s| s.to_str()).unwrap_or("track")
            ))
            .spawn(move || decode_worker_loop(path, sync_bg, render_wake))
            .map_err(|e| e.to_string())?;

        let scrub_dur = scrub.duration_sec();
        Ok(Self {
            sync,
            scrub,
            duration_sec: info.duration_sec.max(scrub_dur).max(0.1),
            fps: info.fps,
        })
    }

    fn request_scrub(&self, time_sec: f64) {
        let (lock, cvar) = &*self.sync;
        let mut st = lock.lock();
        st.playing = false;
        st.queue.clear();
        st.exact_frame = None;
        st.pending_exact_seek = Some(time_sec);
        cvar.notify_one();
    }

    fn set_playing(&self, playing: bool, now_sec: f64) {
        let (lock, cvar) = &*self.sync;
        let mut st = lock.lock();
        st.playing = playing;
        st.play_target_sec = now_sec;
        if playing {
            st.pending_exact_seek = Some(now_sec);
        }
        cvar.notify_one();
    }

    fn best_frame_for(&self, time_sec: f64, playing: bool) -> Option<YuvFrame> {
        let (lock, cvar) = &*self.sync;
        let mut st = lock.lock();
        if playing {
            st.play_target_sec = time_sec;
            let frame_dur = 1.0 / self.fps.max(1.0);
            while st.queue.len() > 1 {
                let front_pts = st.queue[0].pts_sec;
                let next_pts = st.queue[1].pts_sec;
                if next_pts < front_pts {
                    if time_sec < 0.5 {
                        st.queue.pop_front();
                    }
                    break;
                }
                if next_pts <= time_sec + frame_dur * 0.35 {
                    st.queue.pop_front();
                } else {
                    break;
                }
            }
            if st.queue.len() < 4 {
                cvar.notify_one();
            }
            if let Some(front) = st.queue.front() {
                return Some(front.clone());
            }
        }

        if let Some(exact) = &st.exact_frame {
            return Some(exact.clone());
        }
        self.scrub.frame_at(time_sec)
    }
}

fn decode_worker_loop(
    path: PathBuf,
    sync: Arc<(Mutex<TrackState>, Condvar)>,
    render_wake: Arc<(Mutex<bool>, Condvar)>,
) {
    let Ok(mut dec) = VideoDecoder::open(&path, true) else {
        return;
    };

    loop {
        let (seek_req, want_play_fill) = {
            let (lock, cvar) = &*sync;
            let mut st = lock.lock();
            while !st.shutdown && st.pending_exact_seek.is_none() && (!st.playing || st.queue.len() >= 5) {
                cvar.wait(&mut st);
            }
            if st.shutdown {
                return;
            }
            let seek = st.pending_exact_seek.take();
            let fill = st.playing && st.queue.len() < 5;
            (seek, fill)
        };

        if let Some(target_sec) = seek_req {
            if let Ok(Some(frame)) = dec.decode_at(target_sec) {
                let (lock, _) = &*sync;
                let mut st = lock.lock();
                if st.pending_exact_seek.is_none() {
                    if st.playing {
                        st.queue.clear();
                        st.queue.push_back(frame.clone());
                    }
                    st.exact_frame = Some(frame);
                }
                let (rlock, rcvar) = &*render_wake;
                *rlock.lock() = true;
                rcvar.notify_one();
            }
            continue;
        }

        if want_play_fill {
            match dec.next_frame() {
                Ok(Some(frame)) => {
                    let (lock, _) = &*sync;
                    let mut st = lock.lock();
                    if st.playing && st.pending_exact_seek.is_none() {
                        st.queue.push_back(frame);
                    }
                    let (rlock, rcvar) = &*render_wake;
                    *rlock.lock() = true;
                    rcvar.notify_one();
                }
                Ok(None) => {
                    let _ = dec.seek_start();
                    if let Ok(Some(frame)) = dec.next_frame() {
                        let (lock, _) = &*sync;
                        let mut st = lock.lock();
                        if st.playing && st.pending_exact_seek.is_none() {
                            st.queue.push_back(frame);
                        }
                    }
                }
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct PreviewMetrics {
    pub playing: bool,
    pub position_sec: f64,
    pub duration_sec: f64,
    pub render_fps: f64,
    pub av_drift_ms: f64,
    pub last_scrub_ms: f64,
    pub dropped_frames: u64,
    pub gpu_adapter: String,
    pub audio_device: String,
    pub using_exact_4k: bool,
    pub frame_seq: u64,
}

struct RenderShared {
    viewport: ViewportRect,
    layer2_placement: LayerPlacement,
    force_rerender: bool,
    frame_seq: u64,
    /// Binary packet: `[seq_u64_le (8B), width_u32_le (4B), height_u32_le (4B), RGBA8...]`.
    latest_packet: Arc<Vec<u8>>,
    scrub_waiters: Vec<std::sync::mpsc::Sender<Arc<Vec<u8>>>>,
    metrics: PreviewMetrics,
    shutdown: bool,
}

pub struct PreviewEngine {
    audio: Arc<AudioEngine>,
    track0: TrackHandle,
    track1: TrackHandle,
    shared: Arc<Mutex<RenderShared>>,
    render_wake: Arc<(Mutex<bool>, Condvar)>,
}

impl PreviewEngine {
    pub fn start(media_dir: &Path) -> Result<Arc<Self>, String> {
        let clip0 = media_dir.join("sdr_h264_2160p30.mov");
        let clip1 = media_dir.join("layer2_h264_2160p30.mov");
        if !clip0.exists() || !clip1.exists() {
            return Err(format!(
                "test clips missing in {}; run scripts/make-test-media.ps1",
                media_dir.display()
            ));
        }

        let render_wake = Arc::new((Mutex::new(true), Condvar::new()));
        let wake0 = Arc::clone(&render_wake);
        let wake1 = Arc::clone(&render_wake);

        let (t0_res, t1_res) = std::thread::scope(|s| {
            let h0 = s.spawn(|| TrackHandle::spawn(clip0.clone(), wake0));
            let h1 = s.spawn(|| TrackHandle::spawn(clip1.clone(), wake1));
            (h0.join().unwrap(), h1.join().unwrap())
        });
        let track0 = t0_res?;
        let track1 = t1_res?;

        let duration_sec = track0.duration_sec.min(track1.duration_sec).max(1.0);
        let audio = Arc::new(AudioEngine::new(duration_sec));
        if let Ok(decoded_audio) = decode_audio_stereo(&clip1, audio.sample_rate()) {
            audio.set_clip(decoded_audio, Some(duration_sec));
        }

        let default_l2 = LayerPlacement {
            rect: [0.54, 0.48, 0.42, 0.42],
            opacity: 0.96,
            ..Default::default()
        };

        let shared = Arc::new(Mutex::new(RenderShared {
            viewport: ViewportRect {
                x: 300,
                y: 50,
                width: 820,
                height: 462,
            },
            layer2_placement: default_l2,
            force_rerender: true,
            frame_seq: 0,
            latest_packet: Arc::new(Vec::new()),
            scrub_waiters: Vec::new(),
            metrics: PreviewMetrics {
                playing: false,
                position_sec: 0.0,
                duration_sec,
                render_fps: 0.0,
                av_drift_ms: 0.0,
                last_scrub_ms: 0.0,
                dropped_frames: 0,
                gpu_adapter: String::new(),
                audio_device: audio.device_name().to_string(),
                using_exact_4k: false,
                frame_seq: 0,
            },
            shutdown: false,
        }));

        let engine = Arc::new(Self {
            audio,
            track0,
            track1,
            shared,
            render_wake,
        });

        let eng_bg = Arc::clone(&engine);
        std::thread::Builder::new()
            .name("wgpu-compositor".into())
            .spawn(move || eng_bg.render_loop())
            .map_err(|e| e.to_string())?;

        Ok(engine)
    }

    fn notify_render(&self) {
        let (lock, cvar) = &*self.render_wake;
        *lock.lock() = true;
        cvar.notify_one();
    }

    pub fn set_viewport(&self, viewport: ViewportRect) {
        {
            let mut sh = self.shared.lock();
            if sh.viewport.width != viewport.width || sh.viewport.height != viewport.height {
                sh.force_rerender = true;
            }
            sh.viewport = viewport;
        }
        self.notify_render();
    }

    pub fn viewport(&self) -> ViewportRect {
        self.shared.lock().viewport
    }

    pub fn set_layer2(&self, placement: LayerPlacement) {
        {
            let mut sh = self.shared.lock();
            sh.layer2_placement = placement;
            sh.force_rerender = true;
        }
        self.notify_render();
    }

    pub fn set_playing(&self, playing: bool) {
        if playing {
            let pos = self.audio.position_sec();
            self.track0.set_playing(true, pos);
            self.track1.set_playing(true, pos);
            self.audio.play();
        } else {
            self.audio.pause();
            let pos = self.audio.position_sec();
            self.track0.set_playing(false, pos);
            self.track1.set_playing(false, pos);
        }
        self.shared.lock().metrics.playing = playing;
        self.notify_render();
    }

    /// Scrubs to `time_sec`, immediately composites on `wgpu` using `ScrubCache`, and returns
    /// `(latency_ms, frame_packet)` while exact 4K decode settles asynchronously in background.
    pub fn scrub_and_packet(&self, time_sec: f64) -> (f64, Arc<Vec<u8>>) {
        let t0 = Instant::now();
        self.audio.pause();
        self.audio.seek(time_sec);
        let clamped = self.audio.position_sec();
        self.track0.request_scrub(clamped);
        self.track1.request_scrub(clamped);

        let (tx, rx) = std::sync::mpsc::channel();
        {
            let mut sh = self.shared.lock();
            sh.metrics.playing = false;
            sh.force_rerender = true;
            sh.scrub_waiters.push(tx);
        }
        self.notify_render();
        let pkt = rx
            .recv_timeout(Duration::from_millis(200))
            .unwrap_or_else(|_| Arc::new(Vec::new()));

        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.shared.lock().metrics.last_scrub_ms = ms;
        (ms, pkt)
    }

    pub fn pull_frame_if_newer(&self, client_seq: u64) -> Option<Arc<Vec<u8>>> {
        let sh = self.shared.lock();
        if sh.frame_seq > client_seq && !sh.latest_packet.is_empty() {
            Some(Arc::clone(&sh.latest_packet))
        } else {
            None
        }
    }

    pub fn record_scrub_ms(&self, ms: f64) {
        self.shared.lock().metrics.last_scrub_ms = ms;
    }

    pub fn metrics(&self) -> PreviewMetrics {
        let mut m = self.shared.lock().metrics.clone();
        m.position_sec = self.audio.position_sec();
        m.playing = self.audio.is_playing();
        m
    }

    fn render_loop(&self) {
        let mut comp = match Compositor::new_headless() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("Compositor::new_headless failed: {e}");
                return;
            }
        };

        self.shared.lock().metrics.gpu_adapter = comp.adapter_summary();

        let mut fps_window_start = Instant::now();
        let mut frames_in_window = 0u32;
        let mut last_presented_pts: Option<f64> = None;
        let mut last_f0_ptr = 0usize;
        let mut last_f1_ptr = 0usize;

        loop {
            let playing = self.audio.is_playing();
            if !playing {
                let (lock, cvar) = &*self.render_wake;
                let mut dirty = lock.lock();
                if !*dirty {
                    cvar.wait_for(&mut dirty, Duration::from_millis(40));
                }
                *dirty = false;
            } else {
                std::thread::sleep(Duration::from_millis(8));
            }

            let (viewport, l2_place, force, waiters, shutdown) = {
                let mut sh = self.shared.lock();
                let w = std::mem::take(&mut sh.scrub_waiters);
                let f = sh.force_rerender || !w.is_empty();
                sh.force_rerender = false;
                (sh.viewport, sh.layer2_placement, f, w, sh.shutdown)
            };
            if shutdown {
                return;
            }

            let now_sec = self.audio.position_sec();
            let f0 = self.track0.best_frame_for(now_sec, playing);
            let f1 = self.track1.best_frame_for(now_sec, playing);

            let p0_ptr = f0.as_ref().map(|f| Arc::as_ptr(&f.data) as usize).unwrap_or(0);
            let p1_ptr = f1.as_ref().map(|f| Arc::as_ptr(&f.data) as usize).unwrap_or(0);

            if !force && p0_ptr == last_f0_ptr && p1_ptr == last_f1_ptr {
                continue;
            }
            last_f0_ptr = p0_ptr;
            last_f1_ptr = p1_ptr;

            let p0 = LayerPlacement::default();
            let l0_arg = f0.as_ref().map(|f| (f, p0));
            let l1_arg = f1.as_ref().map(|f| (f, l2_place));

            // Cap preview render target at 1920x1080 (matching Mac Editroom viewer cap) while sampling full 4K inputs
            let (rt_w, rt_h) = cap_1080p(viewport.width, viewport.height);
            let Ok(mut body) = comp.render_frame_packet(rt_w, rt_h, l0_arg, l1_arg) else {
                continue;
            };

            let seq = {
                let mut sh = self.shared.lock();
                sh.frame_seq += 1;
                sh.frame_seq
            };

            // Prepend 8-byte `seq` to `[width_u32, height_u32, RGBA8...]` -> 16-byte header total
            let mut pkt = Vec::with_capacity(8 + body.len());
            pkt.extend_from_slice(&seq.to_le_bytes());
            pkt.append(&mut body);
            let arc_pkt = Arc::new(pkt);

            for waiter in waiters {
                let _ = waiter.send(Arc::clone(&arc_pkt));
            }

            let exact_4k = f0.as_ref().map(|f| f.width >= 3840).unwrap_or(false);
            let mut drift_ms = 0.0;
            if let Some(f) = &f0 {
                let dur = self.audio.duration_sec().max(0.1);
                let mut diff = f.pts_sec - now_sec;
                if diff > dur * 0.5 {
                    diff -= dur;
                } else if diff < -dur * 0.5 {
                    diff += dur;
                }
                drift_ms = diff * 1000.0;

                if playing {
                    if let Some(prev) = last_presented_pts {
                        let step = f.pts_sec - prev;
                        if step > 0.001 {
                            frames_in_window += 1;
                            let frame_interval = 1.0 / self.track0.fps.max(1.0);
                            if step > frame_interval * 1.85 && step < 1.0 {
                                let skipped = ((step / frame_interval).round() as u64).saturating_sub(1);
                                self.shared.lock().metrics.dropped_frames += skipped;
                            }
                            last_presented_pts = Some(f.pts_sec);
                        } else if step < -0.5 {
                            frames_in_window += 1;
                            last_presented_pts = Some(f.pts_sec);
                        }
                    } else {
                        last_presented_pts = Some(f.pts_sec);
                    }
                } else {
                    last_presented_pts = None;
                }
            }

            let win_elapsed = fps_window_start.elapsed().as_secs_f64();
            let mut sh = self.shared.lock();
            sh.latest_packet = arc_pkt;
            sh.metrics.frame_seq = seq;
            sh.metrics.position_sec = now_sec;
            sh.metrics.using_exact_4k = exact_4k;
            if playing {
                sh.metrics.av_drift_ms = drift_ms;
                if win_elapsed >= 0.5 {
                    sh.metrics.render_fps = frames_in_window as f64 / win_elapsed;
                    frames_in_window = 0;
                    fps_window_start = Instant::now();
                }
            }
        }
    }
}

fn cap_1080p(w: u32, h: u32) -> (u32, u32) {
    let w = w.max(64);
    let h = h.max(36);
    if w <= 1920 && h <= 1080 {
        return (w & !1, h & !1);
    }
    let scale = (1920.0 / w as f64).min(1080.0 / h as f64);
    let nw = ((w as f64 * scale).round() as u32).max(2) & !1;
    let nh = ((h as f64 * scale).round() as u32).max(2) & !1;
    (nw, nh)
}
