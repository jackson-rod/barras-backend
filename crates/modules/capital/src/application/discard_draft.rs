//! `DiscardDraft`: a person says no to a draft (BAR-43 spec §3.9).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::draft::DraftId;
use crate::domain::errors::CapitalError;
use crate::ports::DraftStore;

/// The draft to discard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiscardDraftInput {
    pub user: UserId,
    pub id: DraftId,
}

/// Closes an open draft of the person's and records nothing. Its source may be read again.
pub struct DiscardDraft {
    pub drafts: Arc<dyn DraftStore>,
    pub clock: Arc<dyn Clock>,
}

impl DiscardDraft {
    pub async fn execute(&self, input: DiscardDraftInput) -> Result<(), CapitalError> {
        self.drafts
            .discard(input.user, input.id, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::application::tests::{
        ago, assert_code, assert_unavailable, discard, drafts_of, drafts_out_of_reach, purchase,
        read, receipt, transactions_of,
    };
    use crate::testing::Fakes;

    #[tokio::test]
    async fn a_discarded_draft_is_gone_and_records_nothing() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        for (text, parts) in [("one", Some(purchase(100, ago(1)))), ("two", None)] {
            let draft = read(&fakes, receipt(user, text, parts)).await;
            discard(&fakes, user, draft.id).await.unwrap();
            let again = discard(&fakes, user, draft.id).await;
            assert_code(again, CapitalError::DRAFT_NOT_FOUND);
        }
        assert_eq!(drafts_of(&fakes, user).await, []);
        assert_eq!(transactions_of(&fakes, user).await, []);
    }

    #[tokio::test]
    async fn a_draft_out_of_the_person_s_reach_is_not_found() {
        let fakes = Fakes::default();
        for (user, id) in drafts_out_of_reach(&fakes).await {
            let discarded = discard(&fakes, user, id).await;
            assert_code(discarded, CapitalError::DRAFT_NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        fakes.drafts.outage.set(true);
        let discarded = discard(&fakes, UserId::generate(), DraftId::generate()).await;
        assert_unavailable(discarded);
    }
}
