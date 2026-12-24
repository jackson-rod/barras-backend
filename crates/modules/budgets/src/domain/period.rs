//! `Period`: how long a budget's limit is for (BAR-43 spec §3.6).

use barras_kernel::fixed_code::FixedCode;

/// The calendar month, or the week from Monday to Sunday, of the person's time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Period {
    Month,
    Week,
}

impl FixedCode for Period {
    const ALL: &'static [Self] = &[Self::Month, Self::Week];

    fn code(self) -> &'static str {
        match self {
            Self::Month => "month",
            Self::Week => "week",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    #[test]
    fn the_codes_are_the_ones_the_app_knows() {
        assert_catalog::<Period>(&["month", "week"], "year");
    }
}
