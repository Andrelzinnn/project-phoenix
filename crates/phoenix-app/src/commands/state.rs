use crate::ui::chat::state::ChatActionsHost;
use std::collections::HashMap;

use gpui::{Context, SharedString};

use super::{ForumPost, ParityReply, ParityRequest, store};
use crate::{
    app::PhoenixApp as App,
    model::Id,
};
pub use phoenix_backend::types::commands_state::{CallRegion, ModalSpec, ParityEvent, TextInputSpec};

pub use phoenix_inbox_ui::state::{GroupDmPicker, InboxState, InboxTab, ModDialog, ModKind, UnreadCard};

pub use phoenix_forum_ui::state::{ForumCompose, ForumSort, ForumView};

pub use phoenix_chat_ui::interaction_modal::ModalView;

#[derive(Default)]
pub struct ParityUi {
    pub inbox: InboxState,
    pub incoming_call: Option<Id>,
    pub call_users: HashMap<Id, Vec<Id>>,
    pub call_ringing: HashMap<Id, Vec<Id>>,
    pub call_regions: HashMap<Id, CallRegion>,
    pub call_messages: HashMap<Id, Id>,
    pub threads_open: bool,
    pub archived_threads: HashMap<Id, Vec<ForumPost>>,
    pub forums: HashMap<Id, ForumView>,
    pub forum_compose_request: Option<Id>,
    pub forum_open_thread: Option<crate::model::ThreadRef>,
    pub pending_modal: Option<ModalSpec>,
    pub comp: phoenix_chat_ui::components_state::ComponentsUi,
    pub read_mark: Option<(Id, Id)>,
    pub moderation: Option<ModDialog>,
    pub group_dm: Option<GroupDmPicker>,
    pub toast: Option<SharedString>,
}

impl App {
    pub fn parity_request(
        &mut self,
        req: ParityRequest,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<ParityReply, crate::backend::BackendError>, &mut Context<Self>) + 'static,
    ) {
        let fut = self.backend.parity(req);
        cx.spawn(async move |this, cx| {
            let res = fut.await;
            let _ = this.update(cx, |this, cx| {
                done(this, res, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn parity_toast(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        let msg: SharedString = msg.into();
        crate::ui::a11y::announce(msg.clone(), false);
        self.parity.toast = Some(msg);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(4)).await;
            let _ = this.update(cx, |this, cx| {
                this.parity.toast = None;
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn refresh_message(&mut self, channel: Id, msg: Id, cx: &mut Context<Self>) {
        self.refresh_row(channel, msg, cx);
    }
}

pub fn on_event(app: &mut App, ev: ParityEvent, cx: &mut Context<App>) {
    match ev {
        ParityEvent::Modal(spec) => {
            app.parity.comp.pending.clear();
            app.parity.pending_modal = Some(spec);
        }
        ParityEvent::InteractionCreate { nonce, id } => {
            if let Some(p) = crate::ui::chat::command_msg::set_interaction(nonce, id) {
                app.refresh_message(p.channel, Id(nonce), cx);
            }
        }
        ParityEvent::InteractionSuccess { nonce, id: _ } => {
            app.parity.comp.pending.clear();
            if let Some(p) = crate::ui::chat::command_msg::take(nonce) {
                app.discard_local(p.channel, Id(nonce), cx);
            }
        }
        ParityEvent::InteractionFailed { nonce } => {
            app.parity.comp.pending.clear();
            let cmd = nonce.and_then(|n| {
                let app_name = crate::ui::chat::command_msg::get(n)?.app_name;
                crate::ui::chat::command_msg::set_phase(n, crate::ui::chat::command_msg::Phase::Failed(Some(crate::t!("slash.late", app = app_name).to_string())))
            });
            if let Some(p) = cmd {
                app.refresh_message(p.channel, Id(nonce.unwrap_or(0)), cx);
            } else if !nonce.is_some_and(|n| crate::ui::chat::slash::autocomplete_failed(n, cx)) {
                app.parity_toast(crate::t!("interaction.no_response"), cx);
            }
        }
        ParityEvent::Autocomplete { nonce, choices } => crate::ui::chat::slash::autocomplete_result(nonce, choices, cx),
        ParityEvent::PollVote { channel, message, user, answer, add } => {
            let mine = user == app.me.id;
            if store::update_poll(message, |p| p.apply_gateway_vote(answer, add, mine)) {
                app.refresh_message(channel, message, cx);
            }
        }
        ParityEvent::PollVotes { channel, message, votes } => {
            let me = app.me.id;
            let changed = store::update_poll(message, |p| {
                for (answer, users) in &votes {
                    for u in users {
                        p.apply_gateway_vote(*answer, true, *u == me);
                    }
                }
            });
            if changed {
                app.refresh_message(channel, message, cx);
            }
        }
        ParityEvent::Expr { guild, key, op } => {
            if crate::ui::modals::server_settings::live_expr(guild, key, op) {
                cx.notify();
            }
        }
        ParityEvent::Ban { guild, user, add } => {
            if crate::ui::modals::server_settings::live_ban(guild, user, add) {
                cx.notify();
            }
        }
        ParityEvent::ForumUnreads { forum } => {
            if app.sel.channel == Some(forum) {
                cx.notify();
            }
        }
        ParityEvent::Call { channel, message, ringing, voice, region } => {
            match message {
                Some(m) => {
                    app.parity.call_messages.insert(channel, m);
                }
                None if region.is_none() => {
                    app.parity.call_messages.remove(&channel);
                }
                None => {}
            }
            match region {
                None => {
                    app.parity.call_regions.remove(&channel);
                }
                Some(r) => {
                    let prev = app.parity.call_regions.get(&channel);
                    let updated = r.updated && prev.is_some_and(|p| p.updated || p.id != r.id);
                    app.parity.call_regions.insert(channel, CallRegion { id: r.id, updated });
                }
            }
            if let Some(users) = voice {
                set_call_users(app, channel, users);
            }
            if ringing.is_empty() {
                app.parity.call_ringing.remove(&channel);
            } else {
                app.parity.call_ringing.insert(channel, ringing.clone());
            }
            crate::ui::incoming_call::on_call(app, channel, &ringing);
        }
        ParityEvent::RecentMentionDelete(id) => app.parity.inbox.mentions.retain(|m| m.id != id),
    }
    cx.notify();
}

pub fn set_call_users(app: &mut App, channel: Id, users: Vec<Id>) {
    if users.is_empty() {
        app.parity.call_users.remove(&channel);
    } else {
        app.parity.call_users.insert(channel, users);
    }
}

pub fn remember_read_mark(app: &mut App, channel: Id) {
    let unread = app.channels.get(&channel).is_some_and(|c| c.unread);
    app.parity.read_mark = if unread { app.backend.last_read(channel).map(|m| (channel, m)) } else { None };
}

pub fn apply_read_mark(app: &mut App, channel: Id, cx: &mut Context<App>) {
    let Some((ch, last)) = app.parity.read_mark else { return };
    if ch != channel {
        return;
    }
    app.parity.read_mark = None;
    let first = app.messages.get(&channel).and_then(|e| first_unread(&e.msgs, last, app.me.id));
    if let Some(m) = first
        && app.chat.unread_marker.is_none()
    {
        app.chat.unread_marker = Some((channel, m));
        app.refresh_message(channel, m, cx);
    }
    if app.chat.new_messages.is_none() {
        app.chat.new_messages = app.messages.get(&channel).and_then(|e| unread_since(&e.msgs, last));
    }
}

pub use phoenix_backend::reducers::unread::{call_voice_state, first_unread};
pub use phoenix_backend::gateway_parity::{from_gateway};
pub use phoenix_chat_ui::state::unread_since;
