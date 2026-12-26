pub use phoenix_desktop::diagnostics::*;

pub const VERSION: &str = phoenix_desktop::updater::CURRENT_VERSION;
pub const COMMIT: &str = env!("PHOENIX_COMMIT");

pub fn version_line() -> String {
    format!("Discord Phoenix {VERSION} ({COMMIT})")
}

pub fn collect(gpu: Option<Gpu>, prefs: &crate::ui::settings::LocalPrefs) -> Report {
    let display = Display {
        hwaccel: crate::hwaccel::enabled(prefs),
        locale: crate::i18n::locale().to_owned(),
        zoom: prefs.zoom,
        font_px: prefs.font_size.round() as u32,
        density: crate::theme::density().key(),
        theme: format!("{:?}", crate::theme::active()).to_lowercase(),
    };
    phoenix_desktop::diagnostics::collect(version_line(), gpu, display, crate::logging::DEFAULT_FILTER)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collected_report_has_no_account_data() {
        let prefs = crate::ui::settings::LocalPrefs::default();
        let text = collect(None, &prefs).render();
        assert!(text.starts_with("Discord Phoenix "));
        for word in ["token", "email", "@", "user", "guild", "channel"] {
            assert!(!text.to_lowercase().contains(word), "{word} in {text}");
        }
    }

    #[test]
    fn commit_is_baked_in() {
        assert!(!COMMIT.is_empty());
        assert!(version_line().contains(VERSION));
    }
}
