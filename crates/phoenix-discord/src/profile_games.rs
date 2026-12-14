use reqwest::Method;
use serde_json::Value;

use super::{DiscordBackend, api_err};
use phoenix_backend::backend::BoxFuture;
use phoenix_model::Id;
use phoenix_backend::types::profile_games::GameWidget;

impl DiscordBackend {
    pub(super) fn game_widgets_impl(&self, user: Id) -> BoxFuture<Vec<GameWidget>> {
        self.with_session(move |_, s| async move {
            let prof = s.rest.get_user_profile_json(crate::convert::sf(user), None, false).await.map_err(api_err)?;
            let widgets = prof.get("widgets").and_then(Value::as_array).cloned().unwrap_or_default();
            let lists = phoenix_backend::types::profile_games::widget_ids(&widgets);
            let mut all: Vec<u64> = Vec::new();
            for id in lists.iter().flat_map(|(_, _, ids)| ids) {
                if !all.contains(id) {
                    all.push(*id);
                }
            }
            let found = fetch_games(&s.rest, &all).await;
            let out = lists
                .into_iter()
                .map(|(order, kind, ids)| GameWidget { kind, games: ids.iter().filter_map(|id| found.get(id).cloned()).collect(), order })
                .collect();
            Ok(out)
        })
    }
}

async fn fetch_games(rest: &phoenix_api::RestClient, ids: &[u64]) -> std::collections::HashMap<u64, phoenix_backend::types::profile_games::Game> {
    let mut found = std::collections::HashMap::new();
    for chunk in ids.chunks(20) {
        let query = chunk.iter().map(|id| format!("game_ids={id}")).collect::<Vec<_>>().join("&");
        let Ok(v) = rest.request_json(Method::GET, &format!("/games?{query}"), None).await else { continue };
        for game in v.as_array().into_iter().flatten() {
            if let Some(id) = game.get("id").and_then(Value::as_str).and_then(|x| x.parse::<u64>().ok()) {
                found.insert(id, phoenix_backend::types::profile_games::parse_game(id, game));
            }
        }
    }
    found
}

impl DiscordBackend {
    pub(super) fn games_impl(&self, ids: Vec<u64>) -> BoxFuture<Vec<phoenix_backend::types::profile_games::Game>> {
        self.with_session(move |_, s| async move {
            let mut found = fetch_games(&s.rest, &ids).await;
            Ok(ids.iter().filter_map(|id| found.remove(id)).collect())
        })
    }
}

impl DiscordBackend {
    pub(super) fn games_autocomplete_impl(&self, query: String) -> BoxFuture<Vec<phoenix_backend::types::game_mention::GameHit>> {
        self.with_session(move |_, s| async move {
            let v = s.rest.request_json(Method::GET, &phoenix_backend::types::game_mention::path(&query), None).await.map_err(api_err)?;
            Ok(phoenix_backend::types::game_mention::parse(&v))
        })
    }
}

pub fn shape_of(v: &Value) -> String {
    match v {
        Value::Object(o) => format!("{{{}}}", o.iter().map(|(k, x)| format!("{k}:{}", shape_of(x))).collect::<Vec<_>>().join(",")),
        Value::Array(a) => format!("[{}]", a.first().map(shape_of).unwrap_or_default()),
        Value::String(s) if s.starts_with("http") || s.starts_with("//") => "url".into(),
        Value::String(_) => "str".into(),
        x => format!("{x}"),
    }
}

impl DiscordBackend {
    pub(super) fn wishlist_acked_impl(&self, user: Id) -> BoxFuture<Option<i64>> {
        self.with_session(move |_, s| async move {
            let prof = s.rest.get_user_profile_json(crate::convert::sf(user), None, false).await.map_err(api_err)?;
            Ok(phoenix_backend::types::wishlist::acked_at(&prof))
        })
    }

    pub(super) fn wishlist_impl(&self, user: Id) -> BoxFuture<Vec<phoenix_backend::types::wishlist::WishItem>> {
        self.with_session(move |_, s| async move {
            let prof = s.rest.get_user_profile_json(crate::convert::sf(user), None, false).await.map_err(api_err)?;
            let Some(id) = phoenix_backend::types::wishlist::first_id(&prof) else { return Ok(Vec::new()) };
            let v = s.rest.request_json(Method::GET, &format!("/wishlists/{id}?source=user_profile"), None).await.map_err(api_err)?;
            if std::env::var_os("PHX_DEBUG_WISHLIST").is_some() {
                eprintln!("wishlist shape {}", shape_of(&v));
            }
            let mut items = phoenix_backend::types::wishlist::items(&v);
            for it in items.iter_mut().filter(|it| it.wishlist.is_empty()) {
                it.wishlist = id.clone().into();
            }
            Ok(items)
        })
    }
}
