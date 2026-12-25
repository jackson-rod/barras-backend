//! The limit on reading receipts against a real Valkey, in a container of each test's own (BAR-49
//! plan R5).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // an integration test: a step that fails must fail the test

use std::time::Duration;

use barras_adapter_redis::{Valkey, ValkeyReadingLimits, ValkeyUrl};
use barras_capital::ports::ReadingLimits;
use barras_kernel::{AppError, UserId};
use barras_testkit::{ValkeyContainer, closed_port};

const HOUR: Duration = Duration::from_secs(60 * 60);

fn limits(url: &str) -> ValkeyReadingLimits {
    let valkey = Valkey::new(&ValkeyUrl::parse(url).unwrap()).unwrap();
    ValkeyReadingLimits::new(&valkey).unwrap()
}

#[tokio::test]
async fn a_person_may_have_sixty_receipts_read_an_hour_and_spends_no_one_else_s() {
    let container = ValkeyContainer::start().await;
    let limits = limits(container.url());
    let (user, other) = (UserId::generate(), UserId::generate());

    // Twice the limit, so that one window refuses though the hour turns in between.
    let mut refusals = Vec::new();
    for _ in 0..121 {
        refusals.extend(limits.receipt(user).await.err());
    }

    assert!((1..=61).contains(&refusals.len()), "{}", refusals.len());
    for refused in refusals {
        assert_eq!(refused.code(), "RATE_LIMITED");
        let wait = refused.retry_after().unwrap();
        assert!(!wait.is_zero() && wait <= HOUR, "{wait:?}");
    }
    limits.receipt(other).await.unwrap();
    let keys = container.cli(&["KEYS", &format!("barras:rl:receipt_user:{other}:*")]);
    assert_eq!(keys.lines().count(), 1, "{keys}");
}

#[tokio::test]
async fn it_answers_unavailable_while_valkey_cannot_be_reached() {
    let limits = limits(&format!("redis://127.0.0.1:{}", closed_port()));
    let error = limits.receipt(UserId::generate()).await.unwrap_err();
    assert_eq!(error.code(), "CAPITAL_UNAVAILABLE");
}
