//! The fakes of the quotes and the bars: their stores, their source and their publisher.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::future::poll_fn;
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::Poll;

use async_trait::async_trait;
use barras_kernel::{Currency, InstrumentId, bogota_date, bogota_midnight};
use rust_decimal::Decimal;
use time::{Date, OffsetDateTime};

use super::{Down, FAKE_SOURCE, Outage};
use crate::domain::bar::{
    Bar, BarFigures, BarSeries, DayClose, InstrumentBar, InstrumentClose, SeriesBar, SeriesInterval,
};
use crate::domain::bar_coverage::{BarPage, StoredBars};
use crate::domain::bar_interval::BarInterval;
use crate::domain::bogota_days::{closing_span_of, followed_by};
use crate::domain::errors::MarketsError;
use crate::domain::instrument::{Instrument, SourcedInstrument};
use crate::domain::market_change::MarketChange;
use crate::domain::market_number::{MarketNumber, MarketPrice};
use crate::domain::market_quote::{InstrumentPrices, MarketQuote, PriceInForce};
use crate::ports::{
    BarStore, MarketSource, QuotePublisher, QuoteStore, SourceBars, SourceTicker, StoredCoverage,
    StreamedTrade, TradeStream,
};

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("no test panics while it holds a fake")
}

/// Waits once, as a call to an outside system does, so that a test can drop its caller there.
async fn wait_once() {
    let mut waited = false;
    poll_fn(|context| {
        if waited {
            return Poll::Ready(());
        }
        waited = true;
        context.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

/// Refuses a write that gives a key twice, as Postgres refuses the statement.
pub(super) fn each_once<K: Eq + std::hash::Hash>(
    mut keys: impl Iterator<Item = K>,
) -> Result<(), MarketsError> {
    let mut seen = HashSet::new();
    if keys.all(|key| seen.insert(key)) {
        return Ok(());
    }
    Err(MarketsError::Unavailable(Box::new(Down)))
}

/// The latest quotes in memory, over the bars whose closes come with their prices.
#[derive(Debug, Default)]
pub struct FakeQuotes {
    kept: Mutex<HashMap<InstrumentId, MarketQuote>>,
    pub bars: Arc<FakeBars>,
    pub outage: Outage,
}

impl FakeQuotes {
    /// No quote yet, over these bars.
    pub fn over(bars: Arc<FakeBars>) -> Self {
        Self {
            bars,
            ..Self::default()
        }
    }

    pub fn of(&self, instrument: InstrumentId) -> Option<MarketQuote> {
        lock(&self.kept).get(&instrument).copied()
    }
}

#[async_trait]
impl QuoteStore for FakeQuotes {
    async fn save(&self, quotes: &[MarketQuote]) -> Result<(), MarketsError> {
        self.outage.check()?;
        each_once(quotes.iter().map(|quote| quote.instrument))?;
        let mut kept = lock(&self.kept);
        for quote in quotes {
            let held = kept.entry(quote.instrument).or_insert(*quote);
            if held.at <= quote.at {
                *held = *quote;
            }
        }
        Ok(())
    }

    async fn prices(
        &self,
        instruments: &[InstrumentId],
        days: &[Date],
        quoted_after: OffsetDateTime,
    ) -> Result<Vec<InstrumentPrices>, MarketsError> {
        self.outage.check()?;
        let prices = |&instrument| InstrumentPrices {
            instrument,
            source: self.of(instrument).map(|_| FAKE_SOURCE.to_owned()),
            in_force: self
                .of(instrument)
                .filter(|quote| quote.at > quoted_after)
                .map(|quote| PriceInForce {
                    price: quote.price,
                    at: quote.at,
                }),
            closes: days
                .iter()
                .filter_map(|&day| {
                    let close = self.bars.last_close(instrument, BarInterval::Hour, day)?;
                    Some(DayClose { day, close })
                })
                .collect(),
        };
        Ok(instruments.iter().map(prices).collect())
    }
}

/// What was published, in order.
#[derive(Debug, Default)]
pub struct FakeQuotePublisher {
    published: Mutex<Vec<(SourcedInstrument, MarketQuote)>>,
    pub outage: Outage,
}

impl FakeQuotePublisher {
    pub fn published(&self) -> Vec<(SourcedInstrument, MarketQuote)> {
        lock(&self.published).clone()
    }
}

#[async_trait]
impl QuotePublisher for FakeQuotePublisher {
    async fn publish(
        &self,
        instrument: &SourcedInstrument,
        quote: &MarketQuote,
    ) -> Result<(), MarketsError> {
        self.outage.check()?;
        lock(&self.published).push((instrument.clone(), *quote));
        Ok(())
    }
}

/// The bars in memory, and the writes that brought them.
#[derive(Debug, Default)]
pub struct FakeBars {
    /// The currency of each instrument of the catalog the bars are over.
    currencies: HashMap<InstrumentId, Currency>,
    kept: Mutex<BTreeMap<(InstrumentId, BarInterval, OffsetDateTime), Bar>>,
    saves: Mutex<Vec<Vec<InstrumentBar>>>,
    pub outage: Outage,
    /// Fails the writes alone.
    pub save_outage: Outage,
}

impl FakeBars {
    /// No bar yet of a catalog of these instruments, whose series are asked for. The other
    /// methods need no catalog.
    pub fn over<'a>(instruments: impl IntoIterator<Item = &'a Instrument>) -> Self {
        let currency = |instrument: &Instrument| (instrument.id, instrument.currency);
        Self {
            currencies: instruments.into_iter().map(currency).collect(),
            ..Self::default()
        }
    }

    /// The bars of an instrument and an interval, the oldest first.
    pub fn of(&self, instrument: InstrumentId, interval: BarInterval) -> Vec<Bar> {
        lock(&self.kept)
            .iter()
            .filter(|((of, at, _), _)| (*of, *at) == (instrument, interval))
            .map(|(_, bar)| *bar)
            .collect()
    }

    /// The close of the instrument's last bar of the interval among those that close the day of Bogotá.
    fn last_close(
        &self,
        instrument: InstrumentId,
        interval: BarInterval,
        day: Date,
    ) -> Option<MarketPrice> {
        let span = closing_span_of(day);
        let bars = self.of(instrument, interval);
        let last = bars.iter().rfind(|bar| span.contains(&bar.starts_at()));
        last.map(|bar| bar.figures().close)
    }

    /// Each write that was made, in order.
    pub fn saves(&self) -> Vec<Vec<InstrumentBar>> {
        lock(&self.saves).clone()
    }

    /// The series of an instrument of the catalog; none of another.
    fn series_of(
        &self,
        instrument: InstrumentId,
        interval: SeriesInterval,
        bars: Vec<SeriesBar>,
    ) -> Option<BarSeries> {
        let currency = *self.currencies.get(&instrument)?;
        Some(BarSeries {
            currency,
            interval,
            bars,
        })
    }

    fn stored(
        &self,
        instrument: InstrumentId,
        interval: BarInterval,
        now: OffsetDateTime,
    ) -> Option<StoredBars> {
        let bars = self.of(instrument, interval);
        let starts: Vec<_> = bars.iter().map(Bar::starts_at).collect();
        let before_a_recent_hole = starts.windows(2).find(|pair| {
            pair[1] - pair[0] > interval.duration() && pair[1] >= now - interval.mended_for()
        });
        Some(StoredBars {
            oldest: *starts.first()?,
            newest: before_a_recent_hole.map_or(*starts.last()?, |pair| pair[0]),
        })
    }
}

/// The weeks of Bogotá of the days, which come the oldest first.
fn weeks(days: &[Bar]) -> Vec<SeriesBar> {
    let monday = |day: &Bar| {
        let date = bogota_date(day.starts_at());
        let since = date.weekday().number_days_from_monday();
        date - time::Duration::days(since.into())
    };
    let week = |days: &[Bar]| {
        let figures = days.iter().map(Bar::figures);
        let whole = figures.reduce(|so_far, next| {
            followed_by(so_far, next).expect("the volumes of a test add up")
        });
        SeriesBar::new(
            bogota_midnight(monday(&days[0])),
            whole.expect("a week has a day"),
        )
        .expect("a week of bars is a bar")
    };
    let weeks = days.chunk_by(|one, next| monday(one) == monday(next));
    weeks.map(week).collect()
}

#[async_trait]
impl BarStore for FakeBars {
    async fn save(&self, bars: &[InstrumentBar]) -> Result<(), MarketsError> {
        wait_once().await;
        self.outage.check()?;
        self.save_outage.check()?;
        let key = |given: &InstrumentBar| {
            let bar = given.bar;
            (given.instrument, bar.interval(), bar.starts_at())
        };
        each_once(bars.iter().map(key))?;
        lock(&self.saves).push(bars.to_vec());
        lock(&self.kept).extend(bars.iter().map(|given| (key(given), given.bar)));
        Ok(())
    }

    async fn coverage(
        &self,
        instruments: &[InstrumentId],
        now: OffsetDateTime,
    ) -> Result<Vec<StoredCoverage>, MarketsError> {
        self.outage.check()?;
        let mut coverage = Vec::new();
        for &instrument in instruments {
            for interval in BarInterval::ALL {
                if let Some(stored) = self.stored(instrument, interval, now) {
                    coverage.push(StoredCoverage {
                        instrument,
                        interval,
                        stored,
                    });
                }
            }
        }
        Ok(coverage)
    }

    async fn series(
        &self,
        instrument: InstrumentId,
        interval: BarInterval,
        starts: Range<OffsetDateTime>,
    ) -> Result<Option<BarSeries>, MarketsError> {
        self.outage.check()?;
        let mut bars = self.of(instrument, interval);
        bars.retain(|bar| starts.contains(&bar.starts_at()));
        let bars = bars.into_iter().map(SeriesBar::from).collect();
        Ok(self.series_of(instrument, SeriesInterval::Kept(interval), bars))
    }

    async fn whole_series(
        &self,
        instrument: InstrumentId,
        daily_from: OffsetDateTime,
    ) -> Result<Option<BarSeries>, MarketsError> {
        self.outage.check()?;
        let days = self.of(instrument, BarInterval::Day);
        let is_long = days.first().is_some_and(|day| day.starts_at() < daily_from);
        let (interval, bars) = if is_long {
            (SeriesInterval::Week, weeks(&days))
        } else {
            let days = days.into_iter().map(SeriesBar::from).collect();
            (SeriesInterval::Kept(BarInterval::Day), days)
        };
        Ok(self.series_of(instrument, interval, bars))
    }

    async fn closes(
        &self,
        interval: BarInterval,
        day: Date,
    ) -> Result<Vec<InstrumentClose>, MarketsError> {
        let instruments = self.instruments().await?.into_iter();
        let closes = instruments.filter_map(|instrument| {
            let close = self.last_close(instrument, interval, day)?;
            Some(InstrumentClose { instrument, close })
        });
        Ok(closes.collect())
    }

    async fn instruments(&self) -> Result<Vec<InstrumentId>, MarketsError> {
        self.outage.check()?;
        let mut instruments: Vec<_> = lock(&self.kept).keys().map(|key| key.0).collect();
        instruments.dedup();
        Ok(instruments)
    }

    async fn prune(
        &self,
        instrument: InstrumentId,
        interval: BarInterval,
        before: OffsetDateTime,
    ) -> Result<u64, MarketsError> {
        self.outage.check()?;
        let mut kept = lock(&self.kept);
        let held = kept.len();
        kept.retain(|key, _| (key.0, key.1) != (instrument, interval) || key.2 >= before);
        Ok((held - kept.len()) as u64)
    }
}

/// A pair as a fake source has it: a bar for each start from its listing on.
#[derive(Debug, Clone)]
pub struct FakePair {
    pub listed_at: OffsetDateTime,
    /// The starts it has no bar for, over which its answers reach further back.
    pub lacks: Vec<OffsetDateTime>,
    /// The starts whose bar has a number that is refused.
    pub refuses: Vec<OffsetDateTime>,
    /// The intervals whose requests fail.
    pub fails: Vec<BarInterval>,
    /// The starts of the bars it gives besides those of the page.
    pub adds: Vec<OffsetDateTime>,
    /// Whether it gives each bar twice.
    pub repeats: bool,
    /// When it is asked: the volume of the bar still open then is half of what it ends with. None
    /// for a source whose bars are all whole.
    pub asked_at: Option<OffsetDateTime>,
}

impl FakePair {
    pub fn listed_at(listed_at: OffsetDateTime) -> Self {
        Self {
            listed_at,
            lacks: Vec::new(),
            refuses: Vec::new(),
            fails: Vec::new(),
            adds: Vec::new(),
            repeats: false,
            asked_at: None,
        }
    }

    fn bar(&self, interval: BarInterval, start: OffsetDateTime) -> Bar {
        let bar = sample_bar(interval, start);
        if self
            .asked_at
            .is_none_or(|now| start + interval.duration() <= now)
        {
            return bar;
        }
        let half = BarFigures {
            volume: MarketNumber::new(Decimal::new(5, 1)).expect("a half is a volume"),
            ..bar.figures()
        };
        Bar::new(interval, start, half).expect("the prices are still a bar's")
    }

    fn bars(&self, page: BarPage) -> SourceBars {
        let (mut bars, mut refused) = (Vec::new(), Vec::new());
        let mut start = page.end;
        while start >= self.listed_at && bars.len() + refused.len() < page.limit as usize {
            if self.refuses.contains(&start) {
                refused.push(start);
            } else if !self.lacks.contains(&start) {
                bars.push(self.bar(page.interval, start));
            }
            start -= page.interval.duration();
        }
        bars.extend(
            self.adds
                .iter()
                .map(|&start| self.bar(page.interval, start)),
        );
        if self.repeats {
            bars.extend(bars.clone());
        }
        SourceBars::Found { bars, refused }
    }
}

/// A source that knows the pairs it is given, and keeps every request for bars.
#[derive(Debug, Default)]
pub struct FakeSource {
    pairs: HashMap<String, FakePair>,
    pub ticker: SourceTicker,
    /// What each connection brings before the source closes it.
    pub trades: Vec<StreamedTrade>,
    requests: Mutex<Vec<(String, BarPage)>>,
    pub outage: Outage,
}

impl FakeSource {
    pub fn with<'a>(pairs: impl IntoIterator<Item = (&'a str, FakePair)>) -> Self {
        Self {
            pairs: pairs
                .into_iter()
                .map(|(name, pair)| (name.to_owned(), pair))
                .collect(),
            ..Self::default()
        }
    }

    pub fn requests(&self) -> Vec<(String, BarPage)> {
        lock(&self.requests).clone()
    }

    fn check(&self) -> Result<(), MarketsError> {
        self.outage.check().map_err(|_| failed())
    }
}

fn failed() -> MarketsError {
    MarketsError::SourceFailed(Box::new(Down))
}

#[async_trait]
impl MarketSource for FakeSource {
    async fn ticker(&self) -> Result<SourceTicker, MarketsError> {
        self.check()?;
        Ok(self.ticker.clone())
    }

    async fn bars(&self, pair: &str, page: BarPage) -> Result<SourceBars, MarketsError> {
        wait_once().await;
        self.check()?;
        lock(&self.requests).push((pair.to_owned(), page));
        match self.pairs.get(pair) {
            None => Ok(SourceBars::PairUnknown),
            Some(known) if known.fails.contains(&page.interval) => Err(failed()),
            Some(known) => Ok(known.bars(page)),
        }
    }

    async fn connect(&self, _pairs: &[String]) -> Result<Box<dyn TradeStream>, MarketsError> {
        self.check()?;
        Ok(Box::new(FakeStream(self.trades.clone().into())))
    }
}

struct FakeStream(VecDeque<StreamedTrade>);

#[async_trait]
impl TradeStream for FakeStream {
    async fn next(&mut self) -> Result<Option<StreamedTrade>, MarketsError> {
        Ok(self.0.pop_front())
    }
}

/// A bar whose four prices are the hour of its start in UTC, plus 1, and whose volume is 1: so a
/// day built from hours has as its volume how many they were.
pub fn sample_bar(interval: BarInterval, starts_at: OffsetDateTime) -> Bar {
    let price = MarketPrice::new(Decimal::from(starts_at.hour()) + Decimal::ONE)
        .expect("a sample's price is a price");
    let figures = BarFigures {
        open: price,
        high: price,
        low: price,
        close: price,
        volume: MarketNumber::new(Decimal::ONE).expect("1 is a volume"),
    };
    Bar::new(interval, starts_at, figures).expect("four equal prices make a bar")
}

/// A quote of the instrument at a price, its other figures the same for every sample.
pub fn sample_quote(instrument: InstrumentId, price: u32, at: OffsetDateTime) -> MarketQuote {
    let number =
        |value: u32| MarketNumber::new(value.into()).expect("a sample's figure is a number");
    MarketQuote {
        instrument,
        price: MarketPrice::new(price.into()).expect("a sample's price is a price"),
        change_24h: MarketChange::new(Decimal::ONE).expect("1 is a percent"),
        high_24h: number(1_000),
        low_24h: number(1),
        volume_24h: number(10),
        quote_volume_24h: number(500),
        at,
    }
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;
    use crate::application::tests::assert_code;
    use crate::domain::trade::Trade;

    const AT: OffsetDateTime = datetime!(2026-12-21 15:00 UTC);

    #[tokio::test]
    async fn a_key_given_twice_refuses_the_write_whole() {
        let instrument = InstrumentId::generate();
        let given = InstrumentBar {
            instrument,
            bar: sample_bar(BarInterval::Hour, AT),
        };
        let (bars, quotes) = (FakeBars::default(), FakeQuotes::default());
        assert_code(bars.save(&[given, given]).await, MarketsError::UNAVAILABLE);
        assert_eq!(bars.of(instrument, BarInterval::Hour), []);
        let quote = sample_quote(instrument, 5, AT);
        let twice = quotes.save(&[quote, quote]).await;
        assert_code(twice, MarketsError::UNAVAILABLE);
        assert_eq!(quotes.of(instrument), None);
    }

    #[tokio::test]
    async fn a_connection_brings_its_trades_then_closes_and_none_opens_in_an_outage() {
        let trade = StreamedTrade::Trade(Trade::read("btcusd", "5", "1", AT).unwrap());
        let source = FakeSource {
            trades: vec![trade.clone()],
            ..FakeSource::default()
        };
        let mut connection = source.connect(&["btcusd".to_owned()]).await.unwrap();
        assert_eq!(connection.next().await.unwrap(), Some(trade));
        assert_eq!(connection.next().await.unwrap(), None);
        source.outage.set(true);
        let refused = source.connect(&[]).await.map(|_| ());
        assert_code(refused, MarketsError::SOURCE_FAILED);
    }
}
