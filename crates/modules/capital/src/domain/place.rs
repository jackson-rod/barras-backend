//! `Place`: an account or an investment as another module sees it, one a goal's money is in (BAR-50
//! spec §3.8; BAR-51 plan R5). An archived one is still a place: the money may be there.

use barras_kernel::Currency;

use crate::domain::account::{Account, AccountId};
use crate::domain::account_kind::AccountKind;
use crate::domain::asset_class::AssetClass;
use crate::domain::figure::Figure;
use crate::domain::investment::{Investment, InvestmentId};
use crate::domain::valuation::{InstrumentPrice, Valuation};

/// The id of a place, which says what it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceId {
    Account(AccountId),
    Investment(InvestmentId),
}

/// What a place is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceKind {
    Account(AccountKind),
    Investment(AssetClass),
}

/// What a store keeps under an id, active or archived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept<T> {
    pub record: T,
    pub is_archived: bool,
}

/// A place as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub id: PlaceId,
    pub kind: PlaceKind,
    pub currency: Currency,
    /// An account's balance, below 0 when it is owed, or what an investment is worth.
    pub holds: Figure,
    pub is_archived: bool,
}

impl Place {
    pub fn of_account(kept: &Kept<Account>) -> Self {
        let account = &kept.record;
        Self {
            id: PlaceId::Account(account.id),
            kind: PlaceKind::Account(account.kind),
            currency: account.currency,
            holds: Figure::from(account.balance),
            is_archived: kept.is_archived,
        }
    }

    /// The investment, worth its market price in force or else what was entered, as the list of
    /// investments shows it (ADR-0049).
    pub fn of_investment(kept: &Kept<Investment>, prices: &[InstrumentPrice]) -> Self {
        let investment = &kept.record;
        let value = match Valuation::of(investment, prices) {
            Valuation::Market { value, .. } => value,
            Valuation::Entered => investment.value,
        };
        Self {
            id: PlaceId::Investment(investment.id),
            kind: PlaceKind::Investment(investment.class),
            currency: investment.currency,
            holds: Figure::from(value),
            is_archived: kept.is_archived,
        }
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::UserId;

    use super::*;
    use crate::application::tests::{bank, open};
    use crate::domain::figure::tests::figure;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn an_account_holds_its_balance_and_says_whether_it_is_archived() {
        let account = open(&Fakes::default(), bank(UserId::generate(), 1_250)).await;
        for is_archived in [false, true] {
            let kept = Kept {
                record: account.clone(),
                is_archived,
            };
            let expected = Place {
                id: PlaceId::Account(account.id),
                kind: PlaceKind::Account(AccountKind::Bank),
                currency: Currency::COP,
                holds: figure("12.50"),
                is_archived,
            };
            assert_eq!(Place::of_account(&kept), expected);
        }
    }
}
