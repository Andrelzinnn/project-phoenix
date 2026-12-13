pub use phoenix_chat_ui::autocomplete::{COMPOSER_MIN_H, Kind, max_height, token_at, with_stickers};
pub use phoenix_chat_ui::autocomplete_flow::{accept, on_key, refresh, suggestions};
pub use phoenix_chat_ui::autocomplete_state::{Active, Autocomplete, Item, MAX, dismiss, edit_box_probe, game_items, games_arrived, insertion, render, render_for_edit};
use gpui::{Context, Entity};
use gpui_component::input::TextareaState;

use crate::{
    app::PhoenixApp,
    model::{ChannelKind, Id},
};

impl phoenix_chat_ui::autocomplete_state::AutocompleteHost for PhoenixApp {
    fn autocomplete_channel_icon(kind: ChannelKind) -> phoenix_ui_kit::icon::Icon {
        crate::ui::sidebar::channel_icon(kind)
    }

    fn ac_edit_input(&self) -> Option<Entity<TextareaState>> {
        self.chat.edit.as_ref().map(|e| e.input.clone())
    }

    fn ac_composer(&self) -> Entity<TextareaState> {
        self.composer.clone()
    }

    fn ac_member_ids(&self, guild: Id) -> Vec<Id> {
        self.members.get(&guild).into_iter().flatten().map(|m| m.user).collect()
    }

    fn ac_has_messages(&self, channel: Id) -> bool {
        self.messages.contains_key(&channel)
    }

    fn ac_recent_authors(&self, channel: Id) -> Vec<Id> {
        self.messages.get(&channel).map(|m| m.msgs.iter().rev().take(200).map(|m| m.author).collect()).unwrap_or_default()
    }

    fn ac_channel_ids(&self, guild: Id) -> &[Id] {
        self.guild_channels.get(&guild).map_or(&[], Vec::as_slice)
    }

    fn ac_load_sticker_packs(&mut self, cx: &mut Context<Self>) {
        crate::ui::pickers::sticker::load_packs(self, cx);
    }

    fn ac_insertion(&self, raw: String) -> String {
        crate::ui::chat::rich_input::insertion(self, raw)
    }

    fn ac_sync_area(&mut self, area: &Entity<TextareaState>, cx: &mut Context<Self>) {
        crate::ui::chat::rich_input::sync_area(self, area, cx);
    }

    fn ac_take_reply(&mut self) -> Option<(Id, bool)> {
        self.take_composer_reply()
    }
}
