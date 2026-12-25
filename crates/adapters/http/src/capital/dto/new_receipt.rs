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
    /// order are the same receipt, wherever their boxes are.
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
    #[schema(required = true, nullable = false)]
    r#box: Option<ReceiptBox>,
}

/// The upright rectangle around a text, in whole pixels of the photo once turned upright, whose
/// origin is its top left corner: `x` grows to the right and `y` downwards. All the boxes of a
/// receipt are of one photo, at one scale.
#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReceiptBox {
    /// From the left of the photo to the left of the text.
    #[schema(required = true, nullable = false, minimum = 0, maximum = 100_000)]
    x: Option<u32>,
    /// From the top of the photo to the top of the text.
    #[schema(required = true, nullable = false, minimum = 0, maximum = 100_000)]
    y: Option<u32>,
    #[schema(required = true, nullable = false, minimum = 1, maximum = 100_000)]
    width: Option<u32>,
    #[schema(required = true, nullable = false, minimum = 1, maximum = 100_000)]
    height: Option<u32>,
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
        let box_key = format!("{key}.box");
        let text = refusals.require(&text_key, self.text);
        let text = text
            .and_then(|text| refusals.read(&text_key, receipt::LineText::new(text), IS_NOT_VALID));
        let place = refusals.require(&box_key, self.r#box);
        let place = place.and_then(|place| place.read(refusals, &box_key));
        Some(receipt::ReceiptLine::new(text?, place?))
    }
}

impl ReceiptBox {
    fn read(self, refusals: &mut Refusals, key: &str) -> Option<receipt::TextBox> {
        let mut side = |name, value| refusals.require(&format!("{key}.{name}"), value);
        let (x, y) = (side("x", self.x), side("y", self.y));
        let (width, height) = (side("width", self.width), side("height", self.height));
        let place = receipt::TextBox::new(x?, y?, width?, height?);
        refusals.read(key, place, IS_NOT_VALID)
    }
}
