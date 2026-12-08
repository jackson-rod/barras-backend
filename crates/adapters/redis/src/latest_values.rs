//! The latest quote of each instrument, kept for a time, which the gateway sends a client first
//! when it subscribes (spec §4.2, §6.5).

use std::time::Duration;

use crate::client::Commands;
use crate::fanout::{tick_of, tick_payload};
use crate::{Tick, ValkeyError};

/// The prefix of an instrument's latest quote, followed by its symbol (spec §7).
const QUOTE_PREFIX: &str = "barras:rt:quote:";

/// The latest quotes, each kept as the tick [`Valkey::publish_tick`](crate::Valkey::publish_tick)
/// publishes, its time included, at `barras:rt:quote:{symbol}`. Cloning shares the connection.
#[derive(Clone)]
pub struct LatestValues {
    commands: Commands,
}

impl LatestValues {
    pub(crate) fn new(commands: Commands) -> Self {
        Self { commands }
    }

    /// Keeps `tick` as its instrument's latest quote for `ttl`, kept to the millisecond and at
    /// least one, in place of the quote it had and its time to live.
    pub async fn set_quote(&self, tick: &Tick, ttl: Duration) -> Result<(), ValkeyError> {
        let ttl_ms = u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX).max(1);
        let mut command = redis::cmd("SET");
        command
            .arg(quote_key(&tick.symbol))
            .arg(tick_payload(tick).to_string())
            .arg("PX")
            .arg(ttl_ms);
        self.commands.query::<()>(&command).await
    }

    /// The latest quote of each of `symbols`, in their order, in one call, as a subscription to
    /// up to 50 instruments needs: `None` for a symbol whose quote expired or was never kept, or
    /// whose value this adapter did not write, which is skipped with a warning.
    pub async fn quotes(&self, symbols: &[&str]) -> Result<Vec<Option<Tick>>, ValkeyError> {
        if symbols.is_empty() {
            return Ok(Vec::new());
        }
        let mut command = redis::cmd("MGET");
        for symbol in symbols {
            command.arg(quote_key(symbol));
        }
        let values: Vec<Option<Vec<u8>>> = self.commands.query(&command).await?;
        Ok(symbols
            .iter()
            .zip(values)
            .map(|(symbol, value)| {
                let quote = tick_of(&value?);
                if quote.is_none() {
                    tracing::warn!(%symbol, "an instrument's latest quote could not be read");
                }
                quote
            })
            .collect())
    }
}

/// The key of the latest quote of `symbol`.
fn quote_key(symbol: &str) -> String {
    format!("{QUOTE_PREFIX}{symbol}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quote_is_kept_under_its_symbol() {
        assert_eq!(quote_key("BTC-COP"), "barras:rt:quote:BTC-COP");
    }
}
