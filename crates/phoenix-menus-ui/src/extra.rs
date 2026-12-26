use gpui::{App, Entity};
use phoenix_api::rest::settings::JoinSound;
use phoenix_backend::{
    backend::Backend,
    perms::{MANAGE_GUILD, MANAGE_GUILD_EXPRESSIONS},
    types::synced::SettingsPatch,
};
use phoenix_model::{Id, ImageRef, Role};
use phoenix_ui_kit::context_menu::MenuItem;

use crate::{
    announce::wishlist_public,
    host::MenusHost,
    items::{act, copy},
    links::{sized, wishlist_article_url},
};

pub fn wishlist_add_items<H: MenusHost>(e: &Entity<H>) -> Vec<MenuItem> {
    vec![
        act(e, phoenix_i18n::t!("wishlist.discord_shop"), |a, _, cx| a.open_shop(cx)).with_icon("shop"),
        act(e, phoenix_i18n::t!("wishlist.nitro"), |a, _, cx| a.wishlist_add_nitro(cx)).with_icon("nitro"),
    ]
}

pub fn wishlist_more_items<H: MenusHost>(e: &Entity<H>, wishlist: Option<String>) -> Vec<MenuItem> {
    let ev = e.clone();
    vec![
        MenuItem::check(phoenix_i18n::t!("wishlist.public"), wishlist_public(), move |_, _, cx: &mut App| {
            let w = wishlist.clone().unwrap_or_default();
            ev.update(cx, |a, cx| a.set_wishlist_public(&w, !wishlist_public(), cx))
        })
        .with_subtext(phoenix_i18n::t!("wishlist.public_sub")),
        MenuItem::Separator,
        MenuItem::action(phoenix_i18n::t!("wishlist.learn_more"), None, |_, _, cx: &mut App| cx.open_url(&wishlist_article_url())).with_trailing("menu/open-link"),
    ]
}

pub fn mod_view_role_items<H: MenusHost>(host: &H, e: &Entity<H>, user: Id, guild: Id) -> Vec<MenuItem> {
    let has = host.member_roles(guild, user);
    let mut roles: Vec<&Role> = host.guild_roles(guild).iter().filter(|r| r.id != guild && !r.managed).collect();
    roles.sort_by_key(|r| -r.position);
    roles
        .into_iter()
        .map(|r| {
            let e = e.clone();
            let (role, on) = (r.id, has.contains(&r.id));
            MenuItem::check(r.name.clone(), on, move |_, _, cx: &mut App| e.update(cx, |a, cx| a.set_member_role(guild, user, role, !on, cx)))
        })
        .collect()
}

pub fn profile_items<H: MenusHost>(host: &H, e: &Entity<H>, user: Id, guild: Option<Id>) -> Vec<MenuItem> {
    let me = user == host.me().id;
    let mut items = Vec::new();
    if let Some(viewing_main) = host.profile_modal_view_main(user) {
        let key = if viewing_main { "profile.view_server_profile" } else { "profile.view_main_profile" };
        items.push(act(e, phoenix_i18n::t!(key), move |a, _, cx| a.toggle_profile_modal_view_main(user, cx)));
    } else if !host.profile_modal_open(user) {
        items.push(act(e, phoenix_i18n::t!("profile.view_full"), move |a, _, cx| a.open_full_profile(user, cx)));
    }
    items.push(act(e, phoenix_i18n::t!("profile.share_profile"), move |a, _, cx| a.share_profile(user, cx)));
    let bot = host.cached_user(user).is_some_and(|u| u.bot);
    if !me && !bot {
        let invites: Vec<MenuItem> = host
            .guilds()
            .iter()
            .filter(|x| Some(x.id) != guild)
            .map(|x| {
                let gid = x.id;
                act(e, x.name.clone(), move |a, _, cx| a.open_invite_people(gid, cx))
            })
            .collect();
        if !invites.is_empty() {
            items.push(MenuItem::submenu(phoenix_i18n::t!("menu.invite_to_server"), invites));
        }
    }
    items.extend(host.shop_look_item(e, user));
    if !me {
        items.push(MenuItem::Separator);
        let ign = if host.user_ignored(user) { "menu.unignore" } else { "menu.ignore" };
        items.push(act(e, phoenix_i18n::t!(ign), move |a, _, cx| a.request_ignore(user, cx)));
        if host.user_blocked(user) {
            items.push(act(e, phoenix_i18n::t!("friends.unblock"), move |a, _, cx| a.unblock_user(user, cx)));
        } else {
            let eb = e.clone();
            items.push(MenuItem::danger(phoenix_i18n::t!("menu.block"), None, move |_, _, cx: &mut App| {
                eb.update(cx, |a, cx| a.confirm_block(user, cx))
            }));
        }
        let er = e.clone();
        items.push(MenuItem::danger(phoenix_i18n::t!("profile.report_user"), None, move |_, _, cx: &mut App| {
            er.update(cx, |a, cx| a.report_user(user, guild, cx))
        }));
    }
    if host.synced().developer_mode {
        items.push(MenuItem::Separator);
        let mut copies = vec![copy(phoenix_i18n::t!("common.copy_user_id"), user.0.to_string())];
        copies.push(copy(phoenix_i18n::t!("profile.copy_profile_link"), format!("https://discord.com/users/{}", user.0)));
        if let Some(ImageRef::Url(u)) = host.cached_user(user).map(|u| &u.avatar) {
            copies.push(copy(phoenix_i18n::t!("profile.copy_avatar_link"), sized(u, 1024)));
        }
        if let Some(b) = host.profile(user).and_then(|p| p.banner.clone()) {
            copies.push(copy(phoenix_i18n::t!("profile.copy_banner_link"), sized(&b, 1024)));
        }
        items.push(MenuItem::submenu(phoenix_i18n::t!("profile.copy_user_info"), copies));
    }
    items
}

pub fn sound_items<H: MenusHost>(host: &H, e: &Entity<H>, sound: Id, guild: Option<Id>) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if let Some(g) = guild.filter(|g| g.0 != 0)
        && host.has_permission(Some(g), MANAGE_GUILD_EXPRESSIONS)
    {
        let section = phoenix_modals_ui::server_settings::section_index("menu.gs.soundboard");
        items.push(act(e, phoenix_i18n::t!("soundboard.menu_edit"), move |a, _, cx| a.open_server_settings(g, section, cx)));
    }
    if host.backend().premium_tier2() {
        let source_guild = guild.map_or(0, |g| g.0);
        let js = JoinSound { sound: sound.0, source_guild };
        if let Some(here) = host.selected_guild() {
            items.push(act(e, phoenix_i18n::t!("soundboard.menu_entrance_server"), move |a, _, cx| {
                a.save_settings(SettingsPatch::JoinSound(here.0, Some(js)), cx)
            }));
        }
        items.push(act(e, phoenix_i18n::t!("soundboard.menu_entrance_global"), move |a, _, cx| {
            a.save_settings(SettingsPatch::JoinSound(0, Some(js)), cx)
        }));
    }
    if guild.is_some_and(|g| g.0 != 0) {
        let url: gpui::SharedString = host.sound_url(sound).into();
        let name = format!("{}.mp3", sound.0);
        items.push(act(e, phoenix_i18n::t!("soundboard.menu_download"), move |a, _, cx| a.save_file_as(url.clone(), name.clone(), cx)));
    }
    if host.synced().developer_mode {
        items.push(copy(phoenix_i18n::t!("soundboard.menu_copy_id"), sound.0.to_string()));
    }
    items
}

pub fn boost_bar_items<H: MenusHost>(host: &H, e: &Entity<H>, guild: Id) -> Vec<MenuItem> {
    let on = host.backend().guild_boosts(guild).is_some_and(|(_, on)| on);
    let manage = host.has_permission(Some(guild), MANAGE_GUILD);
    let e = e.clone();
    vec![MenuItem::check(phoenix_i18n::t!("guild.boost_goal.enable"), on, move |_, _, cx: &mut App| {
        if !manage {
            return;
        }
        e.update(cx, |a, cx| a.set_boost_bar(guild, !on, cx))
    })]
}
