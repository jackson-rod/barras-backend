//! `AccountStore`, where accounts live, and where a sign-in starts its session.

use async_trait::async_trait;
use barras_kernel::{PersonName, PhoneNumber, SessionId, UserId};
use time::OffsetDateTime;

use crate::domain::account::Account;
use crate::domain::consent::{AcceptedConsent, ConsentVersion};
use crate::domain::email_address::EmailAddress;
use crate::domain::errors::IdentityError;
use crate::domain::provider_identity::ProviderIdentity;
use crate::domain::session::NewSession;

/// What a sign-in's one step answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedUpOrIn {
    pub account: Account,
    /// Whether this step created the account.
    pub new_user: bool,
    /// The session it started.
    pub session: SessionId,
}

/// The accounts and the identities they sign in with. An access token may outlive its account by
/// up to 15 minutes (BAR-97 spec §3.20): `me` answers such a user `SessionEnded`, `set_details`
/// and `accept` answer a missing account as `Unavailable`, and `consents` answers it none.
#[async_trait]
pub trait AccountStore: Send + Sync {
    /// In one step that either happens whole or not at all (BAR-15 plan, R14, R23): finds the
    /// account of `email`, or creates it; records the acceptance of `consent` unless it is the
    /// account's latest already; and starts `session`.
    async fn sign_up_or_in(
        &self,
        email: &EmailAddress,
        consent: &ConsentVersion,
        session: NewSession,
        now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError>;

    /// In one step that either happens whole or not at all (BAR-16 plan R5): finds the user of
    /// the identity's provider and subject, or links the identity to the user of its linkable
    /// address, or creates both, as `linking::decide` says; records the acceptance of `consent`
    /// unless it is the account's latest already; and starts `session`. An unknown subject
    /// without a linkable address is `EmailNotVerified`, and writes nothing.
    async fn sign_in_with_provider(
        &self,
        identity: &ProviderIdentity,
        consent: &ConsentVersion,
        session: NewSession,
        now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError>;

    /// The user's account. A user who is gone is `SessionEnded`, which sends them to sign in
    /// again; one whose row is there without an accepted consent is damaged, so `Unavailable`
    /// (BAR-28 plan R4).
    async fn me(&self, user: UserId) -> Result<Account, IdentityError>;

    /// Sets the user's name and phone number together, in one statement; `None` clears the phone
    /// number kept (BAR-96 spec §3.4).
    async fn set_details(
        &self,
        user: UserId,
        name: &PersonName,
        phone: Option<&PhoneNumber>,
    ) -> Result<(), IdentityError>;

    /// Records the user's acceptance of `consent`, unless it is their latest already, and answers
    /// the account.
    async fn accept(
        &self,
        user: UserId,
        consent: &ConsentVersion,
        now: OffsetDateTime,
    ) -> Result<Account, IdentityError>;

    /// The versions of the consent the user accepted, each with its own text: the newest
    /// acceptance first, then by version. One is `current` exactly when the account's
    /// `consent_current` says so. A user who does not exist has none.
    async fn consents(&self, user: UserId) -> Result<Vec<AcceptedConsent>, IdentityError>;
}
