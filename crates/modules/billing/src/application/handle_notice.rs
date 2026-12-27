//! `HandleNotice`: RevenueCat says that something changed for somebody (BAR-53 spec §3.4).

use std::sync::Arc;

use barras_kernel::Clock;

use super::services::customer_reader::CustomerReader;
use super::services::time_left::TimeLeft;
use crate::domain::billing_switch::BillingSwitch;
use crate::domain::customer::Customer;
use crate::domain::errors::BillingError;
use crate::domain::notice::Notice;
use crate::domain::reading::Prompt;
use crate::ports::{NoticeSignatures, NoticeStore, PlanEvents, SubscriptionStore};

/// The most people of ours one notice makes us read. A transfer names two; more than these is no
/// notice we understand, and their readings would not fit in a request.
const PEOPLE: usize = 4;

/// Reads the bytes of a notice, which a module cannot: it has no JSON. One it cannot read is
/// `Unavailable`, so that RevenueCat sends it again and the log shows it.
pub type ReadNotice<'a> = dyn Fn(&[u8]) -> Result<Notice, BillingError> + Send + Sync + 'a;

/// A notice as it came. It has no `Debug`: the body is never logged.
pub struct HandleNoticeInput<'a> {
    pub body: &'a [u8],
    /// The header with the signature, `None` when there is none.
    pub signature: Option<&'a str>,
    /// Called only once the signature is right, so that nothing reads a forged body.
    pub read: &'a ReadNotice<'a>,
}

/// Checks the signature over the bytes, reads again every person the notice names, and keeps its
/// id last, so that one half done is done again when RevenueCat repeats it. It answers `Ok` for one
/// handled already, for a test and for one about nobody of ours (BAR-54 plan R8).
pub struct HandleNotice {
    pub switch: BillingSwitch,
    pub signatures: Arc<dyn NoticeSignatures>,
    pub notices: Arc<dyn NoticeStore>,
    pub store: Arc<dyn SubscriptionStore>,
    pub reader: Arc<CustomerReader>,
    pub events: Arc<dyn PlanEvents>,
    pub clock: Arc<dyn Clock>,
}

impl HandleNotice {
    pub async fn execute(&self, input: HandleNoticeInput<'_>) -> Result<(), BillingError> {
        self.switch.check()?;
        let time = TimeLeft::of_a_request(&*self.clock);
        let signature = input.signature.ok_or(BillingError::NoticeRefused)?;
        self.signatures
            .check(input.body, signature, self.clock.now())?;
        let notice = (input.read)(input.body)?;
        if self.notices.is_handled(&notice.id).await? {
            return Ok(());
        }
        self.read_everybody(&self.people(&notice).await?, &time)
            .await?;
        self.notices
            .keep(&notice.id, &notice.kind, self.clock.now())
            .await
    }

    async fn people(&self, notice: &Notice) -> Result<Vec<Customer>, BillingError> {
        let names = notice.names();
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let people = self.store.named(&names).await?;
        if people.len() > PEOPLE {
            return Err(BillingError::Unavailable(
                "a notice names more people than one request can read".into(),
            ));
        }
        Ok(people)
    }

    /// Reads each one, and fails at the end with the first failure: one person who cannot be read
    /// must not keep another, who has just paid, from their Pro.
    async fn read_everybody(
        &self,
        people: &[Customer],
        time: &TimeLeft<'_>,
    ) -> Result<(), BillingError> {
        let mut outcome = Ok(());
        for customer in people {
            let read = self.read_one(*customer, time).await;
            outcome = outcome.and(read);
        }
        outcome
    }

    async fn read_one(&self, customer: Customer, time: &TimeLeft<'_>) -> Result<(), BillingError> {
        let read = self
            .reader
            .read(customer, Prompt::Notice, time.next()?)
            .await?;
        if read.plan_changed {
            self.events.plan_changed(customer.user).await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use barras_kernel::AppError;

    use super::*;
    use crate::domain::external_text::{NoticeId, NoticeKind};
    use crate::domain::notice::NamedIn;
    use crate::testing::{FakeSignatures, Fakes, customer_id, subscription};

    const BODY: &[u8] = b"the bytes as they came";

    /// A notice of `kind` that names the customers of `bytes`.
    fn notice(kind: &str, bytes: &[u8]) -> Notice {
        let aliases: Vec<String> = bytes
            .iter()
            .map(|byte| customer_id(*byte).expose().to_string())
            .collect();
        Notice::new(
            NoticeId::parse("n-1").unwrap(),
            NoticeKind::parse(kind).unwrap(),
            NamedIn {
                aliases: &aliases,
                ..NamedIn::default()
            },
        )
    }

    /// Sends `notice` signed, and answers its code when it fails.
    async fn send(fakes: &Fakes, notice: &Notice) -> Result<(), &'static str> {
        fakes
            .handle_notice()
            .execute(HandleNoticeInput {
                body: BODY,
                signature: Some(FakeSignatures::RIGHT),
                read: &|body| {
                    assert_eq!(body, BODY);
                    Ok(notice.clone())
                },
            })
            .await
            .map_err(|error| error.code())
    }

    #[tokio::test]
    async fn everybody_named_is_read_and_whoever_changed_is_told() {
        let fakes = Fakes::default();
        let (ana, bob) = (fakes.customer(1), fakes.customer(2));
        // A transfer: Bob had it, and Ana has it now.
        fakes.hold(bob, vec![subscription("a")]);
        fakes.revenuecat.know(ana.id, vec![subscription("a")]);
        fakes.revenuecat.know(bob.id, vec![]);
        let notice = notice("TRANSFER", &[1, 2, 9]);

        assert_eq!(send(&fakes, &notice).await, Ok(()));

        assert_eq!(
            fakes.database.held(ana.user).unwrap().subscriptions.len(),
            1
        );
        assert_eq!(fakes.database.held(bob.user).unwrap().subscriptions, []);
        let mut told = fakes.events.sent();
        told.sort();
        let mut both = [ana.user, bob.user];
        both.sort();
        assert_eq!(told, both);
        let kept = [(notice.id.clone(), notice.kind.clone(), fakes.clock.now())];
        assert_eq!(fakes.database.notices(), kept);
    }

    #[tokio::test]
    async fn a_notice_repeated_reads_nothing() {
        let fakes = Fakes::default();
        fakes.customer(1);
        let notice = notice("RENEWAL", &[1]);

        assert_eq!(send(&fakes, &notice).await, Ok(()));
        assert_eq!(send(&fakes, &notice).await, Ok(()));

        assert_eq!(fakes.revenuecat.asked().len(), 1);
    }

    #[tokio::test]
    async fn a_test_and_a_notice_about_nobody_of_ours_are_kept_and_read_nothing() {
        for notice in [notice("TEST", &[1]), notice("RENEWAL", &[9])] {
            let fakes = Fakes::default();
            fakes.customer(1);

            assert_eq!(send(&fakes, &notice).await, Ok(()));

            assert_eq!(fakes.revenuecat.asked(), []);
            assert_eq!(fakes.database.notices().len(), 1);
        }
    }

    #[tokio::test]
    async fn a_forged_notice_is_refused_before_anything_reads_it() {
        let fakes = Fakes::default();
        for signature in [None, Some("forged")] {
            let refused = fakes
                .handle_notice()
                .execute(HandleNoticeInput {
                    body: BODY,
                    signature,
                    read: &|_| panic!("a forged body was read"),
                })
                .await;

            assert_eq!(refused.unwrap_err().code(), "NOTICE_SIGNATURE_INVALID");
        }
        assert_eq!(fakes.database.notices(), []);
    }

    #[tokio::test]
    async fn a_signed_notice_that_cannot_be_read_is_unavailable() {
        let fakes = Fakes::default();

        let failed = fakes
            .handle_notice()
            .execute(HandleNoticeInput {
                body: BODY,
                signature: Some(FakeSignatures::RIGHT),
                read: &|_| Err(BillingError::Unavailable("not a notice".into())),
            })
            .await;

        assert_eq!(failed.unwrap_err().code(), "BILLING_UNAVAILABLE");
    }

    #[tokio::test]
    async fn four_people_are_read_and_five_are_refused_unread() {
        let fakes = Fakes::default();
        for byte in 1..=5 {
            fakes.customer(byte);
        }

        let five = send(&fakes, &notice("TRANSFER", &[1, 2, 3, 4, 5])).await;
        assert_eq!(five, Err("BILLING_UNAVAILABLE"));
        assert_eq!(fakes.revenuecat.asked(), []);
        assert_eq!(fakes.database.notices(), []);

        let four = send(&fakes, &notice("TRANSFER", &[1, 2, 3, 4])).await;
        assert_eq!(four, Ok(()));
        assert_eq!(fakes.revenuecat.asked().len(), 4);
    }

    #[tokio::test]
    async fn one_who_cannot_be_read_does_not_hold_back_the_other_and_the_notice_is_not_kept() {
        let fakes = Fakes::default();
        let people = [fakes.customer(1), fakes.customer(2)];
        for (failing, paying) in [(people[0], people[1]), (people[1], people[0])] {
            fakes.revenuecat.know(paying.id, vec![subscription("a")]);
            fakes.revenuecat.fail(failing.id);

            let sent = send(&fakes, &notice("TRANSFER", &[1, 2])).await;

            assert_eq!(sent, Err("BILLING_UNAVAILABLE"));
            assert!(fakes.events.sent().contains(&paying.user));
            assert_eq!(fakes.database.notices(), []);
        }
    }

    #[tokio::test]
    async fn the_readings_share_the_time_of_the_request_and_past_it_the_rest_are_not_asked() {
        let fakes = Fakes::default();
        for byte in 1..=3 {
            let customer = fakes.customer(byte);
            fakes.revenuecat.know(customer.id, vec![]);
        }
        fakes.revenuecat.take(time::Duration::seconds(2));

        let sent = send(&fakes, &notice("TRANSFER", &[1, 2, 3])).await;

        assert_eq!(sent, Err("BILLING_UNAVAILABLE"));
        let given: Vec<Duration> = fakes
            .revenuecat
            .asked()
            .into_iter()
            .map(|(_, within)| within)
            .collect();
        assert_eq!(
            given,
            [Duration::from_millis(3_500), Duration::from_millis(1_500)]
        );
    }

    #[tokio::test]
    async fn billing_off_or_the_store_down_is_unavailable() {
        let off = Fakes {
            switch: BillingSwitch::Off,
            ..Fakes::default()
        };
        let down = Fakes::default();
        down.database.outage.set(true);

        for fakes in [off, down] {
            let sent = send(&fakes, &notice("RENEWAL", &[1])).await;
            assert_eq!(sent, Err("BILLING_UNAVAILABLE"));
        }
    }
}
