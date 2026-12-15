pub use phoenix_login_ui::gate::*;
pub use phoenix_login_ui::text::violation_text;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::{app::PhoenixApp, auth::gate, backend::AccountStatus, mock::MockBackend};

    fn login(app: &mut PhoenixApp, who: &str, window: &mut gpui::Window, cx: &mut gpui::Context<PhoenixApp>) {
        app.login.email.update(cx, |s, cx| s.set_value(who, window, cx));
        app.login.password.update(cx, |s, cx| s.set_value("pw", window, cx));
        app.submit_login(window, cx);
    }

    #[gpui::test]
    fn new_location_code_authorizes_then_logs_in(cx: &mut gpui::TestAppContext) {
        let backend = Arc::new(MockBackend::synchronous());
        cx.update(gpui_component::init);
        let window = cx.add_window(|w, cx| PhoenixApp::new(backend.clone(), w, cx));
        window.update(cx, |app, window, cx| login(app, "location@phoenix.demo", window, cx)).unwrap();
        cx.run_until_parked();
        window
            .update(cx, |app, window, cx| {
                assert_eq!(app.login.account, Some(AccountStatus::PhoneAuthorization));
                assert!(app.login.error.is_none());
                gate::submit_phone(app, "000000".into(), window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |app, window, cx| {
                assert_eq!(app.login_ui.phone.error.as_deref(), Some("Invalid verification code"));
                assert_eq!(app.login.account, Some(AccountStatus::PhoneAuthorization));
                gate::submit_phone(app, "123456".into(), window, cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |app, _, _| {
                assert_eq!(app.login.account, None);
                assert!(app.screen != crate::app::Screen::Login);
            })
            .unwrap();
    }

    #[gpui::test]
    fn cancel_keeps_the_typed_login(cx: &mut gpui::TestAppContext) {
        let backend = Arc::new(MockBackend::synchronous());
        cx.update(gpui_component::init);
        let window = cx.add_window(|w, cx| PhoenixApp::new(backend.clone(), w, cx));
        window.update(cx, |app, window, cx| login(app, "location@phoenix.demo", window, cx)).unwrap();
        cx.run_until_parked();
        window
            .update(cx, |app, _, cx| {
                gate::cancel_phone(app, cx);
                assert_eq!(app.login.account, None);
                assert_eq!(app.login.email.read(cx).value().as_ref(), "location@phoenix.demo");
            })
            .unwrap();
    }

    #[gpui::test]
    fn suspended_login_opens_the_safety_hub_and_log_in_goes_back(cx: &mut gpui::TestAppContext) {
        let backend = Arc::new(MockBackend::synchronous());
        cx.update(gpui_component::init);
        let window = cx.add_window(|w, cx| PhoenixApp::new(backend.clone(), w, cx));
        window.update(cx, |app, window, cx| login(app, "suspended@phoenix.demo", window, cx)).unwrap();
        cx.run_until_parked();
        window
            .update(cx, |app, window, cx| {
                assert_eq!(app.login.account, Some(AccountStatus::Suspended));
                let gate::HubState::Ready(hub) = &app.login_ui.suspended.hub else { panic!("hub not loaded") };
                assert_eq!(hub.state, 500);
                let (active, _) = hub.split(chrono::Utc::now());
                let id = active[0].id;
                assert!(!active[0].appealed);
                gate::toggle(app, 0, cx);
                gate::more(app, 0, 4, cx);
                assert_eq!(app.login_ui.suspended.shown(0, 4), 4);
                gate::open_detail(app, id, cx);
                gate::let_us_know(app, window, cx);
                assert_eq!(app.login_ui.suspended.appeal.as_ref().map(|a| a.step), Some(gate::AppealStep::SpeedBump));
                assert!(app.login_ui.suspended.appeal.as_ref().is_some_and(|a| a.note.is_some()));
                gate::appeal_back(app, cx);
                assert!(app.login_ui.suspended.appeal.is_none());
                assert_eq!(app.login_ui.suspended.detail, Some(id));
                gate::let_us_know(app, window, cx);
                gate::appeal_next(app, cx);
                gate::select_signal(app, gate::SOMETHING_ELSE, window, cx);
                let note = app.login_ui.suspended.appeal.as_ref().and_then(|a| a.note.clone()).unwrap();
                note.update(cx, |s, cx| s.set_value("context", window, cx));
                assert_eq!(app.login_ui.suspended.appeal.as_ref().unwrap().note_text(cx), "context");
                gate::select_signal(app, 2, window, cx);
                assert_eq!(app.login_ui.suspended.appeal.as_ref().unwrap().note_text(cx), "");
                gate::toggle_note(app, cx);
                assert!(app.login_ui.suspended.appeal.as_ref().unwrap().editing_note);
                gate::appeal_next(app, cx);
                assert_eq!(app.login_ui.suspended.appeal.as_ref().map(|a| a.step), Some(gate::AppealStep::Confirm));
                gate::appeal_next(app, cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |app, window, cx| {
                let appeal = app.login_ui.suspended.appeal.clone().expect("appeal open");
                assert_eq!((appeal.step, appeal.signal, appeal.error), (gate::AppealStep::Sent, Some(2), None));
                assert!(gate::violation(app, appeal.violation).is_some_and(|v| v.appealed));
                gate::appeal_next(app, cx);
                assert!(app.login_ui.suspended.appeal.is_none());
                gate::close_detail(app, cx);
                assert!(app.login_ui.suspended.detail.is_none());
                gate::close_suspended(app, window, cx);
                assert_eq!(app.login.account, None);
                assert!(app.login.email.read(cx).value().is_empty());
                assert_eq!(app.login_ui.suspended.hub, gate::HubState::Loading);
            })
            .unwrap();
        window.update(cx, |app, window, cx| login(app, "suspended-expired@phoenix.demo", window, cx)).unwrap();
        cx.run_until_parked();
        window
            .update(cx, |app, _, _| {
                assert_eq!(app.login.account, Some(AccountStatus::Suspended));
                assert_eq!(app.login_ui.suspended.hub, gate::HubState::Expired);
            })
            .unwrap();
    }

    #[gpui::test]
    fn suspended_account_behind_mfa_opens_the_safety_hub(cx: &mut gpui::TestAppContext) {
        let backend = Arc::new(MockBackend::synchronous());
        cx.update(gpui_component::init);
        let window = cx.add_window(|w, cx| PhoenixApp::new(backend, w, cx));
        window.update(cx, |app, window, cx| login(app, "suspended-mfa@phoenix.demo", window, cx)).unwrap();
        cx.run_until_parked();
        window
            .update(cx, |app, window, cx| {
                assert!(app.login.mfa_step);
                app.login.mfa.update(cx, |s, cx| s.set_value("123456", window, cx));
                crate::auth::submit_mfa(app, cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |app, _, _| {
                assert!(!app.login.mfa_step);
                assert!(app.login_ui.mfa.error.is_none());
                assert_eq!(app.login.account, Some(AccountStatus::Suspended));
                assert!(matches!(app.login_ui.suspended.hub, gate::HubState::Ready(_)));
            })
            .unwrap();
    }
}
