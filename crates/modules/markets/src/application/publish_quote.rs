//! `PublishQuote`: one quote, told to the apps (BAR-34 plan S4).

use std::sync::Arc;

use crate::domain::errors::MarketsError;
use crate::domain::instrument::SourcedInstrument;
use crate::domain::market_quote::MarketQuote;
use crate::ports::QuotePublisher;

/// Publishes the quote of the instrument given, which is the quote's own.
pub struct PublishQuote {
    pub publisher: Arc<dyn QuotePublisher>,
}

impl PublishQuote {
    pub async fn execute(
        &self,
        instrument: &SourcedInstrument,
        quote: &MarketQuote,
    ) -> Result<(), MarketsError> {
        self.publisher.publish(instrument, quote).await
    }
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::instrument_class::InstrumentClass::Crypto;
    use crate::testing::{FakeQuotePublisher, sample, sample_quote, sourced};

    #[tokio::test]
    async fn it_publishes_the_quote_with_its_instrument_and_says_when_it_could_not() {
        let bitcoin = sourced(&sample("BTC-USD", "Bitcoin", Crypto));
        let quote = sample_quote(bitcoin.id, 5, datetime!(2026-12-21 15:00 UTC));
        let publisher = Arc::new(FakeQuotePublisher::default());
        let publish = PublishQuote {
            publisher: publisher.clone(),
        };
        publish.execute(&bitcoin, &quote).await.unwrap();
        publisher.outage.set(true);
        let refused = publish.execute(&bitcoin, &quote).await;
        assert_code(refused, MarketsError::UNAVAILABLE);
        assert_eq!(publisher.published(), [(bitcoin, quote)]);
    }
}
