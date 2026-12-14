#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    path::PathBuf,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicU64, Ordering},
    },
    time::SystemTime,
};

use parking_lot::Mutex;
use phoenix_api::{GatewayEvent, models as api};

const MEM_CAP: usize = 24;
const PAGE: usize = 50;
const DISK_CAP: usize = 400;

struct Page {
    msgs: Vec<Arc<api::Message>>,
    fresh: bool,
    tick: u64,
}

#[derive(Default)]
struct State {
    pages: HashMap<u64, Page>,
    inflight: HashSet<u64>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);
static TICK: AtomicU64 = AtomicU64::new(0);
static WRITES: AtomicU64 = AtomicU64::new(0);

fn dir() -> Option<PathBuf> {
    Some(super::snapshot::dir()?.parent()?.join("messages"))
}

fn file(channel: u64) -> Option<PathBuf> {
    Some(dir()?.join(format!("{channel}.json")))
}

fn owned(msgs: &[Arc<api::Message>]) -> Vec<api::Message> {
    msgs.iter().map(|m| (**m).clone()).collect()
}

pub fn get(channel: u64) -> Option<(Vec<api::Message>, bool)> {
    {
        let mut st = STATE.lock();
        if let Some(p) = st.pages.get_mut(&channel) {
            p.tick = TICK.fetch_add(1, Ordering::Relaxed);
            return Some((owned(&p.msgs), p.fresh && !urls_expired(&p.msgs)));
        }
    }
    let raw = fs::read(file(channel)?).ok()?;
    let mut msgs: Vec<api::Message> = serde_json::from_slice(&raw).ok()?;
    msgs.sort_by_key(|m| m.id);
    insert(channel, msgs.iter().cloned().map(Arc::new).collect(), false);
    Some((msgs, false))
}

pub fn peek(channel: u64) -> Option<Vec<api::Message>> {
    STATE.lock().pages.get(&channel).map(|p| owned(&p.msgs))
}

pub fn has_fresh(channel: u64) -> bool {
    STATE.lock().pages.get(&channel).is_some_and(|p| p.fresh && !urls_expired(&p.msgs))
}

pub fn fresh_page(channel: u64) -> Option<Vec<api::Message>> {
    let mut st = STATE.lock();
    let p = st.pages.get_mut(&channel).filter(|p| p.fresh && !urls_expired(&p.msgs))?;
    p.tick = TICK.fetch_add(1, Ordering::Relaxed);
    Some(owned(&p.msgs))
}

fn urls_expired(msgs: &[Arc<api::Message>]) -> bool {
    let now = chrono::Utc::now().timestamp();
    let exp = |u: &str| phoenix_media::signed_url_expired(u, now);
    msgs.iter().any(|m| {
        m.attachments.iter().any(|a| exp(&a.url) || exp(&a.proxy_url))
            || m.embeds.iter().any(|e| {
                [&e.image, &e.thumbnail, &e.video].into_iter().flatten().any(|x| x.url.as_deref().is_some_and(exp) || x.proxy_url.as_deref().is_some_and(exp))
            })
    })
}

pub fn begin_fetch(channel: u64) -> bool {
    STATE.lock().inflight.insert(channel)
}

pub fn end_fetch(channel: u64) {
    STATE.lock().inflight.remove(&channel);
}

fn insert(channel: u64, msgs: Vec<Arc<api::Message>>, fresh: bool) {
    let mut st = STATE.lock();
    let tick = TICK.fetch_add(1, Ordering::Relaxed);
    st.pages.insert(channel, Page { msgs, fresh, tick });
    if st.pages.len() > MEM_CAP
        && let Some(old) = st.pages.iter().min_by_key(|(_, p)| p.tick).map(|(k, _)| *k)
    {
        st.pages.remove(&old);
    }
}

pub fn put(channel: u64, msgs: &[api::Message]) {
    put_with(channel, msgs, true);
}

pub fn put_with(channel: u64, msgs: &[api::Message], fresh: bool) {
    insert(channel, msgs.iter().cloned().map(Arc::new).collect(), fresh);
    let Ok(json) = serde_json::to_vec(msgs) else { return };
    let _ = std::thread::Builder::new().name("phoenix-msgcache".into()).spawn(move || write(channel, &json));
}

fn write(channel: u64, json: &[u8]) {
    let (Some(d), Some(p)) = (dir(), file(channel)) else { return };
    let mut db = fs::DirBuilder::new();
    db.recursive(true);
    #[cfg(unix)]
    db.mode(0o700);
    if db.create(&d).is_err() {
        return;
    }
    let tmp = p.with_extension("part");
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    opts.mode(0o600);
    let ok = opts
        .open(&tmp)
        .and_then(|mut f| f.write_all(json))
        .is_ok();
    if !(ok && fs::rename(&tmp, &p).is_ok()) {
        let _ = fs::remove_file(&tmp);
    }
    if WRITES.fetch_add(1, Ordering::Relaxed) & 31 == 0 {
        trim(&d);
    }
}

fn trim(d: &std::path::Path) {
    let mut files: Vec<(SystemTime, PathBuf)> = fs::read_dir(d)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if files.len() <= DISK_CAP {
        return;
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    for (_, p) in files.into_iter().skip(DISK_CAP) {
        let _ = fs::remove_file(p);
    }
}

pub fn recent_on_disk(n: usize) -> Vec<u64> {
    let Some(d) = dir() else { return Vec::new() };
    let mut files: Vec<(SystemTime, u64)> = fs::read_dir(d)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_str()?.strip_suffix(".json")?.parse().ok()?;
            Some((e.metadata().ok()?.modified().ok()?, id))
        })
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files.into_iter().take(n).map(|f| f.1).collect()
}

fn mark_stale(channel: u64) {
    if let Some(p) = STATE.lock().pages.get_mut(&channel) {
        p.fresh = false;
    }
}

pub fn share(channel: u64, cache: &phoenix_api::Cache) {
    let Some(ids) = STATE.lock().pages.get(&channel).map(|p| p.msgs.iter().map(|m| m.id).collect::<Vec<_>>()) else { return };
    let latest: Vec<Option<Arc<api::Message>>> = ids.iter().map(|id| cache.message(api::Snowflake(channel), *id)).collect();
    let mut st = STATE.lock();
    let Some(p) = st.pages.get_mut(&channel) else { return };
    for (slot, m) in p.msgs.iter_mut().zip(latest) {
        if let Some(m) = m
            && m.id == slot.id
            && *m == **slot
        {
            *slot = m;
        }
    }
}

fn refresh_message(channel: u64, id: u64, cache: &phoenix_api::Cache) {
    let latest = cache.message(api::Snowflake(channel), api::Snowflake(id));
    let mut st = STATE.lock();
    let Some(p) = st.pages.get_mut(&channel) else { return };
    let Some(slot) = p.msgs.iter_mut().find(|m| m.id.0 == id) else { return };
    match latest {
        Some(m) => *slot = m,
        None => p.fresh = false,
    }
}

fn stale_if_holds(channel: u64, id: u64) {
    let mut st = STATE.lock();
    if let Some(p) = st.pages.get_mut(&channel)
        && p.msgs.iter().any(|m| m.id.0 == id)
    {
        p.fresh = false;
    }
}

pub fn mark_all_stale() {
    for p in STATE.lock().pages.values_mut() {
        p.fresh = false;
    }
}

fn remove(channel: u64, ids: &[api::Snowflake]) {
    let mut st = STATE.lock();
    let Some(p) = st.pages.get_mut(&channel) else { return };
    let full = p.msgs.len() >= PAGE;
    p.msgs.retain(|m| !ids.contains(&m.id));
    if full && p.msgs.len() < PAGE {
        st.pages.remove(&channel);
        if let Some(f) = file(channel) {
            let _ = fs::remove_file(f);
        }
    }
}

pub fn on_gateway(ev: &GatewayEvent, cache: &phoenix_api::Cache) {
    match ev {
        GatewayEvent::MessageCreate(m) => {
            let shared = cache.message(m.channel_id, m.id).filter(|c| **c == **m);
            let mut st = STATE.lock();
            if let Some(p) = st.pages.get_mut(&m.channel_id.0)
                && !p.msgs.iter().any(|x| x.id == m.id)
            {
                p.msgs.push(shared.unwrap_or_else(|| Arc::new((**m).clone())));
                if p.msgs.len() > PAGE {
                    let extra = p.msgs.len() - PAGE;
                    p.msgs.drain(..extra);
                }
            }
        }
        GatewayEvent::MessageDelete(d) => remove(d.channel_id.0, &[d.id]),
        GatewayEvent::MessageDeleteBulk(d) => remove(d.channel_id.0, &d.ids),
        GatewayEvent::MessageUpdate(v) => {
            let field = |k: &str| v.get(k).and_then(|c| c.as_str()).and_then(|c| c.parse::<u64>().ok());
            match (field("channel_id"), field("id")) {
                (Some(c), Some(id)) => refresh_message(c, id, cache),
                (Some(c), None) => mark_stale(c),
                _ => {}
            }
        }
        GatewayEvent::MessageReactionAdd(r) | GatewayEvent::MessageReactionRemove(r) => refresh_message(r.channel_id.0, r.message_id.0, cache),
        GatewayEvent::MessageReactionAddMany(r) => refresh_message(r.channel_id.0, r.message_id.0, cache),
        GatewayEvent::MessageReactionRemoveAll(r) | GatewayEvent::MessageReactionRemoveEmoji(r) => refresh_message(r.channel_id.0, r.message_id.0, cache),
        GatewayEvent::PollVoteAddMany(p) => stale_if_holds(p.channel_id.0, p.message_id.0),
        GatewayEvent::ThreadCreate(t) | GatewayEvent::ThreadUpdate(t) | GatewayEvent::ThreadDelete(t) => {
            if let Some(parent) = t.parent_id {
                stale_if_holds(parent.0, t.id.0);
            }
        }
        GatewayEvent::Unknown { name, data } if name.starts_with("MESSAGE_") => {
            if let Some(c) = data.get("channel_id").and_then(|c| c.as_str()).and_then(|c| c.parse().ok()) {
                mark_stale(c);
            }
        }
        GatewayEvent::Ready(_) => mark_all_stale(),
        _ => {}
    }
}

pub fn clear() {
    *STATE.lock() = State::default();
    if let Some(d) = dir() {
        let _ = fs::remove_dir_all(d);
    }
}
