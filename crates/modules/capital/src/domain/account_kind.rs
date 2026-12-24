//! `AccountKind`: where an account's money is kept (BAR-22 spec §3.4).

use barras_kernel::Institution;
use barras_kernel::fixed_code::FixedCode;
use rust_decimal::Decimal;

use crate::domain::balance::Balance;

/// Where an account's money is kept: at a bank, an exchange or a broker, or as cash. A credit card
/// keeps none: its balance below 0 is what the person owes on it (BAR-114 plan R9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AccountKind {
    Bank,
    Exchange,
    Broker,
    Cash,
    CreditCard,
}

impl AccountKind {
    /// Whether an account of this kind may have `institution`: cash is held by none, and every
    /// other kind by one. The institution's group is not judged against the kind: a Nu account
    /// may be a savings account or a wallet (§3.4).
    pub fn fits(self, institution: Option<Institution>) -> bool {
        match self {
            Self::Cash => institution.is_none(),
            Self::Bank | Self::Exchange | Self::Broker | Self::CreditCard => institution.is_some(),
        }
    }

    /// Whether a person may write `balance` by hand in an account of this kind: a card has a debt
    /// the day it is added, so it takes either sign, and every other kind 0 or more. What moves
    /// the account may take any kind below 0 (ADR-0055).
    pub fn takes(self, balance: Balance) -> bool {
        self == Self::CreditCard || balance.amount() >= Decimal::ZERO
    }
}

impl FixedCode for AccountKind {
    const ALL: &'static [Self] = &[
        Self::Bank,
        Self::Exchange,
        Self::Broker,
        Self::Cash,
        Self::CreditCard,
    ];

    fn code(self) -> &'static str {
        match self {
            Self::Bank => "bank",
            Self::Exchange => "exchange",
            Self::Broker => "broker",
            Self::Cash => "cash",
            Self::CreditCard => "credit_card",
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::fixed_code::assert_catalog;

    use super::*;

    #[test]
    fn its_codes_are_these_in_this_order() {
        assert_catalog::<AccountKind>(
            &["bank", "exchange", "broker", "cash", "credit_card"],
            "savings",
        );
    }

    #[test]
    fn a_card_takes_a_balance_of_either_sign_and_every_other_kind_0_or_more() {
        let balance = |amount: &str| Balance::new(amount.parse().unwrap()).unwrap();
        for &kind in AccountKind::ALL {
            let card = kind == AccountKind::CreditCard;
            assert!(kind.takes(balance("0")), "{kind:?}");
            assert!(kind.takes(balance("0.01")), "{kind:?}");
            assert_eq!(kind.takes(balance("-0.01")), card, "{kind:?}");
        }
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
