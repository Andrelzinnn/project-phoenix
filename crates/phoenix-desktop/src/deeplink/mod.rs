use std::time::Duration;

use futures::channel::mpsc;
use phoenix_model::Id;

pub mod ipc;
pub mod route;
pub mod rpc;

pub const PROTOCOL: &str = "discord";
pub const MULTI_INSTANCE_FLAG: &str = "--multi-instance";
pub const MULTI_INSTANCE_ENV: &str = "PHOENIX_MULTI_INSTANCE";
pub const REGISTER_FLAG: &str = "--register-protocol";

pub const RETRY_EVERY: Duration = Duration::from_millis(500);
pub const RETRY_FOR: u32 = 120;
pub const GUILD_FALLBACK_AFTER: u32 = 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Invite { code: String, event: Option<Id> },
    Template { code: String },
    Channel { guild: Option<Id>, channel: Option<Id>, message: Option<Id> },
    Other(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub token: Option<String>,
    pub url: Option<String>,
}

impl Message {
    pub fn encode(&self) -> String {
        let clean = |s: &Option<String>| s.as_deref().unwrap_or_default().replace(['\t', '\n', '\r'], "");
        format!("{}\t{}\n", clean(&self.token), clean(&self.url))
    }

    pub fn decode(line: &str) -> Option<Self> {
        let line = line.trim_end_matches(['\n', '\r']);
        let (token, url) = line.split_once('\t')?;
        let some = |s: &str| (!s.is_empty()).then(|| s.to_owned());
        Some(Self { token: some(token), url: some(url) })
    }
}

const WEB_HOSTS: [&str; 8] = [
    "discord.com",
    "www.discord.com",
    "ptb.discord.com",
    "canary.discord.com",
    "discordapp.com",
    "www.discordapp.com",
    "ptb.discordapp.com",
    "canary.discordapp.com",
];
const INVITE_HOSTS: [&str; 2] = ["discord.gg", "www.discord.gg"];
const TEMPLATE_HOSTS: [&str; 2] = ["discord.new", "www.discord.new"];

fn snowflake(s: &str) -> Option<Id> {
    s.parse::<u64>().ok().filter(|v| *v > 0).map(Id)
}

pub fn parse(url: &str) -> Option<Target> {
    let u = reqwest::Url::parse(url.trim()).ok()?;
    let host = u.host_str().unwrap_or_default().to_ascii_lowercase();
    let event = u.query_pairs().find(|(k, _)| k == "event").and_then(|(_, v)| snowflake(&v));
    match u.scheme() {
        PROTOCOL => Some(route(u.path(), event)),
        "http" | "https" if INVITE_HOSTS.contains(&host.as_str()) => {
            let code = u.path().trim_matches('/').split('/').next().filter(|c| !c.is_empty())?;
            Some(Target::Invite { code: code.to_owned(), event })
        }
        "http" | "https" if TEMPLATE_HOSTS.contains(&host.as_str()) => {
            let code = u.path().trim_matches('/').split('/').next().filter(|c| !c.is_empty())?;
            Some(Target::Template { code: code.to_owned() })
        }
        "http" | "https" if WEB_HOSTS.contains(&host.as_str()) => match route(u.path(), event) {
            Target::Other(_) => None,
            t => Some(t),
        },
        _ => None,
    }
}

pub fn route(path: &str, event: Option<Id>) -> Target {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    match parts.as_slice() {
        ["invite" | "invite-proxy", code, ..] => Target::Invite { code: (*code).to_owned(), event },
        ["template", code, ..] => Target::Template { code: (*code).to_owned() },
        ["channels", guild, rest @ ..] => {
            let guild_id = if *guild == "@me" { None } else { snowflake(guild) };
            if guild_id.is_none() && *guild != "@me" {
                return Target::Other(path.to_owned());
            }
            let rest = match rest {
                [parent, "threads", thread, tail @ ..] if snowflake(parent).is_some() && snowflake(thread).is_some() => {
                    let mut r = vec![*thread];
                    r.extend_from_slice(tail);
                    r
                }
                _ => rest.to_vec(),
            };
            let channel = rest.first().and_then(|c| snowflake(c));
            let message = channel.and(rest.get(1).and_then(|m| snowflake(m)));
            Target::Channel { guild: guild_id, channel, message }
        }
        _ => Target::Other(format!("/{}", parts.join("/"))),
    }
}

pub fn url_from_args(args: &[String]) -> Option<String> {
    if let Some(at) = args.iter().position(|a| a == "--url") {
        let pass = args.iter().position(|a| a == "--")?;
        if pass < at {
            return None;
        }
        return args.get(pass + 1).cloned();
    }
    let prefix = format!("{PROTOCOL}://");
    let web = |a: &str| {
        let l = a.to_ascii_lowercase();
        (l.starts_with("https://") || l.starts_with("http://")) && parse(a).is_some()
    };
    args.iter().skip(1).find(|a| a.to_ascii_lowercase().starts_with(&prefix) || web(a)).cloned()
}

pub fn multi_instance(args: &[String]) -> bool {
    args.iter().any(|a| a == MULTI_INSTANCE_FLAG) || std::env::var(MULTI_INSTANCE_ENV).is_ok_and(|v| !v.is_empty() && v != "0")
}

pub fn windows_command(exe: &str) -> String {
    format!("\"{exe}\" --url -- \"%1\"")
}

pub fn register_protocol() -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let exe = exe.to_string_lossy().into_owned();
        let key = format!("HKCU\\Software\\Classes\\{PROTOCOL}");
        let icon = format!("\"{exe}\",0");
        let command = windows_command(&exe);
        let sets: [(String, Option<&str>, &str); 4] = [
            (key.clone(), None, "URL:Discord Protocol"),
            (key.clone(), Some("URL Protocol"), ""),
            (format!("{key}\\DefaultIcon"), None, icon.as_str()),
            (format!("{key}\\shell\\open\\command"), None, command.as_str()),
        ];
        for (k, name, data) in sets {
            let mut cmd = std::process::Command::new("reg");
            cmd.args(["add", &k, "/f", "/d", data])
                .creation_flags(CREATE_NO_WINDOW)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            match name {
                Some(n) => cmd.args(["/v", n]),
                None => cmd.arg("/ve"),
            };
            let ok = cmd.status().map_err(|e| e.to_string())?.success();
            if !ok {
                return Err(format!("reg add {k} failed"));
            }
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        Ok(())
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let ok = std::process::Command::new("xdg-mime")
            .args(["default", "discord-phoenix.desktop", &format!("x-scheme-handler/{PROTOCOL}")])
            .status()
            .map_err(|e| e.to_string())?
            .success();
        if ok { Ok(()) } else { Err("xdg-mime default failed".into()) }
    }
}

pub fn launch_token() -> Option<String> {
    ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
}

pub fn channel() -> (mpsc::UnboundedSender<Message>, mpsc::UnboundedReceiver<Message>) {
    mpsc::unbounded()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(g: Option<u64>, c: Option<u64>, m: Option<u64>) -> Option<Target> {
        Some(Target::Channel { guild: g.map(Id), channel: c.map(Id), message: m.map(Id) })
    }

    #[test]
    fn protocol_links_route_like_the_desktop_host() {
        assert_eq!(parse("discord://-/channels/1369382919948210248/1574797385463496724"), ch(Some(1369382919948210248), Some(1574797385463496724), None));
        assert_eq!(parse("discord:///channels/1/2/3"), ch(Some(1), Some(2), Some(3)));
        assert_eq!(parse("discord://app/channels/@me/42"), ch(None, Some(42), None));
        assert_eq!(parse("discord://-/channels/@me"), ch(None, None, None));
        assert_eq!(parse("discord://-/channels/7"), ch(Some(7), None, None));
        assert_eq!(parse("DISCORD://-/invite/abc"), Some(Target::Invite { code: "abc".into(), event: None }));
        assert_eq!(parse("discord://-/invite-proxy/xyz"), Some(Target::Invite { code: "xyz".into(), event: None }));
        assert_eq!(parse("discord://app/settings/nitro"), Some(Target::Other("/settings/nitro".into())));
        assert_eq!(parse("discord://-/channels/abc/1"), Some(Target::Other("/channels/abc/1".into())));
        assert_eq!(parse("discord://"), Some(Target::Other("/".into())));
    }

    #[test]
    fn web_links_cover_invites_channels_and_messages() {
        assert_eq!(parse("https://discord.gg/cS8CHeVv"), Some(Target::Invite { code: "cS8CHeVv".into(), event: None }));
        assert_eq!(parse("https://discord.gg/ev?event=77"), Some(Target::Invite { code: "ev".into(), event: Some(Id(77)) }));
        assert_eq!(parse("https://discord.com/invite/abc-1"), Some(Target::Invite { code: "abc-1".into(), event: None }));
        assert_eq!(parse("https://ptb.discord.com/invite/p1"), Some(Target::Invite { code: "p1".into(), event: None }));
        assert_eq!(parse("https://discordapp.com/invite/old"), Some(Target::Invite { code: "old".into(), event: None }));
        assert_eq!(parse("https://discord.com/channels/1/2/3"), ch(Some(1), Some(2), Some(3)));
        assert_eq!(parse("https://canary.discord.com/channels/@me/9"), ch(None, Some(9), None));
        assert_eq!(parse("https://canary.discordapp.com/channels/1/2/3"), ch(Some(1), Some(2), Some(3)));
        assert_eq!(parse("https://ptb.discordapp.com/channels/1/2/3"), ch(Some(1), Some(2), Some(3)));
        assert_eq!(parse("https://discord.com/channels/1/2/notanid"), ch(Some(1), Some(2), None));
        assert_eq!(parse("https://discord.com/channels/1/2/threads/3"), ch(Some(1), Some(3), None));
        assert_eq!(parse("https://discord.com/channels/1/2/threads/3/4"), ch(Some(1), Some(3), Some(4)));
        assert_eq!(parse("discord://-/channels/1/2/threads/3"), ch(Some(1), Some(3), None));
        assert_eq!(parse("https://discord.com/channels/1/2/threads/x"), ch(Some(1), Some(2), None));
        assert_eq!(parse("https://discord.com/app"), None);
        assert_eq!(parse("https://discord.gg/"), None);
        assert_eq!(parse("https://discord.new/hgM48av5Q69A"), Some(Target::Template { code: "hgM48av5Q69A".into() }));
        assert_eq!(parse("https://discord.com/template/hgM48av5Q69A"), Some(Target::Template { code: "hgM48av5Q69A".into() }));
        assert_eq!(parse("discord://-/template/abc"), Some(Target::Template { code: "abc".into() }));
        assert_eq!(parse("https://discord.new/"), None);
        assert_eq!(parse("https://notdiscord.gg/abc"), None);
        assert_eq!(parse("https://evil.com/channels/1/2"), None);
        assert_eq!(parse("not a url"), None);
    }

    #[test]
    fn launch_arguments_follow_the_official_extractor() {
        let a = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(url_from_args(&a(&["phoenix", "discord://-/channels/1/2"])).as_deref(), Some("discord://-/channels/1/2"));
        assert_eq!(url_from_args(&a(&["phoenix", "--url", "--", "discord://-/invite/x"])).as_deref(), Some("discord://-/invite/x"));
        assert_eq!(url_from_args(&a(&["phoenix", "--", "x", "--url"])), None);
        assert_eq!(url_from_args(&a(&["discord://first-is-the-binary"])), None);
        assert_eq!(url_from_args(&a(&["phoenix", "--multi-instance"])), None);
        assert_eq!(url_from_args(&a(&["phoenix", "https://discord.gg/abc"])).as_deref(), Some("https://discord.gg/abc"));
        assert_eq!(url_from_args(&a(&["phoenix", "https://example.com/abc"])), None);
        assert!(multi_instance(&a(&["phoenix", "--multi-instance"])));
    }

    #[test]
    fn windows_command_passes_the_url_like_the_official_host() {
        assert_eq!(windows_command("C:\\P\\discord-phoenix.exe"), "\"C:\\P\\discord-phoenix.exe\" --url -- \"%1\"");
        let a = ["C:\\P\\discord-phoenix.exe".to_owned(), "--url".to_owned(), "--".to_owned(), "discord://-/channels/1/2".to_owned()];
        assert_eq!(url_from_args(&a).as_deref(), Some("discord://-/channels/1/2"));
    }

    #[test]
    fn ipc_messages_round_trip() {
        let m = Message { token: Some("tok".into()), url: Some("discord://-/channels/1/2".into()) };
        assert_eq!(Message::decode(&m.encode()), Some(m));
        let focus_only = Message::default();
        assert_eq!(Message::decode(&focus_only.encode()), Some(focus_only));
        let dirty = Message { token: Some("a\tb".into()), url: Some("discord://x\ny".into()) };
        assert_eq!(Message::decode(&dirty.encode()), Some(Message { token: Some("ab".into()), url: Some("discord://xy".into()) }));
        assert_eq!(Message::decode("garbage"), None);
    }
}
