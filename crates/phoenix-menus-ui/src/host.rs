use gpui::{Context, Entity, SharedString};
use phoenix_host::AppHost;
use phoenix_model::Id;
use phoenix_ui_kit::context_menu::MenuItem;

pub trait MenusHost: AppHost + phoenix_host::SharedHost + phoenix_modals_ui::form::FormHost + phoenix_modals_ui::host::ModalsHost {
    fn copy_image(&mut self, url: SharedString, cx: &mut Context<Self>) {
        crate::extra_state::copy_image(url, cx);
    }
    fn save_image(&mut self, url: SharedString, cx: &mut Context<Self>) {
        let name = crate::links::file_name(&url);
        crate::extra_state::save_file_as(url, name, cx);
    }
    fn save_file_as(&mut self, url: SharedString, name: String, cx: &mut Context<Self>) {
        crate::extra_state::save_file_as(url, name, cx);
    }
    fn confirm_remove_friend(&mut self, user: Id, cx: &mut Context<Self>) {
        crate::extra_state::confirm_relationship(self, user, false, cx);
    }
    fn open_role_settings(&mut self, guild: Id, role: u64, cx: &mut Context<Self>);
    fn open_gdm_cleanup(&mut self, cx: &mut Context<Self>);
    fn open_changelog(&mut self, cx: &mut Context<Self>);
    fn wishlist_add_nitro(&mut self, cx: &mut Context<Self>);
    fn set_wishlist_public(&mut self, wishlist: &str, public: bool, cx: &mut Context<Self>);
    fn member_roles(&self, guild: Id, user: Id) -> Vec<Id>;
    fn set_member_role(&mut self, guild: Id, user: Id, role: Id, add: bool, cx: &mut Context<Self>);
    fn open_full_profile(&mut self, user: Id, cx: &mut Context<Self>);
    fn profile_modal_open(&self, _user: Id) -> bool { false }
    fn profile_modal_view_main(&self, _user: Id) -> Option<bool> { None }
    fn toggle_profile_modal_view_main(&mut self, _user: Id, _cx: &mut Context<Self>) {}
    fn share_profile(&mut self, _user: Id, _cx: &mut Context<Self>) {}
    fn shop_look_item(&self, e: &Entity<Self>, user: Id) -> Option<MenuItem>;
    fn user_ignored(&self, user: Id) -> bool;
    fn request_ignore(&mut self, user: Id, cx: &mut Context<Self>);
    fn user_blocked(&self, user: Id) -> bool;
    fn unblock_user(&mut self, user: Id, cx: &mut Context<Self>);
    fn sound_url(&self, sound: Id) -> String;
    fn set_boost_bar(&mut self, guild: Id, on: bool, cx: &mut Context<Self>);
}
