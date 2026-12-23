use std::sync::Arc;

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) fn online(state: u32) -> Option<bool> {
    match state {
        50.. => Some(true),
        10 | 20 | 30 => Some(false),
        _ => None,
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub(super) fn watch(_: &Arc<super::Inner>) {}

#[cfg(windows)]
pub(super) fn watch(inner: &Arc<super::Inner>) {
    static WATCH: std::sync::Once = std::sync::Once::new();
    WATCH.call_once(|| {
        let inner = inner.clone();
        let _ = std::thread::Builder::new().name("net-watch".into()).spawn(move || {
            use std::sync::mpsc;
            use std::time::Duration;
            use windows::Win32::Foundation::HANDLE;
            use windows::Win32::NetworkManagement::IpHelper::{MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE, NotifyIpInterfaceChange};
            use windows::Win32::Networking::NetworkListManager::{INetworkListManager, NetworkListManager};
            use windows::Win32::Networking::WinSock::AF_UNSPEC;
            use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};

            unsafe extern "system" fn ip_change_cb(
                ctx: *const core::ffi::c_void,
                _row: *const MIB_IPINTERFACE_ROW,
                _notification_type: MIB_NOTIFICATION_TYPE,
            ) {
                if !ctx.is_null() {
                    // SAFETY: ctx points to a leaked SyncSender<()> that lives for the process lifetime.
                    let tx = unsafe { &*(ctx as *const mpsc::SyncSender<()>) };
                    let _ = tx.try_send(());
                }
            }

            let is_online = || {
                // SAFETY: COM is initialized on this thread with COINIT_MULTITHREADED.
                unsafe {
                    CoCreateInstance::<_, INetworkListManager>(&NetworkListManager, None, CLSCTX_ALL)
                        .and_then(|nlm| nlm.IsConnectedToInternet())
                        .ok()
                        .map(|b| b.as_bool())
                }
            };

            // SAFETY: COM is initialized for this worker thread; NotifyIpInterfaceChange holds ctx for the process lifetime.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let (tx, rx) = mpsc::sync_channel::<()>(1);
                let ctx = Box::into_raw(Box::new(tx)) as *const core::ffi::c_void;
                let mut handle = HANDLE::default();
                let err = NotifyIpInterfaceChange(AF_UNSPEC, Some(ip_change_cb), Some(ctx), false, &mut handle);
                if err.0 != 0 {
                    tracing::info!(code = err.0, "no Windows network change notifier");
                    drop(Box::from_raw(ctx as *mut mpsc::SyncSender<()>));
                    return;
                }
                let mut last = is_online();
                while rx.recv().is_ok() {
                    std::thread::sleep(Duration::from_millis(400));
                    while rx.try_recv().is_ok() {}
                    if let Some(up) = is_online()
                        && last.replace(up) != Some(up)
                        && let Some(s) = inner.session.lock().clone()
                    {
                        let _ = s.gateway.network_changed(up);
                    }
                }
            }
        });
    });
}

#[cfg(target_os = "linux")]
pub(super) fn watch(inner: &Arc<super::Inner>) {
    static WATCH: std::sync::Once = std::sync::Once::new();
    WATCH.call_once(|| {
        let inner = inner.clone();
        let _ = std::thread::Builder::new().name("net-watch".into()).spawn(move || {
            let on = move |up: bool| {
                if let Some(s) = inner.session.lock().clone() {
                    let _ = s.gateway.network_changed(up);
                }
            };
            if let Err(e) = zbus::block_on(run(&on)) {
                tracing::info!("no network state notifier: {e}");
            }
        });
    });
}

#[cfg(target_os = "linux")]
async fn run(on: &dyn Fn(bool)) -> zbus::Result<()> {
    use futures::StreamExt;
    let conn = zbus::Connection::system().await?;
    let proxy = zbus::Proxy::new(&conn, "org.freedesktop.NetworkManager", "/org/freedesktop/NetworkManager", "org.freedesktop.NetworkManager").await?;
    let mut changes = proxy.receive_signal("StateChanged").await?;
    let mut last = None;
    while let Some(m) = changes.next().await {
        let Some(up) = m.body().deserialize::<u32>().ok().and_then(online) else { continue };
        if last.replace(up) != Some(up) {
            on(up);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::online;

    #[test]
    fn network_manager_states_map_to_online_and_offline() {
        assert_eq!(online(70), Some(true));
        assert_eq!(online(50), Some(true));
        assert_eq!(online(40), None);
        assert_eq!(online(20), Some(false));
        assert_eq!(online(10), Some(false));
        assert_eq!(online(0), None);
    }
}
