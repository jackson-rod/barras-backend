//! The limit on reading one's subscription against a real Valkey, in a container of each test's own
//! (BAR-54 plan, task 6).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // an integration test: a step that fails must fail the test

use std::time::Duration;

use barras_adapter_redis::{Valkey, ValkeySyncLimit, ValkeyUrl};
use barras_billing::ports::SyncLimit;
use barras_kernel::{AppError, UserId};
use barras_testkit::{ValkeyContainer, closed_port};

const HOUR: Duration = Duration::from_secs(60 * 60);
const MINUTE: Duration = Duration::from_secs(60);

fn limits(url: &str) -> ValkeySyncLimit {
    let valkey = Valkey::new(&ValkeyUrl::parse(url).unwrap()).unwrap();
    ValkeySyncLimit::new(&valkey).unwrap()
}

#[tokio::test]
async fn a_person_may_have_twenty_readings_an_hour_and_spends_no_one_else_s() {
    let container = ValkeyContainer::start().await;
    let limits = limits(container.url());
    let (user, other) = (UserId::generate(), UserId::generate());

    // Twice the limit, so that one window refuses though the hour turns in between.
    let mut refusals = Vec::new();
    for _ in 0..41 {
        refusals.extend(limits.sync(user).await.err());
    }

    assert!((1..=21).contains(&refusals.len()), "{}", refusals.len());
    for refused in refusals {
        assert_eq!(refused.code(), "RATE_LIMITED");
        let wait = refused.retry_after().unwrap();
        assert!(!wait.is_zero() && wait <= HOUR, "{wait:?}");
    }
    limits.sync(other).await.unwrap();
    let keys = container.cli(&["KEYS", &format!("barras:rl:sync_user:{other}:*")]);
    assert_eq!(keys.lines().count(), 1, "{keys}");
}

// Notices ask RevenueCat too, with no limit of ours: its 480 a minute must not go to `sync` alone.
#[tokio::test]
async fn everybody_together_may_have_240_readings_a_minute() {
    let container = ValkeyContainer::start().await;
    let limits = limits(container.url());

    // Each person well under their own limit, and twice everybody's, so that one window refuses
    // though the minute turns in between.
    let mut refusals = Vec::new();
    for _ in 0..49 {
        let user = UserId::generate();
        for _ in 0..10 {
            refusals.extend(limits.sync(user).await.err());
        }
    }

    assert!((10..=250).contains(&refusals.len()), "{}", refusals.len());
    for refused in refusals {
        assert_eq!(refused.code(), "RATE_LIMITED");
        let wait = refused.retry_after().unwrap();
        assert!(!wait.is_zero() && wait <= MINUTE, "{wait:?}");
    }
}

#[tokio::test]
async fn it_answers_unavailable_while_valkey_cannot_be_reached() {
    let limits = limits(&format!("redis://127.0.0.1:{}", closed_port()));
    let error = limits.sync(UserId::generate()).await.unwrap_err();
    assert_eq!(error.code(), "BILLING_UNAVAILABLE");
}
