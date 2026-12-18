//! The rate in force: a currency's rate on a day is that of its latest row at or before the day
//! (BAR-22 spec §3.6; BAR-21 plan S2).

use barras_kernel::Currency;
use time::Date;

use super::rate::{CopPerUnit, Rate, RateSource};

/// A currency's rate in force on a day asked: the day, the currency, and the day, value and
/// source of the row in force on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateInForce {
    pub day: Date,
    pub currency: Currency,
    pub valid_on: Date,
    pub cop_per_unit: CopPerUnit,
    pub source: RateSource,
}

/// The rate in force of each currency on each day, day by day in the order given, and each
/// day's currencies in the order given. A currency with no row at or before a day is absent
/// for that day. The store's `in_force` answers the same in one statement; the fake store calls
/// this.
pub fn pick(rows: &[Rate], days: &[Date], currencies: &[Currency]) -> Vec<RateInForce> {
    days.iter()
        .flat_map(|&day| {
            currencies
                .iter()
                .filter_map(move |&currency| in_force_on(rows, day, currency))
        })
        .collect()
}

fn in_force_on(rows: &[Rate], day: Date, currency: Currency) -> Option<RateInForce> {
    rows.iter()
        .filter(|row| row.currency == currency && row.valid_on <= day)
        .max_by_key(|row| row.valid_on)
        .map(|row| RateInForce {
            day,
            currency,
            valid_on: row.valid_on,
            cop_per_unit: row.cop_per_unit,
            source: row.source,
        })
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;
    use crate::domain::rate::tests::rate;

    fn row(currency: Currency, valid_on: Date, value: &str) -> Rate {
        Rate {
            currency,
            valid_on,
            cop_per_unit: rate(value),
            source: RateSource::DatosGovCo,
        }
    }

    fn in_force(day: Date, row: Rate) -> RateInForce {
        RateInForce {
            day,
            currency: row.currency,
            valid_on: row.valid_on,
            cop_per_unit: row.cop_per_unit,
            source: row.source,
        }
    }

    #[test]
    fn the_row_of_the_day_is_in_force() {
        let rows = [
            row(Currency::USD, date!(2026 - 12 - 17), "3470.10"),
            row(Currency::USD, date!(2026 - 12 - 18), "3459.43"),
            row(Currency::USD, date!(2026 - 12 - 19), "3440.00"),
        ];
        let day = date!(2026 - 12 - 18);
        assert_eq!(
            pick(&rows, &[day], &[Currency::USD]),
            [in_force(day, rows[1])]
        );
    }

    #[test]
    fn after_a_gap_the_latest_row_before_it_is_in_force() {
        let rows = [
            row(Currency::USD, date!(2026 - 12 - 14), "3480.00"),
            row(Currency::USD, date!(2026 - 12 - 16), "3470.10"),
        ];
        let day = date!(2026 - 12 - 18);
        assert_eq!(
            pick(&rows, &[day], &[Currency::USD]),
            [in_force(day, rows[1])]
        );
    }

    #[test]
    fn before_the_first_row_no_rate_is_in_force() {
        let rows = [row(Currency::USD, date!(2026 - 12 - 16), "3470.10")];
        assert_eq!(pick(&rows, &[date!(2026 - 12 - 15)], &[Currency::USD]), []);
    }

    #[test]
    fn each_currency_is_in_force_on_its_own() {
        let rows = [
            row(Currency::USD, date!(2026 - 12 - 18), "3459.43"),
            row(Currency::EUR, date!(2026 - 12 - 16), "3706.386535"),
            row(Currency::EUR, date!(2026 - 12 - 19), "3710.00"),
            row(Currency::VES, date!(2026 - 12 - 18), "3.677231"),
        ];
        let day = date!(2026 - 12 - 18);
        assert_eq!(
            pick(&rows, &[day], &[Currency::EUR, Currency::USD]),
            [in_force(day, rows[1]), in_force(day, rows[0])]
        );
    }

    #[test]
    fn each_day_is_answered_in_the_order_given() {
        let rows = [
            row(Currency::USD, date!(2026 - 12 - 16), "3470.10"),
            row(Currency::EUR, date!(2026 - 12 - 17), "3706.386535"),
        ];
        let (later, earlier) = (date!(2026 - 12 - 17), date!(2026 - 12 - 16));
        assert_eq!(
            pick(&rows, &[later, earlier], &[Currency::USD, Currency::EUR]),
            [
                in_force(later, rows[0]),
                in_force(later, rows[1]),
                in_force(earlier, rows[0]),
            ]
        );
    }
}
