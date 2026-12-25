//! `ReceiptLine`: a piece of text the phone found on a receipt, and where (BAR-43 spec §3.10).

use thiserror::Error;

/// The most characters a line holds, counted as Unicode scalar values.
const MOST_CHARACTERS: usize = 200;

/// How far from the photo's top left a corner may be, either way, in pixels.
const FURTHEST: i32 = 100_000;

/// A line of no character, or of too many. It never quotes the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a line of a receipt has 1 to 200 characters")]
pub struct LineTextNotValid;

/// A corner too far from the photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a corner lies within 100,000 pixels of the photo's top left, either way")]
pub struct CornersNotValid;

/// The corners of a text on the photo, in its pixels, `x` to the right and `y` down: clockwise from
/// the top left of the text as it is read, so that they say which way it runs. They may hold no area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Corners([(i32, i32); 4]);

impl Corners {
    /// Each corner is its `x` and its `y`.
    pub fn new(corners: [(i32, i32); 4]) -> Result<Self, CornersNotValid> {
        let is_near = |at: i32| (-FURTHEST..=FURTHEST).contains(&at);
        if !corners.iter().all(|(x, y)| is_near(*x) && is_near(*y)) {
            return Err(CornersNotValid);
        }
        Ok(Self(corners))
    }

    pub(super) fn points(self) -> [(i64, i64); 4] {
        self.0.map(|(x, y)| (x.into(), y.into()))
    }
}

/// The text of a line. No `Debug`: a receipt prints names, identity numbers and more.
#[derive(Clone, PartialEq, Eq)]
pub struct LineText(String);

impl LineText {
    /// Keeps the text as it was sent, which is what tells one receipt from another.
    pub fn new(text: String) -> Result<Self, LineTextNotValid> {
        if !(1..=MOST_CHARACTERS).contains(&text.chars().count()) {
            return Err(LineTextNotValid);
        }
        Ok(Self(text))
    }
}

/// A piece of text and its corners. No `Debug`, for the reason `LineText` gives.
#[derive(Clone, PartialEq, Eq)]
pub struct ReceiptLine {
    text: LineText,
    corners: Corners,
}

impl ReceiptLine {
    pub fn new(text: LineText, corners: Corners) -> Self {
        Self { text, corners }
    }

    pub fn text(&self) -> &str {
        &self.text.0
    }

    pub fn into_text(self) -> String {
        self.text.0
    }

    pub(super) fn corners(&self) -> Corners {
        self.corners
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_corner_lies_near_the_photo_and_may_be_outside_it() {
        let furthest = FURTHEST;
        for at in [(0, 0), (-furthest, furthest), (furthest, -furthest)] {
            assert!(Corners::new([at; 4]).is_ok());
        }
        for at in [
            (furthest + 1, 0),
            (0, furthest + 1),
            (-furthest - 1, 0),
            (0, -furthest - 1),
            (i32::MIN, i32::MAX),
        ] {
            let corners = [(0, 0), (0, 0), (0, 0), at];
            assert_eq!(Corners::new(corners), Err(CornersNotValid));
        }
    }

    #[test]
    fn a_line_has_1_to_200_characters_whatever_they_weigh() {
        let corners = Corners::new([(0, 0); 4]).unwrap();
        for text in ["a".to_owned(), " ".to_owned(), "ñ".repeat(200)] {
            let line = ReceiptLine::new(LineText::new(text.clone()).ok().unwrap(), corners);
            assert_eq!(line.text(), text);
            assert_eq!(line.into_text(), text);
        }
        for text in [String::new(), "a".repeat(201)] {
            assert_eq!(LineText::new(text).err(), Some(LineTextNotValid));
        }
    }
}
