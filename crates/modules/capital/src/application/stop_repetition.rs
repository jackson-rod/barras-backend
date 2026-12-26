//! `StopRepetition`: a repetition records no more (BAR-43 spec §3.17).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::domain::errors::CapitalError;
use crate::domain::repetition::RepetitionId;
use crate::ports::RepetitionStore;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StopRepetitionInput {
    pub user: UserId,
    pub id: RepetitionId,
}

/// Deletes the person's repetition, and leaves what it recorded.
pub struct StopRepetition {
    pub repetitions: Arc<dyn RepetitionStore>,
}

impl StopRepetition {
    pub async fn execute(&self, input: StopRepetitionInput) -> Result<(), CapitalError> {
        self.repetitions.stop(input.user, input.id).await
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;
    use crate::application::tests::{
        ago, assert_code, assert_unavailable, bank, close, expense, open, repeated, repeating,
        repetitions_of, repetitions_out_of_reach, transactions_of,
    };
    use crate::testing::Fakes;

    async fn stop(fakes: &Fakes, user: UserId, id: RepetitionId) -> Result<(), CapitalError> {
        let input = StopRepetitionInput { user, id };
        fakes.stop_repetition().execute(input).await
    }

    #[tokio::test]
    async fn it_records_no_more_and_what_it_recorded_stays() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        let id = repeating(&fakes, user, expense(account, 1, ago(1)))
            .await
            .id;
        fakes.clock.advance(Duration::days(31));
        assert_eq!(repeated(&fakes).await, (1, 0));
        let recorded = transactions_of(&fakes, user).await;

        stop(&fakes, user, id).await.unwrap();
        fakes.clock.advance(Duration::days(31));

        assert_eq!(repeated(&fakes).await, (0, 0));
        assert_eq!(transactions_of(&fakes, user).await, recorded);
        assert_eq!(repetitions_of(&fakes, user).await, []);
        let again = stop(&fakes, user, id).await;
        assert_code(again, CapitalError::REPETITION_NOT_FOUND);
    }

    #[tokio::test]
    async fn one_that_an_archived_account_stopped_may_be_stopped_for_good() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 1)).await.id;
        let id = repeating(&fakes, user, expense(account, 1, ago(1)))
            .await
            .id;
        close(&fakes, user, account).await;
        stop(&fakes, user, id).await.unwrap();
        assert_eq!(repetitions_of(&fakes, user).await, []);
    }

    #[tokio::test]
    async fn another_person_s_or_none_is_not_found() {
        let fakes = Fakes::default();
        for (user, id) in repetitions_out_of_reach(&fakes).await {
            let refused = stop(&fakes, user, id).await;
            assert_code(refused, CapitalError::REPETITION_NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let fakes = Fakes::default();
        fakes.repetitions.outage.set(true);
        assert_unavailable(stop(&fakes, UserId::generate(), RepetitionId::generate()).await);
    }
}
