use std::{future::Future, sync::OnceLock, time::Duration};

pub fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(16)
            .thread_keep_alive(Duration::from_secs(15))
            .thread_name("phoenix-net")
            .enable_all()
            .build()
            .expect("tokio runtime")
    })
}

pub fn handle() -> tokio::runtime::Handle {
    runtime().handle().clone()
}

pub fn block_on<F: Future>(f: F) -> F::Output {
    runtime().block_on(f)
}

pub fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .pool_max_idle_per_host(4)
            .pool_idle_timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

pub async fn fetch(url: &str, timeout: Option<Duration>, user_agent: Option<&str>) -> Option<Vec<u8>> {
    let mut req = client().get(url);
    if let Some(t) = timeout {
        req = req.timeout(t);
    }
    if let Some(ua) = user_agent {
        req = req.header(reqwest::header::USER_AGENT, ua);
    }
    let r = req.send().await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    Some(r.bytes().await.ok()?.to_vec())
}

pub fn get(url: &str, timeout: Option<Duration>) -> Option<Vec<u8>> {
    block_on(fetch(url, timeout, None))
}
