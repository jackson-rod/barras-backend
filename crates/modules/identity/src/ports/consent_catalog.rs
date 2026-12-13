//! `ConsentCatalog`, where the consent's versions are published.

use async_trait::async_trait;

use crate::domain::consent::Consent;
use crate::domain::errors::IdentityError;

/// The published versions of the consent to the processing of personal data (BAR-14 spec §3.1).
#[async_trait]
pub trait ConsentCatalog: Send + Sync {
    /// The version published last: the one a person must accept.
    async fn current(&self) -> Result<Consent, IdentityError>;
}
