//! The module's ports: a trait for each role an outside system plays for it.

mod access_token_issuer;
mod account_store;
mod code_challenges;
mod code_mailer;
mod consent_catalog;
mod digester;
mod secret_source;
mod session_store;
mod sign_in_limits;

pub use access_token_issuer::AccessTokenIssuer;
pub use account_store::{AccountStore, SignedUpOrIn};
pub use code_challenges::{Attempt, CodeChallenges};
pub use code_mailer::{CodeMailer, QueuePlace};
pub use consent_catalog::ConsentCatalog;
pub use digester::Digester;
pub use secret_source::SecretSource;
pub use session_store::{Rotated, SessionStore};
pub use sign_in_limits::SignInLimits;
