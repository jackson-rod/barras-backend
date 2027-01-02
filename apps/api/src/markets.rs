//! Markets' ports as `barras-api` wires them (BAR-33 plan S5): Postgres keeps the catalog of
//! instruments, read on the read pool, and with it the prices and the trends `barras-ingest` writes,
//! and, on the primary, each person's favourites, lists and price alerts. Whom those prices are owed to comes from the
//! provider that brings them (BAR-36 plan, task 1). An instrument's headlines are news' (BAR-37
//! plan R7).

use std::error::Error;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use async_trait::async_trait;
use barras_adapter_http::{MarketsUseCases, TrackerUseCases};
use barras_adapter_postgres::{
    MarketsBarRepository, MarketsFavoriteRepository, MarketsInstrumentRepository,
    MarketsMarketRepository, MarketsPriceAlertRepository, MarketsQuoteRepository,
    MarketsTrendRepository, MarketsWatchlistRepository, Pools,
};
use barras_adapter_providers::BITSTAMP_ATTRIBUTION;
use barras_kernel::{Clock, InstrumentId, Page, PageLimit, SystemClock, UserId};
use barras_markets::application::{
    CreatePriceAlert, CreateWatchlist, DeletePriceAlert, DeleteWatchlist, EditPriceAlert,
    EditWatchlist, GetBars, GetInstrument, GetMarket, GetPrices, GetTrendHistory, ListFavorites,
    ListInstruments, ListMarkets, ListPopular, ListPriceAlerts, ListTrends, ListWatchlists,
    StarInstrument, UnstarInstrument,
};
use barras_markets::domain::alias::InstrumentAlias;
use barras_markets::domain::bar::{BarSeries, InstrumentBar, InstrumentClose};
use barras_markets::domain::bar_interval::BarInterval;
use barras_markets::domain::claim::{Attempt, Made};
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::instrument::{Instrument, InstrumentFilter, SourcedInstrument};
use barras_markets::domain::market_headline::MarketHeadline;
use barras_markets::domain::market_listing::{Attribution, MarketListing, SourceAttributions};
use barras_markets::domain::market_quote::{InstrumentPrices, MarketQuote};
use barras_markets::domain::price_alert::{AlertLevel, NewPriceAlert, PriceAlert, PriceAlertId};
use barras_markets::domain::trend::{
    TrendActivity, TrendListing, TrendRanking, TrendingInstrument,
};
use barras_markets::domain::trend_history::TrendPoint;
use barras_markets::domain::watchlist::{WatchedMarkets, Watchlist, WatchlistDetails, WatchlistId};
use barras_markets::ports::{
    BarStore, FavoriteStore, InstrumentStore, LatestHeadlines, MarketStore, PriceAlertStore,
    QuoteStore, StoredCoverage, TrendStore, WatchlistStore,
};
use time::{Date, OffsetDateTime};

use crate::latest_headlines::NewestHeadlines;
use crate::news::NewsPorts;

/// The catalog's code of the source whose attribution the providers adapter gives.
const BITSTAMP: &str = "bitstamp";

/// Every port markets' use cases take, and the clock they read.
pub struct MarketsPorts {
    instruments: Arc<dyn InstrumentStore>,
    markets: Arc<dyn MarketStore>,
    bars: Arc<dyn BarStore>,
    quotes: Arc<dyn QuoteStore>,
    trends: Arc<dyn TrendStore>,
    favorites: Arc<dyn FavoriteStore>,
    watchlists: Arc<dyn WatchlistStore>,
    alerts: Arc<dyn PriceAlertStore>,
    headlines: Arc<dyn LatestHeadlines>,
    clock: Arc<dyn Clock>,
}

impl MarketsPorts {
    /// The catalog, its prices and the trends on the read pool of `pools`, the favourites, the lists
    /// and the price alerts on its primary, and the headlines those of `news`, at the time `clock` gives: identity's own, in
    /// the binary. Nothing connects until one is used.
    pub fn wire(pools: &Pools, clock: Arc<dyn Clock>, news: &NewsPorts) -> Self {
        Self {
            instruments: Arc::new(MarketsInstrumentRepository::new(pools)),
            markets: Arc::new(MarketsMarketRepository::new(pools)),
            bars: Arc::new(MarketsBarRepository::new(pools)),
            quotes: Arc::new(MarketsQuoteRepository::new(pools)),
            trends: Arc::new(MarketsTrendRepository::new(pools)),
            favorites: Arc::new(MarketsFavoriteRepository::new(pools)),
            watchlists: Arc::new(MarketsWatchlistRepository::new(pools)),
            alerts: Arc::new(MarketsPriceAlertRepository::new(pools)),
            headlines: Arc::new(NewestHeadlines(news.list_headlines())),
            clock,
        }
    }

    /// Ports that answer unavailable, for an app that serves nothing, as the one that writes the
    /// OpenAPI document.
    pub fn offline() -> Self {
        Self {
            instruments: Arc::new(Unwired),
            markets: Arc::new(Unwired),
            bars: Arc::new(Unwired),
            quotes: Arc::new(Unwired),
            trends: Arc::new(Unwired),
            favorites: Arc::new(Unwired),
            watchlists: Arc::new(Unwired),
            alerts: Arc::new(Unwired),
            headlines: Arc::new(Unwired),
            clock: Arc::new(SystemClock),
        }
    }

    /// The use cases of the routes of markets, on these ports. It borrows them, since the catalog
    /// is not the routes' alone.
    pub(crate) fn use_cases(&self) -> MarketsUseCases {
        MarketsUseCases {
            list_instruments: ListInstruments {
                instruments: Arc::clone(&self.instruments),
            },
            get_instrument: self.get_instrument(),
            list_markets: ListMarkets {
                markets: Arc::clone(&self.markets),
            },
            list_popular: ListPopular {
                markets: Arc::clone(&self.markets),
                clock: Arc::clone(&self.clock),
            },
            list_trends: ListTrends {
                trends: Arc::clone(&self.trends),
                attributions: attributions(),
                clock: Arc::clone(&self.clock),
            },
            get_trend_history: GetTrendHistory {
                trends: Arc::clone(&self.trends),
                clock: Arc::clone(&self.clock),
            },
            get_market: GetMarket {
                markets: Arc::clone(&self.markets),
                favorites: Arc::clone(&self.favorites),
                headlines: Arc::clone(&self.headlines),
                attributions: attributions(),
                clock: Arc::clone(&self.clock),
            },
            get_bars: GetBars {
                bars: Arc::clone(&self.bars),
                clock: Arc::clone(&self.clock),
            },
            list_favorites: ListFavorites {
                favorites: Arc::clone(&self.favorites),
            },
            star_instrument: StarInstrument {
                favorites: Arc::clone(&self.favorites),
                clock: Arc::clone(&self.clock),
            },
            unstar_instrument: UnstarInstrument {
                favorites: Arc::clone(&self.favorites),
            },
        }
    }

    /// The use cases of the routes of the lists and the price alerts, on these ports.
    pub(crate) fn tracker_use_cases(&self) -> TrackerUseCases {
        TrackerUseCases {
            list_watchlists: ListWatchlists {
                watchlists: Arc::clone(&self.watchlists),
                attributions: attributions(),
            },
            create_watchlist: CreateWatchlist {
                watchlists: Arc::clone(&self.watchlists),
                clock: Arc::clone(&self.clock),
            },
            edit_watchlist: EditWatchlist {
                watchlists: Arc::clone(&self.watchlists),
                clock: Arc::clone(&self.clock),
            },
            delete_watchlist: DeleteWatchlist {
                watchlists: Arc::clone(&self.watchlists),
                clock: Arc::clone(&self.clock),
            },
            list_price_alerts: ListPriceAlerts {
                alerts: Arc::clone(&self.alerts),
            },
            create_price_alert: CreatePriceAlert {
                alerts: Arc::clone(&self.alerts),
                markets: Arc::clone(&self.markets),
                clock: Arc::clone(&self.clock),
            },
            edit_price_alert: EditPriceAlert {
                alerts: Arc::clone(&self.alerts),
                markets: Arc::clone(&self.markets),
                clock: Arc::clone(&self.clock),
            },
            delete_price_alert: DeletePriceAlert {
                alerts: Arc::clone(&self.alerts),
                clock: Arc::clone(&self.clock),
            },
        }
    }

    /// The use case of one listed instrument, on which capital's catalog is bridged.
    pub(crate) fn get_instrument(&self) -> GetInstrument {
        GetInstrument {
            instruments: Arc::clone(&self.instruments),
        }
    }

    /// The use case of the prices in force, on which capital's are bridged.
    pub(crate) fn get_prices(&self) -> GetPrices {
        GetPrices {
            quotes: Arc::clone(&self.quotes),
            clock: Arc::clone(&self.clock),
        }
    }
}

/// Whom the prices of each source are owed to: a market's page and capital's values credit it alike.
pub(crate) fn attributions() -> SourceAttributions {
    SourceAttributions(vec![(BITSTAMP, owed_to(BITSTAMP_ATTRIBUTION))])
}

fn owed_to(provider: barras_adapter_providers::Attribution) -> Attribution {
    Attribution {
        source: provider.source,
        text: provider.text,
        link: provider.link,
    }
}

/// The stores of the offline app: each call answers unavailable.
#[derive(Debug)]
struct Unwired;

impl fmt::Display for Unwired {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("markets is not wired: this app serves no requests")
    }
}

impl Error for Unwired {}

fn unavailable() -> MarketsError {
    MarketsError::Unavailable(Box::new(Unwired))
}

#[async_trait]
impl InstrumentStore for Unwired {
    async fn page(
        &self,
        _filter: &InstrumentFilter,
        _after: Option<InstrumentId>,
        _limit: PageLimit,
    ) -> Result<Page<Instrument>, MarketsError> {
        Err(unavailable())
    }

    async fn listed(&self, _id: InstrumentId) -> Result<Option<Instrument>, MarketsError> {
        Err(unavailable())
    }

    async fn sourced(&self, _source: &str) -> Result<Vec<SourcedInstrument>, MarketsError> {
        Err(unavailable())
    }

    async fn aliases(&self) -> Result<Vec<InstrumentAlias>, MarketsError> {
        Err(unavailable())
    }
}

#[async_trait]
impl MarketStore for Unwired {
    async fn page(
        &self,
        _filter: &InstrumentFilter,
        _after: Option<InstrumentId>,
        _limit: PageLimit,
    ) -> Result<Page<MarketListing>, MarketsError> {
        Err(unavailable())
    }

    async fn popular(
        &self,
        _quoted_after: OffsetDateTime,
        _limit: u32,
    ) -> Result<Vec<MarketListing>, MarketsError> {
        Err(unavailable())
    }

    async fn one(&self, _id: InstrumentId) -> Result<Option<TrendingInstrument>, MarketsError> {
        Err(unavailable())
    }
}

#[async_trait]
impl TrendStore for Unwired {
    async fn activity(
        &self,
        _quoted_after: OffsetDateTime,
        _days: Range<OffsetDateTime>,
    ) -> Result<Vec<TrendActivity>, MarketsError> {
        Err(unavailable())
    }

    async fn replace(&self, _ranking: &TrendRanking) -> Result<Vec<InstrumentId>, MarketsError> {
        Err(unavailable())
    }

    async fn list(&self, _limit: u32) -> Result<Vec<TrendListing>, MarketsError> {
        Err(unavailable())
    }

    async fn history(
        &self,
        _instrument: InstrumentId,
        _interval: BarInterval,
        _starts: Range<OffsetDateTime>,
    ) -> Result<Option<Vec<TrendPoint>>, MarketsError> {
        Err(unavailable())
    }

    async fn prune_history(&self, _before: OffsetDateTime) -> Result<u64, MarketsError> {
        Err(unavailable())
    }
}

#[async_trait]
impl LatestHeadlines for Unwired {
    async fn of(&self, _instrument: InstrumentId) -> Result<Vec<MarketHeadline>, MarketsError> {
        Err(unavailable())
    }
}

#[async_trait]
impl BarStore for Unwired {
    async fn save(&self, _bars: &[InstrumentBar]) -> Result<(), MarketsError> {
        Err(unavailable())
    }

    async fn coverage(
        &self,
        _instruments: &[InstrumentId],
        _now: OffsetDateTime,
    ) -> Result<Vec<StoredCoverage>, MarketsError> {
        Err(unavailable())
    }

    async fn series(
        &self,
        _instrument: InstrumentId,
        _interval: BarInterval,
        _starts: Range<OffsetDateTime>,
    ) -> Result<Option<BarSeries>, MarketsError> {
        Err(unavailable())
    }

    async fn whole_series(
        &self,
        _instrument: InstrumentId,
        _daily_from: OffsetDateTime,
    ) -> Result<Option<BarSeries>, MarketsError> {
        Err(unavailable())
    }

    async fn closes(
        &self,
        _interval: BarInterval,
        _day: Date,
    ) -> Result<Vec<InstrumentClose>, MarketsError> {
        Err(unavailable())
    }

    async fn instruments(&self) -> Result<Vec<InstrumentId>, MarketsError> {
        Err(unavailable())
    }

    async fn prune(
        &self,
        _instrument: InstrumentId,
        _interval: BarInterval,
        _before: OffsetDateTime,
    ) -> Result<u64, MarketsError> {
        Err(unavailable())
    }
}

#[async_trait]
impl QuoteStore for Unwired {
    async fn save(&self, _quotes: &[MarketQuote]) -> Result<(), MarketsError> {
        Err(unavailable())
    }

    async fn prices(
        &self,
        _instruments: &[InstrumentId],
        _days: &[Date],
        _quoted_after: OffsetDateTime,
    ) -> Result<Vec<InstrumentPrices>, MarketsError> {
        Err(unavailable())
    }
}

#[async_trait]
impl FavoriteStore for Unwired {
    async fn list(&self, _user: UserId) -> Result<Vec<MarketListing>, MarketsError> {
        Err(unavailable())
    }

    async fn is_starred(
        &self,
        _user: UserId,
        _instrument: InstrumentId,
    ) -> Result<bool, MarketsError> {
        Err(unavailable())
    }

    async fn star(
        &self,
        _user: UserId,
        _instrument: InstrumentId,
        _at: OffsetDateTime,
    ) -> Result<(), MarketsError> {
        Err(unavailable())
    }

    async fn unstar(&self, _user: UserId, _instrument: InstrumentId) -> Result<(), MarketsError> {
        Err(unavailable())
    }
}

#[async_trait]
impl WatchlistStore for Unwired {
    async fn list(&self, _user: UserId) -> Result<WatchedMarkets, MarketsError> {
        Err(unavailable())
    }

    async fn create(
        &self,
        _user: UserId,
        _attempt: Attempt<WatchlistId, WatchlistDetails>,
        _at: OffsetDateTime,
    ) -> Result<Made<Watchlist>, MarketsError> {
        Err(unavailable())
    }

    async fn edit(
        &self,
        _user: UserId,
        _list: Watchlist,
        _at: OffsetDateTime,
    ) -> Result<Watchlist, MarketsError> {
        Err(unavailable())
    }

    async fn delete(
        &self,
        _user: UserId,
        _id: WatchlistId,
        _at: OffsetDateTime,
    ) -> Result<(), MarketsError> {
        Err(unavailable())
    }
}

#[async_trait]
impl PriceAlertStore for Unwired {
    async fn list(&self, _user: UserId) -> Result<Vec<PriceAlert>, MarketsError> {
        Err(unavailable())
    }

    async fn find(&self, _user: UserId, _id: PriceAlertId) -> Result<PriceAlert, MarketsError> {
        Err(unavailable())
    }

    async fn create(
        &self,
        _user: UserId,
        _attempt: Attempt<PriceAlertId, NewPriceAlert>,
        _at: OffsetDateTime,
    ) -> Result<Made<PriceAlert>, MarketsError> {
        Err(unavailable())
    }

    async fn turn_on(
        &self,
        _user: UserId,
        _id: PriceAlertId,
        _level: AlertLevel,
        _at: OffsetDateTime,
    ) -> Result<PriceAlert, MarketsError> {
        Err(unavailable())
    }

    async fn delete(
        &self,
        _user: UserId,
        _id: PriceAlertId,
        _at: OffsetDateTime,
    ) -> Result<(), MarketsError> {
        Err(unavailable())
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use barras_kernel::Entitlements;
    use barras_markets::application::{
        CreatePriceAlertInput, CreateWatchlistInput, EditPriceAlertInput, EditWatchlistInput,
        GetBarsInput, GetPricesInput, ListInstrumentsInput,
    };
    use barras_markets::domain::bar_range::BarRange;
    use barras_markets::domain::chart::Chart;
    use barras_markets::domain::market_number::MarketPrice;
    use barras_markets::domain::price_alert::{AlertDirection, PriceAsked};
    use barras_markets::domain::trend_history::TrendRange;
    use barras_markets::domain::watchlist::{WatchedInstruments, WatchlistName};

    use super::*;

    // Each use case reaches a different method of the stores. Those which only barras-ingest asks
    // are asked here straight, so each method answers unavailable.
    #[tokio::test]
    async fn every_offline_use_case_answers_unavailable() {
        let use_cases = MarketsPorts::offline().use_cases();

        let every = ListInstrumentsInput {
            filter: InstrumentFilter::default(),
            limit: PageLimit::DEFAULT,
            after: None,
        };
        let list = use_cases.list_instruments.execute(every.clone()).await;
        let read = use_cases
            .get_instrument
            .execute(InstrumentId::generate())
            .await;

        let sourced = Unwired.sourced("bitstamp").await;
        let aliases = Unwired.aliases().await;
        let markets = use_cases.list_markets.execute(every).await;
        let popular = use_cases.list_popular.execute().await;
        let (user, instrument) = (UserId::generate(), InstrumentId::generate());
        let (get_market, lite) = (&use_cases.get_market, Entitlements::lite());
        let market = get_market.execute(user, instrument, lite).await;
        let favorites = use_cases.list_favorites.execute(user).await;
        let starred = use_cases.star_instrument.execute(user, instrument).await;
        let unstarred = use_cases.unstar_instrument.execute(user, instrument).await;
        // The page answers its market's failure first, so these two are asked here straight.
        let is_starred = Unwired.is_starred(user, instrument).await;
        let headlines = LatestHeadlines::of(&Unwired, instrument).await;

        let bars = GetBarsInput {
            instrument: InstrumentId::generate(),
            chart: Chart::Back(BarRange::Day),
            entitlements: Entitlements::lite(),
        };
        let bars = use_cases.get_bars.execute(bars).await;
        let now = OffsetDateTime::UNIX_EPOCH;
        let (saved, pruned) = (
            BarStore::save(&Unwired, &[]).await,
            Unwired
                .prune(InstrumentId::generate(), BarInterval::Hour, now)
                .await,
        );
        let (coverage, closes, barred) = (
            Unwired.coverage(&[], now).await,
            Unwired.closes(BarInterval::Minute, now.date()).await,
            Unwired.instruments().await,
        );

        let whole = Unwired.whole_series(InstrumentId::generate(), now).await;
        let history = use_cases.get_trend_history;
        let history = history
            .execute(InstrumentId::generate(), TrendRange::Week)
            .await;

        let trends = use_cases.list_trends.execute(Entitlements::lite()).await;
        let ranking = TrendRanking {
            computed_at: now,
            items: Vec::new(),
        };
        let (activity, replaced, forgotten) = (
            Unwired.activity(now, now..now).await,
            Unwired.replace(&ranking).await,
            Unwired.prune_history(now).await,
        );

        let quoted = QuoteStore::save(&Unwired, &[]).await;
        let prices = GetPricesInput {
            instruments: Vec::new(),
            days: Vec::new(),
        };
        let prices = MarketsPorts::offline().get_prices().execute(prices).await;

        assert_eq!(trends.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(activity.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(replaced.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(forgotten.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(quoted.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(prices.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(bars.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(whole.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(history.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(saved.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(pruned.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(coverage.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(closes.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(barred.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(list.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(sourced.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(aliases.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(read.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(markets.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(popular.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(market.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(favorites.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(starred.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(unstarred.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(headlines.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(is_starred.unwrap_err().code(), MarketsError::UNAVAILABLE);
    }

    #[tokio::test]
    async fn every_offline_use_case_of_the_tracker_answers_unavailable() {
        let use_cases = MarketsPorts::offline().tracker_use_cases();
        let (user, now) = (UserId::generate(), OffsetDateTime::UNIX_EPOCH);
        let details = || WatchlistDetails {
            name: WatchlistName::parse("Cripto").unwrap(),
            instruments: WatchedInstruments::new(Vec::new()).unwrap(),
        };
        let (list, alert) = (WatchlistId::generate(), PriceAlertId::generate());
        let price = MarketPrice::parse("1").unwrap();
        let level = AlertLevel {
            price,
            direction: AlertDirection::Above,
        };

        let listed = use_cases.list_watchlists.execute(user).await;
        let made = CreateWatchlistInput {
            user,
            id: list,
            details: details(),
        };
        let made = use_cases.create_watchlist.execute(made).await;
        let edited = EditWatchlistInput {
            user,
            id: list,
            details: details(),
        };
        let edited = use_cases.edit_watchlist.execute(edited).await;
        let deleted = use_cases.delete_watchlist.execute(user, list).await;
        let alerts = use_cases.list_price_alerts.execute(user).await;
        let asked = CreatePriceAlertInput {
            user,
            id: alert,
            asked: PriceAsked {
                instrument: InstrumentId::generate(),
                price,
            },
        };
        let asked = use_cases.create_price_alert.execute(asked).await;
        let changed = EditPriceAlertInput {
            user,
            id: alert,
            price,
        };
        let changed = use_cases.edit_price_alert.execute(changed).await;
        // An edit reads the alert first, so this one is asked here straight.
        let on = Unwired.turn_on(user, alert, level, now).await;
        let gone = use_cases.delete_price_alert.execute(user, alert).await;

        assert_eq!(listed.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(made.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(edited.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(deleted.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(alerts.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(asked.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(changed.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(on.unwrap_err().code(), MarketsError::UNAVAILABLE);
        assert_eq!(gone.unwrap_err().code(), MarketsError::UNAVAILABLE);
    }
}
