//! The jobs of the rates (BAR-21 plan S9): `fx_trm` stores the dollar's rate of every day the
//! TRM's latest periods cover, and `fx_pairs` crosses the dollar's pairs with the day's TRM, for
//! each currency of `CROSSED`. Each writes through indicators' use cases, keyed by currency and
//! day, so a run done twice rewrites the same rows.

use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_jobs::{Job, JobError, Schedule};
use barras_adapter_providers::{
    BuildError, ClientSettings, ProviderMetrics, SourceUrl, TrmProvider, UsdPairsProvider,
    UserAgent,
};
use barras_indicators::application::{
    CheckTrmOfTheDay, StoreCrossedRates, StoreCrossedRatesInput, StoreTrm, StoreTrmInput,
};
use barras_indicators::domain::errors::IndicatorsError;
use barras_indicators::domain::rate::CROSSED;
use barras_indicators::domain::trm::LeftOutPeriod;
use barras_indicators::ports::RateStore;
use barras_kernel::{AppError, Clock};
use time::macros::time;
use tokio_util::sync::CancellationToken;

/// The two jobs of the rates, `fx_trm` then `fx_pairs`, each reading its source at its URL, as
/// `user_agent`, its requests counted in `metrics`, and writing to `rates` at the time `clock`
/// gives. The metrics are registered once by the caller, so that both providers share them.
pub fn jobs(
    trm_url: &SourceUrl,
    fx_pairs_url: &SourceUrl,
    user_agent: &UserAgent,
    metrics: &ProviderMetrics,
    rates: Arc<dyn RateStore>,
    clock: Arc<dyn Clock>,
) -> Result<Vec<Arc<dyn Job>>, BuildError> {
    let fx_trm = FxTrm {
        provider: TrmProvider::new(trm_url, user_agent, ClientSettings::default(), metrics)?,
        store: StoreTrm {
            rates: Arc::clone(&rates),
            clock: Arc::clone(&clock),
        },
    };
    let fx_pairs = FxPairs {
        provider: UsdPairsProvider::new(
            fx_pairs_url,
            user_agent,
            ClientSettings::default(),
            metrics,
        )?,
        check: CheckTrmOfTheDay {
            rates: Arc::clone(&rates),
            clock: Arc::clone(&clock),
        },
        store: StoreCrossedRates { rates, clock },
    };
    Ok(vec![Arc::new(fx_trm), Arc::new(fx_pairs)])
}

/// Stores the TRM of every day its dataset's latest periods cover, each day at 06:00 in Bogotá,
/// once the day's TRM is published (BAR-21 plan R3).
struct FxTrm {
    provider: TrmProvider,
    store: StoreTrm,
}

#[async_trait]
impl Job for FxTrm {
    fn name(&self) -> &'static str {
        "fx_trm"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Daily(time!(06:00))
    }

    /// One fetch, its tries bounded by the client's timeouts, and one upsert, one statement, atomic
    /// and idempotent: the runner aborts a run 2 seconds after cancelling it, which leaves the
    /// upsert whole or undone. A period left out is told whether the run stores or fails.
    async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
        let periods = self
            .provider
            .fetch()
            .await
            .map_err(|error| JobError::with_source(error.code(), error))?;
        let stored = self
            .store
            .execute(StoreTrmInput { periods })
            .await
            .inspect_err(|error| {
                if let IndicatorsError::TrmNotPublished { left_out } = error {
                    warn_left_out(left_out);
                }
            })
            .map_err(|error| JobError::with_source(error.code(), error))?;
        warn_left_out(&stored.left_out);
        tracing::info!(days = stored.days_written, "the TRM was stored");
        Ok(())
    }
}

/// Logs a warning for each period of the TRM left out, with its first day and its code.
fn warn_left_out(left_out: &[LeftOutPeriod]) {
    for period in left_out {
        tracing::warn!(
            first_day = %period.first_day,
            code = period.reason.code(),
            "a TRM period was left out"
        );
    }
}

/// Stores the rate of each currency of `CROSSED`, crossed with the day's TRM, each day at 06:30
/// in Bogotá, after `fx_trm` (BAR-21 plan R3).
struct FxPairs {
    provider: UsdPairsProvider,
    check: CheckTrmOfTheDay,
    store: StoreCrossedRates,
}

#[async_trait]
impl Job for FxPairs {
    fn name(&self) -> &'static str {
        "fx_pairs"
    }

    fn schedule(&self) -> Schedule {
        Schedule::Daily(time!(06:30))
    }

    /// The day's TRM read first, so that a day without it costs the pairs' source no request; then,
    /// as `fx_trm`'s, one fetch and one upsert.
    async fn run(&self, _cancel: CancellationToken) -> Result<(), JobError> {
        self.check
            .execute()
            .await
            .map_err(|error| JobError::with_source(error.code(), error))?;
        let document = self
            .provider
            .fetch(CROSSED)
            .await
            .map_err(|error| JobError::with_source(error.code(), error))?;
        let stored = self
            .store
            .execute(StoreCrossedRatesInput {
                updated_at: document.updated_at,
                pairs: document.pairs,
            })
            .await
            .map_err(|error| JobError::with_source(error.code(), error))?;
        for currency in &stored.left_out {
            tracing::warn!(
                currency = currency.currency.as_str(),
                code = currency.reason.code(),
                "a rate was left out"
            );
        }
        tracing::info!(rates = stored.rates.len(), "the crossed rates were stored");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use barras_adapter_http::Metrics;
    use barras_adapter_postgres::RateRepository;
    use barras_kernel::SystemClock;

    use super::*;
    use crate::SERVICE;
    use crate::tests::closed_pools;

    #[tokio::test]
    async fn the_trm_runs_each_day_at_6_and_the_pairs_at_6_30_in_bogota() {
        let metrics = Metrics::new(SERVICE).unwrap();
        let provider_metrics = ProviderMetrics::register(metrics.registry()).unwrap();
        let url = SourceUrl::parse("https://127.0.0.1/").unwrap();
        let user_agent = UserAgent::new(SERVICE.name, SERVICE.version).unwrap();

        let jobs = jobs(
            &url,
            &url,
            &user_agent,
            &provider_metrics,
            Arc::new(RateRepository::new(&closed_pools().await)),
            Arc::new(SystemClock),
        )
        .unwrap();

        let planned: Vec<_> = jobs
            .iter()
            .map(|job| (job.name(), job.schedule()))
            .collect();
        assert_eq!(
            planned,
            [
                ("fx_trm", Schedule::Daily(time!(06:00))),
                ("fx_pairs", Schedule::Daily(time!(06:30))),
            ]
        );
    }
}
