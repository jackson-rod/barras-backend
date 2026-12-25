//! The times of a row: `14:30`, `02:30:15 p. m.`.

use barras_kernel::BOGOTA;
use time::Time;

use super::token::Token;

/// The times the row prints, in its order. One that no clock shows is left out, and so is one that
/// names another offset than Bogotá's, as the text of an electronic invoice may.
pub(super) fn times_of(tokens: &[Token]) -> Vec<Time> {
    let mut times = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        match time_at(tokens, at) {
            Some((time, end)) => {
                times.extend(time);
                at = end;
            }
            None => at += 1,
        }
    }
    times
}

/// What is written as a time from `start`, if a clock shows it, and where what follows it begins.
fn time_at(tokens: &[Token], start: usize) -> Option<(Option<Time>, usize)> {
    let hour = short_number(tokens, start)?;
    let minute = after_colon(tokens, start + 1)?;
    let mut end = start + 3;
    let second = after_colon(tokens, end);
    if second.is_some() {
        end += 2;
    }
    // The fraction of a second.
    if tokens.get(end).and_then(Token::symbol) == Some('.')
        && tokens.get(end + 1).and_then(Token::number).is_some()
    {
        end += 2;
    }
    if let Some((is_bogota, end)) = offset_at(tokens, end) {
        let time = Time::from_hms(hour, minute, second.unwrap_or(0)).ok();
        return Some((time.filter(|_| is_bogota), end));
    }
    let (hour, end) = match half_at(tokens, end) {
        Some((half, end)) => (half.hour(hour), end),
        None => (Some(hour), end),
    };
    let time = hour.and_then(|hour| Time::from_hms(hour, minute, second.unwrap_or(0)).ok());
    Some((time, end))
}

/// A number of one or two digits.
fn short_number(tokens: &[Token], at: usize) -> Option<u8> {
    let digits = tokens.get(at)?.number()?;
    (digits.len() <= 2).then(|| digits.parse().ok())?
}

/// The two digits behind the colon at `at`.
fn after_colon(tokens: &[Token], at: usize) -> Option<u8> {
    if tokens.get(at)?.symbol()? != ':' || tokens.get(at + 1)?.number()?.len() != 2 {
        return None;
    }
    short_number(tokens, at + 1)
}

/// Whether the offset from UTC written at `at`, as `-05:00`, is Bogotá's, and where it ends.
fn offset_at(tokens: &[Token], at: usize) -> Option<(bool, usize)> {
    let sign = tokens.get(at)?.symbol()?;
    if !matches!(sign, '+' | '-') {
        return None;
    }
    let hours = short_number(tokens, at + 1)?;
    let minutes = after_colon(tokens, at + 2)?;
    let (bogota, _, _) = BOGOTA.as_hms();
    let is_bogota = sign == '-' && bogota.unsigned_abs() == hours && minutes == 0;
    Some((is_bogota, at + 4))
}

/// A half of the day.
#[derive(Clone, Copy)]
enum Half {
    Morning,
    Afternoon,
}

impl Half {
    /// The hour of the day that `hour` is in this half. An afternoon's may be written in 24 hours,
    /// as `14:30 PM`.
    fn hour(self, hour: u8) -> Option<u8> {
        match (self, hour) {
            (Self::Morning, 0..=11) => Some(hour),
            (Self::Morning, 12) => Some(0),
            (Self::Afternoon, 1..=11) => Some(hour + 12),
            (Self::Afternoon, 12..=23) => Some(hour),
            _ => None,
        }
    }
}

/// The `AM` or `p. m.` at `at`, and where it ends.
fn half_at(tokens: &[Token], at: usize) -> Option<(Half, usize)> {
    let at = past_spaces(tokens, at);
    let word = tokens.get(at)?.word()?;
    let (half, end) = match word {
        "AM" => return Some((Half::Morning, at + 1)),
        "PM" => return Some((Half::Afternoon, at + 1)),
        "A" => (Half::Morning, at + 1),
        "P" => (Half::Afternoon, at + 1),
        _ => return None,
    };
    let end = past_spaces(tokens, end);
    (tokens.get(end)?.word()? == "M").then_some((half, end + 1))
}

/// The first token from `at` that is neither a space nor the point of an initial. There are at most
/// three of them.
fn past_spaces(tokens: &[Token], at: usize) -> usize {
    let blanks = tokens
        .iter()
        .skip(at)
        .take(3)
        .take_while(|token| matches!(token, Token::Space | Token::Symbol('.')));
    at + blanks.count()
}

#[cfg(test)]
mod tests {
    use time::macros::time;

    use super::*;
    use crate::domain::receipt::token::tokens_of;

    fn read(text: &str) -> Vec<Time> {
        times_of(&tokens_of(text))
    }

    #[test]
    fn a_time_is_read_in_24_hours_or_in_two_halves() {
        for (text, expected) in [
            ("14:30", time!(14:30)),
            ("8:05", time!(8:05)),
            ("HORA:14:30:15", time!(14:30:15)),
            ("14:30:15.123", time!(14:30:15)),
            ("14:30:15-05:00", time!(14:30:15)),
            ("02:30 PM", time!(14:30)),
            ("02:30PM", time!(14:30)),
            ("02:30 p.m.", time!(14:30)),
            ("02:30 p. m.", time!(14:30)),
            ("02:30:15 a.m.", time!(2:30:15)),
            ("12:10 AM", time!(0:10)),
            ("12:10 PM", time!(12:10)),
            ("14:30 PM", time!(14:30)),
            ("8:05 A LAS", time!(8:05)),
        ] {
            assert_eq!(read(text), [expected], "{text}");
        }
        assert_eq!(read("14:30 - 16:00"), [time!(14:30), time!(16:00)]);
    }

    #[test]
    fn what_no_clock_shows_is_no_time() {
        for text in [
            "24:00",
            "14:60",
            "14:30:60",
            "14:30 AM",
            "0:30 PM",
            "14:3",
            "114:30",
            "14.30",
            "14:30:15+00:00",
            ":",
            "",
        ] {
            assert!(read(text).is_empty(), "{text}");
        }
    }
}
