//! `SaveQuotes`: the quotes that changed, kept (BAR-34 plan S4).

use std::sync::Arc;

use crate::domain::errors::MarketsError;
use crate::domain::market_quote::MarketQuote;
use crate::ports::QuoteStore;

/// Keeps the quotes in one write, no two of them of one instrument. A quote older than the one
/// kept changes nothing, and no quotes make no write.
pub struct SaveQuotes {
    pub quotes: Arc<dyn QuoteStore>,
}

impl SaveQuotes {
    pub async fn execute(&self, quotes: &[MarketQuote]) -> Result<(), MarketsError> {
        if quotes.is_empty() {
            return Ok(());
        }
        self.quotes.save(quotes).await
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::InstrumentId;
    use time::Duration;
    use time::macros::datetime;

    use super::*;
    use crate::application::tests::assert_code;
    use crate::testing::{FakeQuotes, sample_quote};

    #[tokio::test]
    async fn it_keeps_the_newest_quote_of_each_instrument() {
        let (bitcoin, ether) = (InstrumentId::generate(), InstrumentId::generate());
        let at = datetime!(2026-12-21 15:00 UTC);
        let store = Arc::new(FakeQuotes::default());
        let save = SaveQuotes {
            quotes: store.clone(),
        };
        let first = [sample_quote(bitcoin, 5, at), sample_quote(ether, 6, at)];
        save.execute(&first).await.unwrap();
        let newer = sample_quote(bitcoin, 7, at + Duration::SECOND);
        save.execute(&[newer]).await.unwrap();
        let late = sample_quote(ether, 8, at - Duration::SECOND);
        save.execute(&[late]).await.unwrap();
        assert_eq!(store.of(bitcoin), Some(newer));
        assert_eq!(store.of(ether), Some(first[1]));
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down_and_no_quotes_ask_it_nothing() {
        let store = Arc::new(FakeQuotes::default());
        store.outage.set(true);
        let save = SaveQuotes { quotes: store };
        save.execute(&[]).await.unwrap();
        let quote = sample_quote(InstrumentId::generate(), 5, datetime!(2026-12-21 15:00 UTC));
        assert_code(save.execute(&[quote]).await, MarketsError::UNAVAILABLE);
    }
}
