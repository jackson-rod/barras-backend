//! `CountTaggedHeadlines`: how much the news names each instrument, for the trends of markets
//! (BAR-32 spec §3.2, §3.11).

use std::collections::HashMap;
use std::sync::Arc;

use barras_kernel::InstrumentId;
use time::OffsetDateTime;

use crate::domain::errors::NewsError;
use crate::ports::HeadlineStore;

/// How many headlines published after a time name each instrument, every one at once. The caller
/// gives the time, since the span is a rule of what it counts them for. An instrument with none is
/// left out.
pub struct CountTaggedHeadlines {
    pub headlines: Arc<dyn HeadlineStore>,
}

impl CountTaggedHeadlines {
    pub async fn execute(
        &self,
        published_after: OffsetDateTime,
    ) -> Result<HashMap<InstrumentId, u32>, NewsError> {
        self.headlines.tagged_counts(published_after).await
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;
    use time::macros::datetime;

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::headline::TaggedHeadline;
    use crate::testing::{FakeHeadlines, headline};

    const AFTER: OffsetDateTime = datetime!(2026-12-22 15:00 UTC);

    #[tokio::test]
    async fn it_counts_the_headlines_of_each_instrument_after_the_time() {
        let [bitcoin, ether, old] = [(); 3].map(|()| InstrumentId::generate());
        let headlines = Arc::new(FakeHeadlines::default());
        let given = [
            ("a", AFTER + Duration::SECOND, vec![bitcoin, ether]),
            ("b", AFTER + Duration::HOUR, vec![bitcoin]),
            ("c", AFTER, vec![bitcoin, old]),
            ("d", AFTER + Duration::HOUR, vec![]),
        ]
        .map(|(path, at, instruments)| TaggedHeadline {
            headline: headline("Titular", path, at),
            instruments,
        });
        headlines.record(&given, AFTER).await.unwrap();
        let use_case = CountTaggedHeadlines {
            headlines: headlines.clone(),
        };

        let counts = use_case.execute(AFTER).await.unwrap();
        assert_eq!(counts, HashMap::from([(bitcoin, 2), (ether, 1)]));

        headlines.outage.set(true);
        assert_code(use_case.execute(AFTER).await, NewsError::UNAVAILABLE);
    }
}
