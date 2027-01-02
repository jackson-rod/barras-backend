//! `ReadPushReceipts`: what became of the messages the push service took (BAR-57 plan R11;
//! ADR-0044).

use std::collections::BTreeMap;
use std::sync::Arc;

use barras_kernel::Clock;

use crate::domain::errors::SettingsError;
use crate::domain::push_ticket::{KEPT_FOR, PushTicket, PushTicketId, READY_AFTER, Receipt};
use crate::ports::{DeviceTokenStore, PushReceipts, PushTicketStore, RECEIPTS_AT_ONCE};

/// Asks for the receipt of each message taken at least 15 minutes ago, and deletes the token of each
/// phone that no longer has the app. A receipt read, or too old for the service to hold, is
/// forgotten; one not ready is asked for again by the next run. Done twice, or cut halfway, it ends
/// the same: a ticket is forgotten last.
pub struct ReadPushReceipts {
    pub tickets: Arc<dyn PushTicketStore>,
    pub receipts: Arc<dyn PushReceipts>,
    pub tokens: Arc<dyn DeviceTokenStore>,
    pub clock: Arc<dyn Clock>,
}

/// What a run came to. Nothing here says whose a message was.
#[derive(Debug, Default)]
pub struct ReadPushReceiptsOutput {
    pub delivered: usize,
    /// The messages to a phone that no longer has the app.
    pub unregistered: usize,
    /// The tokens those deleted: none of a session that kept one since.
    pub tokens_deleted: u64,
    /// How many messages each refusal's code stopped.
    pub refused: BTreeMap<&'static str, usize>,
    pub not_ready: usize,
    /// The tickets forgotten without a receipt, past the time the service keeps one.
    pub expired: u64,
    /// What ended the run before its last ticket: those left wait for the next.
    pub failure: Option<SettingsError>,
}

impl ReadPushReceipts {
    /// Reads page after page until none is left or `stopped` says so, which it is asked before each.
    pub async fn execute(&self, stopped: &(dyn Fn() -> bool + Sync)) -> ReadPushReceiptsOutput {
        let mut output = ReadPushReceiptsOutput::default();
        output.failure = self.read(&mut output, stopped).await.err();
        output
    }

    async fn read(
        &self,
        output: &mut ReadPushReceiptsOutput,
        stopped: &(dyn Fn() -> bool + Sync),
    ) -> Result<(), SettingsError> {
        let now = self.clock.now();
        output.expired = self.tickets.prune(now - KEPT_FOR).await?;
        let mut last = None;
        while !stopped() {
            let page = self
                .tickets
                .due(now - READY_AFTER, last.as_ref(), RECEIPTS_AT_ONCE)
                .await?;
            if page.is_empty() {
                break;
            }
            self.settle(&page, output).await?;
            last = page.into_iter().next_back();
        }
        Ok(())
    }

    /// Reads the receipts of one page and does what they say.
    async fn settle(
        &self,
        page: &[PushTicket],
        output: &mut ReadPushReceiptsOutput,
    ) -> Result<(), SettingsError> {
        let ids: Vec<PushTicketId> = page.iter().map(|ticket| ticket.id.clone()).collect();
        let receipts = self.receipts.read(&ids).await?;
        let mut read = Vec::with_capacity(receipts.len());
        let mut unregistered = Vec::new();
        for ticket in page {
            let Some(receipt) = receipts.get(&ticket.id) else {
                output.not_ready += 1;
                continue;
            };
            read.push(ticket.clone());
            match receipt {
                Receipt::Delivered => output.delivered += 1,
                Receipt::Unregistered => unregistered.push(ticket.clone()),
                Receipt::Refused(refusal) => {
                    *output.refused.entry(refusal.code()).or_default() += 1;
                }
            }
        }
        output.unregistered += unregistered.len();
        output.tokens_deleted += self.forget(&unregistered, &read).await?;
        Ok(())
    }

    /// Deletes the tokens of the phones without the app and then the tickets read, and answers how
    /// many tokens it deleted.
    async fn forget(
        &self,
        unregistered: &[PushTicket],
        read: &[PushTicket],
    ) -> Result<u64, SettingsError> {
        let mut deleted = 0;
        if !unregistered.is_empty() {
            deleted = self.tokens.forget_unchanged(unregistered).await?;
        }
        if !read.is_empty() {
            self.tickets.forget(read).await?;
        }
        Ok(deleted)
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{AppError, SessionId, UserId};
    use time::{Duration, OffsetDateTime};

    use super::*;

    use crate::domain::delivery::PushRefusal;
    use crate::domain::push_token::PushToken;
    use crate::testing::Fakes;

    fn ticket_id(n: usize) -> PushTicketId {
        PushTicketId::new(&format!("ticket-{n:04}")).unwrap()
    }

    /// The fakes an hour and a day past the epoch.
    fn fakes() -> Fakes {
        let fakes = Fakes::default();
        fakes.clock.advance(Duration::hours(25));
        fakes
    }

    /// A message taken `age` ago, to the phone of a session of its own.
    async fn sent(fakes: &Fakes, n: usize, age: Duration) -> SessionId {
        let ticket = PushTicket {
            id: ticket_id(n),
            session: SessionId::generate(),
            sent_at: fakes.clock.now() - age,
        };
        let session = ticket.session;
        fakes.tickets.keep(&[ticket]).await.unwrap();
        session
    }

    /// The session keeps a token at `at`.
    async fn keeps_a_token(fakes: &Fakes, session: SessionId, at: OffsetDateTime) {
        let token = PushToken::new(&format!("ExponentPushToken[{session}]")).unwrap();
        let kept = fakes
            .device_tokens
            .keep(UserId::generate(), session, &token, at);
        kept.await.unwrap();
    }

    async fn run(fakes: &Fakes) -> ReadPushReceiptsOutput {
        fakes.read_push_receipts().execute(&|| false).await
    }

    fn waiting(fakes: &Fakes) -> Vec<PushTicketId> {
        let kept = fakes.tickets.kept().into_iter();
        kept.map(|ticket| ticket.id).collect()
    }

    #[tokio::test]
    async fn each_receipt_ready_is_counted_by_what_it_says_and_its_ticket_forgotten() {
        let fakes = fakes();
        for n in 1..=5 {
            sent(&fakes, n, Duration::minutes(20)).await;
        }
        let too_big = Receipt::Refused(PushRefusal::MessageTooBig);
        for (n, receipt) in [(1, Receipt::Delivered), (2, too_big), (3, too_big)] {
            fakes.receipts.answer(ticket_id(n), receipt);
        }
        let other = Receipt::Refused(PushRefusal::InvalidCredentials);
        fakes.receipts.answer(ticket_id(4), other);

        let output = run(&fakes).await;

        assert!(output.failure.is_none());
        assert_eq!(output.delivered, 1);
        let refused = [("invalid_credentials", 1), ("message_too_big", 2)];
        assert_eq!(output.refused, BTreeMap::from(refused));
        assert_eq!((output.unregistered, output.tokens_deleted), (0, 0));
        assert_eq!(output.not_ready, 1);
        assert_eq!(waiting(&fakes), [ticket_id(5)]);
    }

    #[tokio::test]
    async fn a_phone_without_the_app_loses_its_token_unless_it_kept_one_since_the_send() {
        let fakes = fakes();
        let sent_at = fakes.clock.now() - Duration::minutes(20);
        let gone = sent(&fakes, 1, Duration::minutes(20)).await;
        let back = sent(&fakes, 2, Duration::minutes(20)).await;
        let delivered = sent(&fakes, 3, Duration::minutes(20)).await;
        keeps_a_token(&fakes, gone, sent_at).await;
        keeps_a_token(&fakes, back, sent_at + Duration::SECOND).await;
        keeps_a_token(&fakes, delivered, sent_at).await;
        for n in [1, 2] {
            fakes.receipts.answer(ticket_id(n), Receipt::Unregistered);
        }
        fakes.receipts.answer(ticket_id(3), Receipt::Delivered);

        let output = run(&fakes).await;

        assert_eq!((output.unregistered, output.tokens_deleted), (2, 1));
        assert!(fakes.device_tokens.kept(gone).is_none());
        assert!(fakes.device_tokens.kept(back).is_some());
        assert!(fakes.device_tokens.kept(delivered).is_some());
        assert_eq!(waiting(&fakes), []);
    }

    #[tokio::test]
    async fn a_receipt_is_asked_for_from_15_minutes_after_the_send_and_forgotten_after_24_hours() {
        let fakes = fakes();
        let second = Duration::SECOND;
        sent(&fakes, 1, KEPT_FOR).await;
        sent(&fakes, 2, KEPT_FOR - second).await;
        sent(&fakes, 3, READY_AFTER).await;
        sent(&fakes, 4, READY_AFTER - second).await;

        let output = run(&fakes).await;

        assert_eq!((output.expired, output.not_ready), (1, 2));
        assert_eq!(fakes.receipts.asked(), [[ticket_id(2), ticket_id(3)]]);
        assert_eq!(waiting(&fakes), [2, 3, 4].map(ticket_id));
    }

    #[tokio::test]
    async fn a_thousand_are_asked_for_at_once_and_none_twice() {
        let fakes = fakes();
        for n in 1..=1_001 {
            sent(&fakes, n, Duration::minutes(20)).await;
        }
        fakes.receipts.answer(ticket_id(1_001), Receipt::Delivered);

        let output = run(&fakes).await;

        assert_eq!((output.not_ready, output.delivered), (1_000, 1));
        let asked = fakes.receipts.asked();
        assert_eq!(asked.iter().map(Vec::len).collect::<Vec<_>>(), [1_000, 1]);
        assert_eq!(asked[1], [ticket_id(1_001)]);
    }

    #[tokio::test]
    async fn with_nothing_to_ask_for_the_service_is_not_asked() {
        let fakes = fakes();
        run(&fakes).await;
        assert!(fakes.receipts.asked().is_empty());
    }

    #[tokio::test]
    async fn a_run_told_to_stop_asks_for_no_more() {
        let fakes = fakes();
        sent(&fakes, 1, Duration::minutes(20)).await;

        let output = fakes.read_push_receipts().execute(&|| true).await;

        assert!(output.failure.is_none());
        assert!(fakes.receipts.asked().is_empty());
        assert_eq!(waiting(&fakes), [ticket_id(1)]);
    }

    #[tokio::test]
    async fn a_failure_keeps_the_tickets_and_what_was_counted() {
        let fakes = fakes();
        sent(&fakes, 1, KEPT_FOR).await;
        let session = sent(&fakes, 2, Duration::minutes(20)).await;
        keeps_a_token(&fakes, session, OffsetDateTime::UNIX_EPOCH).await;
        fakes.receipts.answer(ticket_id(2), Receipt::Unregistered);

        fakes.receipts.outage.set(true);
        let output = run(&fakes).await;
        assert_eq!(output.expired, 1);
        assert_eq!(output.failure.unwrap().code(), "PUSH_UNAVAILABLE");

        // A token that could not be deleted keeps its ticket, so that the next run deletes it.
        fakes.receipts.outage.set(false);
        fakes.device_tokens.forget_tokens_outage.set(true);
        let output = run(&fakes).await;
        assert_eq!(output.failure.unwrap().code(), "SETTINGS_UNAVAILABLE");
        assert_eq!(waiting(&fakes), [ticket_id(2)]);

        fakes.device_tokens.forget_tokens_outage.set(false);
        assert_eq!(run(&fakes).await.tokens_deleted, 1);
        assert_eq!(waiting(&fakes), []);

        fakes.tickets.outage.set(true);
        let output = run(&fakes).await;
        assert_eq!(output.failure.unwrap().code(), "SETTINGS_UNAVAILABLE");
    }
}
