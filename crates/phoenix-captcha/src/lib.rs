use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use gpui::{AnyElement, Context, FontWeight, IntoElement, ParentElement, SharedString, Styled, Window, div, prelude::*};
use parking_lot::Mutex;
use phoenix_api::captcha::{self, Challenge, LocalPage, PageText, Solver};
use phoenix_api::rest::CaptchaSolution;
use phoenix_i18n::t;
use phoenix_theme::{c, generated::idx, icons, tok, z};
use phoenix_ui_kit::modal::{Action, frame};

#[cfg(all(feature = "webview", any(target_os = "windows", target_os = "macos")))]
mod web;

pub const ART: &str = "https://discord.com/assets/a1c385fb82c39bab.svg";
pub const WIDTH: f32 = 400.;
pub const PAD: f32 = 32.;
pub const ART_W: f32 = 288.;
pub const ART_MAX_VH: f32 = 0.15;
pub const WIDGET: (f32, f32) = (304., 78.);

pub trait CaptchaHost: Sized + 'static {
    fn open_captcha_page(&mut self, url: &str, cx: &mut Context<Self>) {
        cx.open_url(url);
    }
}

enum Msg {
    Show(Prompt),
    Dismiss(u64),
}

struct Prompt {
    id: u64,
    url: String,
    embed: String,
    cancel: Option<oneshot::Sender<()>>,
}

struct Shown {
    prompt: Prompt,
    opened: bool,
    #[cfg(all(feature = "webview", any(target_os = "windows", target_os = "macos")))]
    view: Option<web::View>,
}

static TX: Mutex<Option<mpsc::UnboundedSender<Msg>>> = Mutex::new(None);
static PAGE: Mutex<(String, bool)> = Mutex::new((String::new(), false));
static NEXT: AtomicU64 = AtomicU64::new(1);
static SOLVE_GATE: std::sync::LazyLock<tokio::sync::Mutex<()>> = std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

thread_local! {
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

pub fn install<H: CaptchaHost>(cx: &mut Context<H>) {
    if cx.is_test() && std::env::var_os(phoenix_api::rest::guard::AUTOMATION_ENV).is_none() {
        return;
    }
    let (tx, mut rx) = mpsc::unbounded();
    *TX.lock() = Some(tx);
    refresh_page_style();
    captcha::set_global(Some(solver()));
    cx.spawn(async move |this, cx| {
        while let Some(msg) = rx.next().await {
            SHOWN.with(|s| {
                let mut s = s.borrow_mut();
                match msg {
                    Msg::Show(prompt) => {
                        *s = Some(Shown {
                            prompt,
                            opened: false,
                            #[cfg(all(feature = "webview", any(target_os = "windows", target_os = "macos")))]
                            view: None,
                        })
                    }
                    Msg::Dismiss(id) => {
                        if s.as_ref().is_some_and(|x| x.prompt.id == id) {
                            *s = None;
                        }
                    }
                }
            });
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        }
    })
    .detach();
}

pub fn preview() {
    SHOWN.with(|s| {
        *s.borrow_mut() = Some(Shown {
            prompt: Prompt { id: 0, url: String::new(), embed: String::new(), cancel: None },
            opened: true,
            #[cfg(all(feature = "webview", any(target_os = "windows", target_os = "macos")))]
            view: None,
        })
    });
}

pub fn is_open() -> bool {
    SHOWN.with(|s| s.borrow().is_some())
}

fn present(url: String, embed: String) -> Option<(u64, oneshot::Receiver<()>)> {
    let (cancel, rx) = oneshot::channel();
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let tx = TX.lock();
    tx.as_ref()?.unbounded_send(Msg::Show(Prompt { id, url, embed, cancel: Some(cancel) })).ok()?;
    Some((id, rx))
}

fn dismiss(id: u64) {
    if let Some(tx) = TX.lock().as_ref() {
        let _ = tx.unbounded_send(Msg::Dismiss(id));
    }
}

pub fn cancel() {
    SHOWN.with(|s| {
        if let Some(mut st) = s.borrow_mut().take()
            && let Some(tx) = st.prompt.cancel.take()
        {
            let _ = tx.send(());
        }
    });
}

fn open_external(url: &str) {
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(url).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(e) = r {
        tracing::warn!("captcha: could not open the browser: {e}");
    }
}

fn css_color(h: gpui::Hsla) -> String {
    let r = gpui::Rgba::from(h);
    format!("rgba({},{},{},{:.3})", (r.r * 255.).round(), (r.g * 255.).round(), (r.b * 255.).round(), r.a)
}

pub fn page_css() -> String {
    [
        ("scrim", idx::BACKGROUND_SCRIM),
        ("surface", idx::BACKGROUND_SURFACE_HIGH),
        ("border", idx::BORDER_SUBTLE),
        ("strong", idx::TEXT_STRONG),
        ("subtle", idx::TEXT_SUBTLE),
        ("icon", idx::CONTROL_ICON_ONLY_ICON_DEFAULT),
        ("icon-hover", idx::CONTROL_ICON_ONLY_BACKGROUND_HOVER),
        ("wash-start", idx::EXPRESSIVE_GRADIENT_BLUE_START),
        ("wash-end", idx::EXPRESSIVE_GRADIENT_BLUE_END),
    ]
    .iter()
    .map(|(k, i)| format!("--{k}:{};", css_color(c(tok(*i)))))
    .collect()
}

fn refresh_page_style() {
    *PAGE.lock() = (page_css(), phoenix_theme::is_light());
}

pub fn page_text() -> PageText {
    let (css, light) = PAGE.lock().clone();
    PageText {
        lang: phoenix_i18n::locale().split(['-', '_']).next().unwrap_or("en").to_owned(),
        title: t!("captcha.modal_title").to_string(),
        subtitle: t!("captcha.modal_subtitle").to_string(),
        done: t!("captcha.done").to_string(),
        cancel: t!("common.cancel").to_string(),
        close: t!("common.close").to_string(),
        art: ART.to_owned(),
        css,
        light,
    }
}

#[cfg_attr(not(all(feature = "webview", any(target_os = "windows", target_os = "macos"))), allow(dead_code))]
pub(crate) fn allow_navigation(embed_url: &str, target: &str) -> bool {
    if target == embed_url || target == "about:blank" {
        return true;
    }
    let Some(rest) = target.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    matches!(
        host,
        "newassets.hcaptcha.com"
            | "assets.hcaptcha.com"
            | "js.hcaptcha.com"
            | "api.hcaptcha.com"
            | "api2.hcaptcha.com"
            | "imgs.hcaptcha.com"
            | "imgs2.hcaptcha.com"
            | "imgs3.hcaptcha.com"
    )
}

pub fn solver() -> Solver {
    captcha::solver(|body| async move {
        let ch = Challenge::from_body(&body)?;
        let _gate = SOLVE_GATE.lock().await;
        let page = match LocalPage::bind(&ch, &page_text()).await {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(service = %ch.service, "captcha: local solver unavailable: {e}");
                return None;
            }
        };
        let key = match present(page.url(), page.embed_url()) {
            Some((id, cancelled)) => {
                let key = tokio::select! {
                    key = page.wait() => key,
                    _ = cancelled => None,
                };
                dismiss(id);
                key
            }
            None => {
                open_external(&page.url());
                page.wait().await
            }
        };
        Some(CaptchaSolution::from_challenge(key?, &body))
    })
}

fn close_action() -> Action {
    Rc::new(|w, _| {
        cancel();
        w.refresh();
    })
}

pub fn art_height(viewport_h: f32) -> f32 {
    (ART_W * 9. / 16.).min(viewport_h * ART_MAX_VH)
}

fn widget<H: CaptchaHost>(url: String, cx: &mut Context<H>) -> AnyElement {
    let e = cx.entity();
    div()
        .id("captcha-widget")
        .w(z(WIDGET.0))
        .h(z(WIDGET.1))
        .flex_none()
        .flex()
        .items_center()
        .gap(z(12.))
        .px(z(16.))
        .rounded(z(4.))
        .bg(gpui::rgb(0xfafafa))
        .border_1()
        .border_color(gpui::rgb(0xe0e0e0))
        .cursor_pointer()
        .on_click(move |_, _, cx| e.update(cx, |h, cx| h.open_captcha_page(&url, cx)))
        .child(div().size(z(28.)).flex_none().rounded(z(4.)).bg(gpui::white()).border_1().border_color(gpui::rgb(0x707070)))
        .child(div().flex_1().text_size(z(14.)).line_height(z(18.)).text_color(gpui::rgb(0x333333)).child(t!("captcha.checkbox")))
        .into_any_element()
}

pub fn modal<H: CaptchaHost>(viewport_h: f32, body: AnyElement, close: Action) -> AnyElement {
    let close_x = close.clone();
    let art_h = art_height(viewport_h);
    let graphic = div()
        .w_full()
        .flex()
        .justify_center()
        .pt(z(20.))
        .pb(z(16.))
        .child(div().w_full().max_w(z(ART_W)).h(z(art_h)).flex_none().flex().justify_center().child(
            gpui::img(SharedString::from(ART)).h_full().object_fit(gpui::ObjectFit::Contain),
        ));
    let header = div()
        .relative()
        .px(z(PAD))
        .pt(z(16.))
        .pb(z(16.))
        .flex()
        .flex_col()
        .items_center()
        .gap(z(8.))
        .child(graphic)
        .child(
            div()
                .w_full()
                .text_center()
                .text_size(z(24.))
                .line_height(z(32.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c(tok(idx::TEXT_STRONG)))
                .child(t!("captcha.modal_title")),
        )
        .child(
            div()
                .w_full()
                .text_center()
                .text_size(z(16.))
                .line_height(z(20.))
                .text_color(c(tok(idx::TEXT_SUBTLE)))
                .child(t!("captcha.modal_subtitle")),
        );
    let card = div()
        .id("captcha-modal")
        .relative()
        .w(z(WIDTH))
        .max_w_full()
        .rounded(z(12.))
        .overflow_hidden()
        .bg(c(tok(idx::BACKGROUND_SURFACE_HIGH)))
        .border_1()
        .border_color(c(tok(idx::BORDER_SUBTLE)))
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., 0.24),
            offset: gpui::point(z(0.), z(12.)),
            blur_radius: z(24.),
            spread_radius: z(0.),
            inset: false,
        }])
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .relative()
                .pt(z(8.))
                .child(phoenix_ui_kit::header_wash::wash(c(tok(idx::EXPRESSIVE_GRADIENT_BLUE_START)), c(tok(idx::EXPRESSIVE_GRADIENT_BLUE_END))))
                .child(header),
        )
        .child(div().px(z(PAD)).pt(z(16.)).pb(z(PAD)).flex().justify_center().child(body))
        .child(
            div()
                .id("captcha-close")
                .absolute()
                .top(z(8.))
                .right(z(8.))
                .size(z(40.))
                .rounded(z(8.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.bg(c(tok(idx::CONTROL_ICON_ONLY_BACKGROUND_HOVER))))
                .on_click(move |_, w, cx| close_x(w, cx))
                .child(gpui::svg().path(icons::path("close")).size(z(24.)).text_color(c(tok(idx::CONTROL_ICON_ONLY_ICON_DEFAULT)))),
        );
    frame("captcha-backdrop", close, card)
}

pub fn render<H: CaptchaHost>(window: &mut Window, cx: &mut Context<H>) -> Option<AnyElement> {
    let (url, first) = SHOWN.with(|s| {
        let mut s = s.borrow_mut();
        let st = s.as_mut()?;
        let first = !st.opened;
        st.opened = true;
        #[cfg(all(feature = "webview", any(target_os = "windows", target_os = "macos")))]
        {
            if first {
                st.view = web::View::open(window, &st.prompt.embed);
            }
            if let Some(v) = &st.view {
                v.fit(window);
                return Some((None, false));
            }
        }
        let _ = &st.prompt.embed;
        Some((Some(st.prompt.url.clone()), first))
    })?;
    refresh_page_style();
    let url = url?;
    if first {
        let e = cx.entity();
        let u = url.clone();
        window.defer(cx, move |_, cx| e.update(cx, |h, cx| h.open_captcha_page(&u, cx)));
    }
    let vh = f32::from(window.viewport_size().height) / phoenix_theme::zoom();
    Some(modal::<H>(vh, widget(url, cx), close_action()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn art_is_capped_at_fifteen_percent_of_the_window() {
        assert_eq!(art_height(2000.), 162.);
        assert!((art_height(695.) - 104.25).abs() < 0.01);
    }

    #[test]
    fn page_css_exposes_every_variable_the_embed_page_reads() {
        let css = page_css();
        for v in ["--scrim:", "--surface:", "--border:", "--strong:", "--subtle:", "--icon:", "--icon-hover:", "--wash-start:", "--wash-end:"] {
            assert!(css.contains(v), "{v}");
        }
    }

    #[test]
    fn navigation_guard_keeps_webview_on_embed_and_hcaptcha_widgets() {
        let embed = "http://127.0.0.1:43210/abc/embed";
        assert!(allow_navigation(embed, embed));
        assert!(allow_navigation(embed, "about:blank"));
        assert!(allow_navigation(embed, "https://newassets.hcaptcha.com/captcha/v1/123/static/hcaptcha.html"));
        assert!(!allow_navigation(embed, "https://www.hcaptcha.com/privacy"));
        assert!(!allow_navigation(embed, "https://discord.com/terms"));
        assert!(!allow_navigation(embed, "http://127.0.0.1:9999/other"));
        assert!(!allow_navigation(embed, "javascript:alert(1)"));
    }
}
