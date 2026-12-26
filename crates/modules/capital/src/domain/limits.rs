//! The limits on a person's accounts and investments (BAR-22 spec §3.4, §3.5), on the
//! movements of one (BAR-24 plan R3), and on their own categories, their transactions (BAR-43
//! spec §3.2, §3.4), their transfers (BAR-114 plan R11), their drafts (BAR-49 plan R5) and
//! what repeats every month (BAR-43 spec §3.17), each decided by a pure function that the store calls inside its step
//! (ADR-0039). Two requests at once cannot both pass one, but for those of the transactions and the
//! transfers.

use crate::domain::balance::Balance;
use crate::domain::errors::CapitalError;
use crate::domain::quantity::HeldQuantity;

pub use barras_kernel::claim::DELETED_LIMIT;

/// The most active accounts a person holds. So the list has no cursor: it never passes the 50
/// items of a page (ADR-0007).
pub const ACCOUNT_LIMIT: usize = 50;

/// The most accounts a person ever makes, archived ones included. An archived one is kept for good
/// with its transactions, and deleting the person deletes those account by account, so their number
/// bounds the time it takes.
pub const ACCOUNT_TOTAL_LIMIT: usize = 200;

/// The most active investments a person holds, for the reason of `ACCOUNT_LIMIT`.
pub const INVESTMENT_LIMIT: usize = 50;

/// The most investments a person ever makes, archived ones included, for the reason of
/// `ACCOUNT_TOTAL_LIMIT`: each keeps up to `MOVEMENT_LIMIT` movements.
pub const INVESTMENT_TOTAL_LIMIT: usize = 200;

/// The most active categories of their own a person holds, of both kinds together (BAR-43 spec
/// §3.4).
pub const CATEGORY_LIMIT: usize = 30;

/// The most categories of their own a person ever makes, archived ones included. An archived one is
/// kept for good and the list answers them all without a cursor, so without this a person who
/// creates and archives in turn would make it grow without end.
pub const CATEGORY_TOTAL_LIMIT: usize = 200;

/// The most movements an investment has, of every kind: each new one replays them all in one
/// request, so their number bounds its time.
pub const MOVEMENT_LIMIT: usize = 5_000;

/// The most transactions a person keeps, some 27 a day for ten years: a deletion makes room. Their
/// number bounds the time a month, a page and the deletion of the person take.
pub const TRANSACTION_LIMIT: usize = 100_000;

/// The most transfers a person keeps, for the reasons of `TRANSACTION_LIMIT`.
pub const TRANSFER_LIMIT: usize = 100_000;

/// The most drafts that wait for a person at once.
pub const DRAFT_LIMIT: usize = 100;

/// The most drafts a person ever has, closed ones included. What is left of a closed one stays for
/// good, to tell its source, so their number bounds the time the deletion of the person takes.
pub const DRAFT_TOTAL_LIMIT: usize = 100_000;

/// The most repetitions a person has, those that an archived account stopped included, for the
/// reason of `ACCOUNT_LIMIT`. A stopped one leaves no row, so nothing bounds how many they ever make.
pub const REPETITION_LIMIT: usize = 50;

/// Whether a person who holds `active` active accounts, of the `all` they ever made, may add one.
pub fn may_add(active: usize, all: usize) -> Result<(), CapitalError> {
    if active < ACCOUNT_LIMIT && all < ACCOUNT_TOTAL_LIMIT {
        Ok(())
    } else {
        Err(CapitalError::AccountLimitReached)
    }
}

/// Whether an account with `balance` may be archived: only an empty one, so that no money leaves
/// the person's capital unseen.
pub fn may_archive(balance: Balance) -> Result<(), CapitalError> {
    if balance.is_zero() {
        Ok(())
    } else {
        Err(CapitalError::AccountNotEmpty)
    }
}

/// Whether a person who holds `active` active investments, of the `all` they ever made, may add one.
pub fn may_add_investment(active: usize, all: usize) -> Result<(), CapitalError> {
    if active < INVESTMENT_LIMIT && all < INVESTMENT_TOTAL_LIMIT {
        Ok(())
    } else {
        Err(CapitalError::InvestmentLimitReached)
    }
}

/// Whether a person who holds `active` active categories of their own, of the `all` they ever made,
/// may add one.
pub fn may_add_category(active: usize, all: usize) -> Result<(), CapitalError> {
    if active < CATEGORY_LIMIT && all < CATEGORY_TOTAL_LIMIT {
        Ok(())
    } else {
        Err(CapitalError::CategoryLimitReached)
    }
}

/// Whether an investment with `recorded` movements may take another, of a person with `deleted`
/// records deleted, of any kind, whose claims still guard their ids.
pub fn may_add_movement(recorded: usize, deleted: usize) -> Result<(), CapitalError> {
    if recorded < MOVEMENT_LIMIT && deleted < DELETED_LIMIT {
        Ok(())
    } else {
        Err(CapitalError::MovementLimitReached)
    }
}

/// Whether a person who keeps `recorded` transactions may record another, with `deleted` as
/// `may_add_movement` takes it. The two never add up: whoever deletes one makes room for another.
pub fn may_record_transaction(recorded: usize, deleted: usize) -> Result<(), CapitalError> {
    if recorded < TRANSACTION_LIMIT && deleted < DELETED_LIMIT {
        Ok(())
    } else {
        Err(CapitalError::TransactionLimitReached)
    }
}

/// Whether a person who keeps `recorded` transfers may record another, with `deleted` as
/// `may_record_transaction` takes it.
pub fn may_record_transfer(recorded: usize, deleted: usize) -> Result<(), CapitalError> {
    if recorded < TRANSFER_LIMIT && deleted < DELETED_LIMIT {
        Ok(())
    } else {
        Err(CapitalError::TransferLimitReached)
    }
}

/// Whether a source never read before may make a draft of a person who has `ready` drafts waiting, of
/// the `all` they ever had.
pub fn may_draft(ready: usize, all: usize) -> Result<(), CapitalError> {
    if ready < DRAFT_LIMIT && all < DRAFT_TOTAL_LIMIT {
        Ok(())
    } else {
        Err(CapitalError::DraftLimitReached)
    }
}

/// Whether a person who has `kept` repetitions may start another.
pub fn may_add_repetition(kept: usize) -> Result<(), CapitalError> {
    if kept < REPETITION_LIMIT {
        Ok(())
    } else {
        Err(CapitalError::RepetitionLimitReached)
    }
}

/// Whether an investment that holds `quantity` may be archived: only one that holds nothing, for
/// the reason of `may_archive`.
pub fn may_archive_investment(quantity: HeldQuantity) -> Result<(), CapitalError> {
    if quantity.is_zero() {
        Ok(())
    } else {
        Err(CapitalError::InvestmentNotEmpty)
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use rust_decimal::Decimal;

    use super::*;

    #[test]
    fn a_person_with_49_accounts_may_add_one_and_with_50_may_not() {
        assert!(may_add(49, 49).is_ok());
        let refused = may_add(50, 50).unwrap_err();
        assert_eq!(refused.code(), CapitalError::ACCOUNT_LIMIT_REACHED);
    }

    #[test]
    fn a_person_with_199_accounts_in_all_may_add_one_and_with_200_or_201_may_not() {
        assert!(may_add(0, 199).is_ok());
        for all in [200, 201] {
            let refused = may_add(0, all).unwrap_err();
            assert_eq!(refused.code(), CapitalError::ACCOUNT_LIMIT_REACHED);
        }
    }

    #[test]
    fn a_person_with_99999_transactions_kept_or_deleted_records_another_and_with_100000_does_not() {
        assert!(may_record_transaction(99_999, 99_999).is_ok());
        for (recorded, deleted) in [(100_000, 0), (100_001, 0), (0, 100_000), (0, 100_001)] {
            let refused = may_record_transaction(recorded, deleted).unwrap_err();
            assert_eq!(refused.code(), CapitalError::TRANSACTION_LIMIT_REACHED);
        }
    }

    #[test]
    fn a_person_with_99999_transfers_kept_or_deleted_records_another_and_with_100000_does_not() {
        assert!(may_record_transfer(99_999, 99_999).is_ok());
        for (recorded, deleted) in [(100_000, 0), (100_001, 0), (0, 100_000), (0, 100_001)] {
            let refused = may_record_transfer(recorded, deleted).unwrap_err();
            assert_eq!(refused.code(), CapitalError::TRANSFER_LIMIT_REACHED);
        }
    }

    #[test]
    fn a_person_with_99_drafts_ready_of_99999_may_have_another_and_past_either_may_not() {
        assert!(may_draft(99, 99_999).is_ok());
        for (ready, all) in [(100, 100), (101, 101), (0, 100_000), (0, 100_001)] {
            let refused = may_draft(ready, all).unwrap_err();
            assert_eq!(refused.code(), CapitalError::DRAFT_LIMIT_REACHED);
        }
    }

    #[test]
    fn a_person_with_49_repetitions_may_start_one_and_with_50_or_51_may_not() {
        assert!(may_add_repetition(49).is_ok());
        for kept in [50, 51] {
            let refused = may_add_repetition(kept).unwrap_err();
            assert_eq!(refused.code(), CapitalError::REPETITION_LIMIT_REACHED);
        }
    }

    #[test]
    fn only_an_account_with_a_balance_of_0_may_be_archived() {
        assert!(may_archive(Balance::new(Decimal::ZERO).unwrap()).is_ok());
        for cents in [1, -1] {
            let cent = Balance::new(Decimal::new(cents, 2)).unwrap();
            assert_eq!(
                may_archive(cent).unwrap_err().code(),
                CapitalError::ACCOUNT_NOT_EMPTY
            );
        }
    }

    #[test]
    fn a_person_with_49_investments_may_add_one_and_with_50_or_51_may_not() {
        assert!(may_add_investment(49, 49).is_ok());
        for active in [50, 51] {
            let refused = may_add_investment(active, active).unwrap_err();
            assert_eq!(refused.code(), CapitalError::INVESTMENT_LIMIT_REACHED);
        }
    }

    #[test]
    fn a_person_who_made_199_investments_may_make_one_more_and_with_200_or_201_may_not() {
        assert!(may_add_investment(0, 199).is_ok());
        for all in [200, 201] {
            let refused = may_add_investment(0, all).unwrap_err();
            assert_eq!(refused.code(), CapitalError::INVESTMENT_LIMIT_REACHED);
        }
    }

    #[test]
    fn a_person_with_29_active_categories_may_add_one_and_with_30_or_31_may_not() {
        assert!(may_add_category(29, 29).is_ok());
        for active in [30, 31] {
            let refused = may_add_category(active, active).unwrap_err();
            assert_eq!(refused.code(), CapitalError::CATEGORY_LIMIT_REACHED);
        }
    }

    #[test]
    fn a_person_with_199_categories_in_all_may_add_one_and_with_200_or_201_may_not() {
        assert!(may_add_category(0, 199).is_ok());
        for all in [200, 201] {
            let refused = may_add_category(0, all).unwrap_err();
            assert_eq!(refused.code(), CapitalError::CATEGORY_LIMIT_REACHED);
        }
    }

    #[test]
    fn an_investment_with_4999_movements_takes_another_and_with_5000_does_not() {
        assert!(may_add_movement(4_999, 99_999).is_ok());
        for (recorded, deleted) in [(5_000, 0), (0, 100_000)] {
            let refused = may_add_movement(recorded, deleted).unwrap_err();
            assert_eq!(refused.code(), CapitalError::MOVEMENT_LIMIT_REACHED);
        }
    }

    #[test]
    fn only_an_investment_with_a_quantity_of_0_may_be_archived() {
        assert!(may_archive_investment(HeldQuantity::ZERO).is_ok());
        let least = HeldQuantity::new(Decimal::new(1, 18)).unwrap();
        assert_eq!(
            may_archive_investment(least).unwrap_err().code(),
            CapitalError::INVESTMENT_NOT_EMPTY
        );
    }
}
