//! `trend`: the instruments ranked by how much is happening to them, the same for everyone and
//! informative only (BAR-32 spec §3.11; ADR-0022).

use std::ops::Range;

use barras_kernel::{InstrumentId, bogota_date, bogota_midnight};
use rust_decimal::Decimal;
use thiserror::Error;
use time::{Duration, OffsetDateTime};

use super::market_change::MarketChange;
use super::market_listing::{MarketListing, QuotedInstrument};
use super::market_number::MarketNumber;
use super::symbol::Symbol;

/// How many instruments are the top: those the channel `trends` tells of, and a plan without
/// `AllSuggestions` sees.
pub const TOP: u32 = 8;

/// The percent a price moves in 24 hours, up or down, that is a reason.
const NOTABLE_MOVE: Decimal = Decimal::from_parts(5, 0, 0, false, 0);

/// The surge that is a reason: twice the volume of an average day.
const NOTABLE_SURGE: Decimal = Decimal::TWO;

/// How long a quote and a headline count for a ranking, and a ranking for its readers: each signal is
/// over the last 24 hours, so what is older says nothing of them (BAR-38 plan R12).
const CURRENT_FOR: Duration = Duration::DAY;

/// The fewest days an average volume is made of.
const FEWEST_DAYS: usize = 7;

/// A text that is no reason's code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a trend's reason is PRICE_UP, PRICE_DOWN, VOLUME_SURGE or IN_THE_NEWS")]
pub struct TrendReasonError;

/// What happened to an instrument, never what to do about it. Its codes, which the app words, are
/// in upper case, so it is no `FixedCode` of the kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrendReason {
    PriceUp,
    PriceDown,
    VolumeSurge,
    InTheNews,
}

impl TrendReason {
    /// Every reason, in the order a trend gives its own.
    pub const ALL: [Self; 4] = [
        Self::PriceUp,
        Self::PriceDown,
        Self::VolumeSurge,
        Self::InTheNews,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::PriceUp => "PRICE_UP",
            Self::PriceDown => "PRICE_DOWN",
            Self::VolumeSurge => "VOLUME_SURGE",
            Self::InTheNews => "IN_THE_NEWS",
        }
    }

    pub fn parse(code: &str) -> Result<Self, TrendReasonError> {
        Self::ALL
            .into_iter()
            .find(|reason| reason.code() == code)
            .ok_or(TrendReasonError)
    }
}

/// What an instrument's prices did over 24 hours, and what it traded in the days before them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrendActivity {
    pub instrument: InstrumentId,
    pub symbol: Symbol,
    pub change_24h: MarketChange,
    /// In the base, as the volumes of the days are (BAR-38 plan R1).
    pub volume_24h: MarketNumber,
    /// In dollars, as every instrument with a quote is priced (R4).
    pub quote_volume_24h: MarketNumber,
    /// The volume of each day of `surge_days` that has a bar, in any order.
    pub daily_volumes: Vec<MarketNumber>,
}

/// All that a score is made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrendSignals {
    pub activity: TrendActivity,
    /// How many headlines of the last 24 hours name the instrument.
    pub headlines: u32,
}

/// An instrument's place in a ranking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankedInstrument {
    pub instrument: InstrumentId,
    pub symbol: Symbol,
    /// From 1, each once.
    pub rank: u32,
    /// From 0 to 100.
    pub score: u8,
    /// In the order of `TrendReason::ALL`.
    pub reasons: Vec<TrendReason>,
}

/// Every instrument scored at an instant, the first of the ranking first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrendRanking {
    pub computed_at: OffsetDateTime,
    pub items: Vec<RankedInstrument>,
}

/// The top of a ranking, as the channel `trends` tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrendsTop {
    pub computed_at: OffsetDateTime,
    /// `TOP` at most.
    pub items: Vec<TopInstrument>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopInstrument {
    pub instrument: InstrumentId,
    pub symbol: Symbol,
    pub score: u8,
    pub rank: u32,
}

impl TrendRanking {
    pub fn top(&self) -> TrendsTop {
        let top = self.items.iter().take(TOP as usize);
        TrendsTop {
            computed_at: self.computed_at,
            items: top
                .map(|one| TopInstrument {
                    instrument: one.instrument,
                    symbol: one.symbol.clone(),
                    score: one.score,
                    rank: one.rank,
                })
                .collect(),
        }
    }
}

/// An instrument's trend, as the last run that ended well left it, however long ago.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trend {
    pub rank: u32,
    pub score: u8,
    /// In the order of `TrendReason::ALL`.
    pub reasons: Vec<TrendReason>,
    /// The same for every instrument of a ranking.
    pub computed_at: OffsetDateTime,
}

impl Trend {
    /// Whether its ranking is still one of the last 24 hours at `now`: an older one is none.
    pub fn is_current_at(&self, now: OffsetDateTime) -> bool {
        self.computed_at > current_after(now)
    }
}

/// An item of the list of trends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrendListing {
    pub listing: MarketListing,
    pub trend: Trend,
}

/// An instrument, listed or delisted, with its trend: none when the last ranking lacks it, or it
/// was delisted since.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrendingInstrument {
    pub market: QuotedInstrument,
    pub trend: Option<Trend>,
}

/// The time after which a quote, a headline or a ranking is one of the last 24 hours at `now`.
pub fn current_after(now: OffsetDateTime) -> OffsetDateTime {
    now - CURRENT_FOR
}

/// The start of the oldest hour whose ranking is kept, 400 days before the one of `now`.
pub fn oldest_hour_kept(now: OffsetDateTime) -> OffsetDateTime {
    now.truncate_to_hour() - Duration::days(400)
}

/// The instants at which the day bars of an average volume start: the 30 days of Bogotá from 31 to
/// 2 days before the one of `now`. Today's bar is partial, and yesterday's overlaps the 24 hours
/// compared with the average (R2).
pub fn surge_days(now: OffsetDateTime) -> Range<OffsetDateTime> {
    // Bogotá keeps one offset all year, so each of its days lasts 24 hours.
    let today = bogota_midnight(bogota_date(now));
    today - Duration::days(31)..today - Duration::DAY
}

/// Ranks the instruments, each given once, in any order: by score, then by quote volume, both the
/// greatest first, then by symbol.
///
/// Each signal is worth the share of the other instruments with less of it, ties counting half:
/// 40 points of the 100 for the move, 40 for the surge and 20 for the news. An instrument with no
/// other to compare with scores 50.
pub fn score(signals: Vec<TrendSignals>, computed_at: OffsetDateTime) -> TrendRanking {
    let measured: Vec<Measured> = signals.into_iter().map(Measured::of).collect();
    let others = measured.len().saturating_sub(1);
    let moves = Standings::among(measured.iter().map(|one| one.moved));
    let surges = Standings::among(measured.iter().map(|one| one.surge));
    let news = Standings::among(measured.iter().map(|one| one.headlines));
    let mut scored: Vec<(u8, Measured)> = measured
        .into_iter()
        .map(|one| {
            // The points of the signals are 40, 40 and 20; the standings count in halves.
            let points =
                20 * moves.of(one.moved) + 20 * surges.of(one.surge) + 10 * news.of(one.headlines);
            (rounded_share(points, others), one)
        })
        .collect();
    scored.sort_by(|(one_score, one), (other_score, other)| {
        let (one, other) = (&one.activity, &other.activity);
        other_score
            .cmp(one_score)
            .then(other.quote_volume_24h.cmp(&one.quote_volume_24h))
            .then_with(|| one.symbol.as_str().cmp(other.symbol.as_str()))
    });
    let items = (1..).zip(scored);
    TrendRanking {
        computed_at,
        items: items
            .map(|(rank, (score, one))| RankedInstrument {
                reasons: one.reasons(),
                instrument: one.activity.instrument,
                symbol: one.activity.symbol,
                rank,
                score,
            })
            .collect(),
    }
}

/// An instrument with its signals worked out, once for the score and the reasons alike.
struct Measured {
    activity: TrendActivity,
    /// How far the price moved, up or down, in percent.
    moved: Decimal,
    surge: Decimal,
    headlines: u32,
}

impl Measured {
    fn of(
        TrendSignals {
            activity,
            headlines,
        }: TrendSignals,
    ) -> Self {
        Self {
            moved: activity.change_24h.decimal().abs(),
            surge: surge(activity.volume_24h, &activity.daily_volumes),
            activity,
            headlines,
        }
    }

    fn reasons(&self) -> Vec<TrendReason> {
        TrendReason::ALL
            .into_iter()
            .filter(|reason| match reason {
                TrendReason::PriceUp => self.moves_notably() && !self.falls(),
                TrendReason::PriceDown => self.moves_notably() && self.falls(),
                TrendReason::VolumeSurge => self.surge >= NOTABLE_SURGE,
                TrendReason::InTheNews => self.headlines > 0,
            })
            .collect()
    }

    fn moves_notably(&self) -> bool {
        self.moved >= NOTABLE_MOVE
    }

    fn falls(&self) -> bool {
        self.activity.change_24h.decimal() < Decimal::ZERO
    }
}

/// How many times an average day's volume the one of 24 hours is, both in the base (R1): 1, as of
/// an instrument that trades as it always does, when too few days or none that traded tell.
fn surge(volume: MarketNumber, daily: &[MarketNumber]) -> Decimal {
    let traded: Decimal = daily.iter().map(|day| day.decimal()).sum();
    if daily.len() < FEWEST_DAYS || traded.is_zero() {
        return Decimal::ONE;
    }
    // The division comes last, so that only it can lose digits. What no decimal holds is past
    // every other surge.
    volume
        .decimal()
        .checked_mul(Decimal::from(daily.len()))
        .and_then(|volume| volume.checked_div(traded))
        .unwrap_or(Decimal::MAX)
}

/// The values of a signal, by which each is placed among the others.
struct Standings<T>(Vec<T>);

impl<T: Copy + Ord> Standings<T> {
    fn among(values: impl Iterator<Item = T>) -> Self {
        let mut sorted: Vec<T> = values.collect();
        sorted.sort_unstable();
        Self(sorted)
    }

    /// How many of the others have less than the value, one of these, in halves: 2 for each that
    /// has less and 1 for each that has as much (R3).
    fn of(&self, value: T) -> usize {
        let less = self.0.partition_point(|other| *other < value);
        let no_more = self.0.partition_point(|other| *other <= value);
        // The value itself is among those with no more.
        less + no_more - 1
    }
}

/// The points for each of the others, a half rounded up. In whole numbers, so that no float or
/// decimal decides a tie (R3).
fn rounded_share(points: usize, others: usize) -> u8 {
    if others == 0 {
        return 50;
    }
    let share = (2 * points + others) / (2 * others);
    share as u8 // 100 at most: `points` is at most 100 for each of the others
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::TrendReason::{InTheNews, PriceDown, PriceUp, VolumeSurge};
    use super::*;

    const NOW: OffsetDateTime = datetime!(2026-12-23 20:05 UTC);

    fn number(text: &str) -> MarketNumber {
        MarketNumber::parse(text).unwrap()
    }

    fn change(percent: &str) -> MarketChange {
        MarketChange::new(percent.parse().unwrap()).unwrap()
    }

    /// An instrument that nothing happened to: no move, the volume of an average day, no headline.
    fn quiet(symbol: &str) -> TrendSignals {
        TrendSignals {
            activity: TrendActivity {
                instrument: InstrumentId::generate(),
                symbol: Symbol::new(symbol).unwrap(),
                change_24h: change("0"),
                volume_24h: number("10"),
                quote_volume_24h: number("500"),
                daily_volumes: vec![number("10"); 30],
            },
            headlines: 0,
        }
    }

    /// The same instrument with the move, the volume over 24 hours and the headlines.
    fn with(symbol: &str, percent: &str, volume: &str, headlines: u32) -> TrendSignals {
        let mut signals = quiet(symbol);
        signals.activity.change_24h = change(percent);
        signals.activity.volume_24h = number(volume);
        signals.headlines = headlines;
        signals
    }

    /// Each symbol with its score, in the order of the ranking, whose ranks it checks.
    fn ranked(signals: Vec<TrendSignals>) -> Vec<(String, u8)> {
        let ranking = score(signals, NOW);
        assert_eq!(ranking.computed_at, NOW);
        let ranks: Vec<_> = ranking.items.iter().map(|one| one.rank).collect();
        assert_eq!(ranks, (1..).take(ranks.len()).collect::<Vec<_>>());
        let items = ranking.items.into_iter();
        items
            .map(|one| (one.symbol.as_str().to_owned(), one.score))
            .collect()
    }

    fn named<const N: usize>(ranking: [(&str, u8); N]) -> Vec<(String, u8)> {
        ranking
            .map(|(symbol, score)| (symbol.to_owned(), score))
            .to_vec()
    }

    fn reasons(signals: TrendSignals) -> Vec<TrendReason> {
        score(vec![signals], NOW).items.remove(0).reasons
    }

    #[test]
    fn a_lone_instrument_scores_50_and_none_makes_an_empty_ranking() {
        assert_eq!(ranked(vec![with("A", "9", "90", 3)]), named([("A", 50)]));
        assert_eq!(ranked(vec![]), []);
    }

    #[test]
    fn the_move_and_the_surge_weigh_40_and_the_news_20() {
        for (one, scores) in [
            (with("A", "1", "10", 0), [70, 30]),
            (with("A", "0", "11", 0), [70, 30]),
            (with("A", "0", "10", 1), [60, 40]),
            (with("A", "-1", "11", 1), [100, 0]),
        ] {
            let [first, second] = scores;
            let expected = named([("A", first), ("B", second)]);
            assert_eq!(ranked(vec![quiet("B"), one]), expected);
        }
    }

    #[test]
    fn a_fall_moves_as_much_as_a_rise_and_a_tie_counts_half() {
        // The moves alone differ: A and B tie above C, so each has 1.5 of the 2 others below.
        let signals = vec![
            with("A", "-3", "10", 0),
            with("B", "3", "10", 0),
            with("C", "2", "10", 0),
        ];
        assert_eq!(ranked(signals), named([("A", 60), ("B", 60), ("C", 30)]));
        let alike = ["A", "B", "C", "D"].map(quiet).to_vec();
        let expected = named([("A", 50), ("B", 50), ("C", 50), ("D", 50)]);
        assert_eq!(ranked(alike), expected);
    }

    #[test]
    fn a_score_in_the_middle_of_two_is_rounded_up() {
        // Of 8 others, A has none below it but one in the news: 100 × 0.2 × 1 ÷ 8 is 2.5.
        let mut signals = vec![with("A", "0", "10", 1), with("B", "1", "11", 0)];
        for (place, symbol) in ["C", "D", "E", "F", "G", "H", "I"].iter().enumerate() {
            let above = (place + 2).to_string();
            signals.push(with(symbol, &above, &format!("1{above}"), 2));
        }
        let ranking = ranked(signals);
        assert_eq!(ranking.last(), Some(&("A".to_owned(), 3)));
    }

    #[test]
    fn a_tie_goes_to_the_most_quote_volume_and_then_to_the_first_symbol() {
        let mut most = quiet("Z");
        // Past 9, so that volumes compared as texts would come out of order.
        most.activity.quote_volume_24h = number("1000");
        let given = vec![quiet("C"), quiet("B"), most, quiet("A")];
        let expected = named([("Z", 50), ("A", 50), ("B", 50), ("C", 50)]);
        assert_eq!(ranked(given), expected);
    }

    #[test]
    fn the_order_the_instruments_come_in_changes_nothing() {
        let mut signals = vec![
            with("A", "5", "10", 0),
            with("B", "-7", "30", 2),
            with("C", "5", "12", 1),
            quiet("D"),
            quiet("E"),
        ];
        let ranking = score(signals.clone(), NOW);
        assert_eq!(ranking.items.len(), 5);
        for _ in 0..signals.len() {
            signals.rotate_left(1);
            assert_eq!(score(signals.clone(), NOW), ranking);
        }
        signals.reverse();
        assert_eq!(score(signals, NOW), ranking);
    }

    #[test]
    fn each_reason_is_given_from_its_threshold_on_and_all_in_one_order() {
        for (signals, expected) in [
            (with("A", "5", "10", 0), vec![PriceUp]),
            (with("A", "4.99", "10", 0), vec![]),
            (with("A", "-5", "10", 0), vec![PriceDown]),
            (with("A", "-4.99", "10", 0), vec![]),
            (with("A", "0", "20", 0), vec![VolumeSurge]),
            (with("A", "0", "19.999999999999999999", 0), vec![]),
            (with("A", "0", "10", 1), vec![InTheNews]),
            (
                with("A", "-80", "90", 4),
                vec![PriceDown, VolumeSurge, InTheNews],
            ),
        ] {
            assert_eq!(reasons(signals.clone()), expected, "{signals:?}");
        }
    }

    #[test]
    fn a_surge_needs_7_days_and_an_average_over_zero() {
        let over = |days: Vec<MarketNumber>| {
            let mut signals = with("A", "0", "20", 0);
            signals.activity.daily_volumes = days;
            reasons(signals)
        };
        assert_eq!(over(vec![number("1"); 6]), []);
        assert_eq!(over(vec![number("1"); 7]), [VolumeSurge]);
        assert_eq!(over(vec![number("0"); 30]), []);
        // The average, not the sum nor the last: 6 days of 1 and one of 64 make 10.
        let mut uneven = vec![number("1"); 6];
        uneven.push(number("64"));
        assert_eq!(over(uneven.clone()), [VolumeSurge]);
        uneven[6] = number("65");
        assert_eq!(over(uneven), []);
    }

    #[test]
    fn a_surge_past_what_a_decimal_holds_is_the_greatest() {
        let mut signals = with("A", "0", "999999999999999999", 0);
        signals.activity.daily_volumes = vec![number("0.000000000000000001"); 7];
        let ranking = ranked(vec![signals, with("B", "0", "9000", 0)]);
        assert_eq!(ranking, named([("A", 70), ("B", 30)]));
    }

    #[test]
    fn the_days_of_a_surge_are_the_30_whole_ones_before_the_24_hours() {
        let days = datetime!(2026-11-22 05:00 UTC)..datetime!(2026-12-22 05:00 UTC);
        assert_eq!(surge_days(NOW), days);
        // At 04:59 UTC it is still the 23rd in Bogotá.
        assert_eq!(surge_days(datetime!(2026-12-24 04:59 UTC)), days);
        assert_eq!(days.end - days.start, Duration::days(30));
        // The last of them ends before the 24 hours begin, at the day's first instant too.
        let midnight = datetime!(2026-12-23 05:00 UTC);
        assert_eq!(surge_days(midnight).end, midnight - Duration::DAY);
    }

    #[test]
    fn the_top_is_the_8_first_of_the_ranking() {
        let symbols = ["A", "B", "C", "D", "E", "F", "G", "H", "I"];
        let ranking = score(symbols.map(quiet).to_vec(), NOW);
        let top = ranking.top();
        assert_eq!(top.computed_at, NOW);
        assert_eq!(top.items.len(), 8);
        for (top, ranked) in top.items.iter().zip(&ranking.items) {
            assert_eq!(
                (top.instrument, &top.symbol, top.score, top.rank),
                (ranked.instrument, &ranked.symbol, ranked.score, ranked.rank)
            );
        }
        assert_eq!(score(vec![quiet("A")], NOW).top().items.len(), 1);
    }

    #[test]
    fn its_reasons_codes_are_these_in_this_order() {
        let codes = TrendReason::ALL.map(TrendReason::code);
        assert_eq!(
            codes,
            ["PRICE_UP", "PRICE_DOWN", "VOLUME_SURGE", "IN_THE_NEWS"]
        );
        assert_eq!(codes.map(TrendReason::parse), TrendReason::ALL.map(Ok));
        assert_eq!(TrendReason::parse("price_up"), Err(TrendReasonError));
    }
}
