//! `RecordContribution`: money set aside for a goal, or taken back from it (BAR-50 spec §3.3, §3.7).

use std::sync::Arc;

use barras_kernel::record_date::recorded_at;
use barras_kernel::{Clock, UserId, both};
use time::OffsetDateTime;

use crate::application::services::Measuring;
use crate::domain::claim::{Attempt, Made, may_be_new};
use crate::domain::content;
use crate::domain::contribution::{
    ContributionDetails, ContributionId, ContributionKind, NewContribution,
};
use crate::domain::errors::GoalsError;
use crate::domain::goal::GoalId;
use crate::domain::measured::MeasuredGoal;
use crate::domain::place::{Place, among};
use crate::ports::{GoalStore, Person, Places};

/// The contribution to record, at the instant the person says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordContributionInput {
    pub user: UserId,
    pub goal: GoalId,
    /// The one the app gave it, the same on every try.
    pub id: ContributionId,
    pub contribution: ContributionDetails,
}

/// Records a contribution once, however many times it is sent under its id, and answers its goal as
/// it is now.
pub struct RecordContribution {
    pub goals: Arc<dyn GoalStore>,
    pub places: Arc<dyn Places>,
    pub person: Arc<dyn Person>,
    pub clock: Arc<dyn Clock>,
}

impl RecordContribution {
    pub async fn execute(
        &self,
        input: RecordContributionInput,
    ) -> Result<Made<MeasuredGoal>, GoalsError> {
        let RecordContributionInput {
            user,
            goal,
            id,
            contribution,
        } = input;
        // Read once: the time the date is judged by is the time the goal changes at.
        let now = self.clock.now();
        let measuring = Measuring {
            goals: &*self.goals,
            places: &*self.places,
            user,
        };
        let place = [contribution.place];
        let (today, places) = both(
            measuring.today(&*self.person, now),
            self.places.of(user, &place),
        )
        .await;
        let (today, places) = (today?, places?);
        let attempt = Attempt {
            id,
            // Before the date is cut to the clock, which is another at the next try.
            sent: content::of_contribution(goal, &contribution),
            // For the store to refuse with, once it knows that no earlier try recorded it.
            judged: may_be_new(id, now).and_then(|()| judge(contribution, &places, now)),
        };
        let made = self.goals.contribute(user, goal, attempt, now).await?;
        measuring.made(made, today).await
    }
}

/// The contribution with the instant its date is recorded as, once its place may take it.
fn judge(
    mut details: ContributionDetails,
    places: &[Place],
    now: OffsetDateTime,
) -> Result<NewContribution, GoalsError> {
    details.occurred_at =
        recorded_at(details.occurred_at, now).map_err(|_| GoalsError::ContributionDateNotValid)?;
    let place = among(places, details.place)?;
    match details.kind {
        ContributionKind::Add => place.may_receive()?,
        ContributionKind::TakeBack => place.may_give()?,
    }
    Ok(NewContribution {
        place_currency: place.currency,
        details,
    })
}

#[cfg(test)]
mod tests {
    use barras_kernel::Currency;
    use time::Duration;
    use time::macros::datetime;

    use super::*;
    use crate::application::tests::{
        add, adding, assert_code, assert_unavailable, contributions_of, goal_of, made, place,
        place_in,
    };
    use crate::domain::amount::tests::{amount, figure};
    use crate::domain::goal::GoalState;
    use crate::domain::limits::{CONTRIBUTION_LIMIT, DELETED_LIMIT};
    use crate::testing::Fakes;

    #[tokio::test]
    async fn money_is_added_and_taken_back() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        let bank = place(&fakes, user);
        let first = add(&fakes, user, id, bank, "30").await;
        assert_eq!(first.progress.saved, figure("30"));
        let mut back = adding(&fakes, user, id, bank, "10");
        back.contribution.kind = ContributionKind::TakeBack;
        let answer = fakes.record_contribution().execute(back).await.unwrap();
        assert!(matches!(&answer, Made::First(_)));
        let answer = answer.into_record();
        assert_eq!(answer.progress.saved, figure("20"));
        assert_eq!(goal_of(&fakes, user, id).await, answer);
    }

    #[tokio::test]
    async fn the_date_sent_is_cut_to_the_clock_and_one_further_or_before_1900_refused() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        let bank = place(&fakes, user);
        let now = fakes.clock.now();
        let at = |occurred_at| {
            let mut input = adding(&fakes, user, id, bank, "1");
            input.contribution.occurred_at = occurred_at;
            input
        };
        let record = fakes.record_contribution();
        record
            .execute(at(now + Duration::minutes(5)))
            .await
            .unwrap();
        assert_eq!(contributions_of(&fakes, user, id).await[0].occurred_at, now);
        for refused in [now + Duration::minutes(6), datetime!(1899-12-31 12:00 UTC)] {
            let answer = record.execute(at(refused)).await;
            assert_code(answer, "CONTRIBUTION_DATE_NOT_VALID");
        }
    }

    #[tokio::test]
    async fn a_place_that_may_not_take_the_money_is_refused() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        let record = fakes.record_contribution();

        let theirs = place(&fakes, UserId::generate());
        let answer = record.execute(adding(&fakes, user, id, theirs, "1")).await;
        assert_code(answer, "GOAL_PLACE_NOT_FOUND");

        let card = place(&fakes, user);
        fakes.places.change(card, |place| place.takes_goals = false);
        let answer = record.execute(adding(&fakes, user, id, card, "1")).await;
        assert_code(answer, "GOAL_PLACE_NOT_ALLOWED");

        let dollars = place_in(&fakes, user, Currency::USD);
        let answer = record.execute(adding(&fakes, user, id, dollars, "1")).await;
        assert_code(answer, "CONVERTED_AMOUNT_NOT_VALID");
        let mut written = adding(&fakes, user, id, dollars, "1");
        written.contribution.place_amount = Some(amount("0.01"));
        record.execute(written).await.unwrap();
    }

    #[tokio::test]
    async fn an_archived_place_takes_no_money_and_gives_it_back() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        let bank = place(&fakes, user);
        add(&fakes, user, id, bank, "30").await;
        fakes.places.change(bank, |place| place.is_archived = true);
        assert!(!goal_of(&fakes, user, id).await.held_in[0].is_covered);
        let record = fakes.record_contribution();
        let mut input = adding(&fakes, user, id, bank, "30");
        assert_code(record.execute(input.clone()).await, "GOAL_PLACE_NOT_FOUND");
        // What was refused claimed nothing, so its id serves another content.
        input.contribution.kind = ContributionKind::TakeBack;
        record.execute(input).await.unwrap();
        assert_eq!(goal_of(&fakes, user, id).await.held_in, []);
    }

    #[tokio::test]
    async fn a_repeat_answers_whatever_became_of_the_goal_and_of_the_place() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        let bank = place(&fakes, user);
        let record = fakes.record_contribution();
        // It achieves its own goal, and an achieved goal takes no other add.
        let input = adding(&fakes, user, id, bank, "100");
        let first = record.execute(input.clone()).await.unwrap();
        assert!(matches!(&first, Made::First(_)));
        let first = first.into_record();
        assert_eq!(first.goal.state(), GoalState::Achieved);
        let repeat = record.execute(input.clone()).await.unwrap();
        assert_eq!(repeat, Made::Repeat(first));

        fakes.places.change(bank, |place| place.is_archived = true);
        fakes.close_goal().execute(user, id).await.unwrap();
        fakes.clock.advance(Duration::days(100));
        let repeat = record.execute(input.clone()).await.unwrap();
        assert!(matches!(&repeat, Made::Repeat(_)));
        assert_eq!(repeat.into_record(), goal_of(&fakes, user, id).await);
        assert_eq!(contributions_of(&fakes, user, id).await.len(), 1);
    }

    #[tokio::test]
    async fn a_try_whose_answer_failed_after_the_write_is_repeated() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        let input = adding(&fakes, user, id, place(&fakes, user), "30");
        let record = fakes.record_contribution();
        // The first read of the places is the one before the write.
        fakes.places.outage.after(1);
        assert_unavailable(record.execute(input.clone()).await);
        fakes.places.outage.set(false);
        let repeat = record.execute(input).await.unwrap();
        assert!(matches!(&repeat, Made::Repeat(_)));
        assert_eq!(repeat.into_record().progress.saved, figure("30"));
    }

    #[tokio::test]
    async fn one_id_is_of_one_contribution_to_one_goal() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let [one, other] = [
            made(&fakes, user, "100").await,
            made(&fakes, user, "100").await,
        ];
        let input = adding(&fakes, user, one, place(&fakes, user), "30");
        let record = fakes.record_contribution();
        record.execute(input.clone()).await.unwrap();
        let elsewhere = RecordContributionInput {
            goal: other,
            ..input.clone()
        };
        assert_code(record.execute(elsewhere).await, "RECORD_ID_TAKEN");
        let mut more = input.clone();
        more.contribution.amount = amount("31");
        assert_code(record.execute(more).await, "RECORD_ID_TAKEN");
        let another = RecordContributionInput {
            user: UserId::generate(),
            ..input
        };
        assert_code(record.execute(another).await, "RECORD_ID_TAKEN");
    }

    #[tokio::test]
    async fn a_goal_that_is_not_the_person_s_or_is_closed_takes_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let theirs = made(&fakes, UserId::generate(), "100").await;
        let closed = made(&fakes, user, "100").await;
        fakes.close_goal().execute(user, closed).await.unwrap();
        let bank = place(&fakes, user);
        let record = fakes.record_contribution();
        for (goal, code) in [(theirs, "GOAL_NOT_FOUND"), (closed, "GOAL_CLOSED")] {
            let answer = record.execute(adding(&fakes, user, goal, bank, "1")).await;
            assert_code(answer, code);
        }
    }

    #[tokio::test]
    async fn an_id_of_more_than_90_days_is_refused() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        let input = adding(&fakes, user, id, place(&fakes, user), "30");
        fakes.clock.advance(Duration::days(91));
        let answer = fakes.record_contribution().execute(input).await;
        assert_code(answer, "VALIDATION_FAILED");
    }

    #[tokio::test]
    async fn a_person_with_as_many_as_they_may_keep_or_delete_records_no_more() {
        for deleted in [false, true] {
            let fakes = Fakes::default();
            let user = UserId::generate();
            let id = made(&fakes, user, "1000000").await;
            let bank = place(&fakes, user);
            let first = adding(&fakes, user, id, bank, "1");
            let record = fakes.record_contribution();
            record.execute(first.clone()).await.unwrap();
            if deleted {
                let now = fakes.clock.now();
                fakes.goals.claims.delete_more(user, DELETED_LIMIT, now);
            } else {
                let more = CONTRIBUTION_LIMIT - 1;
                fakes.goals.repeat_contribution(first.id, more);
            }
            let answer = record.execute(adding(&fakes, user, id, bank, "1")).await;
            assert_code(answer, "CONTRIBUTION_LIMIT_REACHED");
            let repeat = record.execute(first).await.unwrap();
            assert!(matches!(repeat, Made::Repeat(_)));
        }
    }

    #[tokio::test]
    async fn an_outage_before_the_write_records_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let id = made(&fakes, user, "100").await;
        let input = adding(&fakes, user, id, place(&fakes, user), "30");
        for outage in [
            &fakes.places.outage,
            &fakes.person.outage,
            &fakes.goals.outage,
        ] {
            outage.set(true);
            let answer = fakes.record_contribution().execute(input.clone()).await;
            assert_unavailable(answer);
            outage.set(false);
        }
        assert_eq!(contributions_of(&fakes, user, id).await, []);
    }
}
