pub type OnIdle = Box<dyn FnMut(usize, bool) + Send>;
type Shared = std::sync::Arc<parking_lot::Mutex<OnIdle>>;

pub const LOCK: usize = usize::MAX;

pub fn spawn(timeouts_ms: Vec<u32>, on: OnIdle) {
    if timeouts_ms.is_empty() {
        return;
    }
    let on: Shared = std::sync::Arc::new(parking_lot::Mutex::new(on));
    let locks = on.clone();
    let _ = std::thread::Builder::new().name("idle-watch".into()).spawn(move || {
        if run(timeouts_ms, on).is_none() {
            tracing::info!("no idle notifier on this session, staying online");
        }
    });
    let _ = std::thread::Builder::new().name("lock-watch".into()).spawn(move || {
        if watch_lock(locks).is_none() {
            tracing::info!("no logind session, screen lock is not tracked");
        }
    });
}

#[cfg(target_os = "linux")]
fn run(timeouts_ms: Vec<u32>, on: Shared) -> Option<()> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("WAYLAND_SOCKET").is_some() {
        return wl::run(timeouts_ms, on);
    }
    let x = x11::Idle::connect()?;
    poll(&timeouts_ms, &on, || x.idle_ms())
}

#[cfg(any(windows, target_os = "macos"))]
fn run(timeouts_ms: Vec<u32>, on: Shared) -> Option<()> {
    poll(&timeouts_ms, &on, native::idle_ms)
}

#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
fn poll(timeouts_ms: &[u32], on: &Shared, idle_ms: impl Fn() -> Option<u64>) -> Option<()> {
    let mut idled = vec![false; timeouts_ms.len()];
    loop {
        let idle = idle_ms()?;
        for (i, change) in poll_changes(timeouts_ms, &mut idled, idle) {
            (*on.lock())(i, change);
        }
        std::thread::sleep(std::time::Duration::from_secs(5));
    }
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
fn run(_: Vec<u32>, _: Shared) -> Option<()> {
    None
}

pub fn poll_changes(timeouts_ms: &[u32], idled: &mut [bool], idle_ms: u64) -> Vec<(usize, bool)> {
    let mut out = Vec::new();
    for (i, (t, was)) in timeouts_ms.iter().zip(idled.iter_mut()).enumerate() {
        let now = idle_ms >= u64::from(*t);
        if now != *was {
            *was = now;
            out.push((i, now));
        }
    }
    out
}

#[cfg(windows)]
mod native {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    pub fn idle_ms() -> Option<u64> {
        let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        // SAFETY: info is a valid, initialised LASTINPUTINFO with cbSize set, as the API requires.
        let ok = unsafe { GetLastInputInfo(&mut info) };
        if ok == 0 {
            return None;
        }
        // SAFETY: GetTickCount has no preconditions.
        let now = unsafe { GetTickCount() };
        Some(u64::from(now.wrapping_sub(info.dwTime)))
    }
}

#[cfg(target_os = "macos")]
mod native {
    const HID_SYSTEM_STATE: i32 = 1;
    const ANY_INPUT_EVENT: u32 = u32::MAX;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    }

    pub fn idle_ms() -> Option<u64> {
        // SAFETY: plain query on the HID system state, no pointers involved.
        let secs = unsafe { CGEventSourceSecondsSinceLastEventType(HID_SYSTEM_STATE, ANY_INPUT_EVENT) };
        (secs.is_finite() && secs >= 0.).then(|| (secs * 1000.) as u64)
    }
}

#[cfg(target_os = "linux")]
fn watch_lock(on: Shared) -> Option<()> {
    const LOGIND: &str = "org.freedesktop.login1";
    let (_conn, session) = zbus::block_on(async {
        let conn = zbus::Connection::system().await.ok()?;
        let manager = zbus::Proxy::new(&conn, LOGIND, "/org/freedesktop/login1", "org.freedesktop.login1.Manager").await.ok()?;
        let path: zbus::zvariant::OwnedObjectPath = manager.call("GetSession", &("auto",)).await.ok()?;
        let session = zbus::Proxy::new(&conn, LOGIND, path, "org.freedesktop.login1.Session").await.ok()?;
        Some((conn, session))
    })?;
    let mut locked = false;
    loop {
        let now = zbus::block_on(session.get_property::<bool>("LockedHint")).ok()?;
        if let Some(change) = lock_change(&mut locked, now) {
            (*on.lock())(LOCK, change);
        }
        std::thread::sleep(std::time::Duration::from_secs(10));
    }
}

#[cfg(windows)]
fn watch_lock(on: Shared) -> Option<()> {
    use windows_sys::Win32::System::StationsAndDesktops::{CloseDesktop, DESKTOP_SWITCHDESKTOP, OpenInputDesktop};

    let is_desktop_locked = || {
        // SAFETY: OpenInputDesktop takes no pointers; a non-null handle is closed immediately.
        let h = unsafe { OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP) };
        if h.is_null() {
            true
        } else {
            // SAFETY: h is a valid desktop handle returned by OpenInputDesktop.
            unsafe {
                CloseDesktop(h);
            }
            false
        }
    };
    let mut locked = is_desktop_locked();
    loop {
        std::thread::sleep(std::time::Duration::from_secs(10));
        let now = is_desktop_locked();
        if let Some(change) = lock_change(&mut locked, now) {
            (*on.lock())(LOCK, change);
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn watch_lock(_: Shared) -> Option<()> {
    None
}

pub fn lock_change(last: &mut bool, now: bool) -> Option<bool> {
    (*last != now).then(|| {
        *last = now;
        now
    })
}

#[cfg(target_os = "linux")]
mod x11 {
    use std::io::IoSlice;

    use x11rb::connection::{Connection, RequestConnection};
    use x11rb::errors::ParseError;
    use x11rb::rust_connection::RustConnection;
    use x11rb::x11_utils::TryParse;

    const EXTENSION: &str = "MIT-SCREEN-SAVER";
    const QUERY_INFO: u8 = 1;

    struct Info(u32);

    impl TryParse for Info {
        fn try_parse(v: &[u8]) -> Result<(Self, &[u8]), ParseError> {
            let ms = v.get(16..20).ok_or(ParseError::InsufficientData)?;
            let rest = v.get(32..).ok_or(ParseError::InsufficientData)?;
            Ok((Info(u32::from_ne_bytes([ms[0], ms[1], ms[2], ms[3]])), rest))
        }
    }

    pub(super) struct Idle {
        conn: RustConnection,
        opcode: u8,
        root: u32,
    }

    impl Idle {
        pub(super) fn connect() -> Option<Self> {
            std::env::var_os("DISPLAY")?;
            let (conn, screen) = x11rb::connect(None).ok()?;
            let opcode = conn.extension_information(EXTENSION).ok()??.major_opcode;
            let root = conn.setup().roots.get(screen)?.root;
            Some(Self { conn, opcode, root })
        }

        pub(super) fn idle_ms(&self) -> Option<u64> {
            let req = query_info(self.opcode, self.root);
            let cookie = self.conn.send_request_with_reply::<Info>(&[IoSlice::new(&req)], Vec::new()).ok()?;
            cookie.reply().ok().map(|i| u64::from(i.0))
        }
    }

    pub(super) fn query_info(opcode: u8, root: u32) -> [u8; 8] {
        let r = root.to_ne_bytes();
        let len = 2u16.to_ne_bytes();
        [opcode, QUERY_INFO, len[0], len[1], r[0], r[1], r[2], r[3]]
    }

    #[cfg(test)]
    pub(super) fn parse_idle(reply: &[u8]) -> Option<u32> {
        Info::try_parse(reply).ok().map(|(i, _)| i.0)
    }
}

#[cfg(target_os = "linux")]
mod wl {
    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::{wl_registry, wl_seat::{self, WlSeat}};
    use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
    use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{self, ExtIdleNotificationV1};
    use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::{self, ExtIdleNotifierV1};

    use super::Shared;

    struct State {
        on: Shared,
    }

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
        fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
    }

    impl Dispatch<WlSeat, ()> for State {
        fn event(_: &mut Self, _: &WlSeat, _: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
    }

    impl Dispatch<ExtIdleNotifierV1, ()> for State {
        fn event(_: &mut Self, _: &ExtIdleNotifierV1, _: ext_idle_notifier_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
    }

    impl Dispatch<ExtIdleNotificationV1, usize> for State {
        fn event(
            state: &mut Self,
            _: &ExtIdleNotificationV1,
            ev: ext_idle_notification_v1::Event,
            which: &usize,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match ev {
                ext_idle_notification_v1::Event::Idled => (*state.on.lock())(*which, true),
                ext_idle_notification_v1::Event::Resumed => (*state.on.lock())(*which, false),
                _ => {}
            }
        }
    }

    pub(super) fn run(timeouts_ms: Vec<u32>, on: Shared) -> Option<()> {
        let conn = Connection::connect_to_env().ok()?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn).ok()?;
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=1, ()).ok()?;
        let notifier: ExtIdleNotifierV1 = globals.bind(&qh, 1..=2, ()).ok()?;
        let _watches: Vec<ExtIdleNotificationV1> = timeouts_ms
            .iter()
            .enumerate()
            .map(|(i, t)| {
                if notifier.version() >= 2 {
                    notifier.get_input_idle_notification(*t, &seat, &qh, i)
                } else {
                    notifier.get_idle_notification(*t, &seat, &qh, i)
                }
            })
            .collect();
        let mut state = State { on };
        loop {
            queue.blocking_dispatch(&mut state).ok()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{lock_change, poll_changes};

    #[test]
    fn polled_idle_reports_each_threshold_once() {
        let t = [60_000, 600_000];
        let mut idled = [false, false];
        assert!(poll_changes(&t, &mut idled, 1_000).is_empty());
        assert_eq!(poll_changes(&t, &mut idled, 61_000), vec![(0, true)]);
        assert!(poll_changes(&t, &mut idled, 62_000).is_empty());
        assert_eq!(poll_changes(&t, &mut idled, 700_000), vec![(1, true)]);
        assert_eq!(poll_changes(&t, &mut idled, 10), vec![(0, false), (1, false)]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn x11_screen_saver_query_matches_the_wire_format() {
        let req = super::x11::query_info(140, 0x0000_04a1);
        assert_eq!(req[0], 140);
        assert_eq!(req[1], 1);
        assert_eq!(u16::from_ne_bytes([req[2], req[3]]), 2);
        assert_eq!(u32::from_ne_bytes([req[4], req[5], req[6], req[7]]), 0x04a1);
        let mut reply = [0u8; 32];
        reply[0] = 1;
        reply[16..20].copy_from_slice(&90_000u32.to_ne_bytes());
        assert_eq!(super::x11::parse_idle(&reply), Some(90_000));
        assert_eq!(super::x11::parse_idle(&reply[..20]), None);
    }

    #[test]
    fn lock_changes_fire_once_per_transition() {
        let mut last = false;
        assert_eq!(lock_change(&mut last, false), None);
        assert_eq!(lock_change(&mut last, true), Some(true));
        assert_eq!(lock_change(&mut last, true), None);
        assert_eq!(lock_change(&mut last, false), Some(false));
    }
}
