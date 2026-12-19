//! `NewMovement`: the body of `POST /api/v1/investments/{id}/movements`.

use barras_capital::application::RecordMovementInput;
use barras_capital::domain::amount::Amount;
use barras_capital::domain::investment::InvestmentId;
use barras_capital::domain::movement::{self, MovementFigures};
use barras_capital::domain::movement_kind::{MovementKind, MovementShape};
use barras_capital::domain::quantity::{Quantity, UnitPrice};
use barras_kernel::UserId;
use garde::Validate;
use serde::Deserialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use utoipa::ToSchema;

use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::Refusals;

/// A movement to record. Its kind says which figures it carries, each of them required: `buy`
/// and `sell` a quantity and a unit price, `price_update` a unit price, and any other an amount.
/// A figure its kind does not carry is `null` or left out.
// No `Debug`: it holds what a person bought, sold or saved.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewMovement {
    /// `buy`, `sell` or `price_update` for `crypto`; those and `dividend` for `stocks`;
    /// `deposit`, `withdrawal` or `interest` for `bank`.
    // Read as an `Option`, as the date is, so that one answer names them missing beside every
    // other field: serde would stop at the first field it misses.
    #[garde(skip)]
    #[schema(required = true, nullable = false)]
    kind: Option<String>,
    /// When it happened, in RFC 3339 with its offset, from 1900 to now.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = DateTime)]
    occurred_at: Option<String>,
    /// How much was bought or sold: above zero, as a decimal string of at most 28 significant
    /// digits.
    #[garde(skip)]
    #[schema(pattern = r"^[0-9]{1,18}(\.[0-9]{1,18})?$")]
    quantity: Option<String>,
    /// The price of one unit, in the investment's currency: 0 or more, as a decimal string of at
    /// most 28 significant digits.
    #[garde(skip)]
    #[schema(pattern = r"^[0-9]{1,18}(\.[0-9]{1,18})?$")]
    unit_price: Option<String>,
    /// The money moved, in the investment's currency: above zero, as a decimal string with at
    /// most two places.
    #[garde(skip)]
    #[schema(pattern = r"^[0-9]{1,18}(\.[0-9]{1,2})?$")]
    amount: Option<String>,
}

impl NewMovement {
    pub(crate) fn into_input(
        self,
        user: UserId,
        investment: InvestmentId,
    ) -> Result<RecordMovementInput, ApiError> {
        let mut refusals = Refusals::default();
        let kind = required(&mut refusals, "kind", self.kind.as_deref(), Refusals::code);
        let occurred_at = required(
            &mut refusals,
            "occurredAt",
            self.occurred_at.as_deref(),
            instant,
        );
        let figures = self.figures(&mut refusals, kind.map(MovementKind::shape));
        let movement = kind
            .zip(occurred_at)
            .zip(figures)
            .and_then(|((kind, at), figures)| {
                // It refuses nothing: the figures were read by the kind's own shape.
                let movement = movement::NewMovement::new(kind, at, figures);
                refusals.read("kind", movement, IS_NOT_VALID)
            });
        Ok(RecordMovementInput {
            user,
            investment,
            movement: refusals.finish(movement)?,
        })
    }

    /// The figures a kind of `shape` carries. Without a kind, nothing tells which figures belong,
    /// so each one sent is judged by its form alone.
    fn figures(
        &self,
        refusals: &mut Refusals,
        shape: Option<MovementShape>,
    ) -> Option<MovementFigures> {
        let sent_quantity = self.quantity.as_deref();
        let sent_unit_price = self.unit_price.as_deref();
        let sent_amount = self.amount.as_deref();
        match shape {
            Some(MovementShape::Trade) => {
                refuse_sent(refusals, "amount", sent_amount);
                let quantity = required(refusals, "quantity", sent_quantity, quantity);
                let unit_price = required(refusals, "unitPrice", sent_unit_price, unit_price);
                let (quantity, unit_price) = quantity.zip(unit_price)?;
                Some(MovementFigures::Trade {
                    quantity,
                    unit_price,
                })
            }
            Some(MovementShape::Price) => {
                refuse_sent(refusals, "quantity", sent_quantity);
                refuse_sent(refusals, "amount", sent_amount);
                let unit_price = required(refusals, "unitPrice", sent_unit_price, unit_price)?;
                Some(MovementFigures::Price { unit_price })
            }
            Some(MovementShape::Cash) => {
                refuse_sent(refusals, "quantity", sent_quantity);
                refuse_sent(refusals, "unitPrice", sent_unit_price);
                let amount = required(refusals, "amount", sent_amount, amount)?;
                Some(MovementFigures::Cash { amount })
            }
            None => {
                sent_quantity.and_then(|text| quantity(refusals, "quantity", text));
                sent_unit_price.and_then(|text| unit_price(refusals, "unitPrice", text));
                sent_amount.and_then(|text| amount(refusals, "amount", text));
                None
            }
        }
    }
}

/// A field that must be there, read by `read`.
fn required<T>(
    refusals: &mut Refusals,
    key: &str,
    sent: Option<&str>,
    read: impl FnOnce(&mut Refusals, &str, &str) -> Option<T>,
) -> Option<T> {
    let text = refusals.require(key, sent)?;
    read(refusals, key, text)
}

/// Refuses a figure the kind does not carry, whatever it says.
fn refuse_sent(refusals: &mut Refusals, key: &str, sent: Option<&str>) {
    if sent.is_some() {
        refusals.refuse(key, IS_NOT_VALID);
    }
}

fn instant(refusals: &mut Refusals, key: &str, text: &str) -> Option<OffsetDateTime> {
    refusals.read(key, OffsetDateTime::parse(text, &Rfc3339), IS_NOT_VALID)
}

fn quantity(refusals: &mut Refusals, key: &str, text: &str) -> Option<Quantity> {
    refusals.read(key, Quantity::parse(text), IS_NOT_VALID)
}

fn unit_price(refusals: &mut Refusals, key: &str, text: &str) -> Option<UnitPrice> {
    refusals.read(key, UnitPrice::parse(text), IS_NOT_VALID)
}

fn amount(refusals: &mut Refusals, key: &str, text: &str) -> Option<Amount> {
    let amount = refusals.amount(key, text)?;
    refusals.read(key, Amount::new(amount), IS_NOT_VALID)
}
