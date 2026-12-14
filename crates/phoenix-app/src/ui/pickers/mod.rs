pub use phoenix_text::emoji_data;
pub use phoenix_text::emoji_table as emoji;
pub use phoenix_pickers_ui::gif::{GifState, is_picked_gif, pin_favorite_tile};
pub mod grid {
    pub use phoenix_pickers_ui::grid::*;
}
pub use phoenix_pickers_ui::prefs;
pub mod soundboard;
pub(crate) mod sticker {
    pub use phoenix_pickers_ui::sticker_view::load_packs;
}
pub mod types;

use gpui::{AnyElement, App, Context, Entity, IntoElement, Keystroke, SharedString, Subscription, Window};
use gpui_component::input::InputEvent;

use crate::{app::PhoenixApp, ui};

pub use grid::{Grid, PickItem};
pub use prefs::Prefs;

pub use phoenix_modals_ui::host::Field;
pub use phoenix_pickers_ui::state::{EmojiTarget, OpenPicker, Pickers, StickerState, Tab};
pub use phoenix_pickers_ui::frame::{PICKER_H, PICKER_H_NO_TABS, PICKER_W, cacheable, detach, embed_anchor_probe, is_open, open_tab, status_anchor_probe, status_picker_origin, switch_tab};
pub use phoenix_pickers_ui::control::{cached_picker, close, ensure_tab_data, load_frecency, load_top_emojis, open, open_emoji_picker, pick, reload_frecency, render_status_picker, toggle};
use phoenix_pickers_ui::frame::picker_key;

pub fn init_globals(weak: gpui::WeakEntity<PhoenixApp>, cx: &mut App) {
    if !cx.has_global::<GifState>() {
        cx.set_global(GifState::default());
    }
    if cx.has_global::<Pickers>() {
        cx.global_mut::<Pickers>().app = weak.into();
        return;
    }
    cx.set_global(Pickers {
        app: weak.into(),
        open: None,
        prefs: Prefs::load(),
        stickers: StickerState::default(),
        soundboard: soundboard::SoundboardState::default(),
        frecency: None,
        frecency_loading: false,
        top_emojis: Default::default(),
        top_loading: Default::default(),
    });
}

pub fn bind_window(composer: &Entity<gpui_component::input::TextareaState>, window: &mut Window, cx: &mut Context<PhoenixApp>) -> Vec<Subscription> {
    let weak = cx.entity().downgrade();
    let keys = cx.intercept_keystrokes(move |ev, window, cx| {
        let Some(app) = weak.upgrade() else { return };
        app.update(cx, |app, cx| {
            let routed = route_key(app, &ev.keystroke, window, cx);
            ROUTED.set(routed);
            if routed {
                cx.stop_propagation();
            }
        });
    });
    let ac = cx.subscribe_in(composer, window, |app, _, ev: &InputEvent, window, cx| {
        if let InputEvent::Change = ev {
            ui::autocomplete::refresh(app, window, cx);
        }
    });
    vec![keys, ac]
}

pub fn install(composer: &Entity<gpui_component::input::TextareaState>, window: &mut Window, cx: &mut Context<PhoenixApp>) -> Vec<Subscription> {
    init_globals(cx.entity().downgrade(), cx);
    bind_window(composer, window, cx)
}

thread_local! {
    static ROUTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn take_routed() -> bool {
    ROUTED.replace(false)
}

fn route_key(app: &mut PhoenixApp, ks: &Keystroke, window: &mut Window, cx: &mut Context<PhoenixApp>) -> bool {
    let m = &ks.modifiers;
    let plain = !m.control && !m.alt && !m.platform;
    if m.control && !m.shift && ks.key == "f" && app.screen == crate::app::Screen::Main {
        ui::search::open(app, window, cx);
        return true;
    }
    if plain && ks.key == "escape" && soundboard::is_open(cx) {
        soundboard::close(cx);
        cx.notify();
        return true;
    }
    if is_open(cx) {
        return plain && picker_key(app, &ks.key, m.shift, window, cx);
    }
    if app.switcher.is_some() {
        return plain && ui::switcher::on_key(app, &ks.key, window, cx);
    }
    if ui::search::is_focused(window, cx) {
        return plain && ui::search::on_key(app, &ks.key, window, cx);
    }
    plain && ui::autocomplete::on_key(app, &ks.key, m.shift, window, cx)
}


pub(crate) fn with_app(cx: &mut App, window: &mut Window, f: impl FnOnce(&mut PhoenixApp, &mut Window, &mut Context<PhoenixApp>)) {
    phoenix_pickers_ui::host::with_host(cx, window, f);
}

pub(crate) fn notify_picker(app: &PhoenixApp, cx: &mut Context<PhoenixApp>) {
    if !(open_tab(cx).is_some_and(|(_, t)| cacheable(t)) && crate::ui::region::notify_picker(app, cx)) {
        cx.notify();
    }
}

pub fn render_overlays(app: &PhoenixApp, window: &mut Window, cx: &mut Context<PhoenixApp>) -> Vec<AnyElement> {
    let search = ui::search::render(app, window, cx);
    phoenix_pickers_ui::control::render_overlays(app, search, window, cx)
}

pub(crate) use phoenix_pickers_ui::parts::svg_asset;

impl phoenix_pickers_ui::deliver::PickDeliverHost for PhoenixApp {
    fn pick_insert_composer(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let area = self.composer.clone();
        crate::ui::chat::rich_input::insert_at_cursor(self, &area, text, window, cx);
    }

    fn pick_insert_edit(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) = self.chat.edit.as_ref().map(|e| e.input.clone()) {
            crate::ui::chat::rich_input::insert_at_cursor(self, &edit, text, window, cx);
        }
    }

    fn pick_status_emoji(emoji: crate::ui::modals::custom_status::StatusEmoji) {
        crate::ui::modals::custom_status::pick_emoji(emoji);
    }

    fn pick_field_emoji(field: Field, text: String, custom: Option<(crate::model::Id, String, bool)>, window: &mut Window, cx: &mut App) {
        crate::ui::modals::channel_settings::pick_field_emoji(field, text, custom, window, cx);
    }

    fn pick_profile_react(&mut self, text: String, cx: &mut Context<Self>) {
        self.profile_react(text, cx);
    }

    fn pick_forum_body(&mut self, forum: crate::model::Id, text: String, window: &mut Window, cx: &mut Context<Self>) {
        crate::ui::forum::insert_compose_body(self, forum, text, window, cx);
    }

    fn pick_expr_upload(item: &PickItem, tone: u8) {
        use crate::ui::server_pages::expr_upload::{Tag, pick_emoji};
        pick_emoji(match item.custom() {
            Some(e) => Tag::Custom { id: e.id.0, name: e.name.to_string(), animated: e.animated },
            None => Tag::Unicode(item.text(tone)),
        });
    }

    fn pick_guide_emoji(item: &PickItem, tone: u8) {
        crate::ui::server_pages::guide_editors::pick_emoji(match item.custom() {
            Some(e) => serde_json::json!({ "id": e.id.0.to_string(), "name": e.name.to_string(), "animated": e.animated }),
            None => serde_json::json!({ "name": item.text(tone) }),
        });
    }

    fn pick_reaction(&mut self, channel: crate::model::Id, message: crate::model::Id, text: String, id: Option<crate::model::Id>, keep_open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let target = crate::ui::chat::state::EmojiTarget::Reaction { channel, msg: message };
        self.chat.emoji_target = Some(target);
        self.emoji_picked(text.into(), id, window, cx);
        if !keep_open {
            close(self, window, cx);
        } else {
            self.chat.emoji_target = Some(target);
        }
    }
}

fn popout(el: AnyElement) -> AnyElement {
    crate::ui::popout_motion::popout("expression-picker-pt", crate::ui::popout_motion::Kind::Translate, crate::ui::popout_motion::Side::Top, el)
}

impl phoenix_pickers_ui::host::PickerHost for PhoenixApp {
    fn picker_can_open(&self) -> bool {
        self.screen == crate::app::Screen::Main
    }

    fn picker_dismiss_autocomplete(&mut self, cx: &mut Context<Self>) {
        ui::autocomplete::dismiss(cx);
    }

    fn picker_clear_chat_target(&mut self) {
        self.chat.emoji_target = None;
    }

    fn picker_restore_focus(&mut self, target: EmojiTarget, window: &mut Window, cx: &mut Context<Self>) {
        match (target, self.chat.edit.as_ref().map(|e| e.input.clone())) {
            (EmojiTarget::Status | EmojiTarget::Field(_) | EmojiTarget::PollAnswer(_) | EmojiTarget::GuideTask | EmojiTarget::GuideAnswer | EmojiTarget::ExprUpload, _) => {}
            (EmojiTarget::ForumPost(f), _) => crate::ui::forum::focus_compose_body(self, f, window, cx),
            (EmojiTarget::ProfileReact, _) => crate::ui::profile_toolbar::reset(),
            (EmojiTarget::RoleIcon, _) => crate::ui::modals::server_settings::roles::icon_picker_closed(),
            (EmojiTarget::Edit, Some(edit)) => edit.update(cx, |s, cx| s.focus(window, cx)),
            _ => self.composer.update(cx, |s, cx| s.focus(window, cx)),
        }
    }

    fn picker_deliver(&mut self, target: EmojiTarget, item: PickItem, tone: u8, keep_open: bool, window: &mut Window, cx: &mut Context<Self>) {
        phoenix_pickers_ui::deliver::deliver(self, target, item, tone, keep_open, window, cx);
    }

    fn picker_frecency_loaded(&mut self, frecency: &types::Frecency, tone: u8) {
        self.chat.quick_reactions = Some(phoenix_chat_ui::state::quick_reactions(&self.guilds.iter().flat_map(|g| self.backend.guild_emojis(g.id)).collect::<Vec<_>>(), frecency, tone)).filter(|q| !q.is_empty());
    }

    fn picker_pending_target(&self) -> Option<EmojiTarget> {
        self.chat.emoji_target.map(|t| match t {
            crate::ui::chat::state::EmojiTarget::Composer => EmojiTarget::Composer,
            crate::ui::chat::state::EmojiTarget::Edit => EmojiTarget::Edit,
            crate::ui::chat::state::EmojiTarget::Reaction { channel, msg } => EmojiTarget::Reaction { channel, message: msg },
        })
    }

    fn picker_region(&self) -> Option<AnyElement> {
        self.regions.as_ref().map(|r| r.picker())
    }

    fn picker_popout(el: AnyElement) -> AnyElement {
        popout(el)
    }

    fn picker_deferred(el: AnyElement) -> AnyElement {
        let el = crate::media::lru::tracked(crate::ui::region::Kind::Picker as usize + 1, el);
        crate::media::lru::deferred_full(el).with_priority(50).into_any_element()
    }

    fn picker_gif_favorite(index: usize, gif: &types::GifItem, group: SharedString, cx: &App) -> AnyElement {
        let fav = phoenix_api::rest::frecency::NewFavoriteGif {
            url: gif.url.to_string(),
            src: gif.preview.to_string(),
            gif_src: None,
            width: gif.width,
            height: gif.height,
            format: crate::ui::chat::gif_favorite::format_of(&gif.preview),
        };
        crate::ui::chat::gif_favorite::in_picker(format!("pick-{index}-{}", gif.url), fav, group, cx).into_any_element()
    }

    fn picker_notify(&self, cx: &mut Context<Self>) {
        notify_picker(self, cx);
    }

    fn picker_side_width(&self) -> f32 {
        if !self.view.show_members {
            0.
        } else if crate::ui::dm_profile_panel::peer(self).is_some() {
            320.
        } else if self.sel.guild.is_some() && !crate::ui::chat::members_fit() {
            0.
        } else if self.sel.guild.is_some() || self.sel.channel.is_some_and(|c| crate::ui::dm_profile_panel::is_group_dm(self, c)) {
            crate::theme::m::member_list_w()
        } else {
            0.
        }
    }

    fn picker_mark_burst_education(&mut self) {
        self.prefs.local.ui.insert(grid::BURST_EDU_KEY.into(), 1);
        self.prefs.local.save();
    }

    fn picker_take_reply(&mut self) -> Option<(crate::model::Id, bool)> {
        self.take_composer_reply()
    }

    fn picker_closed(&self, window: &mut Window, cx: &mut App) {
        crate::media::lru::close_region(crate::ui::region::Kind::Picker as usize + 1, window, cx);
    }
}
