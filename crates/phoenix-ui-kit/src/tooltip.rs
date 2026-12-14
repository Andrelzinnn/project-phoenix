use phoenix_theme::z;
use gpui::{AnyView, App, AppContext, FontWeight, IntoElement, ParentElement, Render, SharedString, Styled, Window, div, prelude::FluentBuilder, px};

use phoenix_theme::{c, generated::idx, tok};

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let arrow = |color| {
            (0..5).fold(div().flex().flex_col().items_center(), |d, i| d.child(div().w(px(1. + 2. * i as f32)).h(z(1.)).bg(color)))
        };
        let pointer = arrow(c(tok(idx::BORDER_SUBTLE)));
        let fill = div()
            .absolute()
            .top(z(5.5))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(arrow(c(tok(idx::BACKGROUND_SURFACE_HIGH))));
        phoenix_text::fonts::ui_root(div())
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .pt(z(4.))
            .child(pointer)
            .child(
                div()
                    .max_w(z(200.))
                    .px(z(12.))
                    .py(z(8.))
                    .rounded(z(8.))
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
                    .text_size(z(14.))
                    .line_height(z(18.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(c(tok(idx::TEXT_DEFAULT)))
                    .child(self.0.clone()),
            )
            .child(fill)
    }
}

pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

use std::time::{Duration, Instant};

use gpui::{
    Anchor, AnchoredPositionMode, AnyElement, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, HitboxBehavior, HitboxId, InspectorElementId,
    LayoutId, MouseMoveEvent, Pixels, Style, anchored, canvas, point,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    Top,
    Bottom,
}

const GAP: f32 = 11.;
const CARET: f32 = 5.;
const SPAN: f32 = 240.;
const CARD_H: f32 = 34.;
const ICON_NOTE_H: f32 = 52.;
const BADGE_H: f32 = 170.;
const ASSET_H: f32 = 66.;
const ASSET_SPAN: f32 = 300.;
const EDGE: f32 = 12.;

fn caret(down: bool) -> gpui::Div {
    let mut col = div().flex().flex_col().items_center();
    for i in 0..5 {
        let i = if down { 4 - i } else { i };
        col = col.child(div().w(px(1. + 2. * i as f32)).h(z(1.)).bg(c(tok(idx::BACKGROUND_SURFACE_HIGH))));
    }
    col
}

#[derive(Clone)]
pub enum Body {
    Plain(SharedString),
    Rich(SharedString, SharedString),
    Badge(BadgeTip),
    Asset(SharedString, SharedString, SharedString),
    Icon(SharedString, SharedString, SharedString),
}

#[derive(Clone)]
pub struct BadgeTip {
    pub icon: SharedString,
    pub eyebrow: Option<SharedString>,
    pub title: SharedString,
    pub body: Option<SharedString>,
    pub animated: bool,
    pub nitro: bool,
}

fn badge_card(b: BadgeTip) -> gpui::Div {
    use gpui::StyledImage as _;
    let subtle = |t: SharedString| {
        div()
            .w_full()
            .text_center()
            .text_size(z(14.))
            .line_height(z(18.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(c(tok(idx::TEXT_SUBTLE)))
            .child(t)
    };
    let has_body = b.body.is_some();
    div()
        .w(z(200.))
        .px(z(12.))
        .pb(z(if has_body { 16. } else { 24. }))
        .flex()
        .flex_col()
        .items_center()
        .child(
            div().relative().w_full().h(z(64.)).mt(z(16.)).child(
                gpui::img(b.icon)
                    .absolute()
                    .when(b.animated, |d| d.top(z(-12.8)).left(z(-35.2)).w(z(246.4)).h(z(89.6)))
                    .when(!b.animated, |d| d.top_0().left_0().size_full())
                    .object_fit(gpui::ObjectFit::Contain),
            ),
        )
        .child(
            div()
                .mt(z(if b.eyebrow.is_some() { 12. } else { 16. }))
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(z(4.))
                .children(b.eyebrow.map(subtle))
                .child(
                    div()
                        .w_full()
                        .text_center()
                        .font_family(phoenix_text::fonts::display_family(phoenix_text::fonts::NITRO))
                        .text_size(z(16.))
                        .line_height(z(16.))
                        .font_weight(FontWeight::BLACK)
                        .when(b.nitro, |d| d.italic())
                        .text_color(c(tok(idx::TEXT_STRONG)))
                        .child(SharedString::from(b.title.to_uppercase())),
                )
                .children(b.body.map(subtle)),
        )
}

pub fn caret_up() -> gpui::Div {
    caret(false)
}

pub fn caret_down() -> gpui::Div {
    caret(true)
}

pub fn rich_card(content: gpui::Div) -> gpui::Div {
    div()
        .max_w(z(272.))
        .px(z(12.))
        .py(z(8.))
        .rounded(z(8.))
        .bg(c(tok(idx::BACKGROUND_SURFACE_HIGH)))
        .border_1()
        .border_color(c(tok(idx::BORDER_SUBTLE)))
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., 0.24),
            offset: point(z(0.), z(12.)),
            blur_radius: z(24.),
            spread_radius: z(0.),
            inset: false,
        }])
        .text_size(z(14.))
        .line_height(z(18.))
        .child(content)
}

fn asset_card(token: SharedString, title: SharedString, body: SharedString) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(z(8.))
        .px(z(12.))
        .py(z(8.))
        .child(div().w(z(48.)).flex_none().flex().items_center().justify_center().child(phoenix_media::emoji::emoji_element(&token, f32::from(z(48.)))))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().truncate().font_weight(FontWeight::MEDIUM).text_color(c(tok(idx::TEXT_DEFAULT))).child(title))
                .when(!body.is_empty(), |d| d.child(div().font_weight(FontWeight::NORMAL).text_color(c(tok(idx::TEXT_SUBTLE))).child(body))),
        )
}

fn card(body: Body) -> gpui::Div {
    let rich = matches!(body, Body::Badge(_) | Body::Asset(..));
    let (max_w, content) = match body {
        Body::Badge(b) => (200., badge_card(b)),
        Body::Asset(token, title, body) => (272., asset_card(token, title, body)),
        Body::Plain(text) => (200., div().child(text)),
        Body::Icon(icon, text, note) => (
            200.,
            div()
                .flex()
                .flex_col()
                .items_center()
                .text_center()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(z(4.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(gpui::svg().path(icon).size(z(16.)).mr(z(2.)).flex_none().text_color(c(tok(idx::TEXT_DEFAULT))))
                        .child(div().truncate().child(text)),
                )
                .when(!note.is_empty(), |d| d.child(div().font_weight(FontWeight::NORMAL).text_color(c(tok(idx::TEXT_MUTED))).child(note))),
        ),
        Body::Rich(title, note) => (
            272.,
            div()
                .flex()
                .flex_col()
                .items_center()
                .text_center()
                .child(title)
                .child(div().font_weight(FontWeight::NORMAL).text_color(c(tok(idx::TEXT_MUTED))).child(note)),
        ),
    };
    div()
        .max_w(z(max_w))
        .when(!rich, |d| d.px(z(12.)).py(z(8.)))
        .rounded(z(8.))
        .bg(c(tok(idx::BACKGROUND_SURFACE_HIGH)))
        .border_1()
        .border_color(c(tok(idx::BORDER_SUBTLE)))
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(0., 0., 0., 0.24),
            offset: point(z(0.), z(12.)),
            blur_radius: z(24.),
            spread_radius: z(0.),
            inset: false,
        }])
        .text_size(z(14.))
        .line_height(z(18.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(c(tok(idx::TEXT_DEFAULT)))
        .child(content)
}

fn layer(text: Body, b: Bounds<Pixels>, side: Side, view_h: f32) -> gpui::AnyElement {
    let top = f32::from(b.origin.y);
    let bottom = f32::from(b.origin.y + b.size.height);
    let mid = f32::from(b.origin.x + b.size.width / 2.);
    let zz = |v: f32| f32::from(z(v));
    let wide = matches!(text, Body::Asset(..));
    let (gap, caret_h, span) = (zz(GAP), zz(CARET), zz(if wide { ASSET_SPAN } else { SPAN }));
    let card_h = match text {
        Body::Badge(_) => BADGE_H,
        Body::Asset(..) => ASSET_H,
        Body::Icon(_, _, ref n) if !n.is_empty() => ICON_NOTE_H,
        _ => CARD_H,
    };
    let need = zz(GAP + card_h + EDGE);
    let below = match side {
        Side::Top => top < need,
        Side::Bottom => bottom + need <= view_h || top < need,
    };
    let frame = div().w(px(span)).flex().flex_col().items_center();
    let (frame, corner, y) = if below {
        (crate::hover::tip_zoom("tip-zoom", (0.5, 0.), frame.child(caret(false)).child(card(text))), Anchor::TopLeft, bottom + gap - caret_h)
    } else {
        (crate::hover::tip_zoom("tip-zoom", (0.5, 1.), frame.child(card(text)).child(caret(true))), Anchor::BottomLeft, top - gap + caret_h)
    };
    anchored()
        .position_mode(AnchoredPositionMode::Window)
        .anchor(corner)
        .snap_to_window_with_margin(z(EDGE))
        .position(point(px(mid - span / 2.), px(y)))
        .child(frame)
        .into_any_element()
}

struct HoverLayer {
    key: u64,
    hitbox: HitboxId,
    bounds: Bounds<Pixels>,
    body: Option<Body>,
    side: Side,
    delay: Duration,
}

impl IntoElement for HoverLayer {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for HoverLayer {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some(("phoenix-tooltip", self.key).into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (window.request_layout(Style::default(), [], cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let ready = self.delay.is_zero()
            || id.is_some_and(|id| {
                window.with_element_state(id, |since: Option<Option<Instant>>, _| {
                    let since = since.flatten();
                    (since.is_some_and(|since| since.elapsed() >= self.delay), since)
                })
            });
        if !ready {
            return None;
        }
        let body = self.body.take()?;

        let view_h = f32::from(window.viewport_size().height);
        let mut element = phoenix_theme::profile_theme::scoped(None, || layer(body, self.bounds, self.side, view_h));
        element.prepaint_as_root(point(px(0.), px(0.)), AvailableSpace::min_size(), window, cx);
        Some(element)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        element: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let hovered = self.hitbox.is_hovered(window);
        if !self.delay.is_zero()
            && let Some(id) = id
        {
            window.with_element_state(id, |since: Option<Option<Instant>>, window| {
                if hovered && element.is_none() {
                    window.request_animation_frame();
                }
                ((), hovered.then(|| since.flatten().unwrap_or_else(Instant::now)))
            });
        }
        if hovered && let Some(element) = element {
            element.paint(window, cx);
        }
    }
}

fn probe(key: u64, body: Body, side: Side, delay: Duration) -> AnyElement {
    canvas(
        move |bounds, window, cx| {
            let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            if bounds.intersect(&hitbox.content_mask.bounds).contains(&window.mouse_position()) {
                let geometry = [bounds.origin.x, bounds.origin.y, bounds.size.width, bounds.size.height].map(|value| f32::from(value).to_bits());
                let mut overlay = HoverLayer {
                    key: crate::hover::key((key, geometry)),
                    hitbox: hitbox.id,
                    bounds,
                    body: Some(body),
                    side,
                    delay,
                }
                .into_any_element();
                overlay.layout_as_root(AvailableSpace::min_size(), window, cx);
                window.defer_draw(overlay, point(px(0.), px(0.)), 3, None);
            }
            hitbox.id
        },
        move |_, hitbox, window, _| {
            let hovered = hitbox.is_hovered(window);
            window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, _| {
                if phase.bubble() && hitbox.is_hovered(window) != hovered {
                    window.refresh();
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

pub trait Tipped: ParentElement + Styled + Sized {
    fn tip(self, text: impl Into<SharedString>) -> Self {
        self.tip_side(text, Side::Top)
    }

    fn tip_side(self, text: impl Into<SharedString>, side: Side) -> Self {
        self.tip_body(Body::Plain(text.into()), side)
    }

    fn tip_rich(self, title: impl Into<SharedString>, note: impl Into<SharedString>, side: Side) -> Self {
        self.tip_body(Body::Rich(title.into(), note.into()), side)
    }

    fn tip_body(self, text: Body, side: Side) -> Self {
        self.tip_delayed(text, side, 0)
    }

    fn tip_badge(self, badge: BadgeTip) -> Self {
        self.tip_delayed(Body::Badge(badge), Side::Top, 300)
    }

    fn tip_delayed(self, text: Body, side: Side, delay: u64) -> Self {
        let id = match &text {
            Body::Plain(t) => t.to_string(),
            Body::Icon(i, t, n) => format!("{i}\n{t}\n{n}"),
            Body::Rich(t, n) => format!("{t}\n{n}"),
            Body::Badge(b) => format!("{}\n{}\n{}", b.icon, b.title, b.body.as_deref().unwrap_or_default()),
            Body::Asset(a, t, n) => format!("{a}\n{t}\n{n}"),
        };
        let key = crate::hover::key(("tip", id, side == Side::Top));
        self.child(probe(key, text, side, Duration::from_millis(delay)))
    }
}

impl<E: ParentElement + Styled + Sized> Tipped for E {}
