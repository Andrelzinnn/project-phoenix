use gpui::Window;
use wry::dpi::{LogicalPosition, LogicalSize};

pub struct View(wry::WebView);

fn bounds(window: &Window) -> wry::Rect {
    let vp = window.viewport_size();
    wry::Rect { position: LogicalPosition::new(0.0, 0.0).into(), size: LogicalSize::new(f64::from(f32::from(vp.width)), f64::from(f32::from(vp.height))).into() }
}

impl View {
    pub fn open(window: &Window, url: &str) -> Option<Self> {
        let allowed = url.to_owned();
        let view = wry::WebViewBuilder::new()
            .with_url(url)
            .with_transparent(true)
            .with_focused(true)
            .with_bounds(bounds(window))
            .with_navigation_handler(move |target| crate::allow_navigation(&allowed, &target))
            .build_as_child(window);
        match view {
            Ok(v) => Some(Self(v)),
            Err(e) => {
                tracing::warn!("captcha: embedded webview unavailable: {e}");
                None
            }
        }
    }

    pub fn fit(&self, window: &Window) {
        let _ = self.0.set_bounds(bounds(window));
    }
}
