//! The news module's persistence, behind the port the module declares for it: the headlines, in
//! `barras.headlines`, and the instruments each one's title names, in
//! `barras.headline_instruments`. `barras-ingest` alone writes them, on the primary, and never reads
//! them back; the app reads them on the read pool, where a replica's lag only delays them.
//!
//! Every failure answers `NewsError::Unavailable`, whose cause is a sentence of a fixed set
//! ([`StoreError`]): never sqlx's text, a value read or a value bound.

mod headline_repository;

use std::fmt;

use barras_news::domain::errors::NewsError;

use crate::DatabaseUnavailable;

pub use headline_repository::HeadlineRepository;

/// Why a news table could not answer: the cause of `NewsError::Unavailable`.
#[derive(Debug)]
enum StoreError {
    /// The database could not answer.
    Database(DatabaseUnavailable),
    /// A row of `barras.headlines` holds a value the domain refuses.
    Unreadable,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(cause) => write!(f, "cannot use the news tables: {cause}"),
            Self::Unreadable => f.write_str("a row of barras.headlines cannot be read"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<StoreError> for NewsError {
    fn from(error: StoreError) -> Self {
        Self::Unavailable(Box::new(error))
    }
}

/// The answer to a statement that failed: what the database said, never its text.
fn database(error: sqlx::Error) -> NewsError {
    StoreError::Database(DatabaseUnavailable::from(&error)).into()
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use barras_kernel::AppError;

    use super::*;

    #[test]
    fn every_failure_is_unavailable_and_its_cause_a_fixed_sentence() {
        for (error, sentence) in [
            (
                database(sqlx::Error::PoolTimedOut),
                "cannot use the news tables: no connection within 2 seconds",
            ),
            (
                StoreError::Unreadable.into(),
                "a row of barras.headlines cannot be read",
            ),
        ] {
            assert_eq!(error.code(), "NEWS_UNAVAILABLE");
            let cause = error.source().map(ToString::to_string);
            assert_eq!(cause.as_deref(), Some(sentence));
        }
    }
}
