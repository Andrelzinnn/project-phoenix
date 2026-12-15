# phoenix-captcha

Captcha challenge (hCaptcha) shown inside the window, like the official client's `showCaptchaAsync` modal.

## Contents

`lib.rs`: the modal (size `sm`, blue header wash, illustration, title and subtitle, the widget slot), the solver (`SOLVE_GATE`-serialized across concurrent challenges) installed as the global `phoenix_api::captcha` solver, the `CaptchaHost` trait, and `allow_navigation`. `web.rs` (feature `webview`, Windows and macOS): a transparent `wry` child webview that serves the same modal with the real hCaptcha widget while restricting navigation to the local embed URL and hCaptcha widget hosts.

## Flow

Any REST call that gets a 400 with `captcha_key` asks the global solver (`RestClient::raw_with`). The solver serializes concurrent prompts, serves the challenge page concurrently on `127.0.0.1` (with `431`/`413` header and body bounds via `phoenix_api::captcha::LocalPage`), shows the modal, waits for the token and the request is sent again with `X-Captcha-Key`, `X-Captcha-Rqtoken` and `X-Captcha-Session-Id`. Closing the modal cancels and the caller gets `Error::CaptchaRequired`.

Without the webview (Linux, or the feature off) the modal is drawn natively and the widget opens the challenge page in the browser.

## Dependencies

- Uses: `phoenix-api`, `phoenix-i18n`, `phoenix-theme`, `phoenix-ui-kit`, optional `wry`.
- Used by: `phoenix-app` (`install` in `app/init.rs`, `render` in `app/shell.rs`).

## Testing

Unit tests next to the code; the replay is tested in `phoenix-api` (`rest/auth.rs`) and in `phoenix-mock` (`!captcha` in a message). Builds go through the integrator (`phoenix-submit`).
