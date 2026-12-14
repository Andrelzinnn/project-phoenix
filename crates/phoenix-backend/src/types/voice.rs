use std::collections::{HashSet, VecDeque};

use phoenix_voice::connection::ConnStats;
use phoenix_model::Id;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VoiceStatus {
    #[default]
    Idle,
    AwaitingEndpoint,
    Connecting,
    Connected,
    Reconnecting,
    NoRoute,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    Connecting,
    Connected,
    Error,
}

impl VoiceStatus {
    pub fn label(self, video: bool) -> (&'static str, StatusKind) {
        match self {
            VoiceStatus::Connected if video => ("voice.video_connected", StatusKind::Connected),
            VoiceStatus::Connected => ("voice.connected", StatusKind::Connected),
            VoiceStatus::AwaitingEndpoint => ("voice.waiting_server", StatusKind::Connecting),
            VoiceStatus::Reconnecting => ("voice.connecting", StatusKind::Connecting),
            VoiceStatus::Connecting => ("voice.rtc_connecting", StatusKind::Connecting),
            VoiceStatus::NoRoute => ("voice.no_route", StatusKind::Error),
            VoiceStatus::Failed => ("voice.rtc_disconnected", StatusKind::Error),
            VoiceStatus::Idle => ("voice.disconnected", StatusKind::Error),
        }
    }

    pub fn from_disconnect(reason: &str) -> Self {
        if reason.contains("ip discovery") { VoiceStatus::NoRoute } else { VoiceStatus::Failed }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum VoiceUiEvent {
    Status(VoiceStatus),
    Ping(u32),
    Speaking { user: Id, speaking: bool },
    SpeakingFlags { user: Id, flags: u32 },
    Clients { users: Vec<Id>, connected: bool },
    Encryption(bool),
    PrivacyCode(Option<String>),
    Stats(ConnStats),
    Server { endpoint: String, mode: String },
    Error(String),
    Stream(StreamUiEvent),
    CameraFailed(MediaFailure),
    ScreenFailed(MediaFailure),
    InputDetected(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaFailure {
    NoDevice,
    NoFfmpeg,
    Other(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum StreamUiEvent {
    Live(Option<String>),
    Watching { key: String, on: bool },
    Preview { key: String, thumbnail: String },
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamSource {
    TestPattern,
    Portal(super::stream::SourceKind),
    #[cfg(windows)]
    Camera(String),
    #[cfg(windows)]
    Selected { target: phoenix_voice::media::desktop::Target, size: Option<(u32, u32)> },
}

impl StreamSource {
    pub fn is_camera(&self) -> bool {
        #[cfg(windows)]
        if matches!(self, StreamSource::Camera(_)) {
            return true;
        }
        false
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum VoiceControl {
    SetMute(bool),
    SetDeaf(bool),
    SetInputDevice(Option<String>),
    SetOutputDevice(Option<String>),
    SetSensitivity(Option<f32>),
    SetInputVolume(f32),
    SetOutputVolume(f32),
    SetUserVolume(Id, f32),
    SetNoiseSuppression(bool),
    SetNoiseCancellation(bool),
    SetVadKrisp(bool),
    SetEchoCancellation(bool),
    SetAgc(bool),
    SetPushToTalk(bool),
    SetPttKey(Option<String>),
    SetGlobalKeybinds(Vec<(String, String, String)>),
    SetPttPressed(bool),
    SetPriority(bool),
    SetPrioritySpeaker(Id, bool),
    SetPttDelay(u32),
    SetCamera(bool),
    SetCameraDevice(Option<String>),
    StartStream { source: StreamSource, resolution: u32, fps: u32, sound: bool },
    UpdateStreamQuality { resolution: u32, fps: u32, sound: bool },
    StopStream,
    WatchStream(String),
    WatchAfterJoin(String),
    StopWatching(String),
    SetStreamVolume(Id, f32),
    SetStreamMute(Id, bool),
}

pub const PING_HISTORY: usize = 40;
pub const PING_GOOD_MAX_MS: u32 = 250;
pub const PING_FAIR_MAX_MS: u32 = 500;

#[derive(Debug, Clone, Default)]
pub struct VoiceUi {
    pub status: VoiceStatus,
    pub ping_ms: Option<u32>,
    pub speaking: HashSet<Id>,
    pub e2ee: bool,
    pub last_error: Option<String>,
    pub ping_history: VecDeque<u32>,
    pub privacy_code: Option<String>,
    pub stats: ConnStats,
    pub endpoint: Option<String>,
    pub mode: Option<String>,
    pub own_stream: Option<String>,
    pub watching: std::collections::BTreeSet<String>,
    pub stream_error: Option<String>,
    pub input_detected: Option<bool>,
    pub input_detected_once: bool,
}

impl VoiceUi {
    pub fn apply(&mut self, ev: VoiceUiEvent) {
        match ev {
            VoiceUiEvent::Status(s) => {
                self.status = s;
                if matches!(s, VoiceStatus::Idle | VoiceStatus::Failed | VoiceStatus::NoRoute) {
                    self.speaking.clear();
                    self.ping_ms = None;
                    self.e2ee = false;
                    self.ping_history.clear();
                    self.privacy_code = None;
                    self.stats = ConnStats::default();
                    self.endpoint = None;
                    self.mode = None;
                    self.own_stream = None;
                    self.watching.clear();
                    self.input_detected = None;
                    self.input_detected_once = false;
                }
                if s == VoiceStatus::Connected {
                    self.last_error = None;
                }
            }
            VoiceUiEvent::Ping(p) => {
                self.ping_ms = Some(p);
                if self.ping_history.len() >= PING_HISTORY {
                    self.ping_history.pop_front();
                }
                self.ping_history.push_back(p);
            }
            VoiceUiEvent::PrivacyCode(c) => self.privacy_code = c,
            VoiceUiEvent::Stats(s) => self.stats = s,
            VoiceUiEvent::Server { endpoint, mode } => {
                self.endpoint = Some(endpoint);
                self.mode = Some(mode);
            }
            VoiceUiEvent::Speaking { user, speaking } => {
                if speaking {
                    self.speaking.insert(user);
                } else {
                    self.speaking.remove(&user);
                }
            }
            VoiceUiEvent::Encryption(on) => {
                self.e2ee = on;
                if !on {
                    self.privacy_code = None;
                }
            }
            VoiceUiEvent::Error(e) => self.last_error = Some(e),
            VoiceUiEvent::InputDetected(d) => {
                self.input_detected = Some(d);
                self.input_detected_once |= d;
            }
            VoiceUiEvent::SpeakingFlags { .. } | VoiceUiEvent::Clients { .. } | VoiceUiEvent::CameraFailed(_) | VoiceUiEvent::ScreenFailed(_) => {}
            VoiceUiEvent::Stream(e) => match e {
                StreamUiEvent::Live(k) => {
                    self.own_stream = k;
                    if self.own_stream.is_some() {
                        self.stream_error = None;
                    }
                }
                StreamUiEvent::Watching { key, on } => {
                    if on {
                        self.watching.insert(key);
                    } else {
                        self.watching.remove(&key);
                    }
                }
                StreamUiEvent::Preview { .. } => {}
                StreamUiEvent::Failed(e) => {
                    self.own_stream = None;
                    self.stream_error = Some(e);
                }
            },
        }
    }

    pub fn average_ping(&self) -> Option<u32> {
        let n = self.ping_history.len() as u32;
        (n > 0).then(|| self.ping_history.iter().sum::<u32>() / n)
    }

    pub fn inbound_loss_pct(&self) -> f32 {
        let s = self.stats;
        let total = s.packets_received + s.packets_lost;
        if total == 0 { 0. } else { s.packets_lost as f32 * 100. / total as f32 }
    }

    pub fn is_speaking(&self, user: Id) -> bool {
        self.speaking.contains(&user)
    }

    fn effective_ping(&self) -> Option<u32> {
        let n = self.ping_history.len().min(3);
        if n > 0 {
            let sum: u32 = self.ping_history.iter().rev().take(n).sum();
            Some(sum / n as u32)
        } else {
            self.ping_ms
        }
    }

    pub fn quality(&self) -> Quality {
        match self.effective_ping() {
            None => Quality::Unknown,
            Some(p) if p < PING_GOOD_MAX_MS => Quality::Good,
            Some(p) if p < PING_FAIR_MAX_MS => Quality::Fair,
            Some(_) => Quality::Bad,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Unknown,
    Good,
    Fair,
    Bad,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_labels_follow_the_client() {
        assert_eq!(VoiceStatus::Connected.label(false), ("voice.connected", StatusKind::Connected));
        assert_eq!(VoiceStatus::Connected.label(true), ("voice.video_connected", StatusKind::Connected));
        assert_eq!(VoiceStatus::AwaitingEndpoint.label(false).0, "voice.waiting_server");
        assert_eq!(VoiceStatus::Connecting.label(false), ("voice.rtc_connecting", StatusKind::Connecting));
        assert_eq!(VoiceStatus::Idle.label(false), ("voice.disconnected", StatusKind::Error));
        assert_eq!(VoiceStatus::from_disconnect("timed out: ip discovery"), VoiceStatus::NoRoute);
        assert_eq!(VoiceStatus::from_disconnect("gateway closed (code Some(4006)): session"), VoiceStatus::Failed);
        assert_eq!(VoiceStatus::Failed.label(false), ("voice.rtc_disconnected", StatusKind::Error));
    }

    #[test]
    fn ui_state_follows_events() {
        let mut v = VoiceUi::default();
        v.apply(VoiceUiEvent::Status(VoiceStatus::Connected));
        v.apply(VoiceUiEvent::Ping(42));
        v.apply(VoiceUiEvent::Speaking { user: Id(5), speaking: true });
        assert!(v.is_speaking(Id(5)));
        assert_eq!(v.quality(), Quality::Good);
        v.apply(VoiceUiEvent::Speaking { user: Id(5), speaking: false });
        assert!(!v.is_speaking(Id(5)));
        v.apply(VoiceUiEvent::Speaking { user: Id(6), speaking: true });
        v.apply(VoiceUiEvent::Status(VoiceStatus::Idle));
        assert!(v.speaking.is_empty() && v.ping_ms.is_none());
        for p in 0..50 {
            v.apply(VoiceUiEvent::Ping(p));
        }
        assert_eq!(v.ping_history.len(), PING_HISTORY);
        assert_eq!(v.average_ping(), Some((10..50).sum::<u32>() / 40));
        v.apply(VoiceUiEvent::Stats(ConnStats { packets_received: 90, packets_lost: 10, ..Default::default() }));
        assert!((v.inbound_loss_pct() - 10.).abs() < 0.01);
    }

    #[test]
    fn quality_uses_discord_thresholds_and_smooths_spikes() {
        let mut v = VoiceUi::default();
        assert_eq!(v.quality(), Quality::Unknown);

        v.apply(VoiceUiEvent::Ping(180));
        assert_eq!(v.quality(), Quality::Good);

        let mut smoothed = VoiceUi::default();
        for p in [40, 45, 300] {
            smoothed.apply(VoiceUiEvent::Ping(p));
        }
        assert_eq!(smoothed.quality(), Quality::Good);

        for p in [260, 280, 300] {
            smoothed.apply(VoiceUiEvent::Ping(p));
        }
        assert_eq!(smoothed.quality(), Quality::Fair);

        for p in [520, 540, 560] {
            smoothed.apply(VoiceUiEvent::Ping(p));
        }
        assert_eq!(smoothed.quality(), Quality::Bad);

        let direct = VoiceUi { ping_ms: Some(180), ..Default::default() };
        assert_eq!(direct.quality(), Quality::Good);
    }
}
