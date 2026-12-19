//! The limits on a person's accounts (BAR-22 spec §3.4), each decided by a pure function that the
//! store calls inside its step, so that two requests at once cannot both pass it (ADR-0039).

use crate::domain::balance::Balance;
use crate::domain::errors::CapitalError;

/// The most active accounts a person holds. So the list has no cursor: it never passes the 50
/// items of a page (ADR-0007).
pub const ACCOUNT_LIMIT: usize = 50;

/// Whether a person who holds `active` active accounts may add one.
pub fn may_add(active: usize) -> Result<(), CapitalError> {
    if active < ACCOUNT_LIMIT {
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

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use rust_decimal::Decimal;

    use super::*;

    #[test]
    fn a_person_with_49_accounts_may_add_one_and_with_50_may_not() {
        assert!(may_add(49).is_ok());
        let refused = may_add(50).unwrap_err();
        assert_eq!(refused.code(), CapitalError::ACCOUNT_LIMIT_REACHED);
    }

    #[test]
    fn only_an_account_with_a_balance_of_0_may_be_archived() {
        assert!(may_archive(Balance::new(Decimal::ZERO).unwrap()).is_ok());
        let cent = Balance::new(Decimal::new(1, 2)).unwrap();
        assert_eq!(
            may_archive(cent).unwrap_err().code(),
            CapitalError::ACCOUNT_NOT_EMPTY
        );
    }
}
