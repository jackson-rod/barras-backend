//! The markets module's persistence, behind the ports the module declares for it: the catalog of
//! instruments, in `barras.instruments`, the latest quotes, in `barras.quotes_latest`, the bars, in
//! `barras.market_bars`, and each person's favourites, in `barras.favorites`, and lists, in
//! `barras.watchlists` and `barras.watchlist_items`, and price alerts, in `barras.price_alerts`. Only the migrations write the catalog, so no write of a caller ever
//! precedes a read, and every read of it goes to the read pool (BAR-33 plan S5). The quotes and the
//! bars are written, and what is stored of the bars read back, on the primary (BAR-34 plan S1).
//! Mercados reads the three together on the read pool (BAR-36 plan, Shapes), and
//! the favourites, the lists and the alerts with them on the primary, which a person reads right after a write. The trends, in
//! `barras.trends` and `barras.trend_history`, are made and written on the primary, and read on the
//! read pool.
//!
//! Every failure answers `MarketsError::Unavailable`, whose cause is a sentence of a fixed set
//! ([`StoreError`]): never sqlx's text, a value read or a value bound.

mod bar_repository;
mod favorite_repository;
mod instrument_repository;
mod market_repository;
mod price_alert_repository;
mod quote_repository;
mod reached_alert_repository;
mod trend_repository;
mod watchlist_repository;

use std::fmt;

use barras_markets::domain::errors::MarketsError;

use crate::DatabaseUnavailable;
use crate::claims::{self, ClaimsError};

pub use bar_repository::MarketsBarRepository;
pub use favorite_repository::MarketsFavoriteRepository;
pub use instrument_repository::MarketsInstrumentRepository;
pub use market_repository::MarketsMarketRepository;
pub use price_alert_repository::MarketsPriceAlertRepository;
pub use quote_repository::MarketsQuoteRepository;
pub use reached_alert_repository::MarketsReachedAlertRepository;
pub use trend_repository::MarketsTrendRepository;
pub use watchlist_repository::MarketsWatchlistRepository;

/// Why a markets table could not answer: the cause of `MarketsError::Unavailable`.
#[derive(Debug)]
enum StoreError {
    /// The database could not answer.
    Database(DatabaseUnavailable),
    /// A row holds a value its domain type refuses, or a code outside its catalog, in the table
    /// named.
    Unreadable { table: &'static str },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(cause) => write!(f, "cannot use the markets tables: {cause}"),
            Self::Unreadable { table } => write!(f, "a row of barras.{table} cannot be read"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<StoreError> for MarketsError {
    fn from(error: StoreError) -> Self {
        Self::Unavailable(Box::new(error))
    }
}

impl From<ClaimsError> for MarketsError {
    fn from(error: ClaimsError) -> Self {
        match error {
            ClaimsError::Refused(refusal) => refusal.into(),
            ClaimsError::Database(cause) => StoreError::Database(cause).into(),
            ClaimsError::Unreadable => unreadable(claims::TABLE),
        }
    }
}

/// The answer to a row of `table` that its domain type refuses.
fn unreadable(table: &'static str) -> MarketsError {
    StoreError::Unreadable { table }.into()
}

/// The answer to a statement that failed: what the database said, never its text.
fn database(error: sqlx::Error) -> MarketsError {
    StoreError::Database(DatabaseUnavailable::from(&error)).into()
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use barras_kernel::claim::ClaimError;

    use super::*;

    #[test]
    fn every_failure_is_unavailable_and_names_no_value() {
        let failures = [
            (
                StoreError::Database(DatabaseUnavailable::PoolClosed),
                "cannot use the markets tables: the pool is closed",
            ),
            (
                StoreError::Unreadable {
                    table: "instruments",
                },
                "a row of barras.instruments cannot be read",
            ),
        ];
        for (failure, sentence) in failures {
            assert_eq!(failure.to_string(), sentence);
            let error = MarketsError::from(failure);
            assert_eq!(error.code(), "MARKETS_UNAVAILABLE");
            let cause = std::error::Error::source(&error).map(ToString::to_string);
            assert_eq!(cause.as_deref(), Some(sentence));
        }
    }

    #[test]
    fn a_claim_that_failed_is_unavailable_and_an_id_refused_keeps_its_code() {
        for (error, cause) in [
            (
                ClaimsError::Database(DatabaseUnavailable::PoolClosed),
                "cannot use the markets tables: the pool is closed",
            ),
            (
                ClaimsError::Unreadable,
                "a row of barras.record_claims cannot be read",
            ),
        ] {
            let error = MarketsError::from(error);
            assert_eq!(error.code(), MarketsError::UNAVAILABLE);
            let source = std::error::Error::source(&error).map(ToString::to_string);
            assert_eq!(source.as_deref(), Some(cause));
        }
        let refused = MarketsError::from(ClaimsError::Refused(ClaimError::Taken));
        assert_eq!(refused.code(), MarketsError::RECORD_ID_TAKEN);
    }

    #[test]
    fn a_statement_that_failed_answers_what_the_database_said() {
        let error = database(sqlx::Error::PoolTimedOut);
        let cause = std::error::Error::source(&error).map(ToString::to_string);
        assert_eq!(
            cause.as_deref(),
            Some("cannot use the markets tables: no connection within 2 seconds")
        );
    }
}
