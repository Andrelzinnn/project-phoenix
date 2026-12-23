#[cfg(not(windows))]
use std::io::Read;
#[cfg(not(windows))]
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tokio::sync::mpsc::UnboundedSender;

use super::AudioEncoder;
use super::opus::{FRAME_SAMPLES, OpusEncoder};
use crate::connection::AudioOut;
use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Tone,
    Monitor,
    Process(u32),
    ExcludeSelf,
}

pub fn resolve_process_loopback(source: &Source, self_pid: u32) -> Option<(u32, bool)> {
    match *source {
        Source::Tone => None,
        Source::Process(pid) if pid != 0 && pid != self_pid => Some((pid, true)),
        Source::Process(_) | Source::ExcludeSelf | Source::Monitor => Some((self_pid, false)),
    }
}

pub const BITRATE: i32 = 128_000;

pub struct Soundshare {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

#[cfg(not(windows))]
struct Parec(Child);

#[cfg(not(windows))]
impl Drop for Parec {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn tone_frame(n: u64) -> Vec<i16> {
    let mut pcm = Vec::with_capacity(FRAME_SAMPLES * 2);
    for i in 0..FRAME_SAMPLES as u64 {
        let t = (n * FRAME_SAMPLES as u64 + i) as f32 / 48_000.;
        let s = ((t * 330. * std::f32::consts::TAU).sin() * 1200.) as i16;
        pcm.extend_from_slice(&[s, s]);
    }
    pcm
}

impl Soundshare {
    pub fn start(source: Source, out: UnboundedSender<AudioOut>) -> Result<Self> {
        let mut enc = OpusEncoder::new(true, BITRATE)?;
        #[cfg(not(windows))]
        let feed = match source {
            Source::Tone => Feed::Tone,
            Source::Monitor | Source::Process(_) | Source::ExcludeSelf => match Command::new("parec")
                .args(["--device=@DEFAULT_MONITOR@", "--format=s16le", "--rate=48000", "--channels=2", "--latency-msec=20"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(child) => Feed::Parec(Parec(child)),
                Err(e) => loopback_or(e)?,
            },
        };
        #[cfg(windows)]
        let feed = match resolve_process_loopback(&source, std::process::id()) {
            None => Feed::Tone,
            Some((target_pid, include_tree)) => Feed::WinProcessLoopback { target_pid, include_tree },
        };
        let stop = Arc::new(AtomicBool::new(false));
        let s2 = stop.clone();
        let thread = std::thread::Builder::new()
            .name("phoenix-soundshare".into())
            .spawn(move || {
                let mut send = |pcm: &[i16]| {
                    let frame = if pcm.iter().all(|s| s.unsigned_abs() < 8) {
                        AudioOut::End
                    } else {
                        match enc.encode(pcm) {
                            Ok(f) => AudioOut::Frame(f),
                            Err(_) => return true,
                        }
                    };
                    out.send(frame).is_ok()
                };
                match feed {
                    #[cfg(not(windows))]
                    Feed::Parec(mut parec) => {
                        let Some(mut stdout) = parec.0.stdout.take() else { return };
                        let mut buf = vec![0u8; FRAME_SAMPLES * 4];
                        while !s2.load(Ordering::Relaxed) {
                            if stdout.read_exact(&mut buf).is_err() {
                                break;
                            }
                            let pcm: Vec<i16> = buf.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
                            if !send(&pcm) {
                                break;
                            }
                        }
                        drop(parec);
                    }
                    #[cfg(windows)]
                    Feed::WinProcessLoopback { target_pid, include_tree } => {
                        if let Err(e) = win_loopback::run(target_pid, include_tree, &s2, &mut send) {
                            tracing::warn!(error = %e, "WASAPI process loopback unavailable, falling back to output loopback");
                            #[cfg(feature = "audio")]
                            loopback_loop(&s2, &mut send);
                        }
                    }
                    Feed::Tone => {
                        let mut next = Instant::now();
                        let mut n = 0u64;
                        while !s2.load(Ordering::Relaxed) {
                            next += Duration::from_millis(20);
                            let now = Instant::now();
                            if next > now {
                                std::thread::sleep(next - now);
                            } else {
                                next = now;
                            }
                            if !send(&tone_frame(n)) {
                                break;
                            }
                            n += 1;
                        }
                    }
                    #[cfg(all(not(windows), feature = "audio"))]
                    Feed::Loopback => loopback_loop(&s2, &mut send),
                }
            })
            .map_err(Error::Io)?;
        Ok(Self { stop, thread: Some(thread) })
    }
}

enum Feed {
    #[cfg(not(windows))]
    Parec(Parec),
    #[cfg(windows)]
    WinProcessLoopback { target_pid: u32, include_tree: bool },
    Tone,
    #[cfg(all(not(windows), feature = "audio"))]
    Loopback,
}

#[cfg(all(not(windows), feature = "audio"))]
fn loopback_or(_: std::io::Error) -> Result<Feed> {
    Ok(Feed::Loopback)
}

#[cfg(all(not(windows), not(feature = "audio")))]
fn loopback_or(e: std::io::Error) -> Result<Feed> {
    Err(Error::Encoder(format!("parec: {e}")))
}

#[cfg(windows)]
mod win_loopback {
    use std::mem::{ManuallyDrop, size_of};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, mpsc};
    use std::time::Duration;

    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
        AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
        AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
        IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl, IAudioCaptureClient, IAudioClient,
        PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
        WAVE_FORMAT_PCM, WAVEFORMATEX,
    };
    use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
    use windows::Win32::System::Com::{BLOB, COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
    use windows::Win32::System::Variant::VT_BLOB;
    use windows::core::{HRESULT, IUnknown, Interface, Ref, implement};

    use super::FRAME_SAMPLES;

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: matches a successful CoInitializeEx on this thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            // SAFETY: owns a valid Win32 event handle returned by CreateEventW.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    #[implement(IActivateAudioInterfaceCompletionHandler)]
    struct ActivationHandler {
        // Keep the heap allocation backing PROPVARIANT's VT_BLOB alive as long as the COM handler lives.
        _params: Box<AUDIOCLIENT_ACTIVATION_PARAMS>,
        tx: Mutex<Option<mpsc::SyncSender<windows::core::Result<usize>>>>,
    }

    impl IActivateAudioInterfaceCompletionHandler_Impl for ActivationHandler_Impl {
        fn ActivateCompleted(&self, operation: Ref<IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
            let res = (|| -> windows::core::Result<usize> {
                let op = operation.ok()?;
                let mut hr = HRESULT(0);
                let mut unk: Option<IUnknown> = None;
                // SAFETY: op is a valid async operation pointer provided by Windows.
                unsafe { op.GetActivateResult(&mut hr, &mut unk)? };
                hr.ok()?;
                let client: IAudioClient = unk.ok_or_else(|| windows::core::Error::from_hresult(HRESULT(-2147467259i32)))?.cast()?;
                Ok(client.into_raw() as usize)
            })();
            if let Some(tx) = self.tx.lock().ok().and_then(|mut g| g.take()) {
                if let Err(mpsc::SendError(Ok(raw))) = tx.send(res) {
                    // SAFETY: receiver timed out before receiving ownership of the COM pointer; release it here.
                    unsafe {
                        let _ = IAudioClient::from_raw(raw as *mut core::ffi::c_void);
                    }
                }
            } else if let Ok(raw) = res {
                // SAFETY: no receiver waiting; release the COM pointer immediately.
                unsafe {
                    let _ = IAudioClient::from_raw(raw as *mut core::ffi::c_void);
                }
            }
            Ok(())
        }
    }

    pub fn run(target_pid: u32, include_tree: bool, stop: &AtomicBool, send: &mut dyn FnMut(&[i16]) -> bool) -> Result<(), String> {
        let mode = if include_tree {
            PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE
        } else {
            PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
        };
        // SAFETY: all COM pointers, event handles, and borrowed VT_BLOB storage are scoped safely via guards and ManuallyDrop.
        unsafe {
            let com_hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _com = ComGuard(com_hr.is_ok());

            let mut params = Box::new(AUDIOCLIENT_ACTIVATION_PARAMS {
                ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
                Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                    ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: target_pid, ProcessLoopbackMode: mode },
                },
            });
            let params_ptr = &mut *params as *mut AUDIOCLIENT_ACTIVATION_PARAMS;
            let (tx, rx) = mpsc::sync_channel::<windows::core::Result<usize>>(1);
            let handler: IActivateAudioInterfaceCompletionHandler = ActivationHandler { _params: params, tx: Mutex::new(Some(tx)) }.into();

            // Wrap in ManuallyDrop so PROPVARIANT::drop never calls PropVariantClear/CoTaskMemFree on our Box allocation.
            let propvar = ManuallyDrop::new(PROPVARIANT {
                Anonymous: PROPVARIANT_0 {
                    Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                        vt: VT_BLOB,
                        wReserved1: 0,
                        wReserved2: 0,
                        wReserved3: 0,
                        Anonymous: PROPVARIANT_0_0_0 {
                            blob: BLOB {
                                cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                                pBlobData: params_ptr.cast::<u8>(),
                            },
                        },
                    }),
                },
            });

            let _op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&*propvar), &handler)
                .map_err(|e| format!("ActivateAudioInterfaceAsync: {e}"))?;
            let raw = rx
                .recv_timeout(Duration::from_secs(3))
                .map_err(|_| "ActivateAudioInterfaceAsync timed out".to_owned())?
                .map_err(|e| format!("process loopback activation failed: {e}"))?;
            // Leave `propvar` wrapped in ManuallyDrop so PropVariantClear never frees `_params`.
            drop(handler);

            let client = IAudioClient::from_raw(raw as *mut core::ffi::c_void);
            let fmt = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 2,
                nSamplesPerSec: 48_000,
                nAvgBytesPerSec: 48_000 * 4,
                nBlockAlign: 4,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
                | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            client
                .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 200_000, 0, &fmt, None)
                .map_err(|e| format!("IAudioClient::Initialize: {e}"))?;

            let event = HandleGuard(CreateEventW(None, false, false, None).map_err(|e| format!("CreateEventW: {e}"))?);
            client.SetEventHandle(event.0).map_err(|e| format!("SetEventHandle: {e}"))?;
            let capture: IAudioCaptureClient = client.GetService().map_err(|e| format!("GetService(IAudioCaptureClient): {e}"))?;
            client.Start().map_err(|e| format!("IAudioClient::Start: {e}"))?;

            let mut carry: Vec<i16> = Vec::new();
            let frame_samples = FRAME_SAMPLES * 2;
            while !stop.load(Ordering::Relaxed) {
                let waited = WaitForSingleObject(event.0, 25);
                if waited != WAIT_OBJECT_0 {
                    continue;
                }
                while let Ok(mut packet_frames) = capture.GetNextPacketSize()
                    && packet_frames > 0
                {
                    let mut data_ptr = core::ptr::null_mut();
                    let mut buf_flags = 0u32;
                    if capture.GetBuffer(&mut data_ptr, &mut packet_frames, &mut buf_flags, None, None).is_err() {
                        break;
                    }
                    let samples = packet_frames as usize * 2;
                    if (buf_flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0 || data_ptr.is_null() {
                        carry.resize(carry.len() + samples, 0);
                    } else {
                        let bytes = core::slice::from_raw_parts(data_ptr, samples * 2);
                        carry.extend(bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])));
                    }
                    let _ = capture.ReleaseBuffer(packet_frames);
                    let mut sent = 0;
                    while carry.len() - sent >= frame_samples {
                        if !send(&carry[sent..sent + frame_samples]) {
                            let _ = client.Stop();
                            return Ok(());
                        }
                        sent += frame_samples;
                    }
                    if sent > 0 {
                        carry.drain(..sent);
                    }
                }
            }
            let _ = client.Stop();
            Ok(())
        }
    }
}

#[cfg(feature = "audio")]
fn loopback_loop(stop: &AtomicBool, send: &mut dyn FnMut(&[i16]) -> bool) {
    use crate::audio::dsp::{Resampler, to_i16};
    let (tx, rx) = std::sync::mpsc::channel();
    let Some((stream, rate)) = crate::audio::device::open_loopback(tx) else {
        tracing::warn!("no output loopback for the stream sound");
        return;
    };
    let mut rs = Resampler::new(rate, 48_000, 2);
    let mut pending: Vec<f32> = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(chunk) => rs.process(&chunk, &mut pending),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
        let mut sent = 0;
        while pending.len() - sent >= FRAME_SAMPLES * 2 {
            if !send(&to_i16(&pending[sent..sent + FRAME_SAMPLES * 2])) {
                drop(stream);
                return;
            }
            sent += FRAME_SAMPLES * 2;
        }
        pending.drain(..sent);
    }
    drop(stream);
}

impl Drop for Soundshare {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tone_frames_are_20ms_stereo() {
        let f = super::tone_frame(3);
        assert_eq!(f.len(), super::FRAME_SAMPLES * 2);
        assert!(f.iter().any(|s| *s != 0));
    }

    #[test]
    fn process_loopback_targets_window_pid_and_excludes_self_otherwise() {
        assert_eq!(resolve_process_loopback(&Source::Tone, 42), None);
        assert_eq!(resolve_process_loopback(&Source::Process(1337), 42), Some((1337, true)));
        assert_eq!(resolve_process_loopback(&Source::Process(0), 42), Some((42, false)));
        assert_eq!(resolve_process_loopback(&Source::Process(42), 42), Some((42, false)));
        assert_eq!(resolve_process_loopback(&Source::ExcludeSelf, 42), Some((42, false)));
        assert_eq!(resolve_process_loopback(&Source::Monitor, 42), Some((42, false)));
    }
}
