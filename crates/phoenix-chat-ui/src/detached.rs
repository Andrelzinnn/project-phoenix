use gpui::{Context, ListOffset, ListScrollEvent, px};
use phoenix_backend::backend::HistoryAt;
use phoenix_home_ui::state::ScrollPosition;
use phoenix_model::{Id, Message};

use crate::history::HistoryHost;

const PAGE: u32 = 50;

pub fn is_detached<H: HistoryHost>(app: &H) -> bool {
    app.selected_channel().and_then(|c| app.history(c)).is_some_and(|e| e.detached)
}

pub fn persist<H: HistoryHost>(app: &mut H) {
    if app.selected_channel().is_some() {
        remember(app);
        app.save_nav_prefs();
    }
}

pub fn remember<H: HistoryHost>(app: &mut H) {
    let Some(channel) = app.selected_channel() else { return };
    if app.history_channel_guild(channel).is_some_and(|g| app.lurking(g)) {
        return;
    }
    let Some(entry) = app.history(channel).filter(|e| e.loaded_once && !e.msgs.is_empty()) else { return };
    let list = app.message_list();
    if list.viewport_bounds().size.height <= px(0.) {
        return;
    }
    let top = list.logical_scroll_top();
    if !entry.detached && (top.item_ix >= list.item_count() || list.is_scrolled_to_end() == Some(true)) {
        app.scroll_positions().remove(&channel);
        return;
    }
    let Some(message) = entry.msgs.get(top.item_ix.saturating_sub(1)).map(|m| m.id) else { return };
    let offset = if top.item_ix == 0 { 0 } else { f32::from(top.offset_in_item).round().max(0.) as u32 };
    app.scroll_positions().insert(channel, ScrollPosition { message, offset });
}

pub fn restore<H: HistoryHost>(app: &mut H, channel: Id, cx: &mut Context<H>) {
    if app.selected_channel() != Some(channel) {
        return;
    }
    let Some(position) = app.scroll_positions().get(&channel).copied() else { return };
    let Some(entry) = app.history(channel) else { return };
    let row = entry.index_of(position.message).map(|i| i + 1);
    if let Some(item_ix) = row {
        app.message_list().scroll_to(ListOffset { item_ix, offset_in_item: px(position.offset as f32) });
        app.set_chat_at_bottom(false);
    } else if !entry.reached_start {
        request_around(app, channel, position.message, Some(position.offset), cx);
    }
}

pub fn jump_around<H: HistoryHost>(app: &mut H, channel: Id, id: Id, cx: &mut Context<H>) {
    request_around(app, channel, id, None, cx);
}

fn request_around<H: HistoryHost>(app: &mut H, channel: Id, id: Id, offset: Option<u32>, cx: &mut Context<H>) {
    let Some(e) = app.history(channel) else { return };
    if e.loading {
        return;
    }
    app.history_entry(channel).loading = true;
    let fut = app.history_backend().load_messages_at(channel, HistoryAt::Around(id), PAGE);
    cx.spawn(async move |this, cx| {
        let page = fut.await.unwrap_or_default();
        let _ = this.update(cx, |a, cx| {
            if a.history(channel).is_some() {
                a.history_entry(channel).loading = false;
            }
            if page.is_empty() || a.selected_channel() != Some(channel) {
                return;
            }
            let found = page.iter().position(|m| m.id == id);
            if offset.is_some() && (found.is_none() || !a.chat_at_bottom()) {
                return;
            }
            set_detached_page(a, channel, page);
            if let Some(ix) = found {
                if let Some(offset) = offset {
                    a.message_list().scroll_to(ListOffset { item_ix: ix + 1, offset_in_item: px(offset as f32) });
                } else {
                    a.message_list().scroll_to_reveal_item(ix + 1);
                    a.flash(id, cx);
                }
            }
            cx.notify();
        });
    })
    .detach();
}

fn set_detached_page<H: HistoryHost>(app: &mut H, channel: Id, page: Vec<Message>) {
    let rendered = (0..page.len()).map(|i| app.render_row(&page[i], i.checked_sub(1).map(|p| &page[p]))).collect();
    let mut e = app.take_history(channel).unwrap_or_default();
    e.loaded_once = true;
    e.reached_start = false;
    e.detached = true;
    e.msgs = page;
    e.rendered = rendered;
    let len = e.msgs.len();
    *app.history_entry(channel) = e;
    app.set_chat_at_bottom(false);
    app.clear_new_messages();
    app.message_list().reset(len + 1);
}

pub fn leave<H: HistoryHost>(app: &mut H, cx: &mut Context<H>) -> bool {
    let Some(ch) = app.selected_channel() else { return false };
    let Some(entry) = app.history(ch).filter(|entry| entry.detached) else { return false };
    if entry.loading {
        return true;
    }
    let entry = app.history_entry(ch);
    entry.loading = true;
    entry.jumping_present = Some(std::time::Instant::now());
    let fetch = app.history_backend().load_messages(ch, None, PAGE);
    cx.spawn(async move |this, cx| {
        let result = fetch.await;
        let _ = this.update(cx, |app, cx| {
            if !app.history(ch).is_some_and(|entry| entry.detached) {
                return;
            }
            let entry = app.history_entry(ch);
            entry.loading = false;
            entry.jumping_present = None;
            if app.selected_channel() != Some(ch) {
                return;
            }
            match result {
                Ok(page) => {
                    app.drop_history(ch);
                    app.insert_latest(ch, page, cx);
                    app.message_list().scroll_to_end();
                    app.set_chat_at_bottom(true);
                    app.clear_new_messages();
                    app.mark_selected_read(cx);
                }
                Err(_) => app.history_failed(cx),
            }
        });
    })
    .detach();
    cx.notify();
    true
}

pub fn on_scroll<H: HistoryHost>(app: &mut H, ev: &ListScrollEvent, cx: &mut Context<H>) {
    let Some(ch) = app.selected_channel() else { return };
    let Some(e) = app.history(ch) else { return };
    if !e.detached || e.loading || ev.visible_range.end < ev.count {
        return;
    }
    let Some(last) = e.msgs.last().map(|m| m.id) else { return };
    app.history_entry(ch).loading = true;
    let fut = app.history_backend().load_messages_at(ch, HistoryAt::After(last), PAGE);
    cx.spawn(async move |this, cx| {
        let result = fut.await;
        let _ = this.update(cx, |app, cx| match result {
            Ok(page) => append_newer(app, ch, page, cx),
            Err(_) => {
                if app.history(ch).is_some() {
                    app.history_entry(ch).loading = false;
                }
                if app.selected_channel() == Some(ch) {
                    app.history_failed(cx);
                }
            }
        });
    })
    .detach();
}

fn append_newer<H: HistoryHost>(app: &mut H, ch: Id, page: Vec<Message>, cx: &mut Context<H>) {
    let Some(mut e) = app.take_history(ch) else { return };
    e.loading = false;
    let caught_up = (page.len() as u32) < PAGE;
    let start = e.msgs.len();
    for m in page {
        if e.msgs.last().is_some_and(|l| l.id.0 >= m.id.0) {
            continue;
        }
        let r = app.render_row(&m, e.msgs.last());
        e.msgs.push(m);
        e.rendered.push(r);
    }
    if caught_up {
        e.detached = false;
    }
    let added = e.msgs.len() - start;
    *app.history_entry(ch) = e;
    if app.selected_channel() == Some(ch) && added > 0 {
        crate::rows::insert(app.message_list(), start + 1, added, cx);
    }
    cx.notify();
}

#[cfg(test)]
mod tests {
    use crate::history::ChannelMessages;

    #[test]
    fn detached_defaults_off() {
        assert!(!ChannelMessages::default().detached);
    }
}
