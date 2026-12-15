use futures::StreamExt;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{
    Arc, Once,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;
use tokio_tungstenite::{connect_async, tungstenite::Message};

use super::{Inner, Session, self_presence};

static WATCH: Once = Once::new();
static NAME_CACHE: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
static ASSET_CACHE: Mutex<Option<HashMap<(String, String), String>>> = Mutex::new(None);
static BOUND_SOCKET: Mutex<Option<PathBuf>> = Mutex::new(None);

const DEFAULT_URL: &str = "ws://127.0.0.1:1337";
const MAX_CACHE: usize = 64;
const SECONDS_MS_CUTOFF: i64 = 100_000_000_000;

#[cfg(any(unix, windows))]
const OP_HANDSHAKE: u32 = 0;
#[cfg(any(unix, windows))]
const OP_FRAME: u32 = 1;
#[cfg(any(unix, windows))]
const OP_CLOSE: u32 = 2;
#[cfg(any(unix, windows))]
const OP_PING: u32 = 3;
#[cfg(any(unix, windows))]
const OP_PONG: u32 = 4;
#[cfg(any(unix, windows))]
const MAX_IPC_FRAME: usize = 256 * 1024;
#[cfg(any(unix, windows))]
static NEXT_IPC_ID: AtomicU64 = AtomicU64::new(1);

pub(super) fn watch(inner: &Arc<Inner>) {
    WATCH.call_once(|| {
        let rt = inner.rt.clone();
        #[cfg(any(unix, windows))]
        if std::env::var_os("PHX_NO_IPC").is_none() {
            let ipc_inner = inner.clone();
            rt.spawn(async move {
                run_ipc_server(ipc_inner).await;
            });
        }
        let ws_inner = inner.clone();
        let url = std::env::var("PHX_ARRPC_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned());
        rt.spawn(async move {
            run_ws_bridge(ws_inner, url).await;
        });
    });
}

async fn run_ws_bridge(inner: Arc<Inner>, url: String) {
    let mut backoff = Duration::from_secs(2);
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
                    let Some(socket_id) = v.get("socketId").and_then(Value::as_str).map(str::to_owned) else {
                        continue;
                    };
                    let raw = v.get("activity").filter(|a| a.is_object());
                    apply_rpc(&inner, format!("ws:{socket_id}"), None, raw).await;
                }
                self_presence::clear_rpc_prefix(&inner, "ws:");
            }
            Err(_) => {
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(30));
            }
        }
    }
}

pub(super) async fn refresh_on_ready(inner: Arc<Inner>, session: Arc<Session>) {
    let entries = self_presence::rpc_snapshot();
    if entries.is_empty() {
        return;
    }
    let mut updated = false;
    for (key, mut act) in entries {
        let before = act.clone();
        resolve_app_name(&session, &mut act).await;
        resolve_assets(&session, &mut act).await;
        if act != before {
            self_presence::set_rpc(&inner, key, Some(act));
            updated = true;
        }
    }
    if !updated {
        self_presence::resend(&session);
    }
}

pub(super) fn cleanup_socket() {
    if let Some(path) = BOUND_SOCKET.lock().take() {
        let _ = std::fs::remove_file(path);
    }
}

async fn apply_rpc(inner: &Arc<Inner>, key: String, fallback_app_id: Option<&str>, raw: Option<&Value>) {
    let act = match raw.and_then(|v| normalize_activity(fallback_app_id, v)) {
        Some(mut a) => {
            let session = inner.session.lock().clone();
            if let Some(session) = session {
                resolve_app_name(&session, &mut a).await;
                resolve_assets(&session, &mut a).await;
            } else if a.get("name").and_then(Value::as_str).is_none_or(|s| s.trim().is_empty())
                && let Some(obj) = a.as_object_mut()
            {
                obj.insert("name".into(), json!("Activity"));
            }
            Some(a)
        }
        None => None,
    };
    self_presence::set_rpc(inner, key, act);
}

fn non_empty_str(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn timestamp_ms(v: &Value) -> Option<i64> {
    let n = match v {
        Value::Number(num) => num.as_i64().or_else(|| num.as_f64().map(|f| f.floor() as i64)),
        Value::String(s) => s.trim().parse::<f64>().ok().map(|f| f.floor() as i64),
        _ => None,
    }?;
    if n <= 0 {
        return None;
    }
    Some(if n < SECONDS_MS_CUTOFF { n.saturating_mul(1000) } else { n })
}

pub(crate) fn normalize_activity(fallback_app_id: Option<&str>, raw: &Value) -> Option<Value> {
    let src = raw.as_object()?;
    let mut out = Map::new();

    if let Some(id) = app_id(raw).or_else(|| {
        fallback_app_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }) {
        out.insert("application_id".into(), json!(id));
    }

    if let Some(name) = non_empty_str(src.get("name")) {
        out.insert("name".into(), json!(name));
    }

    let kind = src
        .get("type")
        .and_then(Value::as_u64)
        .filter(|t| *t <= 5)
        .unwrap_or(0);
    out.insert("type".into(), json!(kind));

    if let Some(dt) = src.get("status_display_type").and_then(Value::as_u64).filter(|t| *t <= 2) {
        out.insert("status_display_type".into(), json!(dt));
    }

    for key in ["details", "state", "url"] {
        if let Some(val) = non_empty_str(src.get(key)) {
            out.insert(key.into(), json!(val));
        }
    }

    if let Some(ts) = src.get("timestamps").and_then(Value::as_object) {
        let mut ts_out = Map::new();
        for key in ["start", "end"] {
            if let Some(ms) = ts.get(key).and_then(timestamp_ms) {
                ts_out.insert(key.into(), json!(ms));
            }
        }
        if !ts_out.is_empty() {
            out.insert("timestamps".into(), Value::Object(ts_out));
        }
    }

    if let Some(assets) = src.get("assets").and_then(Value::as_object) {
        let mut assets_out = Map::new();
        for key in ["large_image", "large_text", "small_image", "small_text"] {
            if let Some(val) = non_empty_str(assets.get(key)) {
                assets_out.insert(key.into(), json!(val));
            }
        }
        if !assets_out.is_empty() {
            out.insert("assets".into(), Value::Object(assets_out));
        }
    }

    if let Some(party) = src.get("party").and_then(Value::as_object) {
        let mut party_out = Map::new();
        if let Some(id) = non_empty_str(party.get("id")) {
            party_out.insert("id".into(), json!(id));
        }
        if let Some(size) = party.get("size").and_then(Value::as_array)
            && size.len() >= 2
            && let (Some(cur), Some(max)) = (size[0].as_u64(), size[1].as_u64())
        {
            party_out.insert("size".into(), json!([cur, max]));
        }
        if !party_out.is_empty() {
            out.insert("party".into(), Value::Object(party_out));
        }
    }

    let mut meta_out = src.get("metadata").and_then(Value::as_object).cloned().unwrap_or_default();
    if let Some(btns) = src.get("buttons").and_then(Value::as_array) {
        let mut labels = Vec::new();
        let mut urls = Vec::new();
        for b in btns {
            if labels.len() >= 2 {
                break;
            }
            if let Some(label) = b.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                labels.push(json!(label));
            } else if let Some(obj) = b.as_object()
                && let Some(label) = non_empty_str(obj.get("label"))
            {
                labels.push(json!(label));
                if let Some(url) = non_empty_str(obj.get("url")) {
                    urls.push(json!(url));
                }
            }
        }
        if !labels.is_empty() {
            out.insert("buttons".into(), Value::Array(labels));
        }
        if !urls.is_empty() && !meta_out.contains_key("button_urls") {
            meta_out.insert("button_urls".into(), Value::Array(urls));
        }
    }
    if !meta_out.is_empty() {
        out.insert("metadata".into(), Value::Object(meta_out));
    }

    let flags = src
        .get("flags")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| u64::from(src.get("instance").and_then(Value::as_bool) == Some(true)));
    if flags > 0 {
        out.insert("flags".into(), json!(flags));
    }

    Some(Value::Object(out))
}

async fn resolve_app_name(session: &Session, act: &mut Value) {
    let id = app_id(act);
    let Some(obj) = act.as_object_mut() else {
        return;
    };
    let current = obj.get("name").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if !current.is_empty() && current != "Activity" {
        return;
    }

    if let Some(app_id) = id {
        if let Some(name) = NAME_CACHE.lock().as_ref().and_then(|c| c.get(&app_id).cloned()) {
            obj.insert("name".into(), json!(name));
            return;
        }
        let path = format!("/oauth2/applications/{app_id}/rpc");
        if let Ok(resp) = session
            .rest
            .request_json(reqwest::Method::GET, &path, None)
            .await
            && let Some(name) = resp.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty())
        {
            let mut guard = NAME_CACHE.lock();
            let cache = guard.get_or_insert_with(HashMap::new);
            if cache.len() >= MAX_CACHE {
                cache.clear();
            }
            cache.insert(app_id, name.to_owned());
            obj.insert("name".into(), json!(name));
            return;
        }
    }

    obj.insert("name".into(), json!("Activity"));
}

async fn resolve_assets(session: &Session, act: &mut Value) {
    let Some(app_id) = app_id(act) else {
        return;
    };
    let Some(assets) = act.get_mut("assets").and_then(Value::as_object_mut) else {
        return;
    };

    let mut pending = Vec::new();
    {
        let cache = ASSET_CACHE.lock();
        for key in ["large_image", "small_image"] {
            if let Some(url) = assets.get(key).and_then(Value::as_str)
                && (url.starts_with("http://") || url.starts_with("https://"))
            {
                if let Some(mp) = cache.as_ref().and_then(|c| c.get(&(app_id.clone(), url.to_owned())).cloned()) {
                    assets.insert(key.into(), json!(mp));
                } else {
                    pending.push((key, url.to_owned()));
                }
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

    let mut guard = ASSET_CACHE.lock();
    let cache = guard.get_or_insert_with(HashMap::new);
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
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| v.as_u64().map(|n| n.to_string()))
    })
}

#[cfg(unix)]
fn ipc_runtime_dir() -> PathBuf {
    for var in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
        if let Some(val) = std::env::var_os(var)
            && !val.is_empty()
        {
            return PathBuf::from(val);
        }
    }
    PathBuf::from("/tmp")
}

#[cfg(any(unix, windows))]
pub(crate) fn encode_ipc_frame(op: u32, payload: &Value) -> Vec<u8> {
    let body = payload.to_string();
    let len = body.len() as u32;
    let mut buf = Vec::with_capacity(8 + body.len());
    buf.extend_from_slice(&op.to_le_bytes());
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(body.as_bytes());
    buf
}

#[cfg(any(unix, windows))]
pub(crate) async fn read_ipc_frame<R: tokio::io::AsyncRead + Unpin>(reader: &mut R) -> std::io::Result<Option<(u32, Value)>> {
    use tokio::io::AsyncReadExt as _;
    let mut header = [0u8; 8];
    match reader.read_exact(&mut header).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let op = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if len > MAX_IPC_FRAME {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "ipc frame too large"));
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).await?;
    let val = serde_json::from_slice::<Value>(&buf)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    Ok(Some((op, val)))
}

#[cfg(unix)]
async fn is_socket_live(path: &std::path::Path) -> bool {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let Ok(Ok(mut stream)) = tokio::time::timeout(Duration::from_millis(250), tokio::net::UnixStream::connect(path)).await else {
        return false;
    };
    let ping = encode_ipc_frame(OP_PING, &json!(1));
    if stream.write_all(&ping).await.is_err() {
        return false;
    }
    let mut hdr = [0u8; 8];
    match tokio::time::timeout(Duration::from_millis(250), stream.read_exact(&mut hdr)).await {
        Ok(Ok(_)) => true,
        Ok(Err(_)) => false,
        Err(_) => true,
    }
}

#[cfg(unix)]
pub(crate) async fn bind_ipc_listener(dir: &std::path::Path) -> Option<(tokio::net::UnixListener, PathBuf)> {
    for slot in 0..10 {
        let path = dir.join(format!("discord-ipc-{slot}"));
        if path.exists() {
            if is_socket_live(&path).await {
                continue;
            }
            let _ = std::fs::remove_file(&path);
        }
        match tokio::net::UnixListener::bind(&path) {
            Ok(listener) => return Some((listener, path)),
            Err(_) => continue,
        }
    }
    None
}

#[cfg(any(unix, windows))]
fn ipc_ready_payload() -> Value {
    json!({
        "cmd": "DISPATCH",
        "evt": "READY",
        "nonce": null,
        "data": {
            "v": 1,
            "config": {
                "cdn_host": "cdn.discordapp.com",
                "api_endpoint": "//discord.com/api",
                "environment": "production"
            },
            "user": {
                "id": "1045800378228281345",
                "username": "phoenix",
                "discriminator": "0",
                "global_name": "Discord Phoenix",
                "avatar": "cfefa4d9839fb4bdf030f91c2a13e95c",
                "bot": false,
                "flags": 0,
                "premium_type": 0
            }
        }
    })
}

#[cfg(unix)]
async fn run_ipc_server(inner: Arc<Inner>) {
    let dir = ipc_runtime_dir();
    let Some((listener, path)) = bind_ipc_listener(&dir).await else {
        tracing::warn!("discord-ipc: no free slot in {}", dir.display());
        return;
    };
    *BOUND_SOCKET.lock() = Some(path.clone());
    tracing::info!("discord-ipc listening on {}", path.display());
    while let Ok((stream, _)) = listener.accept().await {
        let inner = inner.clone();
        tokio::spawn(async move {
            handle_ipc_client(inner, stream).await;
        });
    }
}

#[cfg(unix)]
pub(crate) async fn handle_ipc_client(inner: Arc<Inner>, stream: tokio::net::UnixStream) {
    let (reader, writer) = stream.into_split();
    handle_ipc_stream(inner, reader, writer).await;
}

#[cfg(any(windows, test))]
pub(crate) fn windows_pipe_name(slot: u8) -> String {
    format!(r"\\.\pipe\discord-ipc-{slot}")
}

#[cfg(windows)]
async fn run_ipc_server(inner: Arc<Inner>) {
    use tokio::net::windows::named_pipe::ServerOptions;
    let mut chosen = None;
    for slot in 0..10 {
        let name = windows_pipe_name(slot);
        match ServerOptions::new().first_pipe_instance(true).create(&name) {
            Ok(server) => {
                chosen = Some((server, name));
                break;
            }
            Err(_) => continue,
        }
    }
    let Some((mut server, name)) = chosen else {
        tracing::warn!("discord-ipc: no free Windows named pipe slot");
        return;
    };
    tracing::info!("discord-ipc listening on {name}");
    loop {
        if server.connect().await.is_err() {
            break;
        }
        let connected = server;
        let inner_conn = inner.clone();
        tokio::spawn(async move {
            let (reader, writer) = tokio::io::split(connected);
            handle_ipc_stream(inner_conn, reader, writer).await;
        });
        match ServerOptions::new().first_pipe_instance(false).create(&name) {
            Ok(next) => server = next,
            Err(e) => {
                tracing::warn!("discord-ipc named pipe rebind failed: {e}");
                break;
            }
        }
    }
}

#[cfg(any(unix, windows))]
pub(crate) async fn handle_ipc_stream<R, W>(inner: Arc<Inner>, mut reader: R, mut writer: W)
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    use tokio::io::AsyncWriteExt as _;
    let conn_id = NEXT_IPC_ID.fetch_add(1, Ordering::Relaxed);
    let key = format!("ipc:{conn_id}");
    let mut client_id: Option<String> = None;

    while let Ok(Some((op, val))) = read_ipc_frame(&mut reader).await {
        match op {
            OP_PING => {
                if writer.write_all(&encode_ipc_frame(OP_PONG, &val)).await.is_err() {
                    break;
                }
            }
            OP_HANDSHAKE => {
                if client_id.is_some() {
                    let _ = writer.write_all(&encode_ipc_frame(OP_CLOSE, &json!({"code": 1003, "message": "already handshook"}))).await;
                    break;
                }
                let ver = val.get("v").and_then(Value::as_u64);
                let cid = val.get("client_id").and_then(|v| {
                    v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).or_else(|| v.as_u64().map(|n| n.to_string()))
                });
                if ver != Some(1) || cid.is_none() {
                    let _ = writer.write_all(&encode_ipc_frame(OP_CLOSE, &json!({"code": 4000, "message": "Invalid Client ID or Version"}))).await;
                    break;
                }
                client_id = cid;
                if writer.write_all(&encode_ipc_frame(OP_FRAME, &ipc_ready_payload())).await.is_err() {
                    break;
                }
            }
            OP_FRAME => {
                let Some(ref cid) = client_id else {
                    let _ = writer.write_all(&encode_ipc_frame(OP_CLOSE, &json!({"code": 1003, "message": "handshake required"}))).await;
                    break;
                };
                let cmd = val.get("cmd").and_then(Value::as_str).unwrap_or_default();
                let nonce = val.get("nonce").cloned().unwrap_or(Value::Null);
                let args = val.get("args").cloned().unwrap_or(Value::Null);
                let resp = match cmd {
                    "SET_ACTIVITY" => {
                        let raw_act = args.get("activity").filter(|v| !v.is_null());
                        apply_rpc(&inner, key.clone(), Some(cid), raw_act).await;
                        json!({
                            "cmd": "SET_ACTIVITY",
                            "data": raw_act.cloned().unwrap_or(Value::Null),
                            "evt": null,
                            "nonce": nonce
                        })
                    }
                    "SUBSCRIBE" | "UNSUBSCRIBE" => json!({
                        "cmd": cmd,
                        "data": { "evt": val.get("evt").cloned().unwrap_or(Value::Null) },
                        "evt": null,
                        "nonce": nonce
                    }),
                    "CONNECTIONS_CALLBACK" => json!({
                        "cmd": cmd,
                        "data": { "code": 1000 },
                        "evt": "ERROR",
                        "nonce": nonce
                    }),
                    _ => json!({
                        "cmd": cmd,
                        "data": null,
                        "evt": null,
                        "nonce": nonce
                    }),
                };
                if writer.write_all(&encode_ipc_frame(OP_FRAME, &resp)).await.is_err() {
                    break;
                }
            }
            OP_CLOSE => break,
            _ => break,
        }
    }

    self_presence::set_rpc(&inner, key, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_id_accepts_string_and_number() {
        assert_eq!(app_id(&json!({"application_id": "886578863147192350"})), Some("886578863147192350".into()));
        assert_eq!(app_id(&json!({"application_id": 12345})), Some("12345".into()));
        assert_eq!(app_id(&json!({})), None);
    }

    #[test]
    fn normalize_activity_maps_full_set_activity_payload() {
        let raw = json!({
            "name": "Cider",
            "type": 2,
            "status_display_type": 2,
            "details": "Risk",
            "state": "Deftones",
            "timestamps": { "start": 1_700_000_000, "end": 1_700_000_240_000i64 },
            "assets": {
                "large_image": "https://example.com/cover.jpg",
                "large_text": "Diamond Eyes",
                "small_image": "apple_music",
                "small_text": "Apple Music",
                "unused_empty": "   "
            },
            "party": { "id": "party-1", "size": [2, 5] },
            "buttons": [
                { "label": "Listen", "url": "https://music.apple.com/track/1" },
                { "label": "Open", "url": "https://example.com" },
                { "label": "Extra", "url": "https://ignored.com" }
            ],
            "instance": true
        });

        let norm = normalize_activity(Some("886578863147192350"), &raw).unwrap();
        assert_eq!(norm["application_id"], "886578863147192350");
        assert_eq!(norm["name"], "Cider");
        assert_eq!(norm["type"], 2);
        assert_eq!(norm["status_display_type"], 2);
        assert_eq!(norm["details"], "Risk");
        assert_eq!(norm["state"], "Deftones");
        assert_eq!(norm["timestamps"], json!({ "start": 1_700_000_000_000i64, "end": 1_700_000_240_000i64 }));
        assert_eq!(
            norm["assets"],
            json!({
                "large_image": "https://example.com/cover.jpg",
                "large_text": "Diamond Eyes",
                "small_image": "apple_music",
                "small_text": "Apple Music"
            })
        );
        assert_eq!(norm["party"], json!({ "id": "party-1", "size": [2, 5] }));
        assert_eq!(norm["buttons"], json!(["Listen", "Open"]));
        assert_eq!(norm["metadata"]["button_urls"], json!(["https://music.apple.com/track/1", "https://example.com"]));
        assert_eq!(norm["flags"], 1);
    }

    #[test]
    fn normalize_activity_handles_partial_payload_without_empty_fields() {
        let raw = json!({
            "details": "   ",
            "state": "",
            "timestamps": { "start": 1_700_000_050 },
            "assets": { "large_image": "" }
        });
        let norm = normalize_activity(Some("999"), &raw).unwrap();
        assert_eq!(norm["application_id"], "999");
        assert_eq!(norm["type"], 0);
        assert_eq!(norm["timestamps"], json!({ "start": 1_700_000_050_000i64 }));
        assert!(norm.get("details").is_none());
        assert!(norm.get("state").is_none());
        assert!(norm.get("assets").is_none());
        assert!(norm.get("buttons").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn ipc_client_sets_and_clears_activity_on_null_and_disconnect() {
        use tokio::io::AsyncWriteExt as _;

        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let dir = std::env::temp_dir().join(format!("phx-ipc-test-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();

            // Create an orphaned stale socket file at slot 0 to verify orphan cleanup
            let stale_path = dir.join("discord-ipc-0");
            {
                let _stale = std::os::unix::net::UnixListener::bind(&stale_path).unwrap();
            }
            assert!(stale_path.exists());

            let (listener, bound_path) = bind_ipc_listener(&dir).await.unwrap();
            assert_eq!(bound_path, stale_path);

            let inner = Arc::new(Inner {
                rt: tokio::runtime::Handle::current(),
                sink: Mutex::new(None),
                session: Mutex::new(None),
                mfa_ticket: Mutex::new(None),
                mfa_instance: Mutex::new(None),
                mfa_opts: Mutex::new(Default::default()),
                suspended_token: Mutex::new(None),
                remote_auth: Mutex::new(None),
                pre_rest: Mutex::new(None),
                pre_fingerprint: Mutex::new(None),
                pre_session_pages: Mutex::new(Vec::new()),
                store: Arc::new(super::super::store::MemoryStore::default()),
                saved_token: Mutex::new(None),
                restore_gen: std::sync::atomic::AtomicU64::new(0),
                props: phoenix_api::ClientProperties::default(),
            });

            let server_inner = inner.clone();
            self_presence::clear_rpc_prefix(&inner, "ipc:");
            let server_task = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                handle_ipc_client(server_inner, stream).await;
            });

            let mut client = tokio::net::UnixStream::connect(&bound_path).await.unwrap();
            client.write_all(&encode_ipc_frame(OP_HANDSHAKE, &json!({"v": 1, "client_id": "123456"}))).await.unwrap();
            let (op, ready) = read_ipc_frame(&mut client).await.unwrap().unwrap();
            assert_eq!(op, OP_FRAME);
            assert_eq!(ready["evt"], "READY");

            client
                .write_all(&encode_ipc_frame(
                    OP_FRAME,
                    &json!({
                        "cmd": "SET_ACTIVITY",
                        "args": {
                            "pid": 42,
                            "activity": {
                                "name": "Neovim",
                                "type": 0,
                                "details": "Editing Rust",
                                "timestamps": { "start": 1_700_000_100 }
                            }
                        },
                        "nonce": "n1"
                    }),
                ))
                .await
                .unwrap();
            let (op, reply) = read_ipc_frame(&mut client).await.unwrap().unwrap();
            assert_eq!(op, OP_FRAME);
            assert_eq!(reply["nonce"], "n1");
            assert_eq!(self_presence::rpc_snapshot().len(), 1);
            assert_eq!(self_presence::rpc_snapshot()[0].1["name"], "Neovim");

            // Clearing with activity: null removes RPC entry
            client
                .write_all(&encode_ipc_frame(
                    OP_FRAME,
                    &json!({ "cmd": "SET_ACTIVITY", "args": { "pid": 42, "activity": null }, "nonce": "n2" }),
                ))
                .await
                .unwrap();
            let (_, reply2) = read_ipc_frame(&mut client).await.unwrap().unwrap();
            assert_eq!(reply2["nonce"], "n2");
            assert!(self_presence::rpc_snapshot().is_empty());

            // Set again, then disconnect client -> disconnect must clear RPC entry
            client
                .write_all(&encode_ipc_frame(
                    OP_FRAME,
                    &json!({
                        "cmd": "SET_ACTIVITY",
                        "args": { "pid": 42, "activity": { "name": "Cider", "type": 2 } },
                        "nonce": "n3"
                    }),
                ))
                .await
                .unwrap();
            let _ = read_ipc_frame(&mut client).await.unwrap().unwrap();
            assert_eq!(self_presence::rpc_snapshot().len(), 1);

            drop(client);
            server_task.await.unwrap();
            assert!(self_presence::rpc_snapshot().is_empty());

            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    #[test]
    fn ipc_stream_handles_handshake_ping_activity_and_disconnect() {
        use tokio::io::AsyncWriteExt as _;

        assert_eq!(windows_pipe_name(0), r"\\.\pipe\discord-ipc-0");

        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let inner = Arc::new(Inner {
                rt: tokio::runtime::Handle::current(),
                sink: Mutex::new(None),
                session: Mutex::new(None),
                mfa_ticket: Mutex::new(None),
                mfa_instance: Mutex::new(None),
                mfa_opts: Mutex::new(Default::default()),
                suspended_token: Mutex::new(None),
                remote_auth: Mutex::new(None),
                pre_rest: Mutex::new(None),
                pre_fingerprint: Mutex::new(None),
                pre_session_pages: Mutex::new(Vec::new()),
                store: Arc::new(super::super::store::MemoryStore::default()),
                saved_token: Mutex::new(None),
                restore_gen: std::sync::atomic::AtomicU64::new(0),
                props: phoenix_api::ClientProperties::default(),
            });
            self_presence::clear_rpc_prefix(&inner, "ipc:");

            let (client_stream, server_stream) = tokio::io::duplex(4096);
            let (server_read, server_write) = tokio::io::split(server_stream);
            let (mut client_read, mut client_write) = tokio::io::split(client_stream);

            let server_task = tokio::spawn(handle_ipc_stream(inner.clone(), server_read, server_write));

            client_write
                .write_all(&encode_ipc_frame(OP_HANDSHAKE, &json!({"v": 1, "client_id": "42"})))
                .await
                .unwrap();
            let (op, ready) = read_ipc_frame(&mut client_read).await.unwrap().unwrap();
            assert_eq!(op, OP_FRAME);
            assert_eq!(ready["evt"], "READY");

            client_write.write_all(&encode_ipc_frame(OP_PING, &json!({"n": 1}))).await.unwrap();
            let (op, pong) = read_ipc_frame(&mut client_read).await.unwrap().unwrap();
            assert_eq!(op, OP_PONG);
            assert_eq!(pong["n"], 1);

            client_write
                .write_all(&encode_ipc_frame(
                    OP_FRAME,
                    &json!({
                        "cmd": "SET_ACTIVITY",
                        "args": { "pid": 1, "activity": { "name": "Cider", "type": 2 } },
                        "nonce": "w1"
                    }),
                ))
                .await
                .unwrap();
            let (_, reply) = read_ipc_frame(&mut client_read).await.unwrap().unwrap();
            assert_eq!(reply["nonce"], "w1");
            assert_eq!(self_presence::rpc_snapshot().len(), 1);

            drop(client_write);
            drop(client_read);
            server_task.await.unwrap();
            assert!(self_presence::rpc_snapshot().is_empty());
        });
    }
}
