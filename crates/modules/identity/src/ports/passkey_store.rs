//! `PasskeyStore`, where the passkeys live, and where a passkey's sign-in starts its session.

use async_trait::async_trait;
use barras_kernel::UserId;
use time::OffsetDateTime;

use crate::domain::device_name::DeviceName;
use crate::domain::errors::IdentityError;
use crate::domain::passkey::{
    CredentialId, HeldPasskey, NewPasskey, PasskeyId, PasskeyRecord, Registration,
    RegistrationContext, StoredPasskey,
};
use crate::domain::session::{Asker, NewSession, SessionLifetimes};
use crate::ports::SignedUpOrIn;

/// The passkeys and the users who hold them. Down, each method answers
/// `IdentityError::Unavailable`.
#[async_trait]
pub trait PasskeyStore: Send + Sync {
    /// The email of `user` and the credentials they hold, for a registration's options. A user it
    /// does not hold is `IdentityError::Unavailable`, as `AccountStore` answers one.
    async fn registration_context(
        &self,
        user: UserId,
    ) -> Result<RegistrationContext, IdentityError>;

    /// The passkey of `credential`, whoever holds it.
    async fn find(&self, credential: &CredentialId)
    -> Result<Option<StoredPasskey>, IdentityError>;

    /// The passkeys `user` holds, the oldest first, then by id.
    async fn held(&self, user: UserId) -> Result<Vec<HeldPasskey>, IdentityError>;

    /// In one step that either happens whole or not at all (BAR-95 plan R2, Q1; BAR-28 plan R1):
    /// holds `passkey` for the person of `asker`, under `device_name`. It refuses, in this order,
    /// `IdentityError::SessionEnded` unless `asker` is a live session of that person at `now`,
    /// `IdentityError::PasskeyLimitReached` when `passkey::check_limit` refuses the passkeys they
    /// hold, and `IdentityError::PasskeyAlreadyRegistered` when anyone holds its credential id.
    async fn register(
        &self,
        asker: Asker,
        passkey: &NewPasskey,
        device_name: Option<&DeviceName>,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<Registration, IdentityError>;

    /// In one step that either happens whole or not at all (BAR-28 plan R1): deletes `passkey`,
    /// which from then on signs nobody in. It refuses, in this order, `IdentityError::SessionEnded`
    /// unless `asker` is a live session of its person at `now`, and
    /// `IdentityError::PasskeyNotFound` unless that person holds `passkey`.
    async fn remove(
        &self,
        asker: Asker,
        passkey: PasskeyId,
        now: OffsetDateTime,
        lifetimes: SessionLifetimes,
    ) -> Result<(), IdentityError>;

    /// In one step that either happens whole or not at all (BAR-95 plan R2, R6): replaces the
    /// passkey's record with `record` when there is one, starts `session` for its user, and reads
    /// their account. It records no acceptance of the consent, so it answers `new_user` false and
    /// the account's consent as it stands.
    ///
    /// It refuses `IdentityError::PasskeyInvalid`, and does nothing, unless the store still holds
    /// `passkey` as it was read: for its user and with its record. So a sign-in that read it
    /// before another moved its counter never moves it back, and a passkey removed since starts
    /// no session.
    async fn sign_in(
        &self,
        passkey: &StoredPasskey,
        record: Option<&PasskeyRecord>,
        session: NewSession,
        now: OffsetDateTime,
    ) -> Result<SignedUpOrIn, IdentityError>;
}
