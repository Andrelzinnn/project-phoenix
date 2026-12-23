use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Context, Div, Entity, Pixels, Point, SharedString, Window,
};

use crate::app::PhoenixApp;
use crate::model::{Channel, Id, User};

pub use crate::voice::prefs::PROFILE_STUDIO;
pub use phoenix_backend::voice_flags::{channel_has_video, flags, set_flags};
pub use phoenix_voice_ui::panel::*;
pub use phoenix_voice_ui::panel_host::VoicePanelHost;
pub use phoenix_voice_ui::panel_ui::*;
pub use phoenix_voice_ui::panel_view::*;
pub use phoenix_voice_ui::speaking::*;

pub fn close_popout() -> bool {
    phoenix_voice_ui::panel_ui::close_popout::<PhoenixApp>()
}

pub fn media_failure_modal(failure: &crate::voice::MediaFailure, screen: bool) {
    let title = if screen {
        crate::t!("golive.unavailable")
    } else {
        crate::t!("voice.camera_start_failed")
    };
    let (title, body) = match failure {
        crate::voice::MediaFailure::NoDevice => (
            crate::t!("voice.camera_unavailable"),
            crate::t!("voice.no_camera_detected"),
        ),
        crate::voice::MediaFailure::NoFfmpeg => {
            #[cfg(windows)]
            let msg = SharedString::from(format!("{}\n\nWindows: winget install Gyan.FFmpeg\n(or place ffmpeg.exe next to discord-phoenix.exe)", crate::t!("voice.ffmpeg_missing")));
            #[cfg(not(windows))]
            let msg = crate::t!("voice.ffmpeg_missing");
            (title, msg)
        }
        crate::voice::MediaFailure::Other(e) => (title, SharedString::from(e.clone())),
    };
    crate::actions::open_modal(
        crate::ui::modals::Modal::Form(crate::ui::modals::Form {
            title,
            subtitle: Some(body),
            fields: Vec::new(),
            choices: Vec::new(),
            choice: None,
            check: None,
            submit: crate::t!("common.okay"),
            danger: false,
            preview: None,
            width: 440.,
            on_submit: Rc::new(|_, _, _, _| {}),
        }),
        None,
    );
}

impl VoicePanelHost for PhoenixApp {
    fn toggle_self_mute(&mut self) {
        self.vc.mic_muted = !self.vc.mic_muted;
        crate::voice::sync_self_state(self);
    }

    fn toggle_self_deafen(&mut self) {
        self.vc.deafened = !self.vc.deafened;
        crate::voice::sync_self_state(self);
    }

    fn call_members<'a>(&'a self, channel: &'a Channel) -> &'a [Id] {
        crate::ui::call_view::members(self, channel)
    }

    fn channel_label(&self, channel: &Channel) -> SharedString {
        crate::ui::dm_profile_panel::channel_name(self, channel)
            .to_string()
            .into()
    }

    fn profile_popout_user(&self) -> Option<Id> {
        self.people.popout.as_ref().map(|p| p.user)
    }

    fn voice_user_label(&self, user: Id) -> AnyElement {
        crate::ui::emoji_text::label(crate::ui::sidebar::voice_user_name(self, user), 14.)
    }

    fn soundboard_button(&self, cx: &mut Context<Self>) -> AnyElement {
        crate::ui::pickers::soundboard::panel_button(self, cx)
    }

    fn voice_row_stream_preview(&self, user: Id, entity: Entity<Self>) -> Option<AnyElement> {
        crate::ui::voice_row::stream_preview(self, user, entity)
    }

    fn open_voice_channel(&mut self, cx: &mut Context<Self>) {
        PhoenixApp::open_voice_channel(self, cx);
    }

    fn leave_voice(&mut self, cx: &mut Context<Self>) {
        self.join_voice(None, cx);
    }

    fn set_camera(&mut self, on: bool, cx: &mut Context<Self>) {
        crate::ui::camera_preview::set_camera(self, on, cx);
    }

    fn set_camera_device(&self, name: String) {
        drop(
            self.backend
                .voice_control(crate::voice::VoiceControl::SetCameraDevice(Some(name))),
        );
    }

    fn open_activities(&mut self, cx: &mut Context<Self>) {
        crate::ui::chat::app_launcher::open_activities(self, cx);
    }

    fn open_voice_settings(&mut self, cx: &mut Context<Self>) {
        crate::ui::settings::open(self, cx);
        if let Some(s) = self.settings.as_mut() {
            s.page = crate::ui::settings::Page::VoiceVideo;
        }
    }

    fn open_profile_at(
        &mut self,
        user: Id,
        guild: Option<Id>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_profile(user, guild, at, window, cx);
    }

    fn focus_call_tile(&mut self, channel: Id, user: Id, cx: &mut Context<Self>) {
        self.select_channel(channel, cx);
        crate::ui::call_view::show(channel);
        crate::ui::call_view::set_focus(crate::ui::call_view::Focus::Tile(user, false));
    }

    fn open_rtc_channel_menu(channel: Id, pos: Point<Pixels>, window: &mut Window) {
        crate::ui::nav_menus::open(
            crate::ui::nav_menus::Target::RtcChannel(channel),
            pos,
            window,
        );
    }

    fn open_user_context_menu(
        user: Id,
        guild: Option<Id>,
        pos: Point<Pixels>,
        window: &mut Window,
    ) {
        crate::ui::user_menu::open_media(user, guild, pos, window);
    }

    fn voice_row_record(user: Id, bounds: Bounds<Pixels>) {
        crate::ui::voice_row::record(user, bounds);
    }

    fn voice_row_anchor(user: Id, fallback: Point<Pixels>) -> Point<Pixels> {
        crate::ui::voice_row::popout_anchor(user, fallback)
    }

    fn voice_row_hovered(entity: &Entity<Self>, user: Id, hovered: bool, cx: &mut App) {
        if crate::ui::voice_row::set_stream_hover(user, hovered) {
            entity.update(cx, |a, cx| {
                if hovered
                    && flags(user).stream
                    && let Some(k) = crate::ui::call_view::stream_key_in(a, user)
                {
                    crate::ui::voice_row::fetch_preview(a, k, cx);
                }
                cx.notify()
            });
        }
    }

    fn voice_row_options(user: Id, guild: Option<Id>, in_call: bool) -> AnyElement {
        crate::ui::voice_row::options_button(user, guild, in_call)
    }

    fn speaking_avatar(
        user: Option<&User>,
        size: f32,
        cdn: Option<u32>,
        speaking: bool,
    ) -> AnyElement {
        speaking_avatar(user, size, cdn, speaking_plays(speaking))
    }

    fn quick_mic_test(cx: &mut Context<Self>) -> Div {
        crate::ui::settings::voice::quick_mic_test(cx)
    }

    fn stop_quick_mic_test() {
        crate::ui::settings::voice::stop_quick_mic_test();
    }

    fn live_level() -> Option<(f32, bool)> {
        crate::ui::settings::voice::live_level()
    }

    fn mono_font() -> &'static str {
        crate::theme::FONT_MONO()
    }
}

pub fn speaking_animates(speaking: bool, focused: bool, reduced: bool) -> bool {
    speaking && crate::ui::avatar_deco::may_animate(focused, reduced, None, false)
}

pub fn speaking_plays(speaking: bool) -> bool {
    speaking && crate::ui::avatar_deco::ambient()
}

#[cfg(test)]
mod speaking_avatar_tests {
    use super::speaking_animates;

    #[test]
    fn animates_only_while_speaking_in_a_focused_window() {
        assert!(speaking_animates(true, true, false));
        assert!(!speaking_animates(false, true, false));
        assert!(!speaking_animates(true, false, false));
        assert!(!speaking_animates(true, true, true));
    }
}
