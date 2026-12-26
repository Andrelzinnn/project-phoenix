pub mod dsp;
#[cfg(feature = "opus")]
pub mod mixer;
#[cfg(feature = "audio")]
pub mod device;
#[cfg(feature = "audio")]
pub mod pulse;
#[cfg(feature = "audio")]
pub mod effects;
#[cfg(feature = "audio")]
pub mod qa_capture;
#[cfg(feature = "audio")]
pub mod processing;
pub mod ogg;
pub mod silence;
#[cfg(feature = "audio")]
pub mod voice_message;
#[cfg(feature = "audio")]
pub mod ogg_opus;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use std::sync::{Arc, Mutex, MutexGuard};

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn load_f32(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Ordering::Relaxed))
}

fn store_f32(a: &AtomicU32, v: f32) {
    a.store(v.to_bits(), Ordering::Relaxed);
}

pub const PRIORITY_SPEAKER_DUCKING: f32 = 0.1;
pub const STREAM_USER_BIT: u64 = 1 << 63;
pub const STREAM_DEFAULT_VOLUME: f32 = 0.18;

pub type InputWatchHook = dyn Fn(bool) + Send + Sync;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioDiagnostics {
    pub chain: String,
    pub avg_block_us: f32,
    pub load_pct: f32,
    pub latency_ms: f32,
    pub erle_db: Option<f32>,
}

pub struct AudioControl {
    muted: AtomicBool,
    deafened: AtomicBool,
    input_gain: AtomicU32,
    output_gain: AtomicU32,
    gate_automatic: AtomicBool,
    gate_threshold_db: AtomicU32,
    input_level_db: AtomicU32,
    user_volume: Mutex<HashMap<u64, f32>>,
    stream_volume: Mutex<HashMap<u64, f32>>,
    stream_muted: Mutex<HashSet<u64>>,
    priority_speakers: Mutex<HashSet<u64>>,
    noise_suppression: AtomicBool,
    noise_cancellation: AtomicBool,
    vad_use_krisp: AtomicBool,
    agc: AtomicBool,
    echo_cancellation: AtomicBool,
    push_to_talk: AtomicBool,
    ptt_pressed: AtomicBool,
    ptt_release_ms: AtomicU32,
    transmitting: AtomicBool,
    input_detected: AtomicU8,
    input_detected_once: AtomicBool,
    input_watch: Mutex<Option<Arc<InputWatchHook>>>,
    diagnostics: Mutex<AudioDiagnostics>,
    #[cfg(feature = "opus")]
    mic_tests: AtomicU32,
}

impl Default for AudioControl {
    fn default() -> Self {
        Self {
            muted: AtomicBool::new(false),
            deafened: AtomicBool::new(false),
            input_gain: AtomicU32::new(1.0f32.to_bits()),
            output_gain: AtomicU32::new(1.0f32.to_bits()),
            gate_automatic: AtomicBool::new(true),
            gate_threshold_db: AtomicU32::new((-50.0f32).to_bits()),
            input_level_db: AtomicU32::new((-100.0f32).to_bits()),
            user_volume: Mutex::new(HashMap::new()),
            stream_volume: Mutex::new(HashMap::new()),
            stream_muted: Mutex::new(HashSet::new()),
            priority_speakers: Mutex::new(HashSet::new()),
            noise_suppression: AtomicBool::new(false),
            noise_cancellation: AtomicBool::new(true),
            vad_use_krisp: AtomicBool::new(true),
            agc: AtomicBool::new(true),
            echo_cancellation: AtomicBool::new(true),
            push_to_talk: AtomicBool::new(false),
            ptt_pressed: AtomicBool::new(false),
            ptt_release_ms: AtomicU32::new(20),
            transmitting: AtomicBool::new(false),
            input_detected: AtomicU8::new(0),
            input_detected_once: AtomicBool::new(false),
            input_watch: Mutex::new(None),
            diagnostics: Mutex::new(AudioDiagnostics::default()),
            #[cfg(feature = "opus")]
            mic_tests: AtomicU32::new(0),
        }
    }
}

impl AudioControl {
    pub fn muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }
    pub fn set_muted(&self, v: bool) {
        self.muted.store(v, Ordering::Relaxed);
    }
    pub fn deafened(&self) -> bool {
        self.deafened.load(Ordering::Relaxed)
    }
    pub fn set_deafened(&self, v: bool) {
        self.deafened.store(v, Ordering::Relaxed);
    }
    pub fn input_gain(&self) -> f32 {
        load_f32(&self.input_gain)
    }
    pub fn set_input_gain(&self, v: f32) {
        store_f32(&self.input_gain, v.clamp(0.0, 2.0));
    }
    pub fn output_gain(&self) -> f32 {
        load_f32(&self.output_gain)
    }
    pub fn set_output_gain(&self, v: f32) {
        store_f32(&self.output_gain, v.clamp(0.0, 2.0));
    }
    pub fn gate_automatic(&self) -> bool {
        self.gate_automatic.load(Ordering::Relaxed)
    }
    pub fn gate_threshold_db(&self) -> f32 {
        load_f32(&self.gate_threshold_db)
    }
    pub fn set_gate(&self, threshold_db: Option<f32>) {
        self.gate_automatic.store(threshold_db.is_none(), Ordering::Relaxed);
        if let Some(t) = threshold_db {
            store_f32(&self.gate_threshold_db, t.clamp(-100.0, 0.0));
        }
    }
    pub fn input_level_db(&self) -> f32 {
        load_f32(&self.input_level_db)
    }
    pub fn set_input_level_db(&self, v: f32) {
        store_f32(&self.input_level_db, v);
    }
    pub fn user_volume(&self, user: u64) -> f32 {
        lock(&self.user_volume).get(&user).copied().unwrap_or(1.0)
    }
    pub fn set_user_volume(&self, user: u64, v: f32) {
        lock(&self.user_volume).insert(user, v.clamp(0.0, 2.0));
    }
    pub fn stream_volume(&self, owner: u64) -> f32 {
        lock(&self.stream_volume).get(&owner).copied().unwrap_or(STREAM_DEFAULT_VOLUME)
    }
    pub fn set_stream_volume(&self, owner: u64, v: f32) {
        lock(&self.stream_volume).insert(owner, v.clamp(0.0, 2.0));
    }
    pub fn stream_muted(&self, owner: u64) -> bool {
        lock(&self.stream_muted).contains(&owner)
    }
    pub fn set_stream_muted(&self, owner: u64, muted: bool) {
        let mut s = lock(&self.stream_muted);
        if muted {
            s.insert(owner);
        } else {
            s.remove(&owner);
        }
    }
    pub fn track_gain(&self, track: u64) -> f32 {
        if track & STREAM_USER_BIT != 0 {
            let owner = track & !STREAM_USER_BIT;
            return if self.stream_muted(owner) { 0.0 } else { self.stream_volume(owner) };
        }
        self.user_volume(track) * self.priority_gain(track)
    }
    pub fn set_priority_speaker(&self, user: u64, on: bool) {
        let mut s = lock(&self.priority_speakers);
        if on {
            s.insert(user);
        } else {
            s.remove(&user);
        }
    }
    pub fn clear_priority_speakers(&self) {
        lock(&self.priority_speakers).clear();
    }
    pub fn priority_gain(&self, user: u64) -> f32 {
        let s = lock(&self.priority_speakers);
        if user & STREAM_USER_BIT == 0 && !s.is_empty() && !s.contains(&user) { PRIORITY_SPEAKER_DUCKING } else { 1.0 }
    }
    pub fn noise_suppression(&self) -> bool {
        self.noise_suppression.load(Ordering::Relaxed)
    }
    pub fn set_noise_suppression(&self, v: bool) {
        self.noise_suppression.store(v, Ordering::Relaxed);
    }
    pub fn noise_cancellation(&self) -> bool {
        self.noise_cancellation.load(Ordering::Relaxed)
    }
    pub fn set_noise_cancellation(&self, v: bool) {
        self.noise_cancellation.store(v, Ordering::Relaxed);
    }
    pub fn vad_use_krisp(&self) -> bool {
        self.vad_use_krisp.load(Ordering::Relaxed)
    }
    pub fn set_vad_use_krisp(&self, v: bool) {
        self.vad_use_krisp.store(v, Ordering::Relaxed);
    }
    pub fn agc(&self) -> bool {
        self.agc.load(Ordering::Relaxed)
    }
    pub fn set_agc(&self, v: bool) {
        self.agc.store(v, Ordering::Relaxed);
    }
    pub fn echo_cancellation(&self) -> bool {
        self.echo_cancellation.load(Ordering::Relaxed)
    }
    pub fn set_echo_cancellation(&self, v: bool) {
        self.echo_cancellation.store(v, Ordering::Relaxed);
    }
    pub fn push_to_talk(&self) -> bool {
        self.push_to_talk.load(Ordering::Relaxed)
    }
    pub fn set_push_to_talk(&self, v: bool) {
        self.push_to_talk.store(v, Ordering::Relaxed);
    }
    pub fn ptt_pressed(&self) -> bool {
        self.ptt_pressed.load(Ordering::Relaxed)
    }
    pub fn set_ptt_pressed(&self, v: bool) {
        self.ptt_pressed.store(v, Ordering::Relaxed);
    }
    pub fn ptt_release_ms(&self) -> u32 {
        self.ptt_release_ms.load(Ordering::Relaxed)
    }
    pub fn set_ptt_release_ms(&self, v: u32) {
        self.ptt_release_ms.store(v.min(2000), Ordering::Relaxed);
    }
    pub fn transmitting(&self) -> bool {
        self.transmitting.load(Ordering::Relaxed)
    }
    pub fn set_transmitting(&self, v: bool) {
        self.transmitting.store(v, Ordering::Relaxed);
    }
    pub fn input_detected(&self) -> Option<bool> {
        match self.input_detected.load(Ordering::Relaxed) {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        }
    }
    pub fn input_detected_this_connection(&self) -> bool {
        self.input_detected_once.load(Ordering::Relaxed)
    }
    pub fn set_input_detected(&self, v: Option<bool>) {
        self.input_detected.store(match v { Some(true) => 1, Some(false) => 2, None => 0 }, Ordering::Relaxed);
        if v == Some(true) {
            self.input_detected_once.store(true, Ordering::Relaxed);
        }
        let hook = lock(&self.input_watch).clone();
        if let (Some(h), Some(d)) = (hook, v) {
            h(d);
        }
    }
    pub fn reset_input_detection(&self) {
        self.input_detected.store(0, Ordering::Relaxed);
        self.input_detected_once.store(false, Ordering::Relaxed);
    }
    pub fn set_input_watch(&self, hook: Option<Arc<InputWatchHook>>) {
        *lock(&self.input_watch) = hook;
    }
    pub fn diagnostics(&self) -> AudioDiagnostics {
        lock(&self.diagnostics).clone()
    }
    pub fn set_diagnostics(&self, d: AudioDiagnostics) {
        *lock(&self.diagnostics) = d;
    }
    #[cfg(feature = "opus")]
    fn mic_test_active(&self) -> bool {
        self.mic_tests.load(Ordering::Relaxed) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_speakers_duck_everyone_else() {
        let c = AudioControl::default();
        assert_eq!(c.priority_gain(2), 1.0);
        c.set_priority_speaker(1, true);
        assert_eq!(c.priority_gain(1), 1.0);
        assert_eq!(c.priority_gain(2), PRIORITY_SPEAKER_DUCKING);
        assert_eq!(c.priority_gain(2 | STREAM_USER_BIT), 1.0);
        c.set_priority_speaker(1, false);
        assert_eq!(c.priority_gain(2), 1.0);
        c.set_priority_speaker(3, true);
        c.clear_priority_speakers();
        assert_eq!(c.priority_gain(2), 1.0);
    }

    #[test]
    fn user_and_stream_volume_clamp_and_interact_with_priority_and_mute() {
        let c = AudioControl::default();
        assert_eq!(c.user_volume(10), 1.0);
        c.set_user_volume(10, -0.5);
        assert_eq!(c.user_volume(10), 0.0);
        c.set_user_volume(10, 3.0);
        assert_eq!(c.user_volume(10), 2.0);
        c.set_user_volume(10, 1.5);
        assert_eq!(c.track_gain(10), 1.5);

        c.set_priority_speaker(99, true);
        assert!((c.track_gain(10) - 1.5 * PRIORITY_SPEAKER_DUCKING).abs() < 1e-6);

        let stream_track = 10 | STREAM_USER_BIT;
        assert_eq!(c.track_gain(stream_track), STREAM_DEFAULT_VOLUME);
        c.set_stream_volume(10, 5.0);
        assert_eq!(c.track_gain(stream_track), 2.0);
        c.set_stream_volume(10, -1.0);
        assert_eq!(c.track_gain(stream_track), 0.0);
        c.set_stream_volume(10, 0.75);
        c.set_stream_muted(10, true);
        assert_eq!(c.track_gain(stream_track), 0.0);
        c.set_stream_muted(10, false);
        assert_eq!(c.track_gain(stream_track), 0.75);
    }

    #[test]
    fn gate_ptt_and_gain_controls_clamp_values() {
        let c = AudioControl::default();
        assert!(c.gate_automatic());
        c.set_gate(Some(-140.0));
        assert!(!c.gate_automatic());
        assert_eq!(c.gate_threshold_db(), -100.0);
        c.set_gate(Some(12.0));
        assert_eq!(c.gate_threshold_db(), 0.0);
        c.set_gate(Some(-38.0));
        assert_eq!(c.gate_threshold_db(), -38.0);
        c.set_gate(None);
        assert!(c.gate_automatic());
        assert_eq!(c.gate_threshold_db(), -38.0);

        c.set_ptt_release_ms(5000);
        assert_eq!(c.ptt_release_ms(), 2000);
        c.set_input_gain(-1.0);
        assert_eq!(c.input_gain(), 0.0);
        c.set_input_gain(4.0);
        assert_eq!(c.input_gain(), 2.0);
        c.set_output_gain(-0.2);
        assert_eq!(c.output_gain(), 0.0);
        c.set_output_gain(2.5);
        assert_eq!(c.output_gain(), 2.0);
    }
}
