//! `InstitutionGroup`: the kinds of institution onboarding's step 3 groups its list by
//! (BAR-96 spec §3.6).

use super::fixed_code::FixedCode;

/// The kind of an institution. `Other` is the group of the one institution that stands for
/// any the list lacks, whatever its kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InstitutionGroup {
    Bank,
    NeobankOrWallet,
    ExchangeOrBroker,
    Other,
}

impl FixedCode for InstitutionGroup {
    const ALL: &'static [Self] = &[
        Self::Bank,
        Self::NeobankOrWallet,
        Self::ExchangeOrBroker,
        Self::Other,
    ];

    fn code(self) -> &'static str {
        match self {
            Self::Bank => "bank",
            Self::NeobankOrWallet => "neobank_or_wallet",
            Self::ExchangeOrBroker => "exchange_or_broker",
            Self::Other => "other",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::fixed_code::tests::assert_catalog;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<InstitutionGroup>(
            &["bank", "neobank_or_wallet", "exchange_or_broker", "other"],
            "insurer",
        );
    }
}
