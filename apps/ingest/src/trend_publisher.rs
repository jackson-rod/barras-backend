//! The bridge from markets' `TrendPublisher` to the Valkey adapter (BAR-38 plan, task 4).

use async_trait::async_trait;
use barras_adapter_redis::{Trend, Valkey};
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::trend::TrendsTop;
use barras_markets::ports::TrendPublisher;
use serde_json::{Value, json};
use time::UtcOffset;
use time::error::Format;
use time::format_description::BorrowedFormatItem;
use time::macros::format_description;

/// RFC 3339 in UTC with three digits of the second, cut, as `GET /api/v1/trends` writes its
/// `computedAt`: the app tells by it whether it holds the ranking the channel names.
const MILLISECONDS: &[BorrowedFormatItem<'_>] =
    format_description!("[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z");

/// The top of the trends, published on Valkey.
pub struct ValkeyTrendPublisher {
    valkey: Valkey,
}

impl ValkeyTrendPublisher {
    pub fn new(valkey: Valkey) -> Self {
        Self { valkey }
    }
}

#[async_trait]
impl TrendPublisher for ValkeyTrendPublisher {
    async fn publish(&self, top: &TrendsTop) -> Result<(), MarketsError> {
        let data = top_json(top).map_err(|error| MarketsError::Unavailable(Box::new(error)))?;
        let trend = Trend {
            at: top.computed_at,
            data,
        };
        self.valkey
            .publish_trend(&trend)
            .await
            .map_err(|error| MarketsError::Unavailable(Box::new(error)))
    }
}

/// The top as the apps read it: the schema `TrendsTop` of the realtime adapter, whose test pins
/// the same fields.
fn top_json(top: &TrendsTop) -> Result<Value, Format> {
    let items = top.items.iter().map(|one| {
        json!({
            "instrumentId": one.instrument.to_string(),
            "symbol": one.symbol.as_str(),
            "score": one.score,
            "rank": one.rank,
        })
    });
    Ok(json!({
        "computedAt": top.computed_at.to_offset(UtcOffset::UTC).format(MILLISECONDS)?,
        "items": items.collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use barras_kernel::InstrumentId;
    use barras_markets::domain::symbol::Symbol;
    use barras_markets::domain::trend::TopInstrument;
    use time::macros::datetime;

    use super::*;

    /// The list the realtime adapter's schema is held to.
    #[test]
    fn a_top_is_written_with_the_fields_of_the_documents_trends_top() {
        let bitcoin = InstrumentId::generate();
        let top = TrendsTop {
            // Bogotá's hour, with more digits than the app is given.
            computed_at: datetime!(2026-12-23 15:05:00.123999 -5),
            items: vec![TopInstrument {
                instrument: bitcoin,
                symbol: Symbol::new("BTC-USD").unwrap(),
                score: 87,
                rank: 1,
            }],
        };

        assert_eq!(
            top_json(&top).unwrap(),
            json!({
                "computedAt": "2026-12-23T20:05:00.123Z",
                "items": [{
                    "instrumentId": bitcoin.to_string(),
                    "symbol": "BTC-USD",
                    "score": 87,
                    "rank": 1,
                }],
            })
        );
    }
}
