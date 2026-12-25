//! `GetDraft`: one open draft of a person's (BAR-43 spec §3.9).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::domain::draft::{Draft, DraftId};
use crate::domain::errors::CapitalError;
use crate::ports::DraftStore;

/// The draft to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GetDraftInput {
    pub user: UserId,
    pub id: DraftId,
}

/// Reads a draft of the person's, an unreadable one included.
pub struct GetDraft {
    pub drafts: Arc<dyn DraftStore>,
}

impl GetDraft {
    pub async fn execute(&self, input: GetDraftInput) -> Result<Draft, CapitalError> {
        self.drafts.find(input.user, input.id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::application::tests::{
        ago, assert_code, assert_unavailable, drafts_out_of_reach, purchase, read, receipt,
    };
    use crate::testing::Fakes;

    #[tokio::test]
    async fn an_open_draft_is_answered_as_it_was_read() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        for (text, parts) in [("one", Some(purchase(100, ago(1)))), ("two", None)] {
            let draft = read(&fakes, receipt(user, text, parts)).await;
            let input = GetDraftInput { user, id: draft.id };
            assert_eq!(fakes.get_draft().execute(input).await.unwrap(), draft);
        }
    }

    #[tokio::test]
    async fn a_draft_out_of_the_person_s_reach_is_not_found() {
        let fakes = Fakes::default();
        for (user, id) in drafts_out_of_reach(&fakes).await {
            let found = fakes.get_draft().execute(GetDraftInput { user, id }).await;
            assert_code(found, CapitalError::DRAFT_NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        fakes.drafts.outage.set(true);
        let (user, id) = (UserId::generate(), DraftId::generate());
        assert_unavailable(fakes.get_draft().execute(GetDraftInput { user, id }).await);
    }
}
