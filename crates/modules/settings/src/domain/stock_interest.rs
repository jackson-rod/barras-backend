//! `StockInterest`: a person's interest in stocks, onboarding's step 2 (BAR-96 spec §3.6).

use barras_kernel::fixed_code::FixedCode;

/// How a person stands towards stocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StockInterest {
    AlreadyInvest,
    Interested,
    NotNow,
}

impl FixedCode for StockInterest {
    const ALL: &'static [Self] = &[Self::AlreadyInvest, Self::Interested, Self::NotNow];

    fn code(self) -> &'static str {
        match self {
            Self::AlreadyInvest => "already_invest",
            Self::Interested => "interested",
            Self::NotNow => "not_now",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<StockInterest>(&["already_invest", "interested", "not_now"], "never");
    }
}
