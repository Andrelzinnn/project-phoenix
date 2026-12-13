use std::sync::Arc;

use gpui::{App, Bounds, Pixels, Size, TitlebarOptions, WindowBounds, WindowDecorations, WindowOptions, point, px, size};

fn window_icon() -> Option<Arc<image::RgbaImage>> {
    image::load_from_memory_with_format(crate::WINDOW_ICON_PNG, image::ImageFormat::Png)
        .ok()
        .map(|i| Arc::new(i.to_rgba8()))
}

const RESTORED_SIZE: Size<Pixels> = Size { width: px(1280.), height: px(720.) };
const MIN_SIZE: Size<Pixels> = Size { width: px(940.), height: px(500.) };

fn main_window_bounds(display: Option<Bounds<Pixels>>) -> WindowBounds {
    let Some(area) = display else {
        return WindowBounds::Maximized(Bounds::new(point(px(0.), px(0.)), RESTORED_SIZE));
    };
    let restored = size(RESTORED_SIZE.width.min(area.size.width), RESTORED_SIZE.height.min(area.size.height));
    let origin = point(
        area.origin.x + (area.size.width - restored.width) * 0.5,
        area.origin.y + (area.size.height - restored.height) * 0.5,
    );
    WindowBounds::Maximized(Bounds::new(origin, restored))
}

pub fn is_wayland_env(wayland_display: Option<&std::ffi::OsStr>, wayland_socket: Option<&std::ffi::OsStr>) -> bool {
    wayland_display.is_some_and(|v| !v.is_empty()) || wayland_socket.is_some_and(|v| !v.is_empty())
}

pub fn is_wayland() -> bool {
    #[cfg(target_os = "linux")]
    {
        is_wayland_env(
            std::env::var_os("WAYLAND_DISPLAY").as_deref(),
            std::env::var_os("WAYLAND_SOCKET").as_deref(),
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

pub fn window_options(cx: &App) -> WindowOptions {
    let display = cx.primary_display();
    WindowOptions {
        window_bounds: Some(crate::local_update::restored_bounds().unwrap_or_else(|| main_window_bounds(display.as_ref().map(|d| d.visible_bounds())))),
        display_id: display.map(|d| d.id()),
        titlebar: Some(TitlebarOptions {
            title: Some("Discord Phoenix".into()),
            appears_transparent: true,
            ..Default::default()
        }),
        window_decorations: Some(WindowDecorations::Client),
        app_id: Some(phoenix_base::APP_ID.into()),
        icon: window_icon(),
        window_min_size: Some(MIN_SIZE),
        inactive_frame_interval: None,
        ..Default::default()
    }
}

#[cfg(test)]
mod window_tests {
    use super::*;

    #[test]
    fn main_window_opens_maximized_centered_on_primary() {
        let area = Bounds::new(point(px(1920.), px(0.)), size(px(2560.), px(1400.)));
        let WindowBounds::Maximized(b) = main_window_bounds(Some(area)) else { panic!("not maximized") };
        assert_eq!(b.size, RESTORED_SIZE);
        assert_eq!(b.origin, point(px(1920. + 640.), px(340.)));
    }

    #[test]
    fn restored_size_fits_small_displays() {
        let area = Bounds::new(point(px(0.), px(0.)), size(px(1024.), px(600.)));
        let WindowBounds::Maximized(b) = main_window_bounds(Some(area)) else { panic!("not maximized") };
        assert_eq!(b.size, size(px(1024.), px(600.)));
        assert_eq!(b.origin, point(px(0.), px(0.)));
    }

    #[test]
    fn maximized_without_display() {
        assert!(matches!(main_window_bounds(None), WindowBounds::Maximized(_)));
    }

    #[test]
    fn wayland_detection_checks_display_and_socket_vars() {
        use std::ffi::OsStr;
        assert!(!is_wayland_env(None, None));
        assert!(!is_wayland_env(Some(OsStr::new("")), Some(OsStr::new(""))));
        assert!(is_wayland_env(Some(OsStr::new("wayland-1")), None));
        assert!(is_wayland_env(None, Some(OsStr::new("3"))));
    }
}
