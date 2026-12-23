use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

static ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn transition(current: &AtomicBool, want: bool) -> Option<bool> {
    (current.swap(want, Ordering::AcqRel) != want).then_some(want)
}

fn sender() -> Option<&'static mpsc::Sender<bool>> {
    static TX: OnceLock<Option<mpsc::Sender<bool>>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<bool>();
        std::thread::Builder::new()
            .name("phoenix-keep-awake".into())
            .spawn(move || worker(rx))
            .ok()
            .map(|_| tx)
    })
    .as_ref()
}

#[cfg(windows)]
fn worker(rx: mpsc::Receiver<bool>) {
    use windows::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState};

    while let Ok(active) = rx.recv() {
        let flags = if active { ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED } else { ES_CONTINUOUS };
        // SAFETY: SetThreadExecutionState takes only bitflags and scopes the request to this persistent thread.
        unsafe {
            SetThreadExecutionState(flags);
        }
    }
    // SAFETY: clear execution state request on exit.
    unsafe {
        SetThreadExecutionState(ES_CONTINUOUS);
    }
}

#[cfg(target_os = "linux")]
fn worker(rx: mpsc::Receiver<bool>) {
    let mut conn: Option<zbus::Connection> = None;
    let mut cookie: Option<(String, u32)> = None;

    while let Ok(active) = rx.recv() {
        if active {
            if cookie.is_some() {
                continue;
            }
            if conn.is_none() {
                conn = zbus::block_on(zbus::Connection::session()).ok();
            }
            let Some(c) = conn.as_ref() else { continue };
            let got = zbus::block_on(async {
                for path in ["/org/freedesktop/ScreenSaver", "/ScreenSaver"] {
                    let Ok(proxy) = zbus::Proxy::new(c, "org.freedesktop.ScreenSaver", path, "org.freedesktop.ScreenSaver").await else {
                        continue;
                    };
                    if let Ok(token) = proxy.call::<_, _, u32>("Inhibit", &("discord-phoenix", "Active video call or stream")).await {
                        return Some((path.to_owned(), token));
                    }
                }
                None
            });
            if got.is_none() {
                tracing::debug!("keep-awake: org.freedesktop.ScreenSaver.Inhibit unavailable");
            }
            cookie = got;
        } else if let Some((path, token)) = cookie.take()
            && let Some(c) = conn.as_ref()
        {
            let _ = zbus::block_on(async {
                let proxy = zbus::Proxy::new(c, "org.freedesktop.ScreenSaver", path.as_str(), "org.freedesktop.ScreenSaver").await.ok()?;
                proxy.call::<_, _, ()>("UnInhibit", &(token,)).await.ok()
            });
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn worker(rx: mpsc::Receiver<bool>) {
    while rx.recv().is_ok() {}
}

pub fn sync(want: bool) {
    if std::env::var_os("PHOENIX_NO_KEEP_AWAKE").is_some() || phoenix_base::paths::is_sandboxed() {
        return;
    }
    let Some(next) = transition(&ACTIVE, want) else { return };
    if let Some(tx) = sender() {
        let _ = tx.send(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transition_only_fires_on_edges() {
        let state = AtomicBool::new(false);
        assert_eq!(transition(&state, false), None);
        assert_eq!(transition(&state, true), Some(true));
        assert_eq!(transition(&state, true), None);
        assert_eq!(transition(&state, false), Some(false));
        assert_eq!(transition(&state, false), None);
    }
}
