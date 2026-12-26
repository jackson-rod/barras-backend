//! The fake of `RepetitionStore`.

use std::sync::Arc;

use async_trait::async_trait;
use barras_kernel::UserId;
use time::OffsetDateTime;

use super::transaction::{day_in, local_in, start_of};
use super::{FakeTransactionStore, Outage, account_as_it_is, active_of, lock};
use crate::domain::errors::CapitalError;
use crate::domain::repetition::{
    DueRepetition, Repetition, RepetitionDetails, RepetitionId, RepetitionState,
};
use crate::domain::transaction::TransactionId;
use crate::ports::{RepetitionStep, RepetitionStore};

/// How many due ones the fake answers at once: few, so that a test sees more than one page.
const DUE_AT_ONCE: usize = 2;

/// Everyone's repetitions, which the fake of the transactions holds, since recording starts them.
#[derive(Debug, Default)]
pub struct FakeRepetitionStore {
    transactions: Arc<FakeTransactionStore>,
    pub outage: Outage,
}

/// Where the person's repetition stands among the rows.
fn position(
    rows: &[(UserId, Repetition)],
    user: UserId,
    id: RepetitionId,
) -> Result<usize, CapitalError> {
    rows.iter()
        .position(|(owner, kept)| *owner == user && kept.id == id)
        .ok_or(CapitalError::RepetitionNotFound)
}

impl FakeRepetitionStore {
    pub fn over(transactions: Arc<FakeTransactionStore>) -> Self {
        Self {
            transactions,
            ..Self::default()
        }
    }

    /// The row with the state its account gives it now.
    fn as_it_is(&self, user: UserId, row: &Repetition) -> Repetition {
        let accounts = lock(&self.transactions.accounts.rows);
        let account = account_as_it_is(&accounts, user, row.details.account);
        let is_active = account.is_ok_and(|account| account.archived_at.is_none());
        Repetition {
            state: if is_active {
                RepetitionState::Active
            } else {
                RepetitionState::AccountArchived
            },
            ..row.clone()
        }
    }

    fn is_due(&self, user: UserId, row: &Repetition, at: OffsetDateTime) -> bool {
        let zone = self.transactions.zones.zone_of(user);
        self.as_it_is(user, row).is_due(local_in(&zone, at))
    }
}

#[async_trait]
impl RepetitionStore for FakeRepetitionStore {
    async fn list(&self, user: UserId) -> Result<Vec<Repetition>, CapitalError> {
        self.outage.check()?;
        let rows = lock(&self.transactions.repetitions);
        let own = rows.iter().filter(|(owner, _)| *owner == user);
        Ok(own.map(|(_, row)| self.as_it_is(user, row)).collect())
    }

    async fn change(
        &self,
        user: UserId,
        id: RepetitionId,
        details: RepetitionDetails,
        at: OffsetDateTime,
    ) -> Result<Repetition, CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.transactions.repetitions);
        let index = position(&rows, user, id)?;
        let before = self.as_it_is(user, &rows[index].1);
        let account = active_of(&lock(&self.transactions.accounts.rows), user)
            .into_iter()
            .find(|account| account.id == details.account)
            .ok_or(CapitalError::AccountNotFound)?;
        if details.category != before.details.category {
            self.transactions.categories.check(user, details.category)?;
        }
        let today = day_in(&self.transactions.zones.zone_of(user), at);
        let after = before.changed(details, account.currency, today)?;
        rows[index].1 = after.clone();
        Ok(after)
    }

    async fn stop(&self, user: UserId, id: RepetitionId) -> Result<(), CapitalError> {
        self.outage.check()?;
        let mut rows = lock(&self.transactions.repetitions);
        let index = position(&rows, user, id)?;
        rows.remove(index);
        Ok(())
    }

    async fn due(
        &self,
        at: OffsetDateTime,
        after: Option<RepetitionId>,
    ) -> Result<Vec<DueRepetition>, CapitalError> {
        self.outage.check()?;
        let rows = lock(&self.transactions.repetitions);
        let mut due: Vec<DueRepetition> = rows
            .iter()
            .filter(|(_, row)| after.is_none_or(|after| row.id > after))
            .filter(|(user, row)| self.is_due(*user, row, at))
            .map(|(user, row)| DueRepetition {
                user: *user,
                id: row.id,
            })
            .collect();
        due.sort_by_key(|due| due.id);
        due.truncate(DUE_AT_ONCE);
        Ok(due)
    }

    async fn record_next(
        &self,
        due: DueRepetition,
        transaction: TransactionId,
        at: OffsetDateTime,
    ) -> Result<RepetitionStep, CapitalError> {
        self.outage.check()?;
        let DueRepetition { user, id } = due;
        // The rows are let go before the transactions' are taken, which recording by hand takes
        // first: a fake's step never runs beside another.
        let found = {
            let rows = lock(&self.transactions.repetitions);
            position(&rows, user, id).map(|index| rows[index].1.clone())
        };
        let Some(row) = found.ok().filter(|row| self.is_due(user, row, at)) else {
            return Ok(RepetitionStep::NotDue);
        };
        let zone = self.transactions.zones.zone_of(user);
        let details = row.occurrence(start_of(&zone, row.next_on));
        self.transactions
            .repeat_as(user, transaction, details, at)?;
        let mut rows = lock(&self.transactions.repetitions);
        let index = position(&rows, user, id)?;
        rows[index].1.next_on = row.following();
        Ok(RepetitionStep::Recorded)
    }
}
