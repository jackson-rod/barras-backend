//! `ListRepetitions`: what a person asked to repeat every month (BAR-43 spec §3.17).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::domain::errors::CapitalError;
use crate::domain::repetition::Repetition;
use crate::ports::RepetitionStore;

/// Every repetition of the person's, those that an archived account stopped included, each with the
/// day it records next.
pub struct ListRepetitions {
    pub repetitions: Arc<dyn RepetitionStore>,
}

impl ListRepetitions {
    pub async fn execute(&self, user: UserId) -> Result<Vec<Repetition>, CapitalError> {
        self.repetitions.list(user).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::UserId;

    use crate::application::tests::{
        ago, assert_unavailable, bank, close, expense, open, repeating, repetitions_of,
    };
    use crate::domain::repetition::RepetitionState;
    use crate::testing::Fakes;

    #[tokio::test]
    async fn a_person_s_own_are_listed_in_the_order_they_started_with_their_state() {
        let fakes = Fakes::default();
        let (user, other) = (UserId::generate(), UserId::generate());
        let kept = open(&fakes, bank(user, 0)).await.id;
        let archived = open(&fakes, bank(user, 1)).await.id;
        let theirs = open(&fakes, bank(other, 0)).await.id;
        repeating(&fakes, user, expense(archived, 1, ago(1))).await;
        repeating(&fakes, other, expense(theirs, 1, ago(1))).await;
        repeating(&fakes, user, expense(kept, 2, ago(1))).await;
        close(&fakes, user, archived).await;

        let listed = repetitions_of(&fakes, user).await;

        let read = listed.iter().map(|one| (one.details.account, one.state));
        assert_eq!(
            read.collect::<Vec<_>>(),
            [
                (archived, RepetitionState::AccountArchived),
                (kept, RepetitionState::Active),
            ]
        );
        assert_eq!(repetitions_of(&fakes, UserId::generate()).await, []);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        fakes.repetitions.outage.set(true);
        let listed = fakes.list_repetitions().execute(UserId::generate()).await;
        assert_unavailable(listed);
    }
}
