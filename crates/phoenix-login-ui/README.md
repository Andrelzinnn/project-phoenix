# phoenix-login-ui

Login, MFA, phone authorization, suspended Safety Hub, appeal, registration, and account-switcher UI components and flows.

## Contents

- `login.rs`, `mfa.rs`, `gate.rs`, `appeal.rs`, `register.rs`, `accounts.rs`, `add_account.rs`, `state.rs`, `text.rs`.
- `host.rs`: `LoginHost` trait (including `enter_account_status` and `finish_login`) and `LoginAction`.
- `state::qr_matrix`: draws the remote auth QR code at level M like the client.
- `flow.rs`: QR remote auth (connect, backoff retries) and MFA steps (slides, SMS, backup countdown, code submit, suspended-account routing), generic over `LoginHost`.
- `gate_flow.rs`: phone authorization and suspended account flows (code entry, hub loading, appeal steps), generic over `LoginHost`.

## Dependencies

- Uses: `phoenix-backend`, `phoenix-i18n`.
- Used by: `phoenix-app`.

## Testing

Has unit tests next to the code. Builds and tests go through the integrator (`phoenix-submit`), not a local cargo run. The crate's own tests are `cargo test -p phoenix-login-ui`.

## Owner zone

Login. Architecture overview: [docs/ARCHITECTURE.md](../../docs/ARCHITECTURE.md).
