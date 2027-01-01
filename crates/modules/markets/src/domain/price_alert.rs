//! `PriceAlert`: what a person on Pro asks to be told, that an instrument reached a price (BAR-53
//! spec §3.11; BAR-57 plan R3, R4). It fires once and rests until they turn it on again.

use std::cmp::Ordering;

use barras_kernel::claim::{ClaimId, DELETED_LIMIT};
use barras_kernel::fixed_code::FixedCode;
use barras_kernel::{InstrumentId, define_id};
use thiserror::Error;
use time::{Duration, OffsetDateTime};

use super::claim::{Content, RecordKind};
use super::errors::MarketsError;
use super::instrument::Instrument;
use super::market_listing::QuotedInstrument;
use super::market_number::MarketPrice;

/// The most alerts of a person that wait at once.
pub const WAITING_ALERT_LIMIT: usize = 50;

/// The most alerts a person keeps, the fired ones among them: the list answers them all, with no
/// cursor.
pub const ALERT_LIMIT: usize = 200;

/// How old a quote may be to tell which way a price would be reached. The feed gives one of every
/// pair each 30 seconds, so an older one means that it stopped.
const QUOTE_GOOD_FOR: Duration = Duration::minutes(15);

define_id!(
    /// Identifies a price alert.
    PriceAlertId
);

impl From<PriceAlertId> for ClaimId {
    fn from(id: PriceAlertId) -> Self {
        Self::from_uuid(id.as_uuid())
    }
}

/// Which way the price of an alert is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlertDirection {
    /// The instrument must rise to it.
    Above,
    /// The instrument must fall to it.
    Below,
}

impl FixedCode for AlertDirection {
    const ALL: &'static [Self] = &[Self::Above, Self::Below];

    fn code(self) -> &'static str {
        match self {
            Self::Above => "above",
            Self::Below => "below",
        }
    }
}

/// Whether an alert waits for its price or has told of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlertState {
    Waiting,
    /// It rests, until the person turns it on again.
    Fired,
}

impl FixedCode for AlertState {
    const ALL: &'static [Self] = &[Self::Waiting, Self::Fired];

    fn code(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Fired => "fired",
        }
    }
}

/// The price of an alert, in the currency of its instrument, and which way it is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlertLevel {
    pub price: MarketPrice,
    pub direction: AlertDirection,
}

/// What a person asks to be told of, as they say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriceAsked {
    pub instrument: InstrumentId,
    pub price: MarketPrice,
}

impl PriceAsked {
    /// The alert as sent, by which a repeat is told. A test pins its text: written another way, it
    /// would refuse the honest repeat of an alert that was made before.
    pub fn content(&self) -> Content {
        Content::of(RecordKind::PriceAlert)
            .field("instrument", self.instrument)
            .field("price", self.price.decimal().normalize())
    }
}

/// An alert to make, once its price was judged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPriceAlert {
    pub instrument: Instrument,
    pub level: AlertLevel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceAlert {
    pub id: PriceAlertId,
    /// It never changes.
    pub instrument: Instrument,
    pub level: AlertLevel,
    /// When it fired since it was last turned on; none while it waits.
    pub fired_at: Option<OffsetDateTime>,
}

impl PriceAlert {
    pub fn state(&self) -> AlertState {
        match self.fired_at {
            None => AlertState::Waiting,
            Some(_) => AlertState::Fired,
        }
    }
}

/// Why nothing tells which way a price would be reached, for the logs alone.
#[derive(Debug, Error)]
#[error("the instrument has no quote of the last 15 minutes")]
struct NoRecentQuote;

/// Which way `price` would be reached from where the instrument is at `now`. What has a live price
/// is a listed instrument that a source of ours prices.
pub fn judge(
    market: &QuotedInstrument,
    price: MarketPrice,
    now: OffsetDateTime,
) -> Result<AlertLevel, MarketsError> {
    if market.delisted_at.is_some() || market.source.is_none() {
        return Err(MarketsError::AlertNotAvailable);
    }
    let recent = market.quote.filter(|quote| now - quote.at < QUOTE_GOOD_FOR);
    let quote = recent.ok_or_else(|| MarketsError::Unavailable(Box::new(NoRecentQuote)))?;
    let direction = match price.decimal().cmp(&quote.price.decimal()) {
        Ordering::Greater => AlertDirection::Above,
        Ordering::Less => AlertDirection::Below,
        Ordering::Equal => return Err(MarketsError::AlertAlreadyReached),
    };
    Ok(AlertLevel { price, direction })
}

/// What a person has when they make an alert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlertCounts {
    pub waiting: usize,
    /// The fired ones included.
    pub kept: usize,
    /// The records they deleted whose ids are still guarded.
    pub deleted: usize,
}

/// Whether a person makes another alert, which waits.
pub fn may_add(counts: AlertCounts) -> Result<(), MarketsError> {
    if counts.kept >= ALERT_LIMIT || counts.deleted >= DELETED_LIMIT {
        return Err(MarketsError::AlertLimitReached);
    }
    may_wait(counts.waiting)
}

/// Whether one more alert of a person waits beside the `others` that do.
pub fn may_wait(others: usize) -> Result<(), MarketsError> {
    if others >= WAITING_ALERT_LIMIT {
        return Err(MarketsError::AlertLimitReached);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use barras_kernel::AppError;
    use barras_kernel::fixed_code::assert_catalog;
    use time::macros::datetime;

    use super::*;
    use crate::domain::instrument_class::InstrumentClass::Crypto;
    use crate::testing::{FAKE_SOURCE, sample, sample_quote};

    const NOW: OffsetDateTime = datetime!(2027-01-01 12:00 UTC);

    fn price(text: &str) -> MarketPrice {
        MarketPrice::parse(text).unwrap()
    }

    /// A crypto at 100 dollars since `age` ago.
    fn market(age: Duration) -> QuotedInstrument {
        let instrument = sample("BTC-USD", "Bitcoin", Crypto);
        QuotedInstrument {
            delisted_at: None,
            source: Some(FAKE_SOURCE.to_owned()),
            quote: Some(sample_quote(instrument.id, 100, NOW - age)),
            instrument,
        }
    }

    fn code(market: &QuotedInstrument, text: &str) -> &'static str {
        judge(market, price(text), NOW).unwrap_err().code()
    }

    #[test]
    fn the_codes_are_these() {
        assert_catalog::<AlertDirection>(&["above", "below"], "up");
        assert_catalog::<AlertState>(&["waiting", "fired"], "on");
    }

    #[test]
    fn the_quote_says_which_way_the_price_is_reached() {
        let market = market(Duration::ZERO);
        for (text, direction) in [
            ("100.01", AlertDirection::Above),
            ("99.99", AlertDirection::Below),
        ] {
            let level = judge(&market, price(text), NOW).unwrap();
            assert_eq!((level.price, level.direction), (price(text), direction));
        }
        assert_eq!(code(&market, "100.00"), "ALERT_ALREADY_REACHED");
    }

    #[test]
    fn only_a_listed_instrument_that_a_source_prices_has_an_alert() {
        let delisted = QuotedInstrument {
            delisted_at: Some(NOW),
            ..market(Duration::ZERO)
        };
        let unpriced = QuotedInstrument {
            source: None,
            quote: None,
            ..market(Duration::ZERO)
        };
        for market in [delisted, unpriced] {
            assert_eq!(code(&market, "101"), "ALERT_NOT_AVAILABLE");
        }
    }

    #[test]
    fn a_quote_15_minutes_old_or_none_tells_nothing() {
        let good = market(Duration::minutes(15) - Duration::SECOND);
        assert!(judge(&good, price("101"), NOW).is_ok());
        let none = QuotedInstrument {
            quote: None,
            ..market(Duration::ZERO)
        };
        for market in [market(Duration::minutes(15)), none] {
            assert_eq!(code(&market, "101"), "MARKETS_UNAVAILABLE");
        }
    }

    #[test]
    fn a_person_has_50_waiting_and_200_in_all() {
        let counts = AlertCounts {
            waiting: 49,
            kept: 199,
            deleted: DELETED_LIMIT - 1,
        };
        assert!(may_add(counts).is_ok());
        for past in [
            AlertCounts {
                waiting: 50,
                ..counts
            },
            AlertCounts {
                kept: 200,
                ..counts
            },
            AlertCounts {
                deleted: DELETED_LIMIT,
                ..counts
            },
        ] {
            let refused = may_add(past).unwrap_err();
            assert_eq!(refused.code(), "ALERT_LIMIT_REACHED");
        }
    }

    #[test]
    fn an_alert_is_written_with_its_instrument_and_its_price_however_written() {
        let id = "01a28818-3aaf-72c3-88d2-bee735a927e1";
        for text in ["1500", "1500.00"] {
            let asked = PriceAsked {
                instrument: InstrumentId::parse(id).unwrap(),
                price: price(text),
            };
            assert_eq!(
                asked.content().as_str(),
                format!("record:11=price_alert\ninstrument:36={id}\nprice:4=1500\n")
            );
        }
    }
}
