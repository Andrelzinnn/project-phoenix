use gpui::{AnyElement, Context, Window};
use phoenix_backend::{backend::ReadyData, types::auth::MfaSlide};
use phoenix_host::AppHost;

use crate::{
    accounts::AccountsProps,
    state::{LoginForm, LoginUi},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginAction {
    Submit,
    ReturnToLogin,
    RestoreAccount,
    RetryQr,
    MfaBack,
    MfaSlide(MfaSlide),
    MfaSubmit,
    MfaWebauthn,
    MfaResendSms,
    PhoneResend,
    PhoneCancel,
    CloseSuspended,
    LoadHub,
    ToggleList(usize),
    More(usize, usize),
    OpenDetail(u64),
    CloseDetail,
    CloseAppeal,
    LetUsKnow,
    AppealNext,
    AppealBack,
    SelectSignal(u8),
    ToggleNote,
    AddAccount,
    AddAccountBack,
    AddAccountClose,
    SwitchTo(u64),
    LeaveDemo,
    LogOut,
    Register(crate::register::RegisterAction),
}

pub trait LoginHost: AppHost {
    fn login(&self) -> &LoginForm;
    fn login_mut(&mut self) -> &mut LoginForm;
    fn login_ui(&self) -> &LoginUi;
    fn login_ui_mut(&mut self) -> &mut LoginUi;
    fn login_action(&mut self, action: LoginAction, window: &mut Window, cx: &mut Context<Self>);
    fn standing_card(&self, state: u64) -> AnyElement;
    fn scanned_avatar(&self, url: &str, size: f32) -> AnyElement;
    fn time_ago(&self, secs: i64) -> String;
    fn accounts(&self) -> AccountsProps;
    fn demo_badge(&self) -> AnyElement;
    fn on_login_screen(&self) -> bool;
    fn finish_login(&mut self, ready: ReadyData, cx: &mut Context<Self>);
    fn enter_account_status(&mut self, status: phoenix_backend::backend::AccountStatus, cx: &mut Context<Self>);
}
