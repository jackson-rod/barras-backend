//! Goals' ports as `barras-api` wires them (BAR-50 spec §3.8): Postgres keeps a person's goals and
//! their contributions, on the pools; what holds the money, and the conversion of its sums, come from
//! capital, and the person's time zone and display currency, from settings.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_http::GoalsUseCases;
use barras_adapter_postgres::{GoalRepository, Pools};
use barras_goals::application::{
    AchieveGoal, CloseGoal, CreateGoal, DeleteContribution, EditGoal, GetGoal, ListContributions,
    ListGoals, MoveMoney, RecordContribution,
};
use barras_goals::domain::claim::{Attempt, Made};
use barras_goals::domain::contribution::{
    Contribution, ContributionId, ContributionKey, MoveIds, NewContribution, NewMove,
};
use barras_goals::domain::errors::GoalsError;
use barras_goals::domain::goal::{GoalChange, GoalId, GoalKey, GoalState, NewGoal};
use barras_goals::domain::held::SavedGoal;
use barras_goals::domain::place::{PlaceId, SetAside};
use barras_goals::domain::summary::ActiveGoals;
use barras_goals::ports::{Conversion, GoalStore, Person, Places};
use barras_kernel::{Clock, Page, PageLimit, SystemClock, TimeZone, UserId};
use time::{Date, OffsetDateTime};

use crate::capital::CapitalPorts;
use crate::goal_conversion::ConversionInCapital;
use crate::goal_places::PlacesInCapital;
use crate::person_settings::PersonInSettings;
use crate::settings::SettingsPorts;

/// Every port goals' use cases take, and the clock they read.
pub struct GoalsPorts {
    goals: Arc<dyn GoalStore>,
    places: Arc<dyn Places>,
    conversion: Arc<dyn Conversion>,
    person: Arc<dyn Person>,
    clock: Arc<dyn Clock>,
}

impl GoalsPorts {
    /// The store on `pools`, the places and the conversion on `capital`'s ports, and the person on
    /// `settings`', at the time `clock` gives: identity's own, in the binary. Nothing connects until
    /// one is used.
    pub fn wire(
        pools: &Pools,
        clock: Arc<dyn Clock>,
        capital: &CapitalPorts,
        settings: &SettingsPorts,
    ) -> Self {
        let goals = Arc::new(GoalRepository::new(pools));
        Self::on(goals, clock, capital, settings)
    }

    /// Ports that answer unavailable, for an app that serves nothing, as the one that writes the
    /// OpenAPI document.
    pub fn offline() -> Self {
        let (capital, settings) = (CapitalPorts::offline(), SettingsPorts::offline());
        Self::on(
            Arc::new(Unwired),
            Arc::new(SystemClock),
            &capital,
            &settings,
        )
    }

    fn on(
        goals: Arc<dyn GoalStore>,
        clock: Arc<dyn Clock>,
        capital: &CapitalPorts,
        settings: &SettingsPorts,
    ) -> Self {
        Self {
            goals,
            places: Arc::new(PlacesInCapital {
                places: capital.get_places(),
                currencies: capital.get_place_currencies(),
            }),
            conversion: Arc::new(ConversionInCapital(capital.convert_sums())),
            person: Arc::new(PersonInSettings(settings.get_settings())),
            clock,
        }
    }

    /// The use cases of the routes of goals, on these ports.
    pub(crate) fn use_cases(self) -> GoalsUseCases {
        GoalsUseCases {
            list: ListGoals {
                goals: Arc::clone(&self.goals),
                places: Arc::clone(&self.places),
                conversion: self.conversion,
                person: Arc::clone(&self.person),
                clock: Arc::clone(&self.clock),
            },
            create: CreateGoal {
                goals: Arc::clone(&self.goals),
                places: Arc::clone(&self.places),
                person: Arc::clone(&self.person),
                clock: Arc::clone(&self.clock),
            },
            get: GetGoal {
                goals: Arc::clone(&self.goals),
                places: Arc::clone(&self.places),
                person: Arc::clone(&self.person),
                clock: Arc::clone(&self.clock),
            },
            edit: EditGoal {
                goals: Arc::clone(&self.goals),
                places: Arc::clone(&self.places),
                person: Arc::clone(&self.person),
                clock: Arc::clone(&self.clock),
            },
            achieve: AchieveGoal {
                goals: Arc::clone(&self.goals),
                places: Arc::clone(&self.places),
                person: Arc::clone(&self.person),
                clock: Arc::clone(&self.clock),
            },
            close: CloseGoal {
                goals: Arc::clone(&self.goals),
                clock: Arc::clone(&self.clock),
            },
            contributions: ListContributions {
                goals: Arc::clone(&self.goals),
                places: Arc::clone(&self.places),
            },
            record: RecordContribution {
                goals: Arc::clone(&self.goals),
                places: Arc::clone(&self.places),
                person: Arc::clone(&self.person),
                clock: Arc::clone(&self.clock),
            },
            move_money: MoveMoney {
                goals: Arc::clone(&self.goals),
                places: Arc::clone(&self.places),
                person: Arc::clone(&self.person),
                clock: Arc::clone(&self.clock),
            },
            delete: DeleteContribution {
                goals: self.goals,
                places: self.places,
                person: self.person,
                clock: self.clock,
            },
        }
    }
}

/// The store of the offline app: each call answers unavailable.
#[derive(Debug)]
struct Unwired;

impl fmt::Display for Unwired {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("goals is not wired: this app serves no requests")
    }
}

impl Error for Unwired {}

fn unavailable() -> GoalsError {
    GoalsError::Unavailable(Box::new(Unwired))
}

#[async_trait]
impl GoalStore for Unwired {
    async fn day_in(&self, _zone: &TimeZone, _at: OffsetDateTime) -> Result<Date, GoalsError> {
        Err(unavailable())
    }

    async fn create(
        &self,
        _user: UserId,
        _attempt: Attempt<GoalId, NewGoal>,
        _at: OffsetDateTime,
    ) -> Result<Made<SavedGoal>, GoalsError> {
        Err(unavailable())
    }

    async fn find(&self, _user: UserId, _id: GoalId) -> Result<SavedGoal, GoalsError> {
        Err(unavailable())
    }

    async fn list(
        &self,
        _user: UserId,
        _state: GoalState,
        _limit: PageLimit,
        _after: Option<GoalKey>,
    ) -> Result<Page<SavedGoal>, GoalsError> {
        Err(unavailable())
    }

    async fn active(&self, _user: UserId) -> Result<Vec<ActiveGoals>, GoalsError> {
        Err(unavailable())
    }

    async fn set_aside(
        &self,
        _user: UserId,
        _places: &[PlaceId],
    ) -> Result<Vec<SetAside>, GoalsError> {
        Err(unavailable())
    }

    async fn edit(
        &self,
        _user: UserId,
        _id: GoalId,
        _change: GoalChange,
        _today: Date,
        _at: OffsetDateTime,
    ) -> Result<SavedGoal, GoalsError> {
        Err(unavailable())
    }

    async fn achieve(
        &self,
        _user: UserId,
        _id: GoalId,
        _at: OffsetDateTime,
    ) -> Result<SavedGoal, GoalsError> {
        Err(unavailable())
    }

    async fn close(
        &self,
        _user: UserId,
        _id: GoalId,
        _at: OffsetDateTime,
    ) -> Result<(), GoalsError> {
        Err(unavailable())
    }

    async fn contribute(
        &self,
        _user: UserId,
        _goal: GoalId,
        _attempt: Attempt<ContributionId, NewContribution>,
        _at: OffsetDateTime,
    ) -> Result<Made<SavedGoal>, GoalsError> {
        Err(unavailable())
    }

    async fn move_money(
        &self,
        _user: UserId,
        _goal: GoalId,
        _attempt: Attempt<MoveIds, NewMove>,
        _at: OffsetDateTime,
    ) -> Result<Made<SavedGoal>, GoalsError> {
        Err(unavailable())
    }

    async fn delete_contribution(
        &self,
        _user: UserId,
        _goal: GoalId,
        _id: ContributionId,
        _at: OffsetDateTime,
    ) -> Result<SavedGoal, GoalsError> {
        Err(unavailable())
    }

    async fn contributions(
        &self,
        _user: UserId,
        _goal: GoalId,
        _limit: PageLimit,
        _after: Option<ContributionKey>,
    ) -> Result<Page<Contribution>, GoalsError> {
        Err(unavailable())
    }
}

#[cfg(test)]
mod tests {
    use barras_goals::domain::amount::Amount;
    use barras_goals::domain::content;
    use barras_goals::domain::contribution::{
        ContributionDetails, ContributionKind, MoveDetails, MovePlaces,
    };
    use barras_goals::domain::name::GoalName;
    use barras_goals::domain::place::AccountId;
    use barras_kernel::{AppError as _, Currency, Money};

    use super::*;

    #[track_caller]
    fn assert_unavailable<T: fmt::Debug>(answer: Result<T, GoalsError>) {
        assert_eq!(answer.unwrap_err().code(), GoalsError::UNAVAILABLE);
    }

    // The store itself, since the use cases that read a place first never reach it.
    #[tokio::test]
    async fn every_call_of_the_offline_ports_answers_unavailable() {
        let ports = GoalsPorts::offline();
        let (user, goal, at) = (UserId::generate(), GoalId::generate(), ports.clock.now());
        let id = ContributionId::generate();
        let [from, to] = [(); 2].map(|()| PlaceId::Account(AccountId::generate()));
        let amount = Amount::new(Money::parse_amount("1").unwrap()).unwrap();
        let name = GoalName::parse("Viaje").unwrap();
        let change = GoalChange {
            name: name.clone(),
            target: amount,
            due_on: None,
        };
        let new = NewGoal {
            name,
            target: amount,
            currency: Currency::COP,
            due_on: None,
        };
        let details = ContributionDetails {
            kind: ContributionKind::Add,
            amount,
            place: from,
            place_amount: None,
            occurred_at: at,
        };
        let moved = MoveDetails {
            places: MovePlaces::new(from, to).unwrap(),
            amount,
            from_amount: None,
            to_amount: None,
            occurred_at: at,
        };
        let ids = MoveIds::new(id, ContributionId::generate()).unwrap();
        let limit = PageLimit::DEFAULT;

        let store = &ports.goals;
        let attempt = Attempt {
            id: goal,
            sent: content::of_goal(&new),
            judged: Ok(new),
        };
        assert_unavailable(store.create(user, attempt, at).await);
        let attempt = Attempt {
            id,
            sent: content::of_contribution(goal, &details),
            judged: Err(GoalsError::GoalClosed),
        };
        assert_unavailable(store.contribute(user, goal, attempt, at).await);
        let attempt = Attempt {
            id: ids,
            sent: content::of_move(goal, ids, &moved),
            judged: Err(GoalsError::GoalClosed),
        };
        assert_unavailable(store.move_money(user, goal, attempt, at).await);
        assert_unavailable(store.day_in(&TimeZone::DEFAULT, at).await);
        assert_unavailable(store.find(user, goal).await);
        assert_unavailable(store.list(user, GoalState::Active, limit, None).await);
        assert_unavailable(store.active(user).await);
        assert_unavailable(store.set_aside(user, &[from]).await);
        assert_unavailable(store.edit(user, goal, change, at.date(), at).await);
        assert_unavailable(store.achieve(user, goal, at).await);
        assert_unavailable(store.close(user, goal, at).await);
        assert_unavailable(store.delete_contribution(user, goal, id, at).await);
        assert_unavailable(store.contributions(user, goal, limit, None).await);
        assert_unavailable(ports.places.of(user, &[from]).await);
        assert_unavailable(ports.places.currencies(user, &[from]).await);
        assert_unavailable(ports.conversion.convert(&[], Currency::COP).await);
        assert_unavailable(ports.person.of(user).await);
    }
}
