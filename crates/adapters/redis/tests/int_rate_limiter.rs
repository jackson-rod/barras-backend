//! The rate limiter against a real Valkey, in a container of each test's own, on Valkey's clock:
//! the requests a window allows, the wait until the next one, a count per scope and per key, an
//! IPv6 network counted by its /64, and a window's key expiring one window after its first
//! request. Each test starts right after a window begins, so that its requests share one window.
#![allow(clippy::unwrap_used, clippy::expect_used)] // an integration test: a step that fails must fail the test

use std::net::IpAddr;
use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use barras_adapter_redis::{
    InvalidScope, Limit, RateDecision, RateKey, RateLimiter, Valkey, ValkeyUrl,
};
use barras_testkit::ValkeyContainer;

/// The length of every test's window: short, so that a test waits little for one to begin.
const WINDOW_SECONDS: u32 = 2;
const WINDOW_MS: u64 = 2000;

fn client(container: &ValkeyContainer) -> Valkey {
    Valkey::new(&ValkeyUrl::parse(container.url()).unwrap()).unwrap()
}

fn limit(requests: u32) -> Limit {
    Limit {
        requests: NonZeroU32::new(requests).unwrap(),
        seconds: NonZeroU32::new(WINDOW_SECONDS).unwrap(),
    }
}

fn peer(address: &str) -> RateKey {
    RateKey::peer(address.parse::<IpAddr>().unwrap())
}

/// Valkey's clock, in milliseconds since the Unix epoch.
async fn valkey_now_ms(container: &ValkeyContainer) -> u64 {
    let mut connection = redis::Client::open(container.url())
        .unwrap()
        .get_multiplexed_async_connection()
        .await
        .unwrap();
    let (seconds, micros): (u64, u64) = redis::cmd("TIME")
        .query_async(&mut connection)
        .await
        .unwrap();
    seconds * 1000 + micros / 1000
}

/// Waits until a window of Valkey's clock has just begun.
async fn start_of_a_window(container: &ValkeyContainer) {
    let now = valkey_now_ms(container).await;
    let left = WINDOW_MS - now % WINDOW_MS;
    tokio::time::sleep(Duration::from_millis(left + 20)).await;
}

async fn decisions(limiter: &RateLimiter, key: &RateKey, count: usize) -> Vec<RateDecision> {
    let mut decisions = Vec::new();
    for _ in 0..count {
        decisions.push(limiter.check(key).await.unwrap());
    }
    decisions
}

#[tokio::test]
async fn a_window_allows_its_requests_and_limits_the_next_until_it_ends() {
    let container = ValkeyContainer::start().await;
    let limiter = client(&container)
        .rate_limiter("connect", limit(3))
        .unwrap();
    let key = peer("203.0.113.7");
    start_of_a_window(&container).await;

    let first = decisions(&limiter, &key, 3).await;
    let asked_at = Instant::now();
    let fourth = limiter.check(&key).await.unwrap();

    // What is left of the window by Valkey's clock just after, however long a busy machine took
    // over the checks: what was left when the limiter answered is no less, and no more than that
    // and the time since it was asked.
    let now = valkey_now_ms(&container).await;
    let since = asked_at.elapsed() + Duration::from_millis(1);
    assert_eq!(first, [RateDecision::Allowed; 3]);
    let RateDecision::Limited { retry_after } = fourth else {
        panic!("{fourth:?}");
    };
    let left_now = Duration::from_millis(WINDOW_MS - now % WINDOW_MS);
    assert!(
        retry_after >= left_now && retry_after <= left_now + since,
        "{retry_after:?}, with {left_now:?} left {since:?} after it was asked"
    );
    tokio::time::sleep(retry_after + Duration::from_millis(20)).await;
    assert_eq!(limiter.check(&key).await.unwrap(), RateDecision::Allowed);
}

#[tokio::test]
async fn each_scope_and_key_counts_on_its_own() {
    let container = ValkeyContainer::start().await;
    let valkey = client(&container);
    let connect = valkey.rate_limiter("connect", limit(1)).unwrap();
    let sign_in = valkey.rate_limiter("sign_in", limit(1)).unwrap();
    start_of_a_window(&container).await;

    let one = decisions(&connect, &peer("203.0.113.7"), 1).await;
    let other_key = decisions(&connect, &peer("198.51.100.7"), 1).await;
    let other_scope = decisions(&sign_in, &peer("203.0.113.7"), 1).await;
    let again = decisions(&connect, &peer("203.0.113.7"), 1).await;

    assert_eq!(one, [RateDecision::Allowed]);
    assert_eq!(other_key, [RateDecision::Allowed]);
    assert_eq!(other_scope, [RateDecision::Allowed]);
    assert!(matches!(again[..], [RateDecision::Limited { .. }]));
}

#[tokio::test]
async fn an_ipv6_network_counts_as_one_key_by_its_64_bit_block() {
    let container = ValkeyContainer::start().await;
    let limiter = client(&container)
        .rate_limiter("connect", limit(1))
        .unwrap();
    start_of_a_window(&container).await;

    let first = decisions(&limiter, &peer("2001:db8:1:2::7"), 1).await;
    let same_block = decisions(&limiter, &peer("2001:db8:1:2:ffff::9"), 1).await;
    let next_block = decisions(&limiter, &peer("2001:db8:1:3::7"), 1).await;

    assert_eq!(first, [RateDecision::Allowed]);
    assert!(matches!(same_block[..], [RateDecision::Limited { .. }]));
    assert_eq!(next_block, [RateDecision::Allowed]);
}

#[tokio::test]
async fn a_window_s_count_lives_in_a_key_that_expires_one_window_after_its_first_request() {
    let container = ValkeyContainer::start().await;
    let limiter = client(&container)
        .rate_limiter("connect", limit(5))
        .unwrap();
    start_of_a_window(&container).await;

    decisions(&limiter, &peer("203.0.113.7"), 2).await;

    let window = valkey_now_ms(&container).await / WINDOW_MS;
    let key = format!("barras:rl:connect:203.0.113.7:{window}");
    assert_eq!(container.cli(&["GET", &key]), "2");
    let ttl: u64 = container.cli(&["PTTL", &key]).parse().unwrap();
    assert!(ttl > 0 && ttl <= WINDOW_MS, "{ttl}");
}

#[tokio::test]
async fn a_scope_that_could_meet_another_s_keys_is_refused() {
    let container = ValkeyContainer::start().await;
    let valkey = client(&container);

    for scope in ["", "sign-in", "connect:203.0.113.7", "Connect"] {
        assert_eq!(
            valkey.rate_limiter(scope, limit(1)).err(),
            Some(InvalidScope)
        );
    }
}
