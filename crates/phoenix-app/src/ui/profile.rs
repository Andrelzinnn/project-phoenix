use crate::theme::{generated::idx, tok};
use crate::automation::Tag as _;
use gpui::{
    AnyElement, Context, Div, IntoElement, ParentElement, Pixels, Point, SharedString, Styled,
    Window, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};

pub use phoenix_profile_ui::parts::*;
pub use phoenix_profile_ui::roles::role_dot;
pub(crate) use phoenix_profile_ui::sections::member_since_row;
use phoenix_profile_ui::card::CardHost;
pub use phoenix_profile_ui::header::*;
use phoenix_profile_ui::sections::SectionsHost;

use crate::{
    app::PhoenixApp,
    model::Id,
    presence::{Popout, Profile},
    theme::c,
    ui::status_picker,
};

impl PhoenixApp {
    pub fn open_profile(
        &mut self,
        user: Id,
        guild: Option<Id>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_profile_at(user, guild, at, None, window, cx);
    }

    pub fn open_profile_at(
        &mut self,
        user: Id,
        guild: Option<Id>,
        at: Point<Pixels>,
        beside: Option<gpui::Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::ui::profile_toolbar::reset();
        phoenix_profile_ui::role_picker::close();
        if self.people.popout.as_ref().is_some_and(|p| p.user == user) {
            self.people.popout = None;
            cx.notify();
            return;
        }
        let note = cx.new(|cx| InputState::new(window, cx).placeholder(crate::t!("profile.note_placeholder")));
        let sub = cx.subscribe_in(&note, window, move |this, input, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                let text = input.read(cx).value().to_string();
                crate::ui::profile_note::save_note(this, user, text, cx);
            }
        });
        self.people.status_picker = false;
        let anchor = row_anchor(user).filter(|b| b.contains(&at));
        self.people.popout = Some(Popout { user, guild, at, anchor, beside, note: note.clone(), _sub: sub });
        let backend = self.backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut got = None;
            for attempt in 0..PROFILE_ATTEMPTS {
                match backend.user_profile(user, profile_attempt_guild(guild, attempt)).await {
                    Ok(p) => {
                        got = Some(p);
                        break;
                    }
                    Err(e) => {
                        tracing::warn!("profile {} attempt {}: {}", user.0, attempt + 1, e.0);
                        cx.background_executor().timer(std::time::Duration::from_millis(700 * (attempt as u64 + 1))).await;
                    }
                }
            }
            let _ = this.update_in(cx, |a, window, cx| {
                let p = match got {
                    Some(p) => p,
                    None if a.people.profiles.contains_key(&user) => return,
                    None => Profile { user, ..Default::default() },
                };
                note.update(cx, |n, cx| n.set_value(p.note.to_string(), window, cx));
                a.people.profiles.insert(user, p);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn open_profile_modal(&mut self, user: Id, cx: &mut Context<Self>) {
        self.open_profile_modal_at(user, TAB_BOARD, cx);
    }

    pub fn open_profile_modal_at(&mut self, user: Id, tab: u8, cx: &mut Context<Self>) {
        crate::ui::profile_toolbar::reset();
        self.people.popout = None;
        if user == self.me.id {
            self.people.close_overlays();
            let tab = match tab {
                TAB_BOARD => 0,
                TAB_WISHLIST => 2,
                _ => 1,
            };
            crate::ui::settings::profile_editor::open_modal(self, self.sel.guild, tab, cx);
            return;
        }
        set_modal_tab(tab);
        crate::ui::profile_bot::set_tab(if tab == TAB_SERVERS { crate::ui::profile_bot::TAB_SERVERS } else { crate::ui::profile_bot::TAB_BIO });
        self.people.modal = Some(user);
        self.people.modal_view_main = false;
        crate::ui::dm_profile_panel::ensure_profile_for_guild(self, user, self.sel.guild, cx);
        cx.notify();
    }

    pub fn has_server_profile(&self, user: Id, guild: Id) -> bool {
        self.people
            .profiles
            .get(&user)
            .is_some_and(|p| p.has_guild_profile && p.profile_guild.is_none_or(|g| g == guild))
            || self
                .members
                .get(&guild)
                .and_then(|ms| ms.iter().find(|m| m.user == user))
                .is_some_and(|m| m.nick.is_some() || m.avatar.is_some())
    }

    pub fn message_user(&mut self, user: Id, cx: &mut Context<Self>) {
        self.people.close_overlays();
        self.open_dm_with(user, cx);
        cx.notify();
    }
}

pub fn overlays(app: &PhoenixApp, window: &mut Window, cx: &mut Context<PhoenixApp>) -> Vec<AnyElement> {
    let mut out: Vec<AnyElement> = crate::ui::user_menu::render(app, cx).into_iter().collect();
    let widget_menu = crate::ui::profile_board::menu();
    let stream_menu = crate::ui::voice_row::stream_menu(cx.entity());
    out.extend(crate::ui::nav_menus::render(app, cx));
    out.extend(crate::ui::thread_menu::render(app, cx));
    out.extend(crate::ui::extra_menus::render(app, cx));
    if !app.people.any_overlay() {
        return out;
    }
    let dim = app.people.modal.is_some();
    out.push(
        div()
            .id("people-backdrop")
            .absolute()
            .inset_0()
            .when(dim, |d| d.bg(c(tok(idx::BACKGROUND_SCRIM))))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|a, _, _, cx| {
                    a.people.close_overlays();
                    cx.notify();
                }),
            )
            .into_any_element(),
    );
    let vp = window.viewport_size();
    if let Some(p) = &app.people.popout {
        let w = popout_width(app.people.profiles.get(&p.user).is_some_and(|pr| pr.theme.is_some()));
        let (x, y) = match p.beside {
            Some(b) => beside_origin(b, vp.width, w),
            None => popout_origin(p.at, p.anchor, w),
        };
        out.push(
            gpui::anchored()
                .position(gpui::point(x, y))
                .snap_to_window_with_margin(px(POPOUT_EDGE))
                .child(crate::ui::popout_motion::popout(
                    gpui::ElementId::NamedInteger("profile-popout-pt".into(), p.user.0),
                    crate::ui::popout_motion::Kind::Translate,
                    crate::ui::popout_motion::side_of(f32::from(p.at.x), f32::from(x)),
                    div()
                        .id("profile-popout")
                        .tag(|| "user-popout".into())
                        .w(px(w))
                        .max_h(vp.height - px(20.))
                        .flex()
                        .flex_col()
                        .occlude()
                        .child(popout_card(app, p.user, p.guild, cx)),
                ))
                .into_any_element(),
        );
    }
    let modal_guild = if app.people.modal_view_main { None } else { app.sel.guild };
    if let Some(u) = app.people.modal.filter(|u| app.users.get(u).is_some_and(|u| u.bot)) {
        let w = px(crate::ui::profile_bot::W).min(vp.width);
        let h = px(crate::ui::profile_bot::height(f32::from(vp.height)));
        out.push(crate::ui::popout_motion::modal_card(
            "profile-modal",
            div()
                .id("profile-modal")
                .tag(|| "profile-modal".into())
                .absolute()
                .left(((vp.width - w) / 2.).max(px(0.)))
                .top(((vp.height - h) / 2.).max(px(0.)))
                .w(w)
                .h(h)
                .occlude()
                .child(crate::ui::profile_bot::card(app, u, modal_guild, vp, cx)),
        ));
    } else if let Some(u) = app.people.modal {
        crate::ui::dm_profile_panel::ensure_profile_for_guild(app, u, modal_guild, cx);
        let b = modal_box(f32::from(vp.width), f32::from(vp.height), false);
        let (w, h) = (px(b.w), px(b.h));
        out.push(crate::ui::popout_motion::modal_card(
            "profile-modal",
            div()
                .id("profile-modal")
                .tag(|| "profile-modal".into())
                .absolute()
                .left(((vp.width - w) / 2.).max(px(0.)))
                .top(((vp.height - h) / 2.).max(px(0.)))
                .w(w)
                .h(h)
                .occlude()
                .child(modal_card(app, u, modal_guild, vp, cx)),
        ));
    }
    if app.people.status_picker {
        out.push(status_picker::render(app, window, cx));
    }
    out.extend(widget_menu);
    out.extend(stream_menu);
    out
}

pub use phoenix_profile_ui::card::{TAB_BOARD, TAB_FRIENDS, TAB_SERVERS, TAB_WISHLIST, set_modal_tab};
pub use phoenix_profile_ui::profile_view::{ProfileViewHost, banner_buttons, roles_section};
use phoenix_profile_ui::profile_view::{modal_card, popout_card};

impl ProfileViewHost for PhoenixApp {
    fn fx_clock(&self) -> &phoenix_profile_ui::fx::PlaybackClock {
        &self.profile_fx_clock
    }

    fn can_dm(&self, user: Id, guild: Option<Id>) -> bool {
        crate::ui::profile_toolbar::can_dm(self, user, guild)
    }

    fn relationship_button(&self, user: Id, cx: &mut Context<Self>) -> Option<gpui::Stateful<Div>> {
        crate::ui::profile_toolbar::relationship_button(self, user, cx)
    }

    fn edit_profile_button(user: Id, guild: Option<Id>, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        crate::ui::profile_toolbar::edit_profile_button(user, guild, cx)
    }

    fn open_profile_overflow(user: Id, guild: Option<Id>, pos: Point<Pixels>, window: &mut Window) {
        crate::ui::extra_menus::open(crate::ui::extra_menus::Target::ProfileOverflow { user, guild }, pos, window)
    }

    fn open_friend_actions(user: Id, pos: Point<Pixels>, window: &mut Window) {
        crate::ui::extra_menus::open(crate::ui::extra_menus::Target::FriendActions(user), pos, window)
    }

    fn open_shop_look_menu(user: Id, pos: Point<Pixels>, window: &mut Window) {
        crate::ui::extra_menus::open(crate::ui::extra_menus::Target::ShopLook(user), pos, window)
    }

    fn shop_look_shown(&self, user: Id, cx: &mut Context<Self>) -> bool {
        use crate::ui::shop_look as sl;
        sl::button_experiment(self, cx) && {
            sl::prefetch(self, user, cx);
            sl::button_shown(true, &sl::state(&sl::skus(self, user)))
        }
    }

    fn open_mod_view(&mut self, guild: Id, user: Id, cx: &mut Context<Self>) {
        PhoenixApp::open_mod_view(self, guild, user, cx)
    }

    fn stream_activity_card(&self, user: Id, entity: gpui::Entity<Self>, cx: &mut Context<Self>) -> Option<AnyElement> {
        crate::ui::voice_row::stream_activity_card(self, user, entity, cx)
    }

    fn activity_card(&self, a: &crate::presence::Activity, n: usize, bot: bool, user: Id, cx: &mut Context<Self>) -> Option<AnyElement> {
        crate::ui::dm_profile_panel::activity_card(self, a, n, bot, user, false, cx)
    }

    fn in_guild_voice(&self, user: Id, guild: Id) -> bool {
        self.channels.values().any(|c| c.guild == Some(guild) && c.voice_users.contains(&user))
    }

    fn profile_failed(&self, user: Id) -> bool {
        matches!(self.people.profile_requests.borrow().get(&user), Some(crate::presence::ProfileRequestState::Failed(_)))
    }

    fn retry_profile(&mut self, user: Id, cx: &mut Context<Self>) {
        crate::ui::dm_profile_panel::retry_profile(self, user, cx)
    }

    fn open_mutual_profile(&mut self, user: Id, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.people.modal = None;
        self.open_profile(user, None, at, window, cx);
    }
}

impl CardHost for PhoenixApp {
    fn close_profile_overlays(&mut self, cx: &mut Context<Self>) {
        self.people.close_overlays();
        cx.notify();
    }
}

impl SectionsHost for PhoenixApp {
    fn platform_label(kind: &str) -> &'static str {
        crate::ui::settings::connections::platform_label(kind)
    }

    fn wishlist_add_open() -> bool {
        crate::ui::extra_menus::opened() == Some(crate::ui::extra_menus::Target::WishlistAdd)
    }

    fn open_wishlist_menu(add: bool, pos: Point<Pixels>, window: &mut Window) {
        use crate::ui::extra_menus::{Target, open};
        open(if add { Target::WishlistAdd } else { Target::WishlistMore(None) }, pos, window)
    }
}

impl HeaderHost for PhoenixApp {
    fn member_roles(&self, guild: Id, user: Id) -> Option<&[Id]> {
        self.members.get(&guild).and_then(|ms| ms.iter().find(|m| m.user == user)).map(|m| m.roles.as_slice())
    }

    fn list_nick(&self, guild: Id, user: Id) -> Option<SharedString> {
        self.people.lists.get(&guild).and_then(|rows| {
            rows.iter().find_map(|r| match r {
                crate::presence::ListEntry::Member(m, n) if m.user == user => n.clone(),
                _ => None,
            })
        })
    }

    fn guild_order(&self) -> Vec<Id> {
        crate::ui::server_bar::flat_guild_order(self)
    }

    fn deco_ambient() -> bool {
        crate::ui::avatar_deco::ambient()
    }

    fn name_text(text: SharedString, user: Option<&crate::model::User>, size: f32) -> AnyElement {
        crate::fonts::name_text(text, user, size)
    }

    fn open_image_menu(url: SharedString, pos: Point<Pixels>, window: &mut Window) {
        crate::ui::extra_menus::open(crate::ui::extra_menus::Target::Image(url), pos, window)
    }

    fn open_tag_popout(&mut self, guild: Id, tag: SharedString, badge: Option<SharedString>, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        PhoenixApp::open_tag_popout(self, guild, tag, badge, pos, window, cx)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::{app::PhoenixApp, backend::Backend, mock::MockBackend, presence::Profile};

    #[gpui::test]
    fn profile_modal_toggles_between_server_and_main_profile_and_shares(cx: &mut gpui::TestAppContext) {
        use phoenix_menus_ui::{extra::profile_items, host::MenusHost as _};

        let backend = Arc::new(MockBackend::synchronous());
        let ready = futures::executor::block_on(backend.login(crate::backend::Credentials::Token("x".into()))).unwrap();
        cx.update(gpui_component::init);
        let window = cx.add_window(|w, cx| PhoenixApp::new(backend.clone(), w, cx));
        window
            .update(cx, |app, _, cx| {
                app.apply_ready(ready, cx);
                let g = app.guilds[0].id;
                app.select_guild(Some(g), cx);
                let uid = crate::model::Id(999_001);
                app.users.insert(
                    uid,
                    crate::model::User {
                        id: uid,
                        name: "alice".into(),
                        display_name: "Global Alice".into(),
                        avatar: crate::model::ImageRef::Default(0),
                        bot: false,
                        verified_bot: false,
                        tag: None,
                        tag_guild: None,
                        nameplate: None,
                        name_style: None,
                        decoration: None,
                        flags: 0,
                    },
                );
                let global_name = app.users[&uid].display_name.clone();
                let main_prof = Profile {
                    user: uid,
                    bio: "Main bio".into(),
                    ..Default::default()
                };
                let server_prof = Profile {
                    user: uid,
                    nick: Some("Server Nick".into()),
                    bio: "Server bio".into(),
                    profile_guild: Some(g),
                    has_guild_profile: true,
                    main_profile: Some(Box::new(main_prof)),
                    ..Default::default()
                };
                app.people.profiles.insert(uid, server_prof);
                app.open_profile_modal(uid, cx);
                assert!(app.has_server_profile(uid, g));
                assert_eq!(app.profile_modal_view_main(uid), Some(false));

                let e = cx.entity();
                let labels = |a: &PhoenixApp| -> Vec<String> {
                    profile_items(a, &e, uid, Some(g))
                        .into_iter()
                        .filter_map(|it| match it {
                            crate::ui::context_menu::MenuItem::Action { label, .. } => Some(label.to_string()),
                            _ => None,
                        })
                        .collect()
                };
                let initial = labels(app);
                assert!(initial.iter().any(|l| l == "View Main Profile"), "{initial:?}");
                assert!(initial.iter().any(|l| l == "Share Profile"), "{initial:?}");
                let server_info = super::info(app, uid, Some(g));
                assert_eq!(server_info.display.as_ref(), "Server Nick");
                assert_eq!(server_info.prof.unwrap().bio.as_ref(), "Server bio");

                app.toggle_profile_modal_view_main(uid, cx);
                assert_eq!(app.profile_modal_view_main(uid), Some(true));
                let toggled = labels(app);
                assert!(toggled.iter().any(|l| l == "View Per-server Profile"), "{toggled:?}");
                let main_info = super::info(app, uid, None);
                assert_eq!(main_info.display, global_name);
                assert_eq!(main_info.prof.unwrap().bio.as_ref(), "Main bio");
            })
            .unwrap();
    }
}
