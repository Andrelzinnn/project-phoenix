use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use crate::error::{ApiErrorBody, Error, Result};
use crate::rest::CaptchaSolution;

pub const HCAPTCHA_SCRIPT: &str = "https://js.hcaptcha.com/1/api.js?render=explicit&onload=phxLoad&recaptchacompat=off";
const SOLVE_TIMEOUT: Duration = Duration::from_secs(600);
const MAX_BODY: usize = 64 * 1024;
const MAX_HEADERS: usize = 64;
const MAX_CONNS: usize = 16;
pub const MAX_SOLVES: u32 = 3;

static GLOBAL: parking_lot::RwLock<Option<Solver>> = parking_lot::RwLock::new(None);

pub fn set_global(solver: Option<Solver>) {
    *GLOBAL.write() = solver;
}

pub fn global() -> Option<Solver> {
    GLOBAL.read().clone()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Challenge {
    pub service: String,
    pub sitekey: String,
    pub rqdata: Option<String>,
    pub invisible: bool,
}

impl Challenge {
    pub fn from_body(body: &ApiErrorBody) -> Option<Self> {
        let sitekey = body.captcha_sitekey.clone().filter(|s| !s.is_empty())?;
        Some(Self {
            service: body.captcha_service.clone().unwrap_or_else(|| "hcaptcha".into()),
            sitekey,
            rqdata: body.captcha_rqdata.clone().filter(|s| !s.is_empty()),
            invisible: body.should_serve_invisible,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct PageText {
    pub lang: String,
    pub title: String,
    pub subtitle: String,
    pub done: String,
    pub cancel: String,
    pub close: String,
    pub art: String,
    pub css: String,
    pub light: bool,
}

pub type SolveFuture = Pin<Box<dyn Future<Output = Option<CaptchaSolution>> + Send>>;
pub type Solver = Arc<dyn Fn(ApiErrorBody) -> SolveFuture + Send + Sync>;

pub fn solver<F, Fut>(f: F) -> Solver
where
    F: Fn(ApiErrorBody) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Option<CaptchaSolution>> + Send + 'static,
{
    Arc::new(move |body| -> SolveFuture { Box::pin(f(body)) })
}

fn esc_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn js_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into()).replace("</", "<\\/")
}

pub fn page(ch: &Challenge, text: &PageText, nonce: &str, embed: bool) -> String {
    let lang = if text.lang.is_empty() { "en" } else { text.lang.as_str() };
    let rqdata = ch.rqdata.as_deref().map(js_str).unwrap_or_else(|| "null".into());
    let css = text.css.replace(['<', '>', '{', '}'], "");
    let (body_bg, chrome) = if embed {
        (
            "transparent",
            format!(r#"<button id="x" type="button" aria-label="{}"><svg width="24" height="24" viewBox="0 0 24 24"><path fill="currentColor" d="M17.3 18.7a1 1 0 0 0 1.4-1.4L13.42 12l5.3-5.3a1 1 0 0 0-1.42-1.4L12 10.58l-5.3-5.3a1 1 0 0 0-1.4 1.42L10.58 12l-5.3 5.3a1 1 0 1 0 1.42 1.4L12 13.42l5.3 5.3Z"/></svg></button>"#, esc_html(&text.close)),
        )
    } else {
        ("var(--page)", String::new())
    };
    format!(
        r##"<!doctype html><html lang="{lang_attr}"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{title}</title>
<style>:root{{--page:#121214;--scrim:rgba(0,0,0,.7);--surface:#242429;--border:rgba(151,151,159,.12);--strong:#fbfbfb;--subtle:#b5bac1;--muted:#949ba4;--icon:#b5bac1;--icon-hover:rgba(151,151,159,.12);--wash-start:#3442d9;--wash-end:#2c3cb1;{css}}}
html,body{{margin:0;height:100%;background:{body_bg};font-family:"gg sans","Noto Sans",Arial,sans-serif;color:var(--subtle);overflow:hidden}}
main{{position:fixed;inset:0;display:flex;align-items:center;justify-content:center;background:{scrim}}}
.card{{position:relative;width:400px;max-width:calc(100vw - 32px);box-sizing:border-box;padding-top:8px;background:var(--surface);border:1px solid var(--border);border-radius:12px;box-shadow:0 12px 24px rgba(0,0,0,.24);text-align:center;overflow:hidden}}
.head{{position:relative;padding:16px 32px;display:flex;flex-direction:column;align-items:center;gap:8px}}
.wash{{position:absolute;inset:-8px 0 0;background:linear-gradient(90deg,var(--wash-start),var(--wash-end));-webkit-mask:radial-gradient(100% 100% at 50% 100%,transparent 60%,#000);mask:radial-gradient(100% 100% at 50% 100%,transparent 60%,#000)}}
.art{{position:relative;padding:20px 0 16px;width:100%;display:flex;justify-content:center}}
.art img{{height:min(162px,15vh);max-width:288px}}
h1{{position:relative;margin:0;font-size:24px;line-height:32px;font-weight:600;color:var(--strong)}}
p{{position:relative;margin:0;font-size:16px;line-height:20px;color:var(--subtle)}}
#w{{display:flex;justify-content:center;min-height:78px;padding:16px 32px 32px}}
#c{{margin:0 0 24px;background:none;border:0;color:var(--muted);font:inherit;font-size:14px;cursor:pointer}}
#c:hover{{text-decoration:underline}}
#x{{position:absolute;top:8px;right:8px;width:40px;height:40px;border:0;border-radius:8px;background:none;color:var(--icon);display:flex;align-items:center;justify-content:center;cursor:pointer;padding:0}}
#x:hover{{background:var(--icon-hover)}}</style></head>
<body><main id="m"><div class="card" id="k"><div class="head"><div class="wash"></div><div class="art"><img alt="" src="{art}"></div><h1 id="t">{title}</h1><p id="s">{subtitle}</p></div><div id="w"></div>{cancel_btn}{chrome}</div></main>
<script>
const N={nonce},RQ={rqdata},DONE={done},EMBED={embed};
function post(p,b){{return fetch("/"+N+"/"+p,{{method:"POST",headers:{{"content-type":"text/plain"}},body:b||""}})}}
function finish(){{if(EMBED)return;document.getElementById("w").remove();document.getElementById("c").remove();document.getElementById("s").textContent=DONE;setTimeout(()=>window.close(),400)}}
function cancel(){{post("cancel").then(()=>{{if(!EMBED)window.close()}})}}
window.phxLoad=function(){{const id=hcaptcha.render("w",{{sitekey:{sitekey},theme:{theme},hl:{lang},size:{size},callback:t=>post("solved",t).then(finish),"error-callback":()=>{{}},"expired-callback":()=>hcaptcha.reset(id)}});if(RQ)hcaptcha.setData(id,{{rqdata:RQ}});if({invisible})hcaptcha.execute(id)}};
for(const b of document.querySelectorAll("#c,#x"))b.onclick=cancel;
if(EMBED){{document.getElementById("m").addEventListener("mousedown",e=>{{if(e.target.id==="m")cancel()}});document.addEventListener("keydown",e=>{{if(e.key==="Escape")cancel()}})}}
</script><script src="{script}&amp;hl={lang_attr}" async defer></script></body></html>"##,
        lang_attr = esc_html(lang),
        lang = js_str(lang),
        title = esc_html(&text.title),
        subtitle = esc_html(&text.subtitle),
        art = esc_html(&text.art),
        cancel_btn = if embed { String::new() } else { format!(r#"<button id="c" type="button">{}</button>"#, esc_html(&text.cancel)) },
        scrim = if embed { "var(--scrim)" } else { "transparent" },
        theme = js_str(if text.light { "light" } else { "dark" }),
        done = js_str(&text.done),
        nonce = js_str(nonce),
        sitekey = js_str(&ch.sitekey),
        size = js_str(if ch.invisible { "invisible" } else { "normal" }),
        invisible = ch.invisible,
        embed = embed,
        script = HCAPTCHA_SCRIPT.replace('&', "&amp;"),
    )
}

enum Outcome {
    Solved(String),
    Cancelled,
    Continue,
}

struct PageState {
    nonce: String,
    html: String,
    embed_html: String,
}

async fn write_response(stream: &mut TcpStream, status: &str, ctype: &str, body: &str) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\ncontent-type: {ctype}\r\ncontent-length: {}\r\ncache-control: no-store\r\nreferrer-policy: no-referrer\r\nconnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    let _ = stream.shutdown().await;
    Ok(())
}

async fn handle(stream: TcpStream, state: Arc<PageState>) -> std::io::Result<Outcome> {
    let mut reader = BufReader::new(stream);
    let mut request = String::new();
    reader.read_line(&mut request).await?;
    let mut len = 0usize;
    let mut headers = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).await? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        headers += 1;
        if headers > MAX_HEADERS {
            write_response(reader.get_mut(), "431 Request Header Fields Too Large", "text/plain", "").await?;
            return Ok(Outcome::Continue);
        }
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            len = v.trim().parse().unwrap_or(0);
        }
    }
    if len > MAX_BODY {
        write_response(reader.get_mut(), "413 Payload Too Large", "text/plain", "").await?;
        return Ok(Outcome::Continue);
    }
    let mut payload = vec![0; len];
    reader.read_exact(&mut payload).await?;
    let mut parts = request.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    let base = format!("/{}", state.nonce);
    let base_slash = format!("{base}/");
    let solved = format!("{base}/solved");
    let cancel = format!("{base}/cancel");
    let embed = format!("{base}/embed");
    let (status, ctype, body, outcome) = match (method.as_str(), path.as_str()) {
        ("GET", p) if p == base || p == base_slash => ("200 OK", "text/html; charset=utf-8", state.html.as_str(), Outcome::Continue),
        ("GET", p) if p == embed => ("200 OK", "text/html; charset=utf-8", state.embed_html.as_str(), Outcome::Continue),
        ("POST", p) if p == solved => {
            let token = String::from_utf8_lossy(&payload).trim().to_owned();
            if token.is_empty() {
                ("400 Bad Request", "text/plain", "", Outcome::Continue)
            } else {
                ("204 No Content", "text/plain", "", Outcome::Solved(token))
            }
        }
        ("POST", p) if p == cancel => ("204 No Content", "text/plain", "", Outcome::Cancelled),
        _ => ("404 Not Found", "text/plain", "", Outcome::Continue),
    };
    write_response(reader.get_mut(), status, ctype, body).await?;
    Ok(outcome)
}

pub struct LocalPage {
    listener: TcpListener,
    state: Arc<PageState>,
}

impl LocalPage {
    pub async fn bind(ch: &Challenge, text: &PageText) -> Result<Self> {
        if ch.service != "hcaptcha" {
            return Err(Error::Protocol(format!("unsupported captcha service {}", ch.service)));
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| Error::Protocol(format!("captcha listener: {e}")))?;
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let html = page(ch, text, &nonce, false);
        let embed_html = page(ch, text, &nonce, true);
        Ok(Self {
            listener,
            state: Arc::new(PageState { nonce, html, embed_html }),
        })
    }

    pub fn url(&self) -> String {
        let port = self.listener.local_addr().map(|a| a.port()).unwrap_or(0);
        format!("http://127.0.0.1:{port}/{}", self.state.nonce)
    }

    pub fn embed_url(&self) -> String {
        format!("{}/embed", self.url())
    }

    pub async fn wait(self) -> Option<String> {
        let sem = Arc::new(tokio::sync::Semaphore::new(MAX_CONNS));
        let serve = async {
            let mut tasks = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    accepted = self.listener.accept() => {
                        let Ok((stream, _)) = accepted else { return None };
                        let Ok(permit) = sem.clone().try_acquire_owned() else {
                            drop(stream);
                            continue;
                        };
                        let state = self.state.clone();
                        tasks.spawn(async move {
                            let _permit = permit;
                            tokio::time::timeout(Duration::from_secs(10), handle(stream, state)).await
                        });
                    }
                    Some(joined) = tasks.join_next(), if !tasks.is_empty() => {
                        match joined {
                            Ok(Ok(Ok(Outcome::Solved(t)))) => return Some(t),
                            Ok(Ok(Ok(Outcome::Cancelled))) => return None,
                            _ => {}
                        }
                    }
                }
            }
        };
        tokio::time::timeout(SOLVE_TIMEOUT, serve).await.ok().flatten()
    }
}

pub async fn solve(body: &ApiErrorBody, text: &PageText, open: impl FnOnce(&str)) -> Option<CaptchaSolution> {
    let ch = Challenge::from_body(body)?;
    let page = LocalPage::bind(&ch, text).await.ok()?;
    open(&page.url());
    let key = page.wait().await?;
    Some(CaptchaSolution::from_challenge(key, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body() -> ApiErrorBody {
        serde_json::from_str(
            r#"{"captcha_key":["captcha-required"],"captcha_sitekey":"b2b02ab5","captcha_service":"hcaptcha","captcha_rqdata":"rq\"</script>","captcha_rqtoken":"tok","captcha_session_id":"sess"}"#,
        )
        .unwrap()
    }

    #[test]
    fn challenge_reads_the_client_fields() {
        let ch = Challenge::from_body(&body()).unwrap();
        assert_eq!(ch.sitekey, "b2b02ab5");
        assert_eq!(ch.rqdata.as_deref(), Some("rq\"</script>"));
        assert!(!ch.invisible);
        assert!(Challenge::from_body(&ApiErrorBody::default()).is_none());
    }

    #[test]
    fn page_escapes_server_strings() {
        let ch = Challenge::from_body(&body()).unwrap();
        let html = page(&ch, &PageText { lang: "fr".into(), title: "<b>".into(), css: "--surface:red}</style>".into(), ..Default::default() }, "n", false);
        assert!(html.contains("&lt;b&gt;"));
        assert!(!html.contains("rq\"</script>"));
        assert!(html.contains("hcaptcha.setData"));
        assert!(!html.contains("red}</style>"));
        let embed = page(&ch, &PageText { light: true, ..Default::default() }, "n", true);
        assert!(embed.contains(r#"theme:"light""#) && embed.contains(r#"id="x""#) && !embed.contains(r#"id="c""#));
    }

    #[tokio::test]
    async fn local_page_returns_the_solution_and_ignores_strangers() {
        let b = body();
        let ch = Challenge::from_body(&b).unwrap();
        let page = LocalPage::bind(&ch, &PageText::default()).await.unwrap();
        let url = page.url();
        let rest = url.trim_start_matches("http://");
        let (addr, path) = rest.split_once('/').unwrap();
        let addr = addr.to_owned();
        let path = format!("/{path}");
        let waiter = tokio::spawn(page.wait());
        let send = |req: String| {
            let addr = addr.clone();
            async move {
                let mut s = TcpStream::connect(addr).await.unwrap();
                s.write_all(req.as_bytes()).await.unwrap();
                let mut out = String::new();
                s.read_to_string(&mut out).await.unwrap();
                out
            }
        };
        let got = send(format!("GET {path} HTTP/1.1\r\nhost: x\r\n\r\n")).await;
        assert!(got.starts_with("HTTP/1.1 200") && got.contains("b2b02ab5"));
        let got = send(format!("GET {path}/embed HTTP/1.1\r\nhost: x\r\n\r\n")).await;
        assert!(got.starts_with("HTTP/1.1 200") && got.contains("const N=") && got.contains("EMBED=true"));
        assert!(send("POST /wrong/solved HTTP/1.1\r\ncontent-length: 3\r\n\r\nbad".into()).await.starts_with("HTTP/1.1 404"));
        send(format!("POST {path}/solved HTTP/1.1\r\ncontent-length: 7\r\n\r\nP1_abcd")).await;
        let key = waiter.await.unwrap().unwrap();
        let sol = CaptchaSolution::from_challenge(key, &b);
        assert_eq!(
            sol.headers(),
            vec![("x-captcha-key", "P1_abcd".to_owned()), ("x-captcha-rqtoken", "tok".to_owned()), ("x-captcha-session-id", "sess".to_owned())]
        );
    }

    #[tokio::test]
    async fn idle_preconnect_socket_does_not_block_captcha_solve() {
        let b = body();
        let ch = Challenge::from_body(&b).unwrap();
        let page = LocalPage::bind(&ch, &PageText::default()).await.unwrap();
        let url = page.url();
        let rest = url.trim_start_matches("http://");
        let (addr, path) = rest.split_once('/').unwrap();
        let addr = addr.to_owned();
        let path = format!("/{path}");
        let _idle = TcpStream::connect(&addr).await.unwrap();
        let waiter = tokio::spawn(page.wait());

        let mut get_sock = TcpStream::connect(&addr).await.unwrap();
        get_sock.write_all(format!("GET {path} HTTP/1.1\r\nhost: x\r\n\r\n").as_bytes()).await.unwrap();
        let mut out = String::new();
        get_sock.read_to_string(&mut out).await.unwrap();
        assert!(out.starts_with("HTTP/1.1 200"));

        let mut post_sock = TcpStream::connect(&addr).await.unwrap();
        post_sock
            .write_all(format!("POST {path}/solved HTTP/1.1\r\ncontent-length: 7\r\n\r\nP1_fast").as_bytes())
            .await
            .unwrap();
        let key = tokio::time::timeout(Duration::from_secs(2), waiter).await.unwrap().unwrap();
        assert_eq!(key.as_deref(), Some("P1_fast"));
    }
}
