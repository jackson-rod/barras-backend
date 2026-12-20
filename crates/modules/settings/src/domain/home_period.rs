//! `HomePeriod`: the period over which Home shows the change of a person's capital, which they set
//! in the menu (BAR-97 spec §3.13; BAR-28 plan S13).

use barras_kernel::fixed_code::FixedCode;

/// A period of Home's change. A person who sets none sees one day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HomePeriod {
    OneDay,
    SevenDays,
    ThirtyDays,
}

impl FixedCode for HomePeriod {
    const ALL: &'static [Self] = &[Self::OneDay, Self::SevenDays, Self::ThirtyDays];

    fn code(self) -> &'static str {
        match self {
            Self::OneDay => "one_day",
            Self::SevenDays => "seven_days",
            Self::ThirtyDays => "thirty_days",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<HomePeriod>(&["one_day", "seven_days", "thirty_days"], "one_year");
    }
}
