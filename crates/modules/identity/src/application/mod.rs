//! The module's use cases: one struct each, with one `execute`. Each holds its ports as public
//! fields, so that the composition root builds it with a struct literal.

mod accept_consent;
mod close_other_sessions;
mod close_session;
mod get_consent;
mod get_me;
mod issue_nonce;
mod list_consents;
mod list_passkeys;
mod list_sessions;
mod refresh_session;
mod register_passkey;
mod remove_passkey;
mod request_email_code;
mod set_account_details;
mod sign_in_with_passkey;
mod sign_in_with_provider;
mod sign_out;
mod start_passkey_registration;
mod start_passkey_sign_in;
mod verify_email_code;

pub use accept_consent::{AcceptConsent, AcceptConsentInput};
pub use close_other_sessions::CloseOtherSessions;
pub use close_session::CloseSession;
pub use get_consent::GetConsent;
pub use get_me::GetMe;
pub use issue_nonce::IssueNonce;
pub use list_consents::ListConsents;
pub use list_passkeys::ListPasskeys;
pub use list_sessions::{ListSessions, ListedSession};
pub use refresh_session::RefreshSession;
pub use register_passkey::{RegisterPasskey, RegisterPasskeyInput};
pub use remove_passkey::{RemovePasskey, RemovePasskeyInput};
pub use request_email_code::{RequestEmailCode, RequestEmailCodeInput};
pub use set_account_details::{SetAccountDetails, SetAccountDetailsInput};
pub use sign_in_with_passkey::{SignInWithPasskey, SignInWithPasskeyInput};
pub use sign_in_with_provider::{SignInWithProvider, SignInWithProviderInput};
pub use sign_out::SignOut;
pub use start_passkey_registration::{StartPasskeyRegistration, StartPasskeyRegistrationInput};
pub use start_passkey_sign_in::StartPasskeySignIn;
pub use verify_email_code::{VerifyEmailCode, VerifyEmailCodeInput};
