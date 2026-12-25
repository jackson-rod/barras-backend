//! `ReceiptLine`: a piece of text the phone found on a receipt, and where (BAR-43 spec §3.10).

use thiserror::Error;

/// The most characters a line holds, counted as Unicode scalar values.
const MOST_CHARACTERS: usize = 200;

/// The furthest a box may start, and the most it may measure, in pixels.
const MOST_PIXELS: u32 = 100_000;

/// A line of no character, or of too many. It never quotes the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a line of a receipt has 1 to 200 characters")]
pub struct LineTextNotValid;

/// A box past the bounds of a photo, or of no area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a box starts within 100,000 pixels and measures 1 to 100,000 on each side")]
pub struct TextBoxNotValid;

/// Where a text is on the upright photo, in its pixels, from its top left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextBox {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

impl TextBox {
    pub fn new(x: u32, y: u32, width: u32, height: u32) -> Result<Self, TextBoxNotValid> {
        let is_side = |side: u32| (1..=MOST_PIXELS).contains(&side);
        if x > MOST_PIXELS || y > MOST_PIXELS || !is_side(width) || !is_side(height) {
            return Err(TextBoxNotValid);
        }
        Ok(Self {
            x,
            y,
            width,
            height,
        })
    }

    pub(super) fn left(self) -> u32 {
        self.x
    }

    pub(super) fn width(self) -> u32 {
        self.width
    }

    pub(super) fn height(self) -> u32 {
        self.height
    }

    /// Twice the height of its middle, which is whole.
    pub(super) fn middle(self) -> u32 {
        2 * self.y + self.height
    }

    /// How many pixels of height the two share.
    pub(super) fn shared_height(self, other: Self) -> u32 {
        shared((self.y, self.height), (other.y, other.height))
    }

    /// How many pixels of width the two share.
    pub(super) fn shared_width(self, other: Self) -> u32 {
        shared((self.x, self.width), (other.x, other.width))
    }

    /// How many pixels lie between the two from side to side: none when they meet.
    pub(super) fn gap(self, other: Self) -> u32 {
        let (left, right) = if self.x <= other.x {
            (self, other)
        } else {
            (other, self)
        };
        right.x.saturating_sub(left.x + left.width)
    }
}

/// What two spans, each a start and a length, have in common.
fn shared(one: (u32, u32), other: (u32, u32)) -> u32 {
    let end = (one.0 + one.1).min(other.0 + other.1);
    end.saturating_sub(one.0.max(other.0))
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

/// A piece of text and its box. No `Debug`, for the reason `LineText` gives.
#[derive(Clone, PartialEq, Eq)]
pub struct ReceiptLine {
    text: LineText,
    place: TextBox,
}

impl ReceiptLine {
    pub fn new(text: LineText, place: TextBox) -> Self {
        Self { text, place }
    }

    pub fn text(&self) -> &str {
        &self.text.0
    }

    pub fn into_text(self) -> String {
        self.text.0
    }

    pub(super) fn place(&self) -> TextBox {
        self.place
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_lies_within_its_bounds_and_has_an_area() {
        let most = MOST_PIXELS;
        for (x, y, width, height) in [(0, 0, 1, 1), (most, most, most, most)] {
            assert!(TextBox::new(x, y, width, height).is_ok());
        }
        for (x, y, width, height) in [
            (most + 1, 0, 1, 1),
            (0, most + 1, 1, 1),
            (0, 0, 0, 1),
            (0, 0, 1, 0),
            (0, 0, most + 1, 1),
            (0, 0, 1, most + 1),
            (u32::MAX, u32::MAX, u32::MAX, u32::MAX),
        ] {
            assert_eq!(TextBox::new(x, y, width, height), Err(TextBoxNotValid));
        }
    }

    #[test]
    fn a_line_has_1_to_200_characters_whatever_they_weigh() {
        let place = TextBox::new(0, 0, 1, 1).unwrap();
        for text in ["a".to_owned(), " ".to_owned(), "ñ".repeat(200)] {
            let line = ReceiptLine::new(LineText::new(text.clone()).ok().unwrap(), place);
            assert_eq!(line.text(), text);
            assert_eq!(line.into_text(), text);
        }
        for text in [String::new(), "a".repeat(201)] {
            assert_eq!(LineText::new(text).err(), Some(LineTextNotValid));
        }
    }

    #[test]
    fn two_boxes_share_what_they_have_in_common_and_the_gap_is_between_them() {
        let one = TextBox::new(10, 10, 20, 10).unwrap();
        let other = TextBox::new(50, 15, 10, 10).unwrap();
        assert_eq!((one.shared_height(other), one.shared_width(other)), (5, 0));
        assert_eq!((one.gap(other), other.gap(one)), (20, 20));
        assert_eq!((one.shared_width(one), one.gap(one)), (20, 0));
        assert_eq!(one.middle(), 30);
    }
}
