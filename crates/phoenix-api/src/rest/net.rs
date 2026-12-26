#[cfg(not(feature = "chrome-tls"))]
pub use reqwest::{Body, Client, ClientBuilder, Error, header, redirect};
#[cfg(feature = "chrome-tls")]
pub use wreq::{Body, Client, ClientBuilder, Error, header, redirect};

use header::{HeaderMap, HeaderName, HeaderValue};

pub const CHROME_TLS: bool = cfg!(feature = "chrome-tls");

pub const ACCEPT_ENCODING: Option<&str> = if CHROME_TLS { Some("gzip, deflate, br, zstd") } else { None };

pub const REST_ORDER: [&str; 27] = [
    "content-length",
    "x-captcha-rqtoken",
    "sec-ch-ua-platform",
    "authorization",
    "x-debug-options",
    "sec-ch-ua",
    "x-failed-requests",
    "sec-ch-ua-mobile",
    "x-discord-timezone",
    "x-captcha-key",
    "x-context-properties",
    "x-super-properties",
    "x-captcha-session-id",
    "x-discord-locale",
    "user-agent",
    "content-type",
    "x-fingerprint",
    "accept",
    "origin",
    "sec-fetch-site",
    "sec-fetch-mode",
    "sec-fetch-dest",
    "referer",
    "accept-encoding",
    "accept-language",
    "cookie",
    "priority",
];

fn rank(name: &str) -> usize {
    let user_agent = REST_ORDER.iter().position(|n| *n == "user-agent").unwrap_or(0);
    REST_ORDER.iter().position(|n| *n == name).map_or(user_agent * 2 - 1, |i| i * 2)
}

pub fn chromium_order(headers: HeaderMap) -> HeaderMap {
    let mut entries: Vec<(HeaderName, HeaderValue)> = Vec::with_capacity(headers.len());
    let mut last: Option<HeaderName> = None;
    for (name, value) in headers {
        if let Some(n) = name {
            last = Some(n);
        }
        if let Some(n) = &last {
            entries.push((n.clone(), value));
        }
    }
    entries.sort_by_key(|(n, _)| rank(n.as_str()));
    let mut out = HeaderMap::with_capacity(entries.len());
    for (n, v) in entries {
        out.append(n, v);
    }
    out
}

pub fn client() -> Client {
    builder().build().expect("http client")
}

#[cfg(feature = "chrome-tls")]
pub fn builder() -> ClientBuilder {
    // Cloudflare WAF (discord.com code 40333) rejects wreq-util's Chrome132+
    // TLS fingerprint (tls_options!(7, CURVES_3), which enables
    // alps_use_new_codepoint(true)); Chrome131 shares the same HTTP/2 options
    // and curves (X25519MLKEM768) without triggering the block.
    let emulation = wreq_util::Emulation::builder()
        .profile(wreq_util::Profile::Chrome131)
        .platform(wreq_util::Platform::Linux)
        .headers(false)
        .build();
    Client::builder().emulation(emulation)
}

#[cfg(not(feature = "chrome-tls"))]
pub fn builder() -> ClientBuilder {
    Client::builder().use_rustls_tls()
}

pub const WS_ORDER: [&str; 12] = [
    "Host",
    "Connection",
    "Pragma",
    "Cache-Control",
    "User-Agent",
    "Upgrade",
    "Origin",
    "Sec-WebSocket-Version",
    "Accept-Encoding",
    "Accept-Language",
    "Sec-WebSocket-Key",
    "Sec-WebSocket-Extensions",
];

pub fn ws_handshake_headers(host: &str, user_agent: &str, accept_language: &str, key: &str, deflate: bool) -> Vec<(&'static str, String)> {
    let mut out = Vec::with_capacity(WS_ORDER.len());
    for name in WS_ORDER {
        let value = match name {
            "Host" => host.to_owned(),
            "Connection" => "Upgrade".into(),
            "Pragma" | "Cache-Control" => "no-cache".into(),
            "User-Agent" => user_agent.to_owned(),
            "Upgrade" => "websocket".into(),
            "Origin" => "https://discord.com".into(),
            "Sec-WebSocket-Version" => "13".into(),
            "Accept-Encoding" => "gzip, deflate, br, zstd".into(),
            "Accept-Language" => accept_language.to_owned(),
            "Sec-WebSocket-Key" => key.to_owned(),
            "Sec-WebSocket-Extensions" if deflate => "permessage-deflate; client_max_window_bits".into(),
            _ => continue,
        };
        out.push((name, value));
    }
    out
}

#[cfg(feature = "chrome-tls")]
pub type WsIo = wreq::Upgraded;
#[cfg(not(feature = "chrome-tls"))]
pub type WsIo = tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>;

pub type WsStream = tokio_tungstenite::WebSocketStream<WsIo>;

#[derive(Debug)]
pub enum WsConnectError {
    Http(Error),
    Ws(tokio_tungstenite::tungstenite::Error),
    Handshake(String),
    Deflate,
}

impl std::fmt::Display for WsConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Http(e) => write!(f, "{e}"),
            Self::Ws(e) => write!(f, "{e}"),
            Self::Handshake(s) => write!(f, "handshake: {s}"),
            Self::Deflate => f.write_str("server negotiated permessage-deflate"),
        }
    }
}

pub fn ws_accept_ok(key: &str, accept: Option<&str>) -> bool {
    accept.is_some_and(|a| a == tokio_tungstenite::tungstenite::handshake::derive_accept_key(key.as_bytes()))
}

#[cfg(feature = "chrome-tls")]
pub async fn ws_connect(client: &Client, url: &str, user_agent: &str, accept_language: &str, deflate: bool) -> Result<WsStream, WsConnectError> {
    use tokio_tungstenite::tungstenite::protocol::Role;
    let parsed = url::Url::parse(url).map_err(|e| WsConnectError::Handshake(e.to_string()))?;
    let host = match (parsed.host_str(), parsed.port()) {
        (Some(h), Some(p)) => format!("{h}:{p}"),
        (Some(h), None) => h.to_owned(),
        _ => return Err(WsConnectError::Handshake("no host".into())),
    };
    let https = url.replacen("wss://", "https://", 1).replacen("ws://", "http://", 1);
    let key = tokio_tungstenite::tungstenite::handshake::client::generate_key();
    let mut headers = HeaderMap::new();
    let mut orig = wreq::header::OrigHeaderMap::new();
    for (name, value) in ws_handshake_headers(&host, user_agent, accept_language, &key, deflate) {
        let (Ok(n), Ok(v)) = (HeaderName::from_bytes(name.as_bytes()), HeaderValue::from_str(&value)) else { continue };
        headers.insert(n, v);
        orig.insert(name);
    }
    let resp = client
        .get(https)
        .version(wreq::Version::HTTP_11)
        .headers(headers)
        .orig_headers(orig)
        .send()
        .await
        .map_err(WsConnectError::Http)?;
    if resp.status() != wreq::StatusCode::SWITCHING_PROTOCOLS {
        return Err(WsConnectError::Handshake(format!("status {}", resp.status())));
    }
    let h = resp.headers();
    let get = |n: &str| h.get(n).and_then(|v| v.to_str().ok()).map(str::to_owned);
    if !get("upgrade").is_some_and(|v| v.eq_ignore_ascii_case("websocket")) {
        return Err(WsConnectError::Handshake("invalid upgrade header".into()));
    }
    if !ws_accept_ok(&key, get("sec-websocket-accept").as_deref()) {
        return Err(WsConnectError::Handshake("invalid accept key".into()));
    }
    if get("sec-websocket-extensions").is_some_and(|e| e.to_ascii_lowercase().contains("permessage-deflate")) {
        return Err(WsConnectError::Deflate);
    }
    let io = resp.upgrade().await.map_err(WsConnectError::Http)?;
    Ok(tokio_tungstenite::WebSocketStream::from_raw_socket(io, Role::Client, None).await)
}

#[cfg(not(feature = "chrome-tls"))]
pub async fn ws_connect(_client: &Client, url: &str, user_agent: &str, accept_language: &str, _deflate: bool) -> Result<WsStream, WsConnectError> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let mut req = url.into_client_request().map_err(WsConnectError::Ws)?;
    let h = req.headers_mut();
    for (name, value) in [("user-agent", user_agent), ("origin", "https://discord.com"), ("accept-language", accept_language)] {
        if let (Ok(n), Ok(v)) = (HeaderName::from_bytes(name.as_bytes()), HeaderValue::from_str(value)) {
            h.insert(n, v);
        }
    }
    tokio_tungstenite::connect_async(req).await.map(|(ws, _)| ws).map_err(WsConnectError::Ws)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(h: &HeaderMap) -> Vec<String> {
        h.iter().map(|(n, _)| n.as_str().to_owned()).collect()
    }

    #[test]
    fn rest_headers_follow_the_measured_chromium_order() {
        let mut h = HeaderMap::new();
        for n in [
            "priority", "cookie", "accept-language", "accept-encoding", "referer", "sec-fetch-dest", "sec-fetch-mode",
            "sec-fetch-site", "origin", "accept", "x-fingerprint", "content-type", "user-agent", "x-discord-locale",
            "x-super-properties", "x-discord-timezone", "sec-ch-ua-mobile", "x-failed-requests", "sec-ch-ua",
            "x-debug-options", "authorization", "sec-ch-ua-platform", "content-length",
        ] {
            h.append(HeaderName::from_static(n), HeaderValue::from_static("v"));
        }
        h.append(HeaderName::from_static("cookie"), HeaderValue::from_static("w"));
        let out = chromium_order(h);
        assert_eq!(
            names(&out),
            [
                "content-length", "sec-ch-ua-platform", "authorization", "x-debug-options", "sec-ch-ua", "x-failed-requests",
                "sec-ch-ua-mobile", "x-discord-timezone", "x-super-properties", "x-discord-locale", "user-agent",
                "content-type", "x-fingerprint", "accept", "origin", "sec-fetch-site", "sec-fetch-mode", "sec-fetch-dest",
                "referer", "accept-encoding", "accept-language", "cookie", "cookie", "priority",
            ]
        );
        let cookies: Vec<_> = out.get_all("cookie").iter().map(|v| v.to_str().unwrap()).collect();
        assert_eq!(cookies, ["v", "w"]);
    }

    #[test]
    fn unknown_headers_sit_with_the_custom_ones_before_user_agent() {
        let mut h = HeaderMap::new();
        h.insert("user-agent", HeaderValue::from_static("ua"));
        h.insert("x-audit-log-reason", HeaderValue::from_static("r"));
        h.insert("x-discord-locale", HeaderValue::from_static("fr"));
        assert_eq!(names(&chromium_order(h)), ["x-discord-locale", "x-audit-log-reason", "user-agent"]);
    }

    #[test]
    fn websocket_upgrade_matches_chromium() {
        let h = ws_handshake_headers("gateway.discord.gg", "UA", "fr", "k==", true);
        let names: Vec<_> = h.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, WS_ORDER);
        assert_eq!(h[1].1, "Upgrade");
        assert_eq!(h[11].1, "permessage-deflate; client_max_window_bits");
        assert_eq!(ws_handshake_headers("g", "UA", "fr", "k==", false).len(), 11);
        assert!(ws_accept_ok("dGhlIHNhbXBsZSBub25jZQ==", Some("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=")));
        assert!(!ws_accept_ok("dGhlIHNhbXBsZSBub25jZQ==", Some("x")));
    }
}
