//! The rows of a receipt: a label and its amount are often two pieces of text on one row.

use super::line::{ReceiptLine, TextBox};
use super::token::{Token, tokens_of};

/// A row, its pieces joined from left to right.
pub(super) struct Row {
    pub text: String,
    pub tokens: Vec<Token>,
}

impl Row {
    pub(super) fn new(text: String) -> Self {
        let tokens = tokens_of(&text);
        Self { text, tokens }
    }

    pub(super) fn words(&self) -> impl Iterator<Item = &str> {
        self.tokens.iter().filter_map(Token::word)
    }

    pub(super) fn has_any(&self, words: &[&str]) -> bool {
        self.words().any(|word| words.contains(&word))
    }
}

/// The rows of `lines` from top to bottom.
pub(super) fn rows_of(lines: &[ReceiptLine]) -> Vec<Row> {
    let mut pieces: Vec<&ReceiptLine> = lines
        .iter()
        .filter(|line| !line.text().trim().is_empty())
        .collect();
    pieces.sort_by_key(|piece| (piece.place().middle(), piece.place().left()));

    let mut rows: Vec<Vec<&ReceiptLine>> = Vec::new();
    for piece in pieces {
        let closest = rows
            .iter_mut()
            .filter_map(|row| closeness(row, piece.place()).map(|closeness| (closeness, row)))
            .max_by_key(|(closeness, _)| *closeness);
        match closest {
            Some((_, row)) => row.push(piece),
            None => rows.push(vec![piece]),
        }
    }
    rows.into_iter().map(joined).collect()
}

/// How much of its height, in thousandths, a piece at `place` shares with the nearest piece of the
/// row: the nearest, since on a tilted photo a row climbs or falls from one end to the other. `None`
/// when that is under half, or when the piece lies over or under one of the row's.
fn closeness(row: &[&ReceiptLine], place: TextBox) -> Option<u32> {
    let covers = |piece: &&ReceiptLine| {
        let other = piece.place();
        2 * place.shared_width(other) > place.width().min(other.width())
    };
    if row.iter().any(covers) {
        return None;
    }
    let nearest = row.iter().min_by_key(|piece| place.gap(piece.place()))?;
    let nearest = nearest.place();
    let height = place.height().min(nearest.height());
    let shared = place.shared_height(nearest);
    // At most 100,000 pixels, a thousand times, is within a `u32`.
    (2 * shared >= height).then(|| shared * 1_000 / height)
}

fn joined(mut pieces: Vec<&ReceiptLine>) -> Row {
    pieces.sort_by_key(|piece| piece.place().left());
    let texts: Vec<&str> = pieces.iter().map(|piece| piece.text().trim()).collect();
    Row::new(texts.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::receipt::LineText;

    fn piece(text: &str, x: u32, y: u32) -> ReceiptLine {
        let place = TextBox::new(x, y, 100, 20).unwrap();
        ReceiptLine::new(LineText::new(text.to_owned()).ok().unwrap(), place)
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
    fn a_tilted_row_is_followed_from_piece_to_piece() {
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
    fn a_blank_piece_is_no_row() {
        assert!(texts(&[piece("  ", 0, 0)]).is_empty());
    }
}
