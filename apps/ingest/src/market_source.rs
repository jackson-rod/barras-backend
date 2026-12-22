//! The bridge from markets' `MarketSource` to Bitstamp's providers (BAR-34 plan S3, S11): it reads
//! the source's texts into the domain's numbers, and names what a number of it was refused for.

use async_trait::async_trait;
use barras_adapter_providers::{
    BitstampBar, BitstampBars, BitstampRest, BitstampStep, BitstampStream, BitstampTicker,
    BitstampTickers, BitstampTrade, BitstampTrades, ProviderError,
};
use barras_markets::domain::bar::{Bar, BarError, BarFigures};
use barras_markets::domain::bar_coverage::BarPage;
use barras_markets::domain::bar_interval::BarInterval;
use barras_markets::domain::errors::MarketsError;
use barras_markets::domain::market_number::{MarketNumber, MarketNumberError, MarketPrice};
use barras_markets::domain::ticker_entry::{TickerEntry, TickerTexts};
use barras_markets::domain::trade::Trade;
use barras_markets::ports::{MarketSource, SourceBars, SourceTicker, StreamedTrade, TradeStream};
use time::OffsetDateTime;

/// Bitstamp, by its REST API and its websocket. The API's requests are paced by the provider, so
/// each caller that must not wait for another's holds one of its own (BAR-34 plan S8).
pub struct BitstampSource {
    rest: BitstampRest,
    stream: BitstampStream,
}

impl BitstampSource {
    pub fn new(rest: BitstampRest, stream: BitstampStream) -> Self {
        Self { rest, stream }
    }
}

fn failed(error: ProviderError) -> MarketsError {
    MarketsError::SourceFailed(Box::new(error))
}

#[async_trait]
impl MarketSource for BitstampSource {
    async fn ticker(&self) -> Result<SourceTicker, MarketsError> {
        Ok(ticker_of(self.rest.ticker().await.map_err(failed)?))
    }

    async fn bars(&self, pair: &str, page: BarPage) -> Result<SourceBars, MarketsError> {
        let step = match page.interval {
            BarInterval::Minute => BitstampStep::Minute,
            BarInterval::Hour => BitstampStep::Hour,
            // Its own days start at midnight in UTC, so the domain builds Bogotá's from hours, and
            // asks for no page of days (BAR-34 plan R5).
            BarInterval::Day => {
                return Err(MarketsError::SourceFailed(
                    "the source has no bars of a Bogotá day".into(),
                ));
            }
        };
        let answer = self.rest.bars(pair, step, page.end, page.limit).await;
        Ok(match answer.map_err(failed)? {
            BitstampBars::PairUnknown => SourceBars::PairUnknown,
            BitstampBars::Found { bars, refused } => bars_of(page.interval, &bars, refused),
        })
    }

    async fn connect(&self, pairs: &[String]) -> Result<Box<dyn TradeStream>, MarketsError> {
        let trades = self.stream.connect(pairs).await.map_err(failed)?;
        Ok(Box::new(Connection(trades)))
    }
}

struct Connection(BitstampTrades);

#[async_trait]
impl TradeStream for Connection {
    async fn next(&mut self) -> Result<Option<StreamedTrade>, MarketsError> {
        let trade = self.0.next().await.map_err(failed)?;
        Ok(trade.map(|trade| streamed(&trade)))
    }
}

fn streamed(trade: &BitstampTrade) -> StreamedTrade {
    match Trade::read(&trade.pair, &trade.price, &trade.amount, trade.at) {
        Ok(trade) => StreamedTrade::Trade(trade),
        Err(_) => StreamedTrade::Refused {
            pair: trade.pair.clone(),
        },
    }
}

/// The entries whose numbers are read, with the pairs refused already and those of the others.
fn ticker_of(read: BitstampTickers) -> SourceTicker {
    let mut ticker = SourceTicker {
        entries: Vec::new(),
        refused: read.refused,
    };
    for line in read.lines {
        match entry_of(&line) {
            Ok(entry) => ticker.entries.push(entry),
            Err(_) => ticker.refused.push(line.pair),
        }
    }
    ticker
}

fn entry_of(line: &BitstampTicker) -> Result<TickerEntry, MarketNumberError> {
    let texts = TickerTexts {
        last: &line.last,
        open_24h: &line.open_24h,
        high_24h: &line.high_24h,
        low_24h: &line.low_24h,
        volume_24h: &line.volume_24h,
        vwap_24h: &line.vwap_24h,
    };
    TickerEntry::read(&line.pair, texts, line.at)
}

/// The bars whose numbers are read, with the starts of those `refused` already and of the others.
fn bars_of(
    interval: BarInterval,
    found: &[BitstampBar],
    mut refused: Vec<OffsetDateTime>,
) -> SourceBars {
    let mut bars = Vec::new();
    for bar in found {
        match bar_of(interval, bar) {
            Ok(bar) => bars.push(bar),
            Err(_) => refused.push(bar.starts_at),
        }
    }
    SourceBars::Found { bars, refused }
}

fn bar_of(interval: BarInterval, bar: &BitstampBar) -> Result<Bar, BarError> {
    let figures = BarFigures {
        open: MarketPrice::parse(&bar.open)?,
        high: MarketPrice::parse(&bar.high)?,
        low: MarketPrice::parse(&bar.low)?,
        close: MarketPrice::parse(&bar.close)?,
        volume: MarketNumber::parse(&bar.volume)?,
    };
    Bar::new(interval, bar.starts_at, figures)
}

#[cfg(test)]
mod tests {
    use barras_adapter_http::Metrics;
    use barras_adapter_providers::{
        ClientSettings, ProviderMetrics, SourceUrl, StreamSettings, StreamUrl, UserAgent,
    };
    use barras_kernel::AppError;
    use barras_testkit::{RecordedStream, SeedFolder};
    use serde_json::{Value, json};
    use time::macros::datetime;

    use super::*;
    use crate::SERVICE;
    use crate::tests::support::logged;

    const AT: OffsetDateTime = datetime!(2026-12-21 15:00 UTC);

    fn line() -> BitstampTicker {
        BitstampTicker {
            pair: "btcusd".to_owned(),
            last: "88250.50".to_owned(),
            open_24h: "88000".to_owned(),
            high_24h: "89000".to_owned(),
            low_24h: "87000".to_owned(),
            volume_24h: "12.5".to_owned(),
            vwap_24h: "88100".to_owned(),
            at: AT,
        }
    }

    fn bar() -> BitstampBar {
        BitstampBar {
            starts_at: AT,
            open: "2".to_owned(),
            high: "4".to_owned(),
            low: "1".to_owned(),
            close: "3".to_owned(),
            volume: "0".to_owned(),
        }
    }

    fn price(text: &str) -> MarketPrice {
        MarketPrice::parse(text).unwrap()
    }

    fn number(text: &str) -> MarketNumber {
        MarketNumber::parse(text).unwrap()
    }

    #[test]
    fn a_line_of_the_ticker_is_read_figure_by_figure_and_refused_whole() {
        assert_eq!(
            entry_of(&line()).unwrap(),
            TickerEntry {
                pair: "btcusd".to_owned(),
                last: price("88250.5"),
                open_24h: price("88000"),
                high_24h: number("89000"),
                low_24h: number("87000"),
                volume_24h: number("12.5"),
                vwap_24h: number("88100"),
                at: AT,
            }
        );
        let refused = BitstampTicker {
            open_24h: "0".to_owned(),
            ..line()
        };
        assert!(entry_of(&refused).is_err());
    }

    #[test]
    fn a_bar_is_read_figure_by_figure_and_refused_when_a_number_or_their_order_is() {
        let read = bar_of(BarInterval::Hour, &bar()).unwrap();

        assert_eq!(read.interval(), BarInterval::Hour);
        assert_eq!(read.starts_at(), AT);
        let figures = read.figures();
        assert_eq!(
            [figures.open, figures.high, figures.low, figures.close],
            [price("2"), price("4"), price("1"), price("3")]
        );
        assert_eq!(figures.volume, number("0"));
        for refused in [
            BitstampBar {
                volume: "-1".to_owned(),
                ..bar()
            },
            BitstampBar {
                low: "3".to_owned(),
                ..bar()
            },
        ] {
            assert!(bar_of(BarInterval::Hour, &refused).is_err());
        }
    }

    #[test]
    fn a_trade_is_read_or_names_the_pair_it_was_refused_for() {
        let trade = BitstampTrade {
            pair: "btcusd".to_owned(),
            price: "88250.50".to_owned(),
            amount: "0.10".to_owned(),
            at: AT,
        };
        assert_eq!(
            streamed(&trade),
            StreamedTrade::Trade(Trade {
                pair: "btcusd".to_owned(),
                price: price("88250.5"),
                amount: number("0.1"),
                at: AT,
            })
        );
        let refused = BitstampTrade {
            price: "1e5".to_owned(),
            ..trade
        };
        assert_eq!(
            streamed(&refused),
            StreamedTrade::Refused {
                pair: "btcusd".to_owned()
            }
        );
    }

    #[test]
    fn a_ticker_names_the_pairs_refused_by_the_provider_and_those_refused_here() {
        let broken = BitstampTicker {
            pair: "ethusd".to_owned(),
            last: "-1".to_owned(),
            ..line()
        };

        let read = ticker_of(BitstampTickers {
            lines: vec![line(), broken],
            refused: vec!["solusd".to_owned()],
        });

        let pairs: Vec<&str> = read.entries.iter().map(|one| one.pair.as_str()).collect();
        assert_eq!(pairs, ["btcusd"]);
        assert_eq!(read.refused, ["solusd", "ethusd"]);
    }

    #[test]
    fn a_page_names_the_bars_refused_by_the_provider_and_those_refused_here() {
        let broken = BitstampBar {
            volume: "-1".to_owned(),
            ..bar()
        };
        let before = AT - time::Duration::HOUR;

        let read = bars_of(BarInterval::Hour, &[bar(), broken], vec![before]);

        let bars = vec![bar_of(BarInterval::Hour, &bar()).unwrap()];
        let refused = vec![before, AT];
        assert_eq!(read, SourceBars::Found { bars, refused });
    }

    #[tokio::test]
    async fn a_connection_brings_its_trades_and_its_failure_and_says_the_source_s_errors_once() {
        let error = r#"{"event":"bts:error","channel":"","data":{"code":null}}"#;
        let trade = json!({
            "event": "trade",
            "channel": "live_trades_btcusd",
            "data": {
                "price_str": "5", "amount_str": "1",
                "microtimestamp": "1797865651250000"
            }
        });
        let subscribed =
            json!({ "event": "bts:subscribe", "data": { "channel": "live_trades_btcusd" } });
        let steps: Vec<Value> = vec![
            json!({ "expect": subscribed }),
            json!({ "send": error }),
            json!({ "send": error }),
            json!({ "send": trade.to_string() }),
        ];
        let played = json!({ "steps": steps, "end": "drop" });
        let recording = json!({
            "origin": "Written by this test.",
            "connections": [played, played],
        });
        let folder = SeedFolder::new(std::env::temp_dir(), "market-source")
            .with("recording.json", recording.to_string());
        let stream = RecordedStream::start(folder.path().join("recording.json")).await;
        let source = source_at(stream.url());

        let (_, _, lines) = logged(async {
            for _ in 0..2 {
                let mut trades = source.connect(&["btcusd".to_owned()]).await.unwrap();
                let first = trades.next().await.unwrap();
                assert!(matches!(first, Some(StreamedTrade::Trade(_))), "{first:?}");
                let error = trades.next().await.unwrap_err();
                assert_eq!(error.code(), "MARKET_SOURCE_FAILED");
            }
        })
        .await;

        let said = lines
            .iter()
            .filter(|line| line["fields"]["code"] == "MARKET_STREAM_ERROR");
        // Once for each connection.
        assert_eq!(said.count(), 2, "{lines:?}");
    }

    /// The source whose stream is at `stream`. Nothing listens at port 9, where its API is: a
    /// request would fail with a cause of its own, seconds later.
    fn source_at(stream: &str) -> BitstampSource {
        let metrics = Metrics::new(SERVICE).unwrap();
        let metrics = ProviderMetrics::register(metrics.registry()).unwrap();
        BitstampSource::new(
            BitstampRest::new(
                &SourceUrl::parse("http://127.0.0.1:9").unwrap(),
                &UserAgent::new(SERVICE.name, SERVICE.version).unwrap(),
                ClientSettings::default(),
                &metrics,
            )
            .unwrap(),
            BitstampStream::new(
                &StreamUrl::parse(stream).unwrap(),
                StreamSettings::default(),
                &metrics,
            )
            .unwrap(),
        )
    }

    #[tokio::test]
    async fn a_page_of_days_is_a_failure_and_no_request() {
        let source = source_at("ws://127.0.0.1:9");
        let page = BarPage {
            interval: BarInterval::Day,
            end: AT,
            limit: 1,
        };

        let error = source.bars("btcusd", page).await.unwrap_err();

        assert_eq!(error.code(), "MARKET_SOURCE_FAILED");
        assert_eq!(
            barras_bootstrap::with_sources(&error),
            "the source of the market data failed: the source has no bars of a Bogotá day"
        );
    }
}
