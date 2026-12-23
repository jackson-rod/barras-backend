//! The TRM, the market's representative rate of the peso to the dollar (BAR-21 plan S8): the rows
//! of the dataset `32sa-8pi3` of datos.gov.co, in which the Superintendencia Financiera de Colombia
//! publishes the rate of each period. One provider of the template, `datos_gov_co`.
//!
//! This adapter reads each row whole or refuses the document; whether a value read is a rate is
//! the indicators module's decision (BAR-21 plan R7).

use std::fmt;

use barras_indicators::domain::trm::TrmPeriod;
use rust_decimal::Decimal;
use serde::Deserialize;
use thiserror::Error;
use time::Date;
use time::format_description::BorrowedFormatItem;
use time::macros::format_description;
use url::Url;

use crate::{
    Attribution, BuildError, ClientSettings, ProviderClient, ProviderError, ProviderMetrics,
    SourceUrl, UserAgent,
};

/// The TRM's provider's name, which labels its metrics.
pub const NAME: &str = "datos_gov_co";

/// What Barras shows beside the TRM: the dataset's publisher and its licence.
pub const ATTRIBUTION: Attribution = Attribution {
    source: "Superintendencia Financiera de Colombia",
    text: "TRM by the Superintendencia Financiera de Colombia, on datos.gov.co, CC BY-SA 4.0.",
    link: "https://www.datos.gov.co/d/32sa-8pi3",
};

/// The rows the provider asks for, the latest, newest first: a month of periods, whatever the job
/// missed. It reads no more: a source that ignores `$limit` is refused, so that its rows never
/// flood the job's warnings.
const ROWS: usize = 30;

/// A day as the datasets of datos.gov.co write it, which must be at midnight:
/// `2026-12-18T00:00:00.000`.
pub(crate) const DAY: &[BorrowedFormatItem<'_>] =
    format_description!("[year]-[month]-[day]T00:00:00.000");

/// A provider that reads the latest periods of the TRM from the dataset at its URL.
pub struct TrmProvider {
    client: ProviderClient,
    rows: Url,
}

impl TrmProvider {
    /// The provider of the dataset at `source`, its whole URL, as
    /// `https://www.datos.gov.co/resource/32sa-8pi3.json`; its requests name `user_agent`.
    pub fn new(
        source: &SourceUrl,
        user_agent: &UserAgent,
        settings: ClientSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, BuildError> {
        let mut rows = source.url().clone();
        // The query is the provider's alone, so one the URL carries is dropped, never sent beside
        // it.
        rows.set_query(None);
        rows.query_pairs_mut()
            .append_pair("$order", "vigenciadesde DESC")
            .append_pair("$limit", &ROWS.to_string());
        Ok(Self {
            client: ProviderClient::new(NAME, user_agent, settings, metrics)?,
            rows,
        })
    }

    /// What Barras shows beside the TRM.
    pub fn attribution(&self) -> Attribution {
        ATTRIBUTION
    }

    /// Reads the latest periods, newest first, at most `ROWS`. A row in pesos whose days are at
    /// midnight and whose value is an exact decimal is a period; any other, or more rows than
    /// `ROWS`, makes the document `PROVIDER_UNEXPECTED_RESPONSE`.
    pub async fn fetch(&self) -> Result<Vec<TrmPeriod>, ProviderError> {
        let TrmRows(periods) = self.client.get_json(&self.rows).await?;
        Ok(periods)
    }
}

/// Names the source's host alone: a URL's user, path and query can hold a key.
impl fmt::Debug for TrmProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TrmProvider")
            .field("host", &self.rows.host_str().unwrap_or_default())
            .finish_non_exhaustive()
    }
}

/// A row of the dataset as published, each member a string.
#[derive(Deserialize)]
struct PublishedRow {
    valor: String,
    unidad: String,
    vigenciadesde: String,
    vigenciahasta: String,
}

/// A row read into its period, so that a row refused is refused where serde_json reads it, which
/// keeps its place in the body.
#[derive(Deserialize)]
#[serde(try_from = "PublishedRow")]
struct TrmRow(TrmPeriod);

/// The rows of a document read into their periods, at most `ROWS`. A document of more is refused
/// in the decode, inside the attempt, once its every row is read: with no place in the body.
#[derive(Deserialize)]
#[serde(try_from = "Vec<TrmRow>")]
struct TrmRows(Vec<TrmPeriod>);

/// A document of more rows than the provider asks for. serde_json keeps no place for it, and never
/// this sentence.
#[derive(Debug, Error)]
#[error("more rows than the provider asks for")]
struct TooManyRows;

impl TryFrom<Vec<TrmRow>> for TrmRows {
    type Error = TooManyRows;

    fn try_from(rows: Vec<TrmRow>) -> Result<Self, Self::Error> {
        if rows.len() > ROWS {
            return Err(TooManyRows);
        }
        Ok(Self(
            rows.into_iter().map(|TrmRow(period)| period).collect(),
        ))
    }
}

/// A row that is not a period of the TRM. serde_json keeps where it is, never this sentence.
#[derive(Debug, Error)]
#[error("not a period of the TRM")]
struct NotAPeriod;

impl TryFrom<PublishedRow> for TrmRow {
    type Error = NotAPeriod;

    fn try_from(row: PublishedRow) -> Result<Self, Self::Error> {
        if row.unidad != "COP" {
            return Err(NotAPeriod);
        }
        Ok(Self(TrmPeriod {
            first_day: day(&row.vigenciadesde)?,
            last_day: day(&row.vigenciahasta)?,
            value: Decimal::from_str_exact(&row.valor).map_err(|_| NotAPeriod)?,
        }))
    }
}

/// The day `text` writes, at midnight; any other text is not a period's day.
fn day(text: &str) -> Result<Date, NotAPeriod> {
    Date::parse(text, DAY).map_err(|_| NotAPeriod)
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;

    #[test]
    fn a_day_is_read_at_midnight_alone() {
        assert_eq!(
            day("2026-12-18T00:00:00.000").unwrap(),
            date!(2026 - 12 - 18)
        );
        for text in [
            "2026-12-18T00:00:00.001",
            "2026-12-18T12:00:00.000",
            "2026-12-18",
            "2026-12-18T00:00:00.000Z",
            "2026-02-30T00:00:00.000",
        ] {
            assert!(day(text).is_err(), "{text}");
        }
    }
}
