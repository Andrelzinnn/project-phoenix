use std::{path::Path, time::Duration};

use gpui::{AnyElement, App, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, WeakEntity, div, svg};
use phoenix_backend::types::local_prefs::LocalPrefs;
use phoenix_i18n::t;
use phoenix_theme::{c, generated::idx, icons, m, tok, z};

pub trait StreamerHost: Sized + 'static {
    fn streamer_prefs(&self) -> &LocalPrefs;
    fn update_local(&mut self, f: impl FnOnce(&mut LocalPrefs), cx: &mut Context<Self>);
}

pub const TOOLS: &[(&str, &[&str])] = &[
    ("OBS", &["obs/obs.exe", "obs32.exe", "obs64.exe", "OBS.app", "obs"]),
    ("XSplit", &["XSplit.Gamecaster.exe", "XSplit.Core.exe", "Gamecaster.exe"]),
    ("Bebo", &["bebo.exe"]),
    ("Streamlabs Desktop", &["Streamlabs OBS.exe", "Streamlabs Desktop.exe", "Streamlabs Desktop.app"]),
    ("Twitch Studio", &["TwitchStudio.exe", "Twitch Studio.app"]),
];

const POLL: Duration = Duration::from_secs(5);

fn executables() -> impl Iterator<Item = String> {
    TOOLS.iter().flat_map(|(_, exes)| exes.iter()).map(|e| e.to_lowercase())
}

pub fn is_streamer_tool(exe_path: &str) -> bool {
    let lower = exe_path.to_lowercase();
    let base = lower.rsplit('/').next().unwrap_or_default().rsplit('\\').next().unwrap_or_default();
    if executables().any(|e| e == base) {
        return true;
    }
    executables().any(|e| {
        lower.ends_with(&e) && {
            let at = lower.len() - e.len();
            at == 0 || matches!(lower.as_bytes()[at - 1], b'/' | b'\\')
        }
    })
}

fn candidates(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(exe) = std::fs::read_link(dir.join("exe")) {
        out.push(exe.to_string_lossy().trim_end_matches(" (deleted)").to_owned());
    }
    if let Ok(cmd) = std::fs::read(dir.join("cmdline"))
        && let Some(arg0) = cmd.split(|b| *b == 0).next().filter(|a| !a.is_empty())
    {
        out.push(String::from_utf8_lossy(arg0).into_owned());
    }
    out
}

#[derive(Default)]
pub struct Scanner {
    seen: std::collections::HashMap<u32, bool>,
    passes: u32,
}

impl Scanner {
    pub fn count(&mut self, proc_root: &Path) -> usize {
        let Ok(entries) = std::fs::read_dir(proc_root) else {
            self.seen.clear();
            return 0;
        };
        if self.passes.is_multiple_of(FULL_EVERY) {
            self.seen.clear();
        }
        self.passes = self.passes.wrapping_add(1);
        let mut next = std::collections::HashMap::with_capacity(self.seen.len());
        for e in entries.flatten() {
            let Some(pid) = e.file_name().to_str().filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).and_then(|n| n.parse::<u32>().ok()) else {
                continue;
            };
            let hit = match self.seen.get(&pid) {
                Some(h) => *h,
                None => candidates(&e.path()).iter().any(|c| is_streamer_tool(c)),
            };
            next.insert(pid, hit);
        }
        self.seen = next;
        self.seen.values().filter(|h| **h).count()
    }

    #[cfg(windows)]
    pub fn count_windows(&mut self) -> usize {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
        use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
        use windows::core::PWSTR;

        if self.passes.is_multiple_of(FULL_EVERY) {
            self.seen.clear();
        }
        self.passes = self.passes.wrapping_add(1);
        let mut next = std::collections::HashMap::with_capacity(self.seen.len());
        // SAFETY: snapshot handle and opened process handles are checked and closed before returning.
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                self.seen.clear();
                return 0;
            };
            let mut pe = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            if Process32FirstW(snap, &mut pe).is_ok() {
                let mut buf = vec![0u16; 1024];
                loop {
                    let pid = pe.th32ProcessID;
                    let hit = match self.seen.get(&pid) {
                        Some(h) => *h,
                        None => {
                            let end = pe.szExeFile.iter().position(|&c| c == 0).unwrap_or(pe.szExeFile.len());
                            let name = String::from_utf16_lossy(&pe.szExeFile[..end]);
                            if is_streamer_tool(&name) {
                                true
                            } else if let Ok(proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                                let mut len = buf.len() as u32;
                                let full = QueryFullProcessImageNameW(proc, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
                                    .ok()
                                    .map(|()| String::from_utf16_lossy(&buf[..len as usize]));
                                let _ = CloseHandle(proc);
                                full.is_some_and(|p| is_streamer_tool(&p))
                            } else {
                                false
                            }
                        }
                    };
                    next.insert(pid, hit);
                    if Process32NextW(snap, &mut pe).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
        self.seen = next;
        self.seen.values().filter(|h| **h).count()
    }
}

const FULL_EVERY: u32 = 12;

pub fn scan(proc_root: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(proc_root) else { return 0 };
    entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
        .filter(|e| candidates(&e.path()).iter().any(|c| is_streamer_tool(c)))
        .count()
}

pub fn auto_toggle(prefs: &mut LocalPrefs, count: usize) -> bool {
    if !prefs.flag("streamer-auto", true) {
        return false;
    }
    prefs.ui.insert("streamer".into(), u64::from(count > 0));
    true
}

pub fn enabled(prefs: &LocalPrefs) -> bool {
    prefs.flag("streamer", false)
}

pub fn hides_invites(prefs: &LocalPrefs) -> bool {
    enabled(prefs) && prefs.flag("st-invites", true)
}

pub fn on_tools_changed<H: StreamerHost>(app: &mut H, count: usize, cx: &mut Context<H>) {
    let mut next = app.streamer_prefs().clone();
    if auto_toggle(&mut next, count) && &next != app.streamer_prefs() {
        app.update_local(|p| *p = next, cx);
    }
}

pub fn disable<H: StreamerHost>(app: &mut H, cx: &mut Context<H>) {
    app.update_local(|p| {
        p.ui.insert("streamer".into(), 0);
    }, cx);
}

pub const NOTICE_H: f32 = 37.;

pub fn notice<H: StreamerHost>(app: &H, cx: &mut Context<H>) -> Option<AnyElement> {
    if !enabled(app.streamer_prefs()) {
        return None;
    }
    let white = c(tok(idx::WHITE));
    let close = div()
        .id("streamer-notice-close")
        .absolute()
        .top_0()
        .right_0()
        .size(z(36.))
        .flex()
        .items_center()
        .cursor_pointer()
        .on_click(cx.listener(|a, _, _, cx| disable(a, cx)))
        .child(svg().path(icons::path("close-small")).size(z(18.)).text_color(white));
    let button = div()
        .id("streamer-notice-disable")
        .ml(z(10.))
        .h(z(24.))
        .px(z(10.))
        .flex()
        .items_center()
        .rounded(z(3.))
        .border_1()
        .border_color(white)
        .line_height(z(22.))
        .cursor_pointer()
        .hover(|s| s.bg(c(tok(idx::BACKGROUND_MOD_SUBTLE))))
        .on_click(cx.listener(|a, _, _, cx| disable(a, cx)))
        .child(t!("streamer.disable"));
    Some(
        div()
            .id("streamer-notice")
            .absolute()
            .top_0()
            .right_0()
            .left(z(m::server_bar_w()))
            .h(z(NOTICE_H))
            .pl(z(4.))
            .pr(z(28.))
            .bg(c(tok(idx::PLATFORM_TWITCH)))
            .border_t_1()
            .border_l_1()
            .border_color(c(tok(idx::APP_FRAME_BORDER)))
            .rounded_tl(z(8.))
            .flex()
            .items_center()
            .justify_center()
            .text_size(z(14.))
            .line_height(z(36.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(white)
            .child(close)
            .child(t!("streamer.notice"))
            .child(button)
            .into_any_element(),
    )
}

pub fn watch<H: StreamerHost>(app: WeakEntity<H>, cx: &mut App) {
    if !cfg!(any(target_os = "linux", windows)) || std::env::var_os("PHOENIX_NO_STREAMER_SCAN").is_some() {
        return;
    }
    cx.spawn(async move |cx| {
        let mut last = 0;
        let mut scanner = Scanner::default();
        loop {
            let Ok(auto) = app.read_with(cx, |a, _| a.streamer_prefs().flag("streamer-auto", true)) else { break };
            if !auto {
                cx.background_executor().timer(POLL).await;
                continue;
            }
            let (s, count) = cx
                .background_executor()
                .spawn(async move {
                    #[cfg(target_os = "linux")]
                    let n = scanner.count(Path::new("/proc"));
                    #[cfg(windows)]
                    let n = scanner.count_windows();
                    (scanner, n)
                })
                .await;
            scanner = s;
            if count != last {
                last = count;
                if app.update(cx, |a, cx| on_tools_changed(a, count, cx)).is_err() {
                    break;
                }
            }
            cx.background_executor().timer(POLL).await;
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_like_the_running_game_store() {
        assert!(is_streamer_tool("/usr/bin/obs"));
        assert!(is_streamer_tool("/app/bin/obs"));
        assert!(is_streamer_tool("obs"));
        assert!(is_streamer_tool("C:\\Program Files\\XSplit\\XSplit.Core.exe"));
        assert!(is_streamer_tool("/home/u/.wine/drive_c/Program Files/obs-studio/bin/64bit/obs64.exe"));
        assert!(is_streamer_tool("/games/obs/obs.exe"));
        assert!(!is_streamer_tool("Z:\\games\\obs\\obs.exe"));
        assert!(!is_streamer_tool("/usr/bin/obs-browser-page"));
        assert!(!is_streamer_tool("/usr/bin/jobs"));
        assert!(!is_streamer_tool("/usr/bin/spotify"));
        assert!(!is_streamer_tool(""));
    }

    #[cfg(unix)]
    #[test]
    fn scan_counts_matching_processes() {
        let root = std::env::temp_dir().join(format!("phoenix-proc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let proc_dir = |pid: &str, cmd: &[u8]| {
            let d = root.join(pid);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("cmdline"), cmd).unwrap();
            d
        };
        proc_dir("10", b"/usr/bin/obs\0--startreplaybuffer\0");
        proc_dir("11", b"C:\\XSplit\\XSplit.Core.exe\0");
        proc_dir("12", b"/usr/bin/bash\0");
        proc_dir("self", b"/usr/bin/obs\0");
        let exe = proc_dir("13", b"");
        std::os::unix::fs::symlink("/opt/obs/bin/obs", exe.join("exe")).unwrap();
        assert_eq!(scan(&root), 3);
        let mut s = Scanner::default();
        assert_eq!(s.count(&root), 3);
        proc_dir("14", b"obs64.exe\0");
        assert_eq!(s.count(&root), 4);
        std::fs::remove_dir_all(root.join("10")).unwrap();
        assert_eq!(s.count(&root), 3);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(s.count(&root), 0);
        assert_eq!(scan(&root), 0);
    }

    #[test]
    fn auto_toggle_follows_the_tool_count() {
        let mut p = LocalPrefs::default();
        assert!(auto_toggle(&mut p, 1));
        assert!(enabled(&p));
        assert!(hides_invites(&p));
        assert!(auto_toggle(&mut p, 0));
        assert!(!enabled(&p));
        p.ui.insert("streamer-auto".into(), 0);
        assert!(!auto_toggle(&mut p, 2));
        assert!(!enabled(&p));
        p.ui.insert("streamer".into(), 1);
        p.ui.insert("st-invites".into(), 0);
        assert!(!hides_invites(&p));
    }
}
