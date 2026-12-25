//! `ReadReceipt`: the text of a receipt becomes a draft (BAR-43 spec §3.10; BAR-49 plan R5, R8).

use std::sync::Arc;

use barras_kernel::UserId;

use crate::application::{KeepReading, KeepReadingInput};
use crate::domain::account::AccountId;
use crate::domain::claim::Made;
use crate::domain::draft::{Draft, DraftSource};
use crate::domain::errors::CapitalError;
use crate::domain::receipt::{ReceiptLine, read_receipt};
use crate::ports::ReadingLimits;

/// The lines of a receipt as its person sent them. No `Debug`, for the reason `ReceiptLine` gives.
#[derive(Clone)]
pub struct ReadReceiptInput {
    pub user: UserId,
    /// The account the person picked, if they did.
    pub account: Option<AccountId>,
    pub lines: Vec<ReceiptLine>,
}

/// Reads a receipt and keeps what it says, by the rules of `KeepReading`. The lines are dropped.
pub struct ReadReceipt {
    pub limits: Arc<dyn ReadingLimits>,
    pub keep: KeepReading,
}

impl ReadReceipt {
    pub async fn execute(&self, input: ReadReceiptInput) -> Result<Made<Draft>, CapitalError> {
        self.limits.receipt(input.user).await?;
        let parts = read_receipt(&input.lines);
        let reading = KeepReadingInput {
            user: input.user,
            source: DraftSource::Receipt,
            text: input
                .lines
                .into_iter()
                .map(ReceiptLine::into_text)
                .collect(),
            account: input.account,
            parts,
        };
        self.keep.execute(reading).await
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use barras_kernel::{AppError, Currency};
    use time::macros::datetime;

    use super::*;
    use crate::application::tests::{
        accounts_out_of_reach, assert_code, assert_unavailable, bank, discard, drafts_of, open,
    };
    use crate::domain::draft::DraftState;
    use crate::domain::receipt::{Corners, LineText};
    use crate::testing::Fakes;

    /// The receipt whose rows are `rows`, each `apart` pixels under the one before.
    fn receipt(user: UserId, rows: &[&str], apart: i32) -> ReadReceiptInput {
        let lines = rows.iter().zip(0..).map(|(text, at)| {
            let (top, bottom) = (at * apart, at * apart + 20);
            let corners = [(0, top), (200, top), (200, bottom), (0, bottom)];
            let corners = Corners::new(corners).unwrap();
            ReceiptLine::new(LineText::new((*text).to_owned()).ok().unwrap(), corners)
        });
        ReadReceiptInput {
            user,
            account: None,
            lines: lines.collect(),
        }
    }

    const LUNCH: [&str; 4] = [
        "FOGON DE MARTE",
        "NIT 900.000.002-2",
        "05/12/2026 14:30",
        "TOTAL $ 45.900",
    ];

    async fn read(fakes: &Fakes, input: ReadReceiptInput) -> Result<Made<Draft>, CapitalError> {
        fakes.read_receipt().execute(input).await
    }

    #[tokio::test]
    async fn a_receipt_waits_as_a_draft_of_what_it_says_in_the_account_picked() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let account = open(&fakes, bank(user, 0)).await.id;
        let mut input = receipt(user, &LUNCH, 30);
        input.account = Some(account);

        let Made::First(draft) = read(&fakes, input).await.unwrap() else {
            panic!("a draft waited already");
        };

        assert_eq!(draft.source, DraftSource::Receipt);
        let proposal = draft.proposal.clone().unwrap();
        assert_eq!(proposal.account, Some(account));
        let parts = proposal.parts;
        assert_eq!(parts.amount.unwrap().amount(), "45900".parse().unwrap());
        assert_eq!(parts.currency, Some(Currency::COP));
        assert_eq!(parts.occurred_at, Some(datetime!(2026-12-05 19:30 UTC)));
        assert_eq!(parts.merchant.unwrap().as_str(), "FOGON DE MARTE");
        assert_eq!(drafts_of(&fakes, user).await, [draft]);
    }

    #[tokio::test]
    async fn the_same_text_is_the_same_receipt_wherever_its_lines_are() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let first = read(&fakes, receipt(user, &LUNCH, 30)).await.unwrap();
        let again = read(&fakes, receipt(user, &LUNCH, 40)).await.unwrap();
        let Made::Repeat(again) = again else {
            panic!("it was read twice");
        };
        assert_eq!(again, first.into_record());

        // After a discard it is read again, on the same draft.
        discard(&fakes, user, again.id).await.unwrap();
        let Made::First(anew) = read(&fakes, receipt(user, &LUNCH, 30)).await.unwrap() else {
            panic!("the discarded one was answered");
        };
        assert_eq!(anew.id, again.id);
    }

    #[tokio::test]
    async fn one_that_says_neither_when_nor_how_much_is_unreadable() {
        let fakes = Fakes::default();
        let input = receipt(UserId::generate(), &["FOGON DE MARTE"], 30);
        let draft = read(&fakes, input).await.unwrap().into_record();
        assert_eq!(draft.state(), DraftState::Unreadable);
    }

    #[tokio::test]
    async fn an_account_out_of_reach_is_not_found() {
        let fakes = Fakes::default();
        for (user, account) in accounts_out_of_reach(&fakes).await {
            let mut input = receipt(user, &LUNCH, 30);
            input.account = Some(account);
            assert_code(read(&fakes, input).await, "ACCOUNT_NOT_FOUND");
        }
    }

    #[tokio::test]
    async fn past_the_limit_nothing_is_read_and_the_answer_says_when_to_try_again() {
        let fakes = Fakes::default();
        let user = UserId::generate();
        let retry_after = Duration::from_secs(60);
        fakes.reading_limits.refuse(user, retry_after);

        let error = read(&fakes, receipt(user, &LUNCH, 30)).await.unwrap_err();

        assert_eq!(error.code(), "RATE_LIMITED");
        assert_eq!(error.retry_after(), Some(retry_after));
        assert!(drafts_of(&fakes, user).await.is_empty());
        let other = receipt(UserId::generate(), &LUNCH, 30);
        assert!(read(&fakes, other).await.is_ok());
    }

    #[tokio::test]
    async fn a_limit_or_a_store_that_is_down_is_unavailable() {
        let user = UserId::generate();
        let fakes = Fakes::default();
        fakes.reading_limits.outage.set(true);
        assert_unavailable(read(&fakes, receipt(user, &LUNCH, 30)).await);
        assert!(drafts_of(&fakes, user).await.is_empty());
        let fakes = Fakes::default();
        fakes.drafts.outage.set(true);
        assert_unavailable(read(&fakes, receipt(user, &LUNCH, 30)).await);
    }
}
