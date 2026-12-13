use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
};

use gpui::{AsyncApp, Context, ListOffset, ListState, WeakEntity};
use phoenix_backend::backend::Backend;
use phoenix_host::AppHost;
use phoenix_i18n::stamps::{format_day, format_time_full, format_time_short};
use phoenix_home_ui::state::ScrollPosition;
use phoenix_model::{Channel, ChannelKind, Id, Message, grouping};
use phoenix_text::{
    markdown::{MentionResolver, SoundboardMention},
    richtext::{self, RenderedMessage},
};

const PRELOAD_CAP: usize = 24;

thread_local! {
    static PRELOADED: RefCell<VecDeque<Id>> = const { RefCell::new(VecDeque::new()) };
    static ASKED_CHANNELS: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
}

#[derive(Default)]
pub struct ChannelMessages {
    pub msgs: Vec<Message>,
    pub rendered: Vec<RenderedMessage>,
    pub loading: bool,
    pub loaded_once: bool,
    pub reached_start: bool,
    pub detached: bool,
    pub jumping_present: Option<std::time::Instant>,
    pub last_used: u64,
}

impl ChannelMessages {
    pub fn index_of(&self, id: Id) -> Option<usize> {
        match self.msgs.binary_search_by_key(&id.0, |m| m.id.0) {
            Ok(i) if self.msgs[i].id == id => Some(i),
            _ => self.msgs.iter().rposition(|m| m.id == id),
        }
    }
}

pub trait HistoryHost: AppHost<Chat = crate::state::ChatState> + crate::composer_view::ChatSlices {
    fn history_backend(&self) -> &Arc<dyn Backend>;
    fn is_last_channel(&self, id: Id) -> bool {
        self.sel().last_channel.values().any(|c| *c == id)
    }
    fn channel_kind(&self, id: Id) -> Option<ChannelKind> {
        self.channel(id).map(|c| c.kind)
    }
    fn guild_target(&self, guild: Option<Id>) -> Option<Id>;
    fn history(&self, id: Id) -> Option<&ChannelMessages> {
        self.messages().get(&id)
    }
    fn history_entry(&mut self, id: Id) -> &mut ChannelMessages {
        self.messages_mut().entry(id).or_default()
    }
    fn drop_history(&mut self, id: Id) {
        self.messages_mut().remove(&id);
    }
    fn load_first_page(&mut self, id: Id, cx: &mut Context<Self>);
    fn message_list(&self) -> &ListState {
        &self.sidebar_lists().message_list
    }
    fn chat_at_bottom(&self) -> bool {
        self.chat().at_bottom
    }
    fn utc_offset(&self) -> i64 {
        self.view().utc_offset
    }
    fn revealed(&self) -> &HashSet<(Id, usize)> {
        &self.view().revealed
    }
    fn lookup_channel(&self, id: Id) -> Option<&Channel>;
    fn user_name(&self, id: Id) -> Option<String>;
    fn role_mention(&self, id: u64) -> Option<(String, Option<u32>, bool)>;
    fn mention_resolver(&self) -> impl MentionResolver + '_;
    fn fetch_thread(&mut self, id: Id, cx: &mut Context<Self>);
    fn observe_history(&mut self, id: Id, msgs: &[Message]);
    fn apply_read_mark(&mut self, id: Id, cx: &mut Context<Self>);
    fn restore_chat_position(&mut self, id: Id, cx: &mut Context<Self>) {
        crate::detached::restore(self, id, cx);
    }
    fn resume_pending_jump(&mut self, id: Id, cx: &mut Context<Self>);
    fn prepend_rows(&self, id: Id, n: usize, len: usize, cx: &mut Context<Self>) {
        crate::rows::prepend(&self.sidebar_lists().message_list, id, n, len, cx);
    }
    fn layout_inline(&self) -> bool {
        false
    }
    fn take_history(&mut self, id: Id) -> Option<ChannelMessages> {
        self.messages_mut().remove(&id)
    }
    fn history_channel_guild(&self, id: Id) -> Option<Id> {
        self.channel(id).and_then(|ch| ch.guild)
    }
    fn lurking(&self, guild: Id) -> bool;
    fn scroll_positions(&mut self) -> &mut HashMap<Id, ScrollPosition> {
        &mut self.nav_mut().scroll_positions
    }
    fn save_nav_prefs(&mut self);
    fn set_chat_at_bottom(&mut self, at: bool) {
        self.chat_mut().at_bottom = at;
    }
    fn clear_new_messages(&mut self) {
        self.chat_mut().new_messages = None;
    }
    fn render_row(&self, m: &Message, prev: Option<&Message>) -> RenderedMessage;
    fn insert_latest(&mut self, id: Id, page: Vec<Message>, cx: &mut Context<Self>);
    fn flash(&mut self, id: Id, cx: &mut Context<Self>);
    fn mark_selected_read(&mut self, cx: &mut Context<Self>);
    fn history_failed(&mut self, cx: &mut Context<Self>);
    fn is_detached(&self) -> bool {
        crate::detached::is_detached(self)
    }
    fn persist_chat_position(&mut self) {
        crate::detached::persist(self);
    }
    fn remember_chat_position(&mut self) {
        crate::detached::remember(self);
    }
    fn jump_around(&mut self, channel: Id, id: Id, cx: &mut Context<Self>) {
        crate::detached::jump_around(self, channel, id, cx);
    }
    fn leave_detached(&mut self, cx: &mut Context<Self>) -> bool {
        crate::detached::leave(self, cx)
    }
    fn detached_on_scroll(&mut self, ev: &gpui::ListScrollEvent, cx: &mut Context<Self>) {
        crate::detached::on_scroll(self, ev, cx);
    }
}

fn preload_off() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| std::env::var_os("PHX_NO_PRELOAD").is_some())
}

fn preloadable<H: HistoryHost>(app: &H, id: Id) -> bool {
    !preload_off()
        && app.selected_channel() != Some(id)
        && app.channel_kind(id).is_some_and(|k| matches!(k, ChannelKind::Text | ChannelKind::Announcement))
        && !app.history(id).is_some_and(|e| e.loaded_once || e.loading)
}

pub fn preload<H: HistoryHost>(app: &mut H, id: Id, cx: &mut Context<H>) {
    if !preloadable(app, id) {
        return;
    }
    app.history_entry(id).loading = true;
    app.load_first_page(id, cx);
    let evicted = PRELOADED.with_borrow_mut(|q| {
        q.retain(|c| *c != id);
        q.push_back(id);
        if q.len() > PRELOAD_CAP { q.pop_front() } else { None }
    });
    if let Some(old) = evicted
        && app.selected_channel() != Some(old)
        && !app.is_last_channel(old)
        && app.history(old).is_some_and(|e| !e.loading && !e.detached && e.msgs.len() <= 50)
    {
        app.drop_history(old);
    }
}

pub fn press_target<H: HistoryHost>(app: &mut H, key: Id, cx: &mut Context<H>) {
    if app.channel_kind(key).is_some() {
        preload(app, key, cx);
    } else if app.selected_guild() != Some(key)
        && let Some(id) = app.guild_target(Some(key))
    {
        preload(app, id, cx);
    }
}

#[derive(Default)]
pub struct PageResolver {
    pub users: HashMap<u64, String>,
    pub channels: HashMap<u64, String>,
    pub mention_channels: HashMap<u64, phoenix_text::markdown::MentionChannel>,
    pub roles: HashMap<u64, (String, Option<u32>, bool)>,
    pub sounds: HashMap<(u64, u64), SoundboardMention>,
    pub current_guild: Option<u64>,
    pub link_channels: HashMap<u64, phoenix_text::markdown::LinkChannel>,
    pub link_guilds: HashMap<u64, phoenix_text::markdown::LinkGuild>,
}

impl MentionResolver for PageResolver {
    fn user(&self, id: u64) -> Option<String> {
        self.users.get(&id).cloned()
    }
    fn channel(&self, id: u64) -> Option<String> {
        self.channels.get(&id).cloned()
    }
    fn mention_channel(&self, id: u64) -> Option<phoenix_text::markdown::MentionChannel> {
        self.mention_channels.get(&id).copied()
    }
    fn role(&self, id: u64) -> Option<String> {
        self.roles.get(&id).map(|r| r.0.clone())
    }
    fn role_color(&self, id: u64) -> Option<u32> {
        self.roles.get(&id).and_then(|r| r.1)
    }
    fn has_role(&self, id: u64) -> bool {
        self.roles.get(&id).is_some_and(|r| r.2)
    }
    fn current_guild(&self) -> Option<u64> {
        self.current_guild
    }
    fn link_channel(&self, id: u64) -> Option<phoenix_text::markdown::LinkChannel> {
        self.link_channels.get(&id).cloned()
    }
    fn link_guild(&self, id: u64) -> Option<phoenix_text::markdown::LinkGuild> {
        self.link_guilds.get(&id).cloned()
    }
    fn soundboard(&self, guild_id: u64, sound_id: u64) -> Option<SoundboardMention> {
        self.sounds.get(&(guild_id, sound_id)).or_else(|| self.sounds.get(&(0, sound_id))).cloned()
    }
}

pub fn link_ids(text: &str, guilds: &mut HashSet<u64>, channels: &mut HashSet<u64>) {
    for (i, _) in text.match_indices("https://") {
        if let Some(m) = phoenix_text::markdown::channel_link::match_url(&text[i..]) {
            if let Some(g) = m.guild {
                guilds.insert(g);
            }
            if let Some(c) = m.channel {
                channels.insert(c);
            }
        }
    }
}

pub fn mention_ids(text: &str, users: &mut HashSet<u64>, roles: &mut HashSet<u64>, channels: &mut HashSet<u64>) {
    for (i, _) in text.match_indices('<') {
        let rest = &text[i + 1..];
        let (set, body) = if let Some(b) = rest.strip_prefix("@&") {
            (&mut *roles, b)
        } else if let Some(b) = rest.strip_prefix("@!") {
            (&mut *users, b)
        } else if let Some(b) = rest.strip_prefix('@') {
            (&mut *users, b)
        } else if let Some(b) = rest.strip_prefix('#') {
            (&mut *channels, b)
        } else {
            continue;
        };
        let digits: &str = &body[..body.find(|c: char| !c.is_ascii_digit()).unwrap_or(body.len())];
        if body[digits.len()..].starts_with('>')
            && let Ok(id) = digits.parse()
        {
            set.insert(id);
        }
    }
}

struct MessagePageResolver<'a> {
    base: &'a PageResolver,
    sounds: &'a [phoenix_model::SoundboardSound],
}

impl MentionResolver for MessagePageResolver<'_> {
    fn user(&self, id: u64) -> Option<String> {
        self.base.user(id)
    }
    fn channel(&self, id: u64) -> Option<String> {
        self.base.channel(id)
    }
    fn mention_channel(&self, id: u64) -> Option<phoenix_text::markdown::MentionChannel> {
        self.base.mention_channel(id)
    }
    fn role(&self, id: u64) -> Option<String> {
        self.base.role(id)
    }
    fn role_color(&self, id: u64) -> Option<u32> {
        self.base.role_color(id)
    }
    fn has_role(&self, id: u64) -> bool {
        self.base.has_role(id)
    }
    fn current_guild(&self) -> Option<u64> {
        self.base.current_guild()
    }
    fn link_channel(&self, id: u64) -> Option<phoenix_text::markdown::LinkChannel> {
        self.base.link_channel(id)
    }
    fn link_guild(&self, id: u64) -> Option<phoenix_text::markdown::LinkGuild> {
        self.base.link_guild(id)
    }
    fn soundboard(&self, guild_id: u64, sound_id: u64) -> Option<SoundboardMention> {
        self.sounds
            .iter()
            .find(|s| s.id.0 == sound_id && (guild_id == 0 || s.guild.is_none_or(|g| g.0 == guild_id)))
            .map(|sound| SoundboardMention {
                name: sound.name.as_ref().map(ToString::to_string).filter(|n| !n.is_empty()).unwrap_or_else(|| "Unknown".into()),
                emoji_name: sound.emoji_name.as_ref().map(ToString::to_string),
            })
            .or_else(|| self.base.soundboard(guild_id, sound_id))
    }
}

pub fn render_page(
    msgs: &[Message],
    resolver: &PageResolver,
    me: Id,
    utc_offset: i64,
    revealed: &HashSet<(Id, usize)>,
) -> Vec<RenderedMessage> {
    (0..msgs.len())
        .map(|i| {
            let (m, prev) = (&msgs[i], i.checked_sub(1).map(|p| &msgs[p]));
            let message_resolver = MessagePageResolver {
                base: resolver,
                sounds: &m.soundboard_sounds,
            };
            let rev = |s: usize| revealed.contains(&(m.id, s));
            let (parsed, blocks, mentions_me, preview, preview_mentions) = richtext::build(&m.content, &message_resolver, me, &rev);
            RenderedMessage {
                group_start: grouping::starts_group(prev, m, utc_offset),
                day_divider: (prev.is_none() || grouping::day_divider(prev, m, utc_offset))
                    .then(|| format_day(m.timestamp)),
                time_full: format_time_full(m.timestamp),
                time_short: format_time_short(m.timestamp),
                blocks,
                mentions_me,
                preview,
                preview_mentions,
                parsed,
            }
        })
        .collect()
}


pub fn unknown_channel_mentions<H: HistoryHost>(app: &H, msgs: &[Message]) -> Vec<u64> {
    let (mut u, mut r, mut c) = (HashSet::new(), HashSet::new(), HashSet::new());
    for m in msgs {
        mention_ids(&m.content, &mut u, &mut r, &mut c);
    }
    let mut out: Vec<u64> = c.into_iter().filter(|id| app.lookup_channel(Id(*id)).is_none()).collect();
    out.sort_unstable();
    out
}

pub fn fetch_mentioned_channels<H: HistoryHost>(app: &mut H, msgs: &[Message], cx: &mut Context<H>) {
    let ids: Vec<u64> = unknown_channel_mentions(app, msgs).into_iter().filter(|id| ASKED_CHANNELS.with(|a| a.borrow_mut().insert(*id))).take(5).collect();
    for id in ids {
        app.fetch_thread(Id(id), cx);
    }
}

pub fn on_refresh<H: HistoryHost>(app: &mut H, channel: Id, messages: Vec<Message>, cx: &mut Context<H>) {
    refresh_when_idle(app, channel, messages, 0, cx);
}

fn refresh_when_idle<H: HistoryHost>(app: &mut H, channel: Id, messages: Vec<Message>, tries: u8, cx: &mut Context<H>) {
    if !app.history(channel).is_some_and(|e| e.msgs.len() <= 50) {
        return;
    }
    let e = app.history_entry(channel);
    if !e.loaded_once || e.loading {
        if tries < 40 {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
                let _ = this.update(cx, |a, cx| refresh_when_idle(a, channel, messages, tries + 1, cx));
            })
            .detach();
        }
        return;
    }
    e.loading = true;
    cx.spawn(async move |this, cx| {
        let laid = layout(&this, cx, messages).await;
        let _ = this.update(cx, |a, cx| {
            if !a.history(channel).is_some_and(|e| e.loading) {
                return;
            }
            let small = a.history(channel).is_some_and(|e| e.msgs.len() <= 50);
            match laid {
                Some((msgs, rendered)) if small => replace_page(a, channel, msgs, rendered, cx),
                _ => a.history_entry(channel).loading = false,
            }
        });
    })
    .detach();
}

fn replace_page<H: HistoryHost>(app: &mut H, channel: Id, msgs: Vec<Message>, rendered: Vec<RenderedMessage>, cx: &mut Context<H>) {
    let anchor = (app.selected_channel() == Some(channel) && !app.chat_at_bottom()).then(|| {
        let top = app.message_list().logical_scroll_top();
        let id = top.item_ix.checked_sub(1).and_then(|i| app.history(channel)?.msgs.get(i).map(|m| m.id));
        (id, top.offset_in_item)
    });
    insert_first_page(app, channel, msgs, rendered, cx);
    if let Some((Some(id), offset_in_item)) = anchor
        && let Some(ix) = app.history(channel).and_then(|e| e.index_of(id))
    {
        app.message_list().scroll_to(ListOffset { item_ix: ix + 1, offset_in_item });
    }
}

fn layout_inputs<H: HistoryHost>(app: &H, msgs: &[Message]) -> (PageResolver, Id, i64, HashSet<(Id, usize)>) {
    let rev: HashSet<(Id, usize)> = app.revealed().iter().filter(|(m, _)| msgs.iter().any(|x| x.id == *m)).copied().collect();
    (page_resolver(app, msgs), app.my_id(), app.utc_offset(), rev)
}

async fn layout<H: HistoryHost>(this: &WeakEntity<H>, cx: &mut AsyncApp, msgs: Vec<Message>) -> Option<(Vec<Message>, Vec<RenderedMessage>)> {
    let ((resolver, me, off, revealed), inline) = this.update(cx, |a, _| (layout_inputs(a, &msgs), a.layout_inline())).ok()?;
    if inline {
        let r = render_page(&msgs, &resolver, me, off, &revealed);
        return Some((msgs, r));
    }
    let t0 = std::time::Instant::now();
    let (tx, rx) = futures::channel::oneshot::channel();
    let job = move || {
        let r = render_page(&msgs, &resolver, me, off, &revealed);
        let _ = tx.send((msgs, r));
    };
    std::thread::Builder::new().name("phoenix-layout".into()).spawn(job).ok()?;
    let out = rx.await.ok()?;
    phoenix_base::perf::span("page_layout_bg", t0);
    Some(out)
}

pub fn page_resolver<H: HistoryHost>(app: &H, msgs: &[Message]) -> PageResolver {
    let (mut u, mut r, mut c) = (HashSet::new(), HashSet::new(), HashSet::new());
    let (mut link_g, mut link_c) = (HashSet::new(), HashSet::new());
    for m in msgs {
        mention_ids(&m.content, &mut u, &mut r, &mut c);
        link_ids(&m.content, &mut link_g, &mut link_c);
    }
    let guild = msgs.first().and_then(|m| app.lookup_channel(m.channel)).and_then(|c| c.guild);
    let resolver = app.mention_resolver();
    let mut out = PageResolver {
        current_guild: guild.map(|g| g.0).or_else(|| resolver.current_guild()),
        ..PageResolver::default()
    };
    for id in u {
        let nick = app.member_nick_in(guild, Id(id)).map(|n| n.to_string());
        if let Some(name) = nick.or_else(|| app.user_name(Id(id))) {
            out.users.insert(id, name);
        }
    }
    for id in c {
        if let Some(ch) = app.lookup_channel(Id(id)) {
            out.channels.insert(id, ch.name.to_string());
        }
        if let Some(mc) = resolver.mention_channel(id) {
            out.mention_channels.insert(id, mc);
        }
    }
    for id in r {
        if let Some(role) = app.role_mention(id) {
            out.roles.insert(id, role);
        }
    }
    for id in link_c {
        if let Some(ch) = resolver.link_channel(id) {
            if let Some(g) = ch.guild {
                link_g.insert(g);
            }
            out.link_channels.insert(id, ch);
        }
    }
    for id in link_g {
        if let Some(g) = resolver.link_guild(id) {
            out.link_guilds.insert(id, g);
        }
    }
    out
}

fn finish_first_page<H: HistoryHost>(a: &mut H, id: Id, loaded: bool, msgs: Vec<Message>, rendered: Vec<RenderedMessage>, cx: &mut Context<H>) {
    if loaded {
        a.observe_history(id, &msgs);
    }
    insert_first_page(a, id, msgs, rendered, cx);
    a.apply_read_mark(id, cx);
    if loaded {
        a.restore_chat_position(id, cx);
    }
}

pub fn fill_from_page<H: HistoryHost>(app: &mut H, id: Id, cx: &mut Context<H>) {
    let Some(msgs) = app.history_backend().fresh_page(id) else { return };
    let (resolver, me, off, revealed) = layout_inputs(app, &msgs);
    let rendered = render_page(&msgs, &resolver, me, off, &revealed);
    app.observe_history(id, &msgs);
    insert_first_page(app, id, msgs, rendered, cx);
}

pub fn load_first_page<H: HistoryHost>(app: &H, id: Id, cx: &mut Context<H>) {
    let fut = app.history_backend().load_messages(id, None, 50);
    cx.spawn(async move |this, cx| {
        let res = fut.await;
        if this.update(cx, |a, _| a.history(id).is_some_and(|e| e.loaded_once)).unwrap_or(false) {
            return;
        }
        let loaded = res.is_ok();
        let on_screen = this.update(cx, |a, _| a.selected_channel() == Some(id)).unwrap_or(false);
        let msgs = match res {
            Ok(m) => m,
            Err(_) if !on_screen => {
                let _ = this.update(cx, |a, _| {
                    if a.history(id).is_some_and(|e| !e.loaded_once) {
                        a.history_entry(id).loading = false;
                    }
                });
                return;
            }
            Err(_) => Vec::new(),
        };
        if on_screen {
            let Ok((resolver, me, off, revealed)) = this.update(cx, |a, _| layout_inputs(a, &msgs)) else {
                return;
            };
            let rendered = render_page(&msgs, &resolver, me, off, &revealed);
            let _ = this.update(cx, |a, cx| finish_first_page(a, id, loaded, msgs, rendered, cx));
            return;
        }
        let Some((msgs, rendered)) = layout(&this, cx, msgs).await else { return };
        let _ = this.update(cx, |a, cx| {
            if !a.history(id).is_some_and(|e| e.loaded_once) {
                finish_first_page(a, id, loaded, msgs, rendered, cx);
            }
        });
    })
    .detach();
}

pub fn load_older<H: HistoryHost>(app: &mut H, cx: &mut Context<H>) {
    let Some(id) = app.selected_channel() else { return };
    let Some(entry) = app.history(id) else { return };
    if entry.loading || entry.reached_start || !entry.loaded_once {
        return;
    }
    let before = entry.msgs.first().map(|m| m.id);
    app.history_entry(id).loading = true;
    let fut = app.history_backend().load_messages(id, before, 50);
    cx.spawn(async move |this, cx| {
        let msgs = fut.await.unwrap_or_default();
        let laid = if msgs.is_empty() { Some((msgs, Vec::new())) } else { layout(&this, cx, msgs).await };
        let _ = this.update(cx, |a, cx| match laid {
            Some((msgs, rendered)) => insert_older(a, id, msgs, rendered, cx),
            None => {
                if a.history(id).is_some() {
                    a.history_entry(id).loading = false;
                }
            }
        });
    })
    .detach();
}

fn insert_older<H: HistoryHost>(app: &mut H, ch: Id, page: Vec<Message>, mut rendered: Vec<RenderedMessage>, cx: &mut Context<H>) {
    if app.history(ch).is_none() {
        return;
    }
    let off = app.utc_offset();
    let entry = app.history_entry(ch);
    entry.loading = false;
    if page.len() < 50 {
        entry.reached_start = true;
    }
    let n = page.len();
    let mut all = page;
    all.extend(std::mem::take(&mut entry.msgs));
    rendered.append(&mut entry.rendered);
    if n > 0
        && let (Some(prev), Some(m), Some(r)) = (all.get(n - 1), all.get(n), rendered.get_mut(n))
    {
        r.group_start = grouping::starts_group(Some(prev), m, off);
        r.day_divider = grouping::day_divider(Some(prev), m, off).then(|| format_day(m.timestamp));
    }
    entry.msgs = all;
    entry.rendered = rendered;
    let len = entry.msgs.len();
    if app.selected_channel() == Some(ch) {
        app.prepend_rows(ch, n, len, cx);
    }
    app.resume_pending_jump(ch, cx);
    cx.notify();
}

fn insert_first_page<H: HistoryHost>(app: &mut H, ch: Id, page: Vec<Message>, rendered: Vec<RenderedMessage>, cx: &mut Context<H>) {
    phoenix_base::perf::channel_messages_ready(ch.0, "load");
    let unknown = !unknown_channel_mentions(app, &page).is_empty();
    let msgs = if unknown { page.clone() } else { Vec::new() };
    let entry = app.history_entry(ch);
    entry.loading = false;
    entry.loaded_once = true;
    entry.reached_start = page.len() < 50;
    entry.msgs = page;
    entry.rendered = rendered;
    let len = entry.msgs.len();
    if app.selected_channel() == Some(ch) {
        app.message_list().reset(len + 1);
    }
    if unknown {
        fetch_mentioned_channels(app, &msgs, cx);
    }
    app.resume_pending_jump(ch, cx);
    cx.notify();
}
