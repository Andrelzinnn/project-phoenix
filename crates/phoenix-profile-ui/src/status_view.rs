use gpui::{AnyElement, Context, IntoElement, ParentElement, SharedString, Styled, Window, anchored, deferred, div, point, prelude::*, px, svg};
use phoenix_i18n::t;
use phoenix_model::Presence;
use phoenix_theme::{c, generated::idx, tok, z};
use phoenix_ui_kit::{avatar::status_dot, tag::Tag as _};

use crate::{
    header::{HeaderHost, avatar_block, banner, ensure_avatar_colour, info, name_block},
    parts::theme_backdrop,
    status_picker::*,
    toolbar::ToolbarHost,
};

pub trait StatusViewHost: StatusHost + HeaderHost + ToolbarHost + phoenix_shop_ui::host::ShopHost {
    fn open_profile_settings(&mut self, cx: &mut Context<Self>);
    fn open_status_badges(&mut self, cx: &mut Context<Self>);
    fn own_activity_card(&self, cx: &mut Context<Self>) -> Option<AnyElement>;
}

pub fn render<H: StatusViewHost>(app: &H, window: &mut Window, cx: &mut Context<H>) -> AnyElement {
    let theme = app.profile(app.me().id).and_then(|p| p.theme);
    phoenix_theme::profile_theme::scoped(theme, || render_inner(app, window, cx))
}

fn render_inner<H: StatusViewHost>(app: &H, window: &mut Window, cx: &mut Context<H>) -> AnyElement {
    let me = app.me().id;
    ensure_avatar_colour(app, me, cx);
    let i = info(app, me, None);
    let theme = i.prof.and_then(|p| p.theme);
    let surface = tok(idx::BACKGROUND_SURFACE_HIGH);
    let ring = theme.map(|(p, _)| {
        let ch = |sh: u32| (((p >> sh) & 0xFF) as f32 * 0.4).round() as u32;
        (ch(16) << 16) | (ch(8) << 8) | ch(0)
    });
    let header = div()
        .relative()
        .flex_none()
        .h(z(151.))
        .child(banner::<H>(&i, 105., 6.))
        .child(div().absolute().left(z(8.)).top(z(53.)).child(avatar_block::<H>(&i, 80., 6., ring.unwrap_or(surface))));
    let bubble = crate::toolbar::status(app, me, None, crate::toolbar::Layout::Popout, theme.is_some(), i.custom.clone(), cx)
        .map(|s| div().absolute().left(z(105.)).top(z(98.)).child(s));

    let username = app.me().name.to_string();
    let copy_name = div()
        .id("acct-copy-username")
        .size(z(24.))
        .p(z(4.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .opacity(0.)
        .group_hover(CARD_GROUP, |s| s.opacity(1.))
        .on_click(cx.listener(move |_, _, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(username.clone()))))
        .child(icon("chat/copy"))
        .into_any_element();

    let presence = app.self_presence();
    let dnd = presence == Presence::Dnd;
    let sub_open = status_open();
    let status_row = pop_row(
        "acct-status",
        status_dot(presence, 12., c(tok(idx::BACKGROUND_SURFACE_HIGH))).into_any_element(),
        text(status_label(presence)),
        dnd.then(|| svg().path(phoenix_theme::icons::path("bell-slash")).size(z(12.)).text_color(c(tok(idx::INTERACTIVE_TEXT_DEFAULT))).into_any_element()),
        true,
    )
    .relative()
    .on_hover(|h, w, _| {
        if *h {
            set_sub(true, w)
        }
    })
    .on_click(|_, w, _| set_sub(!status_open(), w))
    .when(sub_open, |d| {
        d.child(div().absolute().top_0().left_0().child(deferred(
            anchored().position_mode(gpui::AnchoredPositionMode::Local).position(point(z(252. + 12.), z(-14.))).snap_to_window().child(phoenix_theme::profile_theme::scoped(None, || status_submenu(cx))),
        )))
    });
    let hover_off = |id: &'static str, ic: &str, label: SharedString| {
        pop_row(id, icon(ic), text(label), None, false).on_hover(|h, w, _| {
            if *h {
                set_sub(false, w)
            }
        })
    };
    let edit = hover_off("acct-edit", "pen", t!("status.edit_profile")).on_click(cx.listener(|a: &mut H, _, _, cx| {
        a.close_overlays();
        a.open_profile_settings(cx);
    }));
    let badges = hover_off("acct-badges", "ribbon", t!("status.badges"))
        .on_click(cx.listener(|a: &mut H, _, _, cx| a.open_status_badges(cx)));
    let wallet_open = wallet_open();
    let orbs = phoenix_shop_ui::page::orbs_balance(app, cx).map(|n| {
        pop_row("acct-orbs", icon("orbs"), text(t!("quests.orbs", n = n)), None, true)
            .relative()
            .on_hover(|h, w, _| {
                if *h {
                    set_wallet(true, w)
                }
            })
            .on_click(|_, w, _| set_wallet(!crate::status_picker::wallet_open(), w))
            .when(wallet_open, |d| {
                d.child(deferred(anchored().position_mode(gpui::AnchoredPositionMode::Local).position(point(px(252. + 12.), px(-16.))).snap_to_window().child(orb_wallet(n, cx))))
            })
    });
    let accounts_open = accounts_open();
    let switch = pop_row("acct-switch", icon("user-circle"), text(t!("status.switch_accounts")), None, true)
        .relative()
        .on_hover(|h, w, _| {
            if *h {
                set_accounts_sub(true, w)
            }
        })
        .on_click(cx.listener(|a: &mut H, _, w, cx| {
            set_accounts_sub(false, w);
            a.open_switch_accounts(cx);
        }))
        .when(accounts_open, |d| {
            d.child(deferred(
                anchored().position_mode(gpui::AnchoredPositionMode::Local).position(point(px(252. + 12.), px(-8.))).snap_to_window().child(accounts_submenu(app, cx)),
            ))
        });
    let my_id = me.0.to_string();
    let copy = hover_off("acct-copy-id", "id", t!("common.copy_user_id")).on_click(cx.listener(move |a: &mut H, _, _, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(my_id.clone()));
        a.close_overlays();
        cx.notify();
    }));
    let menus = div()
        .flex()
        .flex_col()
        .gap(z(12.))
        .child(pop_group([edit.into_any_element(), status_row.into_any_element(), badges.into_any_element()].into_iter().chain(orbs.map(IntoElement::into_any_element)).collect()))
        .child(pop_group(vec![switch.into_any_element(), copy.into_any_element()]));

    let mut body = div()
        .id("acct-body")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&phoenix_ui_kit::scrollbar::handle("acct-body"))
        .pt(z(4.))
        .pr(z(16.))
        .pb(z(16.))
        .pl(z(16.))
        .flex()
        .flex_col()
        .gap(z(12.))
        .child(div().mb(z(-4.)).child(name_block::<H>(&i, false, Some(copy_name))));
    if let Some(bio) = i.prof.map(|p| p.bio.clone()).filter(|b| !b.is_empty()) {
        body = body.child(crate::header::bio_block::<H>(bio, true, None));
    }
    if let Some(w) = crate::board::get(app, me, cx).widgets.first() {
        let col = crate::widgets::WidgetColors {
            strong: c(tok(idx::TEXT_STRONG)),
            muted: c(tok(idx::TEXT_MUTED)),
            card: c(tok(idx::USER_PROFILE_OVERLAY_BACKGROUND)),
            more: false,
        };
        body = body.child(crate::widgets::render_compact(w, &col));
    }
    if presence != Presence::Offline {
        let live = crate::dm_panel::live_activities(i.acts);
        if live.iter().any(|a| a.start.is_some()) {
            phoenix_ui_kit::ticker::keep_ticking(cx);
        }
        for (n, a) in live.into_iter().enumerate() {
            if let Some(b) = crate::parts::activity_block_interactive(a, me, n) {
                body = body.child(
                    div().pb(z(8.)).child(
                        b.cursor_pointer()
                            .on_click(cx.listener(move |a: &mut H, _, _, cx| a.open_profile_modal_at(me, crate::dm_panel::ACTIVITY_TAB, cx))),
                    ),
                );
            }
        }
        body = body.children(app.own_activity_card(cx));
    }
    let body = body.child(menus);

    let max_h = window.viewport_size().height - px(116.);
    let card = div()
        .id("status-picker")
        .group(CARD_GROUP)
        .relative()
        .w(z(304.))
        .max_h(max_h)
        .p(z(2.))
        .rounded(z(8.))
        .overflow_hidden()
        .when(theme.is_none(), |d| d.bg(c(surface)).border_1().border_color(c(tok(idx::BORDER_SUBTLE))))
        .when_some(theme, |d, t| d.children(theme_backdrop(t, 0.)))
        .shadow_lg()
        .occlude()
        .tag(|| "account-popout".into())
        .child(
            div()
                .relative()
                .max_h(max_h - px(4.))
                .rounded(z(6.))
                .overflow_hidden()
                .when_some(theme, |d, t| d.bg(phoenix_theme::profile_theme::overlay(t)))
                .pb(z(4.))
                .flex()
                .flex_col()
                .gap(z(8.))
                .child(header.children(bubble))
                .child(phoenix_ui_kit::scrollbar::host(phoenix_ui_kit::scrollbar::Bar::Thin).flex_1().min_h_0().child(body).children(phoenix_ui_kit::scrollbar::bar_for("acct-body", phoenix_ui_kit::scrollbar::Bar::Thin))),
        );

    let xs = phoenix_theme::space::xs();
    div().absolute().left(px(xs)).bottom(px(xs + 66.)).child(card).into_any_element()
}
