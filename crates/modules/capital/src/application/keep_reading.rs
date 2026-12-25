//! `KeepReading`: what was read of a receipt, a statement or a wallet, kept as a draft (BAR-43 spec
//! §3.9; BAR-49 plan R3 to R5).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};

use crate::domain::account::AccountId;
use crate::domain::claim::Made;
use crate::domain::draft::{Draft, DraftId, DraftSource, NewReading, ReadParts};
use crate::domain::errors::CapitalError;
use crate::domain::movement_date::is_storable;
use crate::ports::{DraftStore, Fingerprints};

/// A source and what was read of it. No `Debug`: `text` may say anything of a person.
#[derive(Clone)]
pub struct KeepReadingInput {
    pub user: UserId,
    pub source: DraftSource,
    /// What tells the source from any other, in its order: a receipt's lines. It is digested and
    /// dropped.
    pub text: Vec<String>,
    /// The account the person picked, if they did.
    pub account: Option<AccountId>,
    /// `None` when the source was unreadable.
    pub parts: Option<ReadParts>,
}

/// Makes one draft of a source however many times it is sent: `Made::First` when what was read now
/// is kept, `Made::Repeat` when its draft waits for the person already.
pub struct KeepReading {
    pub drafts: Arc<dyn DraftStore>,
    pub fingerprints: Arc<dyn Fingerprints>,
    pub clock: Arc<dyn Clock>,
}

impl KeepReading {
    pub async fn execute(&self, input: KeepReadingInput) -> Result<Made<Draft>, CapitalError> {
        let reading = NewReading {
            id: DraftId::generate(),
            source: input.source,
            fingerprint: self.fingerprints.of(input.user, input.source, &input.text),
            account: input.account,
            parts: input.parts.map(|parts| ReadParts {
                occurred_at: parts.occurred_at.filter(|at| is_storable(*at)),
                ..parts
            }),
        };
        self.drafts
            .keep(input.user, reading, self.clock.now())
            .await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::Currency;
    use time::Duration;
    use time::macros::datetime;

    use super::*;

    use crate::application::DeleteTransactionInput;
    use crate::application::tests::{
        accounts_of, accounts_out_of_reach, ago, assert_code, assert_unavailable, balance, bank,
        cash, categories_out_of_reach, close, confirmed, discard, drafts_of, expense, open,
        purchase, read, receipt, spend, transactions_of,
    };
    use crate::domain::category_choice::CategoryChoice;
    use crate::domain::draft::{DraftState, Proposal, ReadKind};
    use crate::domain::limits::{DRAFT_LIMIT, DRAFT_TOTAL_LIMIT};
    use crate::domain::transaction::TransactionId;
    use crate::domain::transaction_kind::TransactionKind;
    use crate::testing::Fakes;

    async fn again(fakes: &Fakes, input: KeepReadingInput) -> Result<Made<Draft>, CapitalError> {
        fakes.keep_reading().execute(input).await
    }

    fn lunch() -> ReadParts {
        purchase(1_250, ago(1))
    }

    /// The id of the transaction the proposal says may be its duplicate.
    fn duplicate(draft: &Draft) -> Option<TransactionId> {
        let proposal = draft.proposal.as_ref().unwrap();
        proposal.possible_duplicate.as_ref().map(|found| found.id)
    }

    #[tokio::test]
    async fn a_reading_waits_as_a_draft_and_changes_neither_a_balance_nor_the_transactions() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 5_000)).await;

        let mut input = receipt(user, "one", Some(lunch()));
        input.account = Some(account.id);
        let draft = read(&fakes, input).await;

        let kept = Draft {
            id: draft.id,
            source: DraftSource::Receipt,
            proposal: Some(Proposal {
                account: Some(account.id),
                parts: lunch(),
                possible_duplicate: None,
            }),
            created_at: fakes.clock.now(),
        };
        assert_eq!(draft, kept);
        assert_eq!(drafts_of(&fakes, user).await, [kept]);
        assert_eq!(accounts_of(&fakes, user).await, [account]);
        assert_eq!(transactions_of(&fakes, user).await, []);
    }

    /// The table refuses such a date, and a refused row would reach Postgres's log whole.
    #[tokio::test]
    async fn a_date_no_transaction_may_have_is_one_that_could_not_be_told() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        for (text, occurred_at, is_kept) in [
            ("before", datetime!(1899-12-31 23:59:59 -5), false),
            ("first", datetime!(1900-01-01 00:00 -5), true),
            ("last", datetime!(9999-12-31 23:59:59 UTC), true),
            ("after", datetime!(9999-12-31 19:00 -5), false),
        ] {
            let draft = read(
                &fakes,
                receipt(user, text, Some(purchase(1_250, occurred_at))),
            )
            .await;

            let parts = draft.proposal.unwrap().parts;
            assert_eq!(parts.occurred_at, is_kept.then_some(occurred_at), "{text}");
            assert!(parts.amount.is_some(), "{text}");
        }
    }

    #[tokio::test]
    async fn the_same_text_again_answers_the_draft_that_waits_as_it_is() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let draft = read(&fakes, receipt(user, "one", Some(lunch()))).await;
        fakes.clock.advance(Duration::days(1));

        let repeat = again(&fakes, receipt(user, "one", None)).await.unwrap();

        assert_eq!(repeat, Made::Repeat(draft.clone()));
        assert_eq!(drafts_of(&fakes, user).await, [draft]);
        // Another text, another kind of source and another person each make a draft of their own.
        read(&fakes, receipt(user, "two", Some(lunch()))).await;
        let mut paid = receipt(user, "one", Some(lunch()));
        paid.source = DraftSource::Wallet;
        read(&fakes, paid).await;
        read(&fakes, receipt(UserId::generate(), "one", Some(lunch()))).await;
        assert_eq!(drafts_of(&fakes, user).await.len(), 3);
    }

    #[tokio::test]
    async fn a_source_of_which_nothing_is_left_is_read_again_on_the_same_draft() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let unreadable = read(&fakes, receipt(user, "one", None)).await;
        assert_eq!(unreadable.state(), DraftState::Unreadable);
        assert_eq!(drafts_of(&fakes, user).await, []);

        let is_read_again = async |days| {
            fakes.clock.advance(Duration::days(days));
            let draft = read(&fakes, receipt(user, "one", Some(lunch()))).await;
            assert_eq!(draft.id, unreadable.id);
            assert_eq!(draft.created_at, fakes.clock.now());
            assert_eq!(drafts_of(&fakes, user).await, [draft]);
        };
        is_read_again(1).await;
        discard(&fakes, user, unreadable.id).await.unwrap();
        is_read_again(1).await;
        fakes.clock.advance(Duration::days(31));
        fakes.expire_drafts().execute().await.unwrap();
        is_read_again(1).await;
    }

    #[tokio::test]
    async fn a_source_recorded_is_refused_while_its_transaction_is_there() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 5_000)).await.id;
        let draft = read(&fakes, receipt(user, "one", Some(lunch()))).await;
        let details = expense(account, 1_250, ago(1));
        let recorded = confirmed(&fakes, user, draft.id, details).await;

        let refused = again(&fakes, receipt(user, "one", Some(lunch()))).await;
        assert_code(refused, CapitalError::RECEIPT_ALREADY_RECORDED);

        let id = recorded.transaction.id;
        let input = DeleteTransactionInput { user, id };
        fakes.delete_transaction().execute(input).await.unwrap();
        let anew = read(&fakes, receipt(user, "one", Some(lunch()))).await;
        assert_eq!(anew.id, draft.id);
        assert_eq!(accounts_of(&fakes, user).await[0].balance, balance(5_000));
    }

    #[tokio::test]
    async fn the_101st_draft_that_waits_is_refused_and_the_same_text_never() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let gone = read(&fakes, receipt(user, "gone", Some(lunch()))).await;
        discard(&fakes, user, gone.id).await.unwrap();
        for n in 0..DRAFT_LIMIT {
            read(&fakes, receipt(user, &n.to_string(), Some(lunch()))).await;
        }

        let refused = again(&fakes, receipt(user, "more", Some(lunch()))).await;
        assert_code(refused, CapitalError::DRAFT_LIMIT_REACHED);

        let repeat = again(&fakes, receipt(user, "0", Some(lunch()))).await;
        assert!(matches!(repeat, Ok(Made::Repeat(_))), "{repeat:?}");
        read(&fakes, receipt(user, "gone", Some(lunch()))).await;
        read(&fakes, receipt(UserId::generate(), "more", Some(lunch()))).await;
    }

    #[tokio::test]
    async fn the_100001st_source_is_refused_though_no_draft_waits() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let count = DRAFT_TOTAL_LIMIT - 1;
        fakes.drafts.discard_more(user, count, fakes.clock.now());
        let last = read(&fakes, receipt(user, "last", Some(lunch()))).await;
        discard(&fakes, user, last.id).await.unwrap();

        let refused = again(&fakes, receipt(user, "more", Some(lunch()))).await;
        assert_code(refused, CapitalError::DRAFT_LIMIT_REACHED);
        read(&fakes, receipt(user, "last", Some(lunch()))).await;
    }

    #[tokio::test]
    async fn an_account_or_a_category_out_of_the_person_s_reach_is_not_found() {
        let fakes = Fakes::default();
        for (user, account) in accounts_out_of_reach(&fakes).await {
            for parts in [Some(lunch()), None] {
                let mut input = receipt(user, "one", parts);
                input.account = Some(account);
                assert_code(again(&fakes, input).await, CapitalError::ACCOUNT_NOT_FOUND);
            }
            assert_eq!(drafts_of(&fakes, user).await, []);
        }
        for (user, id) in categories_out_of_reach(&fakes).await {
            let kind = TransactionKind::Expense;
            let proposed = ReadParts {
                kind: Some(ReadKind::Category(CategoryChoice::Own { id, kind })),
                ..lunch()
            };
            let refused = again(&fakes, receipt(user, "one", Some(proposed))).await;
            assert_code(refused, CapitalError::CATEGORY_NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn the_closest_transaction_of_the_same_money_within_3_days_may_be_its_duplicate() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        let other = open(&fakes, bank(user, 0)).await.id;
        let dollars = open(&fakes, cash(user, 0)).await.id;
        let stranger = UserId::generate();
        let theirs = open(&fakes, bank(stranger, 0)).await.id;
        let at = ago(10);
        let spent = async |user, account, cents, at| {
            let recorded = spend(&fakes, user, expense(account, cents, at)).await;
            recorded.transaction.id
        };
        let mut texts = 0..;
        let mut look = async |account, parts| {
            let mut input = receipt(user, &texts.next().unwrap().to_string(), Some(parts));
            input.account = account;
            duplicate(&read(&fakes, input).await)
        };
        let sought = || purchase(100, at);
        let (days, instant) = (Duration::days(3), Duration::microseconds(1));

        // Another amount, another currency, another person and a moment past 3 days on either side.
        spent(user, account, 101, at).await;
        spent(user, dollars, 100, at).await;
        spent(stranger, theirs, 100, at).await;
        spent(user, account, 100, at - days - instant).await;
        spent(user, account, 100, at + days + instant).await;
        assert_eq!(look(None, sought()).await, None);

        let edge = spent(user, account, 100, at + days).await;
        assert_eq!(look(None, sought()).await, Some(edge));
        // Closer, in another account: any will do when none was picked, and only that one when one
        // was.
        let closer = spent(user, other, 100, at - Duration::days(1)).await;
        assert_eq!(look(None, sought()).await, Some(closer));
        assert_eq!(look(Some(account), sought()).await, Some(edge));
        assert_eq!(look(Some(other), sought()).await, Some(closer));
        assert_eq!(look(Some(dollars), sought()).await, None);
        // As close after as before: the lowest id.
        let after = spent(user, other, 100, at + Duration::days(1)).await;
        assert_eq!(look(None, sought()).await, Some(closer.min(after)));

        for parts in [
            ReadParts {
                amount: None,
                ..sought()
            },
            ReadParts {
                currency: None,
                ..sought()
            },
            ReadParts {
                occurred_at: None,
                ..sought()
            },
            ReadParts {
                currency: Some(Currency::EUR),
                ..sought()
            },
        ] {
            assert_eq!(look(None, parts).await, None);
        }
    }

    #[tokio::test]
    async fn a_draft_whose_account_was_archived_since_still_waits() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        let mut input = receipt(user, "one", Some(lunch()));
        input.account = Some(account);
        let draft = read(&fakes, input).await;
        close(&fakes, user, account).await;
        assert_eq!(drafts_of(&fakes, user).await, [draft]);
    }

    #[tokio::test]
    async fn a_store_that_is_down_is_unavailable() {
        let fakes = Fakes::default();
        fakes.drafts.outage.set(true);
        let input = receipt(UserId::generate(), "one", None);
        assert_unavailable(again(&fakes, input).await);
    }
}
