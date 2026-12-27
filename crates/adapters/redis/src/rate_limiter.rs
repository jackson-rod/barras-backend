//! A rate limit over fixed windows, counted in Valkey on Valkey's clock, so that every node
//! counts the same windows (spec §4.2, §7).

use std::net::{IpAddr, Ipv6Addr};
use std::num::NonZeroU32;
use std::time::Duration;

use barras_kernel::UserId;
use redis::Script;
use thiserror::Error;

use crate::ValkeyError;
use crate::client::Commands;
use crate::wire::hex_of;

/// The most bytes a scope may take.
const MOST_SCOPE_BYTES: usize = 32;

/// Counts a request in its window's key, which expires one window after its first request, in
/// one step, and answers how many requests the window has counted, this one included, and how
/// long is left of the window, in milliseconds.
///
/// KEYS[1] the prefix of the windows' keys, `barras:rl:{scope}:{key}`; the script adds the
/// window's number, which only Valkey's clock gives. The adapter talks to one Valkey, never a
/// cluster, where a script may only touch the keys it is given. ARGV[1] the window's length, in
/// milliseconds.
const COUNT: &str = r"
local time = redis.call('TIME')
local now = tonumber(time[1]) * 1000 + math.floor(tonumber(time[2]) / 1000)
local length = tonumber(ARGV[1])
local window = math.floor(now / length)
local key = KEYS[1] .. ':' .. string.format('%d', window)
local count = redis.call('INCR', key)
if count == 1 then redis.call('PEXPIRE', key, length) end
return {count, (window + 1) * length - now}
";

/// At most `requests` in each window of `seconds`, the windows counted from the Unix epoch on
/// Valkey's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    pub requests: NonZeroU32,
    pub seconds: NonZeroU32,
}

impl Limit {
    /// A limit of `requests` in `seconds`. Each is counted from one, so that a limit of zero, a
    /// constant, fails to compile rather than becoming one.
    pub(crate) const fn of(requests: u32, seconds: u32) -> Self {
        Self {
            requests: NonZeroU32::MIN.saturating_add(requests - 1),
            seconds: NonZeroU32::MIN.saturating_add(seconds - 1),
        }
    }
}

/// What a limit counts requests of. It is built from a typed value alone, so that it stays short
/// and two kinds of key cannot meet.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RateKey(String);

impl RateKey {
    /// A peer's address: an IPv4 address whole, an IPv6 one cut to its /64, the block a single
    /// subscriber is given, so that one network cannot dodge the limit by changing its last 64
    /// bits. An IPv4 address written as IPv6 (`::ffff:a.b.c.d`) counts as itself.
    pub fn peer(address: IpAddr) -> Self {
        match address.to_canonical() {
            IpAddr::V4(address) => Self(address.to_string()),
            IpAddr::V6(address) => {
                let [a, b, c, d, ..] = address.segments();
                Self(format!("{}/64", Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0)))
            }
        }
    }

    /// All requests together, for a limit that everybody shares.
    pub(crate) fn everybody() -> Self {
        Self("everybody".to_owned())
    }

    /// A digest, such as an email address's, in lower-case hex: 64 characters and never a `:`,
    /// so that the caller's text never reaches a key (plan, refinement 13).
    pub fn digest(bytes: &[u8; 32]) -> Self {
        Self(hex_of(bytes))
    }

    /// A person, by their id: whatever phone or network they ask from.
    pub fn user(id: UserId) -> Self {
        Self(id.to_string())
    }

    /// The key, as the limiter's keys name it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A scope that is not 1 to 32 lower-case letters and underscores, which could meet another
/// scope's keys through a `:`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a scope is 1 to 32 lower-case letters and underscores")]
pub struct InvalidScope;

/// What the limiter answers a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateDecision {
    /// The request is within its window's limit.
    Allowed,
    /// The request is over its window's limit: its key may try again after `retry_after`, when
    /// the next window begins.
    Limited { retry_after: Duration },
}

/// A limit of one scope, such as the connections one address opens, shared by every node. A
/// window's count lives at `barras:rl:{scope}:{key}:{window}`, and expires one window after its
/// first request. Cloning shares the connection.
#[derive(Clone)]
pub struct RateLimiter {
    commands: Commands,
    count: Script,
    scope: &'static str,
    limit: Limit,
}

impl RateLimiter {
    pub(crate) fn new(
        commands: Commands,
        scope: &'static str,
        limit: Limit,
    ) -> Result<Self, InvalidScope> {
        if !is_scope(scope) {
            return Err(InvalidScope);
        }
        Ok(Self {
            commands,
            count: Script::new(COUNT),
            scope,
            limit,
        })
    }

    /// Counts a request of `key` in the window Valkey's clock is in, and answers whether the
    /// window allows it.
    pub async fn check(&self, key: &RateKey) -> Result<RateDecision, ValkeyError> {
        let window_ms = u64::from(self.limit.seconds.get()) * 1000;
        let (count, left_ms): (u64, u64) = self
            .commands
            .invoke(
                self.count
                    .key(format!("barras:rl:{}:{}", self.scope, key.as_str()))
                    .arg(window_ms),
            )
            .await?;
        if count <= u64::from(self.limit.requests.get()) {
            return Ok(RateDecision::Allowed);
        }
        Ok(RateDecision::Limited {
            retry_after: Duration::from_millis(left_ms),
        })
    }
}

/// Whether `scope` is 1 to 32 lower-case letters and underscores.
fn is_scope(scope: &str) -> bool {
    (1..=MOST_SCOPE_BYTES).contains(&scope.len())
        && scope
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(address: &str) -> String {
        RateKey::peer(address.parse().unwrap()).as_str().to_owned()
    }

    #[test]
    fn an_ipv4_address_is_a_key_whole() {
        assert_eq!(peer("203.0.113.7"), "203.0.113.7");
        assert_eq!(peer("::ffff:203.0.113.7"), "203.0.113.7");
    }

    #[test]
    fn an_ipv6_address_is_a_key_cut_to_its_64_bit_block() {
        assert_eq!(peer("2001:db8:1:2:3:4:5:6"), "2001:db8:1:2::/64");
        assert_eq!(peer("2001:db8:1:2:ffff::1"), "2001:db8:1:2::/64");
        assert_eq!(peer("2001:db8:1:3::1"), "2001:db8:1:3::/64");
        assert_eq!(peer("::1"), "::/64");
        assert_eq!(
            peer("ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"),
            "ffff:ffff:ffff:ffff::/64"
        );
    }

    #[test]
    fn a_digest_is_a_key_in_lower_case_hex() {
        let mut bytes = [0_u8; 32];
        bytes[0] = 0xab;
        bytes[1] = 0x0f;
        bytes[31] = 0xff;

        let key = RateKey::digest(&bytes);

        assert_eq!(
            key.as_str(),
            format!("ab0f{}ff", "00".repeat(29)),
            "two characters a byte, each byte's high half first"
        );
    }

    #[test]
    fn a_person_is_a_key_by_their_id() {
        let id = UserId::generate();
        assert_eq!(RateKey::user(id).as_str(), id.to_string());
    }

    #[test]
    fn a_scope_is_lower_case_letters_and_underscores() {
        for scope in ["connect", "sign_in", "a", &"a".repeat(32)] {
            assert!(is_scope(scope), "{scope}");
        }
        for scope in ["", "Connect", "sign-in", "a:b", "a1", "é", &"a".repeat(33)] {
            assert!(!is_scope(scope), "{scope}");
        }
    }

    #[test]
    fn the_refusal_of_a_scope_is_a_fixed_sentence() {
        assert_eq!(
            InvalidScope.to_string(),
            "a scope is 1 to 32 lower-case letters and underscores"
        );
    }
}
