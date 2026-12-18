//! `Account`: where a person keeps money they do not invest (BAR-22 spec §3.4).

use barras_kernel::{Currency, Institution, define_id};
use time::OffsetDateTime;

use crate::domain::account_kind::AccountKind;
use crate::domain::account_name::AccountName;
use crate::domain::balance::Balance;
use crate::domain::errors::CapitalError;

define_id!(
    /// Identifies an account.
    AccountId
);

/// An active account, as its person sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: AccountId,
    pub name: AccountName,
    pub kind: AccountKind,
    /// `None` for cash alone (`AccountKind::fits`).
    pub institution: Option<Institution>,
    /// Fixed once the account is created.
    pub currency: Currency,
    pub balance: Balance,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

/// An account to create. Its institution fits its kind: the boundary checks it, as a field of
/// the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAccount {
    pub id: AccountId,
    pub name: AccountName,
    pub kind: AccountKind,
    pub institution: Option<Institution>,
    pub currency: Currency,
    pub balance: Balance,
}

impl NewAccount {
    /// The account as it stands once created at `at`.
    pub fn open(self, at: OffsetDateTime) -> Account {
        Account {
            id: self.id,
            name: self.name,
            kind: self.kind,
            institution: self.institution,
            currency: self.currency,
            balance: self.balance,
            created_at: at,
            updated_at: at,
        }
    }
}

/// What a person may change in an account: its kind and its currency are fixed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountChange {
    pub name: AccountName,
    pub institution: Option<Institution>,
    pub balance: Balance,
}

impl Account {
    /// The account after `change` at `at`. The institution is judged against the stored kind,
    /// which the request does not carry, so this is where an update learns that it does not fit
    /// (BAR-23 plan R1).
    pub fn changed(self, change: AccountChange, at: OffsetDateTime) -> Result<Self, CapitalError> {
        if !self.kind.fits(change.institution) {
            return Err(CapitalError::InstitutionNotAllowed);
        }
        Ok(Self {
            name: change.name,
            institution: change.institution,
            balance: change.balance,
            updated_at: at,
            ..self
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use rust_decimal::Decimal;
    use time::Duration;

    use super::*;

    const CREATED: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

    fn balance(cents: i64) -> Balance {
        Balance::new(Decimal::new(cents, 2)).unwrap()
    }

    fn opened(kind: AccountKind, institution: Option<Institution>) -> Account {
        NewAccount {
            id: AccountId::generate(),
            name: AccountName::parse("Ahorros").unwrap(),
            kind,
            institution,
            currency: Currency::COP,
            balance: balance(1_000),
        }
        .open(CREATED)
    }

    fn change(institution: Option<Institution>) -> AccountChange {
        AccountChange {
            name: AccountName::parse("Nómina").unwrap(),
            institution,
            balance: balance(250),
        }
    }

    #[test]
    fn an_account_opens_with_what_it_was_given_created_and_changed_at_once() {
        let id = AccountId::generate();
        let account = NewAccount {
            id,
            name: AccountName::parse("Billetera").unwrap(),
            kind: AccountKind::Cash,
            institution: None,
            currency: Currency::USD,
            balance: balance(5),
        }
        .open(CREATED);
        assert_eq!(account.id, id);
        assert_eq!(account.name.as_str(), "Billetera");
        assert_eq!(account.kind, AccountKind::Cash);
        assert_eq!(account.institution, None);
        assert_eq!(account.currency, Currency::USD);
        assert_eq!(account.balance, balance(5));
        assert_eq!((account.created_at, account.updated_at), (CREATED, CREATED));
    }

    #[test]
    fn a_change_sets_the_name_the_institution_and_the_balance_and_keeps_the_rest() {
        let account = opened(AccountKind::Bank, Some(Institution::Bancolombia));
        let later = CREATED + Duration::hours(1);
        let changed = account
            .clone()
            .changed(change(Some(Institution::Nu)), later)
            .unwrap();
        assert_eq!(changed.name.as_str(), "Nómina");
        assert_eq!(changed.institution, Some(Institution::Nu));
        assert_eq!(changed.balance, balance(250));
        assert_eq!(changed.updated_at, later);
        assert_eq!(
            (
                changed.id,
                changed.kind,
                changed.currency,
                changed.created_at
            ),
            (
                account.id,
                account.kind,
                account.currency,
                account.created_at
            ),
        );
    }

    #[test]
    fn a_change_that_gives_cash_an_institution_is_not_allowed() {
        let cash = opened(AccountKind::Cash, None);
        let refused = cash.changed(change(Some(Institution::Nequi)), CREATED);
        assert_eq!(
            refused.unwrap_err().code(),
            CapitalError::INSTITUTION_NOT_ALLOWED
        );
    }

    #[test]
    fn a_change_that_takes_a_bank_s_institution_away_is_not_allowed() {
        let bank = opened(AccountKind::Bank, Some(Institution::Davivienda));
        let refused = bank.changed(change(None), CREATED);
        assert_eq!(
            refused.unwrap_err().code(),
            CapitalError::INSTITUTION_NOT_ALLOWED
        );
    }
}
