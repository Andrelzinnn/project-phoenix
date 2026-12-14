use std::{
    collections::HashMap,
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::SystemTime,
};

use futures::{AsyncReadExt, FutureExt, channel::oneshot, future::BoxFuture};
use gpui::http_client::{AsyncBody, HttpClient, Request, Response, Url, http::HeaderValue};

pub const CAP_BYTES: u64 = 300 * 1024 * 1024;
const NEGATIVE_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(120);
const NEGATIVE_CACHE_CAP: usize = 512;

fn is_negative_cacheable(status: u16) -> bool {
    matches!(status, 404 | 410 | 415)
}

pub fn default_dir() -> Option<PathBuf> {
    Some(phoenix_base::paths::cache_dir()?.join("media"))
}

fn key(url: &str) -> String {
    let mut h = std::hash::DefaultHasher::new();
    url.hash(&mut h);
    format!("{:016x}{:04x}", h.finish(), url.len() & 0xffff)
}

struct Store {
    dir: PathBuf,
    cap: u64,
    used: AtomicU64,
    evicting: AtomicBool,
}

impl Store {
    fn path(&self, url: &str) -> PathBuf {
        self.dir.join(key(url))
    }

    fn read(&self, url: &str) -> Option<Vec<u8>> {
        let p = self.path(url);
        let bytes = fs::read(&p).ok()?;
        if let Ok(f) = fs::File::options().write(true).open(&p) {
            let _ = f.set_modified(SystemTime::now());
        }
        Some(bytes)
    }

    fn write(&self, url: &str, bytes: &[u8]) {
        static PART_SEQ: AtomicU64 = AtomicU64::new(0);
        if bytes.is_empty() || bytes.len() as u64 > self.cap / 4 {
            return;
        }
        let p = self.path(url);
        let seq = PART_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = p.with_extension(format!("part.{}.{seq}", std::process::id()));
        if fs::write(&tmp, bytes).is_ok() && fs::rename(&tmp, &p).is_ok() {
            let used = self.used.fetch_add(bytes.len() as u64, Ordering::Relaxed) + bytes.len() as u64;
            if used > self.cap {
                self.evict();
            }
        } else {
            let _ = fs::remove_file(&tmp);
        }
    }

    fn evict(&self) {
        if self.evicting.swap(true, Ordering::AcqRel) {
            return;
        }
        let total = evict_dir(&self.dir, self.cap * 9 / 10);
        self.used.store(total, Ordering::Relaxed);
        self.evicting.store(false, Ordering::Release);
    }
}

fn evict_dir(dir: &Path, target: u64) -> u64 {
    let mut files: Vec<(SystemTime, u64, PathBuf)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            m.is_file().then(|| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort_by_key(|f| f.0);
    for (_, len, p) in files {
        if total <= target {
            break;
        }
        if fs::remove_file(&p).is_ok() {
            total -= len;
        }
    }
    total
}

#[derive(Clone)]
struct CachedResponse {
    status: u16,
    headers: Vec<(String, Vec<u8>)>,
    body: Arc<[u8]>,
}

impl CachedResponse {
    fn into_response(self) -> anyhow::Result<Response<AsyncBody>> {
        let mut b = Response::builder().status(self.status);
        for (k, v) in self.headers {
            b = b.header(k, v);
        }
        Ok(b.body(AsyncBody::from(self.body.to_vec()))?)
    }
}

type InFlightResult = Result<CachedResponse, String>;
type InFlightMap = Mutex<HashMap<String, Vec<oneshot::Sender<InFlightResult>>>>;
type NegativeMap = Mutex<HashMap<String, (std::time::Instant, u16)>>;

struct InFlightGuard {
    in_flight: Arc<InFlightMap>,
    url: String,
    completed: bool,
}

impl InFlightGuard {
    fn finish(mut self, res: &InFlightResult) {
        self.completed = true;
        let waiters = {
            let mut map = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
            map.remove(&self.url).unwrap_or_default()
        };
        for tx in waiters {
            let _ = tx.send(res.clone());
        }
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if !self.completed {
            let mut map = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
            map.remove(&self.url);
        }
    }
}

pub struct CachingHttpClient {
    inner: Arc<dyn HttpClient>,
    store: Option<Arc<Store>>,
    in_flight: Arc<InFlightMap>,
    negative: Arc<NegativeMap>,
}

impl CachingHttpClient {
    pub fn new(inner: Arc<dyn HttpClient>) -> Self {
        Self::with_dir(inner, default_dir(), CAP_BYTES)
    }

    pub fn with_dir(inner: Arc<dyn HttpClient>, dir: Option<PathBuf>, cap: u64) -> Self {
        let store = dir.filter(|d| fs::create_dir_all(d).is_ok()).map(|dir| {
            let s = Arc::new(Store { dir, cap, used: AtomicU64::new(0), evicting: AtomicBool::new(true) });
            let bg = s.clone();
            std::thread::Builder::new()
                .name("media-cache-scan".into())
                .spawn(move || {
                    let total = evict_dir(&bg.dir, bg.cap);
                    bg.used.fetch_add(total, Ordering::Relaxed);
                    bg.evicting.store(false, Ordering::Release);
                })
                .ok();
            s
        });
        Self {
            inner,
            store,
            in_flight: Arc::new(Mutex::new(HashMap::new())),
            negative: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

impl HttpClient for CachingHttpClient {
    fn user_agent(&self) -> Option<&HeaderValue> {
        self.inner.user_agent()
    }

    fn proxy(&self) -> Option<&Url> {
        self.inner.proxy()
    }

    fn send(&self, req: Request<AsyncBody>) -> BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
        let Some(store) = self.store.clone().filter(|_| req.method() == "GET") else {
            return self.inner.send(req);
        };
        let url = req.uri().to_string();
        let t0 = std::time::Instant::now();
        let inner = self.inner.clone();
        let in_flight = self.in_flight.clone();
        let negative = self.negative.clone();
        async move {
            let guard = loop {
                if let Some(mut bytes) = store.read(&url) {
                    super::frame_delay::normalize(&mut bytes);
                    phoenix_base::perf::span("media_disk", t0);
                    return Ok(Response::builder().status(200).body(AsyncBody::from(bytes))?);
                }
                let neg_status = {
                    let mut neg = negative.lock().unwrap_or_else(|e| e.into_inner());
                    match neg.get(&url).copied() {
                        Some((at, status)) if at.elapsed() < NEGATIVE_CACHE_TTL => Some(status),
                        Some(_) => {
                            neg.remove(&url);
                            None
                        }
                        None => None,
                    }
                };
                if let Some(status) = neg_status {
                    phoenix_base::perf::span("media_neg_cache", t0);
                    return Ok(Response::builder().status(status).body(AsyncBody::empty())?);
                }
                let rx = {
                    let mut map = in_flight.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(waiters) = map.get_mut(&url) {
                        let (tx, rx) = oneshot::channel();
                        waiters.push(tx);
                        Some(rx)
                    } else {
                        map.insert(url.clone(), Vec::new());
                        None
                    }
                };
                match rx {
                    Some(rx) => match rx.await {
                        Ok(Ok(cached)) => {
                            phoenix_base::perf::span("media_coalesced", t0);
                            return cached.into_response();
                        }
                        Ok(Err(msg)) => return Err(anyhow::anyhow!(msg)),
                        Err(_) => continue,
                    },
                    None => {
                        break InFlightGuard {
                            in_flight: in_flight.clone(),
                            url: url.clone(),
                            completed: false,
                        };
                    }
                }
            };

            let fetch: anyhow::Result<CachedResponse> = async {
                let resp = inner.send(req).await?;
                phoenix_base::perf::span("media_net", t0);
                let status = resp.status();
                let (parts, mut body) = resp.into_parts();
                let headers: Vec<(String, Vec<u8>)> = parts
                    .headers
                    .iter()
                    .map(|(k, v)| (k.as_str().to_owned(), v.as_bytes().to_vec()))
                    .collect();
                let mut bytes = Vec::new();
                body.read_to_end(&mut bytes).await?;
                if status.is_success() {
                    store.write(&url, &bytes);
                    super::frame_delay::normalize(&mut bytes);
                }
                Ok(CachedResponse {
                    status: status.as_u16(),
                    headers,
                    body: Arc::<[u8]>::from(bytes),
                })
            }
            .await;

            match fetch {
                Ok(cached) => {
                    if is_negative_cacheable(cached.status) {
                        let mut neg = negative.lock().unwrap_or_else(|e| e.into_inner());
                        if neg.len() >= NEGATIVE_CACHE_CAP {
                            neg.retain(|_, (at, _)| at.elapsed() < NEGATIVE_CACHE_TTL);
                            if neg.len() >= NEGATIVE_CACHE_CAP {
                                neg.clear();
                            }
                        }
                        neg.insert(url.clone(), (std::time::Instant::now(), cached.status));
                    }
                    guard.finish(&Ok(cached.clone()));
                    cached.into_response()
                }
                Err(err) => {
                    guard.finish(&Err(err.to_string()));
                    Err(err)
                }
            }
        }
        .boxed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_oldest_first() {
        let dir = std::env::temp_dir().join(format!("phoenix-media-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for (i, name) in ["old", "mid", "new"].iter().enumerate() {
            let p = dir.join(name);
            fs::write(&p, [0u8; 100]).unwrap();
            let t = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1000 + i as u64);
            fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        }
        assert_eq!(evict_dir(&dir, 200), 200);
        assert!(!dir.join("old").exists());
        assert!(dir.join("mid").exists() && dir.join("new").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn keys_are_stable_and_distinct() {
        assert_eq!(key("https://a/x.png"), key("https://a/x.png"));
        assert_ne!(key("https://a/x.png"), key("https://a/y.png"));
    }

    #[test]
    fn coalesces_concurrent_gets_for_same_url() {
        use std::sync::atomic::AtomicUsize;

        struct GateClient {
            calls: AtomicUsize,
            gate: Mutex<Option<oneshot::Receiver<()>>>,
        }

        impl HttpClient for GateClient {
            fn user_agent(&self) -> Option<&HeaderValue> {
                None
            }

            fn proxy(&self) -> Option<&Url> {
                None
            }

            fn send(&self, _req: Request<AsyncBody>) -> BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                let rx = self.gate.lock().unwrap().take();
                async move {
                    if let Some(rx) = rx {
                        let _ = rx.await;
                    }
                    Ok(Response::builder().status(200).body(AsyncBody::from(b"gif-bytes".to_vec()))?)
                }
                .boxed()
            }
        }

        let dir = std::env::temp_dir().join(format!("phoenix-media-coalesce-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (tx, rx) = oneshot::channel();
        let inner = Arc::new(GateClient {
            calls: AtomicUsize::new(0),
            gate: Mutex::new(Some(rx)),
        });
        let client = CachingHttpClient::with_dir(inner.clone(), Some(dir.clone()), CAP_BYTES);
        let url = "https://cdn.example/anim.gif";
        let get = || Request::builder().method("GET").uri(url).body(AsyncBody::empty()).unwrap();

        let results = futures::executor::block_on(async {
            let futs = futures::future::join_all((0..4).map(|_| client.send(get())));
            let release = async move {
                let _ = tx.send(());
            };
            let (res, ()) = futures::future::join(futs, release).await;
            res
        });

        assert_eq!(inner.calls.load(Ordering::SeqCst), 1);
        for res in results {
            let mut resp = res.unwrap();
            assert_eq!(resp.status().as_u16(), 200);
            let mut out = Vec::new();
            futures::executor::block_on(resp.body_mut().read_to_end(&mut out)).unwrap();
            assert_eq!(out, b"gif-bytes");
        }
        assert!(client.store.as_ref().unwrap().read(url).is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn waiter_recovers_if_leader_is_cancelled() {
        use std::sync::atomic::AtomicUsize;

        struct DropFirstClient {
            calls: AtomicUsize,
            block_first: Mutex<Option<oneshot::Receiver<()>>>,
        }

        impl HttpClient for DropFirstClient {
            fn user_agent(&self) -> Option<&HeaderValue> {
                None
            }

            fn proxy(&self) -> Option<&Url> {
                None
            }

            fn send(&self, _req: Request<AsyncBody>) -> BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
                let n = self.calls.fetch_add(1, Ordering::SeqCst);
                let rx = if n == 0 { self.block_first.lock().unwrap().take() } else { None };
                async move {
                    if let Some(rx) = rx {
                        let _ = rx.await;
                    }
                    Ok(Response::builder().status(200).body(AsyncBody::from(b"recovered-gif".to_vec()))?)
                }
                .boxed()
            }
        }

        let dir = std::env::temp_dir().join(format!("phoenix-media-cancel-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (_hold_tx, hold_rx) = oneshot::channel();
        let inner = Arc::new(DropFirstClient {
            calls: AtomicUsize::new(0),
            block_first: Mutex::new(Some(hold_rx)),
        });
        let client = CachingHttpClient::with_dir(inner.clone(), Some(dir.clone()), CAP_BYTES);
        let url = "https://cdn.example/cancel.gif";
        let get = || Request::builder().method("GET").uri(url).body(AsyncBody::empty()).unwrap();

        let mut resp = futures::executor::block_on(async {
            let mut leader = client.send(get());
            let mut waiter = client.send(get());
            assert!(futures::poll!(&mut leader).is_pending());
            assert!(futures::poll!(&mut waiter).is_pending());
            drop(leader);
            waiter.await.unwrap()
        });

        assert_eq!(inner.calls.load(Ordering::SeqCst), 2);
        assert_eq!(resp.status().as_u16(), 200);
        let mut out = Vec::new();
        futures::executor::block_on(resp.body_mut().read_to_end(&mut out)).unwrap();
        assert_eq!(out, b"recovered-gif");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn negative_caches_404_and_415_without_refetching() {
        struct StatusClient {
            calls: Mutex<HashMap<String, usize>>,
        }

        impl HttpClient for StatusClient {
            fn user_agent(&self) -> Option<&HeaderValue> {
                None
            }

            fn proxy(&self) -> Option<&Url> {
                None
            }

            fn send(&self, req: Request<AsyncBody>) -> BoxFuture<'static, anyhow::Result<Response<AsyncBody>>> {
                let uri = req.uri().to_string();
                let mut calls = self.calls.lock().unwrap();
                *calls.entry(uri.clone()).or_default() += 1;
                let status = if uri.ends_with("/415.webp") {
                    415
                } else if uri.ends_with("/404.png") {
                    404
                } else {
                    500
                };
                async move { Ok(Response::builder().status(status).body(AsyncBody::empty())?) }.boxed()
            }
        }

        let dir = std::env::temp_dir().join(format!("phoenix-media-neg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let inner = Arc::new(StatusClient { calls: Mutex::new(HashMap::new()) });
        let client = CachingHttpClient::with_dir(inner.clone(), Some(dir.clone()), CAP_BYTES);
        let get = |url: &str| Request::builder().method("GET").uri(url).body(AsyncBody::empty()).unwrap();

        futures::executor::block_on(async {
            assert_eq!(client.send(get("https://cdn.example/415.webp")).await.unwrap().status().as_u16(), 415);
            assert_eq!(client.send(get("https://cdn.example/415.webp")).await.unwrap().status().as_u16(), 415);
            assert_eq!(client.send(get("https://cdn.example/404.png")).await.unwrap().status().as_u16(), 404);
            assert_eq!(client.send(get("https://cdn.example/404.png")).await.unwrap().status().as_u16(), 404);
            assert_eq!(client.send(get("https://cdn.example/500.png")).await.unwrap().status().as_u16(), 500);
            assert_eq!(client.send(get("https://cdn.example/500.png")).await.unwrap().status().as_u16(), 500);
        });

        let calls = inner.calls.lock().unwrap();
        assert_eq!(calls.get("https://cdn.example/415.webp").copied(), Some(1));
        assert_eq!(calls.get("https://cdn.example/404.png").copied(), Some(1));
        assert_eq!(calls.get("https://cdn.example/500.png").copied(), Some(2));
        let _ = fs::remove_dir_all(&dir);
    }
}
