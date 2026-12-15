# Login page and QR block (28/11)

Reference: the desktop client logged out on purpose (user decision, 28/11) and measured over CDP at 1280×700 CSS px,
dpr 1.5; same DOM as `https://discord.com/login` rendered in an isolated headless Chromium (temporary profile, no input).
Modules: `785161` (QR login, `useAuthWebsocket`), `141979` (`qrLogin_FDXpbQ` classes), `498206` (`authBox_rN1Ls3`),
`534373` (`characterBackground__dBQf7`), `68281` (`mainLoginContainer_8bJOD9`), field status `715965`; CSS
`461123.05982d946ffe8c79.css`, `332923.8b5cb2a40c7316db.css`, `448400.3c21419a2f308049.css`. Assets are loaded at runtime
from the CDN, never committed: artwork `d8680b1c1576ecc8.svg` (1440×900, `xMinYMin slice`), logo `131c318dd45b7aa4.svg`
(124×24 at 48,48), QR center `dd05fd1ea37e7747.png` (50×50).

| Point | Client | Phoenix | State |
|---|---|---|---|
| Background | `<img class=artwork>` fixed, full window, SVG `slice` | `img(ARTWORK)` cover, gradient fallback while loading | ✅ |
| Logo | `logoWithText` 124×24 at left 48, top 48 | same | ✅ |
| Card | `authBoxExpanded` 784 wide, padding 32, `--modal-background`, radius 8, shadow `0 2px 10px rgba(0,0,0,.2)`, centered | same | ✅ |
| Columns | form 416, gap 64, QR 240, both vertically centered (374 high) | same | ✅ |
| Title / subtitle | 24/32 semibold `text-strong`; 16/20 `text-default`, mt 8; block mt 20 | same | ✅ |
| Labels | `body-md/medium` 16/20 `text-strong`, sentence case (no more uppercase), `*` in `text-feedback-critical` ml 4, mb 8 | same, `^upper` removed from the mappings | ✅ |
| Inputs | e-mail 44 high (`input_b-mzk1`: 16 px text, padding-inline 10), password 40 high (`md_0PLWhS` = `--control-input-height-md`, `input_0PLWhS` padding-inline 12, `hasTrailing` end padding 4) with an eye button 32 (icon 16, `EyeIcon` / `EyeSlashIcon`); bg `input-background-default`, 1 px `input-border-default`, radius 8, hover `input-border-hover`, focus `input-border-active` + 2 px inset outline | same; the gpui `Input` no longer adds its own 12 px padding and 14 px text (30/11: the text sat 24 px from the edge, user report), the eye toggles the mask | ✅ |
| Field error | under the control, gap 4: `CircleErrorIcon` xs + `body-xs/normal` `text-feedback-critical`; error colors on the field | same (`login`/`email` and `password` keys, 988dfc04) | ✅ |
| Forgot / button / footer | link 14/18 `text-link` mt 4 mb 20; primary button 40 high, radius 8, 1 px `rgba(255,255,255,.08)`, 16/20 medium, mb 8; « Need an account? » 14/16 `text-muted` + link, mt 4 | same (`login-forgot` and `addacct-forgot` open `https://discord.com/login` in the browser) | ✅ |
| Token login | not in the client | Phoenix link kept under the footer | ➖ Phoenix only |
| QR box | `qrCodeContainer` 176×176 white, radius 4, padding 8, mb 32; QR level M, 37 modules on 160 px, no quiet zone, `image-rendering: pixelated`; logo 50×50 centered | same; level M (was L), modules painted on 160 px (was floored cells and a 28 px app icon on a white tile) | ✅ |
| QR text | 24/32 semibold `text-strong` « Se connecter avec un code QR » (2 lines in 240); `body-md/normal` with bold « application mobile Discord »; « Ou connecte-toi avec une clé d'accès » 14/18 link in a padding-8 stack | same (`Qq+A6i ^bold`, `/kpMDt`) | ✅ (clicking `qr-passkey` shows `login.passkey_unavailable`; WebAuthn ❌, see below) |
| Loading | `INITIALIZING`: wandering cubes inside the white box | same (`spinner::spinner`) | ✅ |
| Failure / expiry | no error state: socket close, timeout or failure go back to `INITIALIZING` and reconnect with backoff 1.5 s → 30 s; mobile cancel reconnects at once | same: `Unavailable` shows the spinner and retries (`next_backoff`); the raw error text and « Retry » are gone | ✅ |
| Scanned | `PENDING_TICKET`: avatar 120 (mobile online status), « Regarde ton téléphone ! », « Connexion en tant que {username} », « Ce n'est pas moi, recommencer » `brand-500` mt 16 | avatar 120 from the decrypted user record (default avatar when none), texts and start over | ✅ mobile online status at 120 (24×36 icon in a rounded cut-out, `members::mobile_avatar_at`, client `status: ONLINE, isMobile: true`) |
| Logging in | `PENDING_LOGIN` / `FINISH`: wandering cubes | spinner while the ticket is exchanged | ✅ |

# Login: multi-factor authentication (A2F)

Reference: client JS of 2026-11 (main bundle `web.b63d846b329d6470.js`, chunk 220813 `cf6841236b599214.js` = MFASlides,
chunk `2c265dc1fd64ed7d.js` = login view, fetched by GET from the CDN), CSS `715528.efaa5bc3830d24bf.css` (`*_b5g7JS`)
and `332923.8b5cb2a40c7316db.css` (`authBox_rN1Ls3`), strings from `en-US` / `fr` bundles. No real login was made:
everything is checked against a local HTTP server (phoenix-api tests) and the MockBackend.

## Flow

| Point | Client | Phoenix | State |
|---|---|---|---|
| `POST /auth/login` → `mfa: true` | `LOGIN_MFA_STEP` keeps `ticket`, `totp`, `sms`, `backup`, `webauthn` (challenge), `login_instance_id` | `LoginResponse::MfaRequired` (+ `login_instance_id`), no error line | ✅ |
| Methods order | `ea()`: webauthn, totp, backup, sms; first slide = `methods[0]`, else `select` | `MfaOptions::methods`, `MfaFlow::new` | ✅ |
| Validation | `loginMFAv2`: `POST /auth/mfa/{totp,sms,backup,webauthn}` body `{code, ticket, login_source, gift_code_sku_id, login_instance_id}` | `RestClient::login_mfa` (was: backup sent to `/auth/mfa/totp`) | ✅ |
| Token | `LOGIN_SUCCESS` | `connect(.., remember = true)`, keyring like the password login | ✅ |
| SMS | slide mount sends `POST /auth/mfa/sms/send {ticket}`; subtitle « Sending... » then « We've sent a message to {phone}… »; « Resend SMS? » button | `auth::send_sms` on entering the slide, resend button | ✅ (never sent for real) |
| Backup code | warning slide « Slow down! Are you sure? », 10 s countdown (bold number), then « I'm sure, use a backup code » → code slide; `-` removed before sending | `MfaSlide::Backup` / `BackupAck`, `BACKUP_WAIT` | ✅ |
| Limits | TOTP `maxLength 6`, confirm only at 6; SMS `maxLength 10`, confirm at 6; backup `maxLength 11`, confirm from 8 | `MfaSlide::max_len`, `can_submit`, `clamp_code` (a paste is cut like the browser `maxLength`) | ✅ |
| Enter | form submit, blocked while Confirm is disabled | PressEnter → `submit_mfa`, ignored if `payload` is `None` | ✅ |
| Focus | input focused when its slide is ready | `auth::sync` focuses on slide change | ✅ (no slide animation) |
| Back | header close button → `LOGIN_RESET` (back to the e-mail form, new QR) | `auth::go_back`, `Backend::reset_mfa` | ✅ |
| Errors | `e.body?.message ?? e.message` under the field: « Invalid two-factor code » (60008), expired ticket (60006, server text), rate limit, captcha via the HTTP layer | `account::mfa_err`: server message; 429 and captcha as for the password login; otherwise « An error occurred. Please try again. » | ✅ (captcha: Phoenix cannot show hCaptcha, explicit message) |
| Security key | slide with « Authenticate with a passkey or security key »; `navigator.credentials.get` with the challenge, then `/auth/mfa/webauthn` | slide and button shown; click shows `login.passkey_unavailable` (« Passkey sign-in isn't supported here yet. Use your email and password or QR code. ») | ❌ WebAuthn (CTAP2/FIDO over hidraw, or a platform authenticator) not implemented |
| QR login | no MFA (the phone already authenticated) | unchanged; QR socket closed while the MFA box is shown and reopened after « back », like the client unmount | ✅ |

## Visual values

- Box: `AuthBox` with `style={padding:0}`: width 480, `--modal-background`, `--radius-sm` 8 px, `--legacy-elevation-high`
  `0 2px 10px 0 black 20%`. The 784 px login box is replaced, as in the client `switch(loginStatus)`.
- `.header_b5g7JS`: padding 24 24 0; vertical stack gap 8: title `heading-xl/semibold` `text-strong`
  « Multi-Factor Authentication », optional subtitle `heading-lg/semibold`.
- `.closeButton_b5g7JS`: absolute, top 12, inline-end 12 (icon-only `XLargeIcon`, 40 px, icon 20).
- `.content_b5g7JS`: flex column, padding 24. `.error_b5g7JS`: margin-top 8, `body-sm/normal`, `text-feedback-critical`.
- `.footer_b5g7JS`: padding 0 24 24. `ButtonGroup fullWidth` gap 8; it turns vertical when a label overflows, which is
  the case for « Verify with something else » / « Vérifier avec autre chose » next to « Confirm » at 432 px, so Phoenix
  always stacks the buttons (secondary first, as in the DOM order).
- `.listItemContainer_b5g7JS`: full width, `--background-base-low`, 1 px `--border-subtle`, radius 8, margin-bottom 8,
  padding-inline-start 8, hover `--interactive-background-hover`, active `--interactive-background-active`;
  text `body-md/semibold` margin-start 8; arrow `ChevronSmallRightIcon` 20, `--interactive-text-default`, height 50,
  margin-inline auto 16.
- Strings: `saHocI`, `XQaT+8`, `Tot4EC`, `cY+Oob`, `HZPBOd`, `tARzgo`, `C/ZAw/`, `fZSi1D`, `c5J7O0`, `Nixbli`, `tsWkAE`,
  `GK/Qfd`, `oyjspn`, `LQdCQE`, `8r6h7+`, `ZF29L6`, `Xr3Eks`, `xSCvBf`, method labels `gTH4Dp` `nXKmyf` `ZbVwZW` `vhSRKf`
  (en-US and fr, keys `login_mfa.*`). The English SMS text has two spaces after the number; HTML shows one.

## Not reproduced

- The `Slides` transition between slides (width 100 %, spring); slides switch instantly.
- `B.M` (module 532446, not in the cache) wrapping the SMS field and « Resend SMS? »: drawn as a row, button aligned
  to the bottom of the field. To check when the module is available.
- Button `loading` uses the Phoenix three-dot spinner.
- No dump of the real screen: it cannot be opened without logging out of the user's account.

## Tests

- `phoenix-api` `rest::auth::tests`: login → MFA shape, TOTP / SMS / backup routes and bodies, SMS send, 60008 / 60006 /
  captcha errors, against a local HTTP server.
- `phoenix-app` `auth::tests` (order, limits, payloads, slide reset), `discord_backend::account::mfa_tests`
  (error texts), `mock::tests::mock_mfa_walks_the_login_flow`.
- Demo renders: `views out.png dark login-mfa|login-mfa-select|login-mfa-backup|login-mfa-sms|login-mfa-error|...`
  (accounts `totp@phoenix.demo`, `mfa@phoenix.demo`, `sms@phoenix.demo`, `key@phoenix.demo`; code `123456`, backup
  `abcd1234`).

## Password login errors, captcha and QR (28/11)

Measured in the cached `web.55063002a61599e3.js` (`AuthenticationActionCreators.login`, `interceptResponse`, captcha
helper `extractCaptchaPropsFromResponse`):

- `POST /auth/login` body is `{login, password, undelete, login_source, gift_code_sku_id}` with `oldFormErrors: true`.
  Phoenix already sent exactly this. The « Corps de formulaire non valide » the user saw was the server's localized
  top-level `message` of a 50035 (`Invalid Form Body`). The real reason sits in `errors.login._errors[0].message` and
  `errors.password._errors[0].message` (`INVALID_LOGIN`, « Identifiant ou mot de passe invalide. »), which the client
  shows next to each field. ✅ Phoenix now reads those per field (`ApiErrorBody::field_error`, `login_err`), red
  label + `--border-feedback-critical` border (`.inputError_rN1Ls3`), and only falls back to the message when there is
  no field error.
- Logged-out requests carry `X-Fingerprint` from `GET /experiments` (`fingerprint` field). ✅ `Inner::unauth_rest()` fetches and reuses the same `X-Fingerprint` across the entire pre-session flow (`/auth/login`, MFA, phone 70007, suspended Safety Hub, and QR remote auth), clearing it on session start, `reset_mfa`, or `logout`.
- Captcha: any `400` with `captcha_key` is answered by the client with the hCaptcha modal
  (`captcha_service`, `captcha_sitekey`, `captcha_session_id`, `captcha_rqdata`, `captcha_rqtoken`,
  `should_serve_invisible`), then the same request is replayed with `X-Captcha-Key`, `X-Captcha-Rqtoken`,
  `X-Captcha-Session-Id`. ✅ Phoenix serves a one-off page on `127.0.0.1:<random>/<uuid>` with the hCaptcha widget
  (rqdata via `hcaptcha.setData`), opens it in the system browser, takes the token back and replays the request (up to
  3 times) for `/auth/login` and `/users/@me/remote-auth/login` (QR). hCaptcha `checksiteconfig` accepts host
  `127.0.0.1` for Discord's sitekey (`localhost` is refused, so the page uses the IP). Not verified end to end: Discord
  may still reject a token solved on another host; the user tests it.
- No raw `Debug` on screen any more: captcha, rate limit, network and QR failures use `login.*` strings.
- Card: `.authBox_rN1Ls3` `--modal-background`, radius 8 (`--radius-sm`), padding 32, `.authBoxExpanded` 784 px.
  ❌ The login route's own chunk (form layout, background art) is not in the cache (the user is logged in), so the
  rest of the page keeps its earlier layout.
- Tests: `rest::auth::tests` (fingerprint, captcha replay headers, 50035 field errors, QR ticket retry),
  `captcha::tests` (escaping, local page round trip), `account::mfa_tests::invalid_form_body_*`.
  Demo: `views out.png dark login-invalid`.

### 28/11 evening pass

- Artwork: the client `img.artwork__dBQf7` is `object-fit: fill` over the viewport (headless `/login` at 1280×700 and 1600×900), so it stretches instead of covering; Phoenix now uses `ObjectFit::Fill`.
- Window buttons: `title_bar::login_bar` draws them in the app; the `views` example did not force client decorations, so login renders lacked them. It now does for `login*` scenes.
- Token link (user decision 28/11): not in the card, so the card matches the client. Ctrl+Shift+T on the login screen opens the token form (same binding as the main screen's group DM shortcut); « Se connecter avec un e-mail » shows only inside that form to go back.
- Passkey: the client calls `POST /auth/passwordless/start` → `{challenge, ticket}`, runs `navigator.credentials.get` (desktop: native `discord_webauthn` module, absent from the Linux install, so Chromium WebAuthn), then `POST /auth/conditional/finish {credential, ticket}`. On Linux a native client can only reach USB/NFC security keys over CTAP2 (hidraw); platform passkeys and phone hybrid (BLE caBLE) are not available. Not implemented; the link stays.

## Error states and QR, second pass (30/11)

Source: login view `m4_341010.js` (`switch(loginStatus)`, `i1`, callbacks `V`/`X`/`Y`), `AuthenticationActionCreators.login`
in `web.b63d846b329d6470.js`, QR module `785161`, strings from `en-0efc5a06ee614ee1.js` / `d54739dcc9f167ef.js`. Checked with
the MockBackend and unit tests only, no real login request.

| State | Client | Phoenix | State |
|---|---|---|---|
| Wrong password / unknown account | same 50035 `INVALID_LOGIN` on `login` and `password` (the API does not tell them apart) | field errors | ✅ |
| New login location (e-mail) | 50035 field error `ACCOUNT_LOGIN_VERIFICATION_EMAIL` under the e-mail field | field error | ✅ (`login_states_follow_the_client`) |
| 2FA required / wrong code | `MFA_STEP`; 60008 under the field | see the MFA section | ✅ |
| Captcha | hCaptcha then replay | local page then replay | ✅ |
| Rate limit | `retry_after` | `login.rate_limited` | ✅ |
| Network | request failure | `login.network_error` | ✅ |
| Disabled (20013) / scheduled for deletion (20011) | `i1`: card 480, title `j3rC+U` / `ZFWofo`, subtitle `6eNTWe` / `pCBti+`, full-width « Return to Login » (`JhDw5o`, `loginReset` clears both fields), « Change your mind? Restore Account » (`js2rr5`) that replays the login with `undelete: true`; QR column not shown | `AccountStatus`, `ui::login::account_status`, `restore_account` sends `undelete: true`, `return_to_login` clears the fields, QR socket closed meanwhile | ✅ (margins title 8 / subtitle 20 / link 4 from the `cWXVcV` margin helpers, inferred) |
| Phone IP authorization (70007) | `PHONE_IP_AUTHORIZATION`: form `952116` (see below), `verifyPhone` + `authorizeIPAddress` then the same login again | `ui::login_gate::phone_form`, `auth::gate` | ✅ (30/11, see below) |
| Suspended user (`suspended_user_token`) | `LOGIN_SUSPENDED_USER` → route `/account-standing`, `SuspendedUserSafetyHubPage` | `ui::login_gate::suspended_page` | ✅ (30/11, see below; appeal modal ✅, see « Appeal » below) |
| QR expiry | server closes the socket (`timeout_ms` only logged), client reconnects with backoff 1.5 s → 30 s; `cancel` restarts | same | ✅ |

Demo: `views out.png dark login-disabled|login-deletion` (`disabled@phoenix.demo`, `deleted@phoenix.demo`; « Restore Account » logs in).

## New login location by phone and suspended account (30/11)

Sources: login view `m4_341010.js` (`case PHONE_IP_AUTHORIZATION`, callbacks `W` = `handleIPAuthorize`, `z` =
`handleResendCode`, `M` = `loginReset`), main bundle `web.4d3b6015e03beace.js` (`AuthenticationActionCreators.login` catch,
`verifyPhone`, `resendCode`, `authorizeIPAddress`, `CLOSE_SUSPENDED_USER`, routes `VERIFY_PHONE` / `RESEND_PHONE` /
`AUTHORIZE_IP` / `SAFETY_HUB_SUSPENDED`), form module `952116` (menus-a dump `1f68e3bb94ea39b8.js`), code input module `13008`
(CDN chunk `cbd453a156cb3bca.js`, chunk 989545), suspended page `187686` (`791932b9ee1a271e.js`), standing panel `37380`
(`955f8484886e96b9.js`), safety hub fetch `308645` and lists `985481` (`5e13100faa0b9ee1.js`), CSS `391839dced060a99.css`
(`*_urGCPP`), `a2e0b1d3e3652d2c.css` (`*_v0Hfhf`, `*_tVJ6Al`, `*_jnOVoy`), inline notice `*_0v8Ae1`, margins `221851`
(`marginBottom8_cWXVcV`), strings from `c30ca8ac7df748ab.js` (en) / `0b30c1ba36f2f9a4.js` (fr). All chunks fetched by GET from
the CDN. No real login: checked with phoenix-api tests on a local HTTP server, the MockBackend and the `views` demo.

### Phone code (70007)

| Point | Client | Phoenix | State |
|---|---|---|---|
| Trigger | `POST /auth/login` error code 70007 (`PHONE_VERIFICATION_REQUIRED`) with a password → `LOGIN_PHONE_IP_AUTHORIZATION_REQUIRED` | `AccountStatus::PhoneAuthorization` | ✅ |
| Box | `AuthBox` (480, padding 32) `tag=form`; vertical flex: title `w55Oco` (`marginBottom8`), subtitle `CfRZBj` with the `$link` « Resend Code » | `login_gate::phone_form` | ✅ |
| Code | `13008`: 6 one-character inputs, a spacer after the third, digits only (`keyDown` blocks other keys but arrows / backspace), backspace on an empty box goes back, first box autofocused, `onSubmit` as soon as the 6 boxes hold digits | one hidden input drawn as 6 boxes, `gate::digits` keeps 6 ASCII digits, submit on the 6th | ✅ behaviour; ⚠ box size, gap and spacer width inferred (40×48, margin 4, spacer 16, font 24): CSS module `835624` is in none of the 718 lazy CSS files nor the login page CSS |
| Submit | `POST /phone-verifications/verify {phone: login, code}` with `X-Fingerprint` → `{token}`, `POST /auth/authorize-ip {token}`, then `handleLogin()` with the same e-mail and password | `RestClient::verify_phone`, `authorize_ip`, `submit_login` | ✅ |
| Resend | `POST /phone-verifications/resend {phone: login}` with `X-Fingerprint`, result ignored | `gate::resend` | ✅ |
| Error | `e.body.message` under the code (`body-sm/normal`), nothing when there is no message | `phone_err`, red 14/18 line | ✅ (the error class `z3` of `128468` is not in the cache either, margin 8 inferred) |
| Cancel | secondary full-width « Cancel » (`ETE/oC`) → `loginReset`: back to the login form, e-mail and password kept | `gate::cancel_phone` | ✅ |

### Suspended account

| Point | Client | Phoenix | State |
|---|---|---|---|
| Trigger | any login (password, MFA, passkey) error whose body has `suspended_user_token` → `LOGIN_SUSPENDED_USER`, checked before the error code | `login_err`, `keep_suspended` (token kept in memory only), and `submit_mfa` routing `e.account_status()` via `LoginHost::enter_account_status` (mock `suspended-mfa@phoenix.demo`, test `suspended_account_behind_mfa_opens_the_safety_hub`) | ✅ |
| Page | `container_urGCPP` (`--background-base-low`, column, centered, top padding = title bar) with the nagbar then `pageContainer_urGCPP` (max 740, padding 64 40 80, gap 32, scroll) | `suspended_page` | ✅ |
| Nagbar | `$T` DANGER: `MG+Bzb` (body-md, `text-overlay-light`) + « Learn More » (`9JceHN`) to `support.discord.com/hc/articles/18210965981847`; hidden when the age check is `VERIFIED` | same, no close button | ✅ (age-check states not built, see below) |
| Standing | `37380` card: avatar 80 in the 92 circle (no current user, so the default avatar), « Your account is suspended », health bar | `settings::nested::standing_card` shared with Settings › Account Standing | ✅ |
| Data | `POST /safety-hub/suspended/@me {token}`: `classifications` + `guild_classifications`, `account_standing.state` | `RestClient::suspended_safety_hub`, `Backend::suspended_hub` | ✅ |
| Violations | sorted by id time, newest first; active = `max_expiration_time > now`; two dropdowns (`dropdown_tVJ6Al`, header 40 icon box `WarningIcon`, `IeV2oY` / `fZAHBT` count, `XJ2YVR` / `SzGV0g`, caret 18); 3 shown, « See {n} more » adds up to 3; row: « NEW » badge under 24 h (brand border) else `moment().to()`; `QY4g5t` / `Lb0HVv` (owner, `member_type` 1) / `rmpEPD` with the description bold; empty texts `reLFaV` + `ERdH1o`, `RV3AXf` | `violations`, `violation_row`, `SuspendedHub::split`, `SuspendedView` paging | ✅ (trophy art of the empty state not drawn) |
| Fetch failure | DANGER nagbar `TDRvqs` + « Retry » `R1AN4F` | same | ✅ |
| Token expired | 400 code 20087 → `SUSPENDED_USER_TOKEN_EXPIRED`: critical inline notice `rL1kLX` with « Log In » (`SrY+jH`) → `CLOSE_SUSPENDED_USER`: token dropped, back to the logged-out login | `HubState::Expired`, `gate::close_suspended` (fields cleared like a fresh login view) | ✅ (`rL1kLX` has no French entry in the fr bundle, the client shows English, so does Phoenix) |
| Violation click | opens the classification detail modal (module `163002`, chunk `b719c2303b5c4832.js`): heading `HpvELh` / `X1ngSd` / `rmpEPD` (heading-xl/medium, description bold), « What this means for you » `O2nYk+` + `TByIjT` (expiration, `dateStyle: medium`), « What you can do » `977iei` + `1Z/+aA` (ToS / guidelines links), policy row `zxUdpj` (ShieldIcon `BORDER_FOCUS`, ChevronSmallRight), then `IFxUaT` « Let us know » or `I2H0/E` once `appeal_status` is set | `ui::login_appeal::detail_card`, `gate::open_detail` / `close_detail` | ✅ (30/11) |
| Appeal | « Let us know » with `is_appeal_eligible` opens `AppealIngestionModal` (module `894683`, chunk `c723f1aa81edeb1b.js`, width 500): speed bump (`C5q+pW`, `URt7VI`, `xsdcxh`, description, `Vtyn/7` explainer link, Next `PDTjLN`) → collect signal (`VEcRhw`, signals 0-3 `mZffAi` / `wgZVAn` / `eu8G4k` / `XU3s6r` from `l0`, `8k9GCW`, Next / Back `13/7kX`) → confirm (`G2g/g5`, chosen signal, description, `d6qgY/`, critical Submit `geKm7t`, error `aPmsx3` / `0qyXXH` for code 522001) → request sent (`QMbTSu`, `Qdx8AP`, `9BRc1N`, `PxL38B`, `qC3XKa`, Done `i4jeWR`); slide order from `A8` (239093); not eligible → `APPEALS_LINK` | `ui::login_appeal`, `gate::{let_us_know, appeal_next, appeal_back, select_signal}`, `PUT /safety-hub/suspended/request-review/{id}` `{signal, user_input, token}` (`RestClient::request_suspended_review`) | ✅ (30/11, demo only: never sent on a real account; the CSS modules of these chunks were not in the cache, paddings follow the other Phoenix modals) |
| Age check | `AGE_VERIFICATION_*` notices (`T`, `y`, `U`, `k`) | not built | ❌ |

| Flagged message | `351876` (chunk `803c0cfbd8603847.js`): `flagged_content[0]` only, attachments kept when image or video (`273185` `u` / `AE`), dropped when `type` is not `message` or nothing is left (`393033.Jn`); section `s64CMg` « YOUR RECENT ACTIVITY » (body-sm/medium, text-muted) then the message rendered as the current user (username from the hub) | `FlaggedMessage`, `account::flagged`, `login_appeal::flagged_preview` in the detail and the speed bump | ✅ (30/11; the message is a simplified card: avatar initial, name, text, one file row per attachment, not the full chat message renderer) |
| Too late | `isAppealWindowExpired = 393033.lr(id) && !ageVerify`: snowflake age over 182 days → `PHriyz` (body-md/medium) + `YsxY1D` (body-sm/normal, muted) instead of « Let us know » | `Violation::appeal_window_expired`, `login_appeal::too_late` | ✅ (30/11) |
| COPPA | `is_coppa` + `appeal_eligibility` 3 / 4 (`AGE_VERIFY_ELIGIBLE` / `AGE_VERIFY_GLOBAL_ELIGIBLE`) make « Let us know » reachable; the speed bump shows `gJs+kf` « Submit age verification » (`AGE_VERIFICATION_LINK`, ticket form 360000029731) instead of `Vtyn/7`, and no Next button | `SuspendedHub::age_verify`, `gate::age_verify`, `speed_bump` | ✅ (30/11; the k-ID age check modal `466702` and the expressive v2 layout `z` / `RVEiD0` behind the `2026-07-expressive-modal-v2` experiment are not built: Phoenix opens the speed bump with the verification link) |
| Underage decided | `is_coppa && manual_review_decided_underage`: plain `O2nYk+` + `rn3Gto`, plain `977iei` + `yV/t/V`, then `vPOpia` with ToS / guidelines links | `gate::underage_decided`, `underage_sections` | ✅ (30/11) |
| DSA free text | `is_dsa_eligible`: signal `SOMETHING_ELSE` shows a 4 row textarea (max 1024, placeholder `bQrZIN`) + `xfNY3L`; any other signal clears it; confirm lists the note under the signal and shows `uoQFIp` « Add details » / `tnE3bZ` « Edit details » to toggle the textarea; the speed bump adds `WMUgCX` (DSA article 17861767909527) when not COPPA; the note goes in `user_input` | `Appeal::note`, `gate::{toggle_note, select_signal}`, `note_box` | ✅ (30/11) |
| Request sent art | `/assets/60e9812b94a3894e.png` above the title | `SENT_ART`, loaded from discord.com at runtime, intrinsic size 258×235 | ✅ (30/11; size from the image itself, the `399839` CSS was not in the cache) |

Demo: `views out.png dark login-location|login-location-partial|login-location-error|login-suspended|login-suspended-open|login-suspended-expired|login-suspended-detail|login-suspended-appeal|login-suspended-appeal-confirm|login-suspended-appeal-sent|login-suspended-appeal-note|login-suspended-appeal-confirm-note|login-suspended-too-late|login-suspended-coppa|login-suspended-coppa-appeal|login-suspended-underage`
(accounts `location@phoenix.demo`, code `123456`; `suspended@phoenix.demo`; `suspended-expired@phoenix.demo`; `coppa@phoenix.demo`; `underage@phoenix.demo`).
Tests: `rest::auth::tests::{new_location_phone_code_follows_the_client_calls, suspended_login_keeps_the_token_and_reads_the_safety_hub}`,
`mock::tests::mock_phone_and_suspended_logins`, `auth::gate::tests`, `ui::login_gate::tests`, `ui::login_appeal::tests`.

# Add an account (multi-account login modal, 30/11)

Reference: chunk `36109fba7f8f4680.js` (201490, module 365225, multi-account login) and `4ad5a1344101c47d.js` (28386,
module 623161, switch accounts), fetched by GET from the CDN; openers in module 347853 of the main bundle; login action
creators in module 830215 (`login({isMultiAccount})` posts `/auth/login` without the current token and, on success,
calls `switchAccountToken`, which only then dispatches `LOGOUT {isSwitchingAccount}` for the old session). Strings
`bPP34Q`, `rvx0T4`, `13/7kX`, `3PatSz`. No real login was made: checked with the MockBackend and unit tests.

| Point | Client | Phoenix | State |
|---|---|---|---|
| Entry | « Ajouter un compte » in Switch accounts closes it and opens the login modal over the app | `add_account` opens `Modal::AddAccount`; the session, the screen and the gateway stay as they are | ✅ |
| Modal | size `lg` (`--modal-width-large` 800), title « Ajouter un compte », subtitle `rvx0T4`; body: form and QR (`785161`, `isMultiAccount`) side by side, gap 32; footer: « Retour » secondary md on the left, « Continuer » primary with a loading state | same, through `card_with`; form and QR reuse the login page pieces | ✅ |
| Form | e-mail or phone (`tUjnxr`), password revealable, « Tu as oublié ton mot de passe ? » | same fields and link | ✅ |
| Back / close | « Retour » closes and reopens Switch accounts; the X closes; both dispatch `LOGIN_RESET {isMultiAccount: true}` | same; closing in any way cancels the QR socket, resets A2F and clears the fields | ✅ |
| Session | the old token keeps working until the new one is valid | the backend keeps the running session and its gateway until the new account gets READY, then shuts it down and clears the snapshot and the message cache; a failure leaves everything untouched | ✅ |
| A2F, disabled, deletion, new location | rendered inside the same modal | the matching login cards, in a modal frame | ✅ |
| Suspended | `useEffect(() => { null != suspendedUserToken && onClose() })` in 365225: the modal closes and the suspended flow starts | the login error closes `Modal::AddAccount`, ends the add flow and shows `suspended_page` over the running session; « Log In » on an expired token drops it and goes back to the app | ✅ (30/11) |
| 5 accounts | 623161: « Add an account » with `multiAccountUsers.length >= 5` sets the error instead of opening the modal; critical `InlineNotice` `HAuRSM` (`maxNumAccounts: 5`, « Sorry, you can only add 5 accounts. » / « Désolé, tu ne peux pas ajouter plus de 5 comptes. ») in `infoMessage_0D68cc` (margin-bottom 16) above the account list; reset when Switch accounts opens again | `accounts::request_add` with the saved account count, `accounts.limit` above the list, reset in `open_switch_accounts`; demo `views out.png dark modal-accounts-limit` | ✅ (30/11) |

## Captcha modal and replay on every request (02/12)

- Client: `web.b63d846b329d6470.js` HTTP layer: any `400` with `captcha_key` loads chunk 536037
  (`b1d03f64dd3781dc.js`, module 165508 `showCaptchaAsync`), then replays the request with `X-Captcha-Key`,
  `X-Captcha-Rqtoken` (when set) and `X-Captcha-Session-Id` (when set). The modal is module 198725 in chunk 846522
  (`f97b8a4e1b91e074.js`): the shared header modal `h.k` (same as the Super upsell, module 772707) with `size:"sm"`,
  `gradientColor:"blue"`, `graphic:{type:"image",src:"/assets/a1c385fb82c39bab.svg"}`, title `FpoiHe`
  « Wait! Are you human? » / « Attends ! Es-tu un être humain ? », subtitle `/CidxO` « Please confirm you’re not a robot. » /
  « Confirme que tu n’es pas un robot. », body = the hCaptcha widget (normal 304 × 78). Escape (`LAYER_POP_ESCAPE_KEY`)
  and closing reject with `CaptchaError.CANCEL`.
- Measured on `compare/captcha-ref/official-captcha-modal.png` (dpr 1.5): card 400 wide, 1 px border, graphic box
  limited to 15vh (104 px at a 695 px tall window), title two lines of 24/32, widget 16 below the header and 32 above
  the bottom edge, close button top-right.
- Phoenix: `RestClient::raw_with` asks the global solver (`phoenix_api::captcha::set_global`, installed by
  `phoenix_captcha::install`) on every request, so login, QR login, friend requests, invite accept and message send all
  replay the same way (up to 3 solves). `send_with_captcha` and the login retry loop are gone. Test:
  `rest::auth::tests::any_request_is_replayed_with_the_solved_captcha`, mock `!captcha` in a message
  (`captcha_message_is_sent_once_the_challenge_is_solved`).

| Item | Client | Phoenix | State |
| --- | --- | --- | --- |
| Header modal sm, blue wash, graphic, title, subtitle | 198725 / 772707 | `phoenix_captcha::modal` (`header_wash::wash` with `EXPRESSIVE_GRADIENT_BLUE_*`) | ✅ (02/12) |
| hCaptcha widget inside the modal | iframe in the modal | Windows and macOS with `--features captcha-webview`: transparent wry child webview with the same modal (`/embed` page), locked to the embed URL and hCaptcha widget hosts (`allow_navigation`); `LocalPage::wait` serves connections concurrently and `SOLVE_GATE` serializes overlapping prompts | ✅ code, ❌ not built by the Linux integrator |
| Linux | same | native modal; the widget slot opens the challenge in the browser (wry needs WebKitGTK and X11 for child views; GPUI has no GTK widget tree) | ❌ (browser) |
| Escape closes | `LAYER_POP_ESCAPE_KEY` | `Step::Captcha` runs first in `phoenix_desktop::escape::escape_stack` and calls `phoenix_captcha::cancel`; Escape also closes the webview page | ✅ (02/12, see below) |

## Captcha modal details (02/12)

| Item | Source | Phoenix | Status |
|---|---|---|---|
| header wash | captcha modal header gradient (expressive blue start → end, radial fade mask) | `phoenix_ui_kit::header_wash::wash` painted on a canvas: 24 horizontal linear-gradient segments per 2 px row instead of 24×12 flat cells, so no visible blocks (tests `bands_cover_the_box_in_thin_rows_without_gaps`, `neighbouring_segments_share_their_edge_colour`) | ✅ measured 2026-12-02: compare/post-disk-0212/captcha-demo-wash.png (`!captcha` in the private demo, continuous gradient, no bands) |
| Escape | client modal layer closes on Escape | `Step::Captcha` runs first in `phoenix_desktop::escape::escape_stack`, calls `phoenix_captcha::cancel` | ✅ measured 2026-12-02: compare/post-disk-0212/captcha-demo-open.png then compare/post-disk-0212/captcha-demo-after-escape.png (Escape closes the modal, the pending message fails like a cancelled solve) |

# Registration and under-age gate (16a, 02/12)

Reference: module `341010` (`ViewsWithAuth`: register action `ni`, desktop form `lG`, invite variants `lQ`/`nh`/`nN`, under-age
page `lk`, `AgeGateStore`), date of birth input `201505`, username rules `493527.attemptUsername` + `576326`, age gate actions
`955437` / `612200` / `204925`, CSS modules `975639` (`_GO3mMW`), `270907` (`__vUhaG`), `970116` (`_LPqqme`), `221851`
(margins), all read over CDP from `req.m` and `document.styleSheets` of the running client (no navigation, no request).
Copies in `~/discord-phoenix-ref/register/` (private, never committed). Strings from the `en-US` / `fr` bundles.
No account was created and no `POST /auth/register` was sent: everything below is tested on the mock.

| Point | Client | Phoenix | State |
|---|---|---|---|
| Entry | « Register » link on the login card, route `/register` | `LoginAction::Register(Open)` from `login-register`; the QR socket is closed while the form is shown and restarts on « Log in » | ✅ |
| Box | `AuthBox` 480, padding 32, title `wC4TlR` « Create an account » (24/32 semibold, centered), form `marginTop20` | `register::render` in the login backdrop | ✅ |
| Fields | email (`dI4d4S`, required, autofocus), display name (`9AjdkD`, not required, `maxLength 32`), username (`TWzdWj`, required, lowercased on change), password (`CIGa+7`, required, revealable); each `marginBottom20` | same order, labels with the red `*` only on required fields, display name cut at 32 chars, username lowercased in the change handler, eye button on the password | ✅ |
| Display name hint | `330TCc` shown while the field is focused (`nj` spring, top -12, bottom 20) | shown while focused, 14/18 `text-default` | ✅ (no spring animation ⚠) |
| Username hint | `nI`: focused or local error → error in `messageNegative` (`text-feedback-critical`), otherwise `z7c4bP` | same; rules of `attemptUsername`: `^[A-Za-z0-9_.]*$` → `z7c4bP`, `..` → `C7G+gr`, length outside 2..32 (UTF-16) → `IpijXA` | ✅ local rules; ❌ availability (`POST /unique-username/username-attempt-unauthed`, debounce 800 ms) and the `pomelo` suggestion (`GET` unauthed) are not called |
| Date of birth | `201505`: label `xNpFJ6` « Date of Birth » (required), three selects in moment's `L` order, month 35 %, day 30 % min `2ch+70`, year 30 % min `4ch+70`, `space-between`, `marginBottom4`; days 1..31, months from `localeData().months()`, years now..now-100; popout on top, 6 visible rows; picking one moves focus to the next; strict `DD/MM/YYYY` parse, invalid → `udnqh6`; wrapper `birthdayInput` margin 20/20 | same layout and options; order `en-US` M/D/Y, `fr` D/M/Y, `ja`/`zh`/`ko`/`hu`/`lt`/`sv-SE` Y/M/D; picking opens the next list; 29/02 checked with `chrono` | ✅ (option row height 40 and list surface inferred ⚠; type-ahead of `f` not built ❌; locale order table only covers the shipped locales ⚠) |
| Promo e-mails | `no`: checkbox `0p3R0+` only when `location-metadata.promotional_email_opt_in.required`, pre-checked from `pre_checked`; sent as `promotional_email_opt_in` | `promo_block`, `LocationMetadata::promo_email` | ✅ |
| Consent | `nr`: `consent_required` → checkbox `qMDAP0` (Terms + Privacy links) in `consentBox` (8/8); otherwise `KI+BSb` sub-text (14/18 `text-subtle`); consent defaults to `!consent_required`, unknown metadata keeps the button disabled; metadata failure or 5 s timeout → required | same; the backend default (`Backend::location_metadata`) is « consent required », like the client fallback | ✅ (tooltip `AY4IVA` « Tu dois accepter nos conditions d'utilisation pour continuer » on the disabled button while consent is missing, 09/12; the client tooltip is 200 wide above the button, `body-sm/medium`, padding 8 12, radius 8; Phoenix uses the shared `tooltip::tip`, not measured) |
| Submit | `eg`: empty email / username / password / birthday → `EkokLy` « Required » on each; then `ni` posts `{fingerprint, email, username, global_name, password, invite, consent, phone_token, date_of_birth (YYYY-MM-DD), gift_code_sku_id, guild_template_code, promotional_email_opt_in}`; button disabled while consent is missing or during `retry_after` | `register::submit` → `RegisterRequest` → `Backend::register`; same required checks, `retry_after` disables the button | ✅ on the mock; ❌ the real backend keeps the default (`backend.register_unavailable`): no live request on purpose (16a rule) |
| API errors | field errors under each field, arrays joined by `tY` (trailing dots dropped, `. `); `message` in red under the button; focus goes to the first field in error | `merge_fields` + `join_errors`; `message` under the button | ✅ (focus move ❌) |
| Under-age | `date_of_birth` field error → `AGE_GATE_PREVENT_UNDERAGE_REGISTRATION`; `AgeGateStore.isUnderageAnonymous` (desktop: 2 h in memory, `bm = 2*HOUR`; web: `underage` cookie), cleared on `LOGIN_SUCCESS`; page `lk`: title `nCB6Ga` « Unable to register » (mb 8), `KQgoxG` with `Sn7icL` (minimum age) or `r2AEw1`, mb 24, « Learn More » with `LinkExternalSmallIcon` at the end → article 360040724612 | `mark_underage` / `is_underage_anonymous` (2 h), cleared in `finish_login`; `underage_page` | ✅ |
| Existing-user age gate | login failure with `date_of_birth` → `LOGIN_AGE_GATE`, « Enter your birthday » modal that `PATCH /users/@me {date_of_birth}` (`955437.n7`) | not built | ❌ |
| Invite / gift / template registration | `lQ` (display name + birthday), mobile web two-step `nv` | not built (no invite route on the login screen) | ➖ |

Mock (`phoenix_mock::register_mock`): location metadata = consent required, minimum age 13, promo checkbox shown; birthday under 13 →
`date_of_birth` error (under-age page); `taken@phoenix.demo` / username `taken` / password under 8 → field errors;
`slow@phoenix.demo` → `retry_after` 5 s; anything else logs into the demo account.
Tests: `register::tests` (order, years, strict date parse, username rules, error joining, required checks, 2 h lock),
`register_mock::tests`.

## Logged-out dumps, fixes (09/12)

Read in `vanilla-register.json` and `vanilla-register-dob-open.json` (computed styles of `/register`):

- Every register text field is `container_0PLWhS md_0PLWhS`: 40 high, input padding 1 12 (the e-mail too; only the login
  e-mail uses the 44 high `input_b-mzk1`). Phoenix drew 44 / 10 on the fields without the eye; now 40 / 12.
- Promo and consent checkboxes: label `body-md/normal` 16/20 in `text-subtle`, indicator 20, gap 12. Phoenix forced 14/18.
- First measure (09/12): the promo and consent labels did not wrap (20 high against 60 and 40), which made the register
  card 44 shorter than the client. The label of `controls::checkbox_option_el` now takes the rest of the row (`flex: 1`), as
  `label_vTUVyc` does.
- Month list `selectDropdown_vWC4bk`: width of the field, 4 above it, border `border-subtle`, radius 8, shadow
  `0 2px 8px rgba(0,0,0,.16)`, list padding 4; rows `listBoxItem_b5PEJH` 40 high with content padding 3 4 3 8, 120 wide
  in the 136 scroller (`scrollbarGutterStable` keeps 16 on the right). Phoenix had padding 12 on both sides, no gutter and no shadow.

## Login audit hardening (15/12)

Landed in `d2be47e` (Lote 1) and `08a1987` (Lote 2); checked via unit and mock tests (no real-account interactive login traced):

| Item | Hardening & behaviour | Verification / tests | State |
|---|---|---|---|
| Suspended MFA routing & clean UI errors | `submit_mfa` routes `e.account_status()` via `LoginHost::enter_account_status` to Safety Hub, keeping the suspended token in memory only; login/MFA/switch-account flows display `BackendError::user_message()` so internal error sentinels never leak on screen | `suspended_account_behind_mfa_opens_the_safety_hub` | ✅ |
| 401 / 4004 keyring cleanup | `api_err` and pre-READY Gateway close `4004` return `BackendError::unauthorized`, which `restore_session` and `switch_account` check via `e.is_unauthorized()` to clear revoked tokens regardless of localized server text | `unauthorized_errors_strip_marker_in_user_message`, `unauthorized_401_is_marked_regardless_of_message` | ✅ |
| Pre-auth `X-Fingerprint` & platform hint | `Inner::unauth_rest()` preserves `pre_fingerprint` from `/auth/login` through MFA, phone 70007, Safety Hub, and QR remote auth, clearing on connect; `ClientProperties::sec_ch_ua_platform()` derives `sec-ch-ua-platform` from `props.os` | unit tests (`phoenix-api`, `phoenix-discord`) | ✅ |
| Logout & 401 session teardown | `DiscordBackend::logout()` stops `s.science` and `s.gateway` and calls `RestClient::logout()` (`POST /auth/logout`, 3 s timeout); `switch_account()` stops `science` without revoking the previous saved token; `PhoenixApp::clear_session()` clears caches and `restore_gen` cancels stale `restore_session` loops | `logout_posts_to_auth_logout_and_accepts_204` | ✅ |
| Secret zeroization & field cleanup | `phoenix_backend::types::secret::Secret` redacts `Debug` output and wipes its buffer on drop (`ZeroizeOnDrop`); `apply_ready()` triggers `clear_fields` and resets `reveal_password`; `add_account::sync` clears and re-masks `login.token` | `normal_login_clears_credentials_from_input_states` | ✅ |
| Concurrent captcha server & solve gate | `phoenix_api::captcha::LocalPage` serves concurrent connections (`JoinSet` + `Semaphore(16)`) with `431`/`413` caps; `phoenix_captcha::solver()` serializes overlapping prompts via `SOLVE_GATE` | `idle_preconnect_socket_does_not_block_captcha_solve` | ✅ |
| Captcha webview navigation allowlist | `phoenix_captcha::web` `allow_navigation` restricts child webview navigation to the local `/embed` URL and hCaptcha widget hosts | `phoenix-captcha` unit tests | ✅ |
| Bounded offline restore, `0600` saved accounts & login links | `restore_session` caps offline retries (`RESTORE_OFFLINE_RETRIES = 4`) and checks `restore_gen`; `saved_accounts::save_to` writes atomically via `.part` + `rename` with Unix mode `0o600`; `login-forgot`/`addacct-forgot` open `https://discord.com/login` and `qr-passkey`/WebAuthn surface `login.passkey_unavailable` | `save_to_writes_atomically_without_leaving_temp_file` | ✅ |

## Captures still needed (2026-12-09)

Taken 2026-12-09 in an isolated headless Chrome (fresh temporary profile deleted afterwards, its own CDP port, `--lang=fr`, viewport 1280×700 at dpr 1.5, no account, nothing submitted) with the `dump` routine of `cdp.mjs`: `vanilla-login.json`, `vanilla-login-focus.json`, `vanilla-register.json`, `vanilla-register-dob-open.json`, `vanilla-register-consent-hover.json`. They are mapped in `scripts/parity/dump_map.json` and `row_map.json`; Phoenix is measured on `automation_host` with `PHX_LOGGED_OUT=1` (demo instance kept on the login screen). The login page autofocuses the e-mail field, so the idle dump blurs it first; the focus dump is a mouse focus (no `:focus-visible` ring, the border only turns `input-border-active`). The register card is 766 high and overflows the 700 viewport (top at -33), as in the client. The other rows below need an account and stay open.

| Dump name | State to capture | Rows it would measure |
|---|---|---|
| `vanilla-login.json` (taken) | `/login` idle, QR loaded, no focus | Background, Logo, Card, Columns, Title / subtitle, Labels, Inputs, QR text |
| `vanilla-login-focus.json` (taken) | e-mail field focused, password eye hovered | Inputs (focus ring, eye button 32) |
| `vanilla-login-mfa-code.json` | MFA code step after a password submit on a throwaway test account with TOTP | Code (box 40×48, margin 4, spacer 16, font) |
| `vanilla-login-mfa-webauthn.json` | MFA step with a security key offered (test account with a key) | Security key |
| `vanilla-register.json` (taken, with both variants) | `/register` empty, then `-dob-open.json` with the month list open and `-consent-hover.json` hovering the disabled submit | Display name hint, Username hint, Date of birth (option row 40, list surface), Consent (tooltip `AY4IVA`), Submit |
| `vanilla-login-captcha.json` | hCaptcha modal shown after repeated bad passwords on a throwaway address | hCaptcha widget inside the modal, Escape closes |
| `vanilla-login-suspended.json` | suspended account notice and appeal modal (only if a suspended test account exists) | Suspended user (appeal modal) |
| `vanilla-age-gate.json` | existing-user age gate (`/age-gate` flow on a test account) | Age check, Existing-user age gate |

Rows that are behaviour gaps rather than layout (WebAuthn transport, `username-attempt-unauthed` availability, real-backend registration, focus move on API errors, Linux browser captcha) stay ❌ until the feature exists; a dump only gives their look.
