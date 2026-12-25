//! `NewReceipt`: the body of `POST /api/v1/receipts`, the text of a receipt as the phone read it.

use barras_capital::application::ReadReceiptInput;
use barras_capital::domain::account::AccountId;
use barras_capital::domain::receipt::{self, MOST_LINES};
use barras_kernel::UserId;
use garde::Validate;
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// The text of a receipt, read on the phone. It is never stored: the draft keeps the merchant, the
/// date and the total alone.
// No `Debug`: a receipt prints names, identity numbers and more.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewReceipt {
    /// The account the person picked; `null` or left out for none.
    #[garde(skip)]
    #[schema(format = "uuid")]
    account_id: Option<String>,
    /// The pieces of text the phone found, in the order it found them. The same texts in the same
    /// order are the same receipt, wherever their corners are.
    // Each required field is read as an `Option`, for the reason `NewMovement` gives.
    #[garde(skip)]
    #[schema(required = true, nullable = false, min_items = 1, max_items = 300)]
    lines: Option<Vec<ReceiptLine>>,
}

/// A piece of text on a receipt, and where it is.
#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReceiptLine {
    /// The text as it was recognised: 1 to 200 characters, counted as Unicode code points.
    #[schema(required = true, nullable = false, min_length = 1, max_length = 200)]
    text: Option<String>,
    /// The four corners of the text, clockwise from the top left of the text as it is read, so that a
    /// photo tilted or turned on its side is read too. A line whose corners hold no area is taken, but
    /// nothing is read from it.
    #[schema(required = true, nullable = false, min_items = 4, max_items = 4)]
    corners: Option<Vec<ReceiptCorner>>,
}

/// A corner of a text, in whole pixels of the photo, whose origin is its top left corner. It may fall
/// outside the photo. All the corners of a receipt are of one photo, at one scale.
#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReceiptCorner {
    /// It grows to the right.
    #[schema(required = true, nullable = false, minimum = -100_000, maximum = 100_000)]
    x: Option<i32>,
    /// It grows downwards.
    #[schema(required = true, nullable = false, minimum = -100_000, maximum = 100_000)]
    y: Option<i32>,
}

impl NewReceipt {
    pub(crate) fn into_input(self, user: UserId) -> Result<ReadReceiptInput, ApiError> {
        let mut refusals = Refusals::default();
        let account = refusals.optional(self.account_id, |refusals, id| {
            refusals.read("accountId", AccountId::parse(id), IS_NOT_VALID)
        });
        let lines = refusals.require("lines", self.lines);
        let lines = lines.and_then(|lines| lines_of(&mut refusals, lines));
        let read = account.zip(lines);
        let (account, lines) = refusals.finish(read)?;
        Ok(ReadReceiptInput {
            user,
            account,
            lines,
        })
    }
}

/// Each line by its rule, each refused at its item. A list too long is refused at `lines` before any
/// item is read: a body of 1 MiB would name hundreds of thousands.
fn lines_of(refusals: &mut Refusals, lines: Vec<ReceiptLine>) -> Option<Vec<receipt::ReceiptLine>> {
    if !(1..=MOST_LINES).contains(&lines.len()) {
        refusals.refuse("lines", IS_NOT_VALID);
        return None;
    }
    // Every line is read, so that every one that breaks a rule is named.
    let read: Vec<_> = lines
        .into_iter()
        .enumerate()
        .map(|(at, line)| line.read(refusals, &format!("lines[{at}]")))
        .collect();
    read.into_iter().collect()
}

impl ReceiptLine {
    fn read(self, refusals: &mut Refusals, key: &str) -> Option<receipt::ReceiptLine> {
        let text_key = format!("{key}.text");
        let corners_key = format!("{key}.corners");
        let text = refusals.require(&text_key, self.text);
        let text = text
            .and_then(|text| refusals.read(&text_key, receipt::LineText::new(text), IS_NOT_VALID));
        let corners = refusals.require(&corners_key, self.corners);
        let corners = corners.and_then(|corners| corners_of(refusals, &corners_key, corners));
        Some(receipt::ReceiptLine::new(text?, corners?))
    }
}

fn corners_of(
    refusals: &mut Refusals,
    key: &str,
    corners: Vec<ReceiptCorner>,
) -> Option<receipt::Corners> {
    let Ok(corners) = <[ReceiptCorner; 4]>::try_from(corners) else {
        refusals.refuse(key, IS_NOT_VALID);
        return None;
    };
    let mut at = 0;
    let corners = corners.map(|corner| {
        let mut side = |name, value| refusals.require(&format!("{key}[{at}].{name}"), value);
        let (x, y) = (side("x", corner.x), side("y", corner.y));
        at += 1;
        x.zip(y)
    });
    let [first, second, third, fourth] = corners;
    let corners = receipt::Corners::new([first?, second?, third?, fourth?]);
    refusals.read(key, corners, IS_NOT_VALID)
}
