//! `ExtremePrice`: the highest or the lowest price of the trades since a time that is not known yet,
//! that of the ticker's next read (BAR-34 plan R2, S2).

use time::OffsetDateTime;

use super::market_number::MarketPrice;

/// The most trades kept. The ticker is read every 30 seconds, and only a run of ever lower prices,
/// or ever higher ones, keeps each of its trades; this holds one that lasts between two reads.
const MOST_KEPT: usize = 64;

/// The trades that may still be the extreme of those since the ticker's next read, which can be
/// older than they are: the oldest first, each more extreme than every later one.
#[derive(Debug, Clone)]
pub(super) struct ExtremePrice {
    /// Whether the first price is as extreme as the second, or more.
    reaches: fn(MarketPrice, MarketPrice) -> bool,
    trades: Vec<PriceAt>,
}

#[derive(Debug, Clone, Copy)]
struct PriceAt {
    price: MarketPrice,
    at: OffsetDateTime,
}

impl ExtremePrice {
    pub(super) fn highest() -> Self {
        Self::by(|one, other| one >= other)
    }

    pub(super) fn lowest() -> Self {
        Self::by(|one, other| one <= other)
    }

    fn by(reaches: fn(MarketPrice, MarketPrice) -> bool) -> Self {
        Self {
            reaches,
            trades: Vec::new(),
        }
    }

    /// Takes a trade, in any order. Past `MOST_KEPT` the oldest one takes the time of the next, whose
    /// place it takes: it may then outlive a read of the ticker by a little, and the ticker's own
    /// extreme of 24 hours holds its price already.
    pub(super) fn take(&mut self, price: MarketPrice, at: OffsetDateTime) {
        let reaches = self.reaches;
        let is_passed = |by: &PriceAt| by.at >= at && reaches(by.price, price);
        if self.trades.iter().any(is_passed) {
            return;
        }
        self.trades
            .retain(|kept| kept.at > at || !reaches(price, kept.price));
        self.trades.push(PriceAt { price, at });
        self.trades.sort_by_key(|kept| kept.at);
        if self.trades.len() > MOST_KEPT {
            let oldest = self.trades.remove(0);
            self.trades[0].price = oldest.price;
        }
    }

    /// Forgets the trades before `at`, which the ticker read then tells.
    pub(super) fn forget_before(&mut self, at: OffsetDateTime) {
        self.trades.retain(|kept| kept.at >= at);
    }

    /// The extreme of the trades kept; none when none is.
    pub(super) fn price(&self) -> Option<MarketPrice> {
        self.trades.first().map(|oldest| oldest.price)
    }
}

#[cfg(test)]
mod tests {
    use time::Duration;
    use time::macros::datetime;

    use super::*;

    fn at(seconds: i64) -> OffsetDateTime {
        datetime!(2026-12-21 15:00 UTC) + Duration::seconds(seconds)
    }

    fn price(units: i64) -> MarketPrice {
        MarketPrice::new(units.into()).unwrap()
    }

    /// The extreme once these trades, each a price and its second, were taken.
    fn after(mut extreme: ExtremePrice, trades: &[(i64, i64)]) -> ExtremePrice {
        for &(units, seconds) in trades {
            extreme.take(price(units), at(seconds));
        }
        extreme
    }

    /// The prices kept, each with its second.
    fn kept(extreme: &ExtremePrice) -> Vec<(i64, i64)> {
        let units = |price: MarketPrice| i64::try_from(price.decimal()).unwrap();
        extreme
            .trades
            .iter()
            .map(|trade| (units(trade.price), (trade.at - at(0)).whole_seconds()))
            .collect()
    }

    #[test]
    fn a_trade_that_an_equal_or_later_one_passes_is_kept_no_more() {
        let trades = [(5, 1), (9, 2), (7, 3), (7, 4), (3, 5)];
        let highest = after(ExtremePrice::highest(), &trades);
        assert_eq!(kept(&highest), [(9, 2), (7, 4), (3, 5)]);
        assert_eq!(highest.price(), Some(price(9)));
        let lowest = after(ExtremePrice::lowest(), &trades);
        assert_eq!(kept(&lowest), [(3, 5)]);
        assert_eq!(ExtremePrice::lowest().price(), None);
        let equal = [(7, 3), (7, 4)];
        assert_eq!(kept(&after(ExtremePrice::highest(), &equal)), [(7, 4)]);
        assert_eq!(kept(&after(ExtremePrice::lowest(), &equal)), [(7, 4)]);
    }

    #[test]
    fn of_two_trades_of_one_time_the_more_extreme_is_kept_in_either_order() {
        for trades in [[(5, 1), (9, 1)], [(9, 1), (5, 1)]] {
            assert_eq!(kept(&after(ExtremePrice::highest(), &trades)), [(9, 1)]);
            assert_eq!(kept(&after(ExtremePrice::lowest(), &trades)), [(5, 1)]);
        }
    }

    #[test]
    fn a_trade_that_arrives_late_takes_its_place_by_its_time() {
        let trades = [(5, 12), (3, 13), (9, 5), (4, 6)];
        let mut highest = after(ExtremePrice::highest(), &trades);
        assert_eq!(kept(&highest), [(9, 5), (5, 12), (3, 13)]);
        highest.forget_before(at(12));
        assert_eq!(kept(&highest), [(5, 12), (3, 13)]);
        highest.forget_before(at(14));
        assert_eq!(highest.price(), None);
    }

    #[test]
    fn a_run_of_lower_prices_keeps_no_more_than_64_and_its_highest() {
        let falling: Vec<_> = (0..64).map(|second| (1_000 - second, second)).collect();
        let mut highest = after(ExtremePrice::highest(), &falling);
        assert_eq!(kept(&highest), falling);

        highest.take(price(900), at(64));

        assert_eq!(kept(&highest).len(), 64);
        // The oldest took the time of the second.
        assert_eq!(kept(&highest)[..2], [(1_000, 1), (998, 2)]);
        let long: Vec<_> = (0..10_000)
            .map(|second| (20_000 - second, second))
            .collect();
        let highest = after(ExtremePrice::highest(), &long);
        assert_eq!(
            (highest.trades.len(), highest.price()),
            (64, Some(price(20_000)))
        );
    }
}
