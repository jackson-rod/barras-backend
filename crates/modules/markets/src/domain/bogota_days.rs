//! `bogota_days`: a pair's days of Bogotá, built from its hours, since the source's own days start
//! at midnight UTC (BAR-34 plan R5); and `closing_span_of`, where the bar that
//! closes one such day is looked for.

use std::collections::BTreeMap;
use std::ops::Range;

use barras_kernel::{bogota_date, bogota_midnight};
use time::{Date, OffsetDateTime};

use super::bar::{Bar, BarError, BarFigures};
use super::bar_interval::BarInterval;
use super::market_number::{MarketNumber, MarketNumberError};
use super::market_quote::IN_FORCE_FOR;

/// The day bar of each Bogotá day that the hours touch, the oldest first, from the hours given:
/// a day given in part makes a bar of that part. The hours come in any order, and one given twice
/// counts once, as given last. A day whose volume no number holds is refused alone.
pub fn bogota_days(hours: &[Bar]) -> Vec<Result<Bar, BarError>> {
    let hours: BTreeMap<_, _> = hours
        .iter()
        .map(|hour| (hour.starts_at(), hour.figures()))
        .collect();
    let mut days: BTreeMap<Date, Result<BarFigures, MarketNumberError>> = BTreeMap::new();
    for (starts_at, hour) in hours {
        days.entry(bogota_date(starts_at))
            .and_modify(|day| *day = day.and_then(|day| followed_by(day, hour)))
            .or_insert(Ok(hour));
    }
    days.into_iter()
        .map(|(day, figures)| Bar::new(BarInterval::Day, bogota_midnight(day), figures?))
        .collect()
}

/// The instants among which the last bar to start closes a day of Bogotá: the 7 days that end with
/// it, as long as a quote is in force. So a day without a bar of its own closes at the price before
/// it, which is what a quote still in force would say, and not at none.
pub fn closing_span_of(day: Date) -> Range<OffsetDateTime> {
    // The calendar's last day has no next: it ends where it starts.
    let end = bogota_midnight(day.next_day().unwrap_or(day));
    end - IN_FORCE_FOR..end
}

/// The figures of a time so far, as a day's, with those of what follows, as its next hour.
pub(crate) fn followed_by(
    so_far: BarFigures,
    next: BarFigures,
) -> Result<BarFigures, MarketNumberError> {
    Ok(BarFigures {
        open: so_far.open,
        high: so_far.high.max(next.high),
        low: so_far.low.min(next.low),
        close: next.close,
        volume: MarketNumber::new(so_far.volume.decimal() + next.volume.decimal())?,
    })
}

#[cfg(test)]
mod tests {
    use time::macros::{date, datetime};

    use super::*;
    use crate::domain::market_number::MarketPrice;

    /// A bar of a start, with its open, high, low, close and volume.
    fn bar(interval: BarInterval, starts_at: OffsetDateTime, figures: [&str; 5]) -> Bar {
        let [open, high, low, close, volume] = figures;
        let price = |text| MarketPrice::parse(text).unwrap();
        let figures = BarFigures {
            open: price(open),
            high: price(high),
            low: price(low),
            close: price(close),
            volume: MarketNumber::parse(volume).unwrap(),
        };
        Bar::new(interval, starts_at, figures).unwrap()
    }

    fn hour(starts_at: OffsetDateTime, figures: [&str; 5]) -> Bar {
        bar(BarInterval::Hour, starts_at, figures)
    }

    #[test]
    fn a_day_runs_from_bogotas_midnight_and_sums_its_hours_in_any_order() {
        let last_of_the_20th = hour(datetime!(2026-12-21 04:00 UTC), ["9", "9", "8", "8", "1"]);
        let first = hour(
            datetime!(2026-12-21 05:00 UTC),
            ["5", "6", "4", "5.5", "1.5"],
        );
        let middle = hour(datetime!(2026-12-21 06:00 UTC), ["5.5", "7", "5", "6", "2"]);
        let last = hour(
            datetime!(2026-12-22 04:00 UTC),
            ["6", "6", "3", "3.5", "0.25"],
        );
        let days = bogota_days(&[last, first, last_of_the_20th, middle]);
        let expected = [
            bar(
                BarInterval::Day,
                datetime!(2026-12-20 05:00 UTC),
                ["9", "9", "8", "8", "1"],
            ),
            bar(
                BarInterval::Day,
                datetime!(2026-12-21 05:00 UTC),
                ["5", "7", "3", "3.5", "3.75"],
            ),
        ];
        assert_eq!(days, expected.map(Ok));
    }

    // As the early years are: an hour without a trade has the last price and a volume of zero.
    #[test]
    fn a_day_with_hours_without_a_trade_keeps_their_price_and_a_day_of_them_has_no_volume() {
        let quiet = |start| hour(start, ["10.9", "10.9", "10.9", "10.9", "0"]);
        let days = bogota_days(&[
            quiet(datetime!(2011-08-19 05:00 UTC)),
            quiet(datetime!(2011-08-19 06:00 UTC)),
            quiet(datetime!(2011-08-20 05:00 UTC)),
            hour(
                datetime!(2011-08-20 06:00 UTC),
                ["11", "12", "11", "11.5", "0.5"],
            ),
        ]);
        let day = |start, figures| Ok(bar(BarInterval::Day, start, figures));
        let expected = [
            day(
                datetime!(2011-08-19 05:00 UTC),
                ["10.9", "10.9", "10.9", "10.9", "0"],
            ),
            day(
                datetime!(2011-08-20 05:00 UTC),
                ["10.9", "12", "10.9", "11.5", "0.5"],
            ),
        ];
        assert_eq!(days, expected);
    }

    #[test]
    fn an_hour_given_twice_counts_once_as_given_last() {
        let start = datetime!(2026-12-21 05:00 UTC);
        let partial = hour(start, ["5", "5", "5", "5", "1"]);
        let whole = hour(start, ["5", "6", "5", "6", "3"]);
        let day = bar(BarInterval::Day, start, ["5", "6", "5", "6", "3"]);
        assert_eq!(bogota_days(&[partial, whole]), [Ok(day)]);
    }

    #[test]
    fn a_day_whose_volume_no_number_holds_is_refused_and_the_others_stay() {
        let half = "500000000000000000";
        let flat = |start, volume| hour(start, ["5", "5", "5", "5", volume]);
        let days = bogota_days(&[
            flat(datetime!(2026-12-20 05:00 UTC), half),
            flat(datetime!(2026-12-20 06:00 UTC), half),
            flat(datetime!(2026-12-21 05:00 UTC), half),
        ]);
        let refused = BarError::Number(MarketNumberError::OutOfBounds);
        assert_eq!(days[0], Err(refused));
        assert_eq!(days[1].map(|day| day.starts_at().day()), Ok(21));
        assert_eq!(days.len(), 2);
    }

    #[test]
    fn a_day_closes_within_the_7_days_that_end_at_its_midnight_in_bogota() {
        let span = closing_span_of(date!(2026 - 12 - 21));
        assert_eq!(
            span,
            datetime!(2026-12-15 05:00 UTC)..datetime!(2026-12-22 05:00 UTC)
        );
        assert_eq!(closing_span_of(Date::MAX).end, bogota_midnight(Date::MAX));
    }

    #[test]
    fn no_hours_make_no_days() {
        assert_eq!(bogota_days(&[]), []);
    }
}
