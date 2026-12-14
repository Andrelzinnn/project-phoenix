use gpui::{App, Context, Pixels, Point, SharedString, Window};
use phoenix_model::{Id, SoundboardSound};

use crate::state::Pickers;

pub trait PickersHost: phoenix_host::AppHost + phoenix_backend::state::Slices + Sized + 'static {
    fn sb_voice_guild(&self) -> Option<Id>;
    fn sb_nitro(&self) -> bool;
    fn sb_disabled_reason(&self) -> Option<SharedString>;
    fn sb_has_new_sounds(&self, cx: &mut Context<Self>) -> bool;
    fn sb_can_play(&self, sound: &SoundboardSound) -> bool;
    fn sb_is_playing(sound: Id) -> bool;
    fn sb_preview(&self, sound: &SoundboardSound, cx: &mut Context<Self>);
    fn sb_play(&mut self, sound: SoundboardSound, cx: &mut Context<Self>);
    fn sb_set_favorite(&mut self, sound: Id, on: bool, cx: &mut Context<Self>);
    fn sb_toast(&mut self, text: SharedString, cx: &mut Context<Self>);
    fn sb_ensure_loaded(&mut self, cx: &mut Context<Self>);
    fn sb_sounds_seen(&self, guild: Id) -> Option<u64>;
    fn sb_sound_menu(sound: Id, guild: Option<Id>, pos: Point<Pixels>, window: &mut Window);
    fn sb_volume_menu(guild: Option<Id>, pos: Point<Pixels>, window: &mut Window);
}

pub fn with_host<H: 'static>(cx: &mut App, window: &mut Window, f: impl FnOnce(&mut H, &mut Window, &mut Context<H>)) {
    let Some(host) = cx.try_global::<Pickers>().and_then(|p| p.app.upgrade()).and_then(|a| a.downcast::<H>().ok()) else { return };
    host.update(cx, |h, cx| f(h, window, cx));
}

pub trait PickerHost: phoenix_host::AppHost + PickersHost {
    fn picker_can_open(&self) -> bool;
    fn picker_dismiss_autocomplete(&mut self, cx: &mut Context<Self>);
    fn picker_clear_chat_target(&mut self);
    fn picker_restore_focus(&mut self, target: crate::state::EmojiTarget, window: &mut Window, cx: &mut Context<Self>);
    fn picker_deliver(&mut self, target: crate::state::EmojiTarget, item: crate::item::PickItem, tone: u8, keep_open: bool, window: &mut Window, cx: &mut Context<Self>);
    fn picker_frecency_loaded(&mut self, frecency: &phoenix_backend::types::pickers::Frecency, tone: u8);
    fn picker_pending_target(&self) -> Option<crate::state::EmojiTarget>;
    fn picker_region(&self) -> Option<gpui::AnyElement>;
    fn picker_popout(el: gpui::AnyElement) -> gpui::AnyElement;
    fn picker_deferred(el: gpui::AnyElement) -> gpui::AnyElement;
    fn picker_gif_favorite(index: usize, gif: &phoenix_backend::types::pickers::GifItem, group: SharedString, cx: &App) -> gpui::AnyElement;
    fn picker_notify(&self, cx: &mut Context<Self>);
    fn picker_side_width(&self) -> f32;
    fn picker_mark_burst_education(&mut self);
    fn picker_take_reply(&mut self) -> Option<(Id, bool)> {
        None
    }
    fn picker_closed(&self, _window: &mut Window, _cx: &mut App) {}
}
