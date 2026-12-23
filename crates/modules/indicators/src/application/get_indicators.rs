//! `GetIndicators`: the latest official figures and the TRM (BAR-32 spec §3.13; BAR-39 plan R11).

use std::sync::Arc;

use barras_kernel::fixed_code::FixedCode as _;
use barras_kernel::{Clock, Currency, bogota_date, both};

use crate::domain::attribution::Attribution;
use crate::domain::errors::IndicatorsError;
use crate::domain::in_force::RateInForce;
use crate::domain::observation::Observation;
use crate::domain::series::Series;
use crate::ports::{ObservationStore, RateStore};

/// The figures, each as it stands: one that is missing never hides the others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetIndicatorsOutput {
    /// Every series, in the order of `Series::ALL`.
    pub series: Vec<SeriesFigures>,
    /// The dollar's rate in force on the Bogotá day, with the day it is of; none before the first.
    pub trm: Option<RateInForce>,
    /// Whom the figures shown are owed to, each once.
    pub sources: Vec<Attribution>,
}

/// The newest month of a series, none while it has none, and the calendar month before it, none when
/// that one is not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeriesFigures {
    pub series: Series,
    pub latest: Option<Observation>,
    pub previous: Option<Observation>,
}

/// The latest month of each series and the TRM of the day, read at once.
pub struct GetIndicators {
    pub observations: Arc<dyn ObservationStore>,
    pub rates: Arc<dyn RateStore>,
    pub series_attribution: Attribution,
    pub trm_attribution: Attribution,
    pub clock: Arc<dyn Clock>,
}

impl GetIndicators {
    pub async fn execute(&self) -> Result<GetIndicatorsOutput, IndicatorsError> {
        let days = [bogota_date(self.clock.now())];
        let (figures, rates) = both(
            self.observations.latest(),
            self.rates.in_force(&days, &[Currency::USD]),
        )
        .await;
        let (figures, trm) = (figures?, rates?.into_iter().next());
        let series = Series::ALL
            .iter()
            .map(|&series| {
                let of = figures.iter().find(|figures| figures.series == series);
                SeriesFigures {
                    series,
                    latest: of.map(|figures| figures.latest),
                    previous: of.and_then(|figures| figures.previous),
                }
            })
            .collect();
        let sources = [
            (!figures.is_empty()).then_some(self.series_attribution),
            trm.map(|_| self.trm_attribution),
        ];
        Ok(GetIndicatorsOutput {
            series,
            trm,
            sources: sources.into_iter().flatten().collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use time::macros::{date, datetime};

    use super::*;
    use crate::application::tests::{assert_unavailable, usd};
    use crate::testing::{DANE, Fakes, TRM, observation};

    fn fakes() -> Fakes {
        let fakes = Fakes::default();
        // Still the 22nd in Bogotá.
        fakes.clock.set(datetime!(2026-12-23 02:00 UTC));
        fakes
    }

    #[tokio::test]
    async fn it_answers_each_series_with_the_month_before_and_the_trm_of_bogotas_day() {
        let fakes = fakes();
        fakes.observations.hold(
            Series::Inflation,
            &["2026-09", "2026-11", "2026-10"].map(|month| observation(month, "6.3")),
        );
        // October is not kept, and September is not the month before November.
        fakes.observations.hold(
            Series::Unemployment,
            &["2026-09", "2026-11"].map(|month| observation(month, "8.4")),
        );
        fakes.store.hold(&[
            usd(date!(2026 - 12 - 22), "4012.35"),
            usd(date!(2026 - 12 - 23), "4100"),
        ]);

        let output = fakes.get_indicators().execute().await.unwrap();

        let figures = |series, latest, previous| SeriesFigures {
            series,
            latest,
            previous,
        };
        assert_eq!(
            output.series,
            [
                figures(
                    Series::Inflation,
                    Some(observation("2026-11", "6.3")),
                    Some(observation("2026-10", "6.3"))
                ),
                figures(
                    Series::Unemployment,
                    Some(observation("2026-11", "8.4")),
                    None
                ),
            ]
        );
        assert_eq!(output.trm.unwrap().valid_on, date!(2026 - 12 - 22));
        assert_eq!(output.sources, [DANE, TRM]);
    }

    #[tokio::test]
    async fn a_figure_that_is_missing_hides_no_other_and_owes_no_one() {
        let nothing = fakes().get_indicators().execute().await.unwrap();
        assert_eq!((nothing.trm, nothing.sources), (None, vec![]));
        assert_eq!(nothing.series.len(), 2);
        assert!(nothing.series.iter().all(|series| series.latest.is_none()));

        let trm_alone = fakes();
        trm_alone
            .store
            .hold(&[usd(date!(2026 - 12 - 18), "4012.35")]);
        let output = trm_alone.get_indicators().execute().await.unwrap();
        // The one in force, with its own day.
        assert_eq!(output.trm.unwrap().valid_on, date!(2026 - 12 - 18));
        assert_eq!(output.sources, [TRM]);

        let series_alone = fakes();
        series_alone
            .observations
            .hold(Series::Unemployment, &[observation("2026-10", "8.4")]);
        let output = series_alone.get_indicators().execute().await.unwrap();
        assert_eq!(output.sources, [DANE]);
        assert_eq!(output.series[0].latest, None);
    }

    #[tokio::test]
    async fn it_fails_when_either_store_does() {
        let figures_down = fakes();
        figures_down.observations.outage.set(true);
        assert_unavailable(figures_down.get_indicators().execute().await);

        let rates_down = fakes();
        rates_down.store.outage.set(true);
        assert_unavailable(rates_down.get_indicators().execute().await);
    }
}
