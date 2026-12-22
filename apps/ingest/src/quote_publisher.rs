//! The bridge from markets' `QuotePublisher` to the Valkey adapter (BAR-34 plan S14).

use std::time::Duration;

use async_trait::async_trait;
use barras_adapter_redis::{Tick, Valkey};
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::instrument::SourcedInstrument;
use barras_markets::domain::market_quote::MarketQuote;
use barras_markets::ports::QuotePublisher;
use serde_json::{Value, json};
use time::error::Format;
use time::format_description::well_known::Rfc3339;

/// How long Valkey keeps an instrument's latest quote: 7 days (BAR-34 plan R11).
const LATEST_QUOTE_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// The quotes, published as ticks and kept as the latest values in Valkey.
pub struct ValkeyQuotePublisher {
    valkey: Valkey,
}

impl ValkeyQuotePublisher {
    pub fn new(valkey: Valkey) -> Self {
        Self { valkey }
    }
}

#[async_trait]
impl QuotePublisher for ValkeyQuotePublisher {
    async fn publish(
        &self,
        instrument: &SourcedInstrument,
        quote: &MarketQuote,
    ) -> Result<(), MarketsError> {
        let data = quote_json(instrument, quote)
            .map_err(|error| MarketsError::Unavailable(Box::new(error)))?;
        let tick = Tick {
            symbol: instrument.symbol.as_str().to_owned(),
            at: quote.at,
            data,
        };
        let published = async {
            self.valkey.publish_tick(&tick).await?;
            let latest = self.valkey.latest_values();
            latest.set_quote(&tick, LATEST_QUOTE_TTL).await
        };
        published
            .await
            .map_err(|error| MarketsError::Unavailable(Box::new(error)))
    }
}

/// The quote as the apps read it: the schema `MarketQuote` of the realtime adapter, whose test
/// pins the same fields (BAR-34 plan R15). Every number is a decimal string (ADR-0008).
fn quote_json(instrument: &SourcedInstrument, quote: &MarketQuote) -> Result<Value, Format> {
    Ok(json!({
        "price": quote.price.decimal().to_string(),
        "currency": instrument.currency.as_str(),
        "change24h": quote.change_24h.decimal().to_string(),
        "high24h": quote.high_24h.decimal().to_string(),
        "low24h": quote.low_24h.decimal().to_string(),
        "volume24h": quote.volume_24h.decimal().to_string(),
        "quoteVolume24h": quote.quote_volume_24h.decimal().to_string(),
        "at": quote.at.format(&Rfc3339)?,
    }))
}

#[cfg(test)]
mod tests {
    use barras_markets::domain::instrument_class::InstrumentClass;
    use barras_markets::testing::{sample, sample_quote, sourced};
    use time::macros::datetime;

    use super::*;

    /// The list the realtime adapter's schema is held to.
    #[test]
    fn a_quote_is_written_with_the_fields_of_the_documents_market_quote_each_a_string() {
        let instrument = sourced(&sample("BTC-USD", "Bitcoin", InstrumentClass::Crypto));
        let at = datetime!(2026-12-21 15:00:01.25 UTC);

        let written = quote_json(&instrument, &sample_quote(instrument.id, 88_250, at)).unwrap();

        assert_eq!(
            written,
            json!({
                "price": "88250",
                "currency": "USD",
                "change24h": "1.00",
                "high24h": "1000",
                "low24h": "1",
                "volume24h": "10",
                "quoteVolume24h": "500",
                "at": "2026-12-21T15:00:01.25Z",
            })
        );
    }
}
