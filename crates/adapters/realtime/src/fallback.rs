//! The limit on upgrades while the shared limiter cannot be asked, as when Valkey is down (the
//! security audit of the gateway): the spec's count per address and window, kept on this node
//! alone.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

use crate::ports::ConnectDecision;

/// How many upgrades an address may make in a window, and the window: the shared limit's (spec
/// §6.1).
pub(crate) const FALLBACK_LIMIT: u32 = 30;
pub(crate) const FALLBACK_WINDOW: Duration = Duration::from_secs(60);

/// How many addresses a window keeps at most: a few hundred kilobytes.
pub(crate) const FALLBACK_PEERS: usize = 10_000;

/// Counts each address's upgrades in fixed windows, as the shared limiter does, an IPv6 address
/// by its /64. A window keeps at most so many addresses: a new one past that is refused until the
/// next window, so that a flood of addresses never grows the map.
pub(crate) struct FallbackLimit {
    limit: u32,
    window: Duration,
    peers: usize,
    state: Mutex<Window>,
}

struct Window {
    started: Instant,
    counts: HashMap<IpAddr, u32>,
}

impl FallbackLimit {
    pub(crate) fn new(limit: u32, window: Duration, peers: usize, now: Instant) -> Self {
        Self {
            limit,
            window,
            peers,
            state: Mutex::new(Window {
                started: now,
                counts: HashMap::new(),
            }),
        }
    }

    /// Counts an upgrade of `peer` at `now`, and answers whether it is within the limit.
    pub(crate) fn check(&self, peer: IpAddr, now: Instant) -> ConnectDecision {
        // A map of counts is whole enough after any panic.
        let mut window = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if now >= window.started + self.window {
            window.started = now;
            window.counts.clear();
        }
        let retry_after = (window.started + self.window).saturating_duration_since(now);
        let known = window.counts.len();
        match window.counts.get_mut(&key_of(peer)) {
            Some(count) if *count >= self.limit => ConnectDecision::Limited { retry_after },
            Some(count) => {
                *count += 1;
                ConnectDecision::Allowed
            }
            None if known >= self.peers => ConnectDecision::Limited { retry_after },
            None => {
                window.counts.insert(key_of(peer), 1);
                ConnectDecision::Allowed
            }
        }
    }
}

/// What `peer` is counted by: an IPv4 address whole, an IPv6 one by its /64, as the shared
/// limiter's key does.
fn key_of(peer: IpAddr) -> IpAddr {
    match peer.to_canonical() {
        IpAddr::V4(address) => IpAddr::V4(address),
        IpAddr::V6(address) => {
            let [a, b, c, d, ..] = address.segments();
            IpAddr::V6(Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;
    use std::time::Duration;

    use tokio::time::Instant;

    use super::*;
    use crate::ports::ConnectDecision;

    const MINUTE: Duration = Duration::from_secs(60);

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn an_address_may_open_its_count_in_a_window_and_is_told_when_the_window_ends() {
        let start = Instant::now();
        let limit = FallbackLimit::new(3, MINUTE, 100, start);

        for _ in 0..3 {
            assert_eq!(
                limit.check(ip("203.0.113.7"), start),
                ConnectDecision::Allowed
            );
        }
        let later = start + Duration::from_secs(20);

        assert_eq!(
            limit.check(ip("203.0.113.7"), later),
            ConnectDecision::Limited {
                retry_after: Duration::from_secs(40)
            }
        );
        assert_eq!(
            limit.check(ip("203.0.113.8"), later),
            ConnectDecision::Allowed
        );
        assert_eq!(
            limit.check(ip("203.0.113.7"), start + MINUTE),
            ConnectDecision::Allowed
        );
    }

    #[test]
    fn the_addresses_of_one_ipv6_block_share_a_count_and_an_ipv4_one_is_itself() {
        let start = Instant::now();
        let limit = FallbackLimit::new(2, MINUTE, 100, start);

        assert_eq!(
            limit.check(ip("2001:db8:1:2::1"), start),
            ConnectDecision::Allowed
        );
        assert_eq!(
            limit.check(ip("2001:db8:1:2::2"), start),
            ConnectDecision::Allowed
        );
        assert!(matches!(
            limit.check(ip("2001:db8:1:2:ffff::3"), start),
            ConnectDecision::Limited { .. }
        ));
        assert_eq!(
            limit.check(ip("::ffff:203.0.113.7"), start),
            ConnectDecision::Allowed
        );
        assert_eq!(
            limit.check(ip("203.0.113.7"), start),
            ConnectDecision::Allowed
        );
        assert!(matches!(
            limit.check(ip("203.0.113.7"), start),
            ConnectDecision::Limited { .. }
        ));
    }

    #[test]
    fn past_the_addresses_it_keeps_a_window_refuses_a_new_one_and_counts_the_known() {
        let start = Instant::now();
        let limit = FallbackLimit::new(5, MINUTE, 2, start);
        limit.check(ip("203.0.113.1"), start);
        limit.check(ip("203.0.113.2"), start);

        assert!(matches!(
            limit.check(ip("203.0.113.3"), start),
            ConnectDecision::Limited { .. }
        ));
        assert_eq!(
            limit.check(ip("203.0.113.1"), start),
            ConnectDecision::Allowed
        );
        assert_eq!(
            limit.check(ip("203.0.113.3"), start + MINUTE),
            ConnectDecision::Allowed
        );
    }
}
