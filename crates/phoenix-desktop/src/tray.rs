#[cfg(target_os = "linux")]
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use std::sync::atomic::{AtomicBool, Ordering};

use std::time::Duration;

use futures::{StreamExt, channel::mpsc};
use gpui::{App, Global, WeakEntity};

use crate::host::DesktopHost;
#[cfg(target_os = "linux")]
use zbus::object_server::SignalEmitter;

#[cfg(target_os = "linux")]
pub use crate::activation;

pub static RUNNING: AtomicBool = AtomicBool::new(false);

pub fn running() -> bool {
    RUNNING.load(Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TrayState {
    pub connected: bool,
    pub muted: bool,
    pub deafened: bool,
    pub speaking: bool,
    pub server_mute: bool,
    pub suppress: bool,
    pub server_deaf: bool,
    pub unread: bool,
    pub count: u32,
}

impl TrayState {
    pub fn icon(&self) -> &'static str {
        if self.connected {
            if self.deafened || self.server_deaf {
                "tray-deafened"
            } else if self.muted || self.server_mute || self.suppress {
                "tray-muted"
            } else if self.speaking {
                "tray-speaking"
            } else {
                "tray-connected"
            }
        } else if self.unread {
            "tray-unread"
        } else {
            "tray"
        }
    }
}

pub fn unread_icon(badge: bool, any_unread: bool, mentions: u32, pending: u32) -> bool {
    badge && (any_unread || mentions > 0 || pending > 0)
}

#[cfg(target_os = "linux")]
pub const LAUNCHER_PATH: &str = "/com/canonical/unity/launcherentry/discord_phoenix";

#[cfg(target_os = "linux")]
pub fn launcher_uri() -> String {
    format!("application://{}.desktop", phoenix_base::APP_ID)
}

#[cfg(target_os = "linux")]
pub fn launcher_props(count: u32) -> HashMap<&'static str, zbus::zvariant::Value<'static>> {
    HashMap::from([("count", zbus::zvariant::Value::from(i64::from(count))), ("count-visible", zbus::zvariant::Value::from(count > 0))])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    Open,
    Quit,
    ToggleMute,
    ToggleDeafen,
    VoiceSettings,
    CheckUpdates,
    Acknowledgements,
}







#[cfg(target_os = "linux")]
pub const ICON_NAMES: [&str; 6] = ["tray", "tray-unread", "tray-connected", "tray-speaking", "tray-muted", "tray-deafened"];

#[cfg(target_os = "linux")]
type Pixmap = Vec<(i32, i32, Vec<u8>)>;

pub struct Labels {
    pub open: String,
    pub mute: String,
    pub deafen: String,
    pub suppressed: String,
    pub server_muted: String,
    pub server_deafened: String,
    pub voice_settings: String,
    pub check_updates: String,
    pub acknowledgements: String,
    pub quit: String,
}

#[cfg(target_os = "linux")]
fn client_tray_dirs() -> Vec<PathBuf> {
    let Some(home) = phoenix_base::paths::home() else { return Vec::new() };
    let mut out = Vec::new();
    for root in [home.join(".config/discord"), home.join(".var/app/com.discordapp.Discord/config/discord")] {
        let Ok(entries) = std::fs::read_dir(&root) else { continue };
        let mut versions: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        versions.sort();
        for v in versions.into_iter().rev() {
            let Ok(mods) = std::fs::read_dir(v.join("modules")) else { continue };
            for m in mods.flatten() {
                let dir = m.path().join("discord_desktop_core/app/images/systemtray");
                if dir.join("linux/tray.png").is_file() {
                    out.push(dir);
                }
            }
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn argb(img: &image::RgbaImage) -> (i32, i32, Vec<u8>) {
    let data = img.pixels().flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
    (img.width() as i32, img.height() as i32, data)
}

#[cfg(target_os = "linux")]
fn load_png(path: &Path) -> Option<image::RgbaImage> {
    let bytes = std::fs::read(path).ok()?;
    Some(image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok()?.to_rgba8())
}

#[cfg(target_os = "linux")]
fn app_pixmap() -> Pixmap {
    let Ok(img) = image::load_from_memory_with_format(crate::WINDOW_ICON_PNG, image::ImageFormat::Png) else {
        return Vec::new();
    };
    vec![argb(&image::imageops::resize(&img.to_rgba8(), 24, 24, image::imageops::FilterType::Lanczos3))]
}

#[cfg(target_os = "linux")]
pub fn tray_file(dir: &Path, name: &str) -> PathBuf {
    dir.join("linux").join(format!("{name}.png"))
}

#[cfg(target_os = "linux")]
fn client_pixmaps(dir: &Path, name: &str) -> Pixmap {
    load_png(&tray_file(dir, name)).map(|img| vec![argb(&img)]).unwrap_or_default()
}

#[cfg(target_os = "linux")]
pub fn icons() -> HashMap<&'static str, Pixmap> {
    let fallback = app_pixmap();
    let dir = client_tray_dirs().into_iter().next();
    ICON_NAMES
        .iter()
        .map(|&n| {
            let px = dir.as_ref().map(|d| client_pixmaps(d, n)).filter(|p| !p.is_empty()).unwrap_or_else(|| fallback.clone());
            (n, px)
        })
        .collect()
}

#[cfg(target_os = "linux")]
pub async fn serve(
    tx: mpsc::UnboundedSender<Cmd>,
    mut states: mpsc::UnboundedReceiver<TrayState>,
    labels: Labels,
    icons: HashMap<&'static str, Pixmap>,
) -> zbus::Result<()> {
    let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    let conn = zbus::connection::Builder::session()?
        .name(name.as_str())?
        .serve_at("/StatusNotifierItem", Item { tx: tx.clone(), icons, state: TrayState::default() })?
        .serve_at("/MenuBar", Menu { tx, labels, state: TrayState::default(), revision: 1 })?
        .build()
        .await?;
    conn.call_method(
        Some("org.kde.StatusNotifierWatcher"),
        "/StatusNotifierWatcher",
        Some("org.kde.StatusNotifierWatcher"),
        "RegisterStatusNotifierItem",
        &(name.as_str(),),
    )
    .await?;
    RUNNING.store(true, Ordering::Relaxed);
    let mut count = 0;
    while let Some(st) = states.next().await {
        if st.count != count {
            count = st.count;
            let _ = conn.emit_signal(None::<&str>, LAUNCHER_PATH, "com.canonical.Unity.LauncherEntry", "Update", &(launcher_uri(), launcher_props(count))).await;
        }
        let item = conn.object_server().interface::<_, Item>("/StatusNotifierItem").await?;
        let icon_changed = {
            let mut i = item.get_mut().await;
            let changed = i.state.icon() != st.icon();
            i.state = st;
            changed
        };
        if icon_changed {
            Item::new_icon(item.signal_emitter()).await?;
        }
        let menu = conn.object_server().interface::<_, Menu>("/MenuBar").await?;
        let rev = {
            let mut m = menu.get_mut().await;
            if m.state == st {
                continue;
            }
            m.state = st;
            m.revision += 1;
            m.revision
        };
        Menu::layout_updated(menu.signal_emitter(), rev, 0).await?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
struct Item {
    tx: mpsc::UnboundedSender<Cmd>,
    icons: HashMap<&'static str, Pixmap>,
    state: TrayState,
}

#[cfg(target_os = "linux")]
#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    fn activate(&self, _x: i32, _y: i32) {
        let _ = self.tx.unbounded_send(Cmd::Open);
    }
    fn secondary_activate(&self, _x: i32, _y: i32) {
        let _ = self.tx.unbounded_send(Cmd::Open);
    }
    fn context_menu(&self, _x: i32, _y: i32) {}
    fn scroll(&self, _delta: i32, _orientation: String) {}
    fn provide_xdg_activation_token(&self, token: String) {
        activation::provide(token);
    }
    #[zbus(signal)]
    async fn new_icon(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
    #[zbus(property)]
    fn category(&self) -> String {
        "Communications".into()
    }
    #[zbus(property)]
    fn id(&self) -> String {
        phoenix_base::APP_ID.into()
    }
    #[zbus(property)]
    fn title(&self) -> String {
        "Discord Phoenix".into()
    }
    #[zbus(property)]
    fn status(&self) -> String {
        "Active".into()
    }
    #[zbus(property)]
    fn icon_name(&self) -> String {
        "".into()
    }
    #[zbus(property)]
    fn icon_pixmap(&self) -> Pixmap {
        self.icons.get(self.state.icon()).or_else(|| self.icons.get("tray")).cloned().unwrap_or_default()
    }
    #[zbus(property)]
    fn tool_tip(&self) -> (String, Pixmap, String, String) {
        (String::new(), Vec::new(), "Discord Phoenix".into(), String::new())
    }
    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn menu(&self) -> zbus::zvariant::OwnedObjectPath {
        zbus::zvariant::OwnedObjectPath::try_from("/MenuBar").expect("static object path")
    }
}

#[cfg(target_os = "linux")]
struct Menu {
    tx: mpsc::UnboundedSender<Cmd>,
    labels: Labels,
    state: TrayState,
    revision: u32,
}

const ID_OPEN: i32 = 1;
const ID_SEP_VOICE: i32 = 2;
const ID_MUTE: i32 = 3;
const ID_DEAFEN: i32 = 4;
const ID_VOICE_SETTINGS: i32 = 5;
const ID_SEP_META: i32 = 6;
const ID_ACK: i32 = 7;
const ID_SEP_QUIT: i32 = 8;
const ID_QUIT: i32 = 9;
const ID_UPDATES: i32 = 10;

#[cfg(target_os = "linux")]
type Props = HashMap<String, zbus::zvariant::OwnedValue>;

#[cfg(target_os = "linux")]
fn props(pairs: &[(&str, zbus::zvariant::Value<'_>)]) -> Props {
    pairs
        .iter()
        .filter_map(|(k, v)| Some(((*k).to_string(), zbus::zvariant::OwnedValue::try_from(v.try_clone().ok()?).ok()?)))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MuteLabel {
    Mute,
    Suppressed,
    ServerMuted,
    Deafen,
    ServerDeafened,
}

pub fn mute_item(s: &TrayState) -> (MuteLabel, bool) {
    if s.suppress {
        (MuteLabel::Suppressed, false)
    } else if s.server_mute {
        (MuteLabel::ServerMuted, false)
    } else {
        (MuteLabel::Mute, true)
    }
}

pub fn deafen_item(s: &TrayState) -> (MuteLabel, bool) {
    if s.server_deaf {
        (MuteLabel::ServerDeafened, false)
    } else {
        (MuteLabel::Deafen, true)
    }
}

pub fn menu_ids(state: &TrayState) -> Vec<i32> {
    let mut ids = vec![ID_OPEN];
    if state.connected {
        ids.extend([ID_SEP_VOICE, ID_MUTE, ID_DEAFEN, ID_VOICE_SETTINGS]);
    }
    ids.extend([ID_SEP_META, ID_UPDATES, ID_ACK, ID_SEP_QUIT, ID_QUIT]);
    ids
}

pub fn cmd_for_id(id: i32) -> Option<Cmd> {
    match id {
        ID_OPEN => Some(Cmd::Open),
        ID_MUTE => Some(Cmd::ToggleMute),
        ID_DEAFEN => Some(Cmd::ToggleDeafen),
        ID_VOICE_SETTINGS => Some(Cmd::VoiceSettings),
        ID_UPDATES => Some(Cmd::CheckUpdates),
        ID_ACK => Some(Cmd::Acknowledgements),
        ID_QUIT => Some(Cmd::Quit),
        _ => None,
    }
}

fn mute_label(labels: &Labels, kind: MuteLabel) -> &str {
    match kind {
        MuteLabel::Suppressed => &labels.suppressed,
        MuteLabel::ServerMuted => &labels.server_muted,
        MuteLabel::ServerDeafened => &labels.server_deafened,
        MuteLabel::Mute => &labels.mute,
        MuteLabel::Deafen => &labels.deafen,
    }
}

#[cfg(target_os = "linux")]
impl Menu {
    fn item_props(&self, id: i32) -> Props {
        use zbus::zvariant::Value;
        let check = |label: &str, on: bool, enabled: bool| {
            props(&[
                ("label", Value::from(label)),
                ("enabled", Value::from(enabled)),
                ("toggle-type", Value::from("checkmark")),
                ("toggle-state", Value::from(i32::from(on))),
            ])
        };
        match id {
            ID_OPEN => props(&[("label", Value::from(self.labels.open.as_str()))]),
            ID_SEP_VOICE | ID_SEP_META | ID_SEP_QUIT => props(&[("type", Value::from("separator"))]),
            ID_MUTE => {
                let (label, enabled) = mute_item(&self.state);
                check(mute_label(&self.labels, label), self.state.muted || self.state.server_mute || self.state.suppress, enabled)
            }
            ID_DEAFEN => {
                let (label, enabled) = deafen_item(&self.state);
                check(mute_label(&self.labels, label), self.state.deafened || self.state.server_deaf, enabled)
            }
            ID_VOICE_SETTINGS => props(&[("label", Value::from(self.labels.voice_settings.as_str()))]),
            ID_UPDATES => props(&[("label", Value::from(self.labels.check_updates.as_str()))]),
            ID_ACK => props(&[("label", Value::from(self.labels.acknowledgements.as_str()))]),
            ID_QUIT => props(&[("label", Value::from(self.labels.quit.as_str()))]),
            _ => props(&[("children-display", Value::from("submenu"))]),
        }
    }
}

#[cfg(target_os = "linux")]
#[zbus::interface(name = "com.canonical.dbusmenu")]
impl Menu {
    fn get_layout(
        &self,
        _parent_id: i32,
        _recursion_depth: i32,
        _property_names: Vec<String>,
    ) -> (u32, (i32, Props, Vec<zbus::zvariant::OwnedValue>)) {
        let children = menu_ids(&self.state)
            .into_iter()
            .filter_map(|id| {
                let node = (id, self.item_props(id), Vec::<zbus::zvariant::OwnedValue>::new());
                zbus::zvariant::OwnedValue::try_from(zbus::zvariant::Value::from(zbus::zvariant::Structure::from(node))).ok()
            })
            .collect();
        (self.revision, (0, self.item_props(0), children))
    }

    fn get_group_properties(&self, ids: Vec<i32>, _property_names: Vec<String>) -> Vec<(i32, Props)> {
        ids.into_iter().map(|id| (id, self.item_props(id))).collect()
    }

    fn event(&self, id: i32, event_id: String, _data: zbus::zvariant::OwnedValue, _timestamp: u32) {
        if event_id != "clicked" {
            return;
        }
        if let Some(cmd) = cmd_for_id(id) {
            let _ = self.tx.unbounded_send(cmd);
        }
    }

    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    #[zbus(signal)]
    async fn layout_updated(emitter: &SignalEmitter<'_>, revision: u32, parent: i32) -> zbus::Result<()>;

    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }
    #[zbus(property)]
    fn status(&self) -> String {
        "normal".into()
    }
    #[zbus(property)]
    fn text_direction(&self) -> String {
        "ltr".into()
    }
}

#[cfg(any(windows, test))]
pub fn taskbar_badge_png(count: u32, unread: bool) -> Option<Vec<u8>> {
    use image::ImageEncoder;
    if count == 0 && !unread {
        return None;
    }
    let mut img = image::RgbaImage::new(16, 16);
    for y in 0..16u32 {
        for x in 0..16u32 {
            let dx = x as f32 - 7.5;
            let dy = y as f32 - 7.5;
            let d = (dx * dx + dy * dy).sqrt();
            if d <= 7.5 {
                let alpha = ((7.5 - d).clamp(0.0, 1.0) * 255.0).round() as u8;
                img.put_pixel(x, y, image::Rgba([242, 63, 66, alpha]));
            }
        }
    }
    let glyph = |ch: char| -> [u8; 7] {
        match ch {
            '1' => [0b0100, 0b1100, 0b0100, 0b0100, 0b0100, 0b0100, 0b1110],
            '2' => [0b0110, 0b1001, 0b0001, 0b0010, 0b0100, 0b1000, 0b1111],
            '3' => [0b1110, 0b0001, 0b0001, 0b0110, 0b0001, 0b0001, 0b1110],
            '4' => [0b1001, 0b1001, 0b1001, 0b1111, 0b0001, 0b0001, 0b0001],
            '5' => [0b1111, 0b1000, 0b1110, 0b0001, 0b0001, 0b1001, 0b0110],
            '6' => [0b0110, 0b1000, 0b1000, 0b1110, 0b1001, 0b1001, 0b0110],
            '7' => [0b1111, 0b0001, 0b0010, 0b0010, 0b0100, 0b0100, 0b0100],
            '8' => [0b0110, 0b1001, 0b1001, 0b0110, 0b1001, 0b1001, 0b0110],
            '9' => [0b0110, 0b1001, 0b1001, 0b0111, 0b0001, 0b0001, 0b0110],
            '+' => [0b0000, 0b0000, 0b0100, 0b1110, 0b0100, 0b0000, 0b0000],
            _ => [0; 7],
        }
    };
    let mut draw = |ch: char, ox: u32, oy: u32| {
        for (ry, bits) in glyph(ch).into_iter().enumerate() {
            for rx in 0..4u32 {
                if (bits >> (3 - rx)) & 1 != 0 {
                    img.put_pixel(ox + rx, oy + ry as u32, image::Rgba([255, 255, 255, 255]));
                }
            }
        }
    };
    if count >= 10 {
        draw('9', 4, 4);
        draw('+', 8, 4);
    } else if count > 0 {
        draw((b'0' + count as u8) as char, 6, 4);
    }
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(&img, 16, 16, image::ExtendedColorType::Rgba8)
        .ok()?;
    Some(out)
}

#[cfg(windows)]
mod win {
    use std::collections::HashMap;

    use futures::channel::mpsc;
    use gpui::{App, Global};
    use tray_icon::{
        Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
        menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    };

    use super::{
        Cmd, ID_ACK, ID_DEAFEN, ID_MUTE, ID_OPEN, ID_QUIT, ID_SEP_META, ID_SEP_QUIT, ID_SEP_VOICE, ID_UPDATES, ID_VOICE_SETTINGS, Labels, TrayState,
        cmd_for_id, deafen_item, menu_ids, mute_item, mute_label, taskbar_badge_png,
    };
    use std::sync::atomic::Ordering;

    pub struct Holder {
        tray: TrayIcon,
        labels: Labels,
        icons: HashMap<&'static str, Icon>,
        state: TrayState,
        last_badge: Option<(u32, bool)>,
    }

    impl Global for Holder {}

    fn badge_rgba(base: &image::RgbaImage, color: Option<[u8; 4]>) -> Option<Icon> {
        let mut img = base.clone();
        if let Some([r, g, b, a]) = color {
            let (cx, cy, rad_sq) = (25i32, 25i32, 25i32);
            for y in 20..32u32 {
                for x in 20..32u32 {
                    let dx = x as i32 - cx;
                    let dy = y as i32 - cy;
                    if dx * dx + dy * dy <= rad_sq {
                        img.put_pixel(x, y, image::Rgba([r, g, b, a]));
                    }
                }
            }
        }
        let (w, h) = img.dimensions();
        Icon::from_rgba(img.into_raw(), w, h).ok()
    }

    fn build_icons() -> HashMap<&'static str, Icon> {
        let Ok(decoded) = image::load_from_memory_with_format(crate::WINDOW_ICON_PNG, image::ImageFormat::Png) else {
            return HashMap::new();
        };
        let base = image::imageops::resize(&decoded.to_rgba8(), 32, 32, image::imageops::FilterType::Lanczos3);
        let specs = [
            ("tray", None),
            ("tray-unread", Some([242, 63, 66, 255])),
            ("tray-connected", Some([35, 165, 90, 255])),
            ("tray-speaking", Some([45, 199, 112, 255])),
            ("tray-muted", Some([242, 63, 66, 255])),
            ("tray-deafened", Some([242, 63, 66, 255])),
        ];
        specs.into_iter().filter_map(|(name, color)| Some((name, badge_rgba(&base, color)?))).collect()
    }

    fn build_menu(labels: &Labels, state: &TrayState) -> Menu {
        let menu = Menu::new();
        for id in menu_ids(state) {
            let id_str = id.to_string();
            let res = match id {
                ID_OPEN => menu.append(&MenuItem::with_id(id_str, &labels.open, true, None)),
                ID_SEP_VOICE | ID_SEP_META | ID_SEP_QUIT => menu.append(&PredefinedMenuItem::separator()),
                ID_MUTE => {
                    let (kind, enabled) = mute_item(state);
                    let checked = state.muted || state.server_mute || state.suppress;
                    menu.append(&CheckMenuItem::with_id(id_str, mute_label(labels, kind), enabled, checked, None))
                }
                ID_DEAFEN => {
                    let (kind, enabled) = deafen_item(state);
                    let checked = state.deafened || state.server_deaf;
                    menu.append(&CheckMenuItem::with_id(id_str, mute_label(labels, kind), enabled, checked, None))
                }
                ID_VOICE_SETTINGS => menu.append(&MenuItem::with_id(id_str, &labels.voice_settings, true, None)),
                ID_UPDATES => menu.append(&MenuItem::with_id(id_str, &labels.check_updates, true, None)),
                ID_ACK => menu.append(&MenuItem::with_id(id_str, &labels.acknowledgements, true, None)),
                ID_QUIT => menu.append(&MenuItem::with_id(id_str, &labels.quit, true, None)),
                _ => Ok(()),
            };
            if let Err(e) = res {
                tracing::warn!(id, error = %e, "failed to append Windows tray menu item");
            }
        }
        menu
    }

    pub fn init(tx: mpsc::UnboundedSender<Cmd>, labels: Labels, cx: &mut App) -> bool {
        let state = TrayState::default();
        let icons = build_icons();
        let menu = build_menu(&labels, &state);
        let tx_click = tx.clone();
        TrayIconEvent::set_event_handler(Some(move |ev| match ev {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
            | TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => {
                let _ = tx_click.unbounded_send(Cmd::Open);
            }
            _ => {}
        }));
        MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
            if let Some(cmd) = ev.id().as_ref().parse::<i32>().ok().and_then(cmd_for_id) {
                let _ = tx.unbounded_send(cmd);
            }
        }));
        let mut builder = TrayIconBuilder::new()
            .with_tooltip("Discord Phoenix")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false);
        if let Some(icon) = icons.get("tray").cloned() {
            builder = builder.with_icon(icon);
        }
        let tray = match builder.build() {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!("tray icon unavailable: {e}");
                return false;
            }
        };
        cx.set_global(Holder { tray, labels, icons, state, last_badge: None });
        super::RUNNING.store(true, Ordering::Relaxed);
        true
    }

    pub fn sync_taskbar_badge(cx: &mut App, count: u32, unread: bool) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows::{
            Win32::{
                Foundation::HWND,
                System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize},
                UI::{
                    Shell::{ITaskbarList3, TaskbarList},
                    WindowsAndMessaging::{CreateIconFromResourceEx, DestroyIcon, HICON, LR_DEFAULTCOLOR},
                },
            },
            core::{HSTRING, PCWSTR},
        };
        let mut hwnds = Vec::new();
        for w in cx.windows() {
            let _ = w.update(cx, |_, window, _| {
                if let Ok(handle) = HasWindowHandle::window_handle(window)
                    && let RawWindowHandle::Win32(h) = handle.as_raw()
                {
                    hwnds.push(HWND(h.hwnd.get() as *mut core::ffi::c_void));
                }
            });
        }
        if hwnds.is_empty() {
            return;
        }
        let png = taskbar_badge_png(count, unread);
        let desc = if count >= 10 {
            "9+ unread notifications".to_owned()
        } else if count > 0 {
            format!("{count} unread notifications")
        } else {
            "Unread notifications".to_owned()
        };
        // SAFETY: hwnds are valid Win32 window handles owned by GPUI on this thread; COM and HICON are cleaned up before returning.
        unsafe {
            let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let res = (|| -> windows::core::Result<()> {
                let tb: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)?;
                tb.HrInit()?;
                match png {
                    Some(bytes) => {
                        let hicon = CreateIconFromResourceEx(&bytes, true, 0x0003_0000, 16, 16, LR_DEFAULTCOLOR)?;
                        let label = HSTRING::from(&desc);
                        for hwnd in hwnds {
                            let _ = tb.SetOverlayIcon(hwnd, hicon, &label);
                        }
                        let _ = DestroyIcon(hicon);
                    }
                    None => {
                        for hwnd in hwnds {
                            let _ = tb.SetOverlayIcon(hwnd, HICON::default(), PCWSTR::null());
                        }
                    }
                }
                Ok(())
            })();
            if init.is_ok() {
                CoUninitialize();
            }
            if let Err(e) = res {
                tracing::debug!(error = %e, "could not update Windows taskbar badge");
            }
        }
    }

    pub fn reapply_taskbar_badge(cx: &mut App) {
        let Some((count, unread)) = cx.try_global::<Holder>().map(|h| (h.state.count, h.state.unread)) else {
            return;
        };
        sync_taskbar_badge(cx, count, unread);
    }

    fn flash_if_unfocused(cx: &mut App) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows::Win32::{
            Foundation::HWND,
            UI::WindowsAndMessaging::{FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx, GetForegroundWindow},
        };
        let mut hwnds = Vec::new();
        for w in cx.windows() {
            let _ = w.update(cx, |_, window, _| {
                if let Ok(handle) = HasWindowHandle::window_handle(window)
                    && let RawWindowHandle::Win32(h) = handle.as_raw()
                {
                    hwnds.push(HWND(h.hwnd.get() as *mut core::ffi::c_void));
                }
            });
        }
        if hwnds.is_empty() {
            return;
        }
        // SAFETY: GetForegroundWindow has no preconditions; hwnds[0] is a valid Win32 handle owned by GPUI.
        unsafe {
            let fg = GetForegroundWindow();
            if !hwnds.contains(&fg) {
                let info = FLASHWINFO {
                    cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
                    hwnd: hwnds[0],
                    dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
                    uCount: 3,
                    dwTimeout: 0,
                };
                let _ = FlashWindowEx(&info);
            }
        }
    }

    pub fn update(st: TrayState, cx: &mut App) {
        if !cx.has_global::<Holder>() {
            return;
        }
        let (badge_changed, should_flash) = {
            let h = cx.global_mut::<Holder>();
            if h.state == st {
                return;
            }
            let prev_count = h.state.count;
            if h.state.icon() != st.icon()
                && let Err(e) = h.tray.set_icon(h.icons.get(st.icon()).cloned())
            {
                tracing::warn!(error = %e, "failed to update Windows tray icon");
            }
            h.state = st;
            let menu = build_menu(&h.labels, &st);
            h.tray.set_menu(Some(Box::new(menu)));
            let next_badge = (st.count, st.unread);
            let changed = h.last_badge != Some(next_badge);
            if changed {
                h.last_badge = Some(next_badge);
            }
            (changed, st.count > prev_count)
        };
        if badge_changed {
            sync_taskbar_badge(cx, st.count, st.unread);
        }
        if should_flash {
            flash_if_unfocused(cx);
        }
    }
}

pub struct Target<H: 'static>(pub WeakEntity<H>);

impl<H: 'static> Global for Target<H> {}

pub fn set_target<H: DesktopHost>(cx: &mut App, app: WeakEntity<H>) {
    cx.set_global(Target(app.clone()));
    if let Some(e) = app.upgrade() {
        cx.observe(&e, |_, cx| schedule::<H>(cx)).detach();
    }
    schedule::<H>(cx);
}

struct Feed {
    #[cfg(target_os = "linux")]
    tx: mpsc::UnboundedSender<TrayState>,
    last: Option<TrayState>,
    queued: bool,
    polling: bool,
}

impl Global for Feed {}

fn schedule<H: DesktopHost>(cx: &mut App) {
    let Some(f) = cx.try_global::<Feed>() else { return };
    if f.queued {
        return;
    }
    cx.global_mut::<Feed>().queued = true;
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(250)).await;
        cx.update(push::<H>);
    })
    .detach();
}

fn push<H: DesktopHost>(cx: &mut App) {
    let target = cx.try_global::<Target<H>>().and_then(|t| t.0.upgrade()).map(|t| {
        let a = t.read(cx);
        (a.tray_state(), a.keep_awake())
    });
    let (st, keep) = match target {
        Some((st, keep)) => (Some(st), keep),
        None => (None, false),
    };
    crate::keep_awake::sync(keep);
    let Some(f) = cx.try_global::<Feed>() else { return };
    let changed = st.is_some() && f.last != st;
    let poll = st.is_some_and(|s| s.connected) && !f.polling;
    let f = cx.global_mut::<Feed>();
    f.queued = false;
    if changed {
        f.last = st;
        if let Some(st) = st {
            #[cfg(target_os = "linux")]
            let _ = f.tx.unbounded_send(st);
            #[cfg(windows)]
            win::update(st, cx);
        }
    }
    let f = cx.global_mut::<Feed>();
    if poll {
        f.polling = true;
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let on = cx.update(|cx| {
                    push::<H>(cx);
                    cx.try_global::<Feed>().and_then(|f| f.last).is_some_and(|s| s.connected)
                });
                if !on {
                    break;
                }
            }
            cx.update(|cx| {
                if cx.has_global::<Feed>() {
                    cx.global_mut::<Feed>().polling = false;
                }
            });
        })
        .detach();
    }
}

pub fn spawn<H: DesktopHost>(cx: &mut App) {
    if std::env::var_os("PHOENIX_NO_TRAY").is_some() {
        return;
    }
    let (tx, mut rx) = mpsc::unbounded::<Cmd>();
    let labels = Labels {
        open: phoenix_i18n::t!("tray.open").to_string(),
        mute: phoenix_i18n::t!("tray.mute").to_string(),
        deafen: phoenix_i18n::t!("tray.deafen").to_string(),
        suppressed: phoenix_i18n::t!("tray.suppressed").to_string(),
        server_muted: phoenix_i18n::t!("tray.server_muted").to_string(),
        server_deafened: phoenix_i18n::t!("tray.server_deafened").to_string(),
        voice_settings: phoenix_i18n::t!("tray.voice_settings").to_string(),
        check_updates: phoenix_i18n::t!("tray.check_updates").to_string(),
        acknowledgements: phoenix_i18n::t!("tray.acknowledgements").to_string(),
        quit: phoenix_i18n::t!("tray.quit").to_string(),
    };
    #[cfg(target_os = "linux")]
    let state_tx = {
        let (state_tx, state_rx) = mpsc::unbounded::<TrayState>();
        let spawned = std::thread::Builder::new().name("phoenix-tray".into()).spawn(move || {
            let icons = icons();
            if let Err(e) = zbus::block_on(serve(tx, state_rx, labels, icons)) {
                tracing::warn!("tray icon unavailable: {e}");
            }
            RUNNING.store(false, Ordering::Relaxed);
        });
        if spawned.is_err() {
            return;
        }
        state_tx
    };
    #[cfg(windows)]
    if !win::init(tx, labels, cx) {
        return;
    }
    cx.spawn(async move |cx| {
        while let Some(cmd) = rx.next().await {
            cx.update(|cx| handle::<H>(cmd, cx));
            if cmd == Cmd::Quit {
                break;
            }
        }
    })
    .detach();
    cx.set_global(Feed {
        #[cfg(target_os = "linux")]
        tx: state_tx,
        last: None,
        queued: false,
        polling: false,
    });
    schedule::<H>(cx);
}

struct Reopen(std::rc::Rc<dyn Fn(&mut App)>);
impl Global for Reopen {}

pub fn set_reopen(cx: &mut App, f: impl Fn(&mut App) + 'static) {
    cx.set_global(Reopen(std::rc::Rc::new(f)));
}

pub fn activate(cx: &mut App) {
    if let Some(reopen) = cx.try_global::<Reopen>().map(|r| r.0.clone()) {
        reopen(cx);
    }
    #[cfg(target_os = "linux")]
    let mut token = activation::take();
    for w in cx.windows() {
        let _ = w.update(cx, |_, window, _| {
            #[cfg(target_os = "linux")]
            {
                let granted = token.as_deref().is_some_and(|t| activation::activate(window, t));
                if granted {
                    token = None;
                } else {
                    window.activate_window();
                }
            }
            #[cfg(not(target_os = "linux"))]
            window.activate_window();
        });
    }
    #[cfg(windows)]
    win::reapply_taskbar_badge(cx);
}

fn handle<H: DesktopHost>(cmd: Cmd, cx: &mut App) {
    let target = cx.try_global::<Target<H>>().and_then(|t| t.0.upgrade());
    match cmd {
        Cmd::Quit => {
            #[cfg(windows)]
            {
                RUNNING.store(false, Ordering::Relaxed);
                if cx.has_global::<win::Holder>() {
                    cx.remove_global::<win::Holder>();
                }
            }
            H::quit(cx);
        }
        Cmd::Open => activate(cx),
        Cmd::Acknowledgements => cx.open_url("https://discord.com/acknowledgements"),
        Cmd::CheckUpdates | Cmd::ToggleMute | Cmd::ToggleDeafen | Cmd::VoiceSettings => {
            if cmd == Cmd::VoiceSettings {
                activate(cx);
            }
            if let Some(t) = target {
                t.update(cx, |a, cx| a.tray_command(cmd, cx));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn tray_uses_the_linux_png_like_the_client() {
        assert_eq!(tray_file(Path::new("/s"), "tray-unread"), Path::new("/s/linux/tray-unread.png"));
    }

    #[test]
    fn icon_follows_the_client_priority() {
        let mut s = TrayState::default();
        assert_eq!(s.icon(), "tray");
        s.unread = true;
        assert_eq!(s.icon(), "tray-unread");
        s.connected = true;
        assert_eq!(s.icon(), "tray-connected");
        s.speaking = true;
        assert_eq!(s.icon(), "tray-speaking");
        s.muted = true;
        assert_eq!(s.icon(), "tray-muted");
        s.deafened = true;
        assert_eq!(s.icon(), "tray-deafened");
    }

    #[test]
    fn server_mute_and_suppress_drive_the_icon_and_lock_the_rows() {
        let base = TrayState { connected: true, ..Default::default() };
        assert_eq!(TrayState { server_mute: true, ..base }.icon(), "tray-muted");
        assert_eq!(TrayState { suppress: true, speaking: true, ..base }.icon(), "tray-muted");
        assert_eq!(TrayState { server_deaf: true, ..base }.icon(), "tray-deafened");
        assert_eq!(mute_item(&base), (MuteLabel::Mute, true));
        assert_eq!(mute_item(&TrayState { server_mute: true, ..base }), (MuteLabel::ServerMuted, false));
        assert_eq!(mute_item(&TrayState { server_mute: true, suppress: true, ..base }), (MuteLabel::Suppressed, false));
        assert_eq!(deafen_item(&base), (MuteLabel::Deafen, true));
        assert_eq!(deafen_item(&TrayState { server_deaf: true, ..base }), (MuteLabel::ServerDeafened, false));
    }

    #[test]
    fn menu_shows_voice_rows_only_when_connected() {
        let idle = menu_ids(&TrayState::default());
        assert_eq!(idle, vec![ID_OPEN, ID_SEP_META, ID_UPDATES, ID_ACK, ID_SEP_QUIT, ID_QUIT]);
        let call = menu_ids(&TrayState { connected: true, ..Default::default() });
        assert_eq!(call, vec![ID_OPEN, ID_SEP_VOICE, ID_MUTE, ID_DEAFEN, ID_VOICE_SETTINGS, ID_SEP_META, ID_UPDATES, ID_ACK, ID_SEP_QUIT, ID_QUIT]);
    }

    #[test]
    fn unread_icon_follows_the_badge_setting() {
        assert!(unread_icon(true, true, 0, 0));
        assert!(unread_icon(true, false, 2, 0));
        assert!(unread_icon(true, false, 0, 1));
        assert!(!unread_icon(true, false, 0, 0));
        assert!(!unread_icon(false, true, 3, 1));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn launcher_entry_carries_the_count() {
        assert_eq!(launcher_uri(), "application://discord-phoenix.desktop");
        let p = launcher_props(4);
        assert_eq!(p["count"], zbus::zvariant::Value::from(4i64));
        assert_eq!(p["count-visible"], zbus::zvariant::Value::from(true));
        assert_eq!(launcher_props(0)["count-visible"], zbus::zvariant::Value::from(false));
    }

    #[test]
    fn cmd_for_id_maps_menu_entries() {
        assert_eq!(cmd_for_id(ID_OPEN), Some(Cmd::Open));
        assert_eq!(cmd_for_id(ID_MUTE), Some(Cmd::ToggleMute));
        assert_eq!(cmd_for_id(ID_DEAFEN), Some(Cmd::ToggleDeafen));
        assert_eq!(cmd_for_id(ID_VOICE_SETTINGS), Some(Cmd::VoiceSettings));
        assert_eq!(cmd_for_id(ID_UPDATES), Some(Cmd::CheckUpdates));
        assert_eq!(cmd_for_id(ID_ACK), Some(Cmd::Acknowledgements));
        assert_eq!(cmd_for_id(ID_QUIT), Some(Cmd::Quit));
        assert_eq!(cmd_for_id(ID_SEP_VOICE), None);
        assert_eq!(cmd_for_id(999), None);
    }

    #[test]
    fn taskbar_badge_png_renders_counts_and_dot() {
        assert!(taskbar_badge_png(0, false).is_none());
        let dot = taskbar_badge_png(0, true).expect("unread dot png");
        let one = taskbar_badge_png(1, true).expect("count 1 png");
        let ten = taskbar_badge_png(10, true).expect("count 9+ png");
        assert!(dot.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_ne!(dot, one);
        assert_ne!(one, ten);
        assert_eq!(image::load_from_memory(&ten).unwrap().width(), 16);
    }
}
