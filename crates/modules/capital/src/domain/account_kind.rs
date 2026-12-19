//! `AccountKind`: where an account's money is kept (BAR-22 spec §3.4).

use barras_kernel::Institution;
use barras_kernel::fixed_code::FixedCode;

/// Where an account's money is kept: at a bank, an exchange or a broker, or as cash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AccountKind {
    Bank,
    Exchange,
    Broker,
    Cash,
}

impl AccountKind {
    /// Whether an account of this kind may have `institution`: cash is held by none, and every
    /// other kind by one. The institution's group is not judged against the kind: a Nu account
    /// may be a savings account or a wallet (§3.4).
    pub fn fits(self, institution: Option<Institution>) -> bool {
        match self {
            Self::Cash => institution.is_none(),
            Self::Bank | Self::Exchange | Self::Broker => institution.is_some(),
        }
    }
}

impl FixedCode for AccountKind {
    const ALL: &'static [Self] = &[Self::Bank, Self::Exchange, Self::Broker, Self::Cash];

    fn code(self) -> &'static str {
        match self {
            Self::Bank => "bank",
            Self::Exchange => "exchange",
            Self::Broker => "broker",
            Self::Cash => "cash",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<AccountKind>(&["bank", "exchange", "broker", "cash"], "savings");
    }

    #[test]
    fn cash_takes_no_institution_and_every_other_kind_one() {
        for &kind in AccountKind::ALL {
            let cash = kind == AccountKind::Cash;
            assert_eq!(kind.fits(None), cash, "{kind:?} with none");
            for &institution in Institution::ALL {
                assert_eq!(
                    kind.fits(Some(institution)),
                    !cash,
                    "{kind:?} at {institution:?}"
                );
            }
        }
    }
}
