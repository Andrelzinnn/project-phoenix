use std::{rc::Rc, time::Duration};

use gpui::{AnyElement, App, Context, Entity, ListState, Window, prelude::*, px};
use gpui_component::input::{InputEvent, InputState};
use phoenix_backend::{backend::Backend, types::{home::{NavReply, NavRequest}, pickers::GifItem}};

use crate::{
    frame::{PICKER_W, cacheable, detach, is_open, open_tab, pick_selected, query, render_picker},
    gif::{self, GifBody, GifEvent, GifState},
    grid::{self, PickItem},
    host::{PickerHost, with_host},
    state::{EmojiTarget, OpenPicker, Pickers, Tab, placeholder},
};

const TOP_EMOJIS_TTL: Duration = Duration::from_secs(24 * 3600);

pub fn open_emoji_picker<H: PickerHost>(app: &mut H, target: EmojiTarget, window: &mut Window, cx: &mut Context<H>) {
    open(app, Tab::Emoji, target, window, cx);
}

pub fn toggle<H: PickerHost>(app: &mut H, tab: Tab, target: EmojiTarget, window: &mut Window, cx: &mut Context<H>) {
    match open_tab(cx) {
        Some((t, tg)) if t == tab && tg == target => close(app, window, cx),
        Some((_, tg)) if tg == target => crate::frame::switch_tab(app, tab, window, cx),
        _ => open(app, tab, target, window, cx),
    }
}

pub fn open<H: PickerHost>(app: &mut H, tab: Tab, target: EmojiTarget, window: &mut Window, cx: &mut Context<H>) {
    if !app.picker_can_open() {
        return;
    }
    app.picker_dismiss_autocomplete(cx);
    let tab = if matches!(target, EmojiTarget::Composer) { tab } else { Tab::Emoji };
    let input: Entity<InputState> = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder(tab, matches!(target, EmojiTarget::Reaction { .. }), false)));
    let sub = cx.subscribe_in(&input, window, |app: &mut H, _, ev: &InputEvent, window, cx| match ev {
        InputEvent::Change => on_query(app, cx),
        InputEvent::PressEnter { shift, .. } => pick_selected(app, *shift, window, cx),
        _ => {}
    });
    input.update(cx, |s, cx| s.focus(window, cx));
    let anchor = (!matches!(target, EmojiTarget::Composer)).then(|| window.mouse_position());
    let grid = grid::build(app, "", matches!(target, EmojiTarget::Reaction { .. }), cx);
    let list = ListState::new(grid.rows.len(), gpui::ListAlignment::Top, px(400.));
    grid::reset_burst_education();
    cx.global_mut::<Pickers>().open = Some(OpenPicker {
        tab,
        target,
        input,
        grid,
        list,
        selected: 0,
        hovered: None,
        tone_open: false,
        burst: false,
        anchor,
        _sub: sub,
    });
    ensure_tab_data(app, tab, cx);
    cx.notify();
}

pub fn close<H: PickerHost>(app: &mut H, window: &mut Window, cx: &mut Context<H>) {
    app.picker_clear_chat_target();
    grid::reset_burst_education();
    if let Some(op) = cx.global_mut::<Pickers>().open.take() {
        let prefs = &mut cx.global_mut::<Pickers>().prefs;
        prefs.newly_commit();
        if let (Some(g), Some(n)) = (op.grid.current_guild, op.grid.newly_newest) {
            prefs.newly_mark_pending(g.0, n.0, chrono::Utc::now().timestamp_millis());
        }
        app.picker_restore_focus(op.target, window, cx);
        app.picker_closed(window, cx);
        phoenix_media::lru::schedule_sweep(window, cx);
        cx.notify();
    }
}

fn on_query<H: PickerHost>(app: &mut H, cx: &mut Context<H>) {
    let Some((tab, target)) = open_tab(cx) else { return };
    let q = query(cx);
    match tab {
        Tab::Emoji => {
            let grid = grid::build(app, &q, matches!(target, EmojiTarget::Reaction { .. }), cx);
            if let Some(op) = cx.global_mut::<Pickers>().open.as_mut() {
                op.list.reset(grid.rows.len());
                op.grid = grid;
                op.selected = 0;
                op.hovered = None;
            }
        }
        Tab::Gif => gif::search_debounced(app, q, cx),
        Tab::Sticker => {}
    }
    cx.notify();
}

pub fn reload_frecency<H: PickerHost>(app: &mut H, cx: &mut Context<H>) {
    if !cx.has_global::<Pickers>() {
        return;
    }
    let p = cx.global_mut::<Pickers>();
    if p.frecency_loading {
        return;
    }
    p.frecency_loading = true;
    let fut = app.backend().expression_frecency();
    cx.spawn(async move |this, cx| {
        let res = fut.await;
        let _ = this.update(cx, |app: &mut H, cx| {
            let label = phoenix_i18n::t!("picker.favorites").to_string();
            let p = cx.global_mut::<Pickers>();
            p.frecency_loading = false;
            if let Ok(f) = res {
                let tone = p.prefs.tone;
                let favs = f.favorite_gifs.clone();
                app.picker_frecency_loaded(&f, tone);
                cx.global_mut::<Pickers>().frecency = Some(f);
                let g = cx.global_mut::<GifState>();
                if g.shown.as_deref() == Some(label.as_str()) {
                    g.results = favs;
                }
            }
            cx.notify();
        });
    })
    .detach();
}

pub fn load_frecency<H: PickerHost>(app: &mut H, cx: &mut Context<H>) {
    let p = cx.global_mut::<Pickers>();
    if p.frecency.is_some() || p.frecency_loading {
        return;
    }
    p.frecency_loading = true;
    let fut = app.backend().expression_frecency();
    cx.spawn(async move |this, cx| {
        let res = fut.await;
        let _ = this.update(cx, |app: &mut H, cx| {
            let p = cx.global_mut::<Pickers>();
            p.frecency_loading = false;
            let Ok(f) = res else { return };
            let tone = p.prefs.tone;
            app.picker_frecency_loaded(&f, tone);
            cx.global_mut::<Pickers>().frecency = Some(f);
            if matches!(open_tab(cx), Some((Tab::Emoji, _))) {
                on_query(app, cx);
            }
            cx.notify();
        });
    })
    .detach();
}

pub fn load_top_emojis<H: PickerHost>(app: &mut H, cx: &mut Context<H>) {
    let Some(g) = app.selected_guild() else { return };
    let p = cx.global_mut::<Pickers>();
    if p.top_loading.contains(&g) || p.top_emojis.get(&g).is_some_and(|(at, _)| at.elapsed() < TOP_EMOJIS_TTL) {
        return;
    }
    p.top_loading.insert(g);
    let fut = app.backend().nav(NavRequest::TopEmojis(g));
    cx.spawn(async move |this, cx| {
        let res = fut.await;
        let _ = this.update(cx, |app: &mut H, cx| {
            let p = cx.global_mut::<Pickers>();
            p.top_loading.remove(&g);
            if let Ok(NavReply::Ids(ids)) = res {
                p.top_emojis.insert(g, (std::time::Instant::now(), ids));
                if matches!(open_tab(cx), Some((Tab::Emoji, _))) && query(cx).is_empty() {
                    on_query(app, cx);
                }
            }
            cx.notify();
        });
    })
    .detach();
}

pub fn ensure_tab_data<H: PickerHost>(app: &mut H, tab: Tab, cx: &mut Context<H>) {
    load_frecency(app, cx);
    load_top_emojis(app, cx);
    match tab {
        Tab::Gif => gif::load_home(app, cx),
        Tab::Sticker => crate::sticker_view::load_packs(app, cx),
        Tab::Emoji => {}
    }
}

pub fn pick<H: PickerHost>(app: &mut H, item: PickItem, keep_open: bool, window: &mut Window, cx: &mut Context<H>) {
    let Some((_, target)) = open_tab(cx) else { return };
    let tone = cx.global::<Pickers>().prefs.tone;
    cx.global_mut::<Pickers>().prefs.record(&item);
    app.picker_deliver(target, item, tone, keep_open, window, cx);
    cx.notify();
}

pub fn cached_picker<H: PickerHost>(app: &H, window: &mut Window, cx: &mut Context<H>) -> Option<AnyElement> {
    let (_, t) = open_tab(cx)?;
    if !cacheable(t) {
        return None;
    }
    let el = render_picker(app, window, cx)?;
    Some(if matches!(t, EmojiTarget::Composer) { H::picker_popout(el) } else { el })
}

pub fn render_overlays<H: PickerHost>(app: &H, search: Option<AnyElement>, window: &mut Window, cx: &mut Context<H>) -> Vec<AnyElement> {
    let mut out = Vec::new();
    if let Some(target) = app.picker_pending_target()
        && !is_open(cx)
    {
        cx.defer_in(window, move |app, window, cx| open(app, Tab::Emoji, target, window, cx));
    }
    if let Some(el) = search {
        out.push(el);
    }
    if let Some((_, t)) = open_tab(cx)
        && cacheable(t)
        && let Some(el) = app.picker_region()
    {
        out.push(el);
    } else if let Some((_, t)) = open_tab(cx)
        && t != EmojiTarget::Status
        && let Some(el) = render_picker(app, window, cx)
    {
        let el = if matches!(t, EmojiTarget::Composer) { H::picker_popout(el) } else { el };
        out.push(if matches!(t, EmojiTarget::Field(_) | EmojiTarget::PollAnswer(_) | EmojiTarget::GuideTask | EmojiTarget::GuideAnswer | EmojiTarget::ExprUpload | EmojiTarget::ProfileReact | EmojiTarget::RoleIcon | EmojiTarget::ForumPost(_)) { H::picker_deferred(el) } else { el });
    }
    if let Some(el) = crate::soundboard_view::render(app, window, cx) {
        out.push(el);
    }
    out
}

pub fn render_status_picker<H: PickerHost>(app: &H, window: &mut Window, cx: &mut Context<H>) -> Option<AnyElement> {
    if open_tab(cx)?.1 != EmojiTarget::Status {
        return None;
    }
    render_picker(app, window, cx).map(H::picker_deferred)
}

fn send_gif<H: PickerHost>(app: &mut H, gif: &GifItem, window: &mut Window, cx: &mut Context<H>) {
    let Some(ch) = app.selected_channel() else { return };
    let reply = app.picker_take_reply();
    let nonce = phoenix_backend::rest::messages::make_nonce();
    let fut = app.backend().send_message_ex(ch, gif::picked_gif_content(gif), reply, Vec::new(), nonce, None);
    detach(fut, cx);
    close(app, window, cx);
}

fn favorite_gifs(cx: &App) -> Vec<GifItem> {
    cx.global::<Pickers>().frecency.as_ref().map(|f| f.favorite_gifs.clone()).unwrap_or_default()
}

fn on_gif_event<H: PickerHost>(ev: GifEvent, w: &mut Window, cx: &mut App) {
    with_host::<H>(cx, w, move |a, w, cx| match ev {
        GifEvent::Favorites => {
            gif::show_favorites(favorite_gifs(cx), cx);
            cx.notify();
        }
        GifEvent::Trending => gif::run(a, String::new(), cx),
        GifEvent::Category(name) => {
            if let Some(op) = cx.global::<Pickers>().open.as_ref() {
                let input = op.input.clone();
                input.update(cx, |s, cx| s.set_value(name.to_string(), w, cx));
            }
            gif::run(a, name.to_string(), cx);
        }
        GifEvent::Pick(item) => send_gif(a, &item, w, cx),
    });
}

pub fn gif_body<H: PickerHost>(cx: &mut Context<H>) -> AnyElement {
    let p = cx.global::<Pickers>();
    let props = GifBody {
        typed: p.open.as_ref().map(|o| !o.input.read(cx).value().trim().is_empty()).unwrap_or(false),
        favs: favorite_gifs(cx),
        picker: p.open.as_ref().map(|o| o.input.entity_id()),
        col_w: gif::col_width(PICKER_W),
        on_event: Rc::new(on_gif_event::<H>),
        favorite: Box::new(|i, gif, group, cx| H::picker_gif_favorite(i, gif, group, cx)),
    };
    gif::render_body(props, cx)
}
