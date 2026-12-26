use crate::ui::chat::state::ChatActionsHost;

use futures::{StreamExt, channel::mpsc};
use gpui::{App, Context, Global, WeakEntity};

use crate::{app::PhoenixApp, model::Id};

pub use phoenix_desktop::deeplink::*;
pub use phoenix_desktop::deeplink::route::*;

pub struct AppTarget(pub WeakEntity<PhoenixApp>);

impl Global for AppTarget {}

pub fn set_target(app: WeakEntity<PhoenixApp>, cx: &mut App) {
    cx.set_global(AppTarget(app));
}

pub fn serve(mut rx: mpsc::UnboundedReceiver<Message>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while let Some(msg) = rx.next().await {
            let mut waited = 0;
            loop {
                let ready = cx.update(|cx| cx.try_global::<AppTarget>().and_then(|t| t.0.upgrade()).is_some());
                if ready || waited >= RETRY_FOR {
                    break;
                }
                waited += 1;
                cx.background_executor().timer(RETRY_EVERY).await;
            }
            cx.update(|cx| deliver(msg, cx));
        }
    })
    .detach();
}

fn deliver(msg: Message, cx: &mut App) {
    focus(msg.token, cx);
    let Some(url) = msg.url else { return };
    let Some(app) = cx.try_global::<AppTarget>().and_then(|t| t.0.upgrade()) else { return };
    tracing::info!("open url target={:?}", parse(&url).map(|t| kind(&t)));
    app.update(cx, |a, cx| open_deep_link(a, &url, cx));
}

fn kind(t: &Target) -> &'static str {
    match t {
        Target::Invite { .. } => "invite",
        Target::Template { .. } => "template",
        Target::Channel { message: Some(_), .. } => "message",
        Target::Channel { channel: Some(_), .. } => "channel",
        Target::Channel { guild: Some(_), .. } => "guild",
        Target::Channel { .. } => "home",
        Target::Other(_) => "other",
    }
}

#[cfg(target_os = "linux")]
fn focus(token: Option<String>, cx: &mut App) {
    if let Some(t) = token {
        crate::tray::activation::provide(t);
    }
    crate::tray::activate(cx);
}

#[cfg(not(target_os = "linux"))]
fn focus(_token: Option<String>, cx: &mut App) {
    #[cfg(windows)]
    {
        crate::tray::activate(cx);
    }
    #[cfg(not(windows))]
    for w in cx.windows() {
        let _ = w.update(cx, |_, window, _| window.activate_window());
    }
}

impl DeepLinkHost for PhoenixApp {
    fn has_channel(&self, channel: Id) -> bool {
        self.channels.contains_key(&channel)
    }

    fn guild_known(&self, guild: Id) -> bool {
        self.guilds.iter().any(|x| x.id == guild)
    }

    fn has_guilds(&self) -> bool {
        !self.guilds.is_empty()
    }

    fn adopt_thread(&mut self, channel: Id) {
        if let Some(t) = self.nav.find_thread(channel).cloned() {
            self.channels.insert(channel, t);
        }
    }

    fn fetch_thread_then_route(&mut self, channel: Id, target: Target, cx: &mut Context<Self>) {
        self.parity_request(crate::commands::ParityRequest::FetchThread { id: channel }, cx, move |a, r, cx| {
            if let Ok(crate::commands::ParityReply::Thread(ch)) = r {
                a.channels.entry(channel).or_insert(ch);
            }
            route_when_ready(a, target, cx);
        });
    }

    fn history_ready(&self, channel: Id) -> bool {
        self.messages.get(&channel).is_some_and(|e| e.loaded_once && !e.loading)
    }

    fn jump_to_message(&mut self, channel: Id, message: Id, cx: &mut Context<Self>) {
        ChatActionsHost::jump_to_message(self, channel, message, cx);
    }

    fn leave_overlays_for_route(&mut self) {
        self.parity.inbox.open = false;
        self.people.close_overlays();
        self.chat.pins = None;
        crate::ui::discovery::close();
    }

    fn open_channel_chat(&mut self, channel: Id, cx: &mut Context<Self>) {
        PhoenixApp::open_channel_chat(self, channel, cx);
    }

    fn select_guild(&mut self, guild: Option<Id>, cx: &mut Context<Self>) {
        PhoenixApp::select_guild(self, guild, cx);
    }

    fn open_template_link(&mut self, code: String, cx: &mut Context<Self>) {
        PhoenixApp::open_template_link(self, code, cx);
    }

    fn open_invite_link(&mut self, code: String, event: Option<Id>, cx: &mut Context<Self>) {
        crate::ui::modals::accept_invite::open_loading(&code);
        cx.notify();
        let req = match event {
            Some(e) => crate::ui::home::data::NavRequest::FetchInviteEvent(code.clone(), e),
            None => crate::ui::home::data::NavRequest::FetchInvite(code.clone()),
        };
        self.nav_request(req, cx, move |this, res, cx| {
            let preview = match res {
                Ok(crate::ui::home::data::NavReply::Invite(p)) => Some(*p),
                _ => None,
            };
            match preview {
                Some(p) => match crate::ui::modals::accept_invite::member_route(this, &p) {
                    Some(t) => {
                        crate::ui::modals::accept_invite::close_if(&code);
                        route_when_ready(this, t, cx);
                    }
                    None => crate::ui::modals::accept_invite::show(&code, Ok(p)),
                },
                None => crate::ui::modals::accept_invite::show(&code, Err(())),
            }
            cx.notify();
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::{app::PhoenixApp, backend::Backend, mock::MockBackend, model::ChannelKind};

    #[gpui::test]
    fn cross_channel_message_link_switches_channel_and_flashes_message(cx: &mut gpui::TestAppContext) {
        let backend = Arc::new(MockBackend::synchronous());
        let ready = futures::executor::block_on(backend.login(crate::backend::Credentials::Token("x".into()))).unwrap();
        cx.update(gpui_component::init);
        let window = cx.add_window(|w, cx| PhoenixApp::new(backend.clone(), w, cx));
        let (target_ch, target_msg) = window
            .update(cx, |app, _, cx| {
                app.apply_ready(ready, cx);
                let g = app.guilds[0].id;
                let text: Vec<_> = app.guild_channels[&g].iter().copied().filter(|c| app.channels[c].kind == ChannelKind::Text).collect();
                let target_ch = text[1];
                let msgs = futures::executor::block_on(backend.load_messages(target_ch, None, 20)).unwrap();
                let target_msg = msgs[0].id;
                app.select_guild(Some(g), cx);
                app.select_channel(text[0], cx);
                let url = format!("https://discord.com/channels/{}/{}/{}", g.0, target_ch.0, target_msg.0);
                assert!(super::open_in_app_link(app, &url, cx));
                (target_ch, target_msg)
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |app, _, _| {
                assert_eq!(app.sel.channel, Some(target_ch));
                assert_eq!(app.chat.flash, Some(target_msg));
            })
            .unwrap();
    }

    #[gpui::test]
    fn jumping_to_message_in_detached_target_channel_still_flashes_target(cx: &mut gpui::TestAppContext) {
        let backend = Arc::new(MockBackend::synchronous());
        let ready = futures::executor::block_on(backend.login(crate::backend::Credentials::Token("x".into()))).unwrap();
        cx.update(gpui_component::init);
        let window = cx.add_window(|w, cx| PhoenixApp::new(backend.clone(), w, cx));
        let (target_ch, target_msg) = window
            .update(cx, |app, _, cx| {
                use crate::ui::chat::state::ChatActionsHost;

                app.apply_ready(ready, cx);
                let g = app.guilds[0].id;
                let text: Vec<_> = app.guild_channels[&g].iter().copied().filter(|c| app.channels[c].kind == ChannelKind::Text).collect();
                let target_ch = text[1];
                let msgs = futures::executor::block_on(backend.load_messages(target_ch, None, 50)).unwrap();
                let older = msgs[0].clone();
                let target_msg = msgs.last().unwrap().id;
                let rendered = app.render_msg(&older, None);
                let e = app.messages.entry(target_ch).or_default();
                e.loaded_once = true;
                e.loading = false;
                e.detached = true;
                e.msgs = vec![older];
                e.rendered = vec![rendered];

                app.select_guild(Some(g), cx);
                app.select_channel(text[0], cx);
                ChatActionsHost::jump_to_message(app, target_ch, target_msg, cx);
                (target_ch, target_msg)
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |app, _, _| {
                assert_eq!(app.sel.channel, Some(target_ch));
                assert_eq!(app.chat.flash, Some(target_msg));
            })
            .unwrap();
    }
}
