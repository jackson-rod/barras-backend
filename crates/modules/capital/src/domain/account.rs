//! `Account`: where a person keeps money they do not invest (BAR-22 spec §3.4).

use barras_kernel::{Currency, Institution, define_id};
use rust_decimal::Decimal;
use time::OffsetDateTime;

use crate::domain::account_kind::AccountKind;
use crate::domain::balance::{Balance, EnteredBalance};
use crate::domain::errors::CapitalError;
use crate::domain::name::Name;

define_id!(
    /// Identifies an account.
    AccountId
);

/// An active account, as its person sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: AccountId,
    pub name: Name,
    pub kind: AccountKind,
    /// `None` for cash alone (`AccountKind::fits`).
    pub institution: Option<Institution>,
    /// Fixed once the account is created.
    pub currency: Currency,
    pub balance: Balance,
    /// What the account held before its transactions, once it has one: from then on the balance is
    /// this and their sum. `None` until the first, while the balance is the opening one
    /// (ADR-0054).
    pub opening_balance: Option<Balance>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

/// An account to create. Its institution fits its kind: the boundary checks it, as a field of
/// the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAccount {
    pub id: AccountId,
    pub name: Name,
    pub kind: AccountKind,
    pub institution: Option<Institution>,
    pub currency: Currency,
    pub balance: EnteredBalance,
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
            balance: self.balance.into(),
            opening_balance: None,
            created_at: at,
            updated_at: at,
        }
    }
}

/// What a person may change in an account: its kind and its currency are fixed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountChange {
    pub name: Name,
    pub institution: Option<Institution>,
    /// `None` leaves the balance as it is, so that a phone which has not read the latest
    /// transactions never undoes them.
    pub balance: Option<EnteredBalance>,
}

impl Account {
    /// The account after `change` at `at`. The institution is judged against the stored kind,
    /// which the request does not carry, so this is where an update learns that it does not fit
    /// (BAR-23 plan R1). A balance corrected by hand moves the opening one by the difference, so
    /// that it and the transactions still add up to the balance (ADR-0054).
    pub fn changed(self, change: AccountChange, at: OffsetDateTime) -> Result<Self, CapitalError> {
        if !self.kind.fits(change.institution) {
            return Err(CapitalError::InstitutionNotAllowed);
        }
        let balance = change.balance.map_or(self.balance, Balance::from);
        let opening_balance = self
            .opening_balance
            .map(|opening| opening.moved(self.balance, balance))
            .transpose()
            .map_err(|_| CapitalError::BalanceOutOfRange)?;
        Ok(Self {
            name: change.name,
            institution: change.institution,
            balance,
            opening_balance,
            updated_at: at,
            ..self
        })
    }

    /// The account after a write of its transactions adds `net` to it at `at`, or takes from it
    /// when `net` is below 0. The first one stores the opening balance: until then the balance is
    /// it (ADR-0054).
    pub fn posted(self, net: Decimal, at: OffsetDateTime) -> Result<Self, CapitalError> {
        let balance = self
            .balance
            .plus(net)
            .map_err(|_| CapitalError::BalanceOutOfRange)?;
        Ok(Self {
            opening_balance: self.opening_balance.or(Some(self.balance)),
            balance,
            updated_at: at,
            ..self
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use time::Duration;

    use super::*;

    const CREATED: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

    fn balance(cents: i64) -> Balance {
        Balance::new(Decimal::new(cents, 2)).unwrap()
    }

    fn entered(cents: i64) -> EnteredBalance {
        EnteredBalance::new(Decimal::new(cents, 2)).unwrap()
    }

    /// A bank account whose transactions took it from `opening` to `now`.
    fn moved(opening: Balance, now: Balance) -> Account {
        Account {
            balance: now,
            opening_balance: Some(opening),
            ..opened(AccountKind::Bank, Some(Institution::Nu))
        }
    }

    fn opened(kind: AccountKind, institution: Option<Institution>) -> Account {
        NewAccount {
            id: AccountId::generate(),
            name: Name::parse("Ahorros").unwrap(),
            kind,
            institution,
            currency: Currency::COP,
            balance: entered(1_000),
        }
        .open(CREATED)
    }

    fn change(institution: Option<Institution>) -> AccountChange {
        AccountChange {
            name: Name::parse("Nómina").unwrap(),
            institution,
            balance: Some(entered(250)),
        }
    }

    #[test]
    fn an_account_opens_with_what_it_was_given_created_and_changed_at_once() {
        let id = AccountId::generate();
        let account = NewAccount {
            id,
            name: Name::parse("Billetera").unwrap(),
            kind: AccountKind::Cash,
            institution: None,
            currency: Currency::USD,
            balance: entered(5),
        }
        .open(CREATED);
        assert_eq!(account.id, id);
        assert_eq!(account.name.as_str(), "Billetera");
        assert_eq!(account.kind, AccountKind::Cash);
        assert_eq!(account.institution, None);
        assert_eq!(account.currency, Currency::USD);
        assert_eq!(account.balance, balance(5));
        assert_eq!(account.opening_balance, None);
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
        assert_eq!(changed.opening_balance, None);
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
    fn a_balance_corrected_by_hand_moves_the_opening_one_by_the_difference() {
        // 10.00 less 15.00 spent; the person then counts 2.50.
        let account = moved(balance(1_000), balance(-500));
        let corrected = account
            .changed(change(Some(Institution::Nu)), CREATED)
            .unwrap();
        assert_eq!(corrected.balance, balance(250));
        assert_eq!(corrected.opening_balance, Some(balance(1_750)));
    }

    #[test]
    fn a_change_without_a_balance_leaves_both_balances_as_they_are() {
        let account = moved(balance(1_000), balance(-500));
        let renamed = AccountChange {
            balance: None,
            ..change(Some(Institution::Nu))
        };
        let changed = account.changed(renamed, CREATED).unwrap();
        assert_eq!(changed.name.as_str(), "Nómina");
        assert_eq!(changed.balance, balance(-500));
        assert_eq!(changed.opening_balance, Some(balance(1_000)));
    }

    #[test]
    fn a_correction_that_takes_the_opening_balance_past_its_bound_is_refused() {
        let most = Balance::new("999999999999999999.99".parse().unwrap()).unwrap();
        // The opening balance is a cent from the bound, and the correction adds 2.51.
        let refused = moved(most, balance(-1)).changed(change(Some(Institution::Nu)), CREATED);
        assert_eq!(
            refused.unwrap_err().code(),
            CapitalError::BALANCE_OUT_OF_RANGE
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
