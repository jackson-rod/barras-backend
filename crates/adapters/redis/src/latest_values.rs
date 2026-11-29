//! The latest value of a key, such as an instrument's last quote, kept for a time (spec §4.2).

use std::time::Duration;

use serde_json::Value as Json;

use crate::ValkeyError;
use crate::client::Commands;

/// The key of a latest value. The adapter names every key it keeps, each under `barras:`, so that
/// an instance can be shared (spec §7).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ValueKey(String);

impl ValueKey {
    /// The latest quote of the instrument `symbol`: `barras:rt:quote:{symbol}`, which the markets
    /// ticket writes and the gateway reads, to send a client the current quote first.
    pub fn quote(symbol: &str) -> Self {
        Self(format!("barras:rt:quote:{symbol}"))
    }

    /// The key, as Valkey names it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The latest values, as JSON. Cloning shares the connection.
#[derive(Clone)]
pub struct LatestValues {
    commands: Commands,
}

impl LatestValues {
    pub(crate) fn new(commands: Commands) -> Self {
        Self { commands }
    }

    /// Sets the value of `key` to `value` for `ttl`, kept to the millisecond and at least one,
    /// in place of any value it had and its time to live.
    pub async fn set(
        &self,
        key: &ValueKey,
        value: &Json,
        ttl: Duration,
    ) -> Result<(), ValkeyError> {
        let ttl_ms = u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX).max(1);
        let mut command = redis::cmd("SET");
        command
            .arg(key.as_str())
            .arg(value.to_string())
            .arg("PX")
            .arg(ttl_ms);
        self.commands.query::<()>(&command).await
    }

    /// The value of `key`, or `None` when it has none: never set, or its time to live is over.
    pub async fn get(&self, key: &ValueKey) -> Result<Option<Json>, ValkeyError> {
        let mut command = redis::cmd("GET");
        command.arg(key.as_str());
        let Some(text) = self.commands.query::<Option<String>>(&command).await? else {
            return Ok(None);
        };
        serde_json::from_str(&text)
            .map(Some)
            .map_err(|_| ValkeyError::unreadable("a latest value is not JSON"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quote_is_kept_under_its_symbol() {
        assert_eq!(
            ValueKey::quote("BTC-COP").as_str(),
            "barras:rt:quote:BTC-COP"
        );
    }
}
