use std::sync::atomic::{AtomicU64, Ordering};

use gpui::Context;
use phoenix_model::Id;

use super::{GUILD_FALLBACK_AFTER, RETRY_EVERY, RETRY_FOR, Target, parse};

pub trait DeepLinkHost: phoenix_backend::state::Slices + Sized + 'static {
    fn has_channel(&self, channel: Id) -> bool;
    fn guild_known(&self, guild: Id) -> bool;
    fn has_guilds(&self) -> bool;
    fn adopt_thread(&mut self, channel: Id);
    fn fetch_thread_then_route(&mut self, channel: Id, target: Target, cx: &mut Context<Self>);
    fn history_ready(&self, channel: Id) -> bool;
    fn jump_to_message(&mut self, channel: Id, message: Id, cx: &mut Context<Self>);
    fn leave_overlays_for_route(&mut self);
    fn open_channel_chat(&mut self, channel: Id, cx: &mut Context<Self>);
    fn select_guild(&mut self, guild: Option<Id>, cx: &mut Context<Self>);
    fn open_invite_link(&mut self, code: String, event: Option<Id>, cx: &mut Context<Self>);
    fn open_template_link(&mut self, code: String, cx: &mut Context<Self>);
}

static GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Done,
    Wait,
}

pub fn open_deep_link<H: DeepLinkHost>(app: &mut H, url: &str, cx: &mut Context<H>) -> bool {
    let Some(t) = parse(url) else { return false };
    match t {
        Target::Other(_) => {}
        Target::Invite { code, event } => app.open_invite_link(code, event, cx),
        Target::Template { code } => app.open_template_link(code, cx),
        Target::Channel { guild, channel: Some(c), message } => open_channel_link(app, guild, c, message, cx),
        t @ Target::Channel { .. } => route_when_ready(app, t, cx),
    }
    true
}

pub fn open_channel_link<H: DeepLinkHost>(app: &mut H, guild: Option<Id>, channel: Id, message: Option<Id>, cx: &mut Context<H>) {
    let target = Target::Channel { guild, channel: Some(channel), message };
    if !app.has_channel(channel) {
        app.adopt_thread(channel);
    }
    let fetch = !app.has_channel(channel) && guild.is_some_and(|g| app.guild_known(g));
    if !fetch {
        return route_when_ready(app, target, cx);
    }
    app.fetch_thread_then_route(channel, target, cx);
}

pub fn open_in_app_link<H: DeepLinkHost>(app: &mut H, url: &str, cx: &mut Context<H>) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return false;
    }
    match parse(url) {
        Some(Target::Other(_)) | None => false,
        Some(_) => open_deep_link(app, url, cx),
    }
}

pub fn route_when_ready<H: DeepLinkHost>(app: &mut H, t: Target, cx: &mut Context<H>) {
    let generation = GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
    if route_step(app, &t, 0, cx) == Step::Done {
        return;
    }
    cx.spawn(async move |this, cx| {
        for tries in 1..=RETRY_FOR {
            cx.background_executor().timer(RETRY_EVERY).await;
            if GENERATION.load(Ordering::Relaxed) != generation {
                return;
            }
            let step = this.update(cx, |a, cx| route_step(a, &t, tries, cx));
            if !matches!(step, Ok(Step::Wait)) {
                return;
            }
        }
    })
    .detach();
}

fn route_step<H: DeepLinkHost>(app: &mut H, t: &Target, tries: u32, cx: &mut Context<H>) -> Step {
    let Target::Channel { guild, channel, message } = *t else { return Step::Done };
    let guild_known = guild.is_none_or(|g| app.guild_known(g));
    match channel {
        Some(c) if app.has_channel(c) => {
            app.leave_overlays_for_route();
            if let Some(m) = message {
                app.jump_to_message(c, m, cx);
            } else {
                app.open_channel_chat(c, cx);
            }
            cx.notify();
            Step::Done
        }
        Some(_) if guild.is_some() && guild_known && tries >= GUILD_FALLBACK_AFTER => {
            app.leave_overlays_for_route();
            app.select_guild(guild, cx);
            Step::Done
        }
        Some(_) => Step::Wait,
        None if guild_known && (guild.is_some() || app.has_guilds() || tries >= GUILD_FALLBACK_AFTER) => {
            app.leave_overlays_for_route();
            app.select_guild(guild, cx);
            Step::Done
        }
        None => Step::Wait,
    }
}
