use gpui::{AnyElement, Context, Div, Pixels, SharedString};

use crate::{app::PhoenixApp, model::Id, model::ImageRef};
pub use phoenix_profile_ui::bot::*;

impl BotHost for PhoenixApp {
    fn bot_identity(&self, uid: Id, guild: Option<Id>) -> BotIdentity {
        let i = crate::ui::profile::info(self, uid, guild);
        BotIdentity { display: i.display.clone(), user_name: i.user.as_deref().map(|u| u.name.clone()) }
    }

    fn bot_avatar(&self, uid: Id, guild: Option<Id>, size: f32, ring: f32, ring_color: u32) -> Div {
        crate::ui::profile::avatar_block::<PhoenixApp>(&crate::ui::profile::info(self, uid, guild), size, ring, ring_color)
    }

    fn bot_banner(&self, uid: Id, guild: Option<Id>, h: f32, radius: f32) -> gpui::Stateful<Div> {
        crate::ui::profile::banner::<PhoenixApp>(&crate::ui::profile::info(self, uid, guild), h, radius)
    }

    fn bot_tag(&self, uid: Id, guild: Option<Id>) -> Div {
        crate::ui::members::bot_tag_px(crate::ui::profile::info(self, uid, guild).user.as_deref())
    }

    fn bot_name_label(text: SharedString, font_px: f32) -> AnyElement {
        crate::ui::emoji_text::label(text, font_px)
    }

    fn bot_bio(bio: SharedString) -> Div {
        crate::ui::profile::bio_block::<PhoenixApp>(bio, false, None)
    }

    fn bot_roles(&self, guild: Option<Id>, uid: Id, cx: &mut Context<Self>) -> Option<Div> {
        crate::ui::profile::roles_section(self, guild, uid, cx)
    }

    fn bot_member_since(&self, uid: Id, guild: Option<Id>) -> Option<Div> {
        self.people.profiles.get(&uid).map(|p| crate::ui::profile::member_since_row(self, p.for_guild(guild), guild))
    }

    fn bot_streamer_hides_info(&self) -> bool {
        self.prefs.local.streamer_hides_info()
    }

    fn bot_mutual_guild(&self, gid: Id) -> Option<(ImageRef, SharedString)> {
        self.guilds.iter().find(|g| g.id == gid).map(|g| (g.icon.clone(), g.name.clone()))
    }

    fn open_bot_overflow(uid: Id, guild: Option<Id>, pos: gpui::Point<Pixels>, window: &mut gpui::Window) {
        crate::ui::extra_menus::open(crate::ui::extra_menus::Target::ProfileOverflow { user: uid, guild }, pos, window);
    }

    fn bot_message_user(&mut self, uid: Id, cx: &mut Context<Self>) {
        self.message_user(uid, cx);
    }

    fn bot_add_app(&mut self, app_id: u64, window: &mut gpui::Window, cx: &mut Context<Self>) {
        crate::ui::modals::app_install::start(self, app_id, window, cx);
    }

    fn bot_open_guild(&mut self, gid: Id, cx: &mut Context<Self>) {
        self.people.close_overlays();
        self.select_guild(Some(gid), cx);
    }
}
