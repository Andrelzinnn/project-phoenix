use gpui::{App, Context, Entity, Focusable, SharedString, Window};
use gpui_component::input::TextareaState;
use phoenix_backend::{backend::Backend, types::pickers::{GuildEmoji, StickerData}};
use phoenix_host::AppHost;
use phoenix_model::{ChannelKind, Id};
use phoenix_pickers_ui::{grid::PickItem, state::Pickers};
use phoenix_text::emoji_table::{self as emoji, name_score};

use crate::{
    autocomplete::{Kind, token_at, with_stickers},
    autocomplete_state::{Active, Autocomplete, AutocompleteHost, Item, MAX, dismiss, game_items, games_arrived, insertion},
};

fn custom_emojis<H: AutocompleteHost>(app: &H) -> Vec<GuildEmoji> {
    let mut guilds: Vec<Id> = app.guilds().iter().map(|g| g.id).collect();
    if let Some(sel) = app.selected_guild() {
        guilds.sort_by_key(|g| *g != sel);
    }
    guilds.into_iter().flat_map(|g| app.backend().guild_emojis(g)).collect()
}

pub fn suggestions<H: AutocompleteHost>(app: &H, kind: Kind, q: &str) -> Vec<Item> {
    let q = q.to_lowercase();
    match kind {
        Kind::Emoji => {
            let mut custom: Vec<(u8, GuildEmoji)> = custom_emojis(app)
                .into_iter()
                .filter_map(|e| name_score(&e.name.to_lowercase(), &q).map(|s| (s, e)))
                .collect();
            custom.sort_by_key(|(s, _)| *s);
            let mut out: Vec<Item> = custom.into_iter().take(MAX).map(|(_, e)| Item::Emoji(PickItem::Custom(e))).collect();
            out.extend(emoji::search(&q, MAX).into_iter().map(|i| Item::Emoji(PickItem::Unicode(i))));
            out.truncate(MAX);
            out
        }
        Kind::Mention => {
            let mut scored: Vec<(u8, SharedString, Item)> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            let mut consider = |id: Id, scored: &mut Vec<(u8, SharedString, Item)>| {
                if !seen.insert(id) {
                    return;
                }
                let Some(u) = app.user(id) else { return };
                let s = [u.display_name.to_lowercase(), u.name.to_lowercase()]
                    .iter()
                    .filter_map(|n| if q.is_empty() { Some(4) } else { name_score(n, &q) })
                    .min();
                if let Some(s) = s {
                    scored.push((s, u.display_name.clone(), Item::User(id)));
                }
            };
            if let Some(g) = app.selected_guild() {
                for m in app.ac_member_ids(g) {
                    consider(m, &mut scored);
                }
                for m in app.selected_channel().map(|c| app.ac_recent_authors(c)).unwrap_or_default() {
                    consider(m, &mut scored);
                }
                for r in app.guild_roles(g) {
                    if r.name == "@everyone" {
                        continue;
                    }
                    if let Some(s) = if q.is_empty() { Some(5) } else { name_score(&r.name.to_lowercase(), &q) } {
                        scored.push((s, r.name.clone(), Item::Role { id: r.id, name: r.name.clone(), color: r.color }));
                    }
                }
                for e in ["everyone", "here"] {
                    if e.starts_with(&q) {
                        scored.push((if q.is_empty() { 6 } else { 1 }, e.into(), Item::Everyone(e)));
                    }
                }
                if game_enabled(app) && "game".starts_with(&q) {
                    scored.push((if q.is_empty() { 6 } else { 1 }, "game".into(), Item::GameEntry));
                }
            } else if let Some(c) = app.selected_channel().filter(|c| app.ac_has_messages(*c)) {
                for m in app.ac_recent_authors(c) {
                    consider(m, &mut scored);
                }
                consider(app.me().id, &mut scored);
            }
            scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            scored.into_iter().take(MAX).map(|(_, _, i)| i).collect()
        }
        Kind::Channel => {
            let Some(g) = app.selected_guild() else { return Vec::new() };
            let mut scored: Vec<(u8, i32, Item)> = app
                .ac_channel_ids(g)
                .iter()
                .filter_map(|id| app.channel(*id))
                .filter(|ch| ch.kind != ChannelKind::Category)
                .filter_map(|ch| {
                    let s = if q.is_empty() { Some(4) } else { name_score(&ch.name.to_lowercase(), &q) }?;
                    Some((s, ch.position, Item::Channel(ch.id)))
                })
                .collect();
            scored.sort_by_key(|(s, p, _)| (*s, *p));
            scored.into_iter().take(MAX).map(|(_, _, i)| i).collect()
        }
        Kind::Game => crate::game_mention::closest(&q).map(|(_, r)| r).unwrap_or_default().into_iter().map(Item::Game).collect(),
    }
}

fn sticker_matches<H: AutocompleteHost>(app: &H, q: &str, cx: &App) -> Vec<Item> {
    let q = q.to_lowercase();
    let premium = app.backend().has_premium();
    let mut pool: Vec<(StickerData, Option<SharedString>)> = Vec::new();
    for g in app.guilds() {
        if premium || Some(g.id) == app.selected_guild() {
            pool.extend(app.backend().guild_stickers(g.id).into_iter().map(|s| (s, Some(g.name.clone()))));
        }
    }
    if let Some(packs) = cx.try_global::<Pickers>().and_then(|p| p.stickers.packs.as_ref()) {
        for pack in packs {
            pool.extend(pack.stickers.iter().cloned().map(|s| (s, Some(pack.name.clone()))));
        }
    }
    let mut by_name = Vec::new();
    let mut by_tag = Vec::new();
    for (data, source) in pool {
        if data.name.to_lowercase().contains(&q) {
            by_name.push(Item::Sticker { data, source, similar: None });
        } else if let Some(tag) = data.tags.to_lowercase().split([',', ' ']).find(|t| !t.is_empty() && t.starts_with(&q)).map(|t| SharedString::from(t.to_owned())) {
            by_tag.push(Item::Sticker { data, source, similar: Some(tag) });
        }
    }
    by_name.extend(by_tag);
    by_name
}

fn focused_edit<H: AutocompleteHost>(app: &H, window: &Window, cx: &App) -> Option<Entity<TextareaState>> {
    app.ac_edit_input().filter(|i| i.focus_handle(cx).is_focused(window))
}

fn target<H: AutocompleteHost>(app: &H, edit: bool) -> Entity<TextareaState> {
    app.ac_edit_input().filter(|_| edit).unwrap_or_else(|| app.ac_composer())
}

fn game_enabled<H: AppHost>(app: &H) -> bool {
    app.synced().flag(crate::game_mention::SETTING)
}

pub fn refresh<H: AutocompleteHost>(app: &mut H, window: &mut Window, cx: &mut Context<H>) {
    if !cx.has_global::<Autocomplete>() {
        cx.set_global(Autocomplete::default());
    }
    let edit = focused_edit(app, window, cx).is_some();
    let (text, cursor) = {
        let s = target(app, edit).read(cx);
        (s.value().to_string(), s.cursor())
    };
    let game = game_enabled(app).then(|| crate::game_mention::query_at(&text, cursor)).flatten();
    let next = if let Some((query, start)) = game {
        let items = game_items(crate::game_mention::results(app, game_enabled(app), &query, |a: &mut H, cx| games_arrived(a, cx), cx));
        Some(Active { kind: Kind::Game, query, start, end: cursor, items, selected: 0, edit })
    } else {
        None
    };
    let next = next.or_else(|| token_at(&text, cursor).and_then(|(kind, query, start)| {
        let mut items = suggestions(app, kind, &query);
        if kind == Kind::Emoji && app.synced().flag("ac-stickers") {
            items = with_stickers(items, sticker_matches(app, &query, cx));
        }
        (!items.is_empty()).then_some(Active { kind, query, start, end: cursor, items, selected: 0, edit })
    }));
    if next.as_ref().is_some_and(|a| a.kind == Kind::Emoji) && cx.has_global::<Pickers>() {
        app.ac_load_sticker_packs(cx);
    }
    let had = cx.global::<Autocomplete>().active.is_some();
    if had || next.is_some() {
        cx.global_mut::<Autocomplete>().active = next;
        cx.notify();
    }
}

pub fn accept<H: AutocompleteHost>(app: &mut H, index: usize, window: &mut Window, cx: &mut Context<H>) {
    let Some(a) = cx.try_global::<Autocomplete>().and_then(|a| a.active.as_ref()) else { return };
    let Some(item) = a.items.get(index).cloned() else { return };
    let (range, edit) = (a.start..a.end, a.edit);
    let area = target(app, edit);
    let tone = cx.try_global::<Pickers>().map(|p| p.prefs.tone).unwrap_or(0);
    if let (Item::Emoji(pi), true) = (&item, cx.has_global::<Pickers>()) {
        cx.global_mut::<Pickers>().prefs.record(pi);
    }
    if let (Item::Sticker { data, .. }, Some(ch)) = (&item, app.selected_channel()) {
        let reply = (!edit).then(|| app.ac_take_reply()).flatten();
        phoenix_pickers_ui::frame::detach(app.backend().send_sticker(ch, data.id, reply), cx);
    }
    let text = match &item {
        Item::Sticker { .. } => String::new(),
        _ => format!("{} ", app.ac_insertion(insertion(&item, tone))),
    };
    cx.global_mut::<Autocomplete>().active = None;
    area.update(cx, |s, cx| {
        s.set_selected_range(range, cx);
        s.replace(text, window, cx);
    });
    app.ac_sync_area(&area, cx);
    cx.notify();
}

pub fn on_key<H: AutocompleteHost>(app: &mut H, key: &str, _shift: bool, window: &mut Window, cx: &mut Context<H>) -> bool {
    let Some(a) = cx.try_global::<Autocomplete>().and_then(|a| a.active.as_ref()) else { return false };
    if !target(app, a.edit).focus_handle(cx).is_focused(window) {
        return false;
    }
    let (n, sel) = (a.items.len(), a.selected);
    if n == 0 {
        return false;
    }
    match key {
        "up" | "down" => {
            let next = if key == "up" { (sel + n - 1) % n } else { (sel + 1) % n };
            if let Some(a) = cx.global_mut::<Autocomplete>().active.as_mut() {
                a.selected = next;
            }
            cx.notify();
            true
        }
        "tab" | "enter" => {
            accept(app, sel, window, cx);
            true
        }
        "escape" => {
            dismiss(cx);
            cx.notify();
            true
        }
        _ => false,
    }
}
