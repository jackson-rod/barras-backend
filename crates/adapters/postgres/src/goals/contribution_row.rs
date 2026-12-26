//! A row of `barras.goal_contributions` and the contribution it holds; and how a row names a place.

use barras_goals::domain::amount::Amount;
use barras_goals::domain::contribution::{Contribution, ContributionId, MoveId};
use barras_goals::domain::errors::GoalsError;
use barras_goals::domain::goal::GoalId;
use barras_goals::domain::place::{AccountId, InvestmentId, PlaceId};
use barras_kernel::fixed_code::{self, FixedCode};
use rust_decimal::Decimal;
use time::OffsetDateTime;
use uuid::Uuid;

use super::{CONTRIBUTIONS, unreadable};

/// A row of `barras.goal_contributions`, without its person, whom every statement names.
pub(super) struct ContributionRow {
    pub(super) id: Uuid,
    pub(super) goal_id: Uuid,
    pub(super) kind: String,
    pub(super) amount: Decimal,
    pub(super) account_id: Option<Uuid>,
    pub(super) investment_id: Option<Uuid>,
    pub(super) place_amount: Option<Decimal>,
    pub(super) move_id: Option<Uuid>,
    pub(super) occurred_at: OffsetDateTime,
    pub(super) created_at: OffsetDateTime,
}

/// The place as its two columns, the account's and the investment's, one of them null.
fn columns_of(place: PlaceId) -> (Option<Uuid>, Option<Uuid>) {
    match place {
        PlaceId::Account(id) => (Some(id.as_uuid()), None),
        PlaceId::Investment(id) => (None, Some(id.as_uuid())),
    }
}

/// The place that the two columns name.
pub(super) fn place_of(
    account: Option<Uuid>,
    investment: Option<Uuid>,
) -> Result<PlaceId, GoalsError> {
    match (account, investment) {
        (Some(id), None) => Ok(PlaceId::Account(AccountId::from_uuid(id))),
        (None, Some(id)) => Ok(PlaceId::Investment(InvestmentId::from_uuid(id))),
        _ => Err(unreadable(CONTRIBUTIONS)),
    }
}

impl From<Contribution> for ContributionRow {
    fn from(contribution: Contribution) -> Self {
        let (account_id, investment_id) = columns_of(contribution.place);
        Self {
            id: contribution.id.as_uuid(),
            goal_id: contribution.goal.as_uuid(),
            kind: contribution.kind.code().to_owned(),
            amount: contribution.amount.amount(),
            account_id,
            investment_id,
            place_amount: contribution.place_amount.map(Amount::amount),
            move_id: contribution.move_id.map(|id| id.as_uuid()),
            occurred_at: contribution.occurred_at,
            created_at: contribution.created_at,
        }
    }
}

impl TryFrom<ContributionRow> for Contribution {
    type Error = GoalsError;

    fn try_from(row: ContributionRow) -> Result<Self, GoalsError> {
        let amount = |amount| Amount::new(amount).map_err(|_| unreadable(CONTRIBUTIONS));
        Ok(Self {
            id: ContributionId::from_uuid(row.id),
            goal: GoalId::from_uuid(row.goal_id),
            kind: fixed_code::read(&row.kind).map_err(|_| unreadable(CONTRIBUTIONS))?,
            amount: amount(row.amount)?,
            place: place_of(row.account_id, row.investment_id)?,
            place_amount: row.place_amount.map(amount).transpose()?,
            move_id: row.move_id.map(MoveId::from_uuid),
            occurred_at: row.occurred_at,
            created_at: row.created_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_goals::domain::contribution::ContributionKind;
    use barras_kernel::AppError as _;
    use time::macros::datetime;

    use super::*;

    fn contribution(kind: ContributionKind, place: PlaceId) -> Contribution {
        let is_moved = kind == ContributionKind::TakeBack;
        Contribution {
            id: ContributionId::generate(),
            goal: GoalId::generate(),
            kind,
            amount: Amount::new(Decimal::new(12_345, 2)).unwrap(),
            place,
            place_amount: is_moved.then(|| Amount::new(Decimal::new(3, 2)).unwrap()),
            move_id: is_moved.then(MoveId::generate),
            occurred_at: datetime!(2026-12-24 12:00 UTC),
            created_at: datetime!(2026-12-25 12:00 UTC),
        }
    }

    #[test]
    fn a_contribution_reads_back_as_it_was_written() {
        for (kind, place) in [
            (
                ContributionKind::Add,
                PlaceId::Account(AccountId::generate()),
            ),
            (
                ContributionKind::TakeBack,
                PlaceId::Investment(InvestmentId::generate()),
            ),
        ] {
            let contribution = contribution(kind, place);
            let read = Contribution::try_from(ContributionRow::from(contribution.clone()));
            assert_eq!(read.unwrap(), contribution);
        }
    }

    #[test]
    fn a_row_with_a_value_its_type_refuses_is_unreadable() {
        let broken: [fn(&mut ContributionRow); 5] = [
            |row| row.kind = "move".to_owned(),
            |row| row.amount = Decimal::ZERO,
            |row| row.place_amount = Some(Decimal::ZERO),
            |row| row.account_id = None,
            |row| row.investment_id = Some(Uuid::now_v7()),
        ];
        for breaks in broken {
            let place = PlaceId::Account(AccountId::generate());
            let mut row = ContributionRow::from(contribution(ContributionKind::Add, place));
            breaks(&mut row);
            let error = Contribution::try_from(row).unwrap_err();
            assert_eq!(error.code(), GoalsError::UNAVAILABLE);
        }
    }
}
