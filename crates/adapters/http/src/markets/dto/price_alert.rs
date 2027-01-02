//! `NewPriceAlert`, `PriceAlertUpdate`, `PriceAlert` and `PriceAlerts`: the price alerts of a person
//! on Pro, as their routes take and answer them (BAR-53 spec §3.11).

use barras_kernel::UserId;
use barras_kernel::fixed_code::FixedCode;
use barras_markets::application::{CreatePriceAlertInput, EditPriceAlertInput};
use barras_markets::domain::market_number::MarketPrice;
use barras_markets::domain::price_alert::{self, PriceAlertId, PriceAsked};
use garde::Validate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::{Instrument, instrument_id};
use crate::error::ApiError;
use crate::extract::IS_NOT_VALID;
use crate::refusals::{Refusals, record_id, required};
use crate::timestamp::Timestamp;

/// An alert to make.
// No `Debug`: it holds what a person follows. Each required field is read as an `Option`, so that one
// missing is refused beside the others.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct NewPriceAlert {
    /// The alert's id, a UUID version 7 the app makes once and sends on every try.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = "uuid")]
    id: Option<String>,
    /// The instrument to watch. It never changes.
    #[garde(skip)]
    #[schema(required = true, nullable = false, format = "uuid")]
    instrument_id: Option<String>,
    /// The price to be told of, above zero, in the instrument's currency.
    #[garde(skip)]
    #[schema(
        required = true,
        nullable = false,
        pattern = r"^[0-9]{1,18}(\.[0-9]{1,18})?$",
        example = "90000.5"
    )]
    price: Option<String>,
}

/// What an alert becomes.
#[derive(Deserialize, Validate, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct PriceAlertUpdate {
    /// The price to be told of, above zero, in the instrument's currency: the one it had, to turn it
    /// on again, or another.
    #[garde(skip)]
    #[schema(
        required = true,
        nullable = false,
        pattern = r"^[0-9]{1,18}(\.[0-9]{1,18})?$",
        example = "90000.5"
    )]
    price: Option<String>,
}

/// A price the person asked to be told of.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PriceAlert {
    #[schema(format = "uuid")]
    id: String,
    instrument: Instrument,
    /// The price, a decimal string in the instrument's currency.
    #[schema(example = "90000.5")]
    price: String,
    /// `above`, when the instrument must rise to the price, or `below`, when it must fall to it: as
    /// its quote said when the alert was last turned on.
    direction: String,
    /// `waiting`, or `fired` once the price was reached: then it rests until it is turned on again.
    state: String,
    /// When it fired; `null` while it waits. RFC 3339, UTC.
    #[schema(value_type = Option<String>, format = DateTime)]
    fired_at: Option<Timestamp>,
}

/// The person's price alerts.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PriceAlerts {
    /// Those that wait and those that fired, the newest made first.
    #[schema(max_items = 200)]
    items: Vec<PriceAlert>,
}

impl NewPriceAlert {
    pub(crate) fn into_input(self, user: UserId) -> Result<CreatePriceAlertInput, ApiError> {
        let mut refusals = Refusals::default();
        let id = required(&mut refusals, "id", self.id.as_deref(), record_id);
        let instrument = self.instrument_id.as_deref();
        let instrument = required(&mut refusals, "instrumentId", instrument, instrument_id);
        let price = required(&mut refusals, "price", self.price.as_deref(), price);
        let ((id, instrument), price) = refusals.finish(id.zip(instrument).zip(price))?;
        Ok(CreatePriceAlertInput {
            user,
            id: PriceAlertId::from_uuid(id.as_uuid()),
            asked: PriceAsked { instrument, price },
        })
    }
}

impl PriceAlertUpdate {
    pub(crate) fn into_input(
        self,
        user: UserId,
        id: PriceAlertId,
    ) -> Result<EditPriceAlertInput, ApiError> {
        let mut refusals = Refusals::default();
        let price = required(&mut refusals, "price", self.price.as_deref(), price);
        let price = refusals.finish(price)?;
        Ok(EditPriceAlertInput { user, id, price })
    }
}

fn price(refusals: &mut Refusals, key: &str, text: &str) -> Option<MarketPrice> {
    refusals.read(key, MarketPrice::parse(text), IS_NOT_VALID)
}

impl From<price_alert::PriceAlert> for PriceAlert {
    fn from(alert: price_alert::PriceAlert) -> Self {
        Self {
            id: alert.id.to_string(),
            price: alert.level.price.decimal().to_string(),
            direction: alert.level.direction.code().to_owned(),
            state: alert.state().code().to_owned(),
            fired_at: alert.fired_at.map(Timestamp::from),
            instrument: alert.instrument.into(),
        }
    }
}

impl From<Vec<price_alert::PriceAlert>> for PriceAlerts {
    fn from(alerts: Vec<price_alert::PriceAlert>) -> Self {
        Self {
            items: alerts.into_iter().map(PriceAlert::from).collect(),
        }
    }
}
