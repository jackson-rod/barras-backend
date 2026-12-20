//! The module's ports: a trait for each role an outside system plays for it.

mod access_token_issuer;
mod account_store;
mod ceremony_store;
mod code_challenges;
mod consent_catalog;
mod deletion_store;
mod deletion_trail;
mod digester;
mod id_token_verifier;
mod identity_mailer;
mod nonce_store;
mod passkey_store;
mod passkey_verifier;
mod retention_digester;
mod secret_source;
mod security_events;
mod session_store;
mod sign_in_limits;

pub use access_token_issuer::AccessTokenIssuer;
pub use account_store::{AccountStore, SignedUpOrIn};
pub use ceremony_store::CeremonyStore;
pub use code_challenges::{Attempt, CodeChallenges};
pub use consent_catalog::ConsentCatalog;
pub use deletion_store::{DeletionStore, Requested, RetainedConsent, RetainedProof};
pub use deletion_trail::{DeletionFact, DeletionTrail};
pub use digester::Digester;
pub use id_token_verifier::IdTokenVerifier;
pub use identity_mailer::{IdentityMailer, QueuePlace};
pub use nonce_store::NonceStore;
pub use passkey_store::PasskeyStore;
pub use passkey_verifier::{PasskeyCheck, PasskeyVerifier};
pub use retention_digester::RetentionDigester;
pub use secret_source::SecretSource;
pub use security_events::{SecurityEvent, SecurityEvents};
pub use session_store::{Refreshed, Rotated, SessionStore};
pub use sign_in_limits::SignInLimits;
