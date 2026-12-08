//! The channels a connection asks for (spec §6.4): `market:{symbol}`, at most 50 of them, and
//! `trends`. A connection is on its user's channel, `user:{id}`, by its token alone, and never
//! by asking. A frame that names a channel it cannot ask for, or that would go past the limit,
//! changes nothing.

use std::collections::{BTreeMap, BTreeSet};

use crate::events::RealtimeErrorCode;

/// The most market channels one connection may be on (spec §6.4).
pub(crate) const MOST_MARKET_CHANNELS: usize = 50;

/// The most bytes of a symbol: room for the longest an exchange or a stock market uses.
const MOST_SYMBOL_BYTES: usize = 32;

/// A channel a client can ask for.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Channel {
    /// `market:{symbol}`: one instrument's ticks.
    Market(Symbol),
    /// `trends`: the changes of the trends' ranking.
    Trends,
}

impl Channel {
    /// The channel `name` names, or `None` for a name a client cannot ask for.
    fn parse(name: &str) -> Option<Self> {
        if name == "trends" {
            return Some(Self::Trends);
        }
        let symbol = name.strip_prefix("market:")?;
        Symbol::parse(symbol).map(Self::Market)
    }

    /// The instrument of a market channel.
    pub(crate) fn symbol(&self) -> Option<&Symbol> {
        match self {
            Self::Market(symbol) => Some(symbol),
            Self::Trends => None,
        }
    }
}

/// An instrument's symbol, as its market channel names it, such as `BTC-COP` or `ECOPETROL`: 1
/// to 32 upper-case letters, digits, `.`, `-` and `_`. Whether an instrument has it is the
/// quotes' to say.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Symbol(String);

impl Symbol {
    /// The symbol `text` is, or `None` when no market channel can name it.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let allowed = |byte: u8| {
            byte.is_ascii_uppercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'-' | b'_')
        };
        let valid = (1..=MOST_SYMBOL_BYTES).contains(&text.len()) && text.bytes().all(allowed);
        valid.then(|| Self(text.to_owned()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// The channels a connection is on, each with what the connection keeps for it, `F`.
#[derive(Debug)]
pub(crate) struct Channels<F> {
    joined: BTreeMap<Channel, F>,
}

impl<F> Default for Channels<F> {
    fn default() -> Self {
        Self {
            joined: BTreeMap::new(),
        }
    }
}

impl<F> Channels<F> {
    /// The channels `names` names that the connection is not on yet, each once and in order, for
    /// [`join`](Self::join): none, with `UNKNOWN_CHANNEL`, when one is a channel a client cannot
    /// ask for, and none, with `TOO_MANY_CHANNELS`, when the connection would be on more than 50
    /// market channels.
    pub(crate) fn to_join(&self, names: &[String]) -> Result<Vec<Channel>, RealtimeErrorCode> {
        let new: Vec<Channel> = parse_all(names)?
            .into_iter()
            .filter(|channel| !self.joined.contains_key(channel))
            .collect();
        let markets = self
            .joined
            .keys()
            .chain(&new)
            .filter(|channel| channel.symbol().is_some())
            .count();
        if markets > MOST_MARKET_CHANNELS {
            return Err(RealtimeErrorCode::TooManyChannels);
        }
        Ok(new)
    }

    /// Puts the connection on `channel`, keeping `kept` for it.
    pub(crate) fn join(&mut self, channel: Channel, kept: F) {
        self.joined.insert(channel, kept);
    }

    /// Leaves the channels `names` names, dropping what was kept for each; one the connection is
    /// not on is left as it is. None, with `UNKNOWN_CHANNEL`, when one is a channel a client
    /// cannot ask for.
    pub(crate) fn unsubscribe(&mut self, names: &[String]) -> Result<(), RealtimeErrorCode> {
        let left = parse_all(names)?;
        self.joined.retain(|channel, _| !left.contains(channel));
        Ok(())
    }

    /// Each channel the connection is on, with what it keeps for it.
    pub(crate) fn iter_mut(&mut self) -> impl Iterator<Item = (&Channel, &mut F)> {
        self.joined.iter_mut()
    }

    /// What the connection keeps for each channel it is on.
    pub(crate) fn values(&self) -> impl Iterator<Item = &F> {
        self.joined.values()
    }
}

/// The channels `names` names, each once, or `UNKNOWN_CHANNEL` when one names none.
fn parse_all(names: &[String]) -> Result<BTreeSet<Channel>, RealtimeErrorCode> {
    names
        .iter()
        .map(|name| Channel::parse(name).ok_or(RealtimeErrorCode::UnknownChannel))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `names`, as a frame carries them.
    fn named(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    /// The names of `count` market channels, each its own symbol, from the `first`th on.
    fn markets(first: usize, count: usize) -> Vec<String> {
        (first..first + count)
            .map(|n| format!("market:S{n}"))
            .collect()
    }

    fn joined(channels: &Channels<()>) -> Vec<Channel> {
        channels.joined.keys().cloned().collect()
    }

    /// Joins what `names` names, as a session does once nothing refuses it.
    fn subscribe(channels: &mut Channels<()>, names: &[String]) -> Result<(), RealtimeErrorCode> {
        for channel in channels.to_join(names)? {
            channels.join(channel, ());
        }
        Ok(())
    }

    fn market(symbol: &str) -> Channel {
        Channel::Market(Symbol(symbol.to_owned()))
    }

    #[test]
    fn a_client_asks_for_market_channels_and_the_trends() {
        let mut channels = Channels::<()>::default();

        let joined_now = subscribe(
            &mut channels,
            &named(&["market:BTC-COP", "trends", "market:BRK.B", "market:A_1"]),
        );

        assert_eq!(joined_now, Ok(()));
        assert_eq!(
            joined(&channels),
            [
                market("A_1"),
                market("BRK.B"),
                market("BTC-COP"),
                Channel::Trends
            ]
        );
    }

    #[test]
    fn the_channels_to_join_are_the_new_ones_each_once_in_order() {
        let mut channels = Channels::<()>::default();
        subscribe(&mut channels, &named(&["market:B"])).unwrap();

        let new = channels.to_join(&named(&[
            "trends", "market:C", "market:B", "market:A", "market:C",
        ]));

        assert_eq!(new, Ok(vec![market("A"), market("C"), Channel::Trends]));
        assert_eq!(joined(&channels), [market("B")]);
    }

    #[test]
    fn a_market_channel_names_its_symbol_and_the_trends_none() {
        assert_eq!(
            market("BTC-COP").symbol().map(Symbol::as_str),
            Some("BTC-COP")
        );
        assert_eq!(Channel::Trends.symbol(), None);
    }

    #[test]
    fn a_name_a_client_cannot_ask_for_is_an_unknown_channel_and_changes_nothing() {
        let symbol_too_long = format!("market:{}", "A".repeat(33));
        for name in [
            "",
            "trend",
            "Trends",
            "trends:BTC-COP",
            "market",
            "market:",
            "market:btc-cop",
            "market:BTC COP",
            "market:BTC/COP",
            "market:BTC:COP",
            "market:BTCÑ",
            "MARKET:BTC-COP",
            " market:BTC-COP",
            "user:0193a5b8-7c2e-7d4f-8a1b-3c5d7e9f0a1b",
            "user:{id}",
            symbol_too_long.as_str(),
        ] {
            let mut channels = Channels::<()>::default();
            subscribe(&mut channels, &named(&["trends"])).unwrap();

            let refused = subscribe(&mut channels, &named(&["market:BTC-COP", name]));

            assert_eq!(refused, Err(RealtimeErrorCode::UnknownChannel), "{name:?}");
            assert_eq!(joined(&channels), [Channel::Trends], "{name:?}");
        }
    }

    #[test]
    fn a_symbol_of_32_bytes_is_a_symbol() {
        let mut channels = Channels::<()>::default();
        let longest = format!("market:{}", "A".repeat(32));

        assert_eq!(subscribe(&mut channels, &[longest]), Ok(()));
    }

    #[test]
    fn a_connection_may_be_on_50_market_channels_and_the_trends() {
        let mut channels = Channels::<()>::default();
        let mut names = markets(0, MOST_MARKET_CHANNELS);
        names.push("trends".to_owned());

        assert_eq!(subscribe(&mut channels, &names), Ok(()));
        assert_eq!(joined(&channels).len(), MOST_MARKET_CHANNELS + 1);
    }

    #[test]
    fn a_frame_that_would_pass_50_market_channels_is_refused_whole() {
        let mut channels = Channels::<()>::default();
        subscribe(&mut channels, &markets(0, 49)).unwrap();

        let refused = subscribe(&mut channels, &markets(49, 2));

        assert_eq!(refused, Err(RealtimeErrorCode::TooManyChannels));
        assert_eq!(joined(&channels).len(), 49);
        assert_eq!(subscribe(&mut channels, &markets(49, 1)), Ok(()));
    }

    #[test]
    fn a_channel_named_twice_or_joined_already_counts_once() {
        let mut channels = Channels::<()>::default();
        subscribe(&mut channels, &markets(0, MOST_MARKET_CHANNELS)).unwrap();

        let again = subscribe(&mut channels, &[markets(0, 1), markets(0, 1)].concat());

        assert_eq!(again, Ok(()));
        assert_eq!(joined(&channels).len(), MOST_MARKET_CHANNELS);
    }

    #[test]
    fn leaving_a_channel_makes_room_for_another() {
        let mut channels = Channels::<()>::default();
        subscribe(&mut channels, &markets(0, MOST_MARKET_CHANNELS)).unwrap();

        let left = channels.unsubscribe(&markets(0, 1));

        assert_eq!(left, Ok(()));
        assert_eq!(subscribe(&mut channels, &markets(50, 1)), Ok(()));
        assert!(!joined(&channels).contains(&market("S0")));
    }

    #[test]
    fn leaving_a_channel_the_connection_is_not_on_changes_nothing() {
        let mut channels = Channels::<()>::default();
        subscribe(&mut channels, &named(&["trends"])).unwrap();

        let left = channels.unsubscribe(&named(&["market:BTC-COP"]));

        assert_eq!(left, Ok(()));
        assert_eq!(joined(&channels), [Channel::Trends]);
    }

    #[test]
    fn leaving_with_a_name_a_client_cannot_ask_for_changes_nothing() {
        let mut channels = Channels::<()>::default();
        subscribe(&mut channels, &named(&["trends", "market:BTC-COP"])).unwrap();

        let refused = channels.unsubscribe(&named(&["trends", "user:{id}"]));

        assert_eq!(refused, Err(RealtimeErrorCode::UnknownChannel));
        assert_eq!(joined(&channels), [market("BTC-COP"), Channel::Trends]);
    }
}
