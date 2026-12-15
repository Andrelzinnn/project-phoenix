use gpui::{Context, Window};
use phoenix_backend::{
    backend::{Backend as _, BackendError, ReadyData},
    types::auth::{MfaSlide, RemoteAuthUpdate},
};

use crate::{
    host::LoginHost,
    state::{LoginUi, MfaFlow, QrState, clamp_code, next_backoff, qr_matrix},
};

pub fn ensure_qr<H: LoginHost>(app: &mut H, cx: &mut Context<H>) {
    if (!app.on_login_screen() && !app.login_ui().adding) || app.login().busy || app.login().mfa_step || app.login().account.is_some() || app.login_ui().register.is_some() || app.login_ui().qr != QrState::Idle {
        return;
    }
    let Some(fut) = app.backend().remote_auth() else {
        app.login_ui_mut().qr = QrState::Unavailable("QR login isn't available offline.".into());
        return;
    };
    app.login_ui_mut().qr = QrState::Connecting;
    cx.spawn(async move |this, cx| {
        let res = fut.await;
        let _ = this.update(cx, |this, cx| finish(this, res, cx));
    })
    .detach();
}

fn finish<H: LoginHost>(app: &mut H, res: Result<ReadyData, BackendError>, cx: &mut Context<H>) {
    match res {
        Ok(ready) => {
            app.login_ui_mut().qr = QrState::Idle;
            app.login_mut().error = None;
            app.finish_login(ready, cx);
        }
        Err(e) if e.0.is_empty() => {
            if !matches!(app.login_ui().qr, QrState::Unavailable(_)) {
                app.login_ui_mut().qr = QrState::Idle;
            }
        }
        Err(e) => {
            app.login_ui_mut().qr = QrState::Unavailable(e.user_message().to_owned());
            schedule_qr_retry(app, cx);
        }
    }
    cx.notify();
}

fn schedule_qr_retry<H: LoginHost>(app: &mut H, cx: &mut Context<H>) {
    let delay = next_backoff(app.login_ui_mut().qr_backoff_ms);
    app.login_ui_mut().qr_backoff_ms = delay;
    app.login_ui_mut().qr_retry_gen += 1;
    let generation = app.login_ui_mut().qr_retry_gen;
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(std::time::Duration::from_millis(delay)).await;
        let _ = this.update(cx, |this, cx| {
            if this.login_ui().qr_retry_gen == generation && matches!(this.login_ui().qr, QrState::Unavailable(_)) {
                this.login_ui_mut().qr = QrState::Idle;
                cx.notify();
            }
        });
    })
    .detach();
}

pub fn on_remote_auth<H: LoginHost>(app: &mut H, u: RemoteAuthUpdate, cx: &mut Context<H>) {
    app.login_ui_mut().qr = match u {
        RemoteAuthUpdate::Qr(url) => match qr_matrix(&url) {
            Some((modules, size)) => {
                app.login_ui_mut().qr_backoff_ms = 0;
                QrState::Code { url, modules, size }
            }
            None => QrState::Unavailable("Could not draw the QR code.".into()),
        },
        RemoteAuthUpdate::Scanned { username, avatar } => QrState::Scanned { name: username, avatar },
        RemoteAuthUpdate::Ended(Some(msg)) => QrState::Unavailable(msg),
        RemoteAuthUpdate::Ended(None) => return,
    };
    if matches!(app.login_ui().qr, QrState::Unavailable(_)) {
        schedule_qr_retry(app, cx);
    }
}

pub fn retry_qr<H: LoginHost>(app: &mut H, cx: &mut Context<H>) {
    app.backend().cancel_remote_auth();
    app.login_ui_mut().qr = QrState::Idle;
    cx.notify();
}

pub fn start_mfa<H: LoginHost>(app: &mut H, cx: &mut Context<H>) {
    app.backend().cancel_remote_auth();
    app.login_ui_mut().qr = QrState::Idle;
    app.login_mut().error = None;
    app.login_mut().mfa_step = true;
    let flow = MfaFlow::new(app.backend().mfa_options());
    let slide = flow.slide;
    app.login_ui_mut().mfa = flow;
    set_slide(app, slide, cx);
}

pub fn set_slide<H: LoginHost>(app: &mut H, slide: MfaSlide, cx: &mut Context<H>) {
    app.login_ui_mut().mfa.enter(slide);
    match slide {
        MfaSlide::Sms => send_sms(app, true, cx),
        MfaSlide::Backup => tick_backup(app, cx),
        _ => {}
    }
    cx.notify();
}

fn tick_backup<H: LoginHost>(app: &mut H, cx: &mut Context<H>) {
    let generation = app.login_ui_mut().mfa.generation;
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
            let more = this
                .update(cx, |this, cx| {
                    let flow = &mut this.login_ui_mut().mfa;
                    if flow.generation != generation || flow.slide != MfaSlide::Backup || flow.backup_wait == 0 {
                        return false;
                    }
                    flow.backup_wait -= 1;
                    cx.notify();
                    flow.backup_wait > 0
                })
                .unwrap_or(false);
            if !more {
                break;
            }
        }
    })
    .detach();
}

pub fn send_sms<H: LoginHost>(app: &mut H, initial: bool, cx: &mut Context<H>) {
    let generation = app.login_ui_mut().mfa.generation;
    if initial {
        app.login_ui_mut().mfa.sms_sending = true;
    }
    let fut = app.backend().send_mfa_sms();
    cx.spawn(async move |this, cx| {
        let res = fut.await;
        let _ = this.update(cx, |this, cx| {
            let flow = &mut this.login_ui_mut().mfa;
            if flow.generation != generation {
                return;
            }
            if initial {
                flow.sms_sending = false;
            }
            match res {
                Ok(phone) => flow.sms_phone = Some(phone.into()),
                Err(e) => flow.error = Some(e.user_message().to_owned().into()),
            }
            cx.notify();
        });
    })
    .detach();
}

pub fn sync<H: LoginHost>(app: &mut H, window: &mut Window, cx: &mut Context<H>) {
    if !app.login_mut().mfa_step || !app.login_ui_mut().mfa.pending_input {
        return;
    }
    app.login_ui_mut().mfa.pending_input = false;
    let placeholder = phoenix_i18n::t(app.login_ui_mut().mfa.slide.placeholder_key(), &[]);
    app.login_mut().mfa.update(cx, |s, cx| {
        s.set_value("", window, cx);
        s.set_placeholder(placeholder, window, cx);
        s.focus(window, cx);
    });
}

pub fn on_code_change<H: LoginHost>(app: &mut H, window: &mut Window, cx: &mut Context<H>) {
    let Some(max) = app.login_ui_mut().mfa.slide.max_len() else { return };
    let value = app.login().mfa.read(cx).value().to_string();
    if let Some(cut) = clamp_code(&value, max) {
        app.login_mut().mfa.update(cx, |s, cx| s.set_value(cut, window, cx));
    }
    if app.login_ui_mut().mfa.slide == MfaSlide::BackupAck {
        app.login_ui_mut().mfa.error = None;
    }
    cx.notify();
}

pub fn go_back<H: LoginHost>(app: &mut H, cx: &mut Context<H>) {
    app.backend().reset_mfa();
    app.login_mut().mfa_step = false;
    app.login_ui_mut().mfa = MfaFlow::default();
    app.login_mut().error = None;
    app.login_mut().busy = false;
    cx.notify();
}

pub fn webauthn<H: LoginHost>(app: &mut H, cx: &mut Context<H>) {
    app.login_ui_mut().mfa.error = Some(phoenix_i18n::t!("login.passkey_unavailable"));
    cx.notify();
}

pub fn submit_mfa<H: LoginHost>(app: &mut H, cx: &mut Context<H>) {
    let flow = &app.login_ui().mfa;
    if flow.submitting {
        return;
    }
    let code = app.login().mfa.read(cx).value().to_string();
    let Some((method, data)) = flow.slide.payload(&code) else { return };
    let generation = flow.generation;
    let fut = app.backend().login_mfa(method, data);
    app.login_ui_mut().mfa.submitting = true;
    app.login_ui_mut().mfa.error = None;
    cx.notify();
    cx.spawn(async move |this, cx| {
        let res = fut.await;
        let _ = this.update(cx, |this, cx| {
            match res {
                Ok(ready) => {
                    this.login_mut().mfa_step = false;
                    *this.login_ui_mut() = LoginUi::default();
                    this.backend().cancel_remote_auth();
                    this.finish_login(ready, cx);
                }
                Err(e) if this.login_ui().mfa.generation == generation => {
                    if let Some(status) = e.account_status() {
                        this.backend().reset_mfa();
                        this.login_mut().mfa_step = false;
                        this.login_ui_mut().mfa = MfaFlow::default();
                        this.enter_account_status(status, cx);
                    } else {
                        this.login_ui_mut().mfa.submitting = false;
                        this.login_ui_mut().mfa.error = Some(e.user_message().to_owned().into());
                    }
                }
                Err(_) => {}
            }
            cx.notify();
        });
    })
    .detach();
}
