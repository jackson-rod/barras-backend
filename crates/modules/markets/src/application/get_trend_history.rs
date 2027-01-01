//! `GetTrendHistory`: where an instrument was in the trends (BAR-53 spec §3.9; BAR-56 plan R7).

use std::sync::Arc;

use barras_kernel::{Clock, InstrumentId};

use crate::domain::errors::MarketsError;
use crate::domain::trend_history::{TrendHistory, TrendRange};
use crate::ports::TrendStore;

/// The past places of an instrument, listed or delisted, over a range back from now, whole. The
/// route asks for the plan that sees them.
pub struct GetTrendHistory {
    pub trends: Arc<dyn TrendStore>,
    pub clock: Arc<dyn Clock>,
}

impl GetTrendHistory {
    pub async fn execute(
        &self,
        instrument: InstrumentId,
        range: TrendRange,
    ) -> Result<TrendHistory, MarketsError> {
        let (interval, starts) = range.points(self.clock.now());
        let points = self.trends.history(instrument, interval, starts).await?;
        points
            .map(|points| TrendHistory { interval, points })
            .ok_or(MarketsError::InstrumentNotFound)
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::FixedClock;
    use time::macros::datetime;
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::bar_interval::BarInterval;
    use crate::domain::instrument::Instrument;
    use crate::domain::instrument_class::InstrumentClass::Crypto;
    use crate::domain::trend::{RankedInstrument, TrendRanking};
    use crate::domain::trend_history::TrendPoint;
    use crate::testing::{FakeInstruments, FakeMarkets, sample};

    const NOW: OffsetDateTime = datetime!(2026-12-22 15:07 UTC);

    async fn rank(markets: &FakeMarkets, one: &Instrument, at: OffsetDateTime, place: (u32, u8)) {
        let ranking = TrendRanking {
            computed_at: at,
            items: vec![RankedInstrument {
                instrument: one.id,
                symbol: one.symbol.clone(),
                rank: place.0,
                score: place.1,
                reasons: vec![],
            }],
        };
        markets.replace(&ranking).await.unwrap();
    }

    fn over(markets: &Arc<FakeMarkets>) -> GetTrendHistory {
        GetTrendHistory {
            trends: markets.clone(),
            clock: Arc::new(FixedClock::new(NOW)),
        }
    }

    fn point(starts_at: OffsetDateTime, rank: u32, score: u8) -> TrendPoint {
        TrendPoint {
            starts_at,
            rank,
            score,
        }
    }

    #[tokio::test]
    async fn the_hours_of_a_range_are_those_it_was_ranked_in_and_a_day_is_its_best_place() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        // Delisted, whose history stays.
        let catalog = FakeInstruments::default().and_delisted([bitcoin.clone()]);
        let markets = Arc::new(FakeMarkets::of(catalog));
        let week = datetime!(2026-12-15 16:00 UTC);
        for (at, place) in [
            (week - Duration::HOUR, (9, 1)),
            (week, (4, 60)),
            // The last hour of the 21st in Bogotá, and three of the 22nd.
            (datetime!(2026-12-22 04:00 UTC), (1, 99)),
            (datetime!(2026-12-22 05:00 UTC), (3, 70)),
            (datetime!(2026-12-22 06:00 UTC), (2, 80)),
            (datetime!(2026-12-22 15:00 UTC), (2, 85)),
        ] {
            rank(&markets, &bitcoin, at, place).await;
        }

        let week_of = over(&markets).execute(bitcoin.id, TrendRange::Week).await;
        let year_of = over(&markets).execute(bitcoin.id, TrendRange::Year).await;

        let (hours, days) = (week_of.unwrap(), year_of.unwrap());
        assert_eq!(hours.interval, BarInterval::Hour);
        assert_eq!(hours.points.len(), 5);
        assert_eq!(hours.points[0], point(week, 4, 60));
        assert_eq!(
            hours.points[4],
            point(datetime!(2026-12-22 15:00 UTC), 2, 85)
        );
        assert_eq!(days.interval, BarInterval::Day);
        assert_eq!(
            days.points,
            [
                point(datetime!(2026-12-15 05:00 UTC), 4, 60),
                point(datetime!(2026-12-21 05:00 UTC), 1, 99),
                point(datetime!(2026-12-22 05:00 UTC), 2, 85),
            ]
        );
    }

    #[tokio::test]
    async fn one_never_ranked_has_no_points_an_id_of_none_is_not_found_and_an_outage_unavailable() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let markets = Arc::new(FakeMarkets::of(FakeInstruments::with([bitcoin.clone()])));
        let use_case = over(&markets);

        let none = use_case.execute(bitcoin.id, TrendRange::Month).await;
        assert_eq!(none.unwrap().points, []);
        let unknown = InstrumentId::generate();
        let missing = use_case.execute(unknown, TrendRange::Month).await;
        assert_code(missing, MarketsError::INSTRUMENT_NOT_FOUND);
        markets.instruments.outage.set(true);
        let down = use_case.execute(bitcoin.id, TrendRange::Month).await;
        assert_code(down, MarketsError::UNAVAILABLE);
    }
}
