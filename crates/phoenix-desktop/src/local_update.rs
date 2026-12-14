use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use gpui::{Bounds, Pixels, WindowBounds, point, px, size};
use parking_lot::Mutex;

use crate::updater::{ReleaseInfo, UpdateStatus};

pub const REV_FILE: &str = "REV";
pub const BOUNDS_ENV: &str = "PHOENIX_RESTORE_BOUNDS";

static READY: Mutex<Option<UpdateStatus>> = Mutex::new(None);
static BASELINE: OnceLock<Option<String>> = OnceLock::new();

pub fn ready() -> Option<UpdateStatus> {
    READY.lock().clone()
}

pub fn install_dir(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    dir.join(REV_FILE).is_file().then(|| dir.to_path_buf())
}

pub fn read_rev(dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(dir.join(REV_FILE)).ok()?;
    let rev = raw.trim();
    (!rev.is_empty()).then(|| rev.to_string())
}

pub fn release_for(rev: &str) -> ReleaseInfo {
    ReleaseInfo {
        tag: format!("main@{rev}"),
        name: format!("Discord Phoenix main@{rev}"),
        body: String::new(),
        html_url: String::new(),
        prerelease: true,
        published_at: String::new(),
        asset: None,
        sha256sums_url: None,
    }
}

pub fn observe(baseline: Option<&str>, current: Option<&str>, exe: &Path) -> Option<UpdateStatus> {
    let current = current?;
    if baseline == Some(current) {
        return None;
    }
    Some(UpdateStatus::ReadyToRestart { release: release_for(current), path: exe.to_path_buf() })
}

#[cfg(target_os = "linux")]
fn refresh(dir: &Path, exe: &Path) -> bool {
    let baseline = BASELINE.get().cloned().flatten();
    let next = observe(baseline.as_deref(), read_rev(dir).as_deref(), exe);
    let mut slot = READY.lock();
    if *slot == next {
        return false;
    }
    *slot = next;
    true
}

#[cfg(target_os = "linux")]
fn watch_loop(dir: PathBuf, exe: PathBuf, on_change: Arc<dyn Fn() + Send + Sync>) {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: inotify_init1 has no preconditions; the returned descriptor is checked below.
    let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    if fd < 0 {
        return;
    }
    let Ok(cdir) = CString::new(dir.as_os_str().as_bytes()) else { return };
    let mask = libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_CREATE;
    // SAFETY: fd is a live inotify descriptor and cdir is a NUL-terminated path.
    if unsafe { libc::inotify_add_watch(fd, cdir.as_ptr(), mask) } < 0 {
        // SAFETY: fd was opened above and is not used afterwards.
        unsafe { libc::close(fd) };
        return;
    }
    let mut buf = [0u8; 4096];
    loop {
        // SAFETY: buf is a valid writable buffer of the given length.
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n <= 0 {
            break;
        }
        if event_names(&buf[..n as usize]).iter().any(|name| name == REV_FILE) && refresh(&dir, &exe) {
            on_change();
        }
    }
    // SAFETY: fd was opened above and the loop no longer reads from it.
    unsafe { libc::close(fd) };
}

#[cfg(target_os = "linux")]
pub fn event_names(buf: &[u8]) -> Vec<String> {
    let head = std::mem::size_of::<libc::inotify_event>();
    let mut names = Vec::new();
    let mut at = 0;
    while at + head <= buf.len() {
        let len = u32::from_ne_bytes([buf[at + 12], buf[at + 13], buf[at + 14], buf[at + 15]]) as usize;
        let start = at + head;
        let end = (start + len).min(buf.len());
        let raw = &buf[start..end];
        let name = raw.split(|b| *b == 0).next().unwrap_or_default();
        names.push(String::from_utf8_lossy(name).into_owned());
        at = start + len;
    }
    names
}

pub fn start(on_change: Arc<dyn Fn() + Send + Sync>) {
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(dir) = install_dir(&exe) else { return };
    if BASELINE.set(read_rev(&dir)).is_err() {
        return;
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::thread::Builder::new().name("phoenix-local-update".into()).spawn(move || watch_loop(dir, exe, on_change));
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (dir, exe, on_change);
}


pub fn encode_bounds(b: &WindowBounds) -> String {
    let (kind, r) = match b {
        WindowBounds::Windowed(r) => ("w", r),
        WindowBounds::Maximized(r) => ("m", r),
        WindowBounds::Fullscreen(r) => ("f", r),
    };
    let f = |p: Pixels| f32::from(p).round() as i64;
    format!("{kind},{},{},{},{}", f(r.origin.x), f(r.origin.y), f(r.size.width), f(r.size.height))
}

pub fn decode_bounds(raw: &str) -> Option<WindowBounds> {
    let mut it = raw.split(',');
    let kind = it.next()?;
    let mut n = || it.next()?.trim().parse::<f32>().ok();
    let (x, y, w, h) = (n()?, n()?, n()?, n()?);
    if w < 1. || h < 1. {
        return None;
    }
    let r: Bounds<Pixels> = Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
    match kind {
        "w" => Some(WindowBounds::Windowed(r)),
        "m" => Some(WindowBounds::Maximized(r)),
        "f" => Some(WindowBounds::Fullscreen(r)),
        _ => None,
    }
}

pub fn restored_bounds() -> Option<WindowBounds> {
    static TAKEN: OnceLock<Option<WindowBounds>> = OnceLock::new();
    *TAKEN.get_or_init(|| {
        let raw = std::env::var(BOUNDS_ENV).ok()?;
        // SAFETY: called once on the main thread while opening the first window, before other threads read the environment.
        unsafe { std::env::remove_var(BOUNDS_ENV) };
        decode_bounds(&raw)
    })
}

pub fn route_url(guild: Option<u64>, channel: Option<u64>) -> Option<String> {
    let channel = channel?;
    let guild = guild.map_or_else(|| "@me".to_string(), |g| g.to_string());
    Some(format!("{}://-/channels/{guild}/{channel}", crate::deeplink::PROTOCOL))
}

pub fn restart_args(args: &[String], url: Option<&str>) -> Vec<String> {
    let prefix = format!("{}://", crate::deeplink::PROTOCOL);
    let mut out = Vec::new();
    let mut skip_next = false;
    for a in args.iter().skip(1) {
        if skip_next {
            skip_next = false;
            continue;
        }
        if a == "--url" || a == "--" {
            skip_next = a == "--";
            continue;
        }
        if a.to_ascii_lowercase().starts_with(&prefix) {
            continue;
        }
        out.push(a.clone());
    }
    out.extend(url.map(str::to_string));
    out
}

pub struct Restart {
    pub exe: PathBuf,
    pub args: Vec<String>,
    pub bounds: Option<String>,
}

static PENDING: Mutex<Option<Restart>> = Mutex::new(None);

pub fn schedule(r: Restart) {
    *PENDING.lock() = Some(r);
}

pub fn pending() -> bool {
    PENDING.lock().is_some()
}

pub fn exec_pending() {
    let Some(r) = PENDING.lock().take() else { return };
    let mut cmd = std::process::Command::new(&r.exe);
    cmd.args(&r.args);
    if let Some(b) = &r.bounds {
        cmd.env(BOUNDS_ENV, b);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = cmd.exec();
        tracing::warn!("restart exec failed: {err}");
    }
    #[cfg(not(unix))]
    if cmd.spawn().is_ok() {
        std::process::exit(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rev_change_marks_ready_and_same_rev_does_not() {
        let exe = Path::new("/opt/phx/discord-phoenix");
        assert_eq!(observe(Some("abc"), Some("abc"), exe), None);
        assert_eq!(observe(Some("abc"), None, exe), None);
        let Some(UpdateStatus::ReadyToRestart { release, path }) = observe(Some("abc"), Some("def"), exe) else { panic!("not ready") };
        assert_eq!(release.tag, "main@def");
        assert_eq!(path, exe);
        assert!(observe(None, Some("def"), exe).is_some());
    }

    #[test]
    fn rev_file_is_read_trimmed_and_locates_the_install() {
        let dir = std::env::temp_dir().join(format!("phx-local-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("discord-phoenix");
        assert_eq!(install_dir(&exe), None);
        std::fs::write(dir.join(REV_FILE), "d1dd79a5\n").unwrap();
        assert_eq!(install_dir(&exe).as_deref(), Some(dir.as_path()));
        assert_eq!(read_rev(&dir).as_deref(), Some("d1dd79a5"));
        std::fs::write(dir.join(REV_FILE), "  \n").unwrap();
        assert_eq!(read_rev(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn inotify_names_are_parsed_from_packed_events() {
        let head = std::mem::size_of::<libc::inotify_event>();
        let mut buf = Vec::new();
        for name in ["discord-phoenix.new", "REV"] {
            let mut ev = vec![0u8; head];
            let len = 32u32;
            ev[12..16].copy_from_slice(&len.to_ne_bytes());
            let mut n = name.as_bytes().to_vec();
            n.resize(len as usize, 0);
            buf.extend(ev);
            buf.extend(n);
        }
        assert_eq!(event_names(&buf), vec!["discord-phoenix.new".to_string(), "REV".to_string()]);
    }

    #[test]
    fn bounds_round_trip() {
        let r = Bounds::new(point(px(120.), px(80.)), size(px(1280.), px(720.)));
        for b in [WindowBounds::Windowed(r), WindowBounds::Maximized(r), WindowBounds::Fullscreen(r)] {
            assert_eq!(decode_bounds(&encode_bounds(&b)), Some(b));
        }
        assert_eq!(decode_bounds("w,1,2,0,5"), None);
        assert_eq!(decode_bounds("x,1,2,3,4"), None);
        assert_eq!(decode_bounds("garbage"), None);
    }

    #[test]
    fn restart_keeps_flags_and_replaces_the_route() {
        let url = route_url(Some(1369382919948210248), Some(1576039645127385188));
        assert_eq!(url.as_deref(), Some("discord://-/channels/1369382919948210248/1576039645127385188"));
        assert_eq!(route_url(None, Some(5)).as_deref(), Some("discord://-/channels/@me/5"));
        assert_eq!(route_url(Some(1), None), None);
        let args: Vec<String> = ["phx", "--multi-instance", "discord://-/channels/1/2", "--url", "--", "discord://x"].iter().map(|s| s.to_string()).collect();
        assert_eq!(restart_args(&args, url.as_deref()), vec!["--multi-instance".to_string(), url.clone().unwrap()]);
        assert_eq!(restart_args(&args[..2], None), vec!["--multi-instance".to_string()]);
    }
}
