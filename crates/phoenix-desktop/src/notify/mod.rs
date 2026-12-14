use std::{
    collections::HashSet,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use phoenix_api::{Cache, models as api};
use serde_json::Value;

pub use phoenix_backend::saved_reminders as reminders;

pub mod content;
#[cfg(target_os = "linux")]
pub mod dbus;
pub mod restricted;
#[cfg(windows)]
pub mod windows;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Channel(u64),
    Message(u64, u64),
    Voice(u64),
    Event(u64, u64),
    Pending(u64),
    Dm(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub tag: u64,
    pub title: String,
    pub body: String,
    pub icon: Option<String>,
    pub round: bool,
    pub target: Target,
}

use content::Lookup;
pub use phoenix_backend::types::notify_prefs::{ChannelPrefs, GuildPrefs, Level, NotifyPrefs, mute_now};
use phoenix_backend::types::notify_prefs::snowflake;

static ENABLED: AtomicBool = AtomicBool::new(true);

pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}
static LIVE: AtomicBool = AtomicBool::new(false);

pub fn go_live() {
    LIVE.store(true, Ordering::Relaxed);
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThreadFacts {
    pub joined_flags: Option<u64>,
    pub muted: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MessageFacts {
    pub guild: Option<u64>,
    pub channel: u64,
    pub parent: Option<u64>,
    pub from_me: bool,
    pub mentions_me: bool,
    pub mentions_everyone: bool,
    pub mentions_my_role: bool,
    pub suppressed: bool,
    pub self_mentionable: bool,
    pub spammer: bool,
    pub blocked: bool,
    pub message_request: bool,
    pub thread: Option<ThreadFacts>,
    pub grandparent: Option<u64>,
    pub voice_text: bool,
    pub in_voice: bool,
}

pub fn should_notify(p: &NotifyPrefs, f: &MessageFacts) -> bool {
    if f.from_me || f.message_request {
        return false;
    }
    if p.allow_no_messages(f.guild, f.channel, f.parent) {
        return false;
    }
    let Some(g) = f.guild else {
        return true;
    };
    if p.resolved_level(f.guild, f.channel, f.parent) == Level::All {
        return true;
    }
    let gp = p.guild(Some(g));
    f.mentions_me || (f.mentions_everyone && !gp.suppress_everyone) || (f.mentions_my_role && !gp.suppress_roles)
}

pub const SUPPRESS_NOTIFICATIONS: u64 = 1 << 12;
pub const SPAMMER: u64 = 1 << 20;
pub use phoenix_backend::types::notify_prefs::{MESSAGES_FAVORITED, NEW_FORUM_THREADS_OFF, NEW_FORUM_THREADS_ON, OPT_IN_CHANNELS_ON, OPT_IN_ENABLED};
const EVENT_NOTIF_START: u64 = 1;
const ACTIVITY_PLAYING: u64 = 0;
const EVENT_ENTITY_STAGE: u64 = 1;
const EVENT_ENTITY_VOICE: u64 = 2;
const EVENT_ENTITY_EXTERNAL: u64 = 3;
const TH_ALL: u64 = 2;
const TH_MENTIONS: u64 = 4;
const TH_NONE: u64 = 8;

pub fn thread_level(p: &NotifyPrefs, f: &MessageFacts, t: ThreadFacts) -> Level {
    let Some(flags) = t.joined_flags else { return Level::Nothing };
    if flags & TH_ALL != 0 {
        return Level::All;
    }
    if flags & TH_MENTIONS != 0 {
        return Level::Mentions;
    }
    if flags & TH_NONE != 0 {
        return Level::Nothing;
    }
    let Some(parent) = f.parent else { return Level::Nothing };
    if p.is_guild_or_category_or_channel_muted(f.guild, parent, f.grandparent) {
        return Level::Nothing;
    }
    match p.resolved_level(f.guild, parent, f.grandparent) {
        Level::Nothing => Level::Nothing,
        Level::Mentions => Level::Mentions,
        _ => Level::All,
    }
}

pub fn show_message(p: &NotifyPrefs, f: &MessageFacts, c: &crate::sounds::MessageCtx) -> bool {
    if f.suppressed || f.spammer || f.blocked || f.message_request || c.dnd || c.quiet {
        return false;
    }
    if f.from_me && !f.self_mentionable {
        return false;
    }
    if c.focused && c.viewing(f.channel) {
        return false;
    }
    if p.allow_no_messages(f.guild, f.channel, f.parent) {
        return false;
    }
    if let Some(t) = f.thread {
        if t.muted {
            return false;
        }
        return match thread_level(p, f, t) {
            Level::Nothing => false,
            Level::All => true,
            _ => f.mentions_me || f.mentions_everyone || f.mentions_my_role,
        };
    }
    let all = p.resolved_level(f.guild, f.channel, f.parent) == Level::All;
    if all && (!f.voice_text || f.in_voice) {
        return true;
    }
    let gp = p.guild(f.guild);
    f.mentions_me || (f.mentions_everyone && !gp.suppress_everyone) || (f.mentions_my_role && !gp.suppress_roles)
}

fn blocked_user(cache: &Cache, user: api::Snowflake) -> bool {
    cache.relationships().iter().any(|r| {
        (matches!(r.kind, api::RelationshipType::Blocked) || r.user_ignored)
            && r.user.as_ref().map(|u| u.id).or(r.user_id).unwrap_or(r.id) == user
    })
}

fn leaderboard_users(m: &api::Message) -> Vec<api::Snowflake> {
    let Some(board) = m.guild_space_data.as_ref().and_then(|d| d.get("leaderboard")) else { return Vec::new() };
    ["user_id", "secondary_user_id"].iter().filter_map(|k| snowflake(board.get(*k))).map(api::Snowflake).collect()
}

pub fn facts(cache: &Cache, me: api::Snowflake, m: &api::Message) -> MessageFacts {
    let mut chan = cache.channel(m.channel_id);
    if m.kind == api::MessageType::ThreadStarterMessage
        && let Some(p) = chan.as_ref().and_then(|c| c.parent_id).and_then(|p| cache.channel(p))
    {
        chan = Some(p);
    }
    let guild = m.guild_id.or_else(|| chan.as_ref().and_then(|c| c.guild_id));
    let my_roles = guild.and_then(|g| cache.member(g, me)).map(|mb| mb.roles.clone()).unwrap_or_default();
    let parent = chan.as_ref().and_then(|c| c.parent_id);
    let thread = chan.as_ref().filter(|c| c.kind.is_thread()).map(|c| ThreadFacts {
        joined_flags: c.member.as_ref().map(|v| v.get("flags").and_then(Value::as_u64).unwrap_or(0)),
        muted: c.member.as_ref().is_some_and(mute_now),
    });
    let grandparent = thread.and(parent).and_then(|p| cache.channel(p)).and_then(|p| p.parent_id).map(|p| p.0);
    let voice_text = chan.as_ref().is_some_and(|c| c.kind.is_voice());
    let in_voice = voice_text && cache.voice_states(guild).iter().any(|v| v.user_id == me && v.channel_id == Some(m.channel_id));
    MessageFacts {
        guild: guild.map(|g| g.0),
        channel: chan.as_ref().map(|c| c.id.0).unwrap_or(m.channel_id.0),
        parent: parent.map(|p| p.0),
        from_me: m.author.id == me,
        mentions_me: m.mentions.iter().any(|u| u.user.id == me),
        mentions_everyone: m.mention_everyone,
        mentions_my_role: m.mention_roles.iter().any(|r| my_roles.contains(r)),
        suppressed: m.flags & SUPPRESS_NOTIFICATIONS != 0,
        self_mentionable: m.kind == api::MessageType::PollResult,
        spammer: m.author.public_flags.unwrap_or(0) & SPAMMER != 0,
        blocked: blocked_user(cache, m.author.id)
            || m.interaction_metadata.as_ref().and_then(|i| i.user.as_ref()).is_some_and(|u| blocked_user(cache, u.id))
            || leaderboard_users(m).into_iter().any(|u| blocked_user(cache, u)),
        message_request: chan.as_ref().is_some_and(|c| c.is_message_request && !c.is_spam),
        thread,
        grandparent,
        voice_text,
        in_voice,
    }
}

pub fn build(cache: &Cache, m: &api::Message) -> Option<Toast> {
    let look = content::CacheLookup { cache };
    let ch = cache.channel(m.channel_id)?;
    let chan = look.chan(&ch);
    let guild = m.guild_id.or(ch.guild_id).map(|g| g.0);
    let author = look.member_name(guild, &m.author);
    let member_avatar = m.member.as_ref().and_then(|mb| mb.avatar.clone()).or_else(|| guild.and_then(|g| cache.member(api::Snowflake(g), m.author.id)).and_then(|mb| mb.avatar.clone()));
    Some(Toast {
        tag: chan.id,
        title: content::title(&look, &author, &chan, m),
        body: if ch.flags & content::SPOILER_CHANNEL != 0 { content::spoiler_body(m) } else { content::body(&look, &chan, m)? },
        icon: Some(content::avatar_url(guild, &m.author, member_avatar.as_deref())),
        round: true,
        target: Target::Channel(chan.id),
    })
}

pub fn on_user_update(cache: &Cache, user: &api::User) {
    if let Some(schedule) = &user.restricted_schedule
        && cache.current_user().is_some_and(|u| u.id == user.id)
    {
        restricted::set(Some(schedule));
    }
}

pub fn gate_open() -> bool {
    let c = crate::sounds::message_ctx();
    enabled() && !c.dnd && !c.quiet
}

pub fn on_message(prefs: &NotifyPrefs, cache: &Cache, me: api::Snowflake, m: &api::Message) {
    if !enabled() {
        return;
    }
    let c = crate::sounds::message_ctx();
    let f = facts(cache, me, m);
    if !show_message(prefs, &f, &c) {
        return;
    }
    if let Some(t) = build(cache, m) {
        show(t);
    }
}

static OUTGOING: Mutex<Option<HashSet<u64>>> = Mutex::new(None);
static SEEN_STAGES: Mutex<Option<HashSet<u64>>> = Mutex::new(None);

fn outgoing() -> std::sync::MutexGuard<'static, Option<HashSet<u64>>> {
    OUTGOING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn seen_stages() -> std::sync::MutexGuard<'static, Option<HashSet<u64>>> {
    SEEN_STAGES.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn rel_user(r: &api::Relationship) -> u64 {
    r.user.as_ref().map(|u| u.id).or(r.user_id).unwrap_or(r.id).0
}

pub fn on_ready(cache: &Cache) {
    restricted::set(cache.current_user().and_then(|u| u.restricted_schedule.clone()).as_ref());
    let set = cache.relationships().iter().filter(|r| matches!(r.kind, api::RelationshipType::OutgoingRequest)).map(|r| rel_user(r)).collect();
    *outgoing() = Some(set);
    *seen_stages() = Some(cache.guilds().iter().flat_map(|g| g.stage_instances.iter().filter_map(|i| snowflake(i.get("id")))).collect());
}

fn guild_icon_url(guild_id: u64, icon: Option<&str>) -> Option<String> {
    icon.map(|h| format!("https://cdn.discordapp.com/icons/{guild_id}/{h}.png?size=128"))
}

fn in_voice_channel(cache: &Cache, me: api::Snowflake, guild: u64, channel: u64) -> bool {
    cache.voice_states(Some(api::Snowflake(guild))).iter().any(|v| v.user_id == me && v.channel_id == Some(api::Snowflake(channel)))
}

fn can_connect(cache: &Cache, channel: u64) -> bool {
    cache.permissions_in(api::Snowflake(channel)).contains(api::Permissions::CONNECT | api::Permissions::VIEW_CHANNEL)
}

fn guild_user_allowed(prefs: &NotifyPrefs, cache: &Cache, me: api::Snowflake, user: &api::User, ch: &api::Channel, check_no_messages: bool) -> bool {
    if user.public_flags.unwrap_or(0) & SPAMMER != 0 || user.id == me || blocked_user(cache, user.id) {
        return false;
    }
    !check_no_messages || !prefs.allow_no_messages(ch.guild_id.map(|g| g.0), ch.id.0, ch.parent_id.map(|p| p.0))
}

pub fn thread_create_toast(prefs: &NotifyPrefs, cache: &Cache, me: api::Snowflake, ch: &api::Channel, c: &crate::sounds::MessageCtx) -> Option<Toast> {
    if !ch.newly_created || c.dnd || c.quiet {
        return None;
    }
    let parent_id = ch.parent_id?;
    let parent = cache.channel(parent_id)?;
    if !matches!(parent.kind, api::ChannelType::GuildForum | api::ChannelType::GuildMedia) {
        return None;
    }
    let owner = cache.user(ch.owner_id?)?;
    if !guild_user_allowed(prefs, cache, me, &owner, &parent, false) {
        return None;
    }
    let guild_id = parent.guild_id.or(ch.guild_id)?;
    let parent_cat = parent.parent_id.map(|p| p.0);
    if prefs.is_guild_or_category_or_channel_muted(Some(guild_id.0), parent_id.0, parent_cat) {
        return None;
    }
    if c.focused && c.viewing(parent_id.0) {
        return None;
    }
    if !prefs.new_forum_threads_created(Some(guild_id.0), parent_id.0, parent_cat) {
        return None;
    }
    let guild = cache.guild(guild_id)?;
    let look = content::CacheLookup { cache };
    let author = look.member_name(Some(guild_id.0), &owner);
    Some(Toast {
        tag: ch.id.0,
        title: phoenix_i18n::t!("notif.thread_title", guild = guild.properties.name, channel = parent.display_name()).to_string(),
        body: phoenix_i18n::t!("notif.thread_body", channel = ch.display_name(), username = author).to_string(),
        icon: Some(content::avatar_url(None, &owner, None)),
        round: true,
        target: Target::Channel(ch.id.0),
    })
}

pub fn on_thread_create(prefs: &NotifyPrefs, cache: &Cache, me: api::Snowflake, ch: &api::Channel) {
    if !enabled() {
        return;
    }
    let c = crate::sounds::message_ctx();
    if let Some(t) = thread_create_toast(prefs, cache, me, ch, &c) {
        show(t);
    }
}

pub fn scheduled_event_toast(cache: &Cache, me: api::Snowflake, data: &Value) -> Option<Toast> {
    if data.get("notification_type").and_then(Value::as_u64) != Some(EVENT_NOTIF_START) {
        return None;
    }
    let event_id = snowflake(data.get("id"))?;
    let guild_id = snowflake(data.get("guild_id"))?;
    let topic = data.get("name").and_then(Value::as_str).unwrap_or("");
    let entity_type = data.get("entity_type").and_then(Value::as_u64)?;
    match entity_type {
        EVENT_ENTITY_STAGE | EVENT_ENTITY_VOICE => {
            let channel_id = snowflake(data.get("channel_id"))?;
            if in_voice_channel(cache, me, guild_id, channel_id) {
                return None;
            }
            cache.channel(api::Snowflake(channel_id))?;
            let guild = cache.guild(api::Snowflake(guild_id))?;
            let host = cache.user(api::Snowflake(snowflake(data.get("host_id"))?))?;
            if !can_connect(cache, channel_id) {
                return None;
            }
            let username = content::CacheLookup { cache }.member_name(Some(guild_id), &host);
            Some(Toast {
                tag: event_id,
                title: phoenix_i18n::t!("notif.event_title", guild = guild.properties.name).to_string(),
                body: phoenix_i18n::t!("notif.event_body", topic = topic, username = username).to_string(),
                icon: guild_icon_url(guild_id, guild.properties.icon.as_deref()),
                round: false,
                target: Target::Voice(channel_id),
            })
        }
        EVENT_ENTITY_EXTERNAL => {
            let guild = cache.guild(api::Snowflake(guild_id))?;
            Some(Toast {
                tag: event_id,
                title: phoenix_i18n::t!("notif.event_title", guild = guild.properties.name).to_string(),
                body: phoenix_i18n::t!("notif.event_body_external", topic = topic).to_string(),
                icon: guild_icon_url(guild_id, guild.properties.icon.as_deref()),
                round: false,
                target: Target::Event(guild_id, event_id),
            })
        }
        _ => None,
    }
}

pub fn on_scheduled_event_update(cache: &Cache, me: api::Snowflake, data: &Value) {
    if gate_open()
        && let Some(t) = scheduled_event_toast(cache, me, data)
    {
        show(t);
    }
}

pub fn stage_instance_toast(prefs: &NotifyPrefs, cache: &Cache, me: api::Snowflake, data: &Value) -> Option<Toast> {
    if !data.get("send_start_notification").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    let id = snowflake(data.get("id"))?;
    let guild_id = snowflake(data.get("guild_id"))?;
    let channel_id = snowflake(data.get("channel_id"))?;
    if in_voice_channel(cache, me, guild_id, channel_id) {
        return None;
    }
    let guild = cache.guild(api::Snowflake(guild_id))?;
    let ch = cache.channel(api::Snowflake(channel_id))?;
    let host = cache.user(api::Snowflake(snowflake(data.get("host_id"))?))?;
    if !guild_user_allowed(prefs, cache, me, &host, &ch, true) || !can_connect(cache, channel_id) {
        return None;
    }
    let topic = data.get("topic").and_then(Value::as_str).unwrap_or("");
    let username = content::CacheLookup { cache }.member_name(Some(guild_id), &host);
    Some(Toast {
        tag: id,
        title: phoenix_i18n::t!("notif.stage_title", guild = guild.properties.name).to_string(),
        body: phoenix_i18n::t!("notif.stage_body", username = username, topic = topic).to_string(),
        icon: guild_icon_url(guild_id, guild.properties.icon.as_deref()),
        round: false,
        target: Target::Voice(channel_id),
    })
}

pub fn on_stage_instance_update(prefs: &NotifyPrefs, cache: &Cache, me: api::Snowflake, data: &Value) {
    if !gate_open() {
        return;
    }
    let Some(id) = snowflake(data.get("id")) else { return };
    if seen_stages().as_ref().is_some_and(|s| s.contains(&id)) {
        return;
    }
    if let Some(t) = stage_instance_toast(prefs, cache, me, data) {
        seen_stages().get_or_insert_with(HashSet::new).insert(id);
        show(t);
    }
}

pub fn on_stage_instance_delete(data: &Value) {
    if let Some(id) = snowflake(data.get("id"))
        && let Some(s) = seen_stages().as_mut()
    {
        s.remove(&id);
    }
}

pub fn reminder_toast(cache: &Cache, r: &reminders::Entry) -> Option<Toast> {
    let msg = r.message.as_ref()?;
    let ch = cache.channel(api::Snowflake(r.channel))?;
    let look = content::CacheLookup { cache };
    let chan = look.chan(&ch);
    let guild = ch.guild_id.or(msg.guild_id).map(|g| g.0);
    let member_avatar = msg
        .member
        .as_ref()
        .and_then(|mb| mb.avatar.clone())
        .or_else(|| guild.and_then(|g| cache.member(api::Snowflake(g), msg.author.id)).and_then(|mb| mb.avatar.clone()));
    Some(Toast {
        tag: msg.id.0,
        title: phoenix_i18n::t!("notif.reminder_title").to_string(),
        body: content::body(&look, &chan, msg)?,
        icon: Some(content::avatar_url(guild, &msg.author, member_avatar.as_deref())),
        round: true,
        target: Target::Message(ch.id.0, msg.id.0),
    })
}

pub fn on_reminder_due(cache: &Cache, r: &reminders::Entry) {
    if gate_open()
        && let Some(t) = reminder_toast(cache, r)
    {
        show(t);
    }
}

pub fn activity_start_toast(cache: &Cache, data: &Value) -> Option<Toast> {
    let activity = data.get("activity")?;
    if activity.get("type").and_then(Value::as_u64) != Some(ACTIVITY_PLAYING) {
        return None;
    }
    let uid = snowflake(data.get("user_id"))?;
    let user = cache.user(api::Snowflake(uid))?;
    let game = activity.get("name").and_then(Value::as_str).unwrap_or("");
    Some(Toast {
        tag: uid,
        title: phoenix_i18n::t!("notif.activity_title").to_string(),
        body: phoenix_i18n::t!("notif.activity_body", username = user.display_name(), game = game).to_string(),
        icon: Some(content::avatar_url(None, &user, None)),
        round: true,
        target: Target::Dm(uid),
    })
}

pub fn on_activity_start(cache: &Cache, data: &Value) {
    if gate_open()
        && let Some(t) = activity_start_toast(cache, data)
    {
        show(t);
        crate::sounds::play("message2", crate::sounds::VOLUME);
    }
}

pub fn relationship_toast(r: &api::Relationship, was_outgoing: bool) -> Option<Toast> {
    let user = r.user.as_ref()?;
    let (body, target) = match r.kind {
        api::RelationshipType::IncomingRequest if !r.user_ignored => (phoenix_i18n::t!("notif.friend_request"), Target::Pending(user.id.0)),
        api::RelationshipType::Friend if was_outgoing => (phoenix_i18n::t!("notif.friend_accepted"), Target::Dm(user.id.0)),
        _ => return None,
    };
    Some(Toast { tag: user.id.0, title: user.username.clone(), body: body.to_string(), icon: Some(content::avatar_url(None, user, None)), round: true, target })
}

pub fn on_relationship_add(r: &api::Relationship) {
    let id = rel_user(r);
    let was = {
        let mut g = outgoing();
        let set = g.get_or_insert_with(HashSet::new);
        let was = set.remove(&id);
        if matches!(r.kind, api::RelationshipType::OutgoingRequest) {
            set.insert(id);
        }
        was
    };
    if gate_open()
        && let Some(t) = relationship_toast(r, was)
    {
        show(t);
    }
}

pub fn on_relationship_remove(r: &api::Relationship) {
    if let Some(s) = outgoing().as_mut() {
        s.remove(&rel_user(r));
    }
}

pub fn on_ack(channel: u64) {
    let c = crate::sounds::message_ctx();
    if c.focused || c.selected != Some(channel) {
        clear(channel);
    }
}

static WAS_FOCUSED: AtomicBool = AtomicBool::new(true);

pub fn sync_focus(focused: bool, selected: Option<u64>) {
    let was = WAS_FOCUSED.swap(focused, Ordering::Relaxed);
    if focused
        && !was
        && let Some(ch) = selected
    {
        clear(ch);
    }
}

#[cfg(any(windows, test))]
pub(crate) fn prune_avatar_cache(dir: &std::path::Path, max_files: usize) {
    let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("png") {
                return None;
            }
            let m = e.metadata().ok()?;
            m.is_file().then(|| (m.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH), p))
        })
        .collect();
    if files.len() <= max_files {
        return;
    }
    files.sort_by_key(|(mtime, _)| *mtime);
    let excess = files.len() - max_files;
    for (_, p) in files.into_iter().take(excess) {
        let _ = std::fs::remove_file(p);
    }
}

pub fn show(t: Toast) {
    if !LIVE.load(Ordering::Relaxed) {
        return;
    }
    #[cfg(target_os = "linux")]
    let _ = dbus::send(dbus::Cmd::Show(t));
    #[cfg(windows)]
    std::thread::spawn(move || windows::show(&t));
    #[cfg(all(not(target_os = "linux"), not(windows)))]
    std::thread::spawn(move || {
        let mut n = notify_rust::Notification::new();
        n.appname("Discord Phoenix").icon(phoenix_base::APP_ID).summary(&t.title).body(&t.body);
        let _ = n.show();
    });
}

pub fn clear(tag: u64) {
    #[cfg(target_os = "linux")]
    let _ = dbus::send(dbus::Cmd::Close(tag));
    #[cfg(windows)]
    windows::clear(tag);
    #[cfg(not(any(target_os = "linux", windows)))]
    let _ = tag;
}

#[cfg(target_os = "linux")]
pub fn spawn<H: crate::host::DesktopHost>(cx: &mut gpui::App) {
    use futures::StreamExt;
    phoenix_backend::hooks::install(Box::new(Hooks));
    if std::env::var_os("PHOENIX_NO_NOTIFY").is_some() {
        return;
    }
    let (tx, mut rx) = futures::channel::mpsc::unbounded::<dbus::Click>();
    if !dbus::spawn(tx) {
        return;
    }
    cx.spawn(async move |cx| {
        while let Some(c) = rx.next().await {
            cx.update(|cx| on_click::<H>(c, cx));
        }
    })
    .detach();
}

#[cfg(not(target_os = "linux"))]
pub fn spawn<H: crate::host::DesktopHost>(cx: &mut gpui::App) {
    phoenix_backend::hooks::install(Box::new(Hooks));
    #[cfg(windows)]
    {
        use futures::StreamExt;
        windows::register();
        if std::env::var_os("PHOENIX_NO_NOTIFY").is_some() {
            return;
        }
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Target>();
        windows::install_click_tx(tx);
        cx.spawn(async move |cx| {
            while let Some(target) = rx.next().await {
                cx.update(|cx| open_target::<H>(target, cx));
            }
        })
        .detach();
    }
    #[cfg(not(windows))]
    let _ = cx;
}

#[cfg(any(target_os = "linux", windows))]
fn open_target<H: crate::host::DesktopHost>(target: Target, cx: &mut gpui::App) {
    crate::tray::activate(cx);
    let Some(app) = cx.try_global::<crate::tray::Target<H>>().and_then(|t| t.0.upgrade()) else { return };
    app.update(cx, |a, cx| a.open_notification(target, cx));
}

#[cfg(target_os = "linux")]
fn on_click<H: crate::host::DesktopHost>(c: dbus::Click, cx: &mut gpui::App) {
    if let Some(t) = c.token {
        crate::activation::provide(t);
    }
    open_target::<H>(c.target, cx);
}

pub fn collapse_sync_body(changed: impl IntoIterator<Item = (u64, u64, bool)>) -> Option<Value> {
    let mut guilds = serde_json::Map::new();
    for (guild, channel, collapsed) in changed {
        let g = guilds.entry(guild.to_string()).or_insert_with(|| serde_json::json!({ "channel_overrides": {} }));
        g["channel_overrides"][channel.to_string()] = serde_json::json!({ "collapsed": collapsed });
    }
    (!guilds.is_empty()).then(|| serde_json::json!({ "guilds": guilds }))
}

pub fn apply_server_collapse(local: &mut std::collections::HashSet<u64>, synced: &mut std::collections::HashSet<u64>, server: &std::collections::HashSet<u64>) -> bool {
    let added: Vec<u64> = server.difference(synced).copied().collect();
    let removed: Vec<u64> = synced.difference(server).copied().collect();
    for id in &added {
        local.insert(*id);
    }
    for id in &removed {
        local.remove(id);
    }
    *synced = server.clone();
    !(added.is_empty() && removed.is_empty())
}

struct Hooks;

impl phoenix_backend::hooks::GatewayHooks for Hooks {
    fn on_reminder_due(&self, cache: &Cache, entry: &reminders::Entry) {
        on_reminder_due(cache, entry);
    }

    fn on_gateway(&self, notify: &NotifyPrefs, cache: &Cache, me: api::Snowflake, ev: &phoenix_api::GatewayEvent) {
        use phoenix_api::GatewayEvent;
        match ev {
            GatewayEvent::MessageCreate(m) => {
                on_message(notify, cache, me, m);
                crate::sounds::on_message(notify, cache, me, m);
            }
            GatewayEvent::Unknown { name, data } if name == "GUILD_SCHEDULED_EVENT_UPDATE" => on_scheduled_event_update(cache, me, data),
            GatewayEvent::Unknown { name, data } if name == "STAGE_INSTANCE_UPDATE" => on_stage_instance_update(notify, cache, me, data),
            GatewayEvent::Unknown { name, data } if name == "STAGE_INSTANCE_DELETE" => on_stage_instance_delete(data),
            GatewayEvent::Unknown { name, data } if name == "ACTIVITY_START" => on_activity_start(cache, data),
            GatewayEvent::Unknown { name, data } if name == "SAVED_MESSAGE_CREATE" => reminders::on_saved_message_create(data),
            GatewayEvent::Unknown { name, data } if name == "SAVED_MESSAGE_DELETE" => reminders::on_saved_message_delete(data),
            GatewayEvent::ThreadCreate(ch) => on_thread_create(notify, cache, me, ch),
            GatewayEvent::Ready(_) => on_ready(cache),
            GatewayEvent::UserUpdate(u) => on_user_update(cache, u),
            GatewayEvent::RelationshipAdd(r) => on_relationship_add(r),
            GatewayEvent::RelationshipRemove(r) => on_relationship_remove(r),
            GatewayEvent::MessageAck(a) => on_ack(a.channel_id.0),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sounds::MessageCtx;
    use std::collections::HashMap;
    use serde_json::json;

    fn prefs() -> NotifyPrefs {
        NotifyPrefs::from_ready(Some(&json!({"entries": [
            {"guild_id": "1", "message_notifications": 0, "muted": false,
             "channel_overrides": [{"channel_id": "10", "muted": true, "message_notifications": 3},
                                   {"channel_id": "11", "muted": false, "message_notifications": 2}]},
            {"guild_id": "2", "message_notifications": 1, "muted": true, "suppress_everyone": true},
            {"guild_id": "3", "message_notifications": 1, "muted": true,
             "mute_config": {"end_time": "2000-01-01T00:00:00Z"}},
            {"guild_id": null, "channel_overrides": [{"channel_id": "50", "muted": true}]}
        ]})))
    }

    fn f(guild: Option<u64>, channel: u64) -> MessageFacts {
        MessageFacts { guild, channel, ..Default::default() }
    }

    fn ctx() -> MessageCtx {
        MessageCtx { focused: false, selected: None, sidebar: None, dnd: false, quiet: false }
    }

    #[test]
    fn client_message_rules() {
        let p = prefs();
        let c = ctx();
        let base = f(Some(1), 12);
        assert!(show_message(&p, &base, &c));
        assert!(!show_message(&p, &MessageFacts { suppressed: true, ..base }, &c), "@silent");
        assert!(!show_message(&p, &MessageFacts { blocked: true, ..base }, &c));
        assert!(!show_message(&p, &MessageFacts { spammer: true, ..base }, &c));
        assert!(!show_message(&p, &base, &MessageCtx { dnd: true, ..c }), "do not disturb");
        assert!(!show_message(&p, &base, &MessageCtx { quiet: true, ..c }), "quiet mode");
        assert!(!show_message(&p, &base, &MessageCtx { focused: true, selected: Some(12), ..c }), "viewing it");
        assert!(show_message(&p, &base, &MessageCtx { selected: Some(12), ..c }), "selected, window in the background");
        assert!(show_message(&p, &base, &MessageCtx { focused: true, selected: Some(13), ..c }));
        assert!(!show_message(&p, &base, &MessageCtx { focused: true, selected: Some(13), sidebar: Some(12), ..c }), "open in the thread side panel");
        assert!(show_message(&p, &base, &MessageCtx { focused: false, selected: Some(13), sidebar: Some(12), ..c }), "side panel, window in the background");
        assert!(!show_message(&p, &MessageFacts { from_me: true, ..base }, &c));
        assert!(show_message(&p, &MessageFacts { from_me: true, self_mentionable: true, ..base }, &c), "own poll result");
        assert!(!show_message(&p, &f(Some(1), 10), &c), "muted channel");
        assert!(!show_message(&p, &MessageFacts { parent: Some(10), ..f(Some(1), 99) }, &c), "muted category");
        assert!(!show_message(&p, &f(Some(2), 20), &c), "muted guild");
        assert!(!show_message(&p, &MessageFacts { mentions_me: true, ..f(Some(2), 20) }, &c), "mention in a muted guild");
        assert!(show_message(&p, &f(None, 40), &c), "dm");
        assert!(!show_message(&p, &f(None, 50), &c), "muted dm");
    }

    #[test]
    fn favourite_dms_read_the_favorited_override_flag_of_the_dm_settings() {
        let p = NotifyPrefs::from_ready(Some(&json!([
            {"guild_id": null, "channel_overrides": [{"channel_id": "60", "flags": 2048}, {"channel_id": "61", "flags": 4096}]},
            {"guild_id": "1", "channel_overrides": [{"channel_id": "62", "flags": 2048}]}
        ])));
        assert!(p.is_messages_favorite(60));
        assert!(!p.is_messages_favorite(61));
        assert!(!p.is_messages_favorite(62));
    }

    #[test]
    fn everyone_and_role_suppression() {
        let p = NotifyPrefs::from_ready(Some(&json!([
            {"guild_id": "1", "message_notifications": 1, "suppress_everyone": true, "suppress_roles": true},
            {"guild_id": "2", "message_notifications": 1}
        ])));
        let c = ctx();
        for (g, shown) in [(1, false), (2, true)] {
            let b = f(Some(g), 5);
            assert!(!show_message(&p, &b, &c), "mentions only");
            assert_eq!(show_message(&p, &MessageFacts { mentions_everyone: true, ..b }, &c), shown);
            assert_eq!(show_message(&p, &MessageFacts { mentions_my_role: true, ..b }, &c), shown);
            assert!(show_message(&p, &MessageFacts { mentions_me: true, ..b }, &c));
        }
    }

    #[test]
    fn voice_chat_and_threads() {
        let p = NotifyPrefs::from_ready(Some(&json!([{"guild_id": "1", "message_notifications": 0, "channel_overrides": [
            {"channel_id": "30", "message_notifications": 1},
            {"channel_id": "31", "muted": true}
        ]}])));
        let c = ctx();
        let v = MessageFacts { voice_text: true, ..f(Some(1), 4) };
        assert!(!show_message(&p, &v, &c), "voice chat only while connected");
        assert!(show_message(&p, &MessageFacts { in_voice: true, ..v }, &c));
        assert!(show_message(&p, &MessageFacts { mentions_me: true, ..v }, &c));
        let t = |flags: Option<u64>, parent: u64| MessageFacts { thread: Some(ThreadFacts { joined_flags: flags, muted: false }), parent: Some(parent), ..f(Some(1), 99) };
        assert!(!show_message(&p, &t(None, 20), &c), "not joined");
        assert!(show_message(&p, &t(Some(0), 20), &c), "inherits all messages");
        assert!(!show_message(&p, &t(Some(0), 30), &c), "parent set to mentions");
        assert!(show_message(&p, &MessageFacts { mentions_me: true, ..t(Some(0), 30) }, &c));
        assert!(show_message(&p, &t(Some(TH_ALL), 30), &c));
        assert!(!show_message(&p, &t(Some(TH_NONE), 20), &c));
        assert!(!show_message(&p, &t(Some(TH_ALL), 31), &c), "muted parent");
        let muted = MessageFacts { thread: Some(ThreadFacts { joined_flags: Some(TH_ALL), muted: true }), ..t(Some(TH_ALL), 20) };
        assert!(!show_message(&p, &muted, &c));
    }

    #[test]
    fn friend_request_toasts() {
        let u = api::User { id: api::Snowflake(7), username: "bob".into(), ..Default::default() };
        let r = |kind, ignored| api::Relationship { id: api::Snowflake(7), kind, user: Some(u.clone()), user_id: None, nickname: None, since: None, user_ignored: ignored, is_spam_request: false, note: None };
        let t = relationship_toast(&r(api::RelationshipType::IncomingRequest, false), false).unwrap();
        assert_eq!((t.tag, t.title.as_str(), t.target), (7, "bob", Target::Pending(7)));
        assert_eq!(t.body, phoenix_i18n::t!("notif.friend_request").to_string());
        assert!(relationship_toast(&r(api::RelationshipType::IncomingRequest, true), false).is_none(), "ignored user");
        assert!(relationship_toast(&r(api::RelationshipType::Friend, false), false).is_none());
        assert_eq!(relationship_toast(&r(api::RelationshipType::Friend, false), true).unwrap().target, Target::Dm(7));
        assert!(relationship_toast(&r(api::RelationshipType::OutgoingRequest, false), false).is_none());
    }

    #[test]
    fn levels_mutes_and_dms() {
        let p = prefs();
        assert!(should_notify(&p, &f(Some(1), 12)), "all messages");
        assert!(!should_notify(&p, &f(Some(1), 10)), "muted channel");
        assert!(!should_notify(&p, &MessageFacts { mentions_me: true, ..f(Some(1), 11) }), "channel set to nothing");
        assert!(!should_notify(&p, &f(Some(2), 20)), "muted guild");
        assert!(!should_notify(&p, &MessageFacts { mentions_me: true, ..f(Some(2), 20) }), "mention in muted guild");
        assert!(should_notify(&p, &f(Some(9), 1)), "unknown guild");
        assert!(should_notify(&p, &f(None, 40)), "dm");
        assert!(!should_notify(&p, &f(None, 50)), "muted dm");
        assert!(!should_notify(&p, &MessageFacts { from_me: true, ..f(None, 40) }));
        assert!(!should_notify(&p, &f(Some(3), 30)));
        assert!(should_notify(&p, &MessageFacts { mentions_my_role: true, ..f(Some(3), 30) }));
        assert!(!should_notify(&p, &MessageFacts { parent: Some(10), ..f(Some(1), 99) }));
    }

    #[test]
    fn guild_default_level_is_inherited() {
        let mut d = HashMap::new();
        d.insert(4, Level::Mentions);
        let mut p = NotifyPrefs::from_ready_with_defaults(Some(&json!([{"guild_id": "5", "muted": false}])), d);
        assert_eq!(p.resolved_level(Some(4), 1, None), Level::Mentions);
        assert!(p.header_bell_slashed(Some(4), 1, None));
        assert_eq!(p.resolved_level(Some(5), 1, None), Level::All);
        p.set_default(5, Level::Mentions);
        assert_eq!(p.resolved_level(Some(5), 1, None), Level::Mentions);
        p.set_default(4, Level::All);
        assert!(!p.header_bell_slashed(Some(4), 1, None));
        assert!(!p.header_bell_slashed(None, 1, None), "DMs have no bell");
    }

    #[test]
    fn category_override_and_mute_chain() {
        let p = NotifyPrefs::from_ready(Some(&json!({"entries": [
            {"guild_id": "1", "message_notifications": 0, "muted": false, "channel_overrides": [
                {"channel_id": "100", "muted": true, "message_notifications": 3},
                {"channel_id": "200", "muted": false, "message_notifications": 1},
                {"channel_id": "201", "muted": false, "message_notifications": 0},
                {"channel_id": "300", "muted": true, "mute_config": {"end_time": "2999-01-01T00:00:00Z"}}
            ]},
            {"guild_id": "2", "message_notifications": 0, "muted": true, "mute_config": {"end_time": null}}
        ]})));
        assert!(!p.is_channel_muted(Some(1), 101));
        assert!(p.is_category_muted(Some(1), Some(100)));
        assert!(p.is_guild_or_category_or_channel_muted(Some(1), 101, Some(100)));
        assert!(!p.header_bell_slashed(Some(1), 101, Some(100)));
        assert_eq!(p.resolved_level(Some(1), 202, Some(200)), Level::Mentions);
        assert!(p.header_bell_slashed(Some(1), 202, Some(200)));
        assert_eq!(p.resolved_level(Some(1), 201, Some(200)), Level::All);
        assert!(p.is_channel_muted(Some(1), 300));
        assert!(p.header_bell_slashed(Some(1), 300, None));
        assert!(p.is_guild_muted(Some(2)));
        assert!(p.is_guild_or_category_or_channel_muted(Some(2), 1, None));
        let mut q = p.clone();
        q.guilds.get_mut(&1).unwrap().channels.get_mut(&300).unwrap().until = Some(0);
        assert!(!q.is_channel_muted(Some(1), 300));
    }

    #[test]
    fn opt_in_channels_and_message_requests() {
        let p = NotifyPrefs::from_ready(Some(&json!([
            {"guild_id": "1", "message_notifications": 0, "flags": OPT_IN_CHANNELS_ON, "channel_overrides": [
                {"channel_id": "10", "flags": OPT_IN_ENABLED},
                {"channel_id": "20", "flags": OPT_IN_ENABLED}
            ]},
            {"guild_id": "2", "message_notifications": 0, "flags": 0}
        ])));
        let c = ctx();
        assert!(p.is_opt_in_enabled(Some(1)));
        assert!(!p.is_opt_in_enabled(Some(2)));
        assert!(!show_message(&p, &f(Some(1), 11), &c), "not opted in");
        assert!(!show_message(&p, &MessageFacts { mentions_me: true, ..f(Some(1), 11) }, &c), "mention in non-opted-in");
        assert!(show_message(&p, &f(Some(1), 10), &c), "channel opted in");
        assert!(show_message(&p, &MessageFacts { parent: Some(20), ..f(Some(1), 21) }, &c), "parent category opted in");
        assert!(show_message(&p, &f(Some(2), 99), &c), "opt-in disabled on guild");

        let dm = f(None, 40);
        assert!(show_message(&p, &dm, &c));
        assert!(!show_message(&p, &MessageFacts { message_request: true, ..dm }, &c), "message request");
        assert!(!should_notify(&p, &MessageFacts { message_request: true, ..dm }), "message request sound");
    }

    fn event_cache() -> Cache {
        let cache = Cache::default();
        let ready = phoenix_api::gateway::parse_dispatch(
            "READY",
            &json!({
                "v": 9,
                "user": {"id": "1", "username": "me"},
                "session_id": "s",
                "guilds": [{
                    "id": "100",
                    "properties": {"id": "100", "name": "TestGuild", "icon": "abc"},
                    "roles": [{"id": "100", "name": "@everyone", "permissions": "1049600", "position": 0}],
                    "channels": [
                        {"id": "200", "type": 15, "guild_id": "100", "name": "forum"},
                        {"id": "201", "type": 0, "guild_id": "100", "name": "general"},
                        {"id": "202", "type": 13, "guild_id": "100", "name": "stage"},
                        {"id": "203", "type": 2, "guild_id": "100", "name": "locked",
                         "permission_overwrites": [{"id": "100", "type": 0, "allow": "0", "deny": "1048576"}]},
                        {"id": "204", "type": 0, "guild_id": "100", "name": "text-parent"}
                    ],
                    "stage_instances": [{"id": "777", "channel_id": "202", "guild_id": "100", "topic": "old"}],
                    "members": [{"user": {"id": "2", "username": "alice"}, "nick": "Ali"}, {"user": {"id": "3", "username": "eve", "public_flags": 1048576}}]
                }],
                "private_channels": [
                    {"id": "40", "type": 1, "recipients": [{"id": "2", "username": "alice"}]},
                    {"id": "41", "type": 1, "is_message_request": true, "recipients": [{"id": "5", "username": "stranger"}]},
                    {"id": "42", "type": 1, "is_message_request": true, "is_spam": true, "recipients": [{"id": "6", "username": "spam"}]}
                ],
                "relationships": [
                    {"id": "8", "type": 2, "user": {"id": "8", "username": "blocked"}},
                    {"id": "9", "type": 0, "user_ignored": true, "user": {"id": "9", "username": "ignored"}}
                ]
            })
            .to_string(),
        );
        cache.apply(&ready);
        cache
    }

    fn dm_msg(channel: u64, author: u64) -> api::Message {
        serde_json::from_value(json!({
            "id": "900", "channel_id": channel.to_string(), "content": "hi",
            "author": {"id": author.to_string(), "username": "x"}, "timestamp": "2026-11-25T12:00:00Z"
        }))
        .unwrap()
    }

    #[test]
    fn message_requests_and_ignored_users_from_cache() {
        let cache = event_cache();
        let me = api::Snowflake(1);
        assert!(!facts(&cache, me, &dm_msg(40, 2)).message_request);
        assert!(facts(&cache, me, &dm_msg(41, 5)).message_request, "pending message request");
        assert!(!facts(&cache, me, &dm_msg(42, 6)).message_request, "spam requests are not message requests in MessageRequestStore");
        assert!(facts(&cache, me, &dm_msg(40, 8)).blocked, "blocked");
        assert!(facts(&cache, me, &dm_msg(40, 9)).blocked, "ignored");
        let mut via_app = dm_msg(40, 2);
        via_app.interaction_metadata = serde_json::from_value(json!({"id": "1", "type": 2, "user": {"id": "9", "username": "ignored"}})).ok();
        assert!(facts(&cache, me, &via_app).blocked, "ignored interaction user");
        let mut board = dm_msg(40, 2);
        board.guild_space_data = Some(json!({"leaderboard": {"user_id": "3", "secondary_user_id": "8", "event": 3, "stat": 1, "value": 5}}));
        assert!(facts(&cache, me, &board).blocked, "blocked user on a leaderboard card");
        board.guild_space_data = Some(json!({"leaderboard": {"user_id": "3"}}));
        assert!(!facts(&cache, me, &board).blocked);
        let p = NotifyPrefs::default();
        assert!(!show_message(&p, &facts(&cache, me, &dm_msg(41, 5)), &ctx()));
        assert!(!should_notify(&p, &facts(&cache, me, &dm_msg(41, 5))));
        assert!(show_message(&p, &facts(&cache, me, &dm_msg(40, 2)), &ctx()));
    }

    #[test]
    fn opt_in_uses_the_thread_parent_channel() {
        let p = NotifyPrefs::from_ready(Some(&json!([
            {"guild_id": "1", "message_notifications": 0, "flags": OPT_IN_CHANNELS_ON, "channel_overrides": [
                {"channel_id": "10", "flags": OPT_IN_ENABLED}
            ]}
        ])));
        assert!(!p.allow_no_messages(Some(1), 50, Some(10)), "thread in an opted-in channel");
        assert!(p.allow_no_messages(Some(1), 51, Some(11)), "thread in a channel not opted in");
        assert!(!p.allow_no_messages(None, 51, None), "DMs ignore opt-in");
        let off = NotifyPrefs::from_ready(Some(&json!([
            {"guild_id": "1", "message_notifications": 0, "flags": 8192}
        ])));
        assert!(!off.allow_no_messages(Some(1), 51, None), "OPT_IN_CHANNELS_OFF");
    }

    fn thread(owner: u64, parent: u64) -> api::Channel {
        api::Channel {
            id: api::Snowflake(300),
            kind: api::ChannelType::PublicThread,
            guild_id: Some(api::Snowflake(100)),
            parent_id: Some(api::Snowflake(parent)),
            owner_id: Some(api::Snowflake(owner)),
            name: Some("Hello Forum".into()),
            newly_created: true,
            ..Default::default()
        }
    }

    #[test]
    fn thread_create_rules() {
        let cache = event_cache();
        let me = api::Snowflake(1);
        let c = ctx();
        let on = NotifyPrefs::from_ready(Some(&json!([
            {"guild_id": "100", "message_notifications": 1, "channel_overrides": [{"channel_id": "200", "flags": NEW_FORUM_THREADS_ON}]}
        ])));
        let t = thread_create_toast(&on, &cache, me, &thread(2, 200), &c).unwrap();
        assert_eq!((t.tag, t.target, t.round), (300, Target::Channel(300), true));
        assert_eq!(t.title, phoenix_i18n::t!("notif.thread_title", guild = "TestGuild", channel = "forum").to_string());
        assert_eq!(t.body, phoenix_i18n::t!("notif.thread_body", channel = "Hello Forum", username = "Ali").to_string());
        assert_eq!(t.icon.as_deref(), Some(content::avatar_url(None, &cache.user(api::Snowflake(2)).unwrap(), None).as_str()));
        assert!(thread_create_toast(&on, &cache, me, &api::Channel { newly_created: false, ..thread(2, 200) }, &c).is_none(), "not newly created");
        assert!(thread_create_toast(&on, &cache, me, &thread(1, 200), &c).is_none(), "own thread");
        assert!(thread_create_toast(&on, &cache, me, &thread(3, 200), &c).is_none(), "spammer owner");
        assert!(thread_create_toast(&on, &cache, me, &thread(2, 204), &c).is_none(), "parent is not a forum");
        assert!(thread_create_toast(&on, &cache, me, &thread(2, 200), &MessageCtx { dnd: true, ..c }).is_none(), "DND");
        assert!(thread_create_toast(&on, &cache, me, &thread(2, 200), &MessageCtx { focused: true, selected: Some(200), ..c }).is_none(), "forum open");
        assert!(thread_create_toast(&on, &cache, me, &thread(2, 200), &MessageCtx { focused: false, selected: Some(200), ..c }).is_some(), "window in background");

        let off = NotifyPrefs::from_ready(Some(&json!([
            {"guild_id": "100", "message_notifications": 0, "channel_overrides": [{"channel_id": "200", "flags": NEW_FORUM_THREADS_OFF}]}
        ])));
        assert!(thread_create_toast(&off, &cache, me, &thread(2, 200), &c).is_none(), "NEW_FORUM_THREADS_OFF beats all messages");
        let all = NotifyPrefs::from_ready(Some(&json!([{"guild_id": "100", "message_notifications": 0}])));
        assert!(thread_create_toast(&all, &cache, me, &thread(2, 200), &c).is_some(), "falls back to all messages");
        let mentions = NotifyPrefs::from_ready(Some(&json!([{"guild_id": "100", "message_notifications": 1}])));
        assert!(thread_create_toast(&mentions, &cache, me, &thread(2, 200), &c).is_none(), "mentions only");
        let muted = NotifyPrefs::from_ready(Some(&json!([
            {"guild_id": "100", "message_notifications": 0, "channel_overrides": [{"channel_id": "200", "muted": true, "flags": NEW_FORUM_THREADS_ON}]}
        ])));
        assert!(thread_create_toast(&muted, &cache, me, &thread(2, 200), &c).is_none(), "muted forum");
    }

    #[test]
    fn scheduled_event_rules() {
        let cache = event_cache();
        let me = api::Snowflake(1);
        let ev = |entity: u64, channel: Option<&str>, host: Option<&str>| {
            let mut v = json!({"id": "400", "guild_id": "100", "name": "Town Hall", "entity_type": entity, "notification_type": 1});
            if let Some(c) = channel {
                v["channel_id"] = json!(c);
            }
            if let Some(h) = host {
                v["host_id"] = json!(h);
            }
            v
        };
        let t = scheduled_event_toast(&cache, me, &ev(2, Some("202"), Some("2"))).unwrap();
        assert_eq!((t.tag, t.target, t.round), (400, Target::Voice(202), false));
        assert_eq!(t.title, phoenix_i18n::t!("notif.event_title", guild = "TestGuild").to_string());
        assert_eq!(t.body, phoenix_i18n::t!("notif.event_body", topic = "Town Hall", username = "Ali").to_string());
        assert_eq!(t.icon.as_deref(), Some("https://cdn.discordapp.com/icons/100/abc.png?size=128"));
        assert_eq!(scheduled_event_toast(&cache, me, &ev(1, Some("202"), Some("2"))).unwrap().target, Target::Voice(202), "stage event");
        assert!(scheduled_event_toast(&cache, me, &ev(2, Some("202"), None)).is_none(), "no host_id (creator_id is not used)");
        assert!(scheduled_event_toast(&cache, me, &ev(2, None, Some("2"))).is_none(), "no channel");
        assert!(scheduled_event_toast(&cache, me, &ev(2, Some("203"), Some("2"))).is_none(), "no CONNECT permission");
        let mut not_start = ev(2, Some("202"), Some("2"));
        not_start["notification_type"] = json!(null);
        assert!(scheduled_event_toast(&cache, me, &not_start).is_none());

        let ext = scheduled_event_toast(&cache, me, &ev(3, None, None)).unwrap();
        assert_eq!((ext.tag, ext.target), (400, Target::Event(100, 400)));
        assert_eq!(ext.body, phoenix_i18n::t!("notif.event_body_external", topic = "Town Hall").to_string());
        assert!(scheduled_event_toast(&cache, me, &ev(4, None, None)).is_none(), "prime time");
    }

    #[test]
    fn stage_instance_rules() {
        let cache = event_cache();
        let me = api::Snowflake(1);
        let p = NotifyPrefs::default();
        let stage = |host: &str, channel: &str| {
            json!({"id": "500", "guild_id": "100", "channel_id": channel, "host_id": host, "topic": "Live Q&A", "send_start_notification": true})
        };
        let st = stage_instance_toast(&p, &cache, me, &stage("2", "202")).unwrap();
        assert_eq!((st.tag, st.target, st.round), (500, Target::Voice(202), false));
        assert_eq!(st.title, phoenix_i18n::t!("notif.stage_title", guild = "TestGuild").to_string());
        assert_eq!(st.body, phoenix_i18n::t!("notif.stage_body", username = "Ali", topic = "Live Q&A").to_string());
        assert!(stage_instance_toast(&p, &cache, me, &stage("1", "202")).is_none(), "own stage");
        assert!(stage_instance_toast(&p, &cache, me, &stage("3", "202")).is_none(), "spammer host");
        assert!(stage_instance_toast(&p, &cache, me, &stage("8", "202")).is_none(), "blocked host");
        assert!(stage_instance_toast(&p, &cache, me, &stage("2", "203")).is_none(), "no CONNECT permission");
        let mut silent = stage("2", "202");
        silent["send_start_notification"] = json!(false);
        assert!(stage_instance_toast(&p, &cache, me, &silent).is_none());
        let muted = NotifyPrefs::from_ready(Some(&json!([{"guild_id": "100", "muted": true}])));
        assert!(stage_instance_toast(&muted, &cache, me, &stage("2", "202")).is_none(), "muted guild");

        on_ready(&cache);
        assert!(seen_stages().as_ref().is_some_and(|s| s.contains(&777)), "stages live at connection are already seen");
    }

    #[test]
    fn reminders_fire_locally() {
        use reminders::{Entry, WEEK_MS, next_due, remove, upsert};
        let cache = event_cache();
        let saved = json!({
            "save_data": {"channel_id": "201", "message_id": "600", "due_at": "2026-11-25T13:00:00Z"},
            "message": {
                "id": "600", "channel_id": "201", "guild_id": "100", "content": "Don't forget this",
                "author": {"id": "2", "username": "alice"}, "timestamp": "2026-11-25T12:00:00Z"
            }
        });
        let mut list: Vec<Entry> = Vec::new();
        upsert(&mut list, &saved);
        assert_eq!(list.len(), 1);
        let due = reminders::due_ms("2026-11-25T13:00:00Z").unwrap();
        assert_eq!(list[0].due_ms, due);
        assert_eq!(next_due(&list, due - 1).map(|e| e.message_id), Some(600));
        assert!(next_due(&list, due).is_none(), "already due reminders do not fire");
        assert!(next_due(&list, due - WEEK_MS - 1).is_none(), "more than a week away");

        let rt = reminder_toast(&cache, &list[0]).unwrap();
        assert_eq!((rt.tag, rt.target, rt.round), (600, Target::Message(201, 600), true));
        assert_eq!(rt.title, phoenix_i18n::t!("notif.reminder_title").to_string());
        assert_eq!(rt.body, "Don't forget this");

        let mut bookmark = saved.clone();
        bookmark["save_data"]["due_at"] = json!(null);
        upsert(&mut list, &bookmark);
        assert!(list.is_empty(), "turned into a bookmark");
        upsert(&mut list, &saved);
        remove(&mut list, &json!({"channel_id": "201", "message_id": "600"}));
        assert!(list.is_empty());
    }

    #[test]
    fn activity_start_rules() {
        let cache = event_cache();
        let playing = json!({"user_id": "2", "activity": {"type": 0, "name": "Portal 2"}});
        let t = activity_start_toast(&cache, &playing).unwrap();
        assert_eq!((t.tag, t.target, t.round), (2, Target::Dm(2), true));
        assert_eq!(t.title, phoenix_i18n::t!("notif.activity_title").to_string());
        assert_eq!(t.body, phoenix_i18n::t!("notif.activity_body", username = "alice", game = "Portal 2").to_string());
        assert!(activity_start_toast(&cache, &json!({"user_id": "2", "activity": {"type": 2, "name": "Spotify"}})).is_none(), "listening");
        assert!(activity_start_toast(&cache, &json!({"user_id": "404", "activity": {"type": 0, "name": "x"}})).is_none(), "unknown user");
    }

    #[test]
    fn collapsed_categories_come_from_channel_overrides() {
        let mut p = NotifyPrefs::from_ready(Some(&json!({"entries": [
            {"guild_id": "1", "channel_overrides": [{"channel_id": "10", "collapsed": true, "muted": false}, {"channel_id": "11", "collapsed": false}]},
            {"guild_id": null, "channel_overrides": [{"channel_id": "12", "collapsed": true}]}
        ]})));
        assert_eq!(p.collapsed_categories(), [10].into_iter().collect());
        p.update(&json!({"guild_id": "1", "channel_overrides": [{"channel_id": "11", "collapsed": true}]}));
        assert_eq!(p.collapsed_categories(), [11].into_iter().collect());
    }

    #[test]
    fn collapse_payload_matches_the_client_bulk_patch() {
        assert_eq!(collapse_sync_body(Vec::new()), None);
        let body = collapse_sync_body(vec![(1, 10, true), (1, 11, false), (2, 20, true)]).unwrap();
        assert_eq!(body, json!({"guilds": {
            "1": {"channel_overrides": {"10": {"collapsed": true}, "11": {"collapsed": false}}},
            "2": {"channel_overrides": {"20": {"collapsed": true}}}
        }}));
    }

    #[test]
    fn server_collapse_changes_only_touch_what_moved() {
        let mut local: std::collections::HashSet<u64> = [5, 7].into_iter().collect();
        let mut synced: std::collections::HashSet<u64> = [5].into_iter().collect();
        assert!(!apply_server_collapse(&mut local, &mut synced, &[5].into_iter().collect()));
        assert_eq!(local, [5, 7].into_iter().collect());
        assert!(apply_server_collapse(&mut local, &mut synced, &[9].into_iter().collect()));
        assert_eq!(local, [7, 9].into_iter().collect());
        assert_eq!(synced, [9].into_iter().collect());
    }

    #[test]
    fn prunes_oldest_toast_avatars_beyond_cap() {
        use std::time::{Duration, SystemTime};
        let dir = std::env::temp_dir().join(format!("phx-toast-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let base = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);
        for (i, name) in ["a.png", "b.png", "c.png", "d.png"].iter().enumerate() {
            let p = dir.join(name);
            std::fs::write(&p, b"png").unwrap();
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(base + Duration::from_secs(i as u64)).unwrap();
        }
        prune_avatar_cache(&dir, 2);
        assert!(!dir.join("a.png").exists());
        assert!(!dir.join("b.png").exists());
        assert!(dir.join("c.png").exists());
        assert!(dir.join("d.png").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
