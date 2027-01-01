//! `BarRange`: how far back a chart goes (BAR-32 spec §3.8; BAR-36 plan R4; BAR-56 plan R1).

use barras_kernel::Feature;
use barras_kernel::fixed_code::FixedCode;

/// How far back a chart goes from now: a window of time, not a period of the calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarRange {
    /// The last 24 hours, by minutes.
    Day,
    /// The last 7 days, by hours.
    Week,
    /// The last 30 days, by hours.
    Month,
    /// The last 366 days, by days of Bogotá.
    Year,
    /// Every day there is, by days of Bogotá, or by weeks once they are many.
    All,
}

impl BarRange {
    /// The feature a plan needs to see it; none when every plan does.
    pub fn feature(self) -> Option<Feature> {
        match self {
            Self::Day | Self::Week | Self::Month => None,
            Self::Year | Self::All => Some(Feature::FullHistory),
        }
    }
}

impl FixedCode for BarRange {
    const ALL: &'static [Self] = &[Self::Day, Self::Week, Self::Month, Self::Year, Self::All];

    fn code(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
            Self::All => "all",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<BarRange>(&["day", "week", "month", "year", "all"], "decade");
    }

    #[test]
    fn the_year_and_everything_need_the_full_history() {
        let features = <BarRange as FixedCode>::ALL
            .iter()
            .map(|range| range.feature());
        let full = Some(Feature::FullHistory);
        assert_eq!(features.collect::<Vec<_>>(), [None, None, None, full, full]);
    }
}
