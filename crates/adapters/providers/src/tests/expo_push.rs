//! The contract tests of Expo's push service (BAR-31 plan S6, task 8): the sender against recorded
//! sources, each answering from a recording in `tests/fixtures/expo_push/`. Every recording was
//! written by hand from the service's documentation and the answers of BAR-97's spike, until the
//! owner's accounts allow a capture, but the two of the receipts that say they were captured; each
//! names the body sent and the robot's token. A recorded
//! source needs no Docker, so these run in `just test`.

use std::error::Error as _;
use std::time::Duration;

use barras_kernel::AppError as _;
use barras_settings::domain::delivery::{Delivery, PushRefusal};
use barras_settings::domain::errors::SettingsError;
use barras_settings::domain::notification::Notification;
use barras_settings::domain::push_ticket::{PushTicketId, Receipt};
use barras_settings::domain::push_token::PushToken;
use barras_settings::ports::{PushMessage, PushReceipts, PushSender};
use barras_testkit::{RecordedSource, closed_port};
use prometheus::Registry;

use super::attempts;
use crate::{
    BuildError, ClientSettings, ExpoPushSender, ProviderError, ProviderMetrics, SourceUrl,
    UserAgent,
};

const PATH: &str = "/--/api/v2/push/send";
const ROBOT_TOKEN: &str = "test-robot-token";

/// The source answering the recording `name` of Expo's fixtures.
async fn recorded(name: &str) -> RecordedSource {
    RecordedSource::start(format!(
        "{}/tests/fixtures/expo_push/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .await
}

/// The sender at `url`, with `settings`, its metrics in `registry`.
fn sender_at(url: &str, settings: ClientSettings, registry: &Registry) -> ExpoPushSender {
    ExpoPushSender::new(
        &SourceUrl::parse(url).unwrap(),
        ROBOT_TOKEN.to_owned(),
        &UserAgent::new("barras-ingest", "1.2.3").unwrap(),
        settings,
        &ProviderMetrics::register(registry).unwrap(),
    )
    .unwrap()
}

/// The sender of the service that `source` serves, at the path of the real one.
fn sender_of(source: &RecordedSource, registry: &Registry) -> ExpoPushSender {
    sender_at(
        &format!("{}{PATH}", source.url()),
        ClientSettings::default(),
        registry,
    )
}

/// The messages to the devices `first` to `last` of the recordings, each with the same text.
fn messages(first: usize, last: usize) -> Vec<PushMessage> {
    (first..=last)
        .map(|n| PushMessage {
            token: PushToken::new(&format!("ExponentPushToken[test-device-{n}]")).unwrap(),
            notification: Notification {
                title: "Barras".to_owned(),
                body: "Tu resumen de la semana está listo.".to_owned(),
            },
        })
        .collect()
}

/// The id the recordings give the ticket of the device `n`.
fn ticket(n: usize) -> PushTicketId {
    PushTicketId::new(&format!("0193f6a0-0000-7000-8000-{n:012}")).unwrap()
}

/// The word on a message to the device `n` that the service took.
fn taken(n: usize) -> Delivery {
    Delivery::Taken(Some(ticket(n)))
}

/// The code of the template's error behind a `PushUnavailable`.
fn provider_code(error: &SettingsError) -> &'static str {
    error
        .source()
        .and_then(|source| source.downcast_ref::<ProviderError>())
        .map(ProviderError::code)
        .unwrap()
}

#[tokio::test]
async fn a_message_the_service_takes_is_taken() {
    let source = recorded("taken").await;
    let registry = Registry::new();

    let deliveries = sender_of(&source, &registry)
        .send(&messages(1, 1))
        .await
        .unwrap();

    assert_eq!(deliveries, [taken(1)]);
    assert_eq!(attempts(&registry, "expo_push"), ["succeeded 1"]);
}

#[tokio::test]
async fn a_message_refused_inside_a_200_is_refused_by_its_code() {
    let source = recorded("refused").await;
    let registry = Registry::new();

    let deliveries = sender_of(&source, &registry)
        .send(&messages(1, 5))
        .await
        .unwrap();

    assert_eq!(
        deliveries,
        [
            Delivery::Refused(PushRefusal::MessageTooBig),
            Delivery::Refused(PushRefusal::MessageRateExceeded),
            Delivery::Refused(PushRefusal::MismatchSenderId),
            Delivery::Refused(PushRefusal::InvalidCredentials),
            taken(5),
        ]
    );
}

#[tokio::test]
async fn a_token_the_service_no_longer_knows_is_unregistered() {
    let source = recorded("unregistered").await;
    let registry = Registry::new();

    let deliveries = sender_of(&source, &registry)
        .send(&messages(1, 1))
        .await
        .unwrap();

    assert_eq!(deliveries, [Delivery::Unregistered]);
}

#[tokio::test]
async fn a_code_it_does_not_know_or_none_at_all_is_another_refusal() {
    let source = recorded("unknown_code").await;
    let registry = Registry::new();

    let deliveries = sender_of(&source, &registry)
        .send(&messages(1, 2))
        .await
        .unwrap();

    assert_eq!(
        deliveries,
        [
            Delivery::Refused(PushRefusal::Other),
            Delivery::Refused(PushRefusal::Other),
        ]
    );
}

#[tokio::test]
async fn a_429_is_waited_for_then_the_same_messages_are_sent_again() {
    let source = recorded("rate_limited_then_taken").await;
    let registry = Registry::new();

    let deliveries = sender_of(&source, &registry)
        .send(&messages(1, 1))
        .await
        .unwrap();

    assert_eq!(deliveries, [taken(1)]);
    assert_eq!(
        attempts(&registry, "expo_push"),
        ["rate_limited 1", "succeeded 1"]
    );
}

#[tokio::test]
async fn a_timeout_is_not_tried_again_since_the_service_may_have_taken_the_messages() {
    let source = recorded("slow").await;
    let registry = Registry::new();
    let settings = ClientSettings {
        request_timeout: Duration::from_millis(200),
        ..ClientSettings::default()
    };
    let sender = sender_at(&format!("{}{PATH}", source.url()), settings, &registry);

    let error = sender.send(&messages(1, 1)).await.unwrap_err();

    assert_eq!(error.code(), SettingsError::PUSH_UNAVAILABLE);
    assert_eq!(provider_code(&error), "PROVIDER_TIMEOUT");
    assert_eq!(attempts(&registry, "expo_push"), ["timeout 1"]);
}

#[tokio::test]
async fn results_that_do_not_count_the_messages_sent_are_an_unexpected_answer() {
    let source = recorded("miscounted").await;
    let registry = Registry::new();

    let error = sender_of(&source, &registry)
        .send(&messages(1, 2))
        .await
        .unwrap_err();

    assert_eq!(error.code(), SettingsError::PUSH_UNAVAILABLE);
    assert_eq!(provider_code(&error), "PROVIDER_UNEXPECTED_RESPONSE");
    assert_eq!(attempts(&registry, "expo_push"), ["unexpected_response 1"]);
}

#[tokio::test]
async fn a_hundred_and_one_messages_go_in_two_requests_their_deliveries_in_order() {
    let source = recorded("two_requests").await;
    let registry = Registry::new();

    let deliveries = sender_of(&source, &registry)
        .send(&messages(1, 101))
        .await
        .unwrap();

    let mut expected: Vec<Delivery> = (1..=101).map(taken).collect();
    expected[50] = Delivery::Unregistered;
    expected[100] = Delivery::Refused(PushRefusal::MessageTooBig);
    assert_eq!(deliveries, expected);
    assert_eq!(attempts(&registry, "expo_push"), ["succeeded 2"]);
}

/// The service took the first request, so a failure would invite a retry that sends its messages
/// twice (BAR-31 plan S3). The recording answers two requests alone: a third one sent would fail
/// the test.
#[tokio::test]
async fn a_later_request_that_fails_leaves_its_messages_and_those_after_it_unanswered() {
    let source = recorded("second_request_refused").await;
    let registry = Registry::new();

    let deliveries = sender_of(&source, &registry)
        .send(&messages(1, 201))
        .await
        .unwrap();

    let mut expected: Vec<Delivery> = (1..=100).map(taken).collect();
    expected[50] = Delivery::Unregistered;
    expected.resize(201, Delivery::Refused(PushRefusal::Unanswered));
    assert_eq!(deliveries, expected);
    assert_eq!(
        attempts(&registry, "expo_push"),
        ["rejected 1", "succeeded 1"]
    );
}

#[tokio::test]
async fn an_access_token_that_may_not_send_is_a_refusal_of_ours_and_no_outage() {
    let source = recorded("token_forbidden").await;
    let registry = Registry::new();

    let error = sender_of(&source, &registry)
        .send(&messages(1, 1))
        .await
        .unwrap_err();

    assert_eq!(error.code(), SettingsError::PUSH_REFUSED);
    assert_eq!(attempts(&registry, "expo_push"), ["rejected 1"]);
}

#[tokio::test]
async fn no_message_sends_no_request() {
    let registry = Registry::new();
    let sender = sender_at(
        &format!("http://127.0.0.1:{}{PATH}", closed_port()),
        ClientSettings::default(),
        &registry,
    );

    let deliveries = sender.send(&[]).await.unwrap();

    assert_eq!(deliveries, []);
    assert!(attempts(&registry, "expo_push").is_empty());
}

#[tokio::test]
async fn a_message_taken_without_an_id_that_can_be_read_is_taken_all_the_same() {
    let source = recorded("taken_without_id").await;
    let registry = Registry::new();

    let deliveries = sender_of(&source, &registry)
        .send(&messages(1, 2))
        .await
        .unwrap();

    assert_eq!(deliveries, [Delivery::Taken(None), Delivery::Taken(None)]);
}

#[tokio::test]
async fn each_receipt_ready_is_read_by_its_code_and_one_that_is_missing_is_left_out() {
    let source = recorded("receipts_ready").await;
    let registry = Registry::new();
    let asked: Vec<PushTicketId> = (1..=9).map(ticket).collect();

    let receipts = sender_of(&source, &registry).read(&asked).await.unwrap();

    let read: Vec<Option<Receipt>> = asked.iter().map(|id| receipts.get(id).copied()).collect();
    assert_eq!(
        read,
        [
            Some(Receipt::Delivered),
            Some(Receipt::Unregistered),
            Some(Receipt::Refused(PushRefusal::MessageTooBig)),
            Some(Receipt::Refused(PushRefusal::MessageRateExceeded)),
            Some(Receipt::Refused(PushRefusal::MismatchSenderId)),
            Some(Receipt::Refused(PushRefusal::InvalidCredentials)),
            // Neither a failure without a code nor a status it does not know spoils the others.
            Some(Receipt::Refused(PushRefusal::Other)),
            Some(Receipt::Refused(PushRefusal::Other)),
            None,
        ]
    );
    // Nor is one that was not asked for read.
    assert_eq!(receipts.len(), 8);
    assert_eq!(attempts(&registry, "expo_push"), ["succeeded 1"]);
}

#[tokio::test]
async fn a_receipt_not_ready_is_no_failure() {
    let source = recorded("receipts_not_ready").await;
    let registry = Registry::new();

    let receipts = sender_of(&source, &registry).read(&[ticket(1)]).await;

    assert!(receipts.unwrap().is_empty());
}

#[tokio::test]
async fn an_access_token_refused_reads_no_receipt() {
    let source = recorded("receipts_token_refused").await;
    let registry = Registry::new();

    let error = sender_of(&source, &registry)
        .read(&[ticket(1)])
        .await
        .unwrap_err();

    assert_eq!(error.code(), SettingsError::PUSH_REFUSED);
    assert_eq!(provider_code(&error), "PROVIDER_REJECTED");
    assert_eq!(attempts(&registry, "expo_push"), ["rejected 1"]);
}

#[test]
fn an_access_token_that_is_not_a_bearer_token_is_refused_at_build_quoting_nothing() {
    let registry = Registry::new();

    let refused = ExpoPushSender::new(
        &SourceUrl::parse("https://exp.host/--/api/v2/push/send").unwrap(),
        "two secret words".to_owned(),
        &UserAgent::new("barras-ingest", "1.2.3").unwrap(),
        ClientSettings::default(),
        &ProviderMetrics::register(&registry).unwrap(),
    )
    .unwrap_err();

    assert!(matches!(
        refused,
        BuildError::AccessToken {
            provider: "expo_push",
            ..
        }
    ));
    assert_eq!(
        refused.to_string(),
        "the access token of the provider `expo_push` is not a bearer token"
    );
}

#[test]
fn its_debug_names_the_services_host_alone() {
    let registry = Registry::new();
    let sender = sender_at(
        "https://user:secret@exp.host/--/api/v2/push/send?key=secret",
        ClientSettings::default(),
        &registry,
    );

    let shown = format!("{sender:?}");

    assert_eq!(shown, r#"ExpoPushSender { host: "exp.host", .. }"#);
    assert!(!shown.contains(ROBOT_TOKEN));
}

#[test]
fn its_attribution_names_expos_push_service_and_its_documentation() {
    let registry = Registry::new();
    let sender = sender_at(
        "https://exp.host/--/api/v2/push/send",
        ClientSettings::default(),
        &registry,
    );

    let attribution = sender.attribution();

    assert_eq!(attribution.source, "Expo");
    assert_eq!(
        attribution.link,
        "https://docs.expo.dev/push-notifications/sending-notifications/"
    );
}
