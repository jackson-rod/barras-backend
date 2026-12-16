//! `CeremonyStore`, where a passkey's ceremony waits for the answer that finishes it.

use async_trait::async_trait;
use time::Duration;

use crate::domain::ceremony::{Ceremony, CeremonyId};
use crate::domain::errors::IdentityError;

/// The ceremonies of BAR-95 plan R1, kept by their ids, each for its lifetime and taken once.
/// Down, each method answers `IdentityError::SignInUnavailable`.
#[async_trait]
pub trait CeremonyStore: Send + Sync {
    /// Keeps `ceremony` under `id` for `lifetime`. An id held already is refused,
    /// `IdentityError::SignInUnavailable`, and kept as it was: two draws that meet within a
    /// lifetime mean the random source has failed.
    async fn store(
        &self,
        id: &CeremonyId,
        ceremony: &Ceremony,
        lifetime: Duration,
    ) -> Result<(), IdentityError>;

    /// Takes the ceremony of `id`, when it is held and has not expired, after which no other
    /// call finds it, so that two finishes racing on one ceremony spend it once. A store that
    /// runs the take but answers too late answers `IdentityError::SignInUnavailable` with the
    /// ceremony spent, and the person asks for new options.
    async fn take(&self, id: &CeremonyId) -> Result<Option<Ceremony>, IdentityError>;
}
