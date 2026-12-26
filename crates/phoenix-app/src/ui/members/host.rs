use gpui::{AnyElement, App, Context, Div, ElementId, Entity, IntoElement, Pixels, Point, SharedString, Window};
use gpui::div;
use phoenix_members_ui::{MembersHost, parts::{header, member_typing}, view::member_row};

use crate::{
    app::{MemberRow, PhoenixApp},
    commands::InventoryEntry,
    model::{Id, Member, User},
    presence::ListEntry,
    ui::role_gradient::RoleGradient,
};

pub(super) fn open_thread(app: &PhoenixApp) -> Option<Id> {
    app.sel.channel.filter(|c| app.nav.thread_parent(*c).is_some())
}

impl MembersHost for PhoenixApp {
    fn member_in(&self, guild: Id, user: Id) -> Option<&Member> { self.members.get(&guild).and_then(|ms| crate::member_index::find(ms, guild, user)) }
    fn member_role_style(&self, guild: Id, member: &Member) -> (Option<u32>, Option<RoleGradient>) { PhoenixApp::member_role_style(self, guild, member) }
    fn list_entries(&self, g: Id) -> Option<&[ListEntry]> {
        match open_thread(self) {
            Some(t) => Some(self.people.thread_lists.get(&t).map(Vec::as_slice).unwrap_or(&[])),
            None => self.people.lists.get(&g).map(Vec::as_slice),
        }
    }
    fn fallback_row(&self, entity: &Entity<Self>, g: Id, ix: usize) -> AnyElement {
        match self.lists.member_rows.get(ix) {
            Some(r @ (MemberRow::Header(_) | MemberRow::Presence { .. })) => header(r.header_text().unwrap_or_default()),
            Some(MemberRow::Member(i)) => match self.members.get(&g).and_then(|ms| ms.get(*i)) {
                Some(mem) => member_row(self, entity, g, mem, None),
                None => div().into_any_element(),
            },
            None => div().into_any_element(),
        }
    }
    fn refresh_feed(entity: &Entity<Self>, cx: &mut App) {
        if crate::ui::activity_traits::stale() {
            let entity = entity.clone();
            cx.defer(move |cx| entity.update(cx, crate::ui::activity_traits::ensure));
        }
    }
    fn popout_user(&self) -> Option<Id> { self.people.popout.as_ref().map(|p| p.user) }
    fn member_typing(&self, user: Id, offline: bool) -> bool { member_typing(&self.composing.typing, self.sel.channel, user, offline) }
    fn in_voice(&self, guild: Option<Id>, user: Id) -> bool {
        match guild {
            Some(g) => self.guild_channels.get(&g).is_some_and(|ids| ids.iter().filter_map(|i| self.channels.get(i)).any(|ch| ch.voice_users.contains(&user))),
            None => self.channels.values().any(|ch| ch.guild.is_some() && ch.voice_users.contains(&user)),
        }
    }
    fn nav_activity(&self, user: Id) -> Option<SharedString> { self.nav.activities.get(&user).cloned() }
    fn feed_cards(&self, g: Id) -> Vec<InventoryEntry> {
        let is_member = |u: Id| {
            self.members.get(&g).is_some_and(|ms| ms.iter().any(|m| m.user == u))
                || self.list_entries(g).is_some_and(|rows| rows.iter().any(|r| matches!(r, ListEntry::Member(m, _) if m.user == u)))
        };
        let mut unknown: Vec<Id> = Vec::new();
        let mut out = Vec::new();
        for e in crate::ui::activity_traits::entries() {
            if !matches!(e.content_type, 1 | 6 | 8) || e.game.is_none() {
                continue;
            }
            if !is_member(e.author) {
                if !unknown.contains(&e.author) && self.people.feed_requested.borrow_mut().insert((g, e.author)) {
                    unknown.push(e.author);
                }
                continue;
            }
            if self.sel.channel.is_some_and(|ch| !self.backend.member_can_view(ch, e.author)) {
                continue;
            }
            out.push(e);
        }
        if !unknown.is_empty() {
            self.backend.request_feed_members(g, unknown);
        }
        out
    }
    fn activity_feed_shown(&self, g: Id) -> bool {
        let forum = self
            .sel
            .channel
            .and_then(|id| self.channels.get(&id))
            .is_some_and(|ch| ch.kind == crate::model::ChannelKind::Forum && !self.backend.is_media_channel(ch.id));
        !forum && self.backend.activity_feed_enabled(g)
    }
    fn now_secs() -> i64 { crate::demo_account::now() }
    fn ago(created: i64, now: i64) -> SharedString { crate::ui::settings::profile_activity::ago(created, now) }
    fn note_row_anchor(user: Id, bounds: gpui::Bounds<Pixels>) { crate::ui::profile::note_row_anchor(user, bounds) }
    fn notify_members(entity: &Entity<Self>, cx: &mut App) { crate::ui::region::notify_members(entity, cx) }
    fn remeasure_members(&mut self) { self.lists.member_list.remeasure(); }
    fn deco_source(user: Option<&User>, key: Option<u64>) -> Option<SharedString> { crate::ui::avatar_deco::source(user, key) }
    fn deco_plays(key: u64) -> bool { crate::ui::avatar_deco::plays(key) }
    fn deco_hovered(key: u64) -> bool { crate::ui::avatar_deco::hovered(key) }
    fn tag_chip(chip: Div, id: ElementId, guild: Option<Id>, tag: &(SharedString, Option<SharedString>), entity: Entity<Self>) -> AnyElement { crate::ui::tag_popout::clickable(chip, id, guild, tag, entity).into_any_element() }
    fn role_name_text(name: SharedString, user: Option<&User>, size: f32, in_guild: bool, gradient: Option<RoleGradient>, moving: bool) -> AnyElement {
        let motion = if moving { crate::fonts::Motion::Loop } else { crate::fonts::Motion::Still };
        crate::fonts::role_name_text_moving(name, user, size, in_guild, gradient, true, motion)
    }
    fn name_text(name: SharedString, user: Option<&User>, size: f32, gradient: Option<RoleGradient>) -> AnyElement { crate::fonts::name_text_with(name, user, size, gradient) }
    fn open_member_profile(&mut self, user: Id, guild: Option<Id>, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) { self.open_profile(user, guild, at, window, cx) }
    fn insert_member_mention(&mut self, user: Id, window: &mut Window, cx: &mut Context<Self>) { crate::ui::chat::rich_input::insert_mention(self, format!("<@{}>", user.0), window, cx) }
    fn open_user_menu(user: Id, guild: Option<Id>, at: Point<Pixels>, window: &mut Window) { crate::ui::user_menu::open(user, guild, at, window) }
    fn open_activity_menu(at: Point<Pixels>, window: &mut Window) { crate::ui::extra_menus::open(crate::ui::extra_menus::Target::MemberActivity, at, window) }
    fn open_feed_card_menu(user: Id, app: Option<Id>, at: Point<Pixels>, window: &mut Window) { crate::ui::extra_menus::open(crate::ui::extra_menus::Target::FeedCard { user, app }, at, window) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{ParentElement, SharedString, Styled};
    use phoenix_members_ui::parts::{SubText, sub_text};

    struct StatusRow(f32);

    impl gpui::Render for StatusRow {
        fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let custom = Some((Some(SharedString::from("<:rip:123>")), Some(SharedString::from("Repose en paix Happy 03/11/2026"))));
            div().w(gpui::px(self.0)).child(sub_text::<PhoenixApp>(false, "voice", false, Some(SubText { custom, main: None, count: 0 }), None))
        }
    }

    #[gpui::test]
    fn custom_status_text_starts_after_the_emoji_and_the_gap(cx: &mut gpui::TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| StatusRow(166.));
        let emoji = cx.debug_bounds("status-emoji").unwrap();
        let text = cx.debug_bounds("status-text").unwrap();
        assert_eq!(emoji.size.width, gpui::px(14.));
        assert_eq!(text.origin.x - emoji.origin.x, gpui::px(18.));
        assert_eq!(text.size.width, gpui::px(148.));
    }
}
