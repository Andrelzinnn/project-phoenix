pub mod admin;
pub mod channel;
pub mod exec;
pub mod guard;
pub mod message;
#[cfg(any(test, feature = "mock"))]
pub mod mock;
pub mod pins;
pub mod stream_request;
pub mod thread;
pub mod user;

use std::cell::RefCell;

use gpui::{AnyElement, Context, Window};

use crate::{
    app::PhoenixApp,
    model::Id,
};

pub use crate::ui::modals::Modal;
pub use phoenix_actions::{ActionHost, ActionReply, ActionRequest, EventPlace};

thread_local! {
    pub(crate) static MODAL: RefCell<Option<Modal>> = const { RefCell::new(None) };
}

pub fn open_modal(m: Modal, window: Option<&mut Window>) {
    MODAL.with(|s| *s.borrow_mut() = Some(m));
    if let Some(w) = window {
        w.refresh();
    }
}

pub fn close_modal() {
    MODAL.with(|s| *s.borrow_mut() = None);
    crate::ui::unsaved::clear();
}

pub fn with_modal<R>(f: impl FnOnce(&mut Option<Modal>) -> R) -> R {
    MODAL.with(|s| f(&mut s.borrow_mut()))
}

pub fn overlays(app: &mut PhoenixApp, window: &mut Window, cx: &mut Context<PhoenixApp>) -> Vec<AnyElement> {
    crate::ui::modals::prepare(window, cx);
    if crate::ui::modals::add_account::is_open() {
        return vec![crate::ui::modals::add_account::render(app, window, cx)];
    }
    crate::ui::modals::render(app, cx).into_iter().collect()
}

impl PhoenixApp {
    pub fn action(&mut self, req: ActionRequest, cx: &mut Context<Self>, done: impl FnOnce(&mut Self, Result<ActionReply, crate::backend::BackendError>, &mut Context<Self>) + 'static) {
        ActionHost::action(self, req, cx, done)
    }

    pub fn action_toast(&mut self, req: ActionRequest, ok: Option<gpui::SharedString>, cx: &mut Context<Self>) {
        ActionHost::send_action(self, req, ok, cx)
    }

    pub fn admin(&mut self, call: phoenix_api::rest::guild_manage::AdminCall, cx: &mut Context<Self>, done: impl FnOnce(&mut Self, Result<serde_json::Value, String>, &mut Context<Self>) + 'static) {
        ActionHost::admin(self, call, cx, done)
    }

    pub fn admin_toast(&mut self, call: phoenix_api::rest::guild_manage::AdminCall, ok: Option<gpui::SharedString>, cx: &mut Context<Self>) {
        ActionHost::admin_toast(self, call, ok, cx)
    }

    pub fn thread_state(&self, thread: Id) -> crate::model::ThreadInfo {
        ActionHost::thread_state(self, thread)
    }

    pub fn join_thread(&mut self, thread: Id, place: thread::Place, cx: &mut Context<Self>) {
        ActionHost::join_thread(self, thread, place, cx)
    }

    pub fn leave_thread(&mut self, thread: Id, place: thread::Place, cx: &mut Context<Self>) {
        ActionHost::leave_thread(self, thread, place, cx)
    }
}

pub use phoenix_backend::perms::{
    ADMINISTRATOR, CREATE_PUBLIC_THREADS, DEAFEN_MEMBERS, MANAGE_CHANNELS, MANAGE_GUILD, MANAGE_MESSAGES, MANAGE_NICKNAMES, MANAGE_ROLES,
    MODERATE_MEMBERS, MOVE_MEMBERS, MUTE_MEMBERS,
};
pub use phoenix_backend::reminders::now_unix;

pub fn has(app: &PhoenixApp, guild: Option<Id>, bit: u64) -> bool {
    guild.is_some_and(|g| phoenix_backend::perms::has_perm(app.backend.guild_permissions(g), bit))
}
