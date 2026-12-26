use std::{path::PathBuf, sync::Arc, time::Instant};

use gpui::{App, AppContext, Context, Entity, ListState, SharedString, Window};
use gpui_component::input::{InputEvent, InputState, TextareaState};
use phoenix_backend::backend::{Backend as _, BoxFuture, Upload};
use phoenix_model::{ChannelKind, Id, Message, Reaction, ThreadRef};

use crate::state::{EditState, FLASH_HOLD, JUMP_MAX_PAGES, PinsState, Sending, ThreadPanel, Tray, apply_reaction, check_direct, read_paths, to_upload};
use crate::uploads::ChatStateHost;

pub trait DetachChat {
    fn detach_ok_chat(self);
}

impl<T: Send + 'static> DetachChat for BoxFuture<T> {
    fn detach_ok_chat(self) {
        std::thread::spawn(move || {
            let _ = futures::executor::block_on(self);
        });
    }
}

pub trait ChatActionsHost: ChatStateHost {
    fn message_list(&self) -> &ListState {
        &self.sidebar_lists().message_list
    }
    fn take_replying_to(&mut self) -> Option<Id>;
    fn can_edit(&self, m: &Message) -> bool;
    fn is_local(m: &Message) -> bool;

    fn ca_replace_message(&mut self, m: Message, cx: &mut Context<Self>);
    fn ca_append_message(&mut self, m: Message, cx: &mut Context<Self>);
    fn ca_insert_history(&mut self, ch: Id, page: Vec<Message>, older: bool, cx: &mut Context<Self>);
    fn ca_send_optimistic(&mut self, ch: Id, text: String, reply: Option<(Id, bool)>, files: Vec<Upload>, upload: Option<u64>, cx: &mut Context<Self>) -> u64;
    fn ca_send_scheduled(&mut self, ch: Id, at: i64, msg: phoenix_api::rest::CreateMessage, cx: &mut Context<Self>);
    fn ca_leave_detached(&mut self, cx: &mut Context<Self>) -> bool;
    fn ca_select_channel(&mut self, ch: Id, cx: &mut Context<Self>);
    fn ca_open_channel_chat(&mut self, ch: Id, cx: &mut Context<Self>);
    fn ca_burst_write(&mut self, channel: Id, msg: Id, r: &Reaction, cx: &mut Context<Self>);
    fn ca_burst_upsell(cx: &mut Context<Self>);
    fn ca_sync_area(&mut self, input: &Entity<TextareaState>, cx: &mut Context<Self>);
    fn ca_autocomplete_refresh(&mut self, window: &mut Window, cx: &mut Context<Self>);
    fn ca_autocomplete_dismiss(cx: &mut App);
    fn ca_close_edit_picker(&mut self, window: &mut Window, cx: &mut Context<Self>);
    fn ca_close_search(&mut self, window: &mut Window, cx: &mut Context<Self>);
    fn ca_focus_thread_form(&self, window: &mut Window, cx: &mut Context<Self>) -> bool;
    fn ca_voice_enter(&mut self, cx: &mut Context<Self>) -> bool;
    fn ca_slash_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool;
    fn ca_send_held(&self, ch: Id) -> bool;
    fn ca_delete_now(&mut self, ch: Id, id: Id, cx: &mut Context<Self>);
    fn ca_emphasize_cooldown();
    fn ca_hero_channel(&self) -> Option<Id>;
    fn ca_drop_allowed(&self, ch: Id, thread: bool, paths: &[PathBuf], cx: &mut Context<Self>) -> bool;

    fn find_msg(&self, channel: Id, id: Id) -> Option<&Message> {
        self.messages().get(&channel)?.msgs.iter().find(|m| m.id == id)
    }

    fn refresh_row(&mut self, channel: Id, id: Id, cx: &mut Context<Self>) {
        if self.selected_channel() == Some(channel)
            && let Some(ix) = self.messages().get(&channel).and_then(|e| e.msgs.iter().position(|m| m.id == id))
        {
            crate::rows::defer_remeasure(self.message_list(), ix + 1..ix + 2, cx);
        }
    }

    fn jump_to_present(&mut self, cx: &mut Context<Self>) {
        self.chat_mut().reply_return = None;
        if self.ca_leave_detached(cx) {
            return;
        }
        self.message_list().scroll_to_end();
        let chat = self.chat_mut();
        chat.at_bottom = true;
        chat.more_after = false;
        chat.new_messages = None;
        cx.notify();
    }

    fn jump_to_first_unread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((channel, id)) = self.chat().unread_marker.filter(|(c, _)| Some(*c) == self.selected_channel()) else {
            self.jump_to_present(cx);
            return;
        };
        match self.messages().get(&channel).and_then(|e| e.msgs.iter().position(|m| m.id == id)) {
            Some(ix) => {
                let list = self.message_list();
                let view = list.viewport_bounds();
                match list.bounds_for_item(ix + 1).filter(|_| view.size.height > gpui::px(0.)) {
                    Some(node) => {
                        let rel = f32::from(node.top() - view.top());
                        let by = crate::page_scroll::middle_offset(rel, f32::from(node.size.height), f32::from(view.size.height), f32::from(phoenix_theme::z(1.)));
                        let reduced = phoenix_base::prefs::reduced_motion();
                        crate::page_scroll::animate_by(list, f64::from(by), cx.entity_id(), window, reduced);
                    }
                    None => list.scroll_to_reveal_item(ix + 1),
                }
                cx.notify();
            }
            None => ChatActionsHost::jump_to_message(self, channel, id, cx),
        }
    }

    fn start_edit(&mut self, id: Id, window: &mut Window, cx: &mut Context<Self>) {
        let Some(channel) = self.selected_channel() else { return };
        let Some(m) = self.find_msg(channel, id) else { return };
        if !self.can_edit(m) {
            return;
        }
        let content = m.content.clone();
        let max_rows = ((f32::from(window.viewport_size().height) * 0.5 / 22.).floor() as usize).max(2);
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, max_rows).submit_on_enter(true));
        input.update(cx, |s, cx| {
            crate::rich_input::set_value_at_end(s, content.to_string(), window, cx);
            s.focus(window, cx);
        });
        self.ca_sync_area(&input, cx);
        let sub = cx.subscribe_in(&input, window, |this, input, ev: &InputEvent, window, cx| match ev {
            InputEvent::PressEnter { shift: false, .. } => this.save_edit(window, cx),
            InputEvent::Change => {
                this.ca_sync_area(input, cx);
                this.ca_autocomplete_refresh(window, cx);
            }
            _ => {}
        });
        Self::ca_autocomplete_dismiss(cx);
        self.chat_mut().menu = None;
        self.chat_mut().edit = Some(EditState { id, channel, input, _sub: sub });
        if let Some(ix) = self.messages().get(&channel).and_then(|e| e.msgs.iter().position(|m| m.id == id)) {
            crate::rows::defer_remeasure(self.message_list(), ix + 1..ix + 2, cx);
        }
        cx.notify();
    }

    fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = self.chat_mut().edit.take() {
            self.refresh_row(e.channel, e.id, cx);
        }
        Self::ca_autocomplete_dismiss(cx);
        self.ca_close_edit_picker(window, cx);
        self.composer().update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn save_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.chat().edit.as_ref() else { return };
        let (id, channel) = (e.id, e.channel);
        let text = crate::rich_input::peek_plain(e.input.read(cx).value().trim());
        let text = if self.synced().flag("emoticons") { phoenix_text::emoticons::convert(&text) } else { text };
        let bare = self.find_msg(channel, id).is_none_or(|m| m.attachments.is_empty());
        if text.is_empty() && bare {
            self.chat_mut().edit = None;
            self.chat_mut().confirm_delete = Some((channel, id));
            cx.notify();
            return;
        }
        let unchanged = self.find_msg(channel, id).is_some_and(|m| m.content.as_ref() == text);
        if !unchanged {
            self.apply_edit(channel, id, text, cx);
        }
        self.cancel_edit(window, cx);
    }

    fn run_text_command(&mut self, ch: Id, cmd: crate::text_commands::TextCommand, cx: &mut Context<Self>) -> bool {
        use crate::text_commands::{TextCommand, replace};
        match cmd {
            TextCommand::React(name) => {
                let Some(last) = self.messages().get(&ch).and_then(|e| e.msgs.last()).filter(|m| !Self::is_local(m)).map(|m| m.id) else { return false };
                let Some((emoji, id)) = self.ca_emoji_by_name(&name) else { return false };
                self.react_with(ch, last, emoji, id, cx);
                true
            }
            TextCommand::Replace { from, to, all } => {
                let Some(m) = self.messages().get(&ch).and_then(|e| e.msgs.iter().rev().find(|m| self.can_edit(m))) else { return true };
                let text = replace(&m.content, &from, &to, all);
                let (id, bare, changed) = (m.id, m.attachments.is_empty(), text != m.content.as_ref());
                if text.trim().is_empty() && bare {
                    self.ca_delete_now(ch, id, cx);
                } else if changed {
                    self.apply_edit(ch, id, text, cx);
                }
                true
            }
        }
    }

    fn ca_emoji_by_name(&self, name: &str) -> Option<(SharedString, Option<Id>)> {
        let mut guilds: Vec<Id> = self.guilds().iter().map(|g| g.id).collect();
        if let Some(sel) = self.selected_guild() {
            guilds.sort_by_key(|g| *g != sel);
        }
        if let Some(e) = guilds.into_iter().flat_map(|g| self.backend().guild_emojis(g)).find(|e| e.available && e.name.as_ref() == name) {
            return Some((e.token().into(), Some(e.id)));
        }
        phoenix_text::emoji_table::by_shortcode(name).map(|ix| (phoenix_text::emoji_table::glyph(ix).into(), None))
    }

    fn apply_edit(&mut self, channel: Id, id: Id, text: String, cx: &mut Context<Self>) {
        let original = self.find_msg(channel, id).cloned();
        if let Some(mut m) = original.clone() {
            m.content = text.clone().into();
            m.edited = true;
            m.edited_at = chrono::Utc::now().timestamp();
            self.ca_replace_message(m, cx);
        }
        let fut = self.backend().edit_message(channel, id, text);
        cx.spawn(async move |this, cx| {
            let res = fut.await;
            let _ = this.update(cx, |this, cx| match res {
                Ok(m) => this.ca_replace_message(m, cx),
                Err(e) => {
                    if let Some(m) = original {
                        this.ca_replace_message(m, cx);
                    }
                    this.chat_mut().error = Some(e.0.into());
                }
            });
        })
        .detach();
    }

    fn toggle_reaction(&mut self, channel: Id, msg: Id, r: &Reaction, cx: &mut Context<Self>) {
        self.set_reaction_local(channel, msg, r.emoji.clone(), r.emoji_id, !r.me, cx);
    }

    fn toggle_burst_reaction(&mut self, channel: Id, msg: Id, r: &Reaction, cx: &mut Context<Self>) {
        if !self.backend().has_premium() {
            Self::ca_burst_upsell(cx);
            return;
        }
        self.ca_burst_write(channel, msg, r, cx);
    }

    fn react_with(&mut self, channel: Id, msg: Id, emoji: SharedString, emoji_id: Option<Id>, cx: &mut Context<Self>) {
        self.set_reaction_local(channel, msg, emoji, emoji_id, true, cx);
    }

    fn set_reaction_local(&mut self, channel: Id, msg: Id, emoji: SharedString, emoji_id: Option<Id>, add: bool, cx: &mut Context<Self>) {
        let Some(mut m) = self.find_msg(channel, msg).cloned() else { return };
        if Self::is_local(&m) {
            return;
        }
        if !apply_reaction(&mut m, &emoji, emoji_id, add) {
            return;
        }
        self.ca_replace_message(m, cx);
        let spoken = phoenix_backend::rest::messages::reaction_name(&emoji);
        let r = Reaction { emoji, count: 0, me: add, emoji_id, ..Default::default() };
        let fut = self.backend().set_reaction(channel, msg, r, add);
        cx.spawn(async move |this, cx| {
            let res = fut.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Err(e) => this.chat_mut().error = Some(e.0.into()),
                    Ok(_) if add => phoenix_ui_kit::a11y::announce(phoenix_i18n::t!("a11y.reaction_added", name = spoken), false),
                    Ok(_) => phoenix_ui_kit::a11y::announce(phoenix_i18n::t!("a11y.reaction_removed", name = spoken), false),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn request_pin(&mut self, channel: Id, id: Id, skip_confirm: bool, cx: &mut Context<Self>) {
        self.chat_mut().menu = None;
        if skip_confirm {
            self.toggle_pin(channel, id, cx);
        } else if let Some(m) = self.find_msg(channel, id).cloned() {
            self.chat_mut().confirm_pin = Some((channel, m));
        }
        cx.notify();
    }

    fn request_pin_message(&mut self, channel: Id, m: Message, skip_confirm: bool, cx: &mut Context<Self>) {
        self.chat_mut().menu = None;
        if !skip_confirm {
            self.chat_mut().confirm_pin = Some((channel, m));
        } else if m.pinned {
            self.unpin_from_popout(channel, m.id, cx);
        } else {
            self.set_pinned_by_id(channel, m.id, true, cx);
        }
        cx.notify();
    }

    fn request_suppress_embeds(&mut self, channel: Id, id: Id, skip_confirm: bool, cx: &mut Context<Self>) {
        if skip_confirm {
            self.suppress_embeds(channel, id, cx);
        } else {
            self.chat_mut().confirm_suppress = Some((channel, id));
        }
        cx.notify();
    }

    fn suppress_embeds(&mut self, channel: Id, id: Id, cx: &mut Context<Self>) {
        let Some(original) = self.find_msg(channel, id).cloned() else { return };
        let flags = original.flags | phoenix_model::SUPPRESS_EMBEDS;
        let mut m = original.clone();
        m.flags = flags;
        m.embeds.clear();
        self.ca_replace_message(m, cx);
        let fut = self.backend().set_message_flags(channel, id, flags);
        cx.spawn(async move |this, cx| {
            let res = fut.await;
            let _ = this.update(cx, |this, cx| match res {
                Ok(m) => this.ca_replace_message(m, cx),
                Err(e) => {
                    this.ca_replace_message(original, cx);
                    this.chat_mut().error = Some(e.0.into());
                }
            });
        })
        .detach();
    }

    fn confirm_suppress(&mut self, cx: &mut Context<Self>) {
        if let Some((channel, id)) = self.chat_mut().confirm_suppress.take() {
            self.suppress_embeds(channel, id, cx);
        }
        cx.notify();
    }

    fn confirm_pin(&mut self, cx: &mut Context<Self>) {
        if let Some((channel, m)) = self.chat_mut().confirm_pin.take() {
            if m.pinned {
                self.unpin_from_popout(channel, m.id, cx);
            } else {
                self.set_pinned_by_id(channel, m.id, true, cx);
            }
        }
        cx.notify();
    }

    fn toggle_pin(&mut self, channel: Id, id: Id, cx: &mut Context<Self>) {
        let Some(mut m) = self.find_msg(channel, id).cloned() else { return };
        m.pinned = !m.pinned;
        let pinned = m.pinned;
        if let Some(p) = self.chat_mut().pins.as_mut().filter(|p| p.channel == channel) {
            p.msgs.retain(|x| x.id != id);
            if pinned {
                p.msgs.insert(0, m.clone());
            }
        }
        self.ca_replace_message(m, cx);
        self.backend().set_pinned(channel, id, pinned).detach_ok_chat();
    }

    fn set_pinned_by_id(&mut self, channel: Id, id: Id, pinned: bool, cx: &mut Context<Self>) {
        if self.find_msg(channel, id).is_some_and(|m| m.pinned != pinned) {
            self.toggle_pin(channel, id, cx);
            return;
        }
        self.backend().set_pinned(channel, id, pinned).detach_ok_chat();
        cx.notify();
    }

    fn unpin_from_popout(&mut self, channel: Id, id: Id, cx: &mut Context<Self>) {
        if let Some(p) = self.chat_mut().pins.as_mut() {
            p.msgs.retain(|x| x.id != id);
        }
        if let Some(mut m) = self.find_msg(channel, id).cloned() {
            m.pinned = false;
            self.ca_replace_message(m, cx);
        }
        self.backend().set_pinned(channel, id, false).detach_ok_chat();
        cx.notify();
    }

    fn toggle_pins(&mut self, cx: &mut Context<Self>) {
        if self.chat_mut().pins.take().is_some() {
            cx.notify();
            return;
        }
        let Some(channel) = self.selected_channel() else { return };
        self.chat_mut().pins = Some(PinsState { channel, loading: true, msgs: Vec::new() });
        if self.backend().has_unread_pins(channel) {
            drop(self.backend().ack_pins(channel));
        }
        let fut = self.backend().load_pins(channel);
        cx.spawn(async move |this, cx| {
            let res = fut.await;
            let _ = this.update(cx, |this, cx| {
                let chat = this.chat_mut();
                if let Some(p) = chat.pins.as_mut().filter(|p| p.channel == channel) {
                    p.loading = false;
                    match res {
                        Ok(msgs) => p.msgs = msgs,
                        Err(e) => chat.error = Some(e.0.into()),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn jump_to_reply(&mut self, channel: Id, id: Id, from: Id, cx: &mut Context<Self>) {
        ChatActionsHost::jump_to_message(self, channel, id, cx);
        self.chat_mut().reply_return = Some((channel, from));
    }

    fn jump_to_message(&mut self, channel: Id, id: Id, cx: &mut Context<Self>) {
        self.chat_mut().pins = None;
        self.chat_mut().reply_return = None;
        let vocal = self.channel(channel).is_some_and(|c| c.guild.is_some() && matches!(c.kind, ChannelKind::Voice | ChannelKind::Stage));
        if vocal {
            phoenix_voice_ui::call::set_chat_open(channel, true);
        }
        if self.selected_channel() != Some(channel) {
            self.chat_mut().pending_jump = Some((channel, id));
            if vocal {
                self.ca_open_channel_chat(channel, cx);
            } else {
                self.ca_select_channel(channel, cx);
            }
        }
        self.jump_reveal(channel, id, JUMP_MAX_PAGES, cx);
        cx.notify();
    }

    fn resume_pending_jump(&mut self, channel: Id, cx: &mut Context<Self>) {
        if self.selected_channel() != Some(channel) {
            return;
        }
        if let Some((c, id)) = self.chat_mut().pending_jump.take()
            && c == channel
        {
            self.jump_reveal(c, id, JUMP_MAX_PAGES, cx);
        }
    }

    fn jump_reveal(&mut self, channel: Id, id: Id, pages: u32, cx: &mut Context<Self>) {
        self.chat_mut().pending_jump = None;
        let Some(e) = self.messages().get(&channel) else {
            self.chat_mut().pending_jump = Some((channel, id));
            return;
        };
        let found = e.msgs.iter().position(|m| m.id == id);
        let pending = e.loading || !e.loaded_once;
        let inside_latest = !e.detached
            && e.msgs.first().is_some_and(|m| m.id.0 < id.0)
            && e.msgs.last().is_some_and(|m| m.id.0 >= id.0);
        let newer_than_first = e.msgs.first().is_some_and(|m| m.id.0 < id.0);
        let reached_start = e.reached_start;
        let before = e.msgs.first().map(|m| m.id);
        if let Some(ix) = found {
            self.message_list().scroll_to_reveal_item(ix + 1);
            self.flash_message(id, cx);
            return;
        }
        if pending {
            if pages == JUMP_MAX_PAGES {
                self.chat_mut().pending_jump = Some((channel, id));
            }
            return;
        }
        if pages == JUMP_MAX_PAGES {
            if inside_latest {
                return;
            }
            self.ca_jump_around(channel, id, cx);
            return;
        }
        if newer_than_first || pages == 0 || reached_start {
            return;
        }
        if let Some(e) = self.messages_mut().get_mut(&channel) {
            e.loading = true;
        }
        let fut = self.backend().load_messages(channel, before, 50);
        cx.spawn(async move |this, cx| {
            let res = fut.await;
            let _ = this.update(cx, |this, cx| {
                this.ca_insert_history(channel, res.unwrap_or_default(), true, cx);
                if this.selected_channel() == Some(channel) {
                    this.jump_reveal(channel, id, pages - 1, cx);
                }
            });
        })
        .detach();
    }

    fn ca_jump_around(&mut self, channel: Id, id: Id, cx: &mut Context<Self>);

    fn flash_message(&mut self, id: Id, cx: &mut Context<Self>) {
        self.chat_mut().flash = Some(id);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FLASH_HOLD).await;
            let _ = this.update(cx, |this, cx| {
                if this.chat().flash == Some(id) {
                    this.chat_mut().flash = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn open_thread(&mut self, thread: ThreadRef, window: &mut Window, cx: &mut Context<Self>) {
        self.chat_mut().create_thread = None;
        self.ca_close_search(window, cx);
        let id = thread.id;
        let input = cx.new(|cx| InputState::new(window, cx));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { shift: false, .. } = ev {
                this.send_in_thread(window, cx);
            }
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        self.drop_thread_panel();
        self.chat_mut().thread = Some(ThreadPanel { thread, input, uploads: Vec::new(), _sub: sub });
        crate::panels_view::thread_opened(id);
        let loaded = self.messages().get(&id).is_some_and(|e| e.loaded_once);
        if !loaded {
            self.messages_mut().entry(id).or_default().loading = true;
            let fut = self.backend().load_messages(id, None, 50);
            cx.spawn(async move |this, cx| {
                let res = fut.await;
                let _ = this.update(cx, |this, cx| this.ca_insert_history(id, res.unwrap_or_default(), false, cx));
            })
            .detach();
        }
        cx.notify();
    }

    fn close_thread(&mut self, cx: &mut Context<Self>) {
        self.drop_thread_panel();
        cx.notify();
    }

    fn close_thread_and_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_thread(cx);
        ChatActionsHost::focus_chat_composer(self, window, cx);
    }

    fn focus_chat_composer(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ca_focus_thread_form(window, cx) {
            return;
        }
        if let Some(thread) = &self.chat().thread {
            thread.input.update(cx, |s, cx| s.focus(window, cx));
        } else {
            self.composer().update(cx, |s, cx| s.focus(window, cx));
        }
    }

    fn send_in_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.chat().thread.as_ref() else { return };
        let id = t.thread.id;
        let text = t.input.read(cx).value().trim().to_string();
        if !t.uploads.is_empty() {
            t.input.update(cx, |s, cx| s.set_value("", window, cx));
            let files = self.chat_mut().thread.as_mut().map(|t| std::mem::take(&mut t.uploads)).unwrap_or_default().into_iter().inspect(|f| f.release(cx)).map(to_upload).collect();
            self.send_uploads(id, text, None, files, cx);
            crate::panels_view::thread_sent(id);
            cx.notify();
            return;
        }
        if text.is_empty() {
            return;
        }
        t.input.update(cx, |s, cx| s.set_value("", window, cx));
        let fut = self.backend().send_message(id, text, None);
        cx.spawn(async move |this, cx| {
            let res = fut.await;
            let _ = this.update(cx, |this, cx| match res {
                Ok(m) => {
                    crate::panels_view::thread_sent(id);
                    this.ca_append_message(m, cx)
                }
                Err(e) => {
                    this.chat_mut().error = Some(e.0.into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn drop_files(&mut self, paths: Vec<PathBuf>, direct: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ch) = self.selected_channel() else { return };
        if !self.ca_drop_allowed(ch, false, &paths, cx) {
            return;
        }
        if direct {
            self.upload_now(ch, paths, cx);
        } else {
            self.add_paths(paths, cx);
        }
        self.composer().update(cx, |s, cx| s.focus(window, cx));
    }

    fn drop_in_thread(&mut self, thread: Id, paths: Vec<PathBuf>, direct: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ca_drop_allowed(thread, true, &paths, cx) {
            return;
        }
        if direct {
            self.upload_now(thread, paths, cx);
        } else {
            self.add_paths_in(Tray::Thread, paths, cx);
        }
        if let Some(t) = self.chat().thread.as_ref() {
            t.input.update(cx, |s, cx| s.focus(window, cx));
        }
    }

    fn upload_now(&mut self, ch: Id, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let max = self.backend().max_upload_size(ch);
        let task = cx.background_spawn(async move { read_paths(paths, max) });
        cx.spawn(async move |this, cx| {
            let files = task.await;
            let _ = this.update(cx, |this, cx| {
                let mut ok = Vec::new();
                for f in files {
                    match f {
                        Ok(f) => ok.push(f),
                        Err(e) => this.chat_mut().error = Some(e.into()),
                    }
                }
                match check_direct(&ok) {
                    Err(e) => this.chat_mut().error = Some(e),
                    Ok(()) if !ok.is_empty() => {
                        let files = ok
                            .into_iter()
                            .map(|(filename, bytes)| Upload { filename, bytes, spoiler: false, description: None, pre: None, hero: false })
                            .collect();
                        this.send_uploads(ch, String::new(), None, files, cx);
                    }
                    Ok(()) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn chat_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(ch) = self.selected_channel() else { return true };
        if self.ca_voice_enter(cx) {
            return true;
        }
        if self.ca_slash_submit(window, cx) {
            return true;
        }
        let text = self.composer().read(cx).value().trim().to_string();
        if text.is_empty() && self.chat().uploads.is_empty() {
            return true;
        }
        if crate::composer::too_long(self.backend().premium_tier2(), &text) {
            self.chat_mut().error = Some(phoenix_i18n::t!("chat.too_long"));
            cx.notify();
            return true;
        }
        if self.ca_send_held(ch) {
            Self::ca_emphasize_cooldown();
            cx.notify();
            return true;
        }
        if self.chat().uploads.is_empty()
            && let Some(cmd) = crate::text_commands::parse(&text)
            && self.run_text_command(ch, cmd, cx)
        {
            self.composer().update(cx, |s, cx| s.set_value("", window, cx));
            cx.notify();
            return true;
        }
        if let Some(at) = crate::scheduled::draft(ch).filter(|_| self.chat().uploads.is_empty()) {
            let text = crate::rich_input::take_plain(&text);
            let text = if self.synced().flag("emoticons") { phoenix_text::emoticons::convert(&text) } else { text };
            self.composer().update(cx, |s, cx| s.set_value("", window, cx));
            let mut msg = phoenix_api::rest::CreateMessage::text(text);
            if let Some(r) = self.take_replying_to() {
                msg = msg
                    .reply_to(phoenix_api::models::Snowflake(ch.0), phoenix_api::models::Snowflake(r.0), self.chat().reply_mention)
                    .in_guild(self.channel(ch).and_then(|c| c.guild).map(|g| phoenix_api::models::Snowflake(g.0)));
            }
            self.chat_mut().reply_mention = true;
            self.ca_send_scheduled(ch, at, msg, cx);
            return true;
        }
        crate::composer::note_sent(ch);
        let text = crate::rich_input::take_plain(&text);
        let text = if self.synced().flag("emoticons") { phoenix_text::emoticons::convert(&text) } else { text };
        self.composer().update(cx, |s, cx| s.set_value("", window, cx));
        let reply = self.take_replying_to().map(|r| (r, self.chat().reply_mention));
        self.chat_mut().reply_mention = true;
        let hero_channel = self.ca_hero_channel();
        let files: Vec<Upload> = std::mem::take(&mut self.chat_mut().uploads)
            .into_iter()
            .inspect(|f| f.release(cx))
            .map(|f| Upload {
                hero: crate::announce::is_hero(hero_channel, &f),
                filename: f.name.to_string(),
                bytes: Arc::unwrap_or_clone(f.bytes),
                spoiler: f.spoiler,
                description: Some(f.description).filter(|d| !d.trim().is_empty()),
                pre: f.pre,
            })
            .collect();
        self.send_uploads(ch, text, reply, files, cx);
        self.message_list().scroll_to_end();
        cx.notify();
        true
    }

    fn send_uploads(&mut self, ch: Id, text: String, reply: Option<(Id, bool)>, files: Vec<Upload>, cx: &mut Context<Self>) {
        let chat = self.chat_mut();
        let key = chat.next_key;
        chat.next_key += 1;
        if !files.is_empty() {
            let size = files.iter().map(|f| f.bytes.len() as u64).sum();
            let (label, icon_class): (SharedString, &'static str) = if files.len() == 1 {
                (files[0].filename.clone().into(), crate::attach::file_class(&files[0].filename))
            } else {
                (phoenix_i18n::t!("chat.uploading_n_files", n = files.len()), "unknown")
            };
            chat.sending.push(Sending { key, channel: ch, label, icon_class, size, started: Instant::now(), sent: Arc::new(0.into()), cancel: Arc::default(), nonce: None });
        }
        let upload = (!files.is_empty()).then_some(key);
        let nonce = self.ca_send_optimistic(ch, text, reply, files, upload, cx);
        if let Some(s) = self.chat_mut().sending.iter_mut().find(|s| s.key == key) {
            s.nonce = Some(nonce);
        }
    }
}
