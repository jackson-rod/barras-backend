//! The rate limiter against a real Valkey, in a container of each test's own, with the caller's
//! time, so that every window and every wait is exact: the requests a window allows, the wait
//! until the next one, a count per scope and key, and a window's key expiring with it.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::num::NonZeroU32;
use std::time::Duration;

use barras_adapter_redis::{Limit, RateDecision, RateLimiter, Valkey, ValkeyUrl};
use barras_testkit::ValkeyContainer;
use time::OffsetDateTime;

/// The start of a minute: a window of 60 seconds begins here.
const MINUTE_MS: i64 = 1_795_887_420_000;

fn client(container: &ValkeyContainer) -> Valkey {
    Valkey::new(&ValkeyUrl::parse(container.url()).unwrap()).unwrap()
}

fn limit(requests: u32, seconds: u32) -> Limit {
    Limit {
        requests: NonZeroU32::new(requests).unwrap(),
        seconds: NonZeroU32::new(seconds).unwrap(),
    }
}

fn at(ms: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).unwrap()
}

async fn decisions(limiter: &RateLimiter, key: &str, ms: i64, count: usize) -> Vec<RateDecision> {
    let mut decisions = Vec::new();
    for _ in 0..count {
        decisions.push(limiter.check(key, at(ms)).await.unwrap());
    }
    decisions
}

#[tokio::test]
async fn a_window_allows_its_requests_and_limits_the_next_until_it_ends() {
    let container = ValkeyContainer::start().await;
    let limiter = client(&container).rate_limiter("connect", limit(3, 60));

    let first = decisions(&limiter, "203.0.113.7", MINUTE_MS + 10_000, 4).await;
    let later = limiter
        .check("203.0.113.7", at(MINUTE_MS + 59_999))
        .await
        .unwrap();
    let next_window = limiter
        .check("203.0.113.7", at(MINUTE_MS + 60_000))
        .await
        .unwrap();

    assert_eq!(
        first,
        [
            RateDecision::Allowed,
            RateDecision::Allowed,
            RateDecision::Allowed,
            RateDecision::Limited {
                retry_after: Duration::from_secs(50)
            },
        ]
    );
    assert_eq!(
        later,
        RateDecision::Limited {
            retry_after: Duration::from_millis(1)
        }
    );
    assert_eq!(next_window, RateDecision::Allowed);
}

#[tokio::test]
async fn each_scope_and_key_counts_on_its_own() {
    let container = ValkeyContainer::start().await;
    let valkey = client(&container);
    let connect = valkey.rate_limiter("connect", limit(1, 60));
    let sign_in = valkey.rate_limiter("sign-in", limit(1, 60));

    let now = MINUTE_MS + 1;
    let one = decisions(&connect, "203.0.113.7", now, 1).await;
    let other_key = decisions(&connect, "2001:db8::7", now, 1).await;
    let other_scope = decisions(&sign_in, "203.0.113.7", now, 1).await;
    let again = decisions(&connect, "203.0.113.7", now, 1).await;

    assert_eq!(one, [RateDecision::Allowed]);
    assert_eq!(other_key, [RateDecision::Allowed]);
    assert_eq!(other_scope, [RateDecision::Allowed]);
    assert!(matches!(again[..], [RateDecision::Limited { .. }]));
}

#[tokio::test]
async fn a_window_s_count_lives_in_a_key_that_expires_with_the_window() {
    let container = ValkeyContainer::start().await;
    let limiter = client(&container).rate_limiter("connect", limit(5, 60));

    decisions(&limiter, "203.0.113.7", MINUTE_MS + 30_000, 2).await;

    let key = format!("barras:rl:connect:203.0.113.7:{}", MINUTE_MS / 60_000);
    assert_eq!(container.cli(&["GET", &key]), "2");
    let ttl: i64 = container.cli(&["PTTL", &key]).parse().unwrap();
    assert!(ttl > 55_000 && ttl <= 60_000, "{ttl}");
}

#[tokio::test]
async fn a_time_before_the_epoch_falls_in_its_own_window() {
    let container = ValkeyContainer::start().await;
    let limiter = client(&container).rate_limiter("connect", limit(1, 60));

    let decisions = decisions(&limiter, "203.0.113.7", -1, 2).await;

    assert_eq!(
        decisions,
        [
            RateDecision::Allowed,
            RateDecision::Limited {
                retry_after: Duration::from_millis(1)
            }
        ]
    );
    assert_eq!(
        container.cli(&["GET", "barras:rl:connect:203.0.113.7:-1"]),
        "2"
    );
}
