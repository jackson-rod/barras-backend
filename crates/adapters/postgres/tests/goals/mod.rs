//! What the tests of goals share: the store over a Postgres of the test's own, and what the use cases
//! would hand it.
#![allow(dead_code)] // each test binary builds the whole module and uses its part

use barras_adapter_postgres::GoalRepository;
use barras_goals::domain::amount::Amount;
use barras_goals::domain::claim::{Attempt, Made};
use barras_goals::domain::content;
use barras_goals::domain::contribution::{
    ContributionDetails, ContributionId, ContributionKind, MoveDetails, MoveIds, MovePlaces,
    NewContribution, NewMove,
};
use barras_goals::domain::errors::GoalsError;
use barras_goals::domain::goal::{GoalId, NewGoal};
use barras_goals::domain::held::SavedGoal;
use barras_goals::domain::name::GoalName;
use barras_goals::domain::place::{AccountId, InvestmentId, PlaceId};
use barras_goals::ports::GoalStore;
use barras_kernel::{AppError, Currency, UserId};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::ledger::{Ledger, at};

pub type Recorded = Result<Made<SavedGoal>, GoalsError>;

pub struct Stored {
    pub ledger: Ledger,
    pub goals: GoalRepository,
}

impl Stored {
    pub async fn start() -> Self {
        let ledger = Ledger::start().await;
        Self {
            goals: GoalRepository::new(&ledger.pools),
            ledger,
        }
    }

    /// An account of the person's in pesos that holds 100.
    pub async fn account(&self, user: UserId) -> PlaceId {
        let id = self.ledger.account(user, 100).await;
        PlaceId::Account(AccountId::from_uuid(id.as_uuid()))
    }

    /// An investment of the person's in dollars, which holds nothing.
    pub async fn investment(&self, user: UserId) -> PlaceId {
        let id = Uuid::now_v7();
        let made = "INSERT INTO barras.investments \
                        (id, user_id, name, class, institution, currency, quantity, value, \
                         created_at, updated_at) \
                    VALUES (($1)[1], ($1)[2], 'Bitcoin', 'crypto', 'binance', 'USD', 0, 0, now(), \
                            now())";
        self.ledger.run(made, &[id, user.as_uuid()]).await;
        PlaceId::Investment(InvestmentId::from_uuid(id))
    }

    /// An active goal in pesos with nothing saved.
    pub async fn goal(&self, user: UserId, target: &str) -> GoalId {
        let attempt = goal_attempt(GoalId::generate(), new_goal(target));
        let made = self.goals.create(user, attempt, at(0)).await;
        made.unwrap().into_record().goal.id
    }

    /// Adds money in pesos to the goal, and answers the contribution's id.
    pub async fn add(
        &self,
        user: UserId,
        goal: GoalId,
        place: PlaceId,
        amount: &str,
    ) -> ContributionId {
        let id = ContributionId::generate();
        let attempt = contribution_attempt(goal, id, add(place, amount));
        let made = self.goals.contribute(user, goal, attempt, at(1)).await;
        made.unwrap();
        id
    }

    /// What the person's goal has saved, in its currency.
    pub async fn saved(&self, user: UserId, goal: GoalId) -> String {
        let saved = self.goals.find(user, goal).await.unwrap().saved();
        saved.amount().to_string()
    }

    /// The answer of `query`, one text, with `ids` as its `$1`.
    pub async fn text(&self, query: &str, ids: &[Uuid]) -> String {
        let read = sqlx::query_scalar(sqlx::AssertSqlSafe(query.to_owned())).bind(ids);
        read.fetch_one(&mut self.ledger.connect().await)
            .await
            .unwrap()
    }

    /// How many of the ids are claimed by a record that is kept, then by one deleted.
    pub async fn claims(&self, ids: &[Uuid]) -> String {
        let query = "SELECT count(digest) || ' ' || count(deleted_at) \
                     FROM barras.record_claims WHERE id = ANY($1)";
        self.text(query, ids).await
    }
}

pub fn code<T>(answer: &Result<T, GoalsError>) -> Option<&'static str> {
    answer.as_ref().err().map(AppError::code)
}

pub fn amount(text: &str) -> Amount {
    Amount::new(Decimal::from_str_exact(text).unwrap()).unwrap()
}

pub fn uuid_of(place: PlaceId) -> Uuid {
    match place {
        PlaceId::Account(id) => id.as_uuid(),
        PlaceId::Investment(id) => id.as_uuid(),
    }
}

pub fn new_goal(target: &str) -> NewGoal {
    NewGoal {
        name: GoalName::parse("Viaje a Cali").unwrap(),
        target: amount(target),
        currency: Currency::COP,
        due_on: None,
    }
}

pub fn goal_attempt(id: GoalId, new: NewGoal) -> Attempt<GoalId, NewGoal> {
    Attempt {
        id,
        sent: content::of_goal(&new),
        judged: Ok(new),
    }
}

/// Money added in pesos, or taken back, from a place in pesos.
pub fn contribution(kind: ContributionKind, place: PlaceId, money: &str) -> NewContribution {
    NewContribution {
        details: ContributionDetails {
            kind,
            amount: amount(money),
            place,
            place_amount: None,
            occurred_at: at(0),
        },
        place_currency: Currency::COP,
    }
}

pub fn add(place: PlaceId, money: &str) -> NewContribution {
    contribution(ContributionKind::Add, place, money)
}

pub fn take_back(place: PlaceId, money: &str) -> NewContribution {
    contribution(ContributionKind::TakeBack, place, money)
}

/// `new`, from a place in dollars, where it is `in_place`.
pub fn in_dollars(mut new: NewContribution, in_place: &str) -> NewContribution {
    new.details.place_amount = Some(amount(in_place));
    new.place_currency = Currency::USD;
    new
}

pub fn contribution_attempt(
    goal: GoalId,
    id: ContributionId,
    new: NewContribution,
) -> Attempt<ContributionId, NewContribution> {
    Attempt {
        id,
        sent: content::of_contribution(goal, &new.details),
        judged: Ok(new),
    }
}

/// Money in pesos from one place to another, the ones that are investments in dollars, at one for one.
pub fn move_attempt(
    goal: GoalId,
    ids: MoveIds,
    (from, to): (PlaceId, PlaceId),
    money: &str,
) -> Attempt<MoveIds, NewMove> {
    let in_place = |place| match place {
        PlaceId::Account(_) => (None, Currency::COP),
        PlaceId::Investment(_) => (Some(amount(money)), Currency::USD),
    };
    let ((from_amount, from_currency), (to_amount, to_currency)) = (in_place(from), in_place(to));
    let details = MoveDetails {
        places: MovePlaces::new(from, to).unwrap(),
        amount: amount(money),
        from_amount,
        to_amount,
        occurred_at: at(0),
    };
    Attempt {
        id: ids,
        sent: content::of_move(goal, ids, &details),
        judged: Ok(NewMove {
            details,
            from_currency,
            to_currency,
        }),
    }
}

pub fn move_ids() -> MoveIds {
    MoveIds::new(ContributionId::generate(), ContributionId::generate()).unwrap()
}

/// `attempt` as its use case hands it when it refuses what it carries.
pub fn refused<I, T>(attempt: Attempt<I, T>) -> Attempt<I, T> {
    Attempt {
        judged: Err(GoalsError::ContributionDateNotValid),
        ..attempt
    }
}
