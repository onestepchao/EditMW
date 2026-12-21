//! Port of `Engine/ReadGuard.swift`: coordinates background media indexing (scrub caches,
//! hover strips, waveforms, analysis) so they yield CPU/GPU/disk I/O while any timeline is playing.

use parking_lot::{Condvar, Mutex};

struct GateState {
    active_players: usize,
}

static GATE: (Mutex<GateState>, Condvar) = (Mutex::new(GateState { active_players: 0 }), Condvar::new());

pub struct PlaybackGate;

impl PlaybackGate {
    pub fn is_playing() -> bool {
        GATE.0.lock().active_players > 0
    }

    pub fn begin_playback() {
        GATE.0.lock().active_players += 1;
    }

    pub fn end_playback() {
        let mut st = GATE.0.lock();
        st.active_players = st.active_players.saturating_sub(1);
        if st.active_players == 0 {
            GATE.1.notify_all();
        }
    }

    /// Blocks the current background thread without polling while any timeline is actively playing.
    pub fn wait_until_idle() {
        let mut st = GATE.0.lock();
        while st.active_players > 0 {
            GATE.1.wait(&mut st);
        }
    }

    /// RAII guard that calls `begin_playback()` on creation and `end_playback()` on drop.
    pub fn enter() -> PlaybackGuard {
        Self::begin_playback();
        PlaybackGuard
    }
}

pub struct PlaybackGuard;

impl Drop for PlaybackGuard {
    fn drop(&mut self) {
        PlaybackGate::end_playback();
    }
}
