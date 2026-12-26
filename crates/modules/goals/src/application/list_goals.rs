//! `ListGoals`: the person's goals of a state, and their active ones together (BAR-50 spec §3.5,
//! §3.6; BAR-51 plan R10).

use std::sync::Arc;

use barras_kernel::{Clock, Page, PageLimit, UserId, both};

use crate::application::services::Measuring;
use crate::domain::errors::GoalsError;
use crate::domain::goal::{GoalKey, GoalState};
use crate::domain::measured::MeasuredGoal;
use crate::domain::summary::{Attribution, Summary, to_convert};
use crate::ports::{Conversion, GoalStore, Person, Places};

/// Which goals, and from where.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListGoalsInput {
    pub user: UserId,
    pub state: GoalState,
    pub after: Option<GoalKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListGoalsOutput {
    /// Of the active goals, whatever the state asked for.
    pub summary: Summary,
    /// Newest first, 50 at most, so all the active ones come in one page.
    pub goals: Page<MeasuredGoal>,
    /// Whom the rates of the summary are owed to, each once.
    pub sources: Vec<Attribution>,
}

/// Answers a page of the person's goals with the summary of the active ones. It makes the same number
/// of reads however many goals there are.
pub struct ListGoals {
    pub goals: Arc<dyn GoalStore>,
    pub places: Arc<dyn Places>,
    pub conversion: Arc<dyn Conversion>,
    pub person: Arc<dyn Person>,
    pub clock: Arc<dyn Clock>,
}

impl ListGoals {
    pub async fn execute(&self, input: ListGoalsInput) -> Result<ListGoalsOutput, GoalsError> {
        let ListGoalsInput { user, state, after } = input;
        let now = self.clock.now();
        let measuring = Measuring {
            goals: &*self.goals,
            places: &*self.places,
            user,
        };
        let settings = async {
            let settings = self.person.of(user).await?;
            let today = self.goals.day_in(&settings.zone, now).await?;
            Ok::<_, GoalsError>((today, settings.display_currency))
        };
        let kept = both(
            self.goals.list(user, state, PageLimit::LARGEST, after),
            self.goals.active(user),
        );
        let (settings, (page, active)) = both(settings, kept).await;
        let ((today, currency), page, active) = (settings?, page?, active?);

        let sums = to_convert(&active);
        let (goals, converted) = both(
            measuring.all(page.items, today),
            self.conversion.convert(&sums, currency),
        )
        .await;
        let converted = converted?;
        Ok(ListGoalsOutput {
            summary: Summary::of(&active, currency, &converted)?,
            goals: Page {
                items: goals?,
                next: page.next,
            },
            sources: converted.sources,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::Currency;
    use time::Duration;
    use time::macros::date;

    use super::*;
    use crate::application::CreateGoalInput;
    use crate::application::tests::{add, assert_unavailable, goal_id, goal_of, made, place};
    use crate::domain::amount::tests::figure;
    use crate::domain::goal::GoalId;
    use crate::domain::goal::tests::new_goal;
    use crate::domain::summary::{Sums, Unconverted};
    use crate::testing::{FAKE_RATE_SOURCE, Fakes};

    fn input(user: UserId, state: GoalState) -> ListGoalsInput {
        ListGoalsInput {
            user,
            state,
            after: None,
        }
    }

    async fn list(fakes: &Fakes, user: UserId, state: GoalState) -> ListGoalsOutput {
        let answer = fakes.list_goals().execute(input(user, state)).await;
        answer.unwrap()
    }

    fn ids(page: &Page<MeasuredGoal>) -> Vec<GoalId> {
        page.items.iter().map(|goal| goal.goal.id).collect()
    }

    /// Makes a goal in another currency, wanted by February.
    async fn made_in(fakes: &Fakes, user: UserId, currency: Currency, target: &str) -> GoalId {
        let mut goal = new_goal(target);
        goal.currency = currency;
        goal.due_on = Some(date!(2027 - 02 - 01));
        let id = goal_id(fakes);
        let input = CreateGoalInput { user, id, goal };
        fakes.create_goal().execute(input).await.unwrap();
        id
    }

    #[tokio::test]
    async fn each_goal_is_in_the_list_of_its_state_newest_first_as_it_is_read_alone() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let mut made_ids = vec![];
        for _ in 0..4 {
            made_ids.push(made(&fakes, user, "100").await);
            fakes.clock.advance(Duration::minutes(1));
        }
        made(&fakes, UserId::generate(), "100").await;
        let bank = place(&fakes, user);
        add(&fakes, user, made_ids[0], bank, "30").await;
        add(&fakes, user, made_ids[1], bank, "100").await;
        fakes
            .achieve_goal()
            .execute(user, made_ids[2])
            .await
            .unwrap();
        fakes.close_goal().execute(user, made_ids[2]).await.unwrap();

        for (state, expected) in [
            (GoalState::Active, vec![made_ids[3], made_ids[0]]),
            (GoalState::Achieved, vec![made_ids[1]]),
            (GoalState::Closed, vec![made_ids[2]]),
        ] {
            let listed = list(&fakes, user, state).await;
            assert_eq!(ids(&listed.goals), expected, "{state:?}");
            for goal in &listed.goals.items {
                assert_eq!(*goal, goal_of(&fakes, user, goal.goal.id).await);
            }
            assert_eq!(listed.summary.count, 2);
        }
    }

    #[tokio::test]
    async fn a_page_holds_50_and_names_the_next() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        for _ in 0..51 {
            let id = made(&fakes, user, "100").await;
            fakes.close_goal().execute(user, id).await.unwrap();
        }
        let first = list(&fakes, user, GoalState::Closed).await.goals;
        assert_eq!(first.items.len(), 50);
        let after = GoalKey::decode(first.next.as_ref().unwrap().as_str()).unwrap();
        let rest = ListGoalsInput {
            after: Some(after),
            ..input(user, GoalState::Closed)
        };
        let rest = fakes.list_goals().execute(rest).await.unwrap().goals;
        assert_eq!((rest.items.len(), rest.next.as_ref()), (1, None));
        assert!(!ids(&first).contains(&ids(&rest)[0]));
    }

    #[tokio::test]
    async fn the_summary_adds_the_active_goals_in_the_person_s_currency() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let pesos = made(&fakes, user, "8000").await;
        add(&fakes, user, pesos, place(&fakes, user), "2000").await;
        made_in(&fakes, user, Currency::USD, "2").await;
        made_in(&fakes, user, Currency::VES, "7").await;

        let listed = list(&fakes, user, GoalState::Active).await;
        // A dollar is 4,000 pesos, and the bolivar has no rate.
        let sums = |saved, targets| Sums {
            saved: figure(saved),
            targets: figure(targets),
            percent: Some(figure("12")),
        };
        let summary = &listed.summary;
        assert_eq!((summary.count, summary.currency), (3, Currency::COP));
        assert_eq!(summary.sums, Some(sums("2000", "16000")));
        let left_out = Unconverted {
            currency: Currency::VES,
            saved: figure("0"),
            targets: figure("7"),
        };
        assert_eq!(summary.unconverted, [left_out]);
        assert_eq!(listed.sources, [FAKE_RATE_SOURCE]);

        let show = |currency| {
            fakes
                .person
                .change(user, |settings| settings.display_currency = currency);
        };
        show(Currency::USD);
        let summary = list(&fakes, user, GoalState::Active).await.summary;
        assert_eq!(summary.sums, Some(sums("0.5", "4")));
        show(Currency::VES);
        let summary = list(&fakes, user, GoalState::Active).await.summary;
        assert_eq!((summary.sums, summary.unconverted.len()), (None, 3));
    }

    #[tokio::test]
    async fn an_outage_of_any_of_what_it_reads_is_unavailable() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        add(&fakes, user, id, place(&fakes, user), "30").await;
        for outage in [
            &fakes.goals.outage,
            &fakes.places.outage,
            &fakes.conversion.outage,
            &fakes.person.outage,
        ] {
            outage.set(true);
            let list = fakes.list_goals();
            assert_unavailable(list.execute(input(user, GoalState::Active)).await);
            outage.set(false);
        }
    }
}
