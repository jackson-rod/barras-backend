//! `ConfirmDraft`: a draft becomes a transaction, as its person left it (BAR-43 spec §3.9; BAR-49
//! plan R2).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::application::record_transaction::attempt;
use crate::domain::claim::Made;
use crate::domain::content;
use crate::domain::draft::DraftId;
use crate::domain::errors::CapitalError;
use crate::domain::transaction::{TransactionDetails, TransactionId};
use crate::ports::{DraftStore, TransactionRecorded};

/// The draft to confirm, and the whole transaction it becomes: nothing is taken from what was read,
/// and it starts no repetition, which only recording by hand does (BAR-43 spec §3.17).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmDraftInput {
    pub user: UserId,
    pub draft: DraftId,
    /// The transaction's id, which the app gave it, the same on every try.
    pub id: TransactionId,
    pub details: TransactionDetails,
}

/// Records the transaction once and closes the draft with it, however many times it is sent under
/// the transaction's id.
pub struct ConfirmDraft {
    pub drafts: Arc<dyn DraftStore>,
    pub clock: Arc<dyn Clock>,
}

impl ConfirmDraft {
    pub async fn execute(
        &self,
        input: ConfirmDraftInput,
    ) -> Result<Made<TransactionRecorded>, CapitalError> {
        let ConfirmDraftInput {
            user,
            draft,
            id,
            details,
        } = input;
        // Read once: the time the date is judged by is the time the account changes at.
        let now = self.clock.now();
        // Before the date is cut to the clock, which is another at the next try.
        let sent = content::of_confirmation(draft, &details);
        let attempt = attempt(id, details, sent, now);
        self.drafts.confirm(user, draft, attempt, now).await
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;

    use super::*;

    use crate::application::DeleteTransactionInput;
    use crate::application::tests::{
        accounts_of, accounts_out_of_reach, ago, assert_code, assert_unavailable, balance, bank,
        categories_out_of_reach, close, confirm, confirmed, drafts_of, drafts_out_of_reach,
        expense, open, own, purchase, read, receipt, sending, spend, transactions_of,
    };
    use crate::domain::account::AccountId;
    use crate::domain::draft::Draft;
    use crate::domain::limits::DELETED_LIMIT;
    use crate::domain::transaction_kind::TransactionKind;
    use crate::testing::Fakes;

    /// A person with a bank account of 1,000 cents and a draft.
    async fn waiting(fakes: &Fakes) -> (UserId, AccountId, Draft) {
        let user = UserId::generate();
        let account = open(fakes, bank(user, 1_000)).await.id;
        let parts = Some(purchase(400, ago(1)));
        let draft = read(fakes, receipt(user, "one", parts)).await;
        (user, account, draft)
    }

    async fn refused(
        fakes: &Fakes,
        user: UserId,
        draft: DraftId,
        details: TransactionDetails,
        code: &str,
    ) {
        let input = sending(fakes, user, details);
        assert_code(confirm(fakes, draft, input).await, code);
    }

    #[tokio::test]
    async fn a_draft_becomes_the_transaction_sent_whatever_was_read() {
        let fakes = Fakes::default();
        let (user, account, draft) = waiting(&fakes).await;
        let sent = expense(account, 300, ago(2));

        let recorded = confirmed(&fakes, user, draft.id, sent.clone()).await;

        assert_eq!(recorded.transaction.details, sent);
        assert_eq!(recorded.accounts.account.balance, balance(700));
        assert_eq!(drafts_of(&fakes, user).await, []);
        assert_eq!(
            transactions_of(&fakes, user).await,
            std::slice::from_ref(&recorded.transaction)
        );
        // An unreadable one too, which its person writes whole.
        let unreadable = read(&fakes, receipt(user, "two", None)).await;
        let recorded = confirmed(&fakes, user, unreadable.id, sent).await;
        assert_eq!(recorded.accounts.account.balance, balance(400));
    }

    #[tokio::test]
    async fn a_confirmation_sent_again_answers_what_it_recorded_and_one_under_another_id_none() {
        let fakes = Fakes::default();
        let (user, account, draft) = waiting(&fakes).await;
        let details = expense(account, 300, ago(2));
        let input = sending(&fakes, user, details.clone());

        let first = confirm(&fakes, draft.id, input.clone()).await.unwrap();
        let Made::First(first) = first else {
            panic!("a repeat");
        };
        let repeat = confirm(&fakes, draft.id, input).await.unwrap();

        assert_eq!(repeat, Made::Repeat(first));
        let code = CapitalError::DRAFT_NOT_FOUND;
        refused(&fakes, user, draft.id, details, code).await;
        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(700));
    }

    #[tokio::test]
    async fn one_id_confirms_one_draft_and_records_no_other_transaction() {
        let fakes = Fakes::default();
        let (user, account, draft) = waiting(&fakes).await;
        let other = read(&fakes, receipt(user, "two", Some(purchase(400, ago(1))))).await;
        let input = sending(&fakes, user, expense(account, 300, ago(2)));
        confirm(&fakes, draft.id, input.clone()).await.unwrap();

        let taken = CapitalError::RECORD_ID_TAKEN;
        assert_code(confirm(&fakes, other.id, input.clone()).await, taken);
        assert_code(fakes.record_transaction().execute(input).await, taken);

        let by_hand = sending(&fakes, user, expense(account, 300, ago(2)));
        let recorded = fakes.record_transaction().execute(by_hand.clone()).await;
        recorded.unwrap();
        assert_code(confirm(&fakes, other.id, by_hand).await, taken);
        assert_eq!(drafts_of(&fakes, user).await.len(), 1);
    }

    #[tokio::test]
    async fn a_confirmation_whose_transaction_was_deleted_brings_nothing_back() {
        let fakes = Fakes::default();
        let (user, account, draft) = waiting(&fakes).await;
        let input = sending(&fakes, user, expense(account, 300, ago(2)));
        confirm(&fakes, draft.id, input.clone()).await.unwrap();
        let gone = DeleteTransactionInput { user, id: input.id };
        fakes.delete_transaction().execute(gone).await.unwrap();

        let again = confirm(&fakes, draft.id, input).await;
        assert_code(again, CapitalError::RECORD_DELETED);
        assert_eq!(transactions_of(&fakes, user).await, []);
    }

    #[tokio::test]
    async fn a_confirmation_refused_leaves_the_draft_open_and_its_id_free() {
        let fakes = Fakes::default();
        let (user, account, draft) = waiting(&fakes).await;
        let good = expense(account, 300, ago(2));
        let mut unread: Vec<(TransactionDetails, &str)> = Vec::new();
        let ahead = fakes.clock.now() + Duration::hours(1);
        unread.push((
            expense(account, 300, ahead),
            CapitalError::TRANSACTION_DATE_NOT_VALID,
        ));
        for (_, theirs) in accounts_out_of_reach(&fakes).await {
            let details = expense(theirs, 300, ago(2));
            unread.push((details, CapitalError::ACCOUNT_NOT_FOUND));
        }
        for (_, id) in categories_out_of_reach(&fakes).await {
            let details = own(good.clone(), id, TransactionKind::Expense);
            unread.push((details, CapitalError::CATEGORY_NOT_FOUND));
        }
        let mut input = sending(&fakes, user, good.clone());
        for (details, code) in unread {
            input.details = details;
            assert_code(confirm(&fakes, draft.id, input.clone()).await, code);
            assert_eq!(drafts_of(&fakes, user).await, std::slice::from_ref(&draft));
        }

        input.details = good;
        let made = confirm(&fakes, draft.id, input).await.unwrap();
        assert!(matches!(made, Made::First(_)), "{made:?}");
    }

    #[tokio::test]
    async fn a_person_at_the_limit_of_the_transactions_confirms_none() {
        let fakes = Fakes::default();
        let (user, account, draft) = waiting(&fakes).await;
        let now = fakes.clock.now();
        fakes.accounts.delete_more(user, DELETED_LIMIT, now);
        let details = expense(account, 300, ago(2));
        let code = CapitalError::TRANSACTION_LIMIT_REACHED;
        refused(&fakes, user, draft.id, details, code).await;
        assert_eq!(drafts_of(&fakes, user).await, [draft]);
    }

    #[tokio::test]
    async fn a_draft_out_of_the_person_s_reach_is_not_found_and_records_nothing() {
        let fakes = Fakes::default();
        for (user, id) in drafts_out_of_reach(&fakes).await {
            let account = open(&fakes, bank(user, 0)).await.id;
            let before = transactions_of(&fakes, user).await;
            let details = expense(account, 300, ago(2));
            refused(&fakes, user, id, details, CapitalError::DRAFT_NOT_FOUND).await;
            assert_eq!(transactions_of(&fakes, user).await, before);
        }
    }

    #[tokio::test]
    async fn a_repeat_still_answers_with_its_account_archived_since() {
        let fakes = Fakes::default();
        let (user, account, draft) = waiting(&fakes).await;
        let input = sending(&fakes, user, expense(account, 1_000, ago(2)));
        confirm(&fakes, draft.id, input.clone()).await.unwrap();
        close(&fakes, user, account).await;
        let repeat = confirm(&fakes, draft.id, input).await.unwrap();
        assert!(matches!(repeat, Made::Repeat(_)), "{repeat:?}");
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        let (user, account, draft) = waiting(&fakes).await;
        spend(&fakes, user, expense(account, 1, ago(1))).await;
        fakes.drafts.outage.set(true);
        let input = sending(&fakes, user, expense(account, 300, ago(2)));
        assert_unavailable(confirm(&fakes, draft.id, input).await);
    }
}
