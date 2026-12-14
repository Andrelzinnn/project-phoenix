use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) type ProfileKey = (u64, Option<u64>, bool);
const PROFILE_TTL: Duration = Duration::from_secs(90);
const MAX_PROFILE_CACHE: usize = 128;

#[derive(Default)]
pub(crate) struct ProfileCache {
    entries: HashMap<ProfileKey, (Instant, Value)>,
    in_flight: HashMap<ProfileKey, Arc<tokio::sync::Mutex<()>>>,
}

impl ProfileCache {
    fn get_fresh(&self, key: ProfileKey, now: Instant) -> Option<Value> {
        if let Some((at, val)) = self.entries.get(&key)
            && now.saturating_duration_since(*at) < PROFILE_TTL
        {
            return Some(val.clone());
        }
        // Raw `/users/{id}/profile` (guild=None, popout=false) can reuse any fresh full popout profile
        // for the same user, since it already includes `widgets`, `user_profile`, and wishlist fields.
        if key.1.is_none() && !key.2 {
            if let Some((at, val)) = self.entries.get(&(key.0, None, true))
                && now.saturating_duration_since(*at) < PROFILE_TTL
            {
                return Some(val.clone());
            }
            if let Some((_, (_, val))) = self
                .entries
                .iter()
                .find(|(k, (at, _))| k.0 == key.0 && now.saturating_duration_since(*at) < PROFILE_TTL)
            {
                return Some(val.clone());
            }
        }
        None
    }

    fn gate(&mut self, key: ProfileKey) -> Arc<tokio::sync::Mutex<()>> {
        self.in_flight.entry(key).or_default().clone()
    }

    fn insert(&mut self, key: ProfileKey, val: Value, now: Instant) {
        self.entries.retain(|_, (at, _)| now.saturating_duration_since(*at) < PROFILE_TTL);
        while self.entries.len() >= MAX_PROFILE_CACHE {
            let Some(oldest) = self.entries.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| *k) else {
                break;
            };
            self.entries.remove(&oldest);
        }
        self.entries.insert(key, (now, val));
        self.in_flight.retain(|_, g| Arc::strong_count(g) > 1);
    }

    fn invalidate(&mut self, user: Option<UserId>) {
        match user {
            Some(u) => self.entries.retain(|k, _| k.0 != u.0),
            None => self.entries.clear(),
        }
    }
}

use super::{Body, RestClient};
use crate::error::Result;
use crate::models::{GuildId, Snowflake, User, UserId, null_default};

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ProfileMetadata {
    #[serde(default)]
    pub guild_id: Option<Snowflake>,
    #[serde(default, deserialize_with = "null_default")]
    pub bio: String,
    #[serde(default, deserialize_with = "null_default")]
    pub pronouns: String,
    #[serde(default)]
    pub banner: Option<String>,
    #[serde(default)]
    pub accent_color: Option<u32>,
    #[serde(default)]
    pub theme_colors: Option<Vec<u32>>,
    #[serde(default, deserialize_with = "null_default")]
    pub collectibles: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ProfileGuildMember {
    #[serde(default)]
    pub nick: Option<String>,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub roles: Vec<Snowflake>,
    #[serde(default)]
    pub joined_at: Option<String>,
    #[serde(default)]
    pub avatar_decoration_data: Option<Value>,
    #[serde(default)]
    pub collectibles: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MutualGuild {
    pub id: GuildId,
    #[serde(default)]
    pub nick: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UserProfile {
    pub user: User,
    #[serde(default)]
    pub user_profile: Option<ProfileMetadata>,
    #[serde(default)]
    pub guild_member: Option<ProfileGuildMember>,
    #[serde(default)]
    pub guild_member_profile: Option<ProfileMetadata>,
    #[serde(default)]
    pub premium_since: Option<String>,
    #[serde(default)]
    pub premium_type: Option<u8>,
    #[serde(default, deserialize_with = "null_default")]
    pub mutual_guilds: Vec<MutualGuild>,
    #[serde(default)]
    pub mutual_friends_count: Option<u32>,
    #[serde(default, deserialize_with = "null_default")]
    pub mutual_friends: Vec<User>,
    #[serde(default, deserialize_with = "null_default")]
    pub badges: Vec<Value>,
    #[serde(default, deserialize_with = "null_default")]
    pub widgets: Vec<Value>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

impl UserProfile {
    pub fn bio(&self) -> &str {
        pick(self.guild_member_profile.as_ref().map(|p| p.bio.as_str()), self.user_profile.as_ref().map(|p| p.bio.as_str()))
    }
    pub fn pronouns(&self) -> &str {
        pick(
            self.guild_member_profile.as_ref().map(|p| p.pronouns.as_str()),
            self.user_profile.as_ref().map(|p| p.pronouns.as_str()),
        )
    }
}

fn pick<'a>(guild: Option<&'a str>, global: Option<&'a str>) -> &'a str {
    guild.filter(|s| !s.trim().is_empty()).or(global).unwrap_or_default()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct CustomStatus {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emoji_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emoji_id: Option<Snowflake>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

pub(crate) fn profile_path(user: UserId, guild: Option<GuildId>) -> String {
    let mut p = format!("/users/{user}/profile?type=popout&with_mutual_guilds=true&with_mutual_friends=true&with_mutual_friends_count=true");
    if let Some(g) = guild {
        p.push_str(&format!("&guild_id={g}"));
    }
    p
}

pub(crate) fn status_body(status: Option<&str>, custom: Option<Option<&CustomStatus>>) -> Value {
    let mut v = json!({});
    if let Some(s) = status {
        v["status"] = json!(s);
    }
    if let Some(c) = custom {
        v["custom_status"] = match c {
            Some(c) => serde_json::to_value(c).unwrap_or(Value::Null),
            None => Value::Null,
        };
    }
    v
}

#[derive(Deserialize)]
struct Note {
    #[serde(default, deserialize_with = "null_default")]
    note: String,
}

impl RestClient {
    pub async fn get_user_profile_json(&self, user: UserId, guild: Option<GuildId>, popout: bool) -> Result<Value> {
        let key: ProfileKey = (user.0, guild.map(|g| g.0), popout);
        let gate = {
            let mut cache = self.inner.profiles.lock();
            if let Some(val) = cache.get_fresh(key, Instant::now()) {
                return Ok(val);
            }
            cache.gate(key)
        };
        let _guard = gate.lock().await;
        if let Some(val) = self.inner.profiles.lock().get_fresh(key, Instant::now()) {
            return Ok(val);
        }
        let path = if popout {
            profile_path(user, guild)
        } else {
            format!("/users/{user}/profile")
        };
        let value: Value = self.call(Method::GET, &path, Body::None).await?;
        self.inner.profiles.lock().insert(key, value.clone(), Instant::now());
        Ok(value)
    }

    pub async fn get_user_profile(&self, user: UserId, guild: Option<GuildId>) -> Result<UserProfile> {
        let value = self.get_user_profile_json(user, guild, true).await?;
        serde_json::from_value(value).map_err(|e| crate::error::Error::Protocol(format!("user profile decode: {e}")))
    }

    pub fn invalidate_user_profile(&self, user: Option<UserId>) {
        self.inner.profiles.lock().invalidate(user);
    }

    pub async fn get_mutual_friends(&self, user: UserId) -> Result<Vec<User>> {
        self.call(Method::GET, &format!("/users/{user}/relationships"), Body::None).await
    }

    pub async fn get_user_note(&self, user: UserId) -> Result<String> {
        let cell = self.inner.notes.lock().entry(user.0).or_default().clone();
        cell.get_or_try_init(|| async {
            match self.call::<Note>(Method::GET, &format!("/users/@me/notes/{user}"), Body::None).await {
                Ok(n) => Ok(n.note),
                Err(crate::Error::Api { status: 404, .. }) => Ok(String::new()),
                Err(e) => Err(e),
            }
        })
        .await
        .cloned()
    }

    pub fn cache_user_note(&self, user: UserId, note: &str) {
        let cell = tokio::sync::OnceCell::new_with(Some(note.to_owned()));
        self.inner.notes.lock().insert(user.0, std::sync::Arc::new(cell));
    }

    pub async fn set_user_note(&self, user: UserId, note: &str) -> Result<()> {
        self.guarded_write(&super::guard::GuardedWrite::set_note(user.0, note)).await?;
        self.cache_user_note(user, note);
        Ok(())
    }

    pub async fn update_status_settings(
        &self,
        status: Option<&str>,
        custom: Option<Option<&CustomStatus>>,
    ) -> Result<()> {
        self.call_empty(Method::PATCH, "/users/@me/settings", Body::Json(status_body(status, custom))).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(
            profile_path(Snowflake(7), None),
            "/users/7/profile?type=popout&with_mutual_guilds=true&with_mutual_friends=true&with_mutual_friends_count=true"
        );
        assert!(profile_path(Snowflake(7), Some(Snowflake(9))).ends_with("&guild_id=9"));
    }

    #[test]
    fn status_bodies() {
        assert_eq!(status_body(Some("dnd"), None), json!({"status": "dnd"}));
        assert_eq!(status_body(None, Some(None)), json!({"custom_status": null}));
        let c = CustomStatus { text: Some("hi".into()), ..Default::default() };
        assert_eq!(status_body(Some("idle"), Some(Some(&c))), json!({"status": "idle", "custom_status": {"text": "hi"}}));
    }

    #[test]
    fn parse_profile() {
        let p: UserProfile = serde_json::from_str(
            r#"{"user":{"id":"1","username":"a","global_name":"A","bio":"x"},
                "user_profile":{"bio":"global bio","pronouns":"they/them","accent_color":null,"banner":"abc"},
                "guild_member":{"nick":"Nick","roles":["5","6"],"joined_at":"2020-01-01T00:00:00+00:00"},
                "guild_member_profile":{"bio":"","pronouns":"he/him"},
                "mutual_guilds":[{"id":"3","nick":null}],"badges":null,"premium_type":2}"#,
        )
        .unwrap();
        assert_eq!(p.bio(), "global bio");
        assert_eq!(p.pronouns(), "he/him");
        assert_eq!(p.guild_member.as_ref().unwrap().roles, vec![Snowflake(5), Snowflake(6)]);
        assert_eq!(p.mutual_guilds[0].id, Snowflake(3));
        assert!(p.badges.is_empty());
    }

    #[test]
    fn profile_cache_ttl_cross_reuse_eviction_and_invalidation() {
        let mut cache = ProfileCache::default();
        let t0 = Instant::now();
        let val_a = json!({"user": {"id": "1", "username": "a"}});
        let val_g = json!({"user": {"id": "2", "username": "b"}});

        cache.insert((1, None, true), val_a.clone(), t0);
        // Raw non-popout lookup reuses full popout entry within TTL.
        assert_eq!(cache.get_fresh((1, None, false), t0 + Duration::from_secs(10)), Some(val_a.clone()));
        // Expired after PROFILE_TTL.
        assert_eq!(cache.get_fresh((1, None, true), t0 + PROFILE_TTL), None);

        cache.insert((2, Some(99), true), val_g.clone(), t0);
        assert_eq!(cache.get_fresh((2, None, false), t0 + Duration::from_secs(5)), Some(val_g));

        // Invalidating one user removes all their keys without touching others.
        cache.invalidate(Some(Snowflake(1)));
        assert_eq!(cache.get_fresh((1, None, true), t0), None);
        assert!(cache.get_fresh((2, Some(99), true), t0).is_some());

        // Enforce MAX_PROFILE_CACHE cap.
        for i in 10..(10 + MAX_PROFILE_CACHE as u64 + 10) {
            cache.insert((i, None, false), json!({"user": {"id": i.to_string(), "username": "u"}}), t0 + Duration::from_millis(i));
        }
        assert_eq!(cache.entries.len(), MAX_PROFILE_CACHE);
    }

    #[tokio::test]
    async fn get_user_profile_coalesces_concurrent_requests_and_invalidates() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            let body_v1 = r#"{"user":{"id":"7","username":"a","global_name":"A","bio":"v1"},"widgets":[{"id":"w1"}]}"#;
            let body_v2 = r#"{"user":{"id":"7","username":"a","global_name":"A","bio":"v2"},"widgets":[{"id":"w2"}]}"#;
            for body in [body_v1, body_v2] {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = Vec::new();
                loop {
                    let mut tmp = [0u8; 1024];
                    let n = sock.read(&mut tmp).await.unwrap();
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                requests.push(String::from_utf8(buf).unwrap());
                let resp = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
            requests
        });

        let rest = RestClient::with_base(Some("t".into()), crate::ClientProperties::linux_desktop(), format!("http://{addr}"));
        let (a, b, c, d) = tokio::join!(
            rest.get_user_profile(Snowflake(7), None),
            rest.get_user_profile(Snowflake(7), None),
            rest.get_user_profile_json(Snowflake(7), None, true),
            rest.get_user_profile_json(Snowflake(7), None, true),
        );
        assert_eq!(a.unwrap().user.bio.as_deref(), Some("v1"));
        assert_eq!(b.unwrap().user.bio.as_deref(), Some("v1"));
        assert_eq!(c.unwrap()["user"]["bio"], "v1");
        assert_eq!(d.unwrap()["user"]["bio"], "v1");

        // Follow-up raw profile call reuses cached popout entry without hitting the server.
        let raw = rest.get_user_profile_json(Snowflake(7), None, false).await.unwrap();
        assert_eq!(raw["widgets"][0]["id"], "w1");

        rest.invalidate_user_profile(Some(Snowflake(7)));
        let updated = rest.get_user_profile(Snowflake(7), None).await.unwrap();
        assert_eq!(updated.user.bio.as_deref(), Some("v2"));

        let reqs = server.await.unwrap();
        assert_eq!(reqs.len(), 2);
        assert!(reqs[0].starts_with("GET /users/7/profile?type=popout"));
        assert!(reqs[1].starts_with("GET /users/7/profile?type=popout"));
    }
}
