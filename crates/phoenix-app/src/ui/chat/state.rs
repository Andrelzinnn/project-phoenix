use phoenix_chat_ui::history::HistoryHost as _;
use std::path::PathBuf;

use gpui::{
    ClipboardItem, Context, ListScrollEvent, PathPromptOptions, Pixels,
    Point, SharedString, Window,
};

use crate::{
    app::PhoenixApp,
    backend::Upload,
    model::{Id, Message, Reaction},
};
pub use phoenix_backend::rest::messages::reaction_name;
pub use phoenix_chat_ui::actions::{ChatActionsHost, DetachChat};
pub use phoenix_chat_ui::uploads::ChatStateHost;
use gpui::Entity;
use gpui_component::input::TextareaState;
pub use phoenix_chat_ui::state::*;

impl PhoenixApp {
    pub fn chat_sync_style(&mut self) {
        let g = crate::theme::style_generation();
        if self.chat.style_gen == g {
            return;
        }
        self.chat.style_gen = g;
        super::clear_reply_previews();
        let ids: Vec<Id> = self.messages.keys().copied().collect();
        for ch in ids {
            let Some(mut entry) = self.messages.remove(&ch) else { continue };
            entry.rendered = (0..entry.msgs.len())
                .map(|i| self.render_msg(&entry.msgs[i], i.checked_sub(1).map(|p| &entry.msgs[p])))
                .collect();
            self.messages.insert(ch, entry);
        }
        self.lists.message_list.remeasure();
    }

    pub fn chat_on_select(&mut self, channel: Id, cx: &mut Context<Self>) {
        super::page_scroll::stop();
        self.messages.retain(|_, e| !e.detached);
        self.chat.edit = None;
        self.chat.menu = None;
        self.chat.confirm_delete = None;
        self.chat.confirm_pin = None;
        for f in std::mem::take(&mut self.chat.uploads) {
            f.release(cx);
            if let Some(k) = f.pre {
                self.backend.drop_preupload(k);
            }
        }
        self.chat.attach_menu = false;
        self.chat.new_messages = None;
        self.chat.at_bottom = true;
        self.backend.set_chat_at_bottom(true);
        self.chat.more_after = false;
        self.chat.reply_return = None;
        self.chat.emoji_target = None;
        self.chat.error = None;
        if self.chat.pins.as_ref().is_some_and(|p| p.channel != channel) {
            self.chat.pins = None;
        }
        self.parity.threads_open = false;
        if self.chat.unread_marker.is_some_and(|(c, _)| c != channel) {
            self.chat.unread_marker = None;
        }
        self.drop_thread_panel();
    }

    pub fn is_reading_channel(&self, channel: Id) -> bool {
        self.sel.channel == Some(channel)
            && self.window_focused
            && self.chat.at_bottom
            && !self.messages.get(&channel).is_some_and(|e| e.detached)
    }

    fn selected_has_unread(&self, channel: Id) -> bool {
        self.channels.get(&channel).is_some_and(|c| c.unread || c.mentions > 0)
            || self.chat.new_messages.is_some()
            || self.chat.unread_marker.is_some_and(|(c, _)| c == channel)
    }

    pub(crate) fn note_selected_unread(&mut self, channel: Id, author: Id, mention: bool) {
        let guild = if let Some(c) = self.channels.get_mut(&channel) {
            c.unread = true;
            if mention || (c.guild.is_none() && !self.nav.is_blocked(author)) {
                c.mentions += 1;
            }
            c.guild
        } else {
            return;
        };
        self.refresh_guild_mentions(guild);
        self.rebuild_sidebar();
    }

    pub fn set_window_focused(&mut self, focused: bool, cx: &mut Context<Self>) {
        let was = self.window_focused;
        if was == focused {
            return;
        }
        self.window_focused = focused;
        self.backend.set_activity(focused, self.voice.status == crate::voice::VoiceStatus::Connected);
        if !was
            && focused
            && let Some(ch) = self.sel.channel
            && self.is_reading_channel(ch)
            && self.selected_has_unread(ch)
        {
            self.mark_channel_read(cx);
        }
    }

    pub(crate) fn chat_set_at_bottom(&mut self, bottom: bool, cx: &mut Context<Self>) {
        if bottom == self.chat.at_bottom {
            return;
        }
        self.chat.at_bottom = bottom;
        let detached = self.sel.channel.and_then(|c| self.messages.get(&c)).is_some_and(|e| e.detached);
        self.backend.set_chat_at_bottom(bottom && !detached);
        if bottom && self.window_focused && !detached {
            if self.sel.channel.is_some_and(|ch| self.selected_has_unread(ch)) {
                self.mark_channel_read(cx);
            } else {
                self.chat.new_messages = None;
            }
        }
        cx.notify();
    }

    pub fn chat_on_scroll(&mut self, ev: &ListScrollEvent, cx: &mut Context<Self>) {
        if super::emoji_popout::close() {
            cx.notify();
        }
        let bottom = ev.visible_range.end >= ev.count || ev.is_following_tail;
        let loaded = self.sel.channel.and_then(|c| self.messages.get(&c)).map_or(0, |e| e.msgs.len());
        let more_after = keeps_more_after(self.chat.more_after, bottom, loaded);
        if more_after != self.chat.more_after {
            self.chat.more_after = more_after;
            cx.notify();
        }
        self.chat_set_at_bottom(bottom, cx);
    }

    pub fn chat_note_incoming(&mut self, channel: Id, msg_id: Id, own: bool, ts: i64, cx: &mut Context<Self>) {
        if own {
            self.lists.message_list.scroll_to_end();
            self.chat.at_bottom = true;
            self.backend.set_chat_at_bottom(true);
            self.chat.new_messages = None;
            if let Some((c, m)) = self.chat.unread_marker.take() {
                self.refresh_row(c, m, cx);
            }
            let guild = self.channels.get_mut(&channel).filter(|c| c.unread || c.mentions > 0).map(|c| {
                c.unread = false;
                c.mentions = 0;
                c.guild
            });
            if let Some(guild) = guild {
                self.refresh_guild_mentions(guild);
                self.rebuild_sidebar();
            }
        } else if !self.is_reading_channel(channel) || self.chat.new_messages.is_some() {
            if self.chat.unread_marker.is_none_or(|(c, _)| c != channel) {
                self.chat.unread_marker = Some((channel, msg_id));
                self.refresh_row(channel, msg_id, cx);
            }
            let e = self.chat.new_messages.get_or_insert(NewMessages { count: 0, since: ts, estimated: false });
            e.count += 1;
        }
    }

    pub fn mark_channel_read(&mut self, cx: &mut Context<Self>) {
        self.chat.new_messages = None;
        if let Some((c, m)) = self.chat.unread_marker.take() {
            self.refresh_row(c, m, cx);
        }
        if let Some(ch) = self.sel.channel {
            let guild = self.channels.get_mut(&ch).map(|c| {
                c.unread = false;
                c.mentions = 0;
                c.guild
            });
            if let Some(guild) = guild {
                self.refresh_guild_mentions(guild);
            }
            self.rebuild_sidebar();
            self.backend.mark_channel_read(ch).detach_ok_chat();
        }
        cx.notify();
    }

    pub fn open_emoji_picker(&mut self, target: EmojiTarget, cx: &mut Context<Self>) {
        self.chat.menu = None;
        self.chat.emoji_target = Some(target);
        cx.notify();
    }

    pub fn emoji_picked(&mut self, emoji: SharedString, emoji_id: Option<Id>, window: &mut Window, cx: &mut Context<Self>) {
        match self.chat.emoji_target.take() {
            Some(EmojiTarget::Reaction { channel, msg }) => self.react_with(channel, msg, emoji, emoji_id, cx),
            Some(EmojiTarget::Edit) if self.chat.edit.is_some() => {
                if let Some(e) = self.chat.edit.as_ref().map(|e| e.input.clone()) {
                    e.update(cx, |s, cx| {
                        s.insert(emoji.to_string(), window, cx);
                        s.focus(window, cx);
                    });
                }
            }
            Some(EmojiTarget::Composer | EmojiTarget::Edit) | None => {
                self.composer.update(cx, |s, cx| {
                    s.insert(emoji.to_string(), window, cx);
                    s.focus(window, cx);
                });
            }
        }
        cx.notify();
    }

    pub fn request_delete(&mut self, channel: Id, id: Id, skip_confirm: bool, cx: &mut Context<Self>) {
        self.chat.menu = None;
        if self.find_msg(channel, id).is_some_and(super::pending::is_local) {
            self.discard_local(channel, id, cx);
            return;
        }
        if skip_confirm {
            self.backend.delete_message(channel, id).detach_ok_chat();
            crate::ui::a11y::announce(crate::t!("a11y.message_deleted"), false);
        } else {
            self.chat.confirm_delete = Some((channel, id));
        }
        cx.notify();
    }

    pub fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        if let Some((channel, id)) = self.chat.confirm_delete.take() {
            self.backend.delete_message(channel, id).detach_ok_chat();
            crate::ui::a11y::announce(crate::t!("a11y.message_deleted"), false);
        }
        cx.notify();
    }

    pub fn open_message_menu(&mut self, channel: Id, msg: Id, pos: Point<Pixels>, cx: &mut Context<Self>) {
        self.chat.menu = Some(MenuState { channel, msg, pos });
        super::panels::arm_menu_media();
        cx.notify();
    }

    pub fn copy_message_text(&mut self, channel: Id, id: Id, cx: &mut Context<Self>) {
        if let Some(m) = self.find_msg(channel, id) {
            cx.write_to_clipboard(ClipboardItem::new_string(m.content.to_string()));
        }
    }

    pub fn copy_message_link(&mut self, channel: Id, id: Id, cx: &mut Context<Self>) {
        let url = phoenix_backend::rest::messages::message_link(self.channels.get(&channel).and_then(|c| c.guild).map(|g| g.0), channel.0, id.0);
        cx.write_to_clipboard(ClipboardItem::new_string(url));
    }

    pub fn mark_unread_by_id(&mut self, channel: Id, id: Id, cx: &mut Context<Self>) {
        if self.find_msg(channel, id).is_some() {
            self.mark_unread_from(channel, id, cx);
            return;
        }
        if let Some(c) = self.channels.get_mut(&channel) {
            c.unread = true;
        }
        self.backend.mark_unread(channel, Id(id.0.saturating_sub(1))).detach_ok_chat();
        self.rebuild_sidebar();
        cx.notify();
    }

    pub fn mark_unread_from(&mut self, channel: Id, id: Id, cx: &mut Context<Self>) {
        let Some(entry) = self.messages.get(&channel) else { return };
        let Some(ix) = entry.msgs.iter().position(|m| m.id == id) else { return };
        let last_read = ix.checked_sub(1).map(|p| entry.msgs[p].id).unwrap_or(Id(id.0.saturating_sub(1)));
        let old = self.chat.unread_marker.replace((channel, id));
        if let Some((c, m)) = old {
            self.refresh_row(c, m, cx);
        }
        self.refresh_row(channel, id, cx);
        if let Some(c) = self.channels.get_mut(&channel) {
            c.unread = true;
        }
        self.backend.mark_unread(channel, last_read).detach_ok_chat();
        self.rebuild_sidebar();
        cx.notify();
    }

    pub fn prompt_attach(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(crate::t!("chat.upload")),
        });
        cx.spawn(async move |this, cx| match rx.await {
            Ok(Ok(Some(paths))) => {
                let _ = this.update(cx, |this, cx| this.add_paths(paths, cx));
            }
            Ok(Ok(None)) | Err(_) => {}
            Ok(Err(e)) => {
                tracing::warn!("file chooser failed: {e:#}");
                let _ = this.update(cx, |this, cx| {
                    this.chat.error = Some(crate::t!("chat.picker_failed", e = format!("{e:#}")));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn upload_text_as_file(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().to_string();
        if text.trim().is_empty() {
            return;
        }
        if self.push_upload("message.txt".into(), text.into_bytes()) {
            self.composer.update(cx, |s, cx| s.set_value("", window, cx));
        }
        cx.notify();
    }

    pub(crate) fn take_composer_reply(&mut self) -> Option<(Id, bool)> {
        let id = self.composing.replying_to.take()?;
        let mention = self.chat.reply_mention;
        self.chat.reply_mention = true;
        Some((id, mention))
    }
}

impl ChatStateHost for PhoenixApp {
    fn cs_discard_local(&mut self, channel: Id, id: Id, cx: &mut Context<Self>) {
        self.discard_local(channel, id, cx);
    }
}

impl ChatActionsHost for PhoenixApp {
    fn take_replying_to(&mut self) -> Option<Id> {
        self.composing.replying_to.take()
    }
    fn can_edit(&self, m: &Message) -> bool {
        m.author == self.me.id
            && !super::pending::is_local(m)
            && phoenix_backend::rest::messages::editable_type(m.type_id)
            && m.flags & phoenix_voice::audio::voice_message::FLAG_IS_VOICE_MESSAGE == 0
            && m.forward.is_none()
            && crate::commands::store::get(m.id).is_none_or(|p| p.poll.is_none())
    }
    fn is_local(m: &Message) -> bool {
        super::pending::is_local(m)
    }
    fn ca_replace_message(&mut self, m: Message, cx: &mut Context<Self>) {
        self.replace_message(m, cx);
    }
    fn ca_append_message(&mut self, m: Message, cx: &mut Context<Self>) {
        self.append_message(m, cx);
    }
    fn ca_insert_history(&mut self, ch: Id, page: Vec<Message>, older: bool, cx: &mut Context<Self>) {
        self.insert_history(ch, page, older, cx);
    }
    fn ca_send_optimistic(&mut self, ch: Id, text: String, reply: Option<(Id, bool)>, files: Vec<Upload>, upload: Option<u64>, cx: &mut Context<Self>) -> u64 {
        self.send_optimistic(ch, text, reply, files, upload, cx)
    }
    fn ca_send_scheduled(&mut self, ch: Id, at: i64, msg: phoenix_api::rest::CreateMessage, cx: &mut Context<Self>) {
        self.send_scheduled(ch, at, msg, cx);
    }
    fn ca_leave_detached(&mut self, cx: &mut Context<Self>) -> bool {
        self.leave_detached(cx)
    }
    fn ca_select_channel(&mut self, ch: Id, cx: &mut Context<Self>) {
        PhoenixApp::select_channel(self, ch, cx);
    }
    fn ca_open_channel_chat(&mut self, ch: Id, cx: &mut Context<Self>) {
        self.open_channel_chat(ch, cx);
    }
    fn ca_jump_around(&mut self, channel: Id, id: Id, cx: &mut Context<Self>) {
        self.jump_around(channel, id, cx);
    }
    fn ca_burst_write(&mut self, channel: Id, msg: Id, r: &Reaction, cx: &mut Context<Self>) {
        let e = crate::actions::exec::emoji(r);
        PhoenixApp::blocked_write(self, crate::actions::guard::GuardedWrite::burst_reaction(channel.0, msg.0, &e, !r.me_burst), cx);
    }
    fn ca_burst_upsell(cx: &mut Context<Self>) {
        crate::ui::modals::burst_upsell::open(cx);
    }
    fn ca_sync_area(&mut self, input: &Entity<TextareaState>, cx: &mut Context<Self>) {
        super::rich_input::sync_area(self, input, cx);
    }
    fn ca_autocomplete_refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::ui::autocomplete::refresh(self, window, cx);
    }
    fn ca_autocomplete_dismiss(cx: &mut gpui::App) {
        crate::ui::autocomplete::dismiss(cx);
    }
    fn ca_close_edit_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::ui::pickers::open_tab(cx).is_some_and(|(_, t)| t == crate::ui::pickers::EmojiTarget::Edit) {
            crate::ui::pickers::close(self, window, cx);
        }
    }
    fn ca_close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::ui::search::results_shown(cx) {
            crate::ui::search::close(self, window, cx);
        }
    }
    fn ca_focus_thread_form(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(form) = self.active_thread_form() else { return false };
        form.starter.update(cx, |s, cx| s.focus(window, cx));
        true
    }
    fn ca_voice_enter(&mut self, cx: &mut Context<Self>) -> bool {
        super::voice_message::on_enter(self, cx)
    }
    fn ca_slash_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        super::slash::submit(self, window, cx)
    }
    fn ca_send_held(&self, ch: Id) -> bool {
        super::composer::send_held(self, ch)
    }
    fn ca_delete_now(&mut self, ch: Id, id: Id, cx: &mut Context<Self>) {
        self.request_delete(ch, id, true, cx)
    }
    fn ca_emphasize_cooldown() {
        super::composer::emphasize_cooldown();
    }
    fn ca_hero_channel(&self) -> Option<Id> {
        super::announce::channel(self)
    }
    fn ca_drop_allowed(&self, ch: Id, thread: bool, paths: &[PathBuf], cx: &mut Context<Self>) -> bool {
        let zone = if thread { super::file_drop::Zone::Thread } else { super::file_drop::Zone::Chat };
        if !super::file_drop::accepts(self, ch) || super::file_drop::hidden_by_layers(self, zone, cx) {
            return false;
        }
        if !super::file_drop::all_files(paths) {
            super::file_drop::invalid_type_modal();
            cx.notify();
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[gpui::test]
    fn upload_end_to_end_on_the_mock(cx: &mut gpui::TestAppContext) {
        use crate::{backend::Backend, mock::MockBackend};
        let backend = Arc::new(MockBackend::synchronous());
        let ready = futures::executor::block_on(backend.login(crate::backend::Credentials::Token("x".into()))).unwrap();
        cx.update(gpui_component::init);
        let window = cx.add_window(|w, cx| PhoenixApp::new(backend.clone(), w, cx));
        let (ch, png_len) = window
            .update(cx, |app, _, cx| {
                app.apply_ready(ready, cx);
                let g = app.guilds[0].id;
                app.select_guild(Some(g), cx);
                let ch = app.guild_channels[&g]
                    .iter()
                    .copied()
                    .find(|c| app.channels[c].kind == crate::model::ChannelKind::Text)
                    .unwrap();
                app.select_channel(ch, cx);
                assert_eq!(app.upload_limit(), 20 << 20);
                assert!(!app.push_upload("empty.txt".into(), vec![]));
                assert!(!app.push_upload("big.bin".into(), vec![0; (20 << 20) + 1]));
                assert!(app.chat.error.as_ref().is_some_and(|e| e.contains("big.bin")));
                let png = {
                    let mut out = std::io::Cursor::new(Vec::new());
                    image::RgbaImage::new(2, 2).write_to(&mut out, image::ImageFormat::Png).unwrap();
                    out.into_inner()
                };
                let item = ClipboardItem { entries: vec![gpui::ClipboardEntry::Image(gpui::Image::from_bytes(gpui::ImageFormat::Png, png.clone()))] };
                assert!(app.paste_clipboard(&item, cx));
                assert!(!app.paste_clipboard(&ClipboardItem::new_string("just text".into()), cx));
                assert!(app.push_upload("notes.txt".into(), b"hello".to_vec()));
                assert_eq!(app.chat.uploads.len(), 2);
                assert_eq!(app.chat.uploads[0].name.as_ref(), "image.png");
                app.chat.uploads[0].spoiler = true;
                app.chat.uploads[1].description = "my notes".into();
                (ch, png.len())
            })
            .unwrap();
        window.update(cx, |app, _, cx| app.start_upload_previews(cx)).unwrap();
        cx.run_until_parked();
        window
            .update(cx, |app, _, _| {
                let (img, txt) = (&app.chat.uploads[0], &app.chat.uploads[1]);
                assert_eq!(img.kind, super::super::upload_preview::Kind::Image);
                assert_eq!(img.source, Some((2, 2)));
                assert!(img.thumb.is_some() && img.blurred.is_some());
                assert_eq!(txt.kind, super::super::upload_preview::Kind::Icon("document"));
                assert!(txt.thumb.is_none());
                assert_eq!(txt.decode.get(), PreviewState::Done);
            })
            .unwrap();
        window
            .update(cx, |app, w, cx| {
                assert!(app.chat_submit(w, cx));
                assert!(app.chat.uploads.is_empty(), "the tray empties on send");
                assert_eq!(app.chat.sending.len(), 1);
                assert_eq!(app.chat.sending[0].size, png_len as u64 + 5);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |app, _, _| {
                assert!(app.chat.sending.is_empty(), "the progress card goes away");
                let last = app.messages[&ch].msgs.last().unwrap();
                let names: Vec<&str> = last.attachments.iter().map(|a| a.filename.as_ref()).collect();
                assert_eq!(names, ["image.png", "notes.txt"]);
                assert!(last.attachments[0].is_image);
            })
            .unwrap();
        let sent = backend.sent_uploads();
        assert_eq!(sent.len(), 1);
        let f = &sent[0];
        assert_eq!((f[0].filename.as_str(), f[0].spoiler), ("image.png", true), "no SPOILER_ prefix: the client sends is_spoiler");
        assert_eq!((f[1].filename.as_str(), f[1].description.as_deref()), ("notes.txt", Some("my notes")));
        assert_eq!(f[1].bytes, b"hello");
    }

    #[gpui::test]
    fn dropping_files_on_the_thread_panel_fills_its_own_tray(cx: &mut gpui::TestAppContext) {
        use crate::{backend::Backend, mock::MockBackend};
        let backend = Arc::new(MockBackend::synchronous());
        let ready = futures::executor::block_on(backend.login(crate::backend::Credentials::Token("x".into()))).unwrap();
        cx.update(gpui_component::init);
        let window = cx.add_window(|w, cx| PhoenixApp::new(backend.clone(), w, cx));
        let dir = std::env::temp_dir().join(format!("phx-thread-drop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("notes.txt");
        std::fs::write(&file, b"hello").unwrap();
        window
            .update(cx, |app, w, cx| {
                app.apply_ready(ready, cx);
                let g = app.guilds[0].id;
                app.select_guild(Some(g), cx);
                let ch = app.guild_channels[&g].iter().copied().find(|c| app.channels[c].kind == crate::model::ChannelKind::Text).unwrap();
                let thread = app.guild_channels[&g].iter().copied().find(|c| *c != ch && app.channels[c].kind != crate::model::ChannelKind::Category).unwrap();
                app.select_channel(ch, cx);
                app.open_thread(crate::model::ThreadRef { id: thread, name: "fil".into(), message_count: 0 }, w, cx);
                app.drop_in_thread(thread, vec![dir.clone()], false, w, cx);
                assert!(crate::actions::with_modal(|m| m.is_some()), "a folder opens the upload error modal");
                crate::actions::close_modal();
                app.drop_in_thread(thread, vec![file.clone()], false, w, cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |app, w, cx| {
                assert_eq!(app.tray(Tray::Thread).len(), 1);
                assert!(app.chat.uploads.is_empty(), "the chat tray is untouched");
                app.send_in_thread(w, cx);
                assert!(app.tray(Tray::Thread).is_empty(), "the thread tray empties on send");
                assert_eq!(app.chat.sending.len(), 1);
            })
            .unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[gpui::test]
    fn background_messages_stay_unread_without_ack_and_ack_on_focus_at_bottom(cx: &mut gpui::TestAppContext) {
        use crate::{backend::Backend, mock::MockBackend};
        let backend = Arc::new(MockBackend::synchronous());
        let ready = futures::executor::block_on(backend.login(crate::backend::Credentials::Token("x".into()))).unwrap();
        cx.update(gpui_component::init);
        let window = cx.add_window(|w, cx| PhoenixApp::new(backend.clone(), w, cx));
        let ch = window
            .update(cx, |app, _, cx| {
                app.apply_ready(ready, cx);
                let g = app.guilds[0].id;
                app.select_guild(Some(g), cx);
                let ch = app.guild_channels[&g]
                    .iter()
                    .copied()
                    .find(|c| app.channels[c].kind == crate::model::ChannelKind::Text)
                    .unwrap();
                app.select_channel(ch, cx);
                ch
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |app, _, cx| {
                app.window_focused = true;
                app.set_window_focused(false, cx);
                assert!(app.chat.at_bottom);
                let me = app.me.id;
                let other = Id(me.0 + 99);
                let base_id = app.messages[&ch].msgs.last().map_or(1000, |m| m.id.0);
                let m1 = Message {
                    id: Id(base_id + 1),
                    channel: ch,
                    author: other,
                    content: format!("ping <@{}>", me.0).into(),
                    timestamp: 1000,
                    ..Default::default()
                };
                let m2 = Message {
                    id: Id(base_id + 2),
                    channel: ch,
                    author: other,
                    content: "second".into(),
                    timestamp: 1001,
                    ..Default::default()
                };
                app.append_message(m1.clone(), cx);
                app.append_message(m2, cx);
                assert!(backend.acked_channels().is_empty());
                assert!(app.channels[&ch].unread);
                assert_eq!(app.channels[&ch].mentions, 1);
                assert_eq!(app.chat.unread_marker, Some((ch, m1.id)));
                assert_eq!(app.chat.new_messages.map(|n| n.count), Some(2));

                app.set_window_focused(true, cx);
                assert_eq!(backend.acked_channels(), vec![ch]);
                assert!(!app.channels[&ch].unread);
                assert_eq!(app.channels[&ch].mentions, 0);
                assert!(app.chat.unread_marker.is_none());
                assert!(app.chat.new_messages.is_none());
            })
            .unwrap();
    }

    #[gpui::test]
    fn returning_to_foreground_while_scrolled_up_keeps_unread_until_read(cx: &mut gpui::TestAppContext) {
        use crate::{backend::Backend, mock::MockBackend};
        let backend = Arc::new(MockBackend::synchronous());
        let ready = futures::executor::block_on(backend.login(crate::backend::Credentials::Token("x".into()))).unwrap();
        cx.update(gpui_component::init);
        let window = cx.add_window(|w, cx| PhoenixApp::new(backend.clone(), w, cx));
        let ch = window
            .update(cx, |app, _, cx| {
                app.apply_ready(ready, cx);
                let g = app.guilds[0].id;
                app.select_guild(Some(g), cx);
                let ch = app.guild_channels[&g]
                    .iter()
                    .copied()
                    .find(|c| app.channels[c].kind == crate::model::ChannelKind::Text)
                    .unwrap();
                app.select_channel(ch, cx);
                ch
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |app, _, cx| {
                app.window_focused = true;
                app.chat_set_at_bottom(false, cx);
                app.set_window_focused(false, cx);
                let me = app.me.id;
                let other = Id(me.0 + 99);
                let base_id = app.messages[&ch].msgs.last().map_or(1000, |m| m.id.0);
                let m1 = Message {
                    id: Id(base_id + 1),
                    channel: ch,
                    author: other,
                    content: "while away".into(),
                    timestamp: 2000,
                    ..Default::default()
                };
                app.append_message(m1.clone(), cx);
                assert!(backend.acked_channels().is_empty());
                assert!(app.channels[&ch].unread);
                assert_eq!(app.chat.unread_marker, Some((ch, m1.id)));
                assert_eq!(app.chat.new_messages.map(|n| n.count), Some(1));

                app.set_window_focused(true, cx);
                assert!(backend.acked_channels().is_empty());
                assert!(app.channels[&ch].unread);
                assert_eq!(app.chat.unread_marker, Some((ch, m1.id)));
                assert_eq!(app.chat.new_messages.map(|n| n.count), Some(1));

                app.chat_set_at_bottom(true, cx);
                assert_eq!(backend.acked_channels(), vec![ch]);
                assert!(!app.channels[&ch].unread);
                assert!(app.chat.unread_marker.is_none());
                assert!(app.chat.new_messages.is_none());
            })
            .unwrap();
    }
}
