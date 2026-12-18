//! The dollar's pairs (BAR-21 plan S8): the latest units of each currency per dollar, from the open
//! access of ExchangeRate-API, `https://open.er-api.com/v6/latest/USD`. One provider of the
//! template, `open_er_api`.
//!
//! Only the rates asked for are read, each from its text into a decimal, never through a float
//! (ADR-0008): a rate the caller does not ask for cannot refuse the document.

use std::collections::HashMap;
use std::fmt;

use barras_indicators::domain::cross::UnitsPerDollar;
use barras_kernel::Currency;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::value::RawValue;
use time::OffsetDateTime;
use time::error::ComponentRange;
use url::Url;

use crate::client::json;
use crate::error::{Cause, Kind};
use crate::{
    Attribution, BuildError, ClientSettings, ProviderClient, ProviderError, ProviderMetrics,
    SourceUrl, UserAgent,
};

/// The pairs' provider's name, which labels its metrics.
pub const NAME: &str = "open_er_api";

/// What Barras shows beside the pairs, as the source's terms ask.
pub const ATTRIBUTION: Attribution = Attribution {
    source: "ExchangeRate-API",
    text: "Rates By Exchange Rate API",
    link: "https://www.exchangerate-api.com",
};

/// The latest rates of the dollar: the time of the document, and the units per dollar of each
/// currency asked for that it carries, in the order asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsdRates {
    /// When the source last updated its rates.
    pub updated_at: OffsetDateTime,
    /// The units per dollar of each currency asked for that the document carries.
    pub pairs: Vec<UnitsPerDollar>,
}

/// A provider that reads the latest rates of the dollar from the document at its URL.
pub struct UsdPairsProvider {
    client: ProviderClient,
    latest: Url,
}

impl UsdPairsProvider {
    /// The provider of the document at `source`, its whole URL, as
    /// `https://open.er-api.com/v6/latest/USD`; its requests name `user_agent`.
    pub fn new(
        source: &SourceUrl,
        user_agent: &UserAgent,
        settings: ClientSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, BuildError> {
        Ok(Self {
            client: ProviderClient::new(NAME, user_agent, settings, metrics)?,
            latest: source.url().clone(),
        })
    }

    /// What Barras shows beside the pairs.
    pub fn attribution(&self) -> Attribution {
        ATTRIBUTION
    }

    /// Reads the latest rates of `currencies`; one the document lacks is left out. A `result`
    /// other than `success`, a base other than the dollar, a time that is not a whole number of
    /// seconds, or a rate asked for that is not an exact decimal makes the document
    /// `PROVIDER_UNEXPECTED_RESPONSE`.
    pub async fn fetch(&self, currencies: &[Currency]) -> Result<UsdRates, ProviderError> {
        self.client
            .get(&self.latest, |body| read(body, currencies))
            .await
    }
}

/// Names the source's host alone: a URL's user, path and query can hold a key.
impl fmt::Debug for UsdPairsProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UsdPairsProvider")
            .field("host", &self.latest.host_str().unwrap_or_default())
            .finish_non_exhaustive()
    }
}

/// The document of the latest rates: the members read, each rate kept as its text.
#[derive(Deserialize)]
struct Latest {
    result: Outcome,
    base_code: Base,
    time_last_update_unix: UpdatedAt,
    rates: HashMap<String, Box<RawValue>>,
}

/// The `result` of a document that carries the rates; any other is not the document.
#[derive(Deserialize)]
enum Outcome {
    #[serde(rename = "success")]
    Success,
}

/// The `base_code` of the dollar's rates; any other base is not the document.
#[derive(Deserialize)]
enum Base {
    #[serde(rename = "USD")]
    Dollar,
}

/// The document's time, a whole number of seconds since 1970 in UTC.
#[derive(Deserialize)]
#[serde(try_from = "i64")]
struct UpdatedAt(OffsetDateTime);

impl TryFrom<i64> for UpdatedAt {
    type Error = ComponentRange;

    fn try_from(seconds: i64) -> Result<Self, Self::Error> {
        OffsetDateTime::from_unix_timestamp(seconds).map(Self)
    }
}

/// The rates of `currencies` in `body`.
fn read(body: &[u8], currencies: &[Currency]) -> Result<UsdRates, Cause> {
    let Latest {
        result: Outcome::Success,
        base_code: Base::Dollar,
        time_last_update_unix: UpdatedAt(updated_at),
        rates,
    } = json(body)?;
    let pairs = currencies
        .iter()
        .filter_map(|&currency| {
            let rate = rates.get(currency.as_str())?;
            Some(units_per_dollar(currency, rate))
        })
        .collect::<Result<_, _>>()?;
    Ok(UsdRates { updated_at, pairs })
}

fn units_per_dollar(currency: Currency, rate: &RawValue) -> Result<UnitsPerDollar, Cause> {
    let units = exact(rate.get()).ok_or(Cause::new(Kind::NotAnExactDecimal))?;
    Ok(UnitsPerDollar { currency, units })
}

/// The decimal that `text`, a JSON value, writes; none when it is not a number, or when it has
/// more digits than a decimal holds. `from_scientific` rounds a mantissa of too many digits, so
/// the mantissa is read exactly first.
fn exact(text: &str) -> Option<Decimal> {
    match text.split_once(['e', 'E']) {
        None => Decimal::from_str_exact(text).ok(),
        Some((mantissa, _)) => {
            Decimal::from_str_exact(mantissa).ok()?;
            Decimal::from_scientific(text).ok()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decimal(text: &str) -> Decimal {
        Decimal::from_str_exact(text).unwrap()
    }

    #[test]
    fn a_number_is_read_exactly_with_or_without_an_exponent() {
        for (text, read) in [
            ("0.93337", "0.93337"),
            ("1e-5", "0.00001"),
            ("1.5E3", "1500"),
            ("2.5e+2", "250"),
            ("-0.0", "0"),
            ("940.7704", "940.7704"),
        ] {
            assert_eq!(exact(text), Some(decimal(read)), "{text}");
        }
    }

    #[test]
    fn a_value_that_is_not_a_number_or_has_more_digits_than_a_decimal_holds_is_refused() {
        for text in [
            r#""0.93337""#,
            r#""1e5""#,
            "true",
            "null",
            "[1]",
            // 29 decimals, and a mantissa past 2^96: a decimal would round either.
            "0.12345678901234567890123456789",
            "9.9999999999999999999999999999e2",
            "1e-29",
            "1e29",
        ] {
            assert_eq!(exact(text), None, "{text}");
        }
    }
}
