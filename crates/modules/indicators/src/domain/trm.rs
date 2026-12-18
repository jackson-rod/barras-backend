//! The TRM's periods, and the USD rate of each day they cover (BAR-21 plan R7).

use std::collections::{BTreeMap, BTreeSet};
use std::iter;

use barras_kernel::Currency;
use rust_decimal::Decimal;
use time::Date;

use super::left_out::LeftOut;
use super::rate::{CopPerUnit, Rate, RateSource};

/// The most days one period may cover. A weekend and a Monday holiday make 4, so a period
/// longer than 10 days is a mistake of the source.
pub const MAX_DAYS: i64 = 10;

/// A row of the TRM's source, as given: a value in force on every day from its first to its
/// last, both included. `days` decides whether it is valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrmPeriod {
    pub first_day: Date,
    pub last_day: Date,
    pub value: Decimal,
}

/// A period left out, named by its first day, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeftOutPeriod {
    pub first_day: Date,
    pub reason: LeftOut,
}

/// What some periods give: one USD rate per day, in the order of the days, and the periods
/// left out, in the order given.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrmDays {
    pub rates: Vec<Rate>,
    pub left_out: Vec<LeftOutPeriod>,
}

/// Keeps the valid periods and expands them into one USD rate per day. A period is left out
/// when it ends before it starts, covers more than `MAX_DAYS`, has a value that is not a rate,
/// or has a day that another valid period gives another value; a day two periods give the same
/// value is written once.
pub fn days(periods: &[TrmPeriod]) -> TrmDays {
    let values: Vec<Result<CopPerUnit, LeftOut>> = periods.iter().map(check).collect();
    // Every conflict is found before any period is dropped, so that both periods of one go,
    // whatever their order.
    let conflicts = days_in_conflict(periods, &values);
    let mut by_day = BTreeMap::new();
    let mut left_out = Vec::new();
    for (period, value) in periods.iter().zip(values) {
        let kept = value.and_then(|value| {
            if days_of(period).any(|day| conflicts.contains(&day)) {
                Err(LeftOut::DaysInConflict)
            } else {
                Ok(value)
            }
        });
        match kept {
            Ok(value) => by_day.extend(days_of(period).map(|day| (day, value))),
            Err(reason) => left_out.push(LeftOutPeriod {
                first_day: period.first_day,
                reason,
            }),
        }
    }
    let rates = by_day
        .into_iter()
        .map(|(valid_on, cop_per_unit)| Rate {
            currency: Currency::USD,
            valid_on,
            cop_per_unit,
            source: RateSource::DatosGovCo,
        })
        .collect();
    TrmDays { rates, left_out }
}

/// A period's value, unless the period is left out for itself.
fn check(period: &TrmPeriod) -> Result<CopPerUnit, LeftOut> {
    if period.last_day < period.first_day {
        return Err(LeftOut::PeriodReversed);
    }
    // A period covers one day more than lie between its ends.
    if (period.last_day - period.first_day).whole_days() >= MAX_DAYS {
        return Err(LeftOut::PeriodTooLong);
    }
    CopPerUnit::new(period.value).map_err(|_| LeftOut::RateNotValid)
}

/// The days that two periods with a value give different values. A period left out for itself
/// takes no part, so an old mistake never stops the valid period of the same day (R4).
fn days_in_conflict(
    periods: &[TrmPeriod],
    values: &[Result<CopPerUnit, LeftOut>],
) -> BTreeSet<Date> {
    let mut seen = BTreeMap::new();
    let mut conflicts = BTreeSet::new();
    for (period, value) in periods.iter().zip(values) {
        let Ok(value) = value else { continue };
        for day in days_of(period) {
            if **seen.entry(day).or_insert(value) != *value {
                conflicts.insert(day);
            }
        }
    }
    conflicts
}

/// Each day of a period that is not reversed, its first and last included. At the end of the
/// calendar the days stop, rather than panic.
fn days_of(period: &TrmPeriod) -> impl Iterator<Item = Date> {
    let last_day = period.last_day;
    iter::successors(Some(period.first_day), |day| day.next_day())
        .take_while(move |day| *day <= last_day)
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;
    use crate::domain::rate::tests::{decimal, rate};

    fn period(first_day: Date, last_day: Date, value: &str) -> TrmPeriod {
        TrmPeriod {
            first_day,
            last_day,
            value: decimal(value),
        }
    }

    fn usd(valid_on: Date, value: &str) -> Rate {
        Rate {
            currency: Currency::USD,
            valid_on,
            cop_per_unit: rate(value),
            source: RateSource::DatosGovCo,
        }
    }

    fn left_out(first_day: Date, reason: LeftOut) -> LeftOutPeriod {
        LeftOutPeriod { first_day, reason }
    }

    #[test]
    fn a_period_of_one_day_gives_that_day() {
        let day = date!(2026 - 12 - 18);
        let given = days(&[period(day, day, "3459.43")]);
        assert_eq!(given.rates, [usd(day, "3459.43")]);
        assert_eq!(given.left_out, []);
    }

    #[test]
    fn a_period_over_a_weekend_and_a_holiday_gives_each_of_its_days() {
        let given = days(&[period(
            date!(2026 - 11 - 14),
            date!(2026 - 11 - 17),
            "3712.27",
        )]);
        assert_eq!(
            given.rates,
            [
                usd(date!(2026 - 11 - 14), "3712.27"),
                usd(date!(2026 - 11 - 15), "3712.27"),
                usd(date!(2026 - 11 - 16), "3712.27"),
                usd(date!(2026 - 11 - 17), "3712.27"),
            ]
        );
        assert_eq!(given.left_out, []);
    }

    #[test]
    fn the_days_come_in_order_whatever_the_order_of_the_periods() {
        // The source answers its latest period first.
        let given = days(&[
            period(date!(2026 - 12 - 18), date!(2026 - 12 - 18), "3459.43"),
            period(date!(2026 - 12 - 16), date!(2026 - 12 - 17), "3470.10"),
        ]);
        assert_eq!(
            given.rates,
            [
                usd(date!(2026 - 12 - 16), "3470.10"),
                usd(date!(2026 - 12 - 17), "3470.10"),
                usd(date!(2026 - 12 - 18), "3459.43"),
            ]
        );
    }

    #[test]
    fn a_period_that_is_not_valid_is_left_out_and_the_others_are_kept() {
        let given = days(&[
            period(date!(2026 - 12 - 18), date!(2026 - 12 - 18), "3459.43"),
            period(date!(2026 - 12 - 10), date!(2026 - 12 - 09), "3500.00"),
            period(date!(2026 - 11 - 01), date!(2026 - 11 - 11), "3600.00"),
            period(date!(2026 - 12 - 01), date!(2026 - 12 - 01), "0"),
            period(date!(2026 - 12 - 02), date!(2026 - 12 - 02), "3510.0000001"),
        ]);
        assert_eq!(given.rates, [usd(date!(2026 - 12 - 18), "3459.43")]);
        assert_eq!(
            given.left_out,
            [
                left_out(date!(2026 - 12 - 10), LeftOut::PeriodReversed),
                left_out(date!(2026 - 11 - 01), LeftOut::PeriodTooLong),
                left_out(date!(2026 - 12 - 01), LeftOut::RateNotValid),
                left_out(date!(2026 - 12 - 02), LeftOut::RateNotValid),
            ]
        );
    }

    #[test]
    fn a_period_of_ten_days_is_kept() {
        let given = days(&[period(
            date!(2026 - 11 - 01),
            date!(2026 - 11 - 10),
            "3600.00",
        )]);
        assert_eq!(given.rates.len(), 10);
        assert_eq!(given.left_out, []);
    }

    #[test]
    fn a_day_two_periods_give_the_same_value_is_written_once() {
        let given = days(&[
            period(date!(2026 - 11 - 14), date!(2026 - 11 - 17), "3712.27"),
            period(date!(2026 - 11 - 17), date!(2026 - 11 - 18), "3712.270"),
        ]);
        let written: Vec<Date> = given.rates.iter().map(|rate| rate.valid_on).collect();
        assert_eq!(
            written,
            [
                date!(2026 - 11 - 14),
                date!(2026 - 11 - 15),
                date!(2026 - 11 - 16),
                date!(2026 - 11 - 17),
                date!(2026 - 11 - 18),
            ]
        );
        assert_eq!(given.left_out, []);
    }

    #[test]
    fn two_periods_that_give_a_day_different_values_are_both_left_out() {
        let periods = [
            period(date!(2026 - 12 - 18), date!(2026 - 12 - 18), "3459.43"),
            period(date!(2026 - 11 - 14), date!(2026 - 11 - 17), "3712.27"),
            period(date!(2026 - 11 - 17), date!(2026 - 11 - 18), "3700.00"),
        ];
        let given = days(&periods);
        assert_eq!(given.rates, [usd(date!(2026 - 12 - 18), "3459.43")]);
        assert_eq!(
            given.left_out,
            [
                left_out(date!(2026 - 11 - 14), LeftOut::DaysInConflict),
                left_out(date!(2026 - 11 - 17), LeftOut::DaysInConflict),
            ]
        );
        let mut reversed = periods;
        reversed.reverse();
        assert_eq!(days(&reversed).rates, given.rates);
        assert_eq!(days(&reversed).left_out.len(), 2);
    }

    #[test]
    fn a_period_left_out_for_itself_is_in_conflict_with_none() {
        // An old period that is not valid never stops the valid one of the same day (R4).
        let day = date!(2026 - 12 - 18);
        let given = days(&[period(day, day, "0"), period(day, day, "3459.43")]);
        assert_eq!(given.rates, [usd(day, "3459.43")]);
        assert_eq!(given.left_out, [left_out(day, LeftOut::RateNotValid)]);
    }

    #[test]
    fn a_period_at_the_end_of_the_calendar_gives_its_day() {
        let given = days(&[period(Date::MAX, Date::MAX, "3459.43")]);
        assert_eq!(given.rates, [usd(Date::MAX, "3459.43")]);
    }

    #[test]
    fn no_period_gives_nothing() {
        assert_eq!(days(&[]), TrmDays::default());
    }
}
