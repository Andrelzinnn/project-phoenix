use crate::automation::Tag as _;
use gpui::{Context, IntoElement, ParentElement, Styled, div, list, prelude::*};
use phoenix_members_ui::MembersHost as _;

use crate::{
    app::PhoenixApp,
    backend::AppEvent,
    model::Id,
    presence::ranges_for,
    theme::{Palette, c, m, z},
};

mod host;

pub use phoenix_members_ui::{parts::*, view::*};

pub fn on_event(app: &mut PhoenixApp, ev: AppEvent, cx: &mut Context<PhoenixApp>) -> bool {
    match ev {
        AppEvent::MemberListRows { guild, rows } => {
            let old = app.people.lists.insert(guild, rows);
            if app.sel.guild == Some(guild) && !remeasure_changed_rows(app, guild, old.as_deref(), cx) {
                sync_server_list(app);
            }
        }
        AppEvent::Activities { user, mut activities } => {
            use crate::presence::ActivityKind as K;
            if user == app.me.id
                && app.people.custom_status.is_some()
                && !activities.iter().any(|a| a.kind == K::Custom)
                && let Some(c) = app.people.activities.get(&user).and_then(|a| a.iter().find(|a| a.kind == K::Custom)).cloned()
            {
                activities.insert(0, c);
            }
            if !app.people.on_activities(user, activities) {
                return false;
            }
        }
        _ => return false,
    }
    cx.notify();
    true
}

fn remeasure_changed_rows(app: &mut PhoenixApp, guild: Id, old: Option<&[crate::presence::ListEntry]>, cx: &mut Context<PhoenixApp>) -> bool {
    let (Some(old), None, Some(new)) = (old, host::open_thread(app), app.people.lists.get(&guild)) else {
        return false;
    };
    if old.len() != new.len() || app.lists.member_list.item_count() != new.len() + 1 {
        return false;
    }
    let top = app.lists.member_list.logical_scroll_top();
    let changed: Vec<usize> = std::iter::once(0).chain(old.iter().zip(new).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i + 1)).collect();
    if top.offset_in_item > gpui::px(0.) && changed.contains(&top.item_ix) {
        return false;
    }
    app.lists.member_rows.clear();
    let list = app.lists.member_list.clone();
    cx.defer(move |_| {
        for i in changed {
            list.remeasure_items(i..i + 1);
        }
    });
    true
}

pub fn remeasure_top(app: &mut PhoenixApp, cx: &mut Context<PhoenixApp>) -> bool {
    let Some(len) = app.sel.guild.and_then(|g| app.list_entries(g)).map(|l| l.len() + 1) else {
        return false;
    };
    if app.lists.member_list.item_count() != len {
        return false;
    }
    app.lists.member_rows.clear();
    let list = app.lists.member_list.clone();
    cx.defer(move |_| list.remeasure_items(0..1));
    true
}

pub fn sync_server_list(app: &mut PhoenixApp) -> bool {
    let Some(len) = app.sel.guild.and_then(|g| app.list_entries(g)).map(|l| l.len() + 1) else {
        return false;
    };
    app.lists.member_rows.clear();
    let old = app.lists.member_list.item_count();
    if old == len {
        app.lists.member_list.remeasure();
    } else if old < len {
        app.lists.member_list.splice(old..old, len - old);
    } else {
        app.lists.member_list.splice(len..old, 0);
    }
    true
}

fn request_ranges(app: &PhoenixApp, g: Id, cx: &mut Context<PhoenixApp>) {
    let (Some(ch), true) = (app.sel.channel, app.people.lists.contains_key(&g)) else { return };
    let top = app.lists.member_list.logical_scroll_top().item_ix.saturating_sub(1);
    let key = (g, top / 100);
    if app.people.requested.get() == key {
        return;
    }
    app.people.requested.set(key);
    if key.1 == 0 {
        return;
    }
    let fut = app.backend.subscribe_member_ranges(g, ch, ranges_for(top));
    cx.background_spawn(fut).detach();
}

fn ensure_thread_list(app: &PhoenixApp, g: Id, cx: &mut Context<PhoenixApp>) {
    let want = app.list_entries(g).map(|l| l.len() + 1);
    if want.is_some_and(|n| n != app.lists.member_list.item_count()) {
        let e = cx.entity();
        cx.defer(move |cx| {
            e.update(cx, |a, cx| {
                sync_server_list(a);
                cx.notify();
            })
        });
    }
    let Some(t) = host::open_thread(app) else { return };
    if !app.people.thread_requested.borrow_mut().insert(t) {
        return;
    }
    let fut = app.backend.thread_members(t);
    cx.spawn(async move |this, cx| {
        let members = match fut.await {
            Ok(m) => m,
            Err(e) => {
                if std::env::var_os("PHX_DEBUG").is_some() {
                    tracing::warn!("thread members: {}", e.0);
                }
                return;
            }
        };
        let _ = this.update(cx, |a, cx| {
            let rows = thread_rows(a, g, members);
            a.people.thread_lists.insert(t, rows);
            sync_server_list(a);
            cx.notify();
        });
    })
    .detach();
}

pub fn render(app: &PhoenixApp, cx: &mut Context<PhoenixApp>) -> impl IntoElement {
    let entity = cx.entity();
    if let Some(g) = app.sel.guild {
        request_ranges(app, g, cx);
        ensure_thread_list(app, g, cx);
    }
    let nobody = host::open_thread(app).and_then(|t| app.people.thread_lists.get(&t)).is_some_and(|v| v.is_empty());
    div()
        .flex_none()
        .h_full()
        .relative()
        .flex()
        .flex_col()
        .bg(crate::theme::client_theme::surface(crate::theme::client_theme::Level::Chat, Some(crate::theme::client_theme::Level::AppFrame), Palette::BG_SECONDARY))
        .border_l(z(phoenix_ui_kit::viewport::hairline_css()))
        .border_color(c(Palette::DIVIDER))
        .child(
            crate::ui::a11y::named(div().id("member-list").tag(|| "members".into()), gpui::Role::List, || crate::t!("a11y.members"))
                .flex_1()
                .min_h_0()
                .w(z(m::member_list_w()))
                .relative()
                .group(crate::ui::chat::scrollbar::THIN_FADE_GROUP)
                .child(
                    list(app.lists.member_list.clone(), move |ix, _w, cx| row(&entity, ix, cx))
                        .size_full()
                        .pr(z(8.))
                        .pb(z(10.)),
                )
                .children(crate::ui::chat::scrollbar::thin_fade_scrollbar("members", &app.lists.member_list)),
        )
        .when(nobody, |d| d.child(empty_thread()))
}
