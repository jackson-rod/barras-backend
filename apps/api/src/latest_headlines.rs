//! Markets' `LatestHeadlines`, bridged to the headlines news keeps (BAR-32 spec §3.2; BAR-37 plan
//! R7): a module depends on no other, so the composition root hands the call of the port to news'
//! use case, and the answer back in markets' terms.

use async_trait::async_trait;
use barras_kernel::{Entitlements, InstrumentId};
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::market_headline::{LATEST_HEADLINES, MarketHeadline};
use barras_markets::domain::market_listing::Attribution;
use barras_markets::ports::LatestHeadlines;
use barras_news::application::{ListHeadlines, ListHeadlinesInput};

/// The newest headlines of an instrument, as news answers them.
pub(crate) struct NewestHeadlines(pub(crate) ListHeadlines);

#[async_trait]
impl LatestHeadlines for NewestHeadlines {
    async fn of(&self, instrument: InstrumentId) -> Result<Vec<MarketHeadline>, MarketsError> {
        let input = ListHeadlinesInput {
            instrument: Some(instrument),
            after: None,
            // What every plan sees: the page shows the same to everyone, and fewer than that.
            entitlements: Entitlements::lite(),
        };
        let newest = self.0.execute(input).await;
        let newest = newest.map_err(|error| MarketsError::Unavailable(Box::new(error)))?;
        let owed = newest.attribution;
        let in_markets_terms = |headline: barras_news::domain::headline::Headline| MarketHeadline {
            title: headline.title().to_owned(),
            link: headline.link().to_owned(),
            published_at: headline.published_at(),
            section: headline.section().map(str::to_owned),
            attribution: Attribution {
                source: owed.source,
                text: owed.text,
                link: owed.link,
            },
        };
        let latest = newest.items.into_iter().take(LATEST_HEADLINES);
        Ok(latest
            .map(|listed| in_markets_terms(listed.headline))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;
    use std::sync::Arc;

    use barras_kernel::{AppError as _, FixedClock};
    use barras_news::domain::errors::NewsError;
    use barras_news::domain::headline::TaggedHeadline;
    use barras_news::ports::HeadlineStore as _;
    use barras_news::testing::{FakeHeadlines, SAMPLE_ATTRIBUTION, headline};
    use time::macros::datetime;
    use time::{Duration, OffsetDateTime};

    use super::*;

    const NOW: OffsetDateTime = datetime!(2026-12-23 15:00 UTC);

    fn bridge(headlines: &Arc<FakeHeadlines>) -> NewestHeadlines {
        NewestHeadlines(ListHeadlines {
            headlines: headlines.clone(),
            attribution: SAMPLE_ATTRIBUTION,
            clock: Arc::new(FixedClock::new(NOW)),
        })
    }

    #[tokio::test]
    async fn an_instruments_3_newest_headlines_come_in_markets_terms() {
        let bitcoin = InstrumentId::generate();
        let one = |minutes: i64, instruments| TaggedHeadline {
            headline: headline(
                &format!("Titular {minutes}"),
                &format!("economia/{minutes}/"),
                NOW - Duration::minutes(minutes),
            ),
            instruments,
        };
        let headlines = Arc::new(FakeHeadlines::default());
        let kept = [
            one(0, vec![]),
            one(4, vec![bitcoin]),
            one(1, vec![bitcoin]),
            one(3, vec![bitcoin]),
            one(2, vec![bitcoin]),
        ];
        headlines.record(&kept, NOW).await.unwrap();

        let latest = bridge(&headlines).of(bitcoin).await.unwrap();

        let titles: Vec<_> = latest.iter().map(|one| one.title.as_str()).collect();
        assert_eq!(titles, ["Titular 1", "Titular 2", "Titular 3"]);
        assert_eq!(
            latest[0],
            MarketHeadline {
                title: "Titular 1".to_owned(),
                link: "https://www.elespectador.com/economia/1/".to_owned(),
                published_at: NOW - Duration::MINUTE,
                section: Some("economia".to_owned()),
                attribution: Attribution {
                    source: "El Espectador",
                    text: "Fuente: El Espectador",
                    link: "https://www.elespectador.com/",
                },
            }
        );
        let of_none = bridge(&headlines).of(InstrumentId::generate()).await;
        assert_eq!(of_none.unwrap(), []);
    }

    #[tokio::test]
    async fn an_outage_of_news_is_one_of_markets_and_keeps_its_cause() {
        let headlines = Arc::new(FakeHeadlines::default());
        headlines.outage.set(true);

        let failed = bridge(&headlines).of(InstrumentId::generate()).await;

        let error = failed.unwrap_err();
        assert_eq!(error.code(), MarketsError::UNAVAILABLE);
        assert!(error.source().unwrap().is::<NewsError>());
    }
}
