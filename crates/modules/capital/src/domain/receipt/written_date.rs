//! A date as a receipt writes it: in figures, or with the name of its month.

use time::{Date, Month};

use super::token::Token;

/// The years a receipt may be of. It also keeps every date far from the ends of the calendar, where
/// a change of offset would panic.
const YEARS: std::ops::RangeInclusive<i32> = 2000..=2099;

/// The names of the months in Spanish and in English, whole and cut.
const MONTHS: [(Month, &[&str]); 12] = [
    (Month::January, &["ENE", "ENERO", "JAN", "JANUARY"]),
    (Month::February, &["FEB", "FEBRERO", "FEBRUARY"]),
    (Month::March, &["MAR", "MARZO", "MARCH"]),
    (Month::April, &["ABR", "ABRIL", "APR", "APRIL"]),
    (Month::May, &["MAY", "MAYO"]),
    (Month::June, &["JUN", "JUNIO", "JUNE"]),
    (Month::July, &["JUL", "JULIO", "JULY"]),
    (Month::August, &["AGO", "AGOSTO", "AUG", "AUGUST"]),
    (
        Month::September,
        &["SEP", "SEPT", "SEPTIEMBRE", "SETIEMBRE", "SEPTEMBER"],
    ),
    (Month::October, &["OCT", "OCTUBRE", "OCTOBER"]),
    (Month::November, &["NOV", "NOVIEMBRE", "NOVEMBER"]),
    (Month::December, &["DIC", "DICIEMBRE", "DEC", "DECEMBER"]),
];

/// What may lie between the parts of a date that names its month.
const MOST_BETWEEN: usize = 4;

/// Which of the two comes first in a date in figures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Order {
    DayFirst,
    MonthFirst,
}

/// A date that is one in at least one of its readings.
#[derive(Clone, Copy)]
pub(super) enum WrittenDate {
    /// Its year first, or its month by its name: it reads one way.
    Plain(Date),
    /// In figures with its year last, by each of the two orders.
    InFigures {
        day_first: Option<Date>,
        month_first: Option<Date>,
    },
}

impl WrittenDate {
    /// The date, by `order` when it reads two ways.
    pub(super) fn read(self, order: Order) -> Option<Date> {
        match (self, order) {
            (Self::Plain(date), _) => Some(date),
            (
                Self::InFigures {
                    day_first,
                    month_first,
                },
                Order::DayFirst,
            ) => day_first.or(month_first),
            (
                Self::InFigures {
                    day_first,
                    month_first,
                },
                Order::MonthFirst,
            ) => month_first.or(day_first),
        }
    }

    /// The order it shows the receipt to write, when it reads one way alone.
    pub(super) fn order(self) -> Option<Order> {
        match self {
            Self::InFigures {
                day_first: Some(_),
                month_first: None,
            } => Some(Order::DayFirst),
            Self::InFigures {
                day_first: None,
                month_first: Some(_),
            } => Some(Order::MonthFirst),
            _ => None,
        }
    }
}

/// The date written from `start`, and where what follows it begins.
pub(super) fn date_at(tokens: &[Token], start: usize) -> Option<(WrittenDate, usize)> {
    if goes_on_before(tokens, start) {
        return None;
    }
    let (date, end) = in_figures(tokens, start).or_else(|| with_its_month(tokens, start))?;
    (!goes_on_after(tokens, end)).then_some((date, end))
}

/// `25/12/2026`, `25-12-26` or `2026.12.25`: one separator, twice. A year of two digits comes last, and
/// only without spaces around the separators, with which three short figures may be anything.
fn in_figures(tokens: &[Token], start: usize) -> Option<(WrittenDate, usize)> {
    let ([first, second, third], end) = three_figures(tokens, start)?;
    let is_spaced = end - start > 5;
    let date = if first.len() == 4 {
        WrittenDate::Plain(date_of(year_of(first)?, month_of(second)?, short(third)?)?)
    } else if is_spaced && third.len() != 4 {
        return None;
    } else {
        by_each_order(first, second, third)?
    };
    Some((date, end))
}

/// Three figures with one separator between them, twice, and where what follows them begins.
fn three_figures(tokens: &[Token], start: usize) -> Option<([&str; 3], usize)> {
    let first = tokens.get(start)?.number()?;
    let (separator, second_at) = separator_at(tokens, start + 1)?;
    let second = tokens.get(second_at)?.number()?;
    let (again, third_at) = separator_at(tokens, second_at + 1)?;
    let third = tokens.get(third_at)?.number()?;
    (again == separator).then_some(([first, second, third], third_at + 1))
}

/// The date whose year comes last, when it is one in either order.
fn by_each_order(first: &str, second: &str, year: &str) -> Option<WrittenDate> {
    let (first, second, year) = (short(first)?, short(second)?, year_of(year)?);
    let of = |day, month| date_of(year, Month::try_from(month).ok()?, day);
    let (day_first, month_first) = (of(first, second), of(second, first));
    day_first.or(month_first)?;
    Some(WrittenDate::InFigures {
        day_first,
        month_first,
    })
}

/// The separator at `at`, a space on either side or not, and where what follows it begins.
fn separator_at(tokens: &[Token], at: usize) -> Option<(char, usize)> {
    let past_space = |at| at + usize::from(tokens.get(at) == Some(&Token::Space));
    let at = past_space(at);
    let separator = tokens.get(at)?.symbol()?;
    matches!(separator, '/' | '-' | '.').then(|| (separator, past_space(at + 1)))
}

/// `25 DIC 2026`, `25 de diciembre de 2026`, `DIC 25, 2026` or `2026-DIC-25`.
fn with_its_month(tokens: &[Token], start: usize) -> Option<(WrittenDate, usize)> {
    let second_at = next_part(tokens, start + 1);
    let third_at = next_part(tokens, second_at + 1);
    let (first, second) = (tokens.get(start)?, tokens.get(second_at)?);
    let third = tokens.get(third_at)?.number()?;
    let (year, month, day) = year_month_and_day(first, second, third)?;
    let date = date_of(year_of(year)?, month_named(month)?, short(day)?)?;
    Some((WrittenDate::Plain(date), third_at + 1))
}

/// Which part is which, by where the word is.
fn year_month_and_day<'a>(
    first: &'a Token,
    second: &'a Token,
    third: &'a str,
) -> Option<(&'a str, &'a str, &'a str)> {
    match (first, second) {
        (Token::Number(year), Token::Word(month)) if year.len() == 4 => Some((year, month, third)),
        (Token::Number(day), Token::Word(month)) => Some((third, month, day)),
        // `DIC 25 14` may be an hour.
        (Token::Word(month), Token::Number(day)) if third.len() == 4 => Some((third, month, day)),
        _ => None,
    }
}

/// Where the next part of a date that names its month is, past what may lie between two. When more
/// lies there, what is found is no part.
fn next_part(tokens: &[Token], from: usize) -> usize {
    let between = tokens.iter().skip(from).take(MOST_BETWEEN);
    let is_between = |token: &&Token| match token {
        Token::Space | Token::Symbol('-' | '/' | '.' | ',') => true,
        Token::Word(word) => matches!(word.as_str(), "DE" | "DEL"),
        _ => false,
    };
    from + between.take_while(is_between).count()
}

/// Whether the digits at `start` are the rest of a longer figure.
fn goes_on_before(tokens: &[Token], start: usize) -> bool {
    let Some(before) = start.checked_sub(2) else {
        return false;
    };
    let figure = tokens.get(before).and_then(Token::number);
    let separator = tokens.get(before + 1).and_then(Token::symbol);
    figure.is_some() && matches!(separator, Some('/' | '-' | '.' | ','))
}

/// Whether the digits before `end` go on: with a letter that begins no time, or with more digits, an
/// hour behind a `-` aside.
fn goes_on_after(tokens: &[Token], end: usize) -> bool {
    let next = tokens.get(end);
    if let Some(word) = next.and_then(Token::word) {
        return !matches!(word, "T" | "HORA");
    }
    let is_figure = |at| tokens.get(at).and_then(Token::number).is_some();
    let is_hour = tokens.get(end + 2).and_then(Token::symbol) == Some(':');
    match next.and_then(Token::symbol) {
        Some('-') => is_figure(end + 1) && !is_hour,
        Some('/' | '.' | ',' | ':') => is_figure(end + 1),
        _ => false,
    }
}

fn month_named(word: &str) -> Option<Month> {
    MONTHS
        .iter()
        .find(|(_, names)| names.contains(&word))
        .map(|(month, _)| *month)
}

fn month_of(digits: &str) -> Option<Month> {
    Month::try_from(short(digits)?).ok()
}

/// The number that one or two digits write.
fn short(digits: &str) -> Option<u8> {
    (digits.len() <= 2).then(|| digits.parse().ok())?
}

fn year_of(digits: &str) -> Option<i32> {
    let year = digits.parse().ok()?;
    let year = match digits.len() {
        2 => 2000 + year,
        4 => year,
        _ => return None,
    };
    YEARS.contains(&year).then_some(year)
}

fn date_of(year: i32, month: Month, day: u8) -> Option<Date> {
    Date::from_calendar_date(year, month, day).ok()
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;
    use crate::domain::receipt::token::tokens_of;

    /// The first date of `text`, day first when it reads two ways.
    fn read(text: &str) -> Option<Date> {
        let tokens = tokens_of(text);
        let (date, _) = (0..tokens.len()).find_map(|start| date_at(&tokens, start))?;
        date.read(Order::DayFirst)
    }

    #[test]
    fn a_date_is_read_in_every_way_receipts_write_it() {
        for text in [
            "05/12/2026",
            "5/12/26",
            "05-12-2026",
            "05.12.2026",
            "2026/12/05",
            "2026-12-05",
            "2026.12.5",
            "05 / 12 / 2026",
            "05/12/ 2026",
            "2026 - 12 - 05",
            "05 DIC 2026",
            "05-dic-2026",
            "05/Dic/26",
            "05DIC2026",
            "5 de diciembre de 2026",
            "5 de diciembre del 2026",
            "Diciembre 5 de 2026",
            "DIC 05, 2026",
            "Dec 5, 2026",
            "December 5 2026",
            "2026-DIC-05",
            "FECHA:05/12/2026",
            "05/12/2026T14:30",
            "05/12/2026-14:30",
            "05/12/2026 14:30",
            "05/12/2026.",
            "05/12/2026-CAJA 3",
            "LOCAL 3 FECHA: 05/12/26",
            "5. de DIC 2026",
        ] {
            assert_eq!(read(text), Some(date!(2026 - 12 - 05)), "{text}");
        }
    }

    #[test]
    fn what_no_calendar_holds_or_goes_on_is_no_date() {
        for text in [
            "31/02/2026",
            "13/13/2026",
            "00/12/2026",
            "05/12",
            "05/12/202",
            "05/12/1999",
            "31/12/9999",
            "05/12-2026",
            "05 / 12 / 26",
            "05  12 2026",
            "1/05/12/2026",
            "05/12/2026/3",
            "05-12-2026-3",
            "05.12.20.26",
            "305/12/2026",
            "05/12/2026B",
            "05 DIC 14:30",
            "5 DIC 45.900",
            "DIC 05 26",
            "5 PAN 2026",
            "5 . de DIC 2026",
            "DIC",
            "2026",
            "99999999999999999999/12/2026",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    #[test]
    fn a_date_in_figures_shows_its_order_when_it_reads_one_way_alone() {
        let order = |text: &str| date_at(&tokens_of(text), 0).unwrap().0.order();
        assert_eq!(order("25/12/2026"), Some(Order::DayFirst));
        assert_eq!(order("12/25/2026"), Some(Order::MonthFirst));
        assert_eq!(order("05/12/2026"), None);
        assert_eq!(order("2026-12-25"), None);
        let both = date_at(&tokens_of("05/12/2026"), 0).unwrap().0;
        assert_eq!(both.read(Order::MonthFirst), Some(date!(2026 - 05 - 12)));
    }

    #[test]
    fn each_month_has_its_names() {
        for (index, (month, names)) in MONTHS.iter().enumerate() {
            assert_eq!(usize::from(u8::from(*month)), index + 1);
            for name in *names {
                assert_eq!(month_named(name), Some(*month));
            }
        }
    }
}
