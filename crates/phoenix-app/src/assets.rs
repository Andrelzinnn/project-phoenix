use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

pub const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");
pub use phoenix_desktop::WINDOW_ICON_PNG;

pub use phoenix_ui_kit::icon::Icon;

pub use phoenix_ui_kit::icon_fallback::shortcut_icon;

pub fn fallback_svg(path: &str) -> Option<&'static str> {
    phoenix_ui_kit::icon_fallback::svg(path).or_else(|| crate::ui::chat::icons::svg(path)).or_else(|| crate::ui::voice_panel::svg_asset(path)).or_else(|| crate::ui::inbox::svg_asset(path)).or_else(|| crate::ui::pickers::svg_asset(path)).or_else(|| crate::ui::call_view::svg_asset(path))
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path == "icon.png" {
            return Ok(Some(Cow::Borrowed(APP_ICON_PNG)));
        }
        if path == "nitro-member-gradient.svg" {
            return Ok(Some(Cow::Borrowed(br##"<svg xmlns="http://www.w3.org/2000/svg" width="696" height="461"><defs><linearGradient id="nitro"><stop stop-color="#8645bd"/><stop offset=".52" stop-color="#af3daf"/><stop offset="1" stop-color="#a85d86"/></linearGradient></defs><rect width="696" height="461" rx="16" fill="url(#nitro)"/></svg>"##)));
        }
        if let Some(p) = path.strip_prefix("local/") {
            return Ok(std::fs::read(p).ok().map(Cow::Owned));
        }
        if let Some(svg) = crate::ui::squircle::svg(path) {
            return Ok(Some(Cow::Owned(svg.into_bytes())));
        }
        if let Some(svg) = crate::ui::chat::video_player::icon_svg(path) {
            return Ok(Some(Cow::Owned(svg.into_bytes())));
        }
        if let Some(svg) = crate::ui::status_svg::svg(path) {
            return Ok(Some(Cow::Owned(svg.into_bytes())));
        }
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(crate::icons::init);
        if let Some(b) = crate::icons::lookup(path) {
            return Ok(Some(Cow::Owned(b.to_vec())));
        }
        Ok(fallback_svg(path).map(|s| Cow::Borrowed(s.as_bytes())))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ALL
            .iter()
            .map(|i| i.path())
            .filter(|p| p.starts_with(path))
            .collect())
    }
}

const ALL: &[Icon] = &[
    Icon::Hash, Icon::Speaker, Icon::Megaphone, Icon::Forum, Icon::Stage, Icon::Chevron,
    Icon::Plus, Icon::Mic, Icon::MicOff, Icon::Headphones, Icon::HeadphonesOff, Icon::Gear,
    Icon::Bell, Icon::Pin, Icon::Members, Icon::Search, Icon::Inbox, Icon::Help, Icon::Gift,
    Icon::Gif, Icon::Sticker, Icon::Emoji, Icon::PlusCircle, Icon::Compass, Icon::Download,
    Icon::Close, Icon::Threads, Icon::Friends, Icon::Nitro, Icon::Lock, Icon::Reply, Icon::Forward, Icon::File,
    Icon::Image, Icon::PhoneHangup, Icon::Quests, Icon::Shop, Icon::Envelope, Icon::Clyde,
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_icon_has_svg() {
        for i in ALL {
            assert!(fallback_svg(&i.path()).is_some(), "{i:?}");
        }
    }

    #[test]
    fn every_name_has_fallback() {
        for (name, _) in crate::icons::NAMES {
            assert!(fallback_svg(&crate::icons::path(name)).is_some(), "no fallback for {name}");
        }
        assert!(fallback_svg("icons/send.svg").is_some(), "no fallback for send");
    }

    #[test]
    fn no_extracted_icons_in_repo() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        fn walk(d: &std::path::Path, bad: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.file_name().is_some_and(|n| n == "target" || n == ".git") {
                    continue;
                }
                if p.is_dir() {
                    walk(&p, bad);
                } else if p.extension().is_some_and(|x| x == "svg") {
                    bad.push(p);
                }
            }
        }
        let mut bad = Vec::new();
        walk(root, &mut bad);
        assert!(bad.is_empty(), "SVG files must not be committed (icons are extracted at runtime): {bad:?}");
    }
}
