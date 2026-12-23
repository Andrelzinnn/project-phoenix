#[cfg(not(windows))]
use std::process::Command;
use std::{cell::RefCell, collections::VecDeque, sync::Mutex};

use phoenix_model::Id;
use phoenix_text::markdown::MentionResolver;

pub const MAX_INCOMING: usize = 200;
const RECENT: usize = 10;
pub const SEND_TTS_MESSAGES: u64 = 1 << 12;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Utterance {
    pub text: String,
    pub interrupt: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Gate {
    pub enable_tts: bool,
    pub read_all: usize,
    pub in_view: bool,
    pub own: bool,
    pub tts_flag: bool,
    pub self_deaf: bool,
    pub blocked: bool,
    pub muted: bool,
}

pub fn should_speak(g: Gate) -> bool {
    if g.self_deaf {
        return false;
    }
    let flagged = g.enable_tts && g.tts_flag && g.in_view;
    let read = !g.own && (g.read_all == 0 || (g.read_all == 1 && g.in_view));
    (flagged || read) && !g.blocked && !g.muted
}

thread_local! {
    static RECORDED: RefCell<Option<Vec<Utterance>>> = const { RefCell::new(None) };
}

static RECENT_IDS: Mutex<VecDeque<u64>> = Mutex::new(VecDeque::new());
static OUTPUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn enable_output() {
    OUTPUT.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn output() -> bool {
    OUTPUT.load(std::sync::atomic::Ordering::Relaxed)
}

static CURRENT: Mutex<Option<(Id, Id)>> = Mutex::new(None);

pub fn record() {
    RECORDED.with_borrow_mut(|r| *r = Some(Vec::new()));
}

pub fn recorded() -> Vec<Utterance> {
    RECORDED.with_borrow(|r| r.clone().unwrap_or_default())
}

pub fn seen(id: Id) -> bool {
    let Ok(mut q) = RECENT_IDS.lock() else { return false };
    if q.contains(&id.0) {
        return true;
    }
    q.push_front(id.0);
    q.truncate(RECENT);
    false
}

pub fn speaking(channel: Id, msg: Id) -> bool {
    CURRENT.lock().is_ok_and(|c| *c == Some((channel, msg)))
}

pub fn current_channel() -> Option<Id> {
    CURRENT.lock().ok().and_then(|c| c.map(|(ch, _)| ch))
}

fn set_current(v: Option<(Id, Id)>) {
    if let Ok(mut c) = CURRENT.lock() {
        *c = v;
    }
}

fn domain(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = if rest.get(..4).is_some_and(|w| w.eq_ignore_ascii_case("www.")) { &rest[4..] } else { rest };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    &rest[..end]
}

fn url_start(s: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(i) = s[from..].find("http") {
        let at = from + i;
        let rest = &s[at + 4..];
        if rest.starts_with("://") || rest.starts_with("s://") {
            return Some(at);
        }
        from = at + 4;
    }
    None
}

fn domains(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = url_start(rest) {
        out.push_str(&rest[..i]);
        let url = &rest[i..];
        let end = url.find(char::is_whitespace).unwrap_or(url.len());
        out.push_str(domain(&url[..end]));
        rest = &url[end..];
    }
    out.push_str(rest);
    out
}

pub fn shorten(text: &str, max: Option<usize>) -> String {
    let mut out = domains(text);
    if let Some(max) = max
        && out.chars().count() > max
    {
        let cut: String = out.chars().take(max).collect();
        out = cut.rfind(' ').map(|i| cut[..i].to_owned()).unwrap_or_default();
    }
    out
}

fn replace_tokens(s: &str, open: &str, close: char, mut f: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(open) {
        out.push_str(&rest[..i]);
        let after = &rest[i + open.len()..];
        match after.find(close).and_then(|j| f(&after[..j]).map(|r| (j, r))) {
            Some((j, r)) => {
                out.push_str(&r);
                rest = &after[j + close.len_utf8()..];
            }
            None => {
                out.push_str(open);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn digits(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn spoilers(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("||") {
        let after = &rest[i + 2..];
        match after.find("||") {
            Some(j) if j > 0 => {
                out.push_str(&rest[..i]);
                out.push_str(&phoenix_i18n::t!("tts.spoiler"));
                rest = &after[j + 2..];
            }
            _ => {
                out.push_str(&rest[..i + 2]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn body(content: &str, r: &dyn MentionResolver) -> String {
    let s = spoilers(content);
    let s = replace_tokens(&s, "<@", '>', |t| {
        let id = digits(t.strip_prefix('!').unwrap_or(t))?;
        Some(r.user(id).unwrap_or_else(|| phoenix_i18n::t!("tts.unknown_user").to_string()))
    });
    let s = replace_tokens(&s, "<@&", '>', |t| {
        let id = digits(t)?;
        Some(r.role(id).unwrap_or_else(|| phoenix_i18n::t!("tts.unknown_role").to_string()))
    });
    let s = replace_tokens(&s, "<#", '>', |t| {
        let id = digits(t)?;
        Some(r.channel(id).unwrap_or_else(|| phoenix_i18n::t!("tts.unknown_channel").to_string()))
    });
    let emoji = |t: &str| {
        let (name, id) = t.split_once(':')?;
        digits(id)?;
        (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).then(|| format!("{} {name}", phoenix_i18n::t!("tts.emoji")))
    };
    let s = replace_tokens(&s, "<a:", '>', emoji);
    let s = replace_tokens(&s, "<:", '>', emoji);
    let s = replace_tokens(&s, "</", '>', |t| {
        let (name, id) = t.rsplit_once(':')?;
        digits(id)?;
        (!name.is_empty() && !name.contains(char::is_whitespace)).then(|| format!("/{name}"))
    });
    replace_tokens(&s, "<t:", '>', |t| {
        let (ts, style) = t.split_once(':')?;
        let ts: i64 = digits(ts)?.try_into().ok()?;
        let mut chars = style.chars();
        let style = chars.next().filter(|c| c.is_ascii_alphabetic() && chars.next().is_none())?;
        phoenix_text::markdown::format_timestamp(ts, style)
    })
}

pub fn utterance(content: &str, author: &str, reply: Option<&str>, r: &dyn MentionResolver) -> String {
    let body = body(content, r);
    match reply {
        Some(reply) => phoenix_i18n::t!("tts.replied", username = author, reply = reply, body = body).to_string(),
        None => phoenix_i18n::t!("tts.said", username = author, body = body).to_string(),
    }
}

#[cfg(not(windows))]
fn language() -> &'static str {
    let l = phoenix_i18n::locale();
    l.split(['-', '_']).next().unwrap_or(l)
}

#[cfg(not(windows))]
fn spd(args: &[&str]) -> Option<std::process::Child> {
    if phoenix_base::paths::is_sandboxed() {
        return None;
    }
    Command::new("spd-say").args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().ok()
}

#[cfg(windows)]
mod win_tts {
    use std::sync::{OnceLock, mpsc};

    use phoenix_model::Id;
    use windows::Win32::Media::Speech::{ISpeechVoice, SVSFIsNotXML, SVSFPurgeBeforeSpeak, SVSFlagsAsync, SpVoice, SpeechVoiceSpeakFlags};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
    use windows::core::BSTR;

    enum Cmd {
        Speak { text: String, interrupt: bool, current: Option<(Id, Id)> },
        Stop,
    }

    fn sender() -> Option<&'static mpsc::Sender<Cmd>> {
        static TX: OnceLock<Option<mpsc::Sender<Cmd>>> = OnceLock::new();
        TX.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<Cmd>();
            std::thread::Builder::new()
                .name("phoenix-tts".into())
                .spawn(move || worker(rx))
                .ok()
                .map(|_| tx)
        })
        .as_ref()
    }

    fn worker(rx: mpsc::Receiver<Cmd>) {
        // SAFETY: SAPI ISpeechVoice runs on this dedicated STA thread initialized via CoInitializeEx.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let Ok(voice): windows::core::Result<ISpeechVoice> = CoCreateInstance(&SpVoice, None, CLSCTX_INPROC_SERVER) else {
                tracing::debug!("tts: SAPI SpVoice unavailable");
                return;
            };
            let mut pending: Option<Cmd> = None;
            loop {
                let cmd = match pending.take() {
                    Some(c) => c,
                    None => match rx.recv() {
                        Ok(c) => c,
                        Err(_) => break,
                    },
                };
                match cmd {
                    Cmd::Stop => {
                        let flags = SpeechVoiceSpeakFlags(SVSFPurgeBeforeSpeak.0 | SVSFlagsAsync.0 | SVSFIsNotXML.0);
                        let _ = voice.Speak(&BSTR::new(), flags);
                    }
                    Cmd::Speak { text, interrupt, current } => {
                        let mut raw_flags = SVSFlagsAsync.0 | SVSFIsNotXML.0;
                        if interrupt {
                            raw_flags |= SVSFPurgeBeforeSpeak.0;
                        }
                        let mut interrupted = false;
                        if voice.Speak(&BSTR::from(text.as_str()), SpeechVoiceSpeakFlags(raw_flags)).is_ok() {
                            loop {
                                match rx.try_recv() {
                                    Ok(next @ Cmd::Stop) | Ok(next @ Cmd::Speak { interrupt: true, .. }) => {
                                        pending = Some(next);
                                        interrupted = true;
                                        break;
                                    }
                                    Ok(next) => {
                                        pending = Some(next);
                                    }
                                    Err(mpsc::TryRecvError::Disconnected) => return,
                                    Err(mpsc::TryRecvError::Empty) => {}
                                }
                                match voice.WaitUntilDone(100) {
                                    Ok(done) if done.as_bool() => break,
                                    Ok(_) => continue,
                                    Err(_) => break,
                                }
                            }
                        }
                        if !interrupted
                            && let Ok(mut c) = super::CURRENT.lock()
                            && *c == current
                        {
                            *c = None;
                        }
                    }
                }
            }
        }
    }

    pub fn stop() {
        if let Some(tx) = sender() {
            let _ = tx.send(Cmd::Stop);
        }
    }

    pub fn speak(text: String, interrupt: bool, current: Option<(Id, Id)>) {
        if let Some(tx) = sender() {
            let _ = tx.send(Cmd::Speak { text, interrupt, current });
        }
    }
}

fn sink_file(u: &Utterance) -> bool {
    let Some(path) = phoenix_base::paths::env_dir("PHOENIX_TTS_SINK") else { return false };
    use std::io::Write as _;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{}{}", if u.interrupt { "! " } else { "" }, u.text);
    }
    true
}

pub fn stop() {
    set_current(None);
    if RECORDED.with_borrow_mut(|r| r.as_mut().map(|v| v.push(Utterance { text: String::new(), interrupt: true })).is_some()) {
        return;
    }
    if sink_file(&Utterance { text: String::new(), interrupt: true }) || !output() {
        return;
    }
    if phoenix_base::paths::is_sandboxed() {
        return;
    }
    #[cfg(windows)]
    win_tts::stop();
    #[cfg(not(windows))]
    if let Some(mut c) = spd(&["-C"]) {
        std::thread::spawn(move || {
            let _ = c.wait();
        });
    }
}

pub fn speak(text: String, interrupt: bool, current: Option<(Id, Id)>) {
    if text.trim().is_empty() {
        return;
    }
    let u = Utterance { text, interrupt };
    if interrupt {
        set_current(None);
    }
    if current.is_some() {
        set_current(current);
    }
    if RECORDED.with_borrow_mut(|r| r.as_mut().map(|v| v.push(u.clone())).is_some()) {
        return;
    }
    if sink_file(&u) || !output() {
        return;
    }
    if phoenix_base::paths::is_sandboxed() {
        return;
    }
    #[cfg(windows)]
    win_tts::speak(u.text, u.interrupt, current);
    #[cfg(not(windows))]
    {
        let lang = language();
        std::thread::spawn(move || {
            if u.interrupt
                && let Some(mut c) = spd(&["-C"])
            {
                let _ = c.wait();
            }
            if let Some(mut c) = spd(&["-w", "-l", lang, "--", u.text.as_str()]) {
                let _ = c.wait();
            }
            if let Ok(mut c) = CURRENT.lock()
                && *c == current
            {
                *c = None;
            }
        });
    }
}

pub fn on_channel_select(channel: Option<Id>) {
    if current_channel().is_some_and(|c| Some(c) != channel) {
        stop();
    }
}

pub fn on_message_delete(channel: Id, msg: Id) {
    if speaking(channel, msg) {
        stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct R;
    impl MentionResolver for R {
        fn user(&self, id: u64) -> Option<String> {
            (id == 1).then(|| "Alice".into())
        }
        fn channel(&self, id: u64) -> Option<String> {
            (id == 5).then(|| "général".into())
        }
        fn role(&self, id: u64) -> Option<String> {
            (id == 9).then(|| "Modo".into())
        }
    }

    fn gate() -> Gate {
        Gate { enable_tts: true, read_all: 2, in_view: true, tts_flag: true, ..Default::default() }
    }

    #[test]
    fn decides_like_the_client() {
        assert!(should_speak(gate()));
        assert!(!should_speak(Gate { in_view: false, ..gate() }));
        assert!(!should_speak(Gate { enable_tts: false, ..gate() }));
        assert!(should_speak(Gate { own: true, ..gate() }));
        assert!(!should_speak(Gate { self_deaf: true, ..gate() }));
        assert!(!should_speak(Gate { blocked: true, ..gate() }));
        assert!(!should_speak(Gate { muted: true, ..gate() }));
        let plain = Gate { tts_flag: false, ..gate() };
        assert!(!should_speak(plain));
        assert!(should_speak(Gate { read_all: 1, ..plain }));
        assert!(!should_speak(Gate { read_all: 1, in_view: false, ..plain }));
        assert!(should_speak(Gate { read_all: 0, in_view: false, ..plain }));
        assert!(!should_speak(Gate { read_all: 0, own: true, ..plain }));
    }

    #[test]
    fn formats_like_the_client() {
        let (user, role, emoji, spoiler) = (phoenix_i18n::t!("tts.unknown_user"), phoenix_i18n::t!("tts.unknown_role"), phoenix_i18n::t!("tts.emoji"), phoenix_i18n::t!("tts.spoiler"));
        assert_eq!(body("hi <@1> and <@!2> in <#5> as <@&9> <@&3>", &R), format!("hi Alice and {user} in général as Modo {role}"));
        assert_eq!(body("look ||secret|| <:pog:123> <a:dance:4> </ping:77>", &R), format!("look {spoiler} {emoji} pog {emoji} dance /ping"));
        assert_eq!(body("<@x> <#> <:bad name:1> <t:12>", &R), "<@x> <#> <:bad name:1> <t:12>");
        assert_eq!(utterance("yo", "Bob", None, &R), phoenix_i18n::t!("tts.said", username = "Bob", body = "yo").to_string());
        assert_eq!(utterance("yo", "Bob", Some("Alice"), &R), phoenix_i18n::t!("tts.replied", username = "Bob", reply = "Alice", body = "yo").to_string());
        assert!(phoenix_i18n::t!("tts.said", username = "Bob", body = "yo").contains("Bob"));
    }

    #[test]
    fn shortens_links_and_long_text() {
        assert_eq!(shorten("see https://www.example.com/a?b=1 now", None), "see example.com now");
        assert_eq!(shorten("(https://a.b/c)\nhttp://x.y", None), "(a.b\nx.y");
        assert_eq!(shorten("httpx https", None), "httpx https");
        assert_eq!(shorten("aaa bbb ccc", Some(9)), "aaa bbb");
        assert_eq!(shorten("abcdefghij", Some(5)), "");
        assert_eq!(shorten("short", Some(200)), "short");
    }

    #[test]
    fn records_instead_of_speaking() {
        record();
        speak("Bob said hi".into(), false, Some((Id(5), Id(6))));
        assert!(speaking(Id(5), Id(6)));
        on_channel_select(Some(Id(7)));
        assert!(!speaking(Id(5), Id(6)));
        speak("   ".into(), true, None);
        assert_eq!(recorded(), vec![Utterance { text: "Bob said hi".into(), interrupt: false }, Utterance { text: String::new(), interrupt: true }]);
        assert!(!seen(Id(424242)));
        assert!(seen(Id(424242)));
    }
}
