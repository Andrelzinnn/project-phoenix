use gpui::{AnyElement, App, Context, IntoElement, ParentElement, SharedString, Styled, Window, div, prelude::*};
use phoenix_host::AppHost;
use phoenix_model::{ChannelKind, Id};
use phoenix_pickers_ui::{grid::{PickItem, item_element}, parts::sticker_graphic, state::Pickers};
use phoenix_backend::types::pickers::StickerData;
use phoenix_text::emoji_table as emoji;
use phoenix_theme::{c, generated::idx, z};
use phoenix_ui_kit::{avatar::avatar_with_status_overlay, icon::{Icon, icon}};

use crate::{
    autocomplete::{COMPOSER_MIN_H, Kind, max_height},
    game_mention::{self, GameHit},
    tk,
};

pub trait AutocompleteHost: AppHost + phoenix_host::SharedHost {
    fn editing_message(&self) -> bool {
        self.ac_edit_input().is_some()
    }
    fn autocomplete_channel_icon(kind: ChannelKind) -> Icon;
    fn accept_autocomplete(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        crate::autocomplete_flow::accept(self, index, window, cx);
    }
    fn ac_edit_input(&self) -> Option<gpui::Entity<gpui_component::input::TextareaState>>;
    fn ac_composer(&self) -> gpui::Entity<gpui_component::input::TextareaState>;
    fn ac_member_ids(&self, guild: Id) -> Vec<Id>;
    fn ac_has_messages(&self, channel: Id) -> bool;
    fn ac_recent_authors(&self, channel: Id) -> Vec<Id>;
    fn ac_channel_ids(&self, guild: Id) -> &[Id];
    fn ac_load_sticker_packs(&mut self, cx: &mut Context<Self>);
    fn ac_insertion(&self, raw: String) -> String;
    fn ac_sync_area(&mut self, area: &gpui::Entity<gpui_component::input::TextareaState>, cx: &mut Context<Self>);
    fn ac_take_reply(&mut self) -> Option<(Id, bool)> {
        None
    }
}

pub const MAX: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Emoji(PickItem),
    User(Id),
    Role { id: Id, name: SharedString, color: Option<u32> },
    Everyone(&'static str),
    GameEntry,
    Game(GameHit),
    Channel(Id),
    Sticker { data: StickerData, source: Option<SharedString>, similar: Option<SharedString> },
}

#[derive(Default)]
pub struct Autocomplete {
    pub active: Option<Active>,
}

pub struct Active {
    pub kind: Kind,
    pub query: String,
    pub start: usize,
    pub end: usize,
    pub items: Vec<Item>,
    pub selected: usize,
    pub edit: bool,
}

impl gpui::Global for Autocomplete {}

pub fn dismiss(cx: &mut App) {
    if let Some(a) = cx.try_global::<Autocomplete>()
        && a.active.is_some()
    {
        cx.global_mut::<Autocomplete>().active = None;
    }
}

pub fn game_items(hits: Vec<GameHit>) -> Vec<Item> {
    hits.into_iter().map(Item::Game).collect()
}

pub fn games_arrived<H: AppHost>(_host: &H, cx: &mut Context<H>) {
    let Some(a) = cx.try_global::<Autocomplete>().and_then(|a| a.active.as_ref()) else { return };
    if a.kind != Kind::Game {
        return;
    }
    let items = game_items(game_mention::closest(&a.query).map(|(_, r)| r).unwrap_or_default());
    if let Some(a) = cx.global_mut::<Autocomplete>().active.as_mut() {
        a.selected = a.selected.min(items.len().saturating_sub(1));
        a.items = items;
    }
    cx.notify();
}

pub fn insertion(item: &Item, tone: u8) -> String {
    match item {
        Item::Emoji(PickItem::Unicode(ix)) => emoji::toned(*ix, tone),
        Item::Emoji(PickItem::Custom(e)) => e.token(),
        Item::User(id) => format!("<@{}>", id.0),
        Item::Role { id, .. } => format!("<@&{}>", id.0),
        Item::Everyone(e) => format!("@{e}"),
        Item::GameEntry => game_mention::SENTINEL.to_owned(),
        Item::Game(g) => game_mention::token(g.id),
        Item::Channel(id) => format!("<#{}>", id.0),
        Item::Sticker { .. } => String::new(),
    }
}

thread_local! {
    static EDIT_BOX: std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>> = const { std::cell::Cell::new(None) };
}

pub fn edit_box_probe() -> impl IntoElement {
    gpui::canvas(|b, _, _| EDIT_BOX.with(|c| c.set(Some(b))), |_, _, _, _| {}).absolute().inset_0()
}

pub fn render_for_edit<H: AutocompleteHost>(host: &H, window: &Window, cx: &mut Context<H>) -> Option<AnyElement> {
    let edit = cx.try_global::<Autocomplete>()?.active.as_ref()?.edit;
    let b = EDIT_BOX.with(std::cell::Cell::get).filter(|_| edit && host.editing_message())?;
    let zoom = phoenix_theme::zoom();
    let max = max_height(true, true, false, f32::from(window.viewport_size().height) / zoom, f32::from(b.size.height) / zoom);
    let list = popup(host, max, cx)?;
    Some(
        phoenix_media::lru::deferred(
            div()
                .absolute()
                .left(b.origin.x)
                .top(b.origin.y)
                .w(b.size.width)
                .h(b.size.height)
                .child(list),
        )
        .with_priority(20)
        .into_any_element(),
    )
}

pub fn render<H: AutocompleteHost>(host: &H, window: &Window, cx: &mut Context<H>) -> Option<AnyElement> {
    if cx.try_global::<Autocomplete>()?.active.as_ref()?.edit {
        return None;
    }
    let zoom = phoenix_theme::zoom();
    let max = max_height(false, false, false, f32::from(window.viewport_size().height) / zoom, COMPOSER_MIN_H);
    popup(host, max, cx)
}

fn popup<H: AutocompleteHost>(host: &H, max_h: f32, cx: &mut Context<H>) -> Option<AnyElement> {
    let a = cx.try_global::<Autocomplete>()?.active.as_ref().filter(|a| !a.items.is_empty())?;
    let tone = cx.try_global::<Pickers>().map(|p| p.prefs.tone).unwrap_or(0);
    let title: SharedString = match a.kind {
        Kind::Emoji => phoenix_i18n::t!("ac.emoji", q = a.query),
        Kind::Mention => if a.query.is_empty() { phoenix_i18n::t!("members.members") } else { phoenix_i18n::t!("ac.members", q = a.query) },
        Kind::Channel => if a.query.is_empty() { phoenix_i18n::t!("ac.text_channels") } else { phoenix_i18n::t!("ac.channels", q = a.query) },
        Kind::Game => if a.query.trim().is_empty() { phoenix_i18n::t!("ac.games") } else { phoenix_i18n::t!("ac.games_matching", q = a.query) },
    };
    let mut rows = Vec::with_capacity(a.items.len());
    for (i, item) in a.items.iter().enumerate() {
        let selected = i == a.selected;
        let mut similar: Option<SharedString> = None;
        let small = matches!(item, Item::Emoji(_) | Item::Sticker { .. });
        let (lead, main, hint): (AnyElement, SharedString, Option<SharedString>) = match item {
            Item::Sticker { data, source, similar: sim } => {
                similar = sim.clone();
                (sticker_graphic(data, 40.), data.name.clone(), source.clone())
            }
            Item::Emoji(pi) => (item_element(pi, tone, 20.), format!(":{}:", pi.name()).into(), None),
            Item::User(id) => {
                let u = host.user(*id);
                (
                    avatar_with_status_overlay(u, 24., host.presence_of(*id), tk(idx::BACKGROUND_SURFACE_HIGH), move |d| {
                        d.when(selected, |d| d.bg(tk(idx::INTERACTIVE_BACKGROUND_HOVER)))
                    })
                    .into_any_element(),
                    u.map(|u| u.display_name.clone()).unwrap_or_else(|| phoenix_i18n::t!("common.unknown")),
                    u.map(|u| u.name.clone()),
                )
            }
            Item::Role { name, color, .. } => (
                div().w(z(16.)).text_color(color.map(c).unwrap_or_else(|| tk(idx::INTERACTIVE_TEXT_DEFAULT))).child("@").into_any_element(),
                format!("@{name}").into(),
                Some(phoenix_i18n::t!("ac.role")),
            ),
            Item::Everyone(e) => (
                div().w(z(16.)).child("@").into_any_element(),
                format!("@{e}").into(),
                Some(if *e == "here" { phoenix_i18n::t!("ac.here") } else { phoenix_i18n::t!("ac.everyone") }),
            ),
            Item::GameEntry => (div().w(z(16.)).child("@").into_any_element(), "@game".into(), Some(phoenix_i18n::t!("ac.game_entry"))),
            Item::Game(g) => (
                match &g.icon {
                    Some(u) => gpui::img(u.clone()).size(z(16.)).into_any_element(),
                    None => div().size(z(16.)).into_any_element(),
                },
                g.name.clone(),
                None,
            ),
            Item::Channel(id) => {
                let ch = host.channel(*id);
                let parent = ch.and_then(|c| c.parent).and_then(|p| host.channel(p)).map(|p| p.name.clone());
                (
                    icon(H::autocomplete_channel_icon(ch.map_or(ChannelKind::Text, |c| c.kind)), 16., tk(idx::INTERACTIVE_TEXT_DEFAULT)).into_any_element(),
                    ch.map(|c| c.name.clone()).unwrap_or_default(),
                    parent,
                )
            }
        };
        rows.push(crate::autocomplete_view::Row { lead, main, hint, similar, small, sticker: matches!(item, Item::Sticker { .. }) });
    }
    let (query, selected) = (a.query.clone(), a.selected);
    Some(crate::autocomplete_view::popup(title, &query, rows, selected, max_h, H::accept_autocomplete, cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sticker_and_emoji_counts() {
        let st = |n: u64| Item::Sticker {
            data: StickerData {
                id: Id(n),
                name: "s".into(),
                description: "".into(),
                tags: "".into(),
                format: phoenix_media::StickerFormat::Png,
                guild: None,
            },
            source: None,
            similar: None,
        };
        let em = |n: u64| Item::Channel(Id(n));
        let count = |v: &[Item]| v.iter().filter(|i| matches!(i, Item::Sticker { .. })).count();
        let v = crate::autocomplete::with_stickers((0..10).map(em).collect(), (0..6).map(st).collect());
        assert_eq!((v.len() - count(&v), count(&v)), (6, 4));
        let v = crate::autocomplete::with_stickers((0..2).map(em).collect(), (0..9).map(st).collect());
        assert_eq!((v.len() - count(&v), count(&v)), (2, 6));
    }
}
