use std::{sync::Arc, time::Duration};

use futures::{AsyncReadExt, FutureExt, future::BoxFuture};
use gpui::http_client::{self, AsyncBody, HttpClient, Request, Response, Url, http::HeaderValue};

const MAX_CONCURRENT_CDN_REQUESTS: usize = 24;
const CDN_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

const ALLOWED_HOSTS: &[&str] = &[
    "cdn.discordapp.com",
    "media.discordapp.net",
    "images-ext-1.discordapp.net",
    "images-ext-2.discordapp.net",
    "cdn.jsdelivr.net",
    "static.klipy.com",
    "media.tenor.com",
    "media1.tenor.com",
    "c.tenor.com",
    "media.giphy.com",
    "i.scdn.co",
];

pub fn host_allowed(url: &str) -> bool {
    Url::parse(url).ok().is_some_and(|u| {
        u.scheme() == "https"
            && u.host_str().is_some_and(|h| {
                ALLOWED_HOSTS.contains(&h)
                    || (h == "discord.com" && u.path().starts_with("/assets/"))
            })
    })
}

pub struct CdnHttpClient {
    client: reqwest::Client,
    rt: tokio::runtime::Handle,
    user_agent: HeaderValue,
    semaphore: Arc<tokio::sync::Semaphore>,
}

impl CdnHttpClient {
    pub fn new(rt: tokio::runtime::Handle, user_agent: &str) -> Self {
        let client = reqwest::Client::builder()
            .user_agent(user_agent)
            .use_rustls_tls()
            .pool_max_idle_per_host(4)
            .pool_idle_timeout(CDN_POOL_IDLE_TIMEOUT)
            .build()
            .expect("reqwest client");
        Self {
            client,
            rt,
            user_agent: HeaderValue::from_str(user_agent).unwrap_or(HeaderValue::from_static("discord-phoenix")),
            semaphore: Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_CDN_REQUESTS)),
        }
    }
}

fn unexpected_media_response(url: &str, content_type: &str) -> bool {
    let ct = content_type.trim().to_ascii_lowercase();
    if ct.starts_with("text/html") || ct.starts_with("image/avif") {
        return true;
    }
    if ct.starts_with("video/") {
        let path = url.split(['?', '#']).next().unwrap_or(url);
        let is_video_ext = path
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("mp4") || ext.eq_ignore_ascii_case("webm") || ext.eq_ignore_ascii_case("mov"));
        return !is_video_ext;
    }
    false
}

impl HttpClient for CdnHttpClient {
    fn user_agent(&self) -> Option<&HeaderValue> {
        Some(&self.user_agent)
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(&self, req: Request<AsyncBody>) -> BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
        let url = req.uri().to_string();
        if !host_allowed(&url) {
            return async move { Err(anyhow::anyhow!("blocked non-Discord media host")) }.boxed();
        }
        let (parts, mut body) = req.into_parts();
        let client = self.client.clone();
        let rt = self.rt.clone();
        let semaphore = self.semaphore.clone();
        async move {
            let mut bytes = Vec::new();
            body.read_to_end(&mut bytes).await?;
            let method = reqwest::Method::from_bytes(parts.method.as_str().as_bytes())?;
            let permit = semaphore
                .acquire_owned()
                .await
                .map_err(|_| anyhow::anyhow!("cdn http semaphore closed"))?;
            let task = rt.spawn(async move {
                let _permit = permit;
                let mut rb = client.request(method, &url);
                for (k, v) in parts.headers.iter() {
                    rb = rb.header(k.as_str(), v.as_bytes());
                }
                if !bytes.is_empty() {
                    rb = rb.body(bytes);
                }
                let resp = rb.send().await?;
                let status = resp.status().as_u16();
                let headers: Vec<(String, Vec<u8>)> =
                    resp.headers().iter().map(|(k, v)| (k.as_str().to_owned(), v.as_bytes().to_vec())).collect();
                if (200..300).contains(&status)
                    && let Some((_, ct)) = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                    && let Ok(ct) = std::str::from_utf8(ct)
                    && unexpected_media_response(&url, ct)
                {
                    tracing::warn!(url = %url, content_type = %ct, "non-decodable media response");
                }
                let body = resp.bytes().await?;
                Ok::<_, reqwest::Error>((status, headers, body))
            });
            let (status, headers, body) = task.await??;
            let mut b = http_client::http::Response::builder().status(status);
            for (k, v) in headers {
                b = b.header(k, v);
            }
            Ok(b.body(AsyncBody::from(body.to_vec()))?)
        }
        .boxed()
    }
}

#[cfg(test)]
mod tests {
    use super::{host_allowed, unexpected_media_response};

    #[test]
    fn only_discord_media_hosts() {
        assert!(host_allowed("https://cdn.discordapp.com/avatars/1/a.png?size=128"));
        assert!(host_allowed("https://media.discordapp.net/attachments/1/2/x.png?width=10&height=10"));
        assert!(!host_allowed("http://cdn.discordapp.com/x.png"));
        assert!(!host_allowed("https://evil.example/x.png"));
        assert!(host_allowed("https://static.klipy.com/ii/abc/80/03/X.gif"));
        assert!(host_allowed("https://media1.tenor.com/m/abc/cat.gif"));
        assert!(host_allowed("https://c.tenor.com/abc/cat.gif"));
        assert!(!host_allowed("https://cdn.discordapp.com.evil.example/x.png"));
        assert!(host_allowed("https://i.scdn.co/image/ab67616d0000b2739e1cfc756886ac782e363d79"));
    }

    #[test]
    fn unexpected_media_response_ignores_actual_video_urls_and_flags_mismatches() {
        assert!(!unexpected_media_response(
            "https://images-ext-1.discordapp.net/external/3L7W/https/static.klipy.com/ii/x/xp6pzy8YBBBOsJ.mp4",
            "video/mp4",
        ));
        assert!(!unexpected_media_response("https://cdn.example.com/clip.webm?v=1", "video/webm"));
        assert!(!unexpected_media_response("https://cdn.example.com/clip.MOV#t=0", "video/quicktime"));
        assert!(unexpected_media_response("https://example.com/image.gif", "video/mp4"));
        assert!(unexpected_media_response("https://example.com/asset", "video/mp4"));
        assert!(unexpected_media_response("https://example.com/cat.gif", "text/html; charset=utf-8"));
        assert!(unexpected_media_response("https://example.com/cat.png", "image/avif"));
        assert!(!unexpected_media_response("https://example.com/cat.gif", "image/gif"));
        assert!(!unexpected_media_response("https://example.com/cat.webp", "image/webp"));
    }
}
