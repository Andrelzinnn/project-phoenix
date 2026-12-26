use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use super::{EncodedVideo, VideoEncoder, VideoFrame};
use crate::codec::{Codec, H264Profile, VideoEncoderConfig};
use crate::rtp::h264;
use crate::{Error, Result};

pub const FFMPEG_ENV: &str = "PHOENIX_FFMPEG";
const MISS_COOLDOWN: Duration = Duration::from_secs(2);

static VERIFIED_FFMPEG: OnceLock<PathBuf> = OnceLock::new();
static LAST_FFMPEG_MISS: Mutex<Option<Instant>> = Mutex::new(None);

fn push_unique(out: &mut Vec<PathBuf>, p: PathBuf) {
    if !p.as_os_str().is_empty() && !out.contains(&p) {
        out.push(p);
    }
}

fn collect_winget_ffmpeg(packages_dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(packages_dir) else { return };
    let mut pkgs: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().to_ascii_lowercase().contains("ffmpeg"))
        .map(|e| e.path())
        .collect();
    pkgs.sort();
    for pkg in pkgs {
        push_unique(out, pkg.join("ffmpeg.exe"));
        push_unique(out, pkg.join("bin").join("ffmpeg.exe"));
        if let Ok(children) = std::fs::read_dir(&pkg) {
            let mut subdirs: Vec<PathBuf> = children.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            subdirs.sort();
            for child in subdirs {
                push_unique(out, child.join("bin").join("ffmpeg.exe"));
            }
        }
    }
}

pub fn candidate_paths(
    env_override: Option<&Path>,
    exe_path: Option<&Path>,
    local_app_data: Option<&Path>,
    app_data: Option<&Path>,
    user_profile: Option<&Path>,
    windows_layout: bool,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let bin = if windows_layout { "ffmpeg.exe" } else { "ffmpeg" };
    if let Some(p) = env_override.filter(|p| !p.as_os_str().is_empty()) {
        push_unique(&mut out, p.to_path_buf());
    }
    if let Some(dir) = exe_path.and_then(Path::parent) {
        push_unique(&mut out, dir.join(bin));
        push_unique(&mut out, dir.join("bin").join(bin));
    }
    if windows_layout {
        if let Some(local) = local_app_data.filter(|p| !p.as_os_str().is_empty()) {
            push_unique(&mut out, local.join("discord-phoenix").join("bin").join("ffmpeg.exe"));
            push_unique(&mut out, local.join("discord-phoenix").join("ffmpeg.exe"));
            push_unique(&mut out, local.join("Microsoft").join("WinGet").join("Links").join("ffmpeg.exe"));
            collect_winget_ffmpeg(&local.join("Microsoft").join("WinGet").join("Packages"), &mut out);
        }
        if let Some(roaming) = app_data.filter(|p| !p.as_os_str().is_empty()) {
            push_unique(&mut out, roaming.join("discord-phoenix").join("bin").join("ffmpeg.exe"));
        }
        if let Some(home) = user_profile.filter(|p| !p.as_os_str().is_empty()) {
            push_unique(&mut out, home.join("scoop").join("shims").join("ffmpeg.exe"));
            push_unique(&mut out, home.join("scoop").join("apps").join("ffmpeg").join("current").join("bin").join("ffmpeg.exe"));
        }
        push_unique(&mut out, PathBuf::from(r"C:\ProgramData\chocolatey\bin\ffmpeg.exe"));
        push_unique(&mut out, PathBuf::from(r"C:\ffmpeg\bin\ffmpeg.exe"));
    }
    push_unique(&mut out, PathBuf::from(bin));
    out
}

fn runtime_candidates() -> Vec<PathBuf> {
    let env_override = std::env::var_os(FFMPEG_ENV).map(PathBuf::from);
    let exe_path = std::env::current_exe().ok();
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let app_data = std::env::var_os("APPDATA").map(PathBuf::from);
    let user_profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    candidate_paths(
        env_override.as_deref(),
        exe_path.as_deref(),
        local_app_data.as_deref(),
        app_data.as_deref(),
        user_profile.as_deref(),
        cfg!(windows),
    )
}

fn make_command(bin: &Path) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

fn spawn_check(bin: &Path) -> bool {
    if bin.components().count() > 1 && !bin.is_file() {
        return false;
    }
    make_command(bin)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn ffmpeg_command() -> Command {
    if let Some(bin) = VERIFIED_FFMPEG.get() {
        return make_command(bin);
    }
    let fallback = runtime_candidates()
        .into_iter()
        .find(|p| p.components().count() > 1 && p.is_file())
        .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" }));
    make_command(&fallback)
}

pub fn available() -> bool {
    if VERIFIED_FFMPEG.get().is_some() {
        return true;
    }
    if let Ok(guard) = LAST_FFMPEG_MISS.lock()
        && guard.is_some_and(|t| t.elapsed() < MISS_COOLDOWN)
    {
        return false;
    }
    for cand in runtime_candidates() {
        if spawn_check(&cand) {
            let _ = VERIFIED_FFMPEG.set(cand);
            return true;
        }
    }
    if let Ok(mut guard) = LAST_FFMPEG_MISS.lock() {
        *guard = Some(Instant::now());
    }
    false
}

pub fn split_access_units(buf: &mut Vec<u8>, out: &mut Vec<Vec<u8>>) {
    let aud = [0u8, 0, 0, 1, 9];
    let mut starts = Vec::new();
    let mut i = 0;
    while i + aud.len() <= buf.len() {
        if buf[i..i + aud.len()] == aud {
            starts.push(i);
            i += aud.len();
        } else {
            i += 1;
        }
    }
    if starts.len() < 2 {
        return;
    }
    for w in starts.windows(2) {
        out.push(buf[w[0]..w[1]].to_vec());
    }
    let last = *starts.last().unwrap_or(&0);
    buf.drain(..last);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HwH264Encoder {
    Vaapi,
    Nvenc,
    Amf,
    Mf,
    VideoToolbox,
}

impl HwH264Encoder {
    pub fn ffmpeg_name(self) -> &'static str {
        match self {
            Self::Vaapi => "h264_vaapi",
            Self::Nvenc => "h264_nvenc",
            Self::Amf => "h264_amf",
            Self::Mf => "h264_mf",
            Self::VideoToolbox => "h264_videotoolbox",
        }
    }

    fn from_env(val: &str) -> Option<Self> {
        match val.to_ascii_lowercase().as_str() {
            "vaapi" | "h264_vaapi" => Some(Self::Vaapi),
            "nvenc" | "h264_nvenc" => Some(Self::Nvenc),
            "amf" | "h264_amf" => Some(Self::Amf),
            "mf" | "h264_mf" => Some(Self::Mf),
            "videotoolbox" | "h264_videotoolbox" => Some(Self::VideoToolbox),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EncoderSupport {
    pub h264_hw: Option<HwH264Encoder>,
    pub libx264: bool,
    pub libvpx: bool,
}

pub fn parse_encoder_list_for(out: &str, platform: &str, vaapi_device_present: bool) -> EncoderSupport {
    let mut e = EncoderSupport::default();
    let mut found_vaapi = false;
    let mut found_nvenc = false;
    let mut found_amf = false;
    let mut found_mf = false;
    let mut found_vt = false;
    for line in out.lines() {
        let mut parts = line.split_whitespace();
        let (Some(flags), Some(name)) = (parts.next(), parts.next()) else { continue };
        if !flags.starts_with('V') {
            continue;
        }
        match name {
            "libx264" => e.libx264 = true,
            "libvpx" => e.libvpx = true,
            "h264_vaapi" => found_vaapi = true,
            "h264_nvenc" => found_nvenc = true,
            "h264_amf" => found_amf = true,
            "h264_mf" => found_mf = true,
            "h264_videotoolbox" => found_vt = true,
            _ => {}
        }
    }
    e.h264_hw = match platform {
        "linux" => {
            if found_vaapi && vaapi_device_present {
                Some(HwH264Encoder::Vaapi)
            } else if found_nvenc {
                Some(HwH264Encoder::Nvenc)
            } else {
                None
            }
        }
        "windows" => {
            if found_nvenc {
                Some(HwH264Encoder::Nvenc)
            } else if found_amf {
                Some(HwH264Encoder::Amf)
            } else if found_mf {
                Some(HwH264Encoder::Mf)
            } else {
                None
            }
        }
        "macos" => found_vt.then_some(HwH264Encoder::VideoToolbox),
        _ => None,
    };
    e
}

pub fn parse_encoder_list(out: &str) -> EncoderSupport {
    let vaapi_dev = std::path::Path::new("/dev/dri/renderD128").exists();
    parse_encoder_list_for(out, std::env::consts::OS, vaapi_dev)
}

pub fn encoder_support() -> &'static EncoderSupport {
    static S: OnceLock<EncoderSupport> = OnceLock::new();
    S.get_or_init(|| {
        ffmpeg_command()
            .args(["-hide_banner", "-encoders"])
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| parse_encoder_list(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default()
    })
}

pub fn selected_hw_h264() -> Option<HwH264Encoder> {
    match std::env::var("PHOENIX_VIDEO_HWENCODE") {
        Ok(v) if v.is_empty() || v == "none" || v == "0" => None,
        Ok(v) => HwH264Encoder::from_env(&v),
        Err(_) => encoder_support().h264_hw,
    }
}

pub fn h264_encode_args(config: &VideoEncoderConfig, hw: Option<HwH264Encoder>) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error"].into_iter().map(String::from).collect();
    if hw == Some(HwH264Encoder::Vaapi) {
        a.extend(["-vaapi_device".into(), "/dev/dri/renderD128".into()]);
    }
    a.extend([
        "-f".into(),
        "rawvideo".into(),
        "-pix_fmt".into(),
        "rgba".into(),
        "-s".into(),
        format!("{}x{}", config.width, config.height),
        "-r".into(),
        config.fps.to_string(),
        "-i".into(),
        "-".into(),
    ]);
    let profile = match config.h264_profile.unwrap_or(H264Profile::ConstrainedBaseline) {
        H264Profile::ConstrainedBaseline => "baseline",
        H264Profile::Main => "main",
    };
    let gop = config.keyframe_interval.max(1).to_string();
    match hw {
        None => {
            a.extend([
                "-c:v".into(),
                "libx264".into(),
                "-preset".into(),
                "ultrafast".into(),
                "-tune".into(),
                "zerolatency".into(),
                "-profile:v".into(),
                profile.into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-bf".into(),
                "0".into(),
                "-g".into(),
                gop,
            ]);
            a.extend(x264_rate_args(config));
            a.extend([
                "-x264-params".into(),
                format!("aud=1:repeat-headers=1:sliced-threads=0:threads={}", x264_threads(config.width, config.height, config.fps)),
            ]);
        }
        Some(HwH264Encoder::Vaapi) => {
            let vaapi_profile = if profile == "baseline" { "constrained_baseline" } else { "main" };
            a.extend([
                "-vf".into(),
                "format=nv12,hwupload".into(),
                "-c:v".into(),
                "h264_vaapi".into(),
                "-profile:v".into(),
                vaapi_profile.into(),
                "-bf".into(),
                "0".into(),
                "-g".into(),
                gop,
                "-aud".into(),
                "1".into(),
            ]);
            a.extend(x264_rate_args(config));
        }
        Some(HwH264Encoder::Nvenc) => {
            a.extend([
                "-c:v".into(),
                "h264_nvenc".into(),
                "-preset".into(),
                "p1".into(),
                "-tune".into(),
                "ull".into(),
                "-rc".into(),
                "cbr".into(),
                "-profile:v".into(),
                profile.into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-bf".into(),
                "0".into(),
                "-g".into(),
                gop,
                "-aud".into(),
                "1".into(),
            ]);
            a.extend(x264_rate_args(config));
        }
        Some(HwH264Encoder::Amf) => {
            a.extend([
                "-c:v".into(),
                "h264_amf".into(),
                "-usage".into(),
                "ultralowlatency".into(),
                "-profile:v".into(),
                profile.into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-bf".into(),
                "0".into(),
                "-g".into(),
                gop,
                "-aud".into(),
                "1".into(),
            ]);
            a.extend(x264_rate_args(config));
        }
        Some(HwH264Encoder::Mf) => {
            a.extend([
                "-c:v".into(),
                "h264_mf".into(),
                "-rate_control".into(),
                "cbr".into(),
                "-pix_fmt".into(),
                "nv12".into(),
                "-g".into(),
                gop,
            ]);
            a.extend(x264_rate_args(config));
        }
        Some(HwH264Encoder::VideoToolbox) => {
            a.extend([
                "-c:v".into(),
                "h264_videotoolbox".into(),
                "-realtime".into(),
                "true".into(),
                "-profile:v".into(),
                profile.into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-bf".into(),
                "0".into(),
                "-g".into(),
                gop,
            ]);
            a.extend(x264_rate_args(config));
        }
    }
    a.extend(["-f".into(), "h264".into(), "-".into()]);
    a
}

pub struct FfmpegH264 {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: mpsc::Receiver<Vec<u8>>,
    config: VideoEncoderConfig,
    frames: u64,
    pending: AccessUnitQueue,
    hw: Option<HwH264Encoder>,
}

#[derive(Default)]
pub struct AccessUnitQueue {
    pts: VecDeque<u64>,
    units: VecDeque<Vec<u8>>,
}

impl AccessUnitQueue {
    pub fn submitted(&mut self, pts_us: u64) {
        self.pts.push_back(pts_us);
    }

    pub fn received(&mut self, au: Vec<u8>) {
        self.units.push_back(au);
    }

    pub fn next(&mut self, fallback_pts: u64) -> Option<EncodedVideo> {
        let data = self.units.pop_front()?;
        let pts_us = self.pts.pop_front().unwrap_or(fallback_pts);
        Some(EncodedVideo { codec: Codec::H264, keyframe: h264::is_keyframe(&data), data, pts_us })
    }

    pub fn drain(&mut self) -> Vec<EncodedVideo> {
        let mut out = Vec::new();
        while let Some(e) = self.next(0) {
            out.push(e);
        }
        out
    }
}

pub fn x264_threads(width: u32, height: u32, fps: u32) -> u32 {
    if u64::from(width) * u64::from(height) * u64::from(fps) <= 1920 * 1080 * 60 { 1 } else { 2 }
}

pub fn x264_rate_args(config: &VideoEncoderConfig) -> Vec<String> {
    let max = (config.bitrate_bps / 1000).max(100);
    let min = (config.min_bitrate_bps / 1000).min(max);
    vec!["-b:v".into(), format!("{max}k"), "-minrate".into(), format!("{min}k"), "-maxrate".into(), format!("{max}k"), "-bufsize".into(), format!("{}k", max * 2)]
}

impl FfmpegH264 {
    pub fn spawn(config: &VideoEncoderConfig) -> Result<Self> {
        let hw = selected_hw_h264();
        match Self::spawn_with(config, hw) {
            Ok(enc) => Ok(enc),
            Err(e) if hw.is_some() => {
                tracing::warn!(encoder = ?hw, error = %e, "ffmpeg hw h264 encoder unavailable, falling back to libx264");
                Self::spawn_with(config, None)
            }
            Err(e) => Err(e),
        }
    }

    pub fn spawn_with(config: &VideoEncoderConfig, hw: Option<HwH264Encoder>) -> Result<Self> {
        let mut child = ffmpeg_command()
            .args(h264_encode_args(config, hw))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Error::Encoder(format!("ffmpeg: {e}")))?;
        let stdin = child.stdin.take();
        let mut stdout = child.stdout.take().ok_or(Error::Encoder("ffmpeg stdout".into()))?;
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("phoenix-h264-out".into())
            .spawn(move || {
                let mut buf = Vec::new();
                let mut chunk = vec![0u8; 64 * 1024];
                let mut aus = Vec::new();
                while let Ok(n) = stdout.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    split_access_units(&mut buf, &mut aus);
                    for au in aus.drain(..) {
                        if tx.send(au).is_err() {
                            return;
                        }
                    }
                }
                if !buf.is_empty() {
                    let _ = tx.send(buf);
                }
            })
            .map_err(Error::Io)?;
        Ok(Self { child, stdin, rx, config: config.clone(), frames: 0, pending: AccessUnitQueue::default(), hw })
    }
}

impl Drop for FfmpegH264 {
    fn drop(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl VideoEncoder for FfmpegH264 {
    fn codec(&self) -> Codec {
        Codec::H264
    }

    fn encode(&mut self, frame: &VideoFrame, force_keyframe: bool) -> Result<Option<EncodedVideo>> {
        if frame.width != self.config.width || frame.height != self.config.height {
            return Err(Error::Encoder("frame size changed".into()));
        }
        if force_keyframe && self.frames > 0 {
            let hw = self.hw;
            *self = match Self::spawn_with(&self.config, hw) {
                Ok(enc) => enc,
                Err(e) if hw.is_some() => {
                    tracing::warn!(encoder = ?hw, error = %e, "ffmpeg hw h264 respawn failed, falling back to libx264");
                    Self::spawn_with(&self.config, None)?
                }
                Err(e) => return Err(e),
            };
        }
        let write_res = self.stdin.as_mut().ok_or_else(|| Error::Encoder("ffmpeg closed".into())).and_then(|stdin| {
            stdin.write_all(&frame.data).map_err(|e| Error::Encoder(format!("ffmpeg write: {e}")))
        });
        if let Err(e) = write_res {
            if self.hw.is_some() {
                tracing::warn!(encoder = ?self.hw, error = %e, "ffmpeg hw h264 write failed, falling back to libx264");
                *self = Self::spawn_with(&self.config, None)?;
                let stdin = self.stdin.as_mut().ok_or_else(|| Error::Encoder("ffmpeg closed".into()))?;
                stdin.write_all(&frame.data).map_err(|e| Error::Encoder(format!("ffmpeg write: {e}")))?;
            } else {
                return Err(e);
            }
        }
        self.frames += 1;
        self.pending.submitted(frame.pts_us);
        while let Ok(au) = self.rx.try_recv() {
            self.pending.received(au);
        }
        Ok(self.pending.next(frame.pts_us))
    }

    fn drain(&mut self) -> Vec<EncodedVideo> {
        while let Ok(au) = self.rx.try_recv() {
            self.pending.received(au);
        }
        self.pending.drain()
    }

    fn set_bitrate(&mut self, bps: u32) -> Result<()> {
        self.config.bitrate_bps = bps.max(self.config.min_bitrate_bps);
        Ok(())
    }
}

pub fn vp8_is_keyframe(payload: &[u8]) -> bool {
    payload.first().is_some_and(|b| b & 1 == 0)
}

pub struct FfmpegVp8 {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: mpsc::Receiver<Vec<u8>>,
    config: VideoEncoderConfig,
    frames: u64,
    pts: VecDeque<u64>,
    units: VecDeque<Vec<u8>>,
}

impl FfmpegVp8 {
    pub fn spawn(config: &VideoEncoderConfig) -> Result<Self> {
        let mut child = ffmpeg_command()
            .args(["-hide_banner", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s"])
            .arg(format!("{}x{}", config.width, config.height))
            .args(["-r", &config.fps.to_string(), "-i", "-", "-c:v", "libvpx", "-deadline", "realtime", "-cpu-used", "8"])
            .args(["-lag-in-frames", "0", "-error-resilient", "1", "-pix_fmt", "yuv420p"])
            .args(["-g", &config.keyframe_interval.max(1).to_string()])
            .args(x264_rate_args(config))
            .args(["-f", "ivf", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Error::Encoder(format!("ffmpeg vp8: {e}")))?;
        let stdin = child.stdin.take();
        let mut stdout = child.stdout.take().ok_or(Error::Encoder("ffmpeg vp8 stdout".into()))?;
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("phoenix-vp8-out".into())
            .spawn(move || {
                let mut hdr = [0u8; 32];
                if stdout.read_exact(&mut hdr).is_err() {
                    return;
                }
                let mut fh = [0u8; 12];
                while stdout.read_exact(&mut fh).is_ok() {
                    let n = u32::from_le_bytes([fh[0], fh[1], fh[2], fh[3]]) as usize;
                    if n == 0 || n > 16 * 1024 * 1024 {
                        break;
                    }
                    let mut payload = vec![0u8; n];
                    if stdout.read_exact(&mut payload).is_err() {
                        break;
                    }
                    if tx.send(payload).is_err() {
                        return;
                    }
                }
            })
            .map_err(Error::Io)?;
        Ok(Self { child, stdin, rx, config: config.clone(), frames: 0, pts: VecDeque::new(), units: VecDeque::new() })
    }

    fn next_encoded(&mut self, fallback_pts: u64) -> Option<EncodedVideo> {
        let data = self.units.pop_front()?;
        let pts_us = self.pts.pop_front().unwrap_or(fallback_pts);
        Some(EncodedVideo { codec: Codec::Vp8, keyframe: vp8_is_keyframe(&data), data, pts_us })
    }
}

impl Drop for FfmpegVp8 {
    fn drop(&mut self) {
        self.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl VideoEncoder for FfmpegVp8 {
    fn codec(&self) -> Codec {
        Codec::Vp8
    }

    fn encode(&mut self, frame: &VideoFrame, force_keyframe: bool) -> Result<Option<EncodedVideo>> {
        if frame.width != self.config.width || frame.height != self.config.height {
            return Err(Error::Encoder("frame size changed".into()));
        }
        if force_keyframe && self.frames > 0 {
            *self = Self::spawn(&self.config)?;
        }
        let stdin = self.stdin.as_mut().ok_or_else(|| Error::Encoder("ffmpeg vp8 closed".into()))?;
        stdin.write_all(&frame.data).map_err(|e| Error::Encoder(format!("ffmpeg vp8 write: {e}")))?;
        self.frames += 1;
        self.pts.push_back(frame.pts_us);
        while let Ok(unit) = self.rx.try_recv() {
            self.units.push_back(unit);
        }
        Ok(self.next_encoded(frame.pts_us))
    }

    fn drain(&mut self) -> Vec<EncodedVideo> {
        while let Ok(unit) = self.rx.try_recv() {
            self.units.push_back(unit);
        }
        let mut out = Vec::new();
        while let Some(e) = self.next_encoded(0) {
            out.push(e);
        }
        out
    }

    fn set_bitrate(&mut self, bps: u32) -> Result<()> {
        self.config.bitrate_bps = bps.max(self.config.min_bitrate_bps);
        Ok(())
    }
}

pub const CAMERA_MAX: (u32, u32) = (1280, 720);
pub const STREAM_MAX: (u32, u32) = (1920, 1080);

#[cfg(target_os = "macos")]
const PLATFORM_HWACCEL: Option<&str> = Some("videotoolbox");
#[cfg(target_os = "windows")]
const PLATFORM_HWACCEL: Option<&str> = Some("d3d11va");
#[cfg(target_os = "linux")]
const PLATFORM_HWACCEL: Option<&str> = Some("auto");
#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
const PLATFORM_HWACCEL: Option<&str> = None;

pub fn hwaccel() -> Option<String> {
    match std::env::var("PHOENIX_VIDEO_HWACCEL") {
        Ok(v) if v.is_empty() || v == "none" || v == "0" => None,
        Ok(v) => Some(v),
        Err(_) => PLATFORM_HWACCEL.map(str::to_string),
    }
}

pub fn decoder_hwaccel(codec: Codec) -> Option<String> {
    if codec == Codec::Av1 && std::env::var_os("PHOENIX_VIDEO_HWACCEL").is_none() {
        return None;
    }
    hwaccel()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecoderSupport {
    pub codecs: Vec<Codec>,
    pub dav1d: bool,
}

pub fn parse_decoder_list(out: &str) -> DecoderSupport {
    let mut d = DecoderSupport::default();
    for line in out.lines() {
        let mut parts = line.split_whitespace();
        let (Some(flags), Some(name)) = (parts.next(), parts.next()) else { continue };
        if !flags.starts_with('V') {
            continue;
        }
        let codec = match name {
            "h264" => Some(Codec::H264),
            "vp8" | "libvpx" => Some(Codec::Vp8),
            "av1" | "libdav1d" | "libaom-av1" => Some(Codec::Av1),
            _ => None,
        };
        if name == "libdav1d" {
            d.dav1d = true;
        }
        if let Some(c) = codec
            && !d.codecs.contains(&c)
        {
            d.codecs.push(c);
        }
    }
    d.codecs.sort_by_key(|c| match c {
        Codec::Av1 => 0,
        Codec::H264 => 1,
        _ => 2,
    });
    d
}

pub fn decoder_support() -> &'static DecoderSupport {
    static S: std::sync::OnceLock<DecoderSupport> = std::sync::OnceLock::new();
    S.get_or_init(|| {
        ffmpeg_command()
            .args(["-hide_banner", "-decoders"])
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| parse_decoder_list(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default()
    })
}

pub fn ivf_fourcc(codec: Codec) -> Option<&'static [u8; 4]> {
    match codec {
        Codec::H264 => Some(b"H264"),
        Codec::Vp8 => Some(b"VP80"),
        Codec::Av1 => Some(b"AV01"),
        _ => None,
    }
}

pub fn ivf_header(codec: Codec, width: u16, height: u16) -> Option<[u8; 32]> {
    let mut h = [0u8; 32];
    h[0..4].copy_from_slice(b"DKIF");
    h[6..8].copy_from_slice(&32u16.to_le_bytes());
    h[8..12].copy_from_slice(ivf_fourcc(codec)?);
    h[12..14].copy_from_slice(&width.to_le_bytes());
    h[14..16].copy_from_slice(&height.to_le_bytes());
    h[16..20].copy_from_slice(&90_000u32.to_le_bytes());
    h[20..24].copy_from_slice(&1u32.to_le_bytes());
    Some(h)
}

pub fn ivf_frame(codec: Codec, frame: &[u8], pts: u64) -> Result<Vec<u8>> {
    let body = match codec {
        Codec::Av1 => {
            let mut v = vec![(crate::rtp::av1::OBU_TEMPORAL_DELIMITER << 3) | 0x02, 0];
            v.extend_from_slice(&crate::rtp::av1::with_obu_sizes(frame)?);
            std::borrow::Cow::Owned(v)
        }
        _ => std::borrow::Cow::Borrowed(frame),
    };
    let mut out = Vec::with_capacity(body.len() + 12);
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&pts.to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

pub fn decode_args(codec: Codec, max: (u32, u32), hwaccel: Option<&str>, dav1d: bool) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error"].map(String::from).to_vec();
    let software_av1 = codec == Codec::Av1 && hwaccel.is_none();
    let max = if software_av1 { (max.0.min(1280), max.1.min(720)) } else { max };
    if let Some(h) = hwaccel {
        a.extend(["-hwaccel".into(), h.into()]);
    }
    let threads = if software_av1 { "6" } else { "2" };
    a.extend(["-filter_threads", "1", "-threads", threads, "-probesize", "32", "-analyzeduration", "0", "-flags", "low_delay"].map(String::from));
    if codec == Codec::Av1 {
        if hwaccel.is_some() {
            a.extend(["-c:v", "av1"].map(String::from));
        } else if dav1d {
            a.extend(["-c:v", "libdav1d", "-max_frame_delay", "3"].map(String::from));
        }
    }
    a.extend(["-f", "ivf", "-i", "-", "-vf"].map(String::from));
    a.push(format!(
        "scale=w='min(iw,{})':h='min(ih,{})':force_original_aspect_ratio=decrease:force_divisible_by=2:flags=fast_bilinear,format=bgra,vflip",
        max.0, max.1
    ));
    a.extend(["-fps_mode", "passthrough", "-flush_packets", "1", "-f", "image2pipe", "-c:v", "bmp", "-threads", "1", "-pix_fmt", "bgra", "-"].map(String::from));
    a
}

fn read_video_bitmap(input: &mut impl Read) -> Option<(u32, u32, Vec<u8>)> {
    let mut header = [0; 54];
    input.read_exact(&mut header).ok()?;
    if &header[..2] != b"BM" || header[26..34] != [1, 0, 32, 0, 0, 0, 0, 0] {
        return None;
    }
    let field = |i| u32::from_le_bytes(header[i..i + 4].try_into().unwrap());
    let (width, height) = (field(18), field(22));
    if !(1..=8192).contains(&width) || !(1..=8192).contains(&height) {
        return None;
    }
    let bytes = width as usize * height as usize * 4;
    if field(10) != 54 || field(2) as usize != 54 + bytes {
        return None;
    }
    let mut pixels = vec![0; bytes];
    input.read_exact(&mut pixels).ok()?;
    Some((width, height, pixels))
}

pub fn read_pam(r: &mut impl std::io::BufRead) -> Option<(u32, u32, Vec<u8>)> {
    let (mut w, mut h, mut depth) = (0u32, 0u32, 0u32);
    let mut line = String::new();
    loop {
        line.clear();
        if r.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let mut it = line.split_whitespace();
        match (it.next(), it.next()) {
            (Some("WIDTH"), Some(v)) => w = v.parse().ok()?,
            (Some("HEIGHT"), Some(v)) => h = v.parse().ok()?,
            (Some("DEPTH"), Some(v)) => depth = v.parse().ok()?,
            (Some("ENDHDR"), _) => break,
            _ => {}
        }
    }
    if depth != 4 || w == 0 || h == 0 || w > 8192 || h > 8192 {
        return None;
    }
    let mut buf = vec![0u8; (w * h * 4) as usize];
    r.read_exact(&mut buf).ok()?;
    for px in buf.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Some((w, h, buf))
}

fn encode_lavfi(args: &[&str]) -> Option<Vec<u8>> {
    let o = ffmpeg_command()
        .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    (o.status.success() && !o.stdout.is_empty()).then_some(o.stdout)
}

pub fn ivf_payloads(data: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut o = 32;
    while o + 12 <= data.len() {
        let n = u32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]) as usize;
        let Some(f) = data.get(o + 12..o + 12 + n) else { break };
        out.push(f.to_vec());
        o += 12 + n;
    }
    out
}

pub fn synthetic_frames(codec: Codec, source: &str, frames: u32) -> Option<Vec<Vec<u8>>> {
    let n = frames.to_string();
    let n = n.as_str();
    match codec {
        Codec::H264 => {
            let mut buf = encode_lavfi(&[source, "-frames:v", n, "-c:v", "libx264", "-bf", "0", "-pix_fmt", "yuv420p", "-x264-params", "aud=1", "-f", "h264", "-"])?;
            buf.extend_from_slice(&[0, 0, 0, 1, 9, 0xf0]);
            let mut out = Vec::new();
            split_access_units(&mut buf, &mut out);
            Some(out)
        }
        Codec::Vp8 => encode_lavfi(&[source, "-frames:v", n, "-c:v", "libvpx", "-deadline", "realtime", "-f", "ivf", "-"]).map(|d| ivf_payloads(&d)),
        Codec::Av1 => encode_lavfi(&[source, "-frames:v", n, "-c:v", "libaom-av1", "-cpu-used", "8", "-usage", "realtime", "-f", "ivf", "-"])
            .or_else(|| encode_lavfi(&[source, "-frames:v", n, "-c:v", "libsvtav1", "-preset", "12", "-f", "ivf", "-"]))
            .map(|d| ivf_payloads(&d)),
        _ => None,
    }
    .filter(|f| !f.is_empty())
}

pub type FrameSink = std::sync::Arc<dyn Fn(&VideoFrame, Vec<u8>) + Send + Sync>;

static FRAME_SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub struct FfmpegDecoder {
    child: Child,
    input: mpsc::SyncSender<Vec<u8>>,
    codec: Codec,
    pts: u64,
    hwaccel: bool,
    pub latest: std::sync::Arc<std::sync::Mutex<Option<VideoFrame>>>,
    decoded: std::sync::Arc<std::sync::atomic::AtomicU64>,
    sink: std::sync::Arc<std::sync::Mutex<Option<FrameSink>>>,
}

impl FfmpegDecoder {
    pub fn spawn(codec: Codec, max: (u32, u32)) -> Result<Self> {
        Self::spawn_with(codec, max, decoder_hwaccel(codec).as_deref())
    }

    pub fn spawn_with(codec: Codec, max: (u32, u32), hwaccel: Option<&str>) -> Result<Self> {
        let header = ivf_header(codec, max.0 as u16, max.1 as u16).ok_or_else(|| Error::Unsupported(format!("no {} decoder", codec.name())))?;
        let mut child = ffmpeg_command()
            .args(decode_args(codec, max, hwaccel, decoder_support().dav1d))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Error::Encoder(format!("ffmpeg decoder: {e}")))?;
        let mut stdin = child.stdin.take().ok_or(Error::Encoder("ffmpeg decoder stdin".into()))?;
        let stdout = child.stdout.take().ok_or(Error::Encoder("ffmpeg decoder stdout".into()))?;
        let capacity = if codec == Codec::Av1 { 24 } else { 12 };
        let (input, pending) = mpsc::sync_channel::<Vec<u8>>(capacity);
        let writer = std::thread::Builder::new().name("phoenix-video-out".into()).spawn(move || {
            if stdin.write_all(&header).is_ok() {
                for packet in pending {
                    if stdin.write_all(&packet).is_err() {
                        break;
                    }
                }
            }
        });
        if let Err(e) = writer {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Io(e));
        }
        let latest: std::sync::Arc<std::sync::Mutex<Option<VideoFrame>>> = Default::default();
        let decoded: std::sync::Arc<std::sync::atomic::AtomicU64> = Default::default();
        let sink: std::sync::Arc<std::sync::Mutex<Option<FrameSink>>> = Default::default();
        let (slot, count, hook) = (latest.clone(), decoded.clone(), sink.clone());
        let reader = std::thread::Builder::new()
            .name("phoenix-video-in".into())
            .spawn(move || {
                let mut r = std::io::BufReader::with_capacity(1 << 20, stdout);
                while let Some((w, h, buf)) = read_video_bitmap(&mut r) {
                    let serial = FRAME_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let hook = hook.lock().ok().and_then(|h| h.clone());
                    let frame = match hook {
                        Some(hook) => {
                            let frame = VideoFrame { width: w, height: h, pts_us: serial, data: std::sync::Arc::from(buf.as_slice()) };
                            hook(&frame, buf);
                            frame
                        }
                        None => VideoFrame { width: w, height: h, pts_us: serial, data: std::sync::Arc::from(buf) },
                    };
                    if let Ok(mut s) = slot.lock() {
                        let previous = s.replace(frame);
                        drop(s);
                        drop(previous);
                    }
                    count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            });
        if let Err(e) = reader {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Io(e));
        }
        Ok(Self { child, input, codec, pts: 0, hwaccel: hwaccel.is_some(), latest, decoded, sink })
    }

    pub fn codec(&self) -> Codec {
        self.codec
    }

    pub fn set_sink(&self, sink: FrameSink) {
        if let Ok(mut s) = self.sink.lock() {
            *s = Some(sink);
        }
    }

    pub fn hwaccel(&self) -> bool {
        self.hwaccel
    }

    pub fn decoded(&self) -> u64 {
        self.decoded.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn pushed(&self) -> u64 {
        self.pts
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn push(&mut self, frame: &[u8]) -> Result<()> {
        let packet = ivf_frame(self.codec, frame, self.pts)?;
        self.input.send(packet).map_err(|_| Error::Encoder("ffmpeg decoder closed".into()))?;
        self.pts += 1;
        Ok(())
    }

    pub fn try_push(&mut self, frame: &[u8]) -> Result<()> {
        let packet = ivf_frame(self.codec, frame, self.pts)?;
        self.input.try_send(packet).map_err(|e| Error::Encoder(format!("ffmpeg decoder input: {e}")))?;
        self.pts += 1;
        Ok(())
    }
}

impl Drop for FfmpegDecoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x264_gets_the_client_min_and_max_bitrates() {
        let screen = VideoEncoderConfig::new(crate::codec::Codec::H264, 1920, 1080, 30, 9_000_000, true);
        assert_eq!((screen.min_bitrate_bps, screen.target_bitrate_bps), (500_000, 600_000));
        assert_eq!(x264_rate_args(&screen), ["-b:v", "9000k", "-minrate", "500k", "-maxrate", "9000k", "-bufsize", "18000k"]);
        let cam = VideoEncoderConfig::new(crate::codec::Codec::H264, 1280, 720, 30, 2_500_000, false);
        assert_eq!(cam.min_bitrate_bps, 150_000);
        assert_eq!(x264_rate_args(&cam)[3], "150k");
    }

    #[test]
    fn pending_access_units_all_leave_with_their_capture_time() {
        let mut q = AccessUnitQueue::default();
        for pts in [10, 20, 30, 40] {
            q.submitted(pts);
        }
        for _ in 0..3 {
            q.received(vec![0, 0, 0, 1, 0x41]);
        }
        assert_eq!(q.next(0).map(|e| e.pts_us), Some(10));
        assert_eq!(q.drain().iter().map(|e| e.pts_us).collect::<Vec<_>>(), vec![20, 30]);
        assert!(q.drain().is_empty());
        assert_eq!((x264_threads(1280, 720, 30), x264_threads(1920, 1080, 60), x264_threads(2560, 1440, 60)), (1, 1, 2));
    }

    #[test]
    fn splits_on_access_unit_delimiters() {
        let mut buf = vec![0, 0, 0, 1, 9, 0x10, 0, 0, 0, 1, 0x65, 1, 2, 0, 0, 0, 1, 9, 0x10, 0, 0, 0, 1, 0x41, 3];
        let mut out = Vec::new();
        split_access_units(&mut buf, &mut out);
        assert_eq!(out.len(), 1);
        assert!(h264::is_keyframe(&out[0]));
        assert_eq!(buf[..5], [0, 0, 0, 1, 9]);
    }

    #[test]
    fn decoder_list_and_arguments() {
        let list = " V....D libdav1d             dav1d AV1 decoder\n VFS..D h264                 H.264\n A....D opus  Opus\n VFS..D vp8                  On2 VP8\n V....D av1                  AV1\n";
        let d = parse_decoder_list(list);
        assert_eq!(d.codecs, vec![Codec::Av1, Codec::H264, Codec::Vp8]);
        assert!(d.dav1d);
        assert!(parse_decoder_list(" A....D opus x\n").codecs.is_empty());
        let a = decode_args(Codec::Av1, (1280, 720), Some("auto"), true);
        let pos = |k: &str| a.iter().position(|x| x == k).unwrap();
        assert!(pos("-hwaccel") < pos("-i"));
        assert!(pos("av1") < pos("-i"));
        assert!(!a.iter().any(|x| x == "libdav1d"));
        let software = decode_args(Codec::Av1, (1280, 720), None, true);
        assert!(software.windows(2).any(|pair| pair == ["-c:v", "libdav1d"]));
        assert!(software.windows(2).any(|pair| pair == ["-threads", "6"]));
        assert_eq!(a[pos("-f") + 1], "ivf");
        assert!(a.iter().any(|x| x.contains("min(iw,1280)") && x.contains("force_original_aspect_ratio=decrease")));
        assert!(!decode_args(Codec::Vp8, (640, 360), None, true).iter().any(|x| x == "-hwaccel" || x == "libdav1d"));
    }

    #[test]
    fn ivf_framing() {
        let h = ivf_header(Codec::Vp8, 640, 360).unwrap();
        assert_eq!(&h[0..4], b"DKIF");
        assert_eq!(&h[8..12], b"VP80");
        assert_eq!(u16::from_le_bytes([h[12], h[13]]), 640);
        assert!(ivf_header(Codec::Vp9, 1, 1).is_none());
        let f = ivf_frame(Codec::Vp8, &[1, 2, 3], 7).unwrap();
        assert_eq!(f, [3, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3]);
        let bare_last_obu = [(6 << 3), 9, 9];
        let a = ivf_frame(Codec::Av1, &bare_last_obu, 0).unwrap();
        assert_eq!(&a[12..], &[0x12, 0, (6 << 3) | 2, 2, 9, 9]);
    }

    #[test]
    #[ignore]
    fn av1_decoder_keeps_up_with_a_full_hd_source_at_sixty_fps() {
        use std::time::{Duration, Instant};

        if !available() || !decoder_support().dav1d {
            return;
        }
        let Some(frames) = synthetic_frames(Codec::Av1, "testsrc2=s=1920x1080:r=60", 90) else { return };
        assert_eq!(frames.len(), 90);
        let mut decoder = FfmpegDecoder::spawn_with(Codec::Av1, STREAM_MAX, None).unwrap();
        let start = Instant::now();
        for (index, frame) in frames.iter().enumerate() {
            let due = start + Duration::from_nanos(index as u64 * 1_000_000_000 / 60);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            decoder.try_push(frame).unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        while decoder.decoded() < 85 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(decoder.decoded() >= 85, "only {} AV1 frames decoded", decoder.decoded());
        let latest = decoder.latest.lock().unwrap().clone().unwrap();
        assert_eq!((latest.width, latest.height), CAMERA_MAX);
    }

    #[test]
    fn pam_frames_become_bgra() {
        let mut data = b"P7\nWIDTH 2\nHEIGHT 1\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n".to_vec();
        data.extend_from_slice(&[10, 20, 30, 255, 40, 50, 60, 255]);
        let mut r = std::io::Cursor::new(data);
        assert_eq!(read_pam(&mut r), Some((2, 1, vec![30, 20, 10, 255, 60, 50, 40, 255])));
        assert_eq!(read_pam(&mut r), None);
    }

    fn decode_through_rtp(codec: Codec, frames: &[Vec<u8>], max: (u32, u32)) -> Option<VideoFrame> {
        use crate::rtp::{Packetizer, RtpHeader};
        use crate::video_rx::{Layer, VideoReceiver};
        let mut rx = VideoReceiver::default();
        rx.set_layers(1, vec![Layer { ssrc: 9, rtx_ssrc: 0, quality: 100 }]);
        let now = std::time::Instant::now();
        let mut seq = 0u16;
        let mut out = Vec::new();
        rx.push(&RtpHeader::new(codec.payload_type(), seq, 0, 9, true), &[0x10, 0, 0, 0, 0x65], now);
        for (i, f) in frames.iter().enumerate() {
            let pl = match codec {
                Codec::H264 => crate::rtp::h264::H264Packetizer::new().packetize(f, 1100),
                Codec::Vp8 => crate::rtp::vp8::Vp8Packetizer::default().packetize(f, 1100),
                _ => crate::rtp::av1::Av1Packetizer.packetize(f, 1100),
            }
            .ok()?;
            let n = pl.len();
            for (k, p) in pl.into_iter().enumerate() {
                seq = seq.wrapping_add(1);
                let h = RtpHeader::new(codec.payload_type(), seq, (i as u32 + 1) * 9000, 9, k + 1 == n);
                out.extend(rx.push(&h, &p, now));
            }
        }
        assert_eq!(out.len(), frames.len());
        assert!(crate::video_rx::is_keyframe(codec, &out[0].data));
        let mut dec = FfmpegDecoder::spawn_with(codec, max, None).ok()?;
        for f in &out {
            assert!(rx.accept(f, crate::video_rx::is_keyframe(codec, &f.data)));
            dec.push(&f.data).ok()?;
        }
        let t = std::time::Instant::now();
        while dec.decoded() < out.len() as u64 && t.elapsed() < std::time::Duration::from_secs(20) {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(dec.pushed(), out.len() as u64);
        dec.latest.lock().ok()?.clone()
    }

    #[test]
    fn decodes_generated_h264_vp8_and_av1_after_rtp() {
        if !available() {
            return;
        }
        for codec in [Codec::H264, Codec::Vp8, Codec::Av1] {
            if !decoder_support().codecs.contains(&codec) {
                continue;
            }
            let Some(frames) = synthetic_frames(codec, "color=c=red:s=160x90:r=10", 3) else { continue };
            let f = decode_through_rtp(codec, &frames, CAMERA_MAX).unwrap_or_else(|| panic!("{} did not decode", codec.name()));
            assert_eq!((f.width, f.height), (160, 90), "{}", codec.name());
            let px = &f.data[(45 * 160 + 80) * 4..][..4];
            assert!(px[2] > 200 && px[1] < 60 && px[0] < 60, "{} centre pixel {px:?} is not red in BGRA", codec.name());
        }
    }

    #[test]
    fn portrait_video_keeps_its_ratio() {
        if !available() || !decoder_support().codecs.contains(&Codec::Vp8) {
            return;
        }
        let Some(frames) = synthetic_frames(Codec::Vp8, "color=c=red:s=360x640:r=10", 3) else { return };
        let f = decode_through_rtp(Codec::Vp8, &frames, (320, 180)).expect("vp8 decode");
        assert_eq!(f.height, 180);
        assert!((100..=102).contains(&f.width), "{}x{}", f.width, f.height);
    }

    #[test]
    fn access_units_leave_one_at_a_time_with_their_own_timestamp() {
        let mut q = AccessUnitQueue::default();
        let idr = vec![0, 0, 0, 1, 9, 0x10, 0, 0, 0, 1, 0x67, 0x42, 0, 0, 0, 1, 0x68, 0xce, 0, 0, 0, 1, 0x65, 0x88];
        let p1 = vec![0, 0, 0, 1, 9, 0x30, 0, 0, 0, 1, 0x41, 0x9a];
        let p2 = vec![0, 0, 0, 1, 9, 0x30, 0, 0, 0, 1, 0x41, 0x9b];
        q.submitted(0);
        assert!(q.next(0).is_none());
        q.submitted(33_000);
        q.received(idr.clone());
        q.submitted(66_000);
        q.received(p1.clone());
        q.received(p2.clone());
        let a = q.next(66_000).unwrap();
        assert!(a.keyframe);
        assert_eq!((a.data, a.pts_us), (idr, 0));
        let b = q.next(66_000).unwrap();
        assert!(!b.keyframe);
        assert_eq!((b.data, b.pts_us), (p1, 33_000));
        let c = q.next(99_000).unwrap();
        assert_eq!((c.data, c.pts_us), (p2, 66_000));
        assert!(q.next(99_000).is_none());
    }

    #[test]
    #[ignore]
    fn encodes_a_test_pattern() {
        if !available() {
            return;
        }
        let cfg = VideoEncoderConfig::new(Codec::H264, 320, 180, 30, 500_000, false);
        let mut enc = FfmpegH264::spawn(&cfg).unwrap();
        let mut src = super::super::testsrc::TestPattern::new(320, 180, 30);
        let mut got = 0;
        for _ in 0..60 {
            let f = src.frame();
            if enc.encode(&f, false).unwrap().is_some() {
                got += 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(got > 0);
    }

    #[test]
    fn candidate_paths_prioritizes_override_sidecar_and_winget_packages() {
        let base = std::env::temp_dir().join(format!("phoenix-ffmpeg-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let exe_dir = base.join("app");
        let local = base.join("local");
        let roaming = base.join("roaming");
        let home = base.join("home");
        let winget_bin = local
            .join("Microsoft")
            .join("WinGet")
            .join("Packages")
            .join("Gyan.FFmpeg_Microsoft.Winget.Source")
            .join("ffmpeg-7.1")
            .join("bin");
        std::fs::create_dir_all(&winget_bin).unwrap();
        let winget_exe = winget_bin.join("ffmpeg.exe");
        std::fs::write(&winget_exe, b"").unwrap();
        let override_exe = base.join("custom").join("ffmpeg.exe");
        let exe = exe_dir.join("discord-phoenix.exe");

        let list = candidate_paths(Some(&override_exe), Some(&exe), Some(&local), Some(&roaming), Some(&home), true);
        let pos = |p: &Path| list.iter().position(|x| x == p).unwrap_or_else(|| panic!("missing {} in {list:?}", p.display()));

        assert_eq!(pos(&override_exe), 0);
        assert_eq!(pos(&exe_dir.join("ffmpeg.exe")), 1);
        assert_eq!(pos(&exe_dir.join("bin").join("ffmpeg.exe")), 2);
        assert!(pos(&local.join("discord-phoenix").join("bin").join("ffmpeg.exe")) < pos(&winget_exe));
        assert!(pos(&local.join("Microsoft").join("WinGet").join("Links").join("ffmpeg.exe")) < pos(&winget_exe));
        assert!(pos(&winget_exe) < pos(&home.join("scoop").join("shims").join("ffmpeg.exe")));
        assert_eq!(list.last().map(PathBuf::as_path), Some(Path::new("ffmpeg.exe")));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn parse_encoder_list_selects_platform_hw_and_libvpx() {
        let sample = "\
 V..... libx264              libx264 H.264 / AVC
 V..... h264_vaapi           H.264/AVC (VAAPI)
 V..... h264_nvenc           NVIDIA NVENC H.264 encoder
 V..... h264_amf             AMD AMF H.264 Encoder
 V..... h264_mf              H264 via MediaFoundation
 V..... h264_videotoolbox    VideoToolbox H.264 Encoder
 V..... libvpx               libvpx VP8
 A..... libopus              libopus Opus
";
        let linux_with_dri = parse_encoder_list_for(sample, "linux", true);
        assert_eq!(linux_with_dri, EncoderSupport { h264_hw: Some(HwH264Encoder::Vaapi), libx264: true, libvpx: true });
        let linux_no_dri = parse_encoder_list_for(sample, "linux", false);
        assert_eq!(linux_no_dri.h264_hw, Some(HwH264Encoder::Nvenc));
        assert_eq!(parse_encoder_list_for(sample, "windows", false).h264_hw, Some(HwH264Encoder::Nvenc));
        let win_no_nv = " V..... h264_amf AMD\n V..... h264_mf MF\n";
        assert_eq!(parse_encoder_list_for(win_no_nv, "windows", false).h264_hw, Some(HwH264Encoder::Amf));
        assert_eq!(parse_encoder_list_for(" V..... h264_mf MF\n", "windows", false).h264_hw, Some(HwH264Encoder::Mf));
        assert_eq!(parse_encoder_list_for(sample, "macos", false).h264_hw, Some(HwH264Encoder::VideoToolbox));
        assert!(!parse_encoder_list_for(" A..... libvpx fake audio\n", "linux", true).libvpx);
    }

    #[test]
    fn h264_encode_args_match_each_backend() {
        let cfg = VideoEncoderConfig::new(Codec::H264, 1280, 720, 30, 1_500_000, false);
        let sw = h264_encode_args(&cfg, None);
        assert!(sw.windows(2).any(|w| w == ["-c:v", "libx264"]));
        assert!(sw.contains(&"-x264-params".to_string()));
        let vaapi = h264_encode_args(&cfg, Some(HwH264Encoder::Vaapi));
        assert!(vaapi.windows(2).any(|w| w == ["-vaapi_device", "/dev/dri/renderD128"]));
        assert!(vaapi.windows(2).any(|w| w == ["-c:v", "h264_vaapi"]));
        assert!(vaapi.windows(2).any(|w| w == ["-profile:v", "constrained_baseline"]));
        assert!(h264_encode_args(&cfg, Some(HwH264Encoder::Nvenc)).windows(2).any(|w| w == ["-c:v", "h264_nvenc"]));
        assert!(h264_encode_args(&cfg, Some(HwH264Encoder::Amf)).windows(2).any(|w| w == ["-c:v", "h264_amf"]));
        assert!(h264_encode_args(&cfg, Some(HwH264Encoder::Mf)).windows(2).any(|w| w == ["-c:v", "h264_mf"]));
        assert!(h264_encode_args(&cfg, Some(HwH264Encoder::VideoToolbox)).windows(2).any(|w| w == ["-c:v", "h264_videotoolbox"]));
    }

    #[test]
    fn vp8_keyframe_bit_and_ivf_header() {
        assert!(vp8_is_keyframe(&[0x10, 0x00, 0x00]));
        assert!(!vp8_is_keyframe(&[0x11, 0x00, 0x00]));
        assert!(!vp8_is_keyframe(&[]));
        let hdr = ivf_header(Codec::Vp8, 320, 180).unwrap();
        assert_eq!(&hdr[0..4], b"DKIF");
        assert_eq!(&hdr[8..12], b"VP80");
    }
}
