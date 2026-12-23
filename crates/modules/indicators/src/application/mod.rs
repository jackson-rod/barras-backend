//! The module's use cases: one struct each, with one `execute`. Each holds its ports as public
//! fields, so that the composition root builds it with a struct literal.

mod check_trm_of_the_day;
mod get_indicators;
mod get_rates_in_force;
mod list_bank_rates;
mod list_observations;
mod nothing_kept;
mod prune_bank_rates;
mod store_bank_rates;
mod store_crossed_rates;
mod store_observations;
mod store_trm;

pub use check_trm_of_the_day::CheckTrmOfTheDay;
pub use get_indicators::{GetIndicators, GetIndicatorsOutput, SeriesFigures};
pub use get_rates_in_force::{GetRatesInForce, GetRatesInForceInput, GetRatesInForceOutput};
pub use list_bank_rates::{ListBankRates, ListBankRatesOutput};
pub use list_observations::{ListObservations, ListObservationsInput, ListObservationsOutput};
pub use prune_bank_rates::PruneBankRates;
pub use store_bank_rates::{StoreBankRates, StoreBankRatesOutput};
pub use store_crossed_rates::{
    PAIRS_MAX_AGE, PAIRS_MAX_AHEAD, StoreCrossedRates, StoreCrossedRatesInput,
    StoreCrossedRatesOutput,
};
pub use store_observations::{SeriesRun, StoreObservations, StoredMonths};
pub use store_trm::{StoreTrm, StoreTrmInput, StoreTrmOutput};

#[cfg(test)]
pub(crate) mod tests {
    use std::fmt::Debug;

    use barras_kernel::{AppError, Currency};
    use time::Date;

    use crate::domain::errors::IndicatorsError;
    use crate::domain::rate::tests::rate;
    use crate::domain::rate::{Rate, RateSource};

    /// The dollar's rate of a day, as `fx_trm` writes it.
    pub(crate) fn usd(valid_on: Date, value: &str) -> Rate {
        Rate {
            currency: Currency::USD,
            valid_on,
            cop_per_unit: rate(value),
            source: RateSource::DatosGovCo,
        }
    }

    /// Asserts that a use case failed as it does while the store is down.
    pub(crate) fn assert_unavailable<T: Debug>(result: Result<T, IndicatorsError>) {
        assert_code(result, IndicatorsError::UNAVAILABLE);
    }

    pub(crate) fn assert_code<T: Debug>(result: Result<T, IndicatorsError>, code: &str) {
        assert_eq!(result.unwrap_err().code(), code);
    }
}
