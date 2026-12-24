//! DANE's inflation and unemployment, as the OECD republishes them (BAR-32 spec §3.13; BAR-39 plan
//! R1 to R3): a series of its SDMX service, in SDMX-JSON 1.0. One provider of the template, `oecd`.
//!
//! This adapter holds the document to the series it asked for, or refuses it, and reads each value
//! from the number's text, never through a float (ADR-0008). Whether a period and its value make a
//! month of the series is the indicators module's decision.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

use async_trait::async_trait;
use barras_indicators::domain::errors::IndicatorsError;
use barras_indicators::domain::observation::PublishedMonth;
use barras_indicators::domain::period::Period;
use barras_indicators::domain::series::Series;
use barras_indicators::ports::SeriesSource;
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::value::RawValue;
use url::Url;

use crate::client::json;
use crate::error::{Cause, Kind};
use crate::exact::exact;
use crate::{
    Attribution, BuildError, ClientSettings, ProviderClient, ProviderError, ProviderMetrics,
    SourceUrl, UserAgent,
};

/// The provider's name, which labels its metrics.
const NAME: &str = "oecd";

/// What Barras shows beside the figures.
pub const ATTRIBUTION: Attribution = Attribution {
    source: "DANE",
    text: "Fuente: DANE, vía OCDE",
    link: "https://data-explorer.oecd.org/",
};

/// The longest document read: some thirty times a whole history, of 35 KB on 2026-12-23.
const LONGEST_DOCUMENT: usize = 1024 * 1024;

/// The dimension of the periods.
const TIME: &str = "TIME_PERIOD";

/// A series as the service names it: where it is, and what each of its dimensions must be.
struct Published {
    path: &'static str,
    dimensions: &'static [(&'static str, &'static str)],
}

const INFLATION: Published = Published {
    path: "OECD.SDD.TPS,DSD_PRICES@DF_PRICES_ALL,1.0/COL.M.N.CPI.PA._T.N.GY",
    dimensions: &[
        ("REF_AREA", "COL"),
        ("FREQ", "M"),
        ("METHODOLOGY", "N"),
        ("MEASURE", "CPI"),
        ("UNIT_MEASURE", "PA"),
        ("EXPENDITURE", "_T"),
        ("ADJUSTMENT", "N"),
        // The change over a year.
        ("TRANSFORMATION", "GY"),
    ],
};

const UNEMPLOYMENT: Published = Published {
    path: "OECD.SDD.TPS,DSD_LFS@DF_IALFS_UNE_M,1.0/COL..._Z.N._T.Y_GE15..M",
    dimensions: &[
        ("REF_AREA", "COL"),
        ("FREQ", "M"),
        ("MEASURE", "UNE_LF_M"),
        // Of the labour force.
        ("UNIT_MEASURE", "PT_LF_SUB"),
        ("TRANSFORMATION", "_Z"),
        // Not seasonally adjusted.
        ("ADJUSTMENT", "N"),
        ("SEX", "_T"),
        ("AGE", "Y_GE15"),
    ],
};

fn published(series: Series) -> &'static Published {
    match series {
        Series::Inflation => &INFLATION,
        Series::Unemployment => &UNEMPLOYMENT,
    }
}

/// A provider that reads the series from the OECD's SDMX service.
pub struct OecdProvider {
    client: ProviderClient,
    base: Url,
}

impl OecdProvider {
    /// The provider of the API at `source`, as `https://sdmx.oecd.org/public/rest/data`, with or
    /// without a final slash; its requests name `user_agent`. It reads at most 1 MiB, or less when
    /// `settings` say so.
    pub fn new(
        source: &SourceUrl,
        user_agent: &UserAgent,
        settings: ClientSettings,
        metrics: &ProviderMetrics,
    ) -> Result<Self, BuildError> {
        Ok(Self {
            client: ProviderClient::new(
                NAME,
                user_agent,
                settings.reading_at_most(LONGEST_DOCUMENT),
                metrics,
            )?
            .accepting_json(),
            base: source.url().clone(),
        })
    }

    /// What Barras shows beside the figures.
    pub fn attribution(&self) -> Attribution {
        ATTRIBUTION
    }

    /// Reads the months of `series` from `from` on, in the order the source gives them. A document
    /// that is not that series alone, or whose values do not each name a period of their own, is
    /// `PROVIDER_UNEXPECTED_RESPONSE`; a period without data is `PROVIDER_REJECTED`, by the
    /// source's 404.
    pub async fn fetch(
        &self,
        series: Series,
        from: Period,
    ) -> Result<Vec<PublishedMonth>, ProviderError> {
        let published = published(series);
        let mut url = self.base.clone();
        let base = self.base.path().trim_end_matches('/');
        url.set_path(&format!("{base}/{}", published.path));
        // The client's `Accept` alone brings another, older layout (R1).
        url.set_query(Some(&format!("startPeriod={from}&format=jsondata")));
        self.client.get(&url, |body| read(body, published)).await
    }
}

#[async_trait]
impl SeriesSource for OecdProvider {
    async fn months(
        &self,
        series: Series,
        from: Period,
    ) -> Result<Vec<PublishedMonth>, IndicatorsError> {
        let read = self.fetch(series, from).await;
        read.map_err(|error| IndicatorsError::SeriesFailed(error.into()))
    }
}

/// Names the source's host alone: a URL's user, path and query can hold a key.
impl fmt::Debug for OecdProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OecdProvider")
            .field("host", &self.base.host_str().unwrap_or_default())
            .finish_non_exhaustive()
    }
}

/// An SDMX-JSON message, of which only what names and holds the values is read.
#[derive(Deserialize)]
struct Message {
    data: Data,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Data {
    structure: Structure,
    data_sets: Vec<DataSet>,
}

#[derive(Deserialize)]
struct Structure {
    dimensions: Dimensions,
}

/// The dimensions of the series, in the order of its key, and those of its values.
#[derive(Deserialize)]
struct Dimensions {
    series: Vec<Dimension>,
    observation: Vec<Dimension>,
}

#[derive(Deserialize)]
struct Dimension {
    id: String,
    values: Vec<DimensionValue>,
}

#[derive(Deserialize)]
struct DimensionValue {
    id: String,
}

/// The series of a data set, by its key: the index of its value in each dimension, joined by `:`.
#[derive(Deserialize)]
struct DataSet {
    series: HashMap<String, SeriesValues>,
}

/// The values of a series, by the index of their period; each a list of which the first is the
/// value, kept as its text, and the rest are its attributes.
#[derive(Deserialize)]
struct SeriesValues {
    observations: HashMap<String, Vec<Box<RawValue>>>,
}

/// The months of the one series in `body`, which must be the one asked for.
fn read(body: &[u8], asked: &Published) -> Result<Vec<PublishedMonth>, Cause> {
    let Message {
        data:
            Data {
                structure: Structure { dimensions },
                data_sets,
            },
    } = json(body)?;
    let not_the_series = || Cause::new(Kind::NotTheSeries);
    let [data_set] = data_sets.as_slice() else {
        return Err(not_the_series());
    };
    let mut series = data_set.series.iter();
    let (Some((key, values)), None) = (series.next(), series.next()) else {
        return Err(not_the_series());
    };
    let named = coordinates(key, &dimensions.series).ok_or_else(not_the_series)?;
    if !asked.dimensions.iter().all(|pair| named.contains(pair)) {
        return Err(not_the_series());
    }
    let [
        Dimension {
            id,
            values: periods,
        },
    ] = dimensions.observation.as_slice()
    else {
        return Err(not_the_series());
    };
    if id != TIME {
        return Err(not_the_series());
    }
    months(&values.observations, periods)
}

/// Each dimension of a series with its value, by their ids; none when the key does not name one
/// value in each.
fn coordinates<'a>(key: &str, dimensions: &'a [Dimension]) -> Option<Vec<(&'a str, &'a str)>> {
    let indices: Vec<&str> = key.split(':').collect();
    if indices.len() != dimensions.len() {
        return None;
    }
    indices
        .iter()
        .zip(dimensions)
        .map(|(index, dimension)| {
            let value = at(index, &dimension.values)?;
            Some((dimension.id.as_str(), value.id.as_str()))
        })
        .collect()
}

fn at<'a>(index: &str, values: &'a [DimensionValue]) -> Option<&'a DimensionValue> {
    values.get(index.parse::<usize>().ok()?)
}

/// The values, each with its period, in the order of the periods' list. No two share a period.
fn months(
    observations: &HashMap<String, Vec<Box<RawValue>>>,
    periods: &[DimensionValue],
) -> Result<Vec<PublishedMonth>, Cause> {
    let misnumbered = || Cause::new(Kind::PeriodsMisnumbered);
    let mut placed = BTreeMap::new();
    for (index, observation) in observations {
        let index: usize = index.parse().map_err(|_| misnumbered())?;
        if placed.insert(index, observation).is_some() {
            return Err(misnumbered());
        }
    }
    let mut seen = HashSet::new();
    placed
        .into_iter()
        .map(|(index, observation)| {
            let period = periods.get(index).ok_or_else(misnumbered)?;
            if !seen.insert(period.id.as_str()) {
                return Err(misnumbered());
            }
            Ok(PublishedMonth {
                period: period.id.clone(),
                value: value(observation)?,
            })
        })
        .collect()
}

/// The value of an observation; none when the source gives none, as `null` or an empty list.
fn value(observation: &[Box<RawValue>]) -> Result<Option<Decimal>, Cause> {
    match observation.first().map(|value| value.get()) {
        None | Some("null") => Ok(None),
        Some(text) => exact(text)
            .map(Some)
            .ok_or(Cause::new(Kind::NotAnExactDecimal)),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const MONTHS: &str = include_str!("../tests/fixtures/oecd/inflation_months.json");

    fn decimal(text: &str) -> Decimal {
        Decimal::from_str_exact(text).unwrap()
    }

    /// The captured document with the value at `pointer` replaced.
    fn with(pointer: &str, value: Value) -> Vec<u8> {
        let mut document: Value = serde_json::from_str(MONTHS).unwrap();
        *document.pointer_mut(pointer).unwrap() = value;
        serde_json::to_vec(&document).unwrap()
    }

    fn refused(body: &[u8]) -> Kind {
        read(body, &INFLATION).unwrap_err().kind()
    }

    const DIMENSIONS: &str = "/data/structure/dimensions";
    const SERIES: &str = "/data/dataSets/0/series";
    const OBSERVATIONS: &str = "/data/dataSets/0/series/0:0:0:0:0:0:0:0/observations";

    #[test]
    fn a_value_is_read_from_its_text_and_not_through_a_float() {
        // A float would drop the last digits.
        let exact = MONTHS.replacen("6.6171", "6.61710000000000000001", 1);
        let months = read(exact.as_bytes(), &INFLATION).unwrap();
        let november = months.iter().find(|month| month.period == "2026-11");
        assert_eq!(
            november.unwrap().value,
            Some(decimal("6.61710000000000000001"))
        );
    }

    #[test]
    fn the_months_come_in_the_order_the_source_lists_them() {
        let months = read(MONTHS.as_bytes(), &INFLATION).unwrap();
        let periods: Vec<_> = months.iter().map(|month| month.period.as_str()).collect();
        assert_eq!(
            periods,
            ["2018-02", "2026-11", "2026-10", "2026-08", "2026-09"]
        );
    }

    #[test]
    fn a_month_without_a_value_and_a_period_that_is_no_month_are_handed_over() {
        for empty in [json!([null, 0]), json!([])] {
            let body = with(&format!("{OBSERVATIONS}/1"), empty);
            let months = read(&body, &INFLATION).unwrap();
            let valueless: Vec<_> = months
                .iter()
                .filter(|month| month.value.is_none())
                .collect();
            assert_eq!(valueless.len(), 1);
            assert_eq!(valueless[0].period, "2026-11");
        }

        let quarter = format!("{DIMENSIONS}/observation/0/values/1/id");
        let months = read(&with(&quarter, json!("2026-Q4")), &INFLATION).unwrap();
        assert!(months.iter().any(|month| month.period == "2026-Q4"));
    }

    #[test]
    fn dimensions_are_read_by_their_id_wherever_they_stand() {
        let mut document: Value = serde_json::from_str(MONTHS).unwrap();
        let dimensions = document.pointer_mut(&format!("{DIMENSIONS}/series"));
        dimensions.unwrap().as_array_mut().unwrap().reverse();
        let body = serde_json::to_vec(&document).unwrap();
        assert_eq!(read(&body, &INFLATION).unwrap().len(), 5);
    }

    #[test]
    fn a_document_of_any_other_series_is_refused() {
        let series = |index: usize| format!("{DIMENSIONS}/series/{index}/values/0/id");
        for (index, (id, _)) in INFLATION.dimensions.iter().enumerate() {
            let body = with(&series(index), json!("X"));
            assert_eq!(refused(&body), Kind::NotTheSeries, "{id}");
        }
        let one = json!({ "observations": {} });
        for (pointer, value) in [
            ("/data/dataSets".to_owned(), json!([])),
            (SERIES.to_owned(), json!({})),
            (
                SERIES.to_owned(),
                json!({ "0:0:0:0:0:0:0:0": one, "0:0:0:0:0:0:0:1": one }),
            ),
            // A key of too few dimensions, and one of a value the dimension lacks.
            (SERIES.to_owned(), json!({ "0:0:0": one })),
            (SERIES.to_owned(), json!({ "0:0:0:0:0:0:0:1": one })),
            (format!("{DIMENSIONS}/observation/0/id"), json!("REF_AREA")),
            (format!("{DIMENSIONS}/observation"), json!([])),
        ] {
            assert_eq!(
                refused(&with(&pointer, value)),
                Kind::NotTheSeries,
                "{pointer}"
            );
        }
    }

    #[test]
    fn a_value_without_a_period_of_its_own_refuses_the_document() {
        let value = json!([6.62, 0]);
        for observations in [
            json!({ "5": value }),
            json!({ "x": value }),
            json!({ "1": value, "01": value }),
        ] {
            let kind = refused(&with(OBSERVATIONS, observations));
            assert_eq!(kind, Kind::PeriodsMisnumbered);
        }
        let twice = format!("{DIMENSIONS}/observation/0/values/2/id");
        let kind = refused(&with(&twice, json!("2026-11")));
        assert_eq!(kind, Kind::PeriodsMisnumbered);
    }

    #[test]
    fn a_value_that_is_no_number_or_a_layout_that_moved_refuses_the_document() {
        let body = with(&format!("{OBSERVATIONS}/1"), json!(["6.62", 0]));
        assert_eq!(refused(&body), Kind::NotAnExactDecimal);
        let body = with(DIMENSIONS, json!([]));
        assert!(matches!(refused(&body), Kind::NotTheDocument { .. }));
    }
}
