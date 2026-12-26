use gpui::{AnyElement, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px, svg};
use phoenix_backend::types::voice::{PING_FAIR_MAX_MS, PING_GOOD_MAX_MS, PING_HISTORY, Quality, VoiceUi};
use phoenix_i18n::t;
use phoenix_theme::{Palette, c, generated::idx, tok, z};

use crate::panel::{SHIELD, asset_icon, connection_icon, dash};

fn tk(i: usize) -> Hsla {
    c(tok(i))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Connection,
    Privacy,
}

pub fn large_ping(q: Quality, bg: Hsla) -> impl IntoElement {
    let (name, fg) = connection_icon(q);
    div()
        .size(z(32.))
        .flex_none()
        .rounded(z(8.))
        .bg(bg)
        .border_1()
        .border_color(c(Palette::BORDER_MUTED))
        .flex()
        .items_center()
        .justify_center()
        .child(svg().path(phoenix_theme::icons::path(name)).size(z(18.)).flex_none().text_color(tk(fg)))
}

pub fn speaking_ring(avatar: AnyElement, size: f32, speaking: bool) -> AnyElement {
    speaking_ring_alpha(avatar, size, if speaking { 1. } else { 0. }, false)
}

pub fn speaking_ring_alpha(avatar: AnyElement, size: f32, alpha: f32, soundboard: bool) -> AnyElement {
    let color = tk(if soundboard { idx::BRAND_500 } else { idx::STATUS_SPEAKING });
    div()
        .size(px(size))
        .flex_none()
        .relative()
        .child(avatar)
        .when(alpha > 0.001, |d| {
            d.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_full()
                    .opacity(alpha)
                    .border(z(2.))
                    .border_color(color)
                    .child(div().size_full().rounded_full().border(z(1.)).border_color(tk(idx::BACKGROUND_BASE_LOWER))),
            )
        })
        .into_any_element()
}

pub fn self_speaking_overlay(inset: f32, soundboard: bool) -> AnyElement {
    let color = tk(if soundboard { idx::BRAND_500 } else { idx::STATUS_SPEAKING });
    div()
        .absolute()
        .inset_0()
        .rounded_full()
        .border(z(inset))
        .border_color(color)
        .child(div().size_full().rounded_full().border(z(1.)).border_color(tk(idx::BACKGROUND_BASE_LOWER)))
        .into_any_element()
}

pub fn server_tag(tag: &(SharedString, Option<SharedString>), size: f32) -> AnyElement {
    div()
        .flex_shrink(1.)
        .min_w_0()
        .overflow_hidden()
        .ml(z(4.))
        .h(z(16.))
        .px(z(4.))
        .rounded(z(4.))
        .bg(tk(idx::BACKGROUND_MOD_STRONG))
        .flex()
        .items_center()
        .gap(z(2.))
        .when_some(tag.1.clone(), |d, url| d.child(gpui::img(url).size(z(size)).flex_none()))
        .child(
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_size(z(12.))
                .line_height(z(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c(Palette::TEXT_NORMAL))
                .child(tag.0.clone()),
        )
        .into_any_element()
}

pub fn ping_graph(history: &[u32]) -> impl IntoElement {
    let n = PING_HISTORY;
    let max = history.iter().copied().max().unwrap_or(0).max(100) as f32;
    let off = n - history.len().min(n);
    div()
        .h(z(80.))
        .p(z(8.))
        .rounded(z(4.))
        .bg(c(Palette::BG_TERTIARY))
        .flex()
        .items_end()
        .gap(z(2.))
        .children((0..n).map(|i| {
            let p = i.checked_sub(off).and_then(|j| history.get(j)).copied();
            let col = match p {
                Some(p) if p < PING_GOOD_MAX_MS => Palette::GREEN,
                Some(p) if p < PING_FAIR_MAX_MS => Palette::YELLOW,
                Some(_) => Palette::RED,
                None => Palette::BG_MOD_HOVER,
            };
            let h = p.map(|p| (p as f32 / max * 64.).max(2.)).unwrap_or(2.);
            div().flex_1().h(px(h)).rounded(z(1.)).bg(c(col))
        }))
}

pub fn stat(label: SharedString, value: String) -> impl IntoElement {
    div()
        .flex()
        .justify_between()
        .gap(z(8.))
        .text_size(z(14.))
        .line_height(z(20.))
        .child(div().flex_none().text_color(c(Palette::TEXT_MUTED)).child(label))
        .child(div().min_w_0().text_ellipsis().font_weight(FontWeight::SEMIBOLD).text_color(c(Palette::TEXT_NORMAL)).child(value))
}

pub fn privacy_body(v: &VoiceUi, mono: &'static str) -> AnyElement {
    let groups: Vec<String> = v.privacy_code.as_deref().map(|c| c.split(' ').map(str::to_string).collect()).unwrap_or_default();
    div()
        .flex()
        .flex_col()
        .gap(z(12.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(z(8.))
                .child(asset_icon(SHIELD, 20., c(if v.e2ee { Palette::GREEN } else { Palette::TEXT_MUTED })))
                .child(
                    div()
                        .text_size(z(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(Palette::TEXT_HEADER))
                        .child(if v.e2ee { t!("voice.e2ee") } else { t!("voice.not_e2ee") }),
                ),
        )
        .child(div().text_size(z(14.)).line_height(z(18.)).text_color(c(Palette::TEXT_MUTED)).child(if v.e2ee {
            t!("voice.e2ee_note")
        } else {
            t!("voice.transport_only")
        }))
        .when(!groups.is_empty(), |d| {
            d.child(div().text_size(z(12.)).font_weight(FontWeight::BOLD).text_color(c(Palette::TEXT_MUTED)).child(t!("voice.privacy_code")))
                .child(div().flex().flex_wrap().gap(z(8.)).children(groups.into_iter().map(|g| {
                    div()
                        .px(z(8.))
                        .py(z(4.))
                        .rounded(z(4.))
                        .bg(c(Palette::BG_TERTIARY))
                        .font_family(mono)
                        .text_size(z(16.))
                        .text_color(c(Palette::TEXT_NORMAL))
                        .child(g)
                })))
                .child(
                    div()
                        .text_size(z(12.))
                        .text_color(c(Palette::TEXT_MUTED))
                        .child(t!("voice.code_changes")),
                )
        })
        .into_any_element()
}

pub fn audio_diag_rows(d: &phoenix_voice::audio::AudioDiagnostics) -> Vec<(SharedString, String)> {
    let chain = if d.chain.is_empty() { "—".to_owned() } else { d.chain.clone() };
    let mut rows = vec![(t!("voice.audio_processing"), chain)];
    if d.avg_block_us > 0.0 {
        rows.push((t!("voice.dsp_load"), format!("{:.1}% ({:.0} µs)", d.load_pct, d.avg_block_us)));
    }
    if let Some(erle) = d.erle_db {
        rows.push((t!("voice.echo_erle"), format!("{erle:.1} dB")));
    }
    rows
}

pub fn connection_body(v: &VoiceUi) -> AnyElement {
    let history: Vec<u32> = v.ping_history.iter().copied().collect();
    let diag = phoenix_voice_session::call::audio_diagnostics();
    div()
        .flex()
        .flex_col()
        .gap(z(8.))
        .child(ping_graph(&history))
        .child(stat(t!("voice.avg_ping"), dash(v.average_ping().map(|p| format!("{p} ms")))))
        .child(stat(t!("voice.last_ping"), dash(v.ping_ms.map(|p| format!("{p} ms")))))
        .child(stat(t!("voice.out_loss"), dash(v.stats.outbound_loss_pct.map(|l| format!("{l:.1}%")))))
        .child(stat(t!("voice.in_loss"), format!("{:.1}%", v.inbound_loss_pct())))
        .child(stat(t!("voice.packets"), format!("{} / {}", v.stats.packets_sent, v.stats.packets_received)))
        .child(div().h(z(1.)).my(z(4.)).bg(c(Palette::DIVIDER)))
        .child(stat(t!("voice.server"), dash(v.endpoint.clone())))
        .child(stat(t!("voice.encryption"), dash(v.mode.clone())))
        .children(audio_diag_rows(&diag).into_iter().map(|(label, value)| stat(label, value)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_diag_rows_format_idle_and_active_stats() {
        let idle = phoenix_voice::audio::AudioDiagnostics::default();
        let rows = audio_diag_rows(&idle);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1, "—");

        let active = phoenix_voice::audio::AudioDiagnostics {
            chain: "aec3+rnnoise+agc2".into(),
            avg_block_us: 420.0,
            load_pct: 4.2,
            latency_ms: 10.0,
            erle_db: Some(18.5),
        };
        let rows = audio_diag_rows(&active);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].1, "aec3+rnnoise+agc2");
        assert_eq!(rows[1].1, "4.2% (420 µs)");
        assert_eq!(rows[2].1, "18.5 dB");
    }
}
