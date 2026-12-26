#[cfg(any(test, feature = "mock"))]
pub mod mock;

pub use phoenix_server_pages_ui::*;

use gpui::{AnyElement, Context, Window, prelude::*};

use crate::{app::PhoenixApp, model::Id};

impl Host for PhoenixApp {
    fn guild_deleted(&mut self, guild: Id, cx: &mut Context<Self>) {
        self.handle_event(crate::backend::AppEvent::GuildDelete(guild), cx);
    }

    fn profile_bio(bio: &str, clamp: bool, color: gpui::Hsla) -> gpui::Div {
        crate::ui::profile_bio::bio(bio, clamp, color)
    }

    fn checkbox(on: bool) -> gpui::Div {
        crate::ui::community::checkbox(on)
    }


    fn tag_adopted(&self, guild: Id) -> bool {
        crate::ui::modals::guild_tag::adopted(self, guild)
    }

    fn tag_chip(tag: &str, badge: Option<AnyElement>) -> gpui::Div {
        crate::ui::modals::guild_tag::chip_with(tag, badge, &crate::ui::modals::guild_tag::PREVIEW_CHIP)
    }

    fn tag_message_row(face: AnyElement, name: gpui::SharedString, name_color: usize, message: gpui::SharedString, deco: Option<AnyElement>, focused: bool) -> gpui::Div {
        crate::ui::modals::guild_tag::message_row(face, name, name_color, message, deco, focused)
    }

    fn tag_preview(lily_chip: AnyElement) -> gpui::Div {
        crate::ui::modals::guild_tag::preview_with(lily_chip)
    }

    fn open_boost_layer(guild: Id) {
        crate::ui::boost_layer::open(guild);
    }

    fn onboarding_wizard(&self, guild: Id, ob: &serde_json::Value, cx: &mut Context<Self>) -> AnyElement {
        onboarding::wizard(self, guild, ob, cx)
    }

    fn open_onboarding_preview(&mut self, guild: Id, onboarding: serde_json::Value, cx: &mut Context<Self>) {
        crate::ui::join_flow::open_onboarding_preview(guild, crate::ui::join_flow::parse_onboarding(&onboarding), cx);
    }

    fn field_label(label: gpui::SharedString, required: bool) -> gpui::Div {
        crate::ui::modals::field_label(label, required)
    }

    fn play_pcm(pcm: std::sync::Arc<phoenix_voice::audio::effects::Pcm>, volume: f32) -> Option<phoenix_voice::audio::effects::Handle> {
        crate::sounds::play_pcm(pcm, volume)
    }

    fn open_expr_emoji_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::ui::pickers::open(self, crate::ui::pickers::Tab::Emoji, crate::ui::pickers::EmojiTarget::ExprUpload, window, cx);
    }

    fn open_guide_emoji_picker(&mut self, answer: bool, window: &mut Window, cx: &mut Context<Self>) {
        let target = if answer { crate::ui::pickers::EmojiTarget::GuideAnswer } else { crate::ui::pickers::EmojiTarget::GuideTask };
        crate::ui::pickers::open(self, crate::ui::pickers::Tab::Emoji, target, window, cx);
    }

    fn volume_slider(id: &'static str, frac: f32, bubble: gpui::SharedString, on: OnSlide<Self>, cx: &mut Context<Self>) -> AnyElement {
        crate::ui::settings::voice::slider(id, frac, bubble, None, on, cx).into_any_element()
    }
}

pub fn open_sub(guild: Id, s: &str) {
    phoenix_server_pages_ui::open_sub::<PhoenixApp>(guild, s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_sub_routes() {
        let g = Id(78);
        open_sub(g, "app:7");
        assert_eq!(sub(g, "menu.gs.integrations"), Sub::App("7".into()));
    }
}
