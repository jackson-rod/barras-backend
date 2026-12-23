//! `GetMarket`: an instrument's page (BAR-32 spec §3.8; BAR-36 plan R3; BAR-37 plan R7).

use std::sync::Arc;

use barras_kernel::{Clock, Entitlements, Feature, InstrumentId, UserId, both};

use crate::domain::errors::MarketsError;
use crate::domain::market_headline::{MarketHeadline, credit};
use crate::domain::market_listing::{Attribution, QuotedInstrument, SourceAttributions};
use crate::domain::trend::{TOP, Trend, TrendingInstrument};
use crate::ports::{FavoriteStore, LatestHeadlines, MarketStore};

/// The instrument with an id, delisted or not, its quote, in force or not, whether the person
/// starred it, and its newest headlines.
pub struct GetMarket {
    pub markets: Arc<dyn MarketStore>,
    pub favorites: Arc<dyn FavoriteStore>,
    pub headlines: Arc<dyn LatestHeadlines>,
    pub attributions: SourceAttributions,
    pub clock: Arc<dyn Clock>,
}

/// An instrument's page, and whom what it shows is owed to: the source that
/// prices it, and that of its headlines when it has one; nobody without either.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetMarketOutput {
    pub market: QuotedInstrument,
    /// None when the last ranking lacks the instrument, as a delisted one, or is 24 hours old or
    /// older (BAR-38 plan R12), or ranks it past the top and the plan lacks `AllSuggestions`
    /// (R13).
    pub trend: Option<Trend>,
    pub favorite: bool,
    pub headlines: Vec<MarketHeadline>,
    pub attributions: Vec<Attribution>,
}

impl GetMarket {
    pub async fn execute(
        &self,
        user: UserId,
        id: InstrumentId,
        entitlements: Entitlements,
    ) -> Result<GetMarketOutput, MarketsError> {
        let market = async {
            let found = self.markets.one(id).await?;
            let found = found.ok_or(MarketsError::InstrumentNotFound)?;
            let favorite = self.favorites.is_starred(user, id).await?;
            Ok::<_, MarketsError>((found, favorite))
        };
        // Neither needs the other's answer, so the page waits only for the slower.
        let (market, headlines) = both(market, self.headlines.of(id)).await;
        // The market's first, so that an id of none is not found whatever the headlines answer.
        let ((TrendingInstrument { market, trend }, favorite), headlines) = (market?, headlines?);
        let mut attributions = self.attributions.of(market.source.as_deref());
        credit(&mut attributions, &headlines);
        let now = self.clock.now();
        let sees_all = entitlements.allows(Feature::AllSuggestions, now);
        // What the plan does not see of the list, its page does not tell either.
        let trend =
            trend.filter(|trend| trend.is_current_at(now) && (sees_all || trend.rank <= TOP));
        Ok(GetMarketOutput {
            market,
            trend,
            favorite,
            headlines,
            attributions,
        })
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::{FixedClock, Plan};
    use time::{Duration, OffsetDateTime};

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::instrument_class::InstrumentClass::{Crypto, Stocks};
    use crate::domain::trend::{RankedInstrument, TrendRanking, TrendReason};
    use crate::ports::{QuoteStore, TrendStore};
    use crate::testing::{
        FAKE_DELISTED_AT, FAKE_SOURCE, FakeFavorites, FakeInstruments, FakeLatestHeadlines,
        FakeMarkets, sample, sample_headline, sample_quote,
    };

    const OWED: Attribution = Attribution {
        source: "Bitstamp",
        text: "Market data by Bitstamp",
        link: "https://www.bitstamp.net",
    };

    /// The page over these markets, for a person who starred nothing.
    fn page_on(markets: FakeMarkets) -> GetMarket {
        page_with(markets, Arc::default())
    }

    fn page_with(markets: FakeMarkets, favorites: Arc<FakeFavorites>) -> GetMarket {
        let another = Attribution {
            source: "Another",
            ..OWED
        };
        GetMarket {
            markets: Arc::new(markets),
            favorites,
            headlines: Arc::new(FakeLatestHeadlines::default()),
            attributions: SourceAttributions(vec![("another", another), (FAKE_SOURCE, OWED)]),
            clock: Arc::new(FixedClock::new(OffsetDateTime::UNIX_EPOCH)),
        }
    }

    #[tokio::test]
    async fn a_page_has_the_quote_and_whom_it_is_owed_to_and_a_stock_neither() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let ecopetrol = sample("ECOPETROL", "Ecopetrol", Stocks);
        let catalog = FakeInstruments::with([bitcoin.clone(), ecopetrol.clone()]);
        let markets = FakeMarkets::of(catalog);
        let quote = sample_quote(bitcoin.id, 5, OffsetDateTime::UNIX_EPOCH);
        markets.quotes.save(&[quote]).await.unwrap();
        let use_case = page_on(markets);

        let page = use_case
            .execute(UserId::generate(), bitcoin.id, Entitlements::lite())
            .await
            .unwrap();
        assert_eq!(page.market.quote, Some(quote));
        assert_eq!(
            (page.market.instrument, page.market.delisted_at),
            (bitcoin, None)
        );
        assert_eq!(page.attributions, [OWED]);

        let page = use_case
            .execute(UserId::generate(), ecopetrol.id, Entitlements::lite())
            .await
            .unwrap();
        assert_eq!((page.market.quote, page.attributions), (None, vec![]));
    }

    #[tokio::test]
    async fn a_delisted_instrument_keeps_its_page_and_an_id_of_none_is_not_found() {
        let gone = sample("DOGE-USD", "Dogecoin", Crypto);
        let catalog = FakeInstruments::default().and_delisted([gone.clone()]);
        let use_case = page_on(FakeMarkets::of(catalog));

        let page = use_case
            .execute(UserId::generate(), gone.id, Entitlements::lite())
            .await
            .unwrap();
        assert_eq!(page.market.delisted_at, Some(FAKE_DELISTED_AT));

        let unknown = use_case
            .execute(
                UserId::generate(),
                InstrumentId::generate(),
                Entitlements::lite(),
            )
            .await;
        assert_code(unknown, MarketsError::INSTRUMENT_NOT_FOUND);
    }

    #[tokio::test]
    async fn a_page_has_the_trend_of_the_last_ranking_and_a_delisted_instrument_none() {
        let [first, second, gone] = [("A-USD", "A"), ("B-USD", "B"), ("C-USD", "C")]
            .map(|(symbol, name)| sample(symbol, name, Crypto));
        let ranking = TrendRanking {
            computed_at: OffsetDateTime::UNIX_EPOCH,
            items: [&gone, &first]
                .into_iter()
                .zip(1..)
                .map(|(one, rank)| RankedInstrument {
                    instrument: one.id,
                    symbol: one.symbol.clone(),
                    rank,
                    score: 87,
                    reasons: vec![TrendReason::PriceUp],
                })
                .collect(),
        };
        let catalog = FakeInstruments::with([first.clone(), second.clone()]);
        let markets = FakeMarkets::of(catalog.and_delisted([gone.clone()]));
        markets.replace(&ranking).await.unwrap();
        let use_case = page_on(markets);
        let user = UserId::generate();

        let page = use_case
            .execute(user, first.id, Entitlements::lite())
            .await
            .unwrap();
        let expected = Trend {
            rank: 2,
            score: 87,
            reasons: vec![TrendReason::PriceUp],
            computed_at: OffsetDateTime::UNIX_EPOCH,
        };
        assert_eq!(page.trend, Some(expected));
        for unranked in [second.id, gone.id] {
            let page = use_case
                .execute(user, unranked, Entitlements::lite())
                .await
                .unwrap();
            assert_eq!(page.trend, None);
        }
    }

    // Else Lite would read the whole ranking page by page, past the top it sees (BAR-38 plan R13).
    #[tokio::test]
    async fn past_the_top_a_page_has_its_trend_with_all_suggestions_alone() {
        let catalog: Vec<_> = (1..=9)
            .map(|n| sample(&format!("C{n}-USD"), "Crypto", Crypto))
            .collect();
        let items = catalog.iter().zip(1..).map(|(one, rank)| RankedInstrument {
            instrument: one.id,
            symbol: one.symbol.clone(),
            rank,
            score: 50,
            reasons: vec![],
        });
        let ranking = TrendRanking {
            computed_at: OffsetDateTime::UNIX_EPOCH,
            items: items.collect(),
        };
        let markets = FakeMarkets::of(FakeInstruments::with(catalog.clone()));
        markets.replace(&ranking).await.unwrap();
        let use_case = page_on(markets);
        let (lite, pro) = (Entitlements::lite(), Entitlements::new(Plan::Pro, None));

        for (plan, rank, seen) in [
            (lite, 8, Some(8)),
            (lite, 9, None),
            (pro, 8, Some(8)),
            (pro, 9, Some(9)),
        ] {
            let id = catalog[rank - 1].id;
            let page = use_case
                .execute(UserId::generate(), id, plan)
                .await
                .unwrap();
            assert_eq!(page.trend.map(|trend| trend.rank), seen, "{plan:?} {rank}");
        }
    }

    #[tokio::test]
    async fn a_page_has_no_trend_of_a_ranking_24_hours_old() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let markets = FakeMarkets::of(FakeInstruments::with([bitcoin.clone()]));
        let ranking = TrendRanking {
            computed_at: OffsetDateTime::UNIX_EPOCH,
            items: vec![RankedInstrument {
                instrument: bitcoin.id,
                symbol: bitcoin.symbol.clone(),
                rank: 1,
                score: 50,
                reasons: vec![],
            }],
        };
        markets.replace(&ranking).await.unwrap();
        let clock = Arc::new(FixedClock::new(OffsetDateTime::UNIX_EPOCH));
        let use_case = GetMarket {
            clock: clock.clone(),
            ..page_on(markets)
        };
        let user = UserId::generate();

        clock.advance(Duration::DAY - Duration::SECOND);
        let page = use_case
            .execute(user, bitcoin.id, Entitlements::lite())
            .await
            .unwrap();
        assert!(page.trend.is_some());
        clock.advance(Duration::SECOND);
        let page = use_case
            .execute(user, bitcoin.id, Entitlements::lite())
            .await
            .unwrap();
        assert_eq!(page.trend, None);
    }

    #[tokio::test]
    async fn it_is_unavailable_while_the_store_is_down() {
        let markets = FakeMarkets::default();
        markets.instruments.outage.set(true);
        let result = page_on(markets)
            .execute(
                UserId::generate(),
                InstrumentId::generate(),
                Entitlements::lite(),
            )
            .await;
        assert_code(result, MarketsError::UNAVAILABLE);
    }

    #[tokio::test]
    async fn a_page_says_whether_the_person_themselves_starred_the_instrument() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let (user, other) = (UserId::generate(), UserId::generate());
        let favorites = Arc::new(FakeFavorites::default());
        favorites.starred(user, bitcoin.id, OffsetDateTime::UNIX_EPOCH);
        let markets = FakeMarkets::of(FakeInstruments::with([bitcoin.clone()]));
        let use_case = page_with(markets, Arc::clone(&favorites));

        assert!(
            use_case
                .execute(user, bitcoin.id, Entitlements::lite())
                .await
                .unwrap()
                .favorite
        );
        assert!(
            !use_case
                .execute(other, bitcoin.id, Entitlements::lite())
                .await
                .unwrap()
                .favorite
        );

        favorites.outage.set(true);
        let result = use_case
            .execute(user, bitcoin.id, Entitlements::lite())
            .await;
        assert_code(result, MarketsError::UNAVAILABLE);
    }

    #[tokio::test]
    async fn a_page_has_its_newest_headlines_and_credits_their_source_when_it_has_one() {
        let bitcoin = sample("BTC-USD", "Bitcoin", Crypto);
        let stock = sample("ECOPETROL", "Ecopetrol", Stocks);
        let catalog = FakeInstruments::with([bitcoin.clone(), stock.clone()]);
        let headlines = Arc::new(FakeLatestHeadlines::default());
        let of = |minutes| sample_headline("Titular", minutes);
        headlines.publish(bitcoin.id, vec![of(1), of(4), of(3), of(2)]);
        headlines.publish(stock.id, vec![of(5)]);
        let use_case = GetMarket {
            headlines: headlines.clone(),
            ..page_on(FakeMarkets::of(catalog))
        };
        let user = UserId::generate();

        let page = use_case
            .execute(user, bitcoin.id, Entitlements::lite())
            .await
            .unwrap();
        assert_eq!(page.headlines, [of(4), of(3), of(2)]);
        assert_eq!(page.attributions, [OWED, of(1).attribution]);
        let page = use_case
            .execute(user, stock.id, Entitlements::lite())
            .await
            .unwrap();
        assert_eq!(page.attributions, [of(5).attribution]);

        // No page says it has no headlines when it could not look (BAR-37 plan R7).
        headlines.outage.set(true);
        let result = use_case
            .execute(user, bitcoin.id, Entitlements::lite())
            .await;
        assert_code(result, MarketsError::UNAVAILABLE);
        let unknown = use_case
            .execute(user, InstrumentId::generate(), Entitlements::lite())
            .await;
        assert_code(unknown, MarketsError::INSTRUMENT_NOT_FOUND);
    }
}
