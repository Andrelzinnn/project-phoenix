use crate::ui::chat::state::ChatActionsHost;

use gpui::Context;
pub use phoenix_chat_ui::history::{
    PageResolver, load_first_page, load_older, on_refresh, page_resolver, preload, press_target, render_page,
    unknown_channel_mentions,
};
use phoenix_chat_ui::history::HistoryHost;
use phoenix_text::markdown::MentionResolver;

use crate::{
    app::PhoenixApp,
    model::{Channel, Id, Message},
};

impl HistoryHost for PhoenixApp {
    fn history_backend(&self) -> &std::sync::Arc<dyn crate::backend::Backend> {
        &self.backend
    }
    fn guild_target(&self, guild: Option<Id>) -> Option<Id> {
        PhoenixApp::guild_target(self, guild)
    }
    fn load_first_page(&mut self, id: Id, cx: &mut Context<Self>) {
        load_first_page(self, id, cx);
    }
    fn lookup_channel(&self, id: Id) -> Option<&Channel> {
        self.channels.get(&id).or_else(|| self.nav.find_thread(id))
    }
    fn user_name(&self, id: Id) -> Option<String> {
        self.users.get(&id).map(|u| u.display_name.to_string())
    }
    fn role_mention(&self, id: u64) -> Option<(String, Option<u32>, bool)> {
        let (g, role) = self.roles.iter().find_map(|(g, rs)| rs.iter().find(|x| x.id.0 == id).map(|x| (*g, x)))?;
        let mine = self
            .members
            .get(&g)
            .and_then(|ms| ms.iter().find(|m| m.user == self.me.id))
            .is_some_and(|m| m.roles.contains(&Id(id)));
        Some((role.name.to_string(), role.color, mine))
    }
    fn mention_resolver(&self) -> impl MentionResolver + '_ {
        self.resolver()
    }
    fn fetch_thread(&mut self, id: Id, cx: &mut Context<Self>) {
        self.parity_request(crate::commands::ParityRequest::FetchThread { id }, cx, move |a, r, cx| {
            if let Ok(crate::commands::ParityReply::Thread(ch)) = r {
                a.channels.entry(id).or_insert(ch);
                a.rerender_channel_mentions_of(&[id.0], cx);
                cx.notify();
            }
        });
    }
    fn observe_history(&mut self, id: Id, msgs: &[Message]) {
        crate::ui::chat::welcome::observe_history(self, id, msgs);
    }
    fn apply_read_mark(&mut self, id: Id, cx: &mut Context<Self>) {
        crate::commands::state::apply_read_mark(self, id, cx);
    }
    fn resume_pending_jump(&mut self, id: Id, cx: &mut Context<Self>) {
        ChatActionsHost::resume_pending_jump(self, id, cx);
    }
    fn layout_inline(&self) -> bool {
        cfg!(test) || INLINE_LAYOUT.load(std::sync::atomic::Ordering::Relaxed)
    }
    fn lurking(&self, guild: Id) -> bool {
        crate::ui::join_flow::is_lurking(guild)
    }
    fn save_nav_prefs(&mut self) {
        PhoenixApp::save_nav_prefs(self);
    }
    fn render_row(&self, m: &Message, prev: Option<&Message>) -> crate::richtext::RenderedMessage {
        self.render_msg(m, prev)
    }
    fn insert_latest(&mut self, id: Id, page: Vec<Message>, cx: &mut Context<Self>) {
        self.insert_history(id, page, false, cx);
    }
    fn flash(&mut self, id: Id, cx: &mut Context<Self>) {
        self.flash_message(id, cx);
    }
    fn mark_selected_read(&mut self, cx: &mut Context<Self>) {
        self.mark_channel_read(cx);
    }
    fn history_failed(&mut self, cx: &mut Context<Self>) {
        self.parity_toast(crate::t!("chat.history_failed"), cx);
    }
}

static INLINE_LAYOUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn use_inline_layout() {
    INLINE_LAYOUT.store(true, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(test)]
mod preload_tests {
    use std::sync::Arc;

    use crate::{app::PhoenixApp, backend::Backend, mock::MockBackend, model::ChannelKind};

    #[gpui::test]
    fn mention_of_a_thread_known_only_from_the_sidebar_shows_its_name(cx: &mut gpui::TestAppContext) {
        let backend = Arc::new(MockBackend::synchronous());
        let ready = futures::executor::block_on(backend.login(crate::backend::Credentials::Token("x".into()))).unwrap();
        cx.update(gpui_component::init);
        let window = cx.add_window(|w, cx| PhoenixApp::new(backend.clone(), w, cx));
        window
            .update(cx, |app, _, cx| {
                app.apply_ready(ready, cx);
                let g = app.guilds[0].id;
                let text: Vec<_> = app.guild_channels[&g].iter().copied().filter(|c| app.channels[c].kind == ChannelKind::Text).collect();
                let mut thread = app.channels[&text[0]].clone();
                thread.id = crate::model::Id(987_654_321_012_345);
                thread.name = "fil-de-test".into();
                thread.parent = Some(text[0]);
                let mut msg = app.messages.values().flat_map(|e| e.msgs.iter()).next().cloned().unwrap_or_default();
                msg.content = format!("voir <#{}>", thread.id.0).into();
                assert_eq!(super::unknown_channel_mentions(app, std::slice::from_ref(&msg)), vec![thread.id.0]);
                app.nav.threads.entry(text[0]).or_default().push(thread.clone());
                assert!(super::unknown_channel_mentions(app, std::slice::from_ref(&msg)).is_empty());
                let r = super::page_resolver(app, std::slice::from_ref(&msg));
                use crate::markdown::MentionResolver;
                assert_eq!(r.channel(thread.id.0).as_deref(), Some("fil-de-test"));
                assert_eq!(app.resolver().channel(thread.id.0).as_deref(), Some("fil-de-test"));
            })
            .unwrap();
    }

    #[gpui::test]
    fn hovered_channel_is_in_memory_before_the_click(cx: &mut gpui::TestAppContext) {
        let backend = Arc::new(MockBackend::synchronous());
        let ready = futures::executor::block_on(backend.login(crate::backend::Credentials::Token("x".into()))).unwrap();
        cx.update(gpui_component::init);
        let window = cx.add_window(|w, cx| PhoenixApp::new(backend.clone(), w, cx));
        let (first, next) = window
            .update(cx, |app, _, cx| {
                app.apply_ready(ready, cx);
                let g = app.guilds[0].id;
                app.select_guild(Some(g), cx);
                let text: Vec<_> = app.guild_channels[&g].iter().copied().filter(|c| app.channels[c].kind == ChannelKind::Text).collect();
                app.select_channel(text[0], cx);
                super::preload(app, text[1], cx);
                assert!(app.messages[&text[1]].loading);
                (text[0], text[1])
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |app, _, cx| {
                assert_eq!(app.sel.channel, Some(first));
                let e = &app.messages[&next];
                assert!(e.loaded_once && !e.loading);
                assert_eq!(e.msgs.len(), e.rendered.len());
                let n = e.msgs.len();
                app.select_channel(next, cx);
                assert_eq!(app.messages[&next].msgs.len(), n);
                assert!(!app.messages[&next].loading);
            })
            .unwrap();
    }
}
