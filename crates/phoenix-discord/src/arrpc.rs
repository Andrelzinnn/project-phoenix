use futures::StreamExt;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Once};
use std::time::Duration;
use tokio_tungstenite::{connect_async, tungstenite::Message};

use super::{Inner, Session, self_presence};

static WATCH: Once = Once::new();
const DEFAULT_URL: &str = "ws://127.0.0.1:1337";
const MAX_CACHE: usize = 64;

pub(super) fn watch(inner: &Arc<Inner>) {
    WATCH.call_once(|| {
        let rt = inner.rt.clone();
        let inner = inner.clone();
        let url = std::env::var("PHX_ARRPC_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned());
        rt.spawn(async move {
            let mut backoff = Duration::from_secs(2);
            let mut asset_cache: HashMap<(String, String), String> = HashMap::new();
            let mut name_cache: HashMap<String, String> = HashMap::new();
            loop {
                match connect_async(&url).await {
                    Ok((ws, _)) => {
                        backoff = Duration::from_secs(2);
                        let (_, mut read) = ws.split();
                        while let Some(Ok(msg)) = read.next().await {
                            let Message::Text(text) = msg else { continue };
                            let Ok(v) = serde_json::from_str::<Value>(&text) else {
                                continue;
                            };
                            let Some(socket_id) =
                                v.get("socketId").and_then(Value::as_str).map(str::to_owned)
                            else {
                                continue;
                            };
                            let Some(session) = inner.session.lock().clone() else {
                                continue;
                            };
                            let act = match v.get("activity") {
                                Some(a) if a.is_object() => {
                                    let mut a = a.clone();
                                    resolve_app_name(&session, &mut a, &mut name_cache).await;
                                    resolve_assets(&session, &mut a, &mut asset_cache).await;
                                    Some(a)
                                }
                                _ => None,
                            };
                            self_presence::set_rpc(&session, socket_id, act);
                        }
                        if let Some(session) = inner.session.lock().clone() {
                            self_presence::clear_rpc(&session);
                        }
                    }
                    Err(_) => {
                        tokio::time::sleep(backoff).await;
                        backoff = (backoff * 2).min(Duration::from_secs(30));
                    }
                }
            }
        });
    });
}
async fn resolve_app_name(session: &Session, act: &mut Value, cache: &mut HashMap<String, String>) {
    let id = app_id(act);
    let Some(obj) = act.as_object_mut() else {
        return;
    };
    let empty_name = obj
        .get("name")
        .and_then(Value::as_str)
        .is_none_or(|s| s.trim().is_empty());
    if !empty_name {
        return;
    }

    if let Some(app_id) = id {
        if let Some(name) = cache.get(&app_id) {
            obj.insert("name".into(), json!(name));
            return;
        }
        let path = format!("/oauth2/applications/{app_id}/rpc");
        if let Ok(resp) = session
            .rest
            .request_json(reqwest::Method::GET, &path, None)
            .await
            && let Some(name) = resp.get("name").and_then(Value::as_str)
            && !name.trim().is_empty()
        {
            cache.insert(app_id, name.to_owned());
            obj.insert("name".into(), json!(name));
            return;
        }
    }

    obj.insert("name".into(), json!("Activity"));
}

async fn resolve_assets(
    session: &Session,
    act: &mut Value,
    cache: &mut HashMap<(String, String), String>,
) {
    let Some(app_id) = app_id(act) else {
        return;
    };
    let Some(assets) = act.get_mut("assets").and_then(Value::as_object_mut) else {
        return;
    };

    let mut pending = Vec::new();
    for key in ["large_image", "small_image"] {
        if let Some(url) = assets.get(key).and_then(Value::as_str)
            && (url.starts_with("http://") || url.starts_with("https://"))
        {
            if let Some(mp) = cache.get(&(app_id.clone(), url.to_owned())) {
                assets.insert(key.into(), json!(mp));
            } else {
                pending.push((key, url.to_owned()));
            }
        }
    }
    if pending.is_empty() {
        return;
    }

    let urls: Vec<&str> = pending.iter().map(|(_, u)| u.as_str()).collect();
    let path = format!("/applications/{app_id}/external-assets");
    let Ok(resp) = session
        .rest
        .request_json(reqwest::Method::POST, &path, Some(json!({ "urls": urls })))
        .await
    else {
        return;
    };
    let Some(items) = resp.as_array() else { return };

    for ((key, url), item) in pending.into_iter().zip(items.iter()) {
        if let Some(ext) = item.get("external_asset_path").and_then(Value::as_str) {
            let mp = format!("mp:{ext}");
            if cache.len() >= MAX_CACHE {
                cache.clear();
            }
            cache.insert((app_id.clone(), url), mp.clone());
            assets.insert(key.into(), json!(mp));
        }
    }
}
fn app_id(act: &Value) -> Option<String> {
    act.get("application_id").and_then(|v| {
        v.as_str()
            .map(str::to_owned)
            .or_else(|| v.as_u64().map(|n| n.to_string()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_id_accepts_string_and_number() {
        assert_eq!(
            app_id(&json!({"application_id": "886578863147192350"})),
            Some("886578863147192350".into())
        );
        assert_eq!(
            app_id(&json!({"application_id": 12345})),
            Some("12345".into())
        );
        assert_eq!(app_id(&json!({})), None);
    }
}
