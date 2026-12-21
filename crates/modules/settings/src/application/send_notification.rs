//! `SendNotification`: sends one notification to the phones of a person who wants its kind
//! (BAR-97 spec §3.16; BAR-31 plan S3).

use std::sync::Arc;

use barras_kernel::{Clock, UserId};
use thiserror::Error;

use crate::domain::delivery::{Delivery, PushRefusal, SendOutcome};
use crate::domain::errors::SettingsError;
use crate::domain::notification::NotificationTexts;
use crate::domain::notification_kind::NotificationKind;
use crate::domain::notifications::Notifications;
use crate::domain::push_token::PushToken;
use crate::ports::{DeviceTokenStore, PushMessage, PushSender};

/// The person, the kind of the notification, and its text in each language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendNotificationInput {
    pub user: UserId,
    pub kind: NotificationKind,
    pub texts: NotificationTexts,
}

/// Sends the notification to each live session's token, in the person's language, unless they
/// turned its kind off. The plan is not checked here: the stage that sends a Pro kind checks it.
pub struct SendNotification {
    pub tokens: Arc<dyn DeviceTokenStore>,
    pub sender: Arc<dyn PushSender>,
    pub clock: Arc<dyn Clock>,
}

impl SendNotification {
    pub async fn execute(
        &self,
        input: SendNotificationInput,
    ) -> Result<SendOutcome, SettingsError> {
        let SendNotificationInput { user, kind, texts } = input;
        let targets = self.tokens.targets(user, kind, self.clock.now()).await?;
        let choice = targets.choice.map(|on| (kind, on));
        if !Notifications::from_choices(choice).enabled(kind) {
            return Ok(SendOutcome::KindOff);
        }
        if targets.tokens.is_empty() {
            return Ok(SendOutcome::NoToken);
        }
        let notification = texts.in_language(targets.language);
        let messages: Vec<PushMessage> = targets
            .tokens
            .into_iter()
            .map(|token| PushMessage {
                token,
                notification: notification.clone(),
            })
            .collect();
        let deliveries = self.sender.send(&messages).await?;
        let tally = Tally::of(&messages, &deliveries)?;
        let unregistered = tally.unregistered.len();
        Ok(SendOutcome::Sent {
            taken: tally.taken,
            refused: tally.refused,
            unregistered,
            unregistered_left: self.forget(&tally.unregistered).await,
        })
    }

    /// Deletes the tokens the service no longer knows, in one call, and answers how many are left.
    /// A deletion that fails leaves the send standing: the next send meets the tokens again.
    async fn forget(&self, unregistered: &[PushToken]) -> usize {
        if unregistered.is_empty() {
            return 0;
        }
        match self.tokens.forget_tokens(unregistered).await {
            Ok(_) => 0,
            Err(_) => unregistered.len(),
        }
    }
}

/// The service's word on each message, counted.
#[derive(Debug, PartialEq, Eq)]
struct Tally {
    taken: usize,
    refused: Vec<PushRefusal>,
    unregistered: Vec<PushToken>,
}

impl Tally {
    /// Pairs each message with its delivery. A service that answers a number of deliveries other
    /// than the messages' cannot be read message by message: it is `PushUnavailable`.
    fn of(messages: &[PushMessage], deliveries: &[Delivery]) -> Result<Self, SettingsError> {
        if deliveries.len() != messages.len() {
            return Err(SettingsError::PushUnavailable(Box::new(Miscounted {
                sent: messages.len(),
                answered: deliveries.len(),
            })));
        }
        let mut tally = Self {
            taken: 0,
            refused: Vec::new(),
            unregistered: Vec::new(),
        };
        for (message, delivery) in messages.iter().zip(deliveries) {
            match delivery {
                Delivery::Taken => tally.taken += 1,
                Delivery::Refused(refusal) => tally.refused.push(*refusal),
                Delivery::Unregistered => tally.unregistered.push(message.token.clone()),
            }
        }
        Ok(tally)
    }
}

#[derive(Debug, Error)]
#[error("the push service answered {answered} deliveries for {sent} messages")]
struct Miscounted {
    sent: usize,
    answered: usize,
}

#[cfg(test)]
mod tests {
    use NotificationKind::{Goals, News};
    use async_trait::async_trait;
    use barras_kernel::AppError;

    use super::*;

    use crate::domain::language::Language;
    use crate::domain::notification::Notification;
    use crate::ports::Targets;
    use crate::testing::Fakes;

    fn token(n: u8) -> PushToken {
        PushToken::new(&format!("ExponentPushToken[token-{n}]")).unwrap()
    }

    fn texts() -> NotificationTexts {
        let text = |title: &str, body: &str| Notification {
            title: title.to_owned(),
            body: body.to_owned(),
        };
        NotificationTexts {
            es: text("Hola", "Una prueba"),
            en: text("Hello", "A test"),
        }
    }

    /// The person's choice for the kind, their language and `token(n)` for each of `tokens`.
    fn targets(choice: Option<bool>, language: Option<Language>, tokens: &[u8]) -> Targets {
        Targets {
            choice,
            language,
            tokens: tokens.iter().copied().map(token).collect(),
        }
    }

    /// A person with `targets` for `kind`.
    fn person(fakes: &Fakes, kind: NotificationKind, targets: Targets) -> UserId {
        let user = UserId::generate();
        fakes.device_tokens.set_targets(user, kind, targets);
        user
    }

    async fn send(
        fakes: &Fakes,
        user: UserId,
        kind: NotificationKind,
    ) -> Result<SendOutcome, SettingsError> {
        let input = SendNotificationInput {
            user,
            kind,
            texts: texts(),
        };
        fakes.send_notification().execute(input).await
    }

    fn sent(
        taken: usize,
        refused: Vec<PushRefusal>,
        unregistered: usize,
        left: usize,
    ) -> SendOutcome {
        SendOutcome::Sent {
            taken,
            refused,
            unregistered,
            unregistered_left: left,
        }
    }

    /// The messages of one send, each of `tokens` with `notification`.
    fn one_send(tokens: &[u8], notification: &Notification) -> Vec<Vec<PushMessage>> {
        let message = |n: &u8| PushMessage {
            token: token(*n),
            notification: notification.clone(),
        };
        vec![tokens.iter().map(message).collect()]
    }

    #[tokio::test]
    async fn a_kind_turned_off_sends_nothing() {
        let fakes = Fakes::default();
        let user = person(&fakes, Goals, targets(Some(false), None, &[1]));

        let outcome = send(&fakes, user, Goals).await.unwrap();

        assert_eq!(outcome, SendOutcome::KindOff);
        assert!(fakes.push.sends().is_empty());
    }

    #[tokio::test]
    async fn a_kind_off_by_default_sends_nothing() {
        let fakes = Fakes::default();
        let user = person(&fakes, News, targets(None, None, &[1]));

        let outcome = send(&fakes, user, News).await.unwrap();

        assert_eq!(outcome, SendOutcome::KindOff);
        assert!(fakes.push.sends().is_empty());
    }

    #[tokio::test]
    async fn a_kind_on_by_default_sends() {
        let fakes = Fakes::default();
        let user = person(&fakes, Goals, targets(None, None, &[1]));

        let outcome = send(&fakes, user, Goals).await.unwrap();

        assert_eq!(outcome, sent(1, vec![], 0, 0));
        assert_eq!(fakes.push.sends(), one_send(&[1], &texts().es));
    }

    #[tokio::test]
    async fn a_kind_turned_on_sends_though_its_default_is_off() {
        let fakes = Fakes::default();
        let user = person(&fakes, News, targets(Some(true), None, &[1]));

        let outcome = send(&fakes, user, News).await.unwrap();

        assert_eq!(outcome, sent(1, vec![], 0, 0));
        assert_eq!(fakes.push.sends().len(), 1);
    }

    #[tokio::test]
    async fn a_person_with_no_token_is_sent_nothing() {
        let fakes = Fakes::default();
        let user = person(&fakes, Goals, targets(Some(true), None, &[]));

        let outcome = send(&fakes, user, Goals).await.unwrap();

        assert_eq!(outcome, SendOutcome::NoToken);
        assert!(fakes.push.sends().is_empty());
    }

    #[tokio::test]
    async fn a_kind_turned_off_is_said_before_a_missing_token() {
        let fakes = Fakes::default();
        let user = person(&fakes, Goals, targets(Some(false), None, &[]));

        let outcome = send(&fakes, user, Goals).await.unwrap();

        assert_eq!(outcome, SendOutcome::KindOff);
    }

    #[tokio::test]
    async fn each_token_gets_one_message_in_the_persons_language_in_one_send() {
        let fakes = Fakes::default();
        let user = person(&fakes, Goals, targets(None, Some(Language::En), &[1, 2]));

        let outcome = send(&fakes, user, Goals).await.unwrap();

        assert_eq!(outcome, sent(2, vec![], 0, 0));
        assert_eq!(fakes.push.sends(), one_send(&[1, 2], &texts().en));
    }

    #[tokio::test]
    async fn a_person_who_chose_spanish_or_no_language_reads_spanish() {
        for language in [Some(Language::Es), None] {
            let fakes = Fakes::default();
            let user = person(&fakes, Goals, targets(None, language, &[1]));

            send(&fakes, user, Goals).await.unwrap();

            assert_eq!(
                fakes.push.sends(),
                one_send(&[1], &texts().es),
                "{language:?}"
            );
        }
    }

    #[tokio::test]
    async fn the_unregistered_tokens_are_forgotten_in_one_call_and_each_refusal_counted() {
        let fakes = Fakes::default();
        let user = person(&fakes, Goals, targets(None, None, &[1, 2, 3, 4, 5]));
        fakes.push.answer(token(2), Delivery::Unregistered);
        let too_big = PushRefusal::MessageTooBig;
        fakes.push.answer(token(3), Delivery::Refused(too_big));
        fakes.push.answer(token(4), Delivery::Unregistered);
        fakes
            .push
            .answer(token(5), Delivery::Refused(PushRefusal::Other));

        let outcome = send(&fakes, user, Goals).await.unwrap();

        let refused = vec![too_big, PushRefusal::Other];
        assert_eq!(outcome, sent(1, refused, 2, 0));
        assert_eq!(fakes.device_tokens.forgotten(), [[token(2), token(4)]]);
    }

    #[tokio::test]
    async fn nothing_is_forgotten_while_the_service_knows_every_token() {
        let fakes = Fakes::default();
        let user = person(&fakes, Goals, targets(None, None, &[1, 2]));
        let refusal = Delivery::Refused(PushRefusal::MessageRateExceeded);
        fakes.push.answer(token(2), refusal);

        let outcome = send(&fakes, user, Goals).await.unwrap();

        let refused = vec![PushRefusal::MessageRateExceeded];
        assert_eq!(outcome, sent(1, refused, 0, 0));
        assert!(fakes.device_tokens.forgotten().is_empty());
    }

    #[tokio::test]
    async fn a_deletion_that_fails_is_counted_as_left_and_the_send_stands() {
        let fakes = Fakes::default();
        let user = person(&fakes, Goals, targets(None, None, &[1, 2, 3]));
        fakes.push.answer(token(1), Delivery::Unregistered);
        fakes.push.answer(token(3), Delivery::Unregistered);
        fakes.device_tokens.forget_tokens_outage.set(true);

        let outcome = send(&fakes, user, Goals).await.unwrap();

        assert_eq!(outcome, sent(1, vec![], 2, 2));
    }

    #[tokio::test]
    async fn the_service_failing_is_push_unavailable_and_forgets_nothing() {
        let fakes = Fakes::default();
        let user = person(&fakes, Goals, targets(None, None, &[1]));
        fakes.push.outage.set(true);

        let error = send(&fakes, user, Goals).await.unwrap_err();

        assert_eq!(error.code(), SettingsError::PUSH_UNAVAILABLE);
        assert!(fakes.device_tokens.forgotten().is_empty());
    }

    #[tokio::test]
    async fn the_targets_failing_is_unavailable_and_sends_nothing() {
        let fakes = Fakes::default();
        let user = person(&fakes, Goals, targets(None, None, &[1]));
        fakes.device_tokens.outage.set(true);

        let error = send(&fakes, user, Goals).await.unwrap_err();

        assert_eq!(error.code(), SettingsError::UNAVAILABLE);
        assert!(fakes.push.sends().is_empty());
    }

    /// A service that answers every send with the same deliveries, whatever their number.
    struct Miscounting(Vec<Delivery>);

    #[async_trait]
    impl PushSender for Miscounting {
        async fn send(&self, _: &[PushMessage]) -> Result<Vec<Delivery>, SettingsError> {
            Ok(self.0.clone())
        }
    }

    #[tokio::test]
    async fn deliveries_that_do_not_match_the_messages_are_push_unavailable() {
        let unregistered = Delivery::Unregistered;
        for answer in [vec![unregistered], vec![unregistered; 3]] {
            let fakes = Fakes::default();
            let user = person(&fakes, Goals, targets(None, None, &[1, 2]));
            let use_case = SendNotification {
                sender: Arc::new(Miscounting(answer.clone())),
                ..fakes.send_notification()
            };
            let input = SendNotificationInput {
                user,
                kind: Goals,
                texts: texts(),
            };

            let error = use_case.execute(input).await.unwrap_err();

            assert_eq!(error.code(), SettingsError::PUSH_UNAVAILABLE, "{answer:?}");
            assert!(fakes.device_tokens.forgotten().is_empty(), "{answer:?}");
        }
    }
}
