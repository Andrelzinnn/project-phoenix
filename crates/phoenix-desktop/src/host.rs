use gpui::{App, Context};

use crate::notify::Target;
use crate::sounds::watch::Snap;

pub struct VoiceView {
    pub snap: Snap,
    pub dm_alone: bool,
    pub selected: Option<u64>,
    pub sidebar: Option<u64>,
    pub dnd: bool,
    pub quiet: bool,
}

pub trait DesktopHost: Sized + 'static {
    fn voice_view(&self) -> VoiceView;
    fn ptt_cue_allowed(&self) -> bool;
    fn keep_awake(&self) -> bool {
        false
    }
    fn open_notification(&mut self, target: Target, cx: &mut Context<Self>);
    #[cfg(any(target_os = "linux", windows))]
    fn tray_state(&self) -> crate::tray::TrayState;
    #[cfg(any(target_os = "linux", windows))]
    fn tray_command(&mut self, cmd: crate::tray::Cmd, cx: &mut Context<Self>);
    fn quit(cx: &mut App);
}
