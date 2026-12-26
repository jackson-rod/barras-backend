//! `ChangeRepetition`: the account, the amount, the category, the note and the day of a repetition
//! (BAR-43 spec §3.17).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::account::AccountId;
use crate::domain::amount::Amount;
use crate::domain::category_choice::CategoryFilter;
use crate::domain::errors::CapitalError;
use crate::domain::note::Note;
use crate::domain::repetition::{Repetition, RepetitionDay, RepetitionDetails, RepetitionId};
use crate::ports::RepetitionStore;

/// The repetition and what it is to be, whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRepetitionInput {
    pub user: UserId,
    pub id: RepetitionId,
    pub account: AccountId,
    pub amount: Amount,
    /// Without its kind, which is the repetition's and never changes.
    pub category: CategoryFilter,
    pub note: Option<Note>,
    pub day: RepetitionDay,
}

/// Sets a repetition of the person's to what the input holds, and answers it with the day it
/// records next. Nothing it recorded changes. One that an archived account stopped records again
/// once it has another. A code that the catalog of its kind lacks is `CategoryNotFound`.
pub struct ChangeRepetition {
    pub repetitions: Arc<dyn RepetitionStore>,
    pub clock: Arc<dyn Clock>,
}

impl ChangeRepetition {
    pub async fn execute(&self, input: ChangeRepetitionInput) -> Result<Repetition, CapitalError> {
        let now = self.clock.now();
        // The kind is read apart from the step that changes the rest, since nothing changes it.
        let kept = self.repetitions.list(input.user).await?;
        let kept = kept.iter().find(|one| one.id == input.id);
        let kind = kept
            .ok_or(CapitalError::RepetitionNotFound)?
            .details
            .category
            .kind();
        let category = input.category.of_kind(kind);
        let details = RepetitionDetails {
            account: input.account,
            amount: input.amount,
            category: category.ok_or(CapitalError::CategoryNotFound)?,
            note: input.note,
            day: input.day,
        };
        self.repetitions
            .change(input.user, input.id, details, now)
            .await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{Currency, TimeZone};
    use rust_decimal::Decimal;
    use time::macros::date;
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::application::tests::{
        accounts_out_of_reach, add, ago, assert_code, assert_unavailable, bank, cash,
        categories_out_of_reach, category, close, expense, income, open, own, repeated, repeating,
        repetitions_of, repetitions_out_of_reach, retire, transactions_of,
    };
    use crate::domain::category_choice::{CategoryChoice, DefaultCategory};
    use crate::domain::repetition::RepetitionState;
    use crate::domain::transaction_kind::TransactionKind::{Expense, Income};
    use crate::testing::Fakes;

    async fn change(
        fakes: &Fakes,
        user: UserId,
        id: RepetitionId,
        details: RepetitionDetails,
    ) -> Result<Repetition, CapitalError> {
        let input = ChangeRepetitionInput {
            user,
            id,
            account: details.account,
            amount: details.amount,
            category: match details.category {
                CategoryChoice::Default(category) => CategoryFilter::Code(category.code()),
                CategoryChoice::Own { id, .. } => CategoryFilter::Own(id),
            },
            note: details.note,
            day: details.day,
        };
        fakes.change_repetition().execute(input).await
    }

    /// An expense of the person's that repeats, dated a day before the fakes' first time.
    async fn rent(fakes: &Fakes, user: UserId) -> Repetition {
        let account = open(fakes, bank(user, 100)).await.id;
        repeating(fakes, user, expense(account, 100, ago(1))).await
    }

    #[tokio::test]
    async fn every_part_but_the_kind_changes_and_nothing_recorded_does() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let before = rent(&fakes, user).await;
        let recorded = transactions_of(&fakes, user).await;
        let dollars = open(&fakes, cash(user, 0)).await.id;
        let mine = add(&fakes, category(user, Expense, "Vivienda")).await.id;
        let category = own(expense(dollars, 1, ago(1)), mine, Expense).category;
        let details = RepetitionDetails {
            account: dollars,
            amount: Amount::new(Decimal::TWO).unwrap(),
            category,
            note: Some(Note::parse("Arriendo").unwrap()),
            day: RepetitionDay::new(15).unwrap(),
        };

        let after = change(&fakes, user, before.id, details.clone()).await;

        let after = after.unwrap();
        assert_eq!((after.id, &after.details), (before.id, &details));
        assert_eq!(after.currency, Currency::USD);
        // Of 30 December in Bogotá, it is the 31st there: January is still to come.
        assert_eq!(before.next_on, date!(1970 - 01 - 30));
        assert_eq!(after.next_on, date!(1970 - 01 - 15));
        assert_eq!(repetitions_of(&fakes, user).await, [after]);
        assert_eq!(transactions_of(&fakes, user).await, recorded);
    }

    #[tokio::test]
    async fn a_day_changed_after_this_month_s_leaves_it_the_only_one_of_its_month() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let before = rent(&fakes, user).await;
        fakes.clock.advance(Duration::days(30));
        assert_eq!(repeated(&fakes).await, (1, 0));
        let details = RepetitionDetails {
            day: RepetitionDay::new(31).unwrap(),
            ..before.details
        };

        let after = change(&fakes, user, before.id, details).await.unwrap();

        assert_eq!(after.next_on, date!(1970 - 02 - 28));
        fakes.clock.advance(Duration::days(1));
        assert_eq!(repeated(&fakes).await, (0, 0));
    }

    #[tokio::test]
    async fn the_day_it_is_is_that_of_the_person_s_zone() {
        for (zone, next_on) in [
            (TimeZone::DEFAULT, date!(1970 - 01 - 31)),
            (TimeZone::parse("UTC").unwrap(), date!(1970 - 02 - 28)),
        ] {
            let fakes = Fakes::default();
            let user = UserId::generate();
            let before = rent(&fakes, user).await;
            fakes.zones.set(user, zone);
            // 1 February at 02:00 UTC, still 31 January in Bogotá.
            fakes.clock.advance(Duration::days(31) + Duration::hours(2));
            let details = RepetitionDetails {
                day: RepetitionDay::new(31).unwrap(),
                ..before.details
            };
            let after = change(&fakes, user, before.id, details).await.unwrap();
            assert_eq!(after.next_on, next_on);
        }
    }

    #[tokio::test]
    async fn another_account_starts_again_one_that_an_archive_stopped_and_fills_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let before = rent(&fakes, user).await;
        close(&fakes, user, before.details.account).await;
        fakes.clock.advance(Duration::days(100));
        assert_eq!(repeated(&fakes).await, (0, 0));

        let same = change(&fakes, user, before.id, before.details.clone()).await;
        assert_code(same, CapitalError::ACCOUNT_NOT_FOUND);
        let account = open(&fakes, bank(user, 0)).await.id;
        let details = RepetitionDetails {
            account,
            ..before.details
        };
        let after = change(&fakes, user, before.id, details).await.unwrap();

        // It is 10 April.
        assert_eq!(after.state, RepetitionState::Active);
        assert_eq!(after.next_on, date!(1970 - 04 - 30));
        assert_eq!(repeated(&fakes).await, (0, 0));
        fakes.clock.advance(Duration::days(20));
        assert_eq!(repeated(&fakes).await, (1, 0));
    }

    #[tokio::test]
    async fn a_category_archived_since_is_kept_and_none_is_taken_anew_out_of_reach() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        let mine = add(&fakes, category(user, Expense, "Mascotas")).await.id;
        let details = own(expense(account, 1, ago(1)), mine, Expense);
        let before = repeating(&fakes, user, details).await;
        retire(&fakes, user, mine).await;

        let kept = RepetitionDetails {
            note: Some(Note::parse("Veterinario").unwrap()),
            ..before.details.clone()
        };
        let after = change(&fakes, user, before.id, kept.clone()).await.unwrap();
        assert_eq!(after.details, kept);

        let earned = add(&fakes, category(user, Income, "Rifas")).await.id;
        let day = OffsetDateTime::UNIX_EPOCH;
        let mut refused = vec![
            CategoryChoice::Default(DefaultCategory::read(Income, "salary").unwrap()),
            own(income(account, 1, day), earned, Income).category,
            own(expense(account, 1, day), earned, Expense).category,
        ];
        for (_, id) in categories_out_of_reach(&fakes).await {
            refused.push(own(expense(account, 1, day), id, Expense).category);
        }
        for category in refused {
            let details = RepetitionDetails {
                category,
                ..kept.clone()
            };
            let changed = change(&fakes, user, before.id, details).await;
            assert_code(changed, CapitalError::CATEGORY_NOT_FOUND);
        }
        assert_eq!(repetitions_of(&fakes, user).await, [after]);
    }

    #[tokio::test]
    async fn a_code_of_both_catalogs_is_the_one_of_the_repetition_s_kind() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 100)).await.id;
        for (details, kind) in [
            (expense(account, 1, ago(1)), Expense),
            (income(account, 1, ago(1)), Income),
        ] {
            let before = repeating(&fakes, user, details).await;
            let input = ChangeRepetitionInput {
                user,
                id: before.id,
                account,
                amount: before.details.amount,
                category: CategoryFilter::code(None, "other").unwrap(),
                note: None,
                day: before.details.day,
            };
            let after = fakes.change_repetition().execute(input).await.unwrap();
            let other = DefaultCategory::read(kind, "other").unwrap();
            assert_eq!(after.details.category, CategoryChoice::Default(other));
        }
    }

    #[tokio::test]
    async fn an_account_or_a_repetition_out_of_reach_is_not_found() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let before = rent(&fakes, user).await;
        for (_, account) in accounts_out_of_reach(&fakes).await {
            let details = RepetitionDetails {
                account,
                ..before.details.clone()
            };
            let refused = change(&fakes, user, before.id, details).await;
            assert_code(refused, CapitalError::ACCOUNT_NOT_FOUND);
        }
        for (user, id) in repetitions_out_of_reach(&fakes).await {
            let refused = change(&fakes, user, id, before.details.clone()).await;
            assert_code(refused, CapitalError::REPETITION_NOT_FOUND);
        }
        assert_eq!(repetitions_of(&fakes, user).await, [before]);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let before = rent(&fakes, user).await;
        fakes.repetitions.outage.set(true);
        assert_unavailable(change(&fakes, user, before.id, before.details).await);
    }
}
