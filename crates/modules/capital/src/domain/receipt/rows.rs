//! The rows of a receipt: a label and its amount are often two pieces of text on one row.

use super::line::ReceiptLine;
use super::straight::{Place, straightened};
use super::token::{Token, tokens_of};

/// A row, its pieces joined from left to right.
#[derive(Default)]
pub(super) struct Row {
    pub text: String,
    pub tokens: Vec<Token>,
    /// Whether one of its pieces is about as near to another row, which it may belong to.
    pub is_doubtful: bool,
    /// The height of its first piece's middle, growing downwards, to tell which row is nearer.
    pub middle: i64,
}

impl Row {
    pub(super) fn new(text: String) -> Self {
        let tokens = tokens_of(&text);
        Self {
            text,
            tokens,
            ..Self::default()
        }
    }

    pub(super) fn words(&self) -> impl Iterator<Item = &str> {
        self.tokens.iter().filter_map(Token::word)
    }

    pub(super) fn has_any(&self, words: &[&str]) -> bool {
        self.words().any(|word| words.contains(&word))
    }
}

type Piece<'a> = (&'a ReceiptLine, Place);

/// The rows of `lines` from top to bottom, on the receipt straightened.
pub(super) fn rows_of(lines: &[ReceiptLine]) -> Vec<Row> {
    let mut pieces = straightened(lines);
    pieces.sort_by_key(|(_, place)| (place.middle(), place.left()));

    let mut rows: Vec<Vec<Piece<'_>>> = Vec::new();
    for piece in pieces {
        let closest = rows
            .iter_mut()
            .filter_map(|row| closeness(row, piece.1).map(|closeness| (closeness, row)))
            .max_by_key(|(closeness, _)| *closeness);
        match closest {
            Some((_, row)) => row.push(piece),
            None => rows.push(vec![piece]),
        }
    }
    let doubts: Vec<bool> = rows.iter().map(|row| is_doubtful(row, &rows)).collect();
    let rows = rows.into_iter().zip(doubts);
    rows.map(|(row, is_doubtful)| Row {
        is_doubtful,
        ..joined(row)
    })
    .collect()
}

/// How much of its height, in thousandths, a piece at `place` shares with the nearest of the row.
/// `None` when that is under half, or when the piece lies over or under one of the row's.
fn closeness(row: &[Piece<'_>], place: Place) -> Option<i64> {
    if row.iter().any(|(_, other)| place.covers(*other)) {
        return None;
    }
    let nearest = nearest_of(row, place)?;
    let height = place.height().min(nearest.height());
    let shared = place.shared_height(nearest);
    (2 * shared >= height).then(|| shared * 1_000 / height)
}

/// The place of the piece of the row nearest to `place` from side to side, among those it is not over
/// or under. The nearest, since the rows of curled paper, or of a photo taken from one side, climb or
/// fall a little from one end to the other.
fn nearest_of(row: &[Piece<'_>], place: Place) -> Option<Place> {
    let beside = row.iter().map(|(_, other)| *other);
    let beside = beside.filter(|other| !place.covers(*other));
    beside.min_by_key(|other| place.gap(*other))
}

/// Whether a piece of `row`, one of `rows`, is not even twice as near to the rest of it as to another row, or,
/// alone in its row, shares over an eighth of its height with another: it may be a piece of that one.
fn is_doubtful(row: &[Piece<'_>], rows: &[Vec<Piece<'_>>]) -> bool {
    let others = || {
        rows.iter()
            .filter(|other| !std::ptr::eq(other.as_slice(), row))
    };
    row.iter().any(|(_, place)| {
        let own = nearest_of(row, *place).map(|own| place.drop_to(own));
        let mut nearest = others().filter_map(|other| nearest_of(other, *place));
        nearest.any(|other| match own {
            Some(own) => place.drop_to(other) < 2 * own,
            None => 8 * place.shared_height(other) > place.height().min(other.height()),
        })
    })
}

fn joined(mut pieces: Vec<Piece<'_>>) -> Row {
    pieces.sort_by_key(|(_, place)| place.left());
    let first = pieces.first().map(|(_, place)| place.middle());
    let texts: Vec<&str> = pieces.iter().map(|(line, _)| line.text().trim()).collect();
    Row {
        middle: first.unwrap_or_default(),
        ..Row::new(texts.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::receipt::{Corners, LineText};

    fn piece(text: &str, x: i32, y: i32) -> ReceiptLine {
        sized(text, (x, y), (100, 20))
    }

    fn sized(text: &str, (x, y): (i32, i32), (width, height): (i32, i32)) -> ReceiptLine {
        let (right, bottom) = (x + width, y + height);
        let corners = [(x, y), (right, y), (right, bottom), (x, bottom)];
        let corners = Corners::new(corners).unwrap();
        ReceiptLine::new(LineText::new(text.to_owned()).ok().unwrap(), corners)
    }

    fn texts(lines: &[ReceiptLine]) -> Vec<String> {
        rows_of(lines).into_iter().map(|row| row.text).collect()
    }

    #[test]
    fn pieces_at_one_height_are_one_row_from_left_to_right_whatever_their_order() {
        let lines = [
            piece("5.000", 400, 52),
            piece("PAN", 0, 0),
            piece("TOTAL", 0, 50),
            piece("$", 300, 48),
        ];
        assert_eq!(texts(&lines), ["PAN", "TOTAL $ 5.000"]);
    }

    #[test]
    fn a_row_that_falls_is_followed_from_piece_to_piece() {
        let lines = [
            piece("TOTAL", 0, 100),
            piece("A PAGAR", 200, 108),
            piece("5.000", 400, 116),
            piece("CAMBIO", 0, 130),
        ];
        assert_eq!(texts(&lines), ["TOTAL A PAGAR 5.000", "CAMBIO"]);
    }

    #[test]
    fn pieces_that_share_less_than_half_their_height_are_two_rows() {
        assert_eq!(texts(&[piece("a", 0, 0), piece("b", 200, 10)]).len(), 1);
        assert_eq!(texts(&[piece("a", 0, 0), piece("b", 200, 11)]).len(), 2);
    }

    #[test]
    fn pieces_over_each_other_are_never_one_row() {
        let lines = [piece("a", 0, 0), piece("b", 0, 0), piece("c", 40, 2)];
        assert_eq!(texts(&lines), ["a", "b", "c"]);
    }

    #[test]
    fn a_row_with_a_piece_about_as_near_to_another_is_doubtful() {
        let doubts = |between| {
            let lines = [
                piece("TOTAL", 0, 100),
                piece("5.000", 400, between),
                piece("CAMBIO", 0, 120),
            ];
            let rows = rows_of(&lines).into_iter();
            rows.map(|row| row.is_doubtful).collect::<Vec<_>>()
        };
        assert_eq!(doubts(100), [false, false]);
        assert_eq!(doubts(106), [false, true]);
        assert_eq!(doubts(108), [true, true]);
        assert_eq!(doubts(120), [false, false]);
    }

    #[test]
    fn a_piece_twice_as_near_to_its_row_as_to_another_is_not_doubtful() {
        let lines = [
            piece("TOTAL", 0, 100),
            piece("5.000", 400, 107),
            piece("CAMBIO", 0, 121),
        ];
        assert!(!rows_of(&lines)[0].is_doubtful);
    }

    #[test]
    fn pieces_alone_in_their_rows_are_doubtful_when_they_share_over_an_eighth_of_their_height() {
        let doubts = |height, y| {
            let lines = [
                sized("a", (0, 0), (100, height)),
                sized("b", (200, y), (100, height)),
            ];
            let rows = rows_of(&lines).into_iter();
            rows.map(|row| row.is_doubtful).collect::<Vec<_>>()
        };
        assert_eq!(doubts(16, 13), [true, true]);
        assert_eq!(doubts(16, 14), [false, false]);
        // However small, far apart they share nothing.
        assert_eq!(doubts(1, 100), [false, false]);
    }

    #[test]
    fn a_piece_joins_the_row_it_shares_most_of_its_height_with() {
        // All of the low one's height is within the piece's, and four fifths of the high one's.
        let lines = [
            sized("low", (0, 20), (100, 10)),
            sized("high", (0, 16), (100, 20)),
            piece("5.000", 300, 20),
        ];
        assert_eq!(texts(&lines), ["low 5.000", "high"]);
    }

    #[test]
    fn a_piece_over_half_the_width_of_a_narrower_one_is_over_it() {
        let wide = |y| sized("wide", (900, y), (300, 20));
        let narrow = |y| sized("narrow", (1000, y), (100, 20));
        assert_eq!(texts(&[wide(0), narrow(1)]), ["wide", "narrow"]);
        assert_eq!(texts(&[narrow(0), wide(1)]), ["narrow", "wide"]);
        assert_eq!(texts(&[piece("a", 0, 0), piece("b", 50, 0)]), ["a b"]);
        assert_eq!(texts(&[piece("a", 0, 0), piece("b", 49, 0)]), ["a", "b"]);
    }

    #[test]
    fn a_blank_piece_is_no_row() {
        assert!(texts(&[piece("  ", 0, 0)]).is_empty());
    }
}
