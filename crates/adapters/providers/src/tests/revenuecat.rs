//! The contract tests of RevenueCat (BAR-54 plan, task 4): the provider against recorded sources,
//! each answering from a recording in `tests/fixtures/revenuecat/`. Every recording was written by
//! hand from RevenueCat's document, until the owner's accounts allow a capture; each names the key,
//! and the customer in its path. A recorded source needs no Docker, so these run in `just test`.

use std::error::Error as _;
use std::time::{Duration, Instant};

use barras_billing::domain::customer::CustomerId;
use barras_billing::domain::errors::BillingError;
use barras_billing::domain::external_text::SubscriptionId;
use barras_billing::domain::management_link::ManagementLink;
use barras_billing::domain::reading::CustomerAnswer;
use barras_billing::domain::subscription::{
    PurchaseEnvironment, Store, Subscription, SubscriptionState,
};
use barras_billing::ports::{CustomerRemover, Removal, SubscriptionSource};
use barras_testkit::{RecordedSource, closed_port};
use prometheus::Registry;
use time::macros::datetime;

use super::attempts;
use crate::{
    BuildError, ClientSettings, ProviderError, ProviderMetrics, RevenueCat, RevenueCatProject,
    SourceUrl, UserAgent,
};

const KEY: &str = "sk_test_key";
const WITHIN: Duration = Duration::from_secs(5);

/// The customer of every recording.
fn ana() -> CustomerId {
    CustomerId::parse("f2f2f2f2-f2f2-42f2-b2f2-f2f2f2f2f2f2").unwrap()
}

/// The source answering the recording `name` of RevenueCat's fixtures.
async fn recorded(name: &str) -> RecordedSource {
    RecordedSource::start(format!(
        "{}/tests/fixtures/revenuecat/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .await
}

fn built(url: &str, key: &str, registry: &Registry) -> Result<RevenueCat, BuildError> {
    RevenueCat::new(
        &SourceUrl::parse(url).unwrap(),
        &RevenueCatProject::parse("proj_test").unwrap(),
        key.to_owned(),
        &UserAgent::new("barras-api", "1.2.3").unwrap(),
        ClientSettings::default(),
        &ProviderMetrics::register(registry).unwrap(),
    )
}

fn revenuecat(source: &RecordedSource, registry: &Registry) -> RevenueCat {
    built(source.url().as_str(), KEY, registry).unwrap()
}

/// What the provider answers to the recording `name`.
async fn answer_to(name: &str) -> Result<CustomerAnswer, BillingError> {
    let source = recorded(name).await;
    revenuecat(&source, &Registry::new())
        .read(ana(), WITHIN)
        .await
}

/// The code of the template's error behind an `Unavailable`, which nowhere names the customer.
fn provider_code(error: &BillingError) -> &'static str {
    let id = ana().expose().to_string();
    let mut told = format!("{error:?} {error}");
    let mut source = error.source();
    while let Some(cause) = source {
        told.push_str(&cause.to_string());
        source = cause.source();
    }
    assert!(!told.contains(&id) && !told.contains(KEY), "{told}");
    error
        .source()
        .and_then(|source| source.downcast_ref::<ProviderError>())
        .map(ProviderError::code)
        .unwrap()
}

fn link(url: &str) -> Option<ManagementLink> {
    Some(ManagementLink::parse(url).unwrap())
}

#[tokio::test]
async fn a_customer_s_subscriptions_are_read_whole() {
    let source = recorded("known").await;
    let registry = Registry::new();

    let answer = revenuecat(&source, &registry).read(ana(), WITHIN).await;

    let monthly = Subscription {
        id: SubscriptionId::parse("sub_month").unwrap(),
        gives_access: true,
        ends_at: Some(datetime!(2027-01-31 00:00 UTC)),
        renews: true,
        state: SubscriptionState::Active,
        store: Store::AppStore,
        environment: PurchaseEnvironment::Production,
        management_link: link("https://apps.apple.com/account/subscriptions"),
    };
    let android = Subscription {
        id: SubscriptionId::parse("sub_android").unwrap(),
        renews: false,
        state: SubscriptionState::InGracePeriod,
        store: Store::PlayStore,
        environment: PurchaseEnvironment::Test,
        management_link: link("https://play.google.com/store/account/subscriptions"),
        ..monthly.clone()
    };
    let gift = Subscription {
        id: SubscriptionId::parse("sub_gift").unwrap(),
        ends_at: None,
        renews: false,
        store: Store::Promotional,
        management_link: None,
        ..monthly.clone()
    };
    assert_eq!(
        answer.unwrap(),
        CustomerAnswer::Known(vec![monthly, android, gift])
    );
    assert_eq!(attempts(&registry, "revenuecat"), ["succeeded 1"]);
}

#[tokio::test]
async fn words_barras_does_not_know_are_no_failure_and_give_nothing_away() {
    let CustomerAnswer::Known(read) = answer_to("unheard_of").await.unwrap() else {
        panic!("the customer is known");
    };

    assert_eq!(read[0].state, SubscriptionState::Unknown);
    assert_eq!(read[0].store, Store::Unknown);
    assert_eq!(read[0].environment, PurchaseEnvironment::Test);
    assert!(!read[0].renews);
    assert_eq!(read[0].management_link, None);
}

// The recording's `next_page` names another place: the second request goes by the last id.
#[tokio::test]
async fn the_next_page_is_asked_for_by_the_last_id_and_not_by_the_address_given() {
    let CustomerAnswer::Known(read) = answer_to("two_pages").await.unwrap() else {
        panic!("the customer is known");
    };

    let ids: Vec<_> = read.iter().map(|one| one.id.as_str()).collect();
    assert_eq!(ids, ["sub_a", "sub_b", "sub_c"]);
}

#[tokio::test]
async fn a_customer_with_nothing_is_not_one_it_does_not_know() {
    let nothing = answer_to("nothing").await.unwrap();
    let unknown = answer_to("unknown").await.unwrap();

    assert_eq!(nothing, CustomerAnswer::Known(vec![]));
    assert_eq!(unknown, CustomerAnswer::Unknown);
}

// RevenueCat's document leaves `next_page` out of the last page.
#[tokio::test]
async fn a_page_that_says_nothing_of_another_or_says_there_is_none_is_the_last() {
    for (name, whole) in [("no_word_of_more", 1), ("a_hundred_and_no_more", 100)] {
        let CustomerAnswer::Known(read) = answer_to(name).await.unwrap() else {
            panic!("the customer is known");
        };

        assert_eq!(read.len(), whole, "{name}");
    }
}

#[tokio::test]
async fn only_what_the_customer_bought_is_theirs() {
    let CustomerAnswer::Known(read) = answer_to("of_others").await.unwrap() else {
        panic!("the customer is known");
    };

    let ids: Vec<_> = read.iter().map(|one| one.id.as_str()).collect();
    assert_eq!(ids, ["sub_mine"]);
}

#[tokio::test]
async fn an_answer_that_is_not_whole_is_an_error_and_never_a_shorter_list() {
    for (name, code) in [
        ("another_404", "PROVIDER_REJECTED"),
        ("vanished", "PROVIDER_UNEXPECTED_RESPONSE"),
        ("repeated_page", "PROVIDER_UNEXPECTED_RESPONSE"),
        ("empty_page_with_more", "PROVIDER_UNEXPECTED_RESPONSE"),
        ("eleven_pages", "PROVIDER_UNEXPECTED_RESPONSE"),
        ("second_page_fails", "PROVIDER_REJECTED"),
        ("no_end", "PROVIDER_UNEXPECTED_RESPONSE"),
        ("no_access_said", "PROVIDER_UNEXPECTED_RESPONSE"),
        (
            "a_hundred_and_no_word_of_more",
            "PROVIDER_UNEXPECTED_RESPONSE",
        ),
        ("no_ownership", "PROVIDER_UNEXPECTED_RESPONSE"),
        ("null_ownership", "PROVIDER_UNEXPECTED_RESPONSE"),
        ("end_out_of_range", "PROVIDER_UNEXPECTED_RESPONSE"),
        ("broken", "PROVIDER_UNEXPECTED_RESPONSE"),
        ("limited", "PROVIDER_RATE_LIMITED"),
        ("refused", "PROVIDER_REJECTED"),
    ] {
        let error = answer_to(name).await.unwrap_err();

        assert_eq!(provider_code(&error), code, "{name}");
    }
}

#[test]
fn a_project_is_one_segment_of_a_path_and_the_api_a_url_a_provider_takes() {
    let longest = "p".repeat(64);
    for taken in ["proj1ab2c3d4", "a_b-C", longest.as_str()] {
        assert!(RevenueCatProject::parse(taken).is_some(), "{taken}");
    }
    let too_long = "p".repeat(65);
    for refused in ["", "a/b", "..", "a b", "ñ", "a?b", too_long.as_str()] {
        assert_eq!(RevenueCatProject::parse(refused), None, "{refused}");
    }
    assert!(built(RevenueCat::API, KEY, &Registry::new()).is_ok());
}

#[tokio::test]
async fn a_failure_that_passes_is_asked_again() {
    let source = recorded("down_then_nothing").await;
    let registry = Registry::new();

    let answer = revenuecat(&source, &registry).read(ana(), WITHIN).await;

    assert_eq!(answer.unwrap(), CustomerAnswer::Known(vec![]));
    let counted = attempts(&registry, "revenuecat");
    assert_eq!(counted, ["succeeded 1", "unavailable 1"]);
}

#[tokio::test]
async fn a_slow_answer_ends_when_the_caller_s_time_does_and_counts() {
    let within = Duration::from_millis(200);
    let source = recorded("slow").await;
    let registry = Registry::new();
    let started = Instant::now();

    let answer = revenuecat(&source, &registry).read(ana(), within).await;

    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(provider_code(&answer.unwrap_err()), "PROVIDER_TIMEOUT");
    assert_eq!(attempts(&registry, "revenuecat"), ["timeout 1"]);
}

#[tokio::test]
async fn a_paced_one_spaces_its_requests_and_the_wait_counts_in_the_caller_s_time() {
    let source = recorded("three_customers_paced").await;
    let between = Duration::from_millis(300);
    let paced = revenuecat(&source, &Registry::new()).paced(between);
    let started = Instant::now();

    for _ in 0..3 {
        paced.read(ana(), WITHIN).await.unwrap();
    }
    assert!(started.elapsed() >= between * 2);

    // The source has no fourth answer, so a request sent would fail the test.
    let hurried = paced.read(ana(), Duration::from_millis(50)).await;
    assert_eq!(provider_code(&hurried.unwrap_err()), "PROVIDER_TIMEOUT");
}

#[tokio::test]
async fn a_deletion_is_only_taken_and_done_once_it_does_not_know_the_customer() {
    for (name, said) in [
        ("removed", Removal::Asked),
        ("removal_down_then_done", Removal::Asked),
        ("removed_already", Removal::Gone),
    ] {
        let source = recorded(name).await;

        let removed = revenuecat(&source, &Registry::new())
            .remove(ana(), WITHIN)
            .await;

        assert_eq!(removed.unwrap(), said, "{name}");
    }
}

#[tokio::test]
async fn a_deletion_nobody_took_is_an_error() {
    for (name, within, code) in [
        ("removal_another_404", WITHIN, "PROVIDER_REJECTED"),
        (
            "removal_slow",
            Duration::from_millis(200),
            "PROVIDER_TIMEOUT",
        ),
    ] {
        let source = recorded(name).await;

        let error = revenuecat(&source, &Registry::new())
            .remove(ana(), within)
            .await
            .unwrap_err();

        assert_eq!(provider_code(&error), code, "{name}");
    }
}

#[tokio::test]
async fn an_outage_is_unavailable() {
    let url = format!("http://127.0.0.1:{}", closed_port());
    let down = built(&url, KEY, &Registry::new()).unwrap();

    let error = down.read(ana(), WITHIN).await.unwrap_err();

    assert_eq!(provider_code(&error), "PROVIDER_UNAVAILABLE");
}

#[test]
fn it_shows_its_host_alone_and_refuses_a_key_that_is_no_token() {
    let registry = Registry::new();
    let shown = built("https://api.revenuecat.com", KEY, &registry).unwrap();
    let refused = built("https://api.revenuecat.com", "sk test", &Registry::new()).unwrap_err();

    assert_eq!(
        format!("{shown:?}"),
        r#"RevenueCat { host: "api.revenuecat.com", .. }"#
    );
    assert_eq!(shown.attribution().source, "RevenueCat");
    assert!(matches!(
        refused,
        BuildError::AccessToken {
            provider: "revenuecat",
            ..
        }
    ));
}
