//! The amounts of a row, as receipts write them: with points, commas or, after a sign, spaces.

use rust_decimal::Decimal;

use super::currency;
use super::token::Token;

/// A word or a figure of a row.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Part<'a> {
    Word(&'a str),
    /// `None` when its digits are no amount, or could be two.
    Figure(Option<Decimal>),
}

/// The words and the figures of a row, in their order. A `+` is the word it reads as.
pub(super) fn parts_of(tokens: &[Token]) -> Vec<Part<'_>> {
    let mut parts = Vec::new();
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        match token {
            // `S45.900` may be `$45.900`, or `545.900`.
            Token::Word(word) if is_letter(word) && is_number(tokens, at + 1) => {
                let (_, end) = figure_at(tokens, at + 1);
                parts.push(Part::Figure(None));
                at = end;
                continue;
            }
            Token::Word(word) => parts.push(Part::Word(word)),
            Token::Symbol('+') => parts.push(Part::Word("MAS")),
            Token::Symbol(_) | Token::Space => {}
            Token::Number(_) => {
                let (amount, end) = figure_at(tokens, at);
                parts.push(Part::Figure(amount));
                at = end;
                continue;
            }
        }
        at += 1;
    }
    parts
}

/// Whether the word is one letter alone.
pub(super) fn is_letter(word: &str) -> bool {
    word.chars().nth(1).is_none()
}

fn is_number(tokens: &[Token], at: usize) -> bool {
    tokens.get(at).and_then(Token::number).is_some()
}

/// A group of digits, and what stands before it in its figure.
struct Group<'a> {
    separator: Option<char>,
    digits: &'a str,
}

/// The amount whose first digits are at `start`, and where what follows it begins.
fn figure_at(tokens: &[Token], start: usize) -> (Option<Decimal>, usize) {
    let before = tokens.get(..start).unwrap_or_default();
    let (groups, end) = groups_at(tokens, start, follows_a_sign(before));
    if is_spoiled_before(before) || is_spoiled_after(tokens, end) {
        let rest = tokens.iter().skip(end);
        let glued = rest.take_while(|token| **token != Token::Space).count();
        return (None, end + glued);
    }
    (value_of(&groups), end)
}

/// The digits from `start` that points and commas join, and spaces too, before a group of three,
/// when the figure `is_signed`: without a sign, `3 900` may be two figures.
fn groups_at(tokens: &[Token], start: usize, is_signed: bool) -> (Vec<Group<'_>>, usize) {
    let mut groups = Vec::new();
    let mut separator = None;
    let mut may_space = is_signed;
    let mut at = start;
    while let Some(digits) = tokens.get(at).and_then(Token::number) {
        groups.push(Group { separator, digits });
        at += 1;
        let next = tokens.get(at + 1).and_then(Token::number);
        separator = match (tokens.get(at), next) {
            (Some(Token::Symbol(symbol @ ('.' | ','))), Some(_)) => {
                may_space = false;
                Some(*symbol)
            }
            (Some(Token::Space), Some(next)) if may_space && next.len() == 3 => Some(' '),
            _ => break,
        };
        at += 1;
    }
    (groups, at)
}

/// Whether the last of `before` is a sign or the name of a currency, a space aside.
fn follows_a_sign(before: &[Token]) -> bool {
    let last = before.iter().rev().find(|token| **token != Token::Space);
    match last {
        Some(Token::Symbol(symbol)) => matches!(symbol, '$' | '€'),
        Some(Token::Word(word)) => currency::named(word).is_some(),
        _ => false,
    }
}

/// Whether what touches the first digit makes them no amount: a minus, a parenthesis, which means
/// one too, or a separator that lost its first digits. The minus and the parenthesis may stand apart.
fn is_spoiled_before(before: &[Token]) -> bool {
    let is_apart = |token: &&Token| **token == Token::Space || token.symbol() == Some('$');
    let sign = before.iter().rev().find(|token| !is_apart(token));
    if matches!(
        sign.and_then(Token::symbol),
        Some('-' | '\u{2212}' | '\u{2013}' | '\u{2014}' | '(')
    ) {
        return true;
    }
    let mut touching = before.iter().rev();
    let mut last = touching.next();
    if last.and_then(Token::symbol) == Some('$') {
        last = touching.next();
    }
    matches!(
        last.and_then(Token::symbol),
        Some('.' | ',' | '\'' | '’' | '#' | '/')
    )
}

/// Whether what touches the last digit makes them no amount: a letter or a digit, past any stray
/// symbols, or a `%`. The name of a currency does not.
fn is_spoiled_after(tokens: &[Token], end: usize) -> bool {
    for token in tokens.iter().skip(end) {
        match token {
            Token::Space | Token::Symbol('(') => return false,
            Token::Symbol('%') | Token::Number(_) => return true,
            Token::Symbol(_) => {}
            Token::Word(word) => return currency::named(word).is_none(),
        }
    }
    false
}

/// The amount the groups write: thousands in groups of three behind one separator, then two decimals
/// behind another. A lone group of three is thousands, and any other shape is no amount.
fn value_of(groups: &[Group<'_>]) -> Option<Decimal> {
    let (head, rest) = groups.split_first()?;
    let (thousands, decimals) = match rest.split_last() {
        Some((last, others)) if last.digits.len() == 2 => (others, Some(last)),
        _ => (rest, None),
    };
    let separator = thousands.first().and_then(|group| group.separator);
    let are_thousands = thousands
        .iter()
        .all(|group| group.digits.len() == 3 && group.separator == separator);
    let is_head = if thousands.is_empty() {
        head.digits == "0" || !head.digits.starts_with('0')
    } else {
        head.digits.len() <= 3 && !head.digits.starts_with('0')
    };
    let are_apart =
        thousands.is_empty() || decimals.is_none_or(|group| group.separator != separator);
    if !are_thousands || !is_head || !are_apart {
        return None;
    }

    let mut value: i64 = 0;
    for digit in groups.iter().flat_map(|group| group.digits.chars()) {
        let digit = i64::from(digit.to_digit(10)?);
        value = value.checked_mul(10)?.checked_add(digit)?;
    }
    Some(Decimal::new(value, if decimals.is_some() { 2 } else { 0 }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::receipt::token::tokens_of;

    /// The parts of `text` written apart, a figure that is no amount as `?`.
    fn written(text: &str) -> String {
        let tokens = tokens_of(text);
        let written = parts_of(&tokens).into_iter().map(|part| match part {
            Part::Word(word) => word.to_owned(),
            Part::Figure(Some(amount)) => amount.to_string(),
            Part::Figure(None) => "?".to_owned(),
        });
        written.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn an_amount_is_read_in_every_way_receipts_write_it() {
        for (text, amount) in [
            ("$ 45.900", "45900"),
            ("45,900", "45900"),
            ("45.900,00", "45900.00"),
            ("45,900.00", "45900.00"),
            ("1.234.567", "1234567"),
            ("1,234,567.89", "1234567.89"),
            ("$45 900", "45900"),
            ("$ 1 234 567", "1234567"),
            ("$ 45 900,50", "45900.50"),
            ("45900", "45900"),
            ("45900.00", "45900.00"),
            ("12.50", "12.50"),
            ("0,50", "0.50"),
            ("€5,00", "5.00"),
        ] {
            assert_eq!(written(text), amount, "{text}");
        }
    }

    #[test]
    fn stray_symbols_after_an_amount_and_a_currency_are_ignored() {
        for text in [
            "45.900,-", "45.900*", "45.900.", "=45.900", "45.900 |", "45.900(",
        ] {
            assert_eq!(written(text), "45900", "{text}");
        }
        assert_eq!(written("45.900COP"), "45900 COP");
        assert_eq!(written("COP$45.900"), "COP 45900");
    }

    #[test]
    fn a_malformed_or_doubtful_figure_is_no_amount() {
        for text in [
            "45.9O0",
            "45.9l0",
            "4S.900",
            "45.90O",
            "45.9",
            "45.9000",
            "45.900.00",
            "4590.000",
            "0.900",
            "045",
            "45.900,000",
            "1.23.456",
            "45,900,00",
            "-45.900",
            "-$45.900",
            "(45.900)",
            "19%",
            "14:30",
            "25/12/2026",
            "25.12.2026",
            "900.123.456-7",
            "1'234.567",
            "45.900/2",
            ".900",
            "99999999999999999999",
        ] {
            assert!(
                !written(text).contains(|c: char| c.is_ascii_digit()),
                "{text}"
            );
            assert!(written(text).contains('?'), "{text}");
        }
    }

    #[test]
    fn spaces_join_digits_only_after_a_sign() {
        assert_eq!(written("TOTAL 45 900"), "TOTAL 45 900");
        assert_eq!(written("$ 45.900 500"), "45900 500");
        assert_eq!(written("$ 45 90"), "45 90");
    }

    #[test]
    fn a_plus_is_a_word() {
        assert_eq!(written("TOTAL + PROPINA"), "TOTAL MAS PROPINA");
    }
}
