//! `Observation`: the value of a series in a month (BAR-39 plan R2, R2b).

use rust_decimal::Decimal;

use super::left_out::LeftOut;
use super::percent::Percent;
use super::period::Period;
use super::series::Series;

/// A month of a series as its source publishes it: the text it calls the period, and the value,
/// which the source may leave without a number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedMonth {
    pub period: String,
    pub value: Option<Decimal>,
}

/// The value of a series in a month.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observation {
    pub period: Period,
    pub value: Percent,
}

/// A published month that is not kept, and why; none when its period is no month.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeftOutMonth {
    pub period: Option<Period>,
    pub reason: LeftOut,
}

/// The newest month of a series, and the calendar month before it when that one is kept, so that
/// the two always compare a month with the one before (R11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatestFigures {
    pub series: Series,
    pub latest: Observation,
    pub previous: Option<Observation>,
}

impl Observation {
    /// Reads a published month, which must be one of those asked for: from `from` to `to`, the
    /// last that has ended. A later one would stand as the latest until the calendar passed it.
    pub fn read(
        published: &PublishedMonth,
        from: Period,
        to: Period,
    ) -> Result<Self, LeftOutMonth> {
        let period = Period::parse(&published.period).map_err(|_| LeftOutMonth {
            period: None,
            reason: LeftOut::PeriodNotAMonth,
        })?;
        let left_out = |reason| LeftOutMonth {
            period: Some(period),
            reason,
        };
        if period < from || period > to {
            return Err(left_out(LeftOut::PeriodOutOfRange));
        }
        let value = published
            .value
            .ok_or_else(|| left_out(LeftOut::ValueMissing))?;
        let value = Percent::new(value).map_err(|_| left_out(LeftOut::ValueOutOfRange))?;
        Ok(Self { period, value })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::percent::tests::percent;
    use crate::domain::period::tests::period;
    use crate::testing::published;

    fn read(month: &PublishedMonth) -> Result<Observation, LeftOutMonth> {
        Observation::read(month, period("2024-12"), period("2026-12"))
    }

    #[test]
    fn a_month_asked_for_is_read_with_its_value_rounded() {
        for text in ["2024-12", "2026-11", "2026-12"] {
            let read = read(&published(text, "6.6171")).unwrap();
            let value = percent("6.62");
            assert_eq!(
                read,
                Observation {
                    period: period(text),
                    value
                }
            );
        }
    }

    #[test]
    fn any_other_is_left_out_with_its_reason() {
        let valueless = PublishedMonth {
            period: "2026-11".to_owned(),
            value: None,
        };
        for (month, named, reason) in [
            (published("2026-Q4", "6.62"), None, LeftOut::PeriodNotAMonth),
            (
                published("2024-11", "6.62"),
                Some("2024-11"),
                LeftOut::PeriodOutOfRange,
            ),
            (
                published("2027-01", "6.62"),
                Some("2027-01"),
                LeftOut::PeriodOutOfRange,
            ),
            (valueless, Some("2026-11"), LeftOut::ValueMissing),
            (
                published("2026-11", "1000.01"),
                Some("2026-11"),
                LeftOut::ValueOutOfRange,
            ),
        ] {
            let left_out = LeftOutMonth {
                period: named.map(period),
                reason,
            };
            assert_eq!(read(&month), Err(left_out), "{month:?}");
        }
    }
}
