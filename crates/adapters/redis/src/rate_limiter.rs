//! A rate limit over fixed windows, counted in Valkey so that every node shares it (spec §4.2,
//! §7).

use std::num::NonZeroU32;
use std::time::Duration;

use redis::Script;
use time::OffsetDateTime;

use crate::ValkeyError;
use crate::client::Commands;
use crate::wire::ms_of;

/// Counts a request in its window's key, which expires with the window, in one step.
///
/// KEYS[1] the window's key. ARGV[1] the window's length, in milliseconds. Answers how many
/// requests the window has counted, this one included.
const COUNT: &str = r"
local count = redis.call('INCR', KEYS[1])
if count == 1 then redis.call('PEXPIRE', KEYS[1], ARGV[1]) end
return count
";

/// At most `requests` in each window of `seconds`, the windows counted from the Unix epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    pub requests: NonZeroU32,
    pub seconds: NonZeroU32,
}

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
/// window's count lives at `barras:rl:{scope}:{key}:{window}`. Cloning shares the connection.
#[derive(Clone)]
pub struct RateLimiter {
    commands: Commands,
    count: Script,
    scope: &'static str,
    limit: Limit,
}

impl RateLimiter {
    pub(crate) fn new(commands: Commands, scope: &'static str, limit: Limit) -> Self {
        Self {
            commands,
            count: Script::new(COUNT),
            scope,
            limit,
        }
    }

    /// Counts a request of `key`, such as an address, at `now`, and answers whether its window
    /// allows it. The caller gives the time, so that every node and every test counts the same
    /// windows.
    pub async fn check(&self, key: &str, now: OffsetDateTime) -> Result<RateDecision, ValkeyError> {
        let window_ms = i64::from(self.limit.seconds.get()) * 1000;
        let now_ms = ms_of(now);
        let window = now_ms.div_euclid(window_ms);
        let count: u64 = self
            .commands
            .invoke(
                self.count
                    .key(format!("barras:rl:{}:{key}:{window}", self.scope))
                    .arg(window_ms),
            )
            .await?;
        if count <= u64::from(self.limit.requests.get()) {
            return Ok(RateDecision::Allowed);
        }
        let left_ms = (window + 1) * window_ms - now_ms;
        Ok(RateDecision::Limited {
            retry_after: Duration::from_millis(left_ms.unsigned_abs()),
        })
    }
}
