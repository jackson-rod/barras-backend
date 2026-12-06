//! The channels a connection asks for (spec §6.4): `market:{symbol}`, at most 50 of them, and
//! `trends`. A connection is on its user's channel, `user:{id}`, by its token alone, and never
//! by asking. A frame that names a channel it cannot ask for, or that would go past the limit,
//! changes nothing.

use std::collections::BTreeSet;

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
}

/// An instrument's symbol, as its market channel names it, such as `BTC-COP` or `ECOPETROL`: 1
/// to 32 upper-case letters, digits, `.`, `-` and `_`. Whether an instrument has it is the
/// quotes' to say.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Symbol(String);

impl Symbol {
    fn parse(text: &str) -> Option<Self> {
        let allowed = |byte: u8| {
            byte.is_ascii_uppercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'-' | b'_')
        };
        let valid = (1..=MOST_SYMBOL_BYTES).contains(&text.len()) && text.bytes().all(allowed);
        valid.then(|| Self(text.to_owned()))
    }
}

/// The channels a connection asked for.
#[derive(Debug, Default)]
pub(crate) struct Channels {
    joined: BTreeSet<Channel>,
}

impl Channels {
    /// Joins the channels `names` names, each once: none, with `UNKNOWN_CHANNEL`, when one is a
    /// channel a client cannot ask for, and none, with `TOO_MANY_CHANNELS`, when the connection
    /// would be on more than 50 market channels.
    pub(crate) fn subscribe(&mut self, names: &[String]) -> Result<(), RealtimeErrorCode> {
        let asked = parse_all(names)?;
        let markets = self
            .joined
            .union(&asked)
            .filter(|channel| matches!(channel, Channel::Market(_)))
            .count();
        if markets > MOST_MARKET_CHANNELS {
            return Err(RealtimeErrorCode::TooManyChannels);
        }
        self.joined.extend(asked);
        Ok(())
    }

    /// Leaves the channels `names` names; one the connection is not on is left as it is. None,
    /// with `UNKNOWN_CHANNEL`, when one is a channel a client cannot ask for.
    pub(crate) fn unsubscribe(&mut self, names: &[String]) -> Result<(), RealtimeErrorCode> {
        let left = parse_all(names)?;
        self.joined.retain(|channel| !left.contains(channel));
        Ok(())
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

    fn joined(channels: &Channels) -> Vec<Channel> {
        channels.joined.iter().cloned().collect()
    }

    fn market(symbol: &str) -> Channel {
        Channel::Market(Symbol(symbol.to_owned()))
    }

    #[test]
    fn a_client_asks_for_market_channels_and_the_trends() {
        let mut channels = Channels::default();

        let joined_now = channels.subscribe(&named(&[
            "market:BTC-COP",
            "trends",
            "market:BRK.B",
            "market:A_1",
        ]));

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
            let mut channels = Channels::default();
            channels.subscribe(&named(&["trends"])).unwrap();

            let refused = channels.subscribe(&named(&["market:BTC-COP", name]));

            assert_eq!(refused, Err(RealtimeErrorCode::UnknownChannel), "{name:?}");
            assert_eq!(joined(&channels), [Channel::Trends], "{name:?}");
        }
    }

    #[test]
    fn a_symbol_of_32_bytes_is_a_symbol() {
        let mut channels = Channels::default();
        let longest = format!("market:{}", "A".repeat(32));

        assert_eq!(channels.subscribe(&[longest]), Ok(()));
    }

    #[test]
    fn a_connection_may_be_on_50_market_channels_and_the_trends() {
        let mut channels = Channels::default();
        let mut names = markets(0, MOST_MARKET_CHANNELS);
        names.push("trends".to_owned());

        assert_eq!(channels.subscribe(&names), Ok(()));
        assert_eq!(joined(&channels).len(), MOST_MARKET_CHANNELS + 1);
    }

    #[test]
    fn a_frame_that_would_pass_50_market_channels_is_refused_whole() {
        let mut channels = Channels::default();
        channels.subscribe(&markets(0, 49)).unwrap();

        let refused = channels.subscribe(&markets(49, 2));

        assert_eq!(refused, Err(RealtimeErrorCode::TooManyChannels));
        assert_eq!(joined(&channels).len(), 49);
        assert_eq!(channels.subscribe(&markets(49, 1)), Ok(()));
    }

    #[test]
    fn a_channel_named_twice_or_joined_already_counts_once() {
        let mut channels = Channels::default();
        channels
            .subscribe(&markets(0, MOST_MARKET_CHANNELS))
            .unwrap();

        let again = channels.subscribe(&[markets(0, 1), markets(0, 1)].concat());

        assert_eq!(again, Ok(()));
        assert_eq!(joined(&channels).len(), MOST_MARKET_CHANNELS);
    }

    #[test]
    fn leaving_a_channel_makes_room_for_another() {
        let mut channels = Channels::default();
        channels
            .subscribe(&markets(0, MOST_MARKET_CHANNELS))
            .unwrap();

        let left = channels.unsubscribe(&markets(0, 1));

        assert_eq!(left, Ok(()));
        assert_eq!(channels.subscribe(&markets(50, 1)), Ok(()));
        assert!(!joined(&channels).contains(&market("S0")));
    }

    #[test]
    fn leaving_a_channel_the_connection_is_not_on_changes_nothing() {
        let mut channels = Channels::default();
        channels.subscribe(&named(&["trends"])).unwrap();

        let left = channels.unsubscribe(&named(&["market:BTC-COP"]));

        assert_eq!(left, Ok(()));
        assert_eq!(joined(&channels), [Channel::Trends]);
    }

    #[test]
    fn leaving_with_a_name_a_client_cannot_ask_for_changes_nothing() {
        let mut channels = Channels::default();
        channels
            .subscribe(&named(&["trends", "market:BTC-COP"]))
            .unwrap();

        let refused = channels.unsubscribe(&named(&["trends", "user:{id}"]));

        assert_eq!(refused, Err(RealtimeErrorCode::UnknownChannel));
        assert_eq!(joined(&channels), [market("BTC-COP"), Channel::Trends]);
    }
}
