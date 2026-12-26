use gpui::{AnyElement, App, Context, Pixels, Point, SharedString, Window};
use phoenix_home_ui::{
    host::{FriendsHost, HomeHost},
    nitro::model::Cta,
    state::HomeView,
};

use crate::{
    app::PhoenixApp,
    assets::Icon,
    backend::BackendError,
    ui::home::data::{NavReply, NavRequest},
    model::{ChannelKind, Id, User},
    presence::Activity,
};

fn nitro_sku() -> u64 {
    crate::ui::extra_menus::NITRO_SKU.parse().unwrap_or_default()
}

impl HomeHost for PhoenixApp {
    fn run_nitro_cta(&mut self, cta: Cta, cx: &mut Context<Self>) {
        let page = match cta {
            Cta::Quests => return self.open_home_view(HomeView::Quests, cx),
            Cta::Shop => return self.open_home_view(HomeView::Shop, cx),
            Cta::VoiceVideo => crate::ui::settings::Page::VoiceVideo,
            Cta::Profiles => crate::ui::settings::Page::Profiles,
            Cta::Themes | Cta::AppIcons => crate::ui::settings::Page::Appearance,
        };
        crate::ui::settings::open(self, cx);
        if let Some(s) = self.settings.as_mut() {
            s.page = page;
        }
        cx.notify();
    }

    fn ensure_wishlist(&self, cx: &mut Context<Self>) {
        crate::ui::shop_page::ensure_wishlist(self, cx);
    }

    fn toggle_nitro_wish(&mut self, cx: &mut Context<Self>) {
        let sku = nitro_sku();
        let current = crate::ui::shop_page::wished(sku);
        self.blocked_write(crate::ui::shop_page::wishlist_write(sku, current.as_ref()), cx);
    }

    fn nitro_wish_state() -> (bool, bool) {
        (crate::ui::shop_page::wished(nitro_sku()).is_some(), crate::ui::shop_page::wishlist_empty())
    }

    fn ensure_quests(&self, cx: &mut Context<Self>) {
        crate::ui::quests_page::ensure_loaded(self, cx);
    }

    fn quest_premium_multiplier() -> Option<f64> {
        crate::ui::quests_page::premium_multiplier()
    }

    fn gifv(key: SharedString, src: SharedString, plays: bool, cx: &App) -> AnyElement {
        crate::ui::chat::video_player::gifv(key, src, SharedString::default(), plays, cx)
    }
}

impl FriendsHost for PhoenixApp {
    fn nav_request(
        &mut self,
        req: NavRequest,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<NavReply, BackendError>, &mut Context<Self>) + 'static,
    ) {
        PhoenixApp::nav_request(self, req, cx, done);
    }

    fn confirm_clear_pending(&mut self, count: usize, cx: &mut Context<Self>) {
        PhoenixApp::confirm_clear_pending(self, count, cx);
    }

    fn open_spam_requests(&mut self, cx: &mut Context<Self>) {
        PhoenixApp::open_spam_requests(self, cx);
    }

    fn side_panel_channel(&self) -> Option<Id> {
        self.chat.thread.as_ref().map(|t| t.thread.id)
    }

    fn side_panel_replied(&self) -> bool {
        let me = phoenix_backend::state::Slices::my_id(self);
        self.chat.thread.as_ref().and_then(|t| self.messages.get(&t.thread.id)).is_some_and(|e| e.msgs.iter().any(|m| m.author == me))
    }

    fn request_side_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        crate::ui::chat::panels::thread_panel(self, phoenix_theme::z(phoenix_forum_ui::thread_resize::saved()), cx)
    }

    fn close_side_panel(&mut self, cx: &mut Context<Self>) {
        crate::ui::chat::state::ChatActionsHost::close_thread(self, cx);
    }

    fn ensure_dm_profile(&self, user: Id, cx: &mut Context<Self>) {
        crate::ui::dm_profile_panel::ensure_profile(self, user, cx);
    }

    fn open_notice_dialog(title: SharedString, body: SharedString, ok: SharedString) {
        crate::actions::open_modal(
            crate::ui::modals::Modal::Form(crate::ui::modals::Form {
                title,
                subtitle: Some(body),
                fields: Vec::new(),
                choices: Vec::new(),
                choice: None,
                check: None,
                submit: ok,
                danger: false,
                on_submit: std::rc::Rc::new(|_, _, _, _| {}),
                preview: None,
                width: 440.,
            }),
            None,
        );
    }

    fn open_friend_row_menu(user: Id, at: Point<Pixels>, window: &mut Window) {
        crate::ui::extra_menus::open(crate::ui::extra_menus::Target::FriendRow(user), at, window);
    }

    fn open_user_menu(user: Id, at: Point<Pixels>, window: &mut Window) {
        crate::ui::user_menu::open(user, None, at, window);
    }

    fn open_discovery_servers() {
        crate::ui::discovery::open(crate::ui::discovery::Tab::Servers);
    }

    fn server_tag(tag: &(SharedString, Option<SharedString>)) -> gpui::Div {
        crate::ui::members::server_tag(tag)
    }

    fn activity_icon(a: &Activity) -> Option<&'static str> {
        crate::ui::members::activity_icon(a)
    }

    fn activity_text(a: &Activity) -> Option<SharedString> {
        crate::ui::members::activity_text(a)
    }

    fn status_emoji(token: &str, size: f32) -> gpui::Div {
        crate::ui::members::status_emoji(token, size)
    }

    fn channel_icon(kind: ChannelKind) -> Icon {
        crate::ui::sidebar::channel_icon(kind)
    }

    fn known_user(&self, id: Id) -> Option<&User> {
        self.users.get(&id)
    }

    fn all_activities(&self) -> Box<dyn Iterator<Item = (Id, &[Activity])> + '_> {
        Box::new(self.people.activities.iter().map(|(u, a)| (*u, a.as_slice())))
    }

    fn voice_channel_of(&self, user: Id) -> Option<Id> {
        self.channels
            .values()
            .filter(|c| {
                matches!(c.kind, ChannelKind::Voice | ChannelKind::Stage)
                    && c.voice_users.contains(&user)
                    && c.guild.and_then(|g| self.guilds.iter().find(|x| x.id == g)).is_some_and(|g| g.afk_channel != Some(c.id))
            })
            .map(|c| c.id)
            .min_by_key(|i| i.0)
    }

    fn open_dm_with(&mut self, user: Id, cx: &mut Context<Self>) {
        PhoenixApp::open_dm_with(self, user, cx);
    }

    fn fetch_stream_preview(&self, key: String, cx: &mut App) {
        crate::ui::voice_row::fetch_preview(self, key, cx);
    }

    fn stream_preview_allowed(&self, key: &str) -> bool {
        crate::ui::voice_row::preview_allowed(self, key)
    }

    fn watch_stream_from_sidebar(&mut self, key: String, cx: &mut Context<Self>) {
        crate::ui::voice_row::watch_from_sidebar(self, key, cx);
    }

    fn stream_preview_url(key: &str) -> Option<SharedString> {
        crate::ui::voice_row::preview_url(key)
    }

    fn stream_preview_loading(key: &str) -> bool {
        crate::ui::voice_row::preview_loading(key)
    }

    fn watching_stream(key: &str) -> bool {
        crate::voice::call::watching(key)
    }

    fn stream_empty_preview(light: bool) -> &'static str {
        crate::ui::call_view::stream_empty_preview(light)
    }

    fn active_now_width() -> f32 {
        let vw = crate::ui::title_bar::viewport_w_css();
        if vw <= 0. {
            return 360.;
        }
        crate::ui::title_bar::active_now_w(vw - crate::theme::m::SERVER_BAR_W - crate::ui::sidebar_resize::width())
    }

    fn deco_source(user: Option<&User>) -> Option<SharedString> {
        crate::ui::avatar_deco::source(user, None)
    }

    fn now() -> i64 {
        crate::demo_account::now()
    }

    fn since_short(start_ms: i64, now_s: i64) -> String {
        crate::ui::members::since_short(start_ms, now_s)
    }

    fn elapsed(start_ms: i64, now_s: i64) -> String {
        crate::ui::members::elapsed(start_ms, now_s)
    }

    fn mana_button(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>, primary: bool, md: bool) -> gpui::Stateful<gpui::Div> {
        crate::ui::profile::mana_button(id, label, primary, md)
    }
}
