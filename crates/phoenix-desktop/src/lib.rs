#[cfg(target_os = "linux")]
pub mod activation;
pub mod autostart;
pub mod deeplink;
pub mod diagnostics;
pub mod escape;
pub mod host;
pub mod keep_awake;
pub mod keybinds;
pub mod keymap;
pub mod message_keys;
pub mod local_update;
pub mod main_window;
pub mod notify;
pub mod sound_assets;
pub mod shortcut_nav;
pub mod shortcuts;
pub mod sounds;
pub mod splash;
pub mod streamer;
#[cfg(any(target_os = "linux", windows))]
pub mod tray;
pub mod tts;
pub mod updater;

pub const WINDOW_ICON_PNG: &[u8] = include_bytes!("../../../packaging/icons/discord-phoenix.png");
