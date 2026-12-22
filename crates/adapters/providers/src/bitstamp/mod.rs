//! Bitstamp, the source of the prices of crypto (ADR-0051; BAR-34 plan S11): its REST API, for the
//! figures of 24 hours and the bars, and its websocket, for the trades. Every number is handed over
//! as the text the source wrote, never through a float (ADR-0008): what it may be is the markets
//! module's rule. A pair is named as the source's channels and paths name it, such as `btcusd`.

mod rest;
mod stream;

pub use rest::{
    BitstampBar, BitstampBars, BitstampRest, BitstampStep, BitstampTicker, BitstampTickers,
};
pub use stream::{BitstampFrame, BitstampStream, BitstampTrade, BitstampTrades};

use serde::{Deserialize, Deserializer, de};
use time::OffsetDateTime;

use crate::Attribution;

/// What Barras shows beside the prices.
pub const ATTRIBUTION: Attribution = Attribution {
    source: "Bitstamp",
    text: "Market data by Bitstamp",
    link: "https://www.bitstamp.net",
};

/// Whether `pair` is named by lower-case letters and digits alone, the form of every pair a path or
/// a channel may take: anything else would ask for another path or channel.
fn is_pair(pair: &str) -> bool {
    !pair.is_empty()
        && pair
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
}

/// A time the source writes as a string of whole units since 1970 in UTC, each of `NANOS`
/// nanoseconds.
fn unix_time<'de, D: Deserializer<'de>, const NANOS: i128>(
    deserializer: D,
) -> Result<OffsetDateTime, D::Error> {
    let text = String::deserialize(deserializer)?;
    text.parse::<i64>()
        .ok()
        .and_then(|units| OffsetDateTime::from_unix_timestamp_nanos(i128::from(units) * NANOS).ok())
        .ok_or_else(|| de::Error::custom("not a time"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pair_is_lower_case_letters_and_digits_alone() {
        for pair in ["btcusd", "1inchusd", "eth2eth"] {
            assert!(is_pair(pair), "{pair}");
        }
        for pair in ["", "BTCUSD", "btc/usd", "btcusd-perp", "btcusd?", "ñusd"] {
            assert!(!is_pair(pair), "{pair}");
        }
    }
}
