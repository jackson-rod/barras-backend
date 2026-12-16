//! The module's use cases: one struct each, with one `execute`. Each holds its ports as public
//! fields, so that the composition root builds it with a struct literal.

mod accept_consent;
mod get_consent;
mod get_me;
mod issue_nonce;
mod refresh_session;
mod request_email_code;
mod sign_in_with_provider;
mod sign_out;
mod verify_email_code;

pub use accept_consent::{AcceptConsent, AcceptConsentInput};
pub use get_consent::GetConsent;
pub use get_me::GetMe;
pub use issue_nonce::IssueNonce;
pub use refresh_session::RefreshSession;
pub use request_email_code::{RequestEmailCode, RequestEmailCodeInput};
pub use sign_in_with_provider::{SignInWithProvider, SignInWithProviderInput};
pub use sign_out::SignOut;
pub use verify_email_code::{VerifyEmailCode, VerifyEmailCodeInput};
