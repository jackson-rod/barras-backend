//! What the banks pay for savings and CDTs (BAR-32 spec §3.13; BAR-39 plan R5 to R9): the rows of
//! the dataset `axk9-g2nh` of datos.gov.co, in which the Superintendencia Financiera de Colombia
//! publishes what each entity reports, by the account of each unit. One provider of the template,
//! `bank_rates`.
//!
//! This adapter knows which entity is which bank; which accounts are which terms is a list of the
//! indicators module, and so is whether a rate is one.

use std::collections::HashSet;
use std::fmt;

use async_trait::async_trait;
use barras_indicators::domain::bank_rate::{BankProduct, CDT_TERMS, PublishedRate};
use barras_indicators::domain::errors::IndicatorsError;
use barras_indicators::ports::BankRateSource;
use barras_kernel::Institution;
use rust_decimal::Decimal;
use serde::Deserialize;
use thiserror::Error;
use time::Date;
use url::Url;

use crate::client::json;
use crate::error::{Cause, Kind};
use crate::trm::DAY;
use crate::{
    Attribution, BuildError, ClientSettings, ProviderClient, ProviderError, ProviderMetrics,
    SourceUrl, UserAgent,
};

/// The provider's name, which labels its metrics.
const NAME: &str = "bank_rates";

/// What Barras shows beside the rates: the dataset's publisher and its licence.
pub const ATTRIBUTION: Attribution = Attribution {
    source: "Superintendencia Financiera de Colombia",
    text: "Bank rates by the Superintendencia Financiera de Colombia, on datos.gov.co, CC BY-SA 4.0.",
    link: "https://www.datos.gov.co/d/axk9-g2nh",
};

/// The most rows the provider asks for. Ten days of every bank and account are under 1,400, so an
/// answer that reaches it holds something else, and may lack some rows.
const ROWS: usize = 2_000;

/// The longest answer read: over three times what as many rows weigh, at the 160 bytes of each of
/// those read on 2026-12-23.
const LONGEST_ANSWER: usize = 1024 * 1024;

/// The entity each bank reports as, by its type and its code. Daviplata is a product of Davivienda,
/// and the exchanges and the broker are no entity of the Superintendencia's (R8).
const ENTITIES: [(u16, u16, Institution); 9] = [
    (BANK, 7, Institution::Bancolombia),
    (BANK, 39, Institution::Davivienda),
    (BANK, 1, Institution::BancoDeBogota),
    (BANK, 13, Institution::Bbva),
    (BANK, 42, Institution::ScotiabankColpatria),
    (FINANCING_COMPANY, 128, Institution::Nu),
    (FINANCING_COMPANY, 130, Institution::Nequi),
    (BANK, 65, Institution::LuloBank),
    (FINANCING_COMPANY, 124, Institution::Rappipay),
];

/// The types of the entities.
const BANK: u16 = 1;
const FINANCING_COMPANY: u16 = 4;

/// The unit whose accounts are the terms of the CDTs.
const CDTS: u16 = 1;

/// The unit of the savings, its account of the active savings of natural persons, and the
/// account's label.
const SAVINGS: u16 = 7;
const ACTIVE_SAVINGS: u16 = 10;
const ACTIVE_SAVINGS_LABEL: &str = "SALDO EN DEPOSITOS DE AHORRO ACTIVOS PERSONA NATURAL";

/// A provider that reads the banks' rates from the dataset at its URL.
pub struct BankRatesProvider {
    client: ProviderClient,
    rows: Url,
}

impl BankRatesProvider {
    /// The provider of the dataset at `source`, its whole URL, as
    /// `https://www.datos.gov.co/resource/axk9-g2nh.json`, whose query is the provider's own; its
    /// requests name `user_agent`. It reads at most 1 MiB, or less when `settings` say so.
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
                settings.reading_at_most(LONGEST_ANSWER),
                metrics,
            )?,
            rows: source.url().clone(),
        })
    }

    /// What Barras shows beside the rates.
    pub fn attribution(&self) -> Attribution {
        ATTRIBUTION
    }

    /// Reads the rates of the cuts from `from` on, in the order the source gives them. A row of a
    /// bank or an account Barras does not keep is passed over, and one without its rate is handed
    /// over without one. An answer that reaches the limit,
    /// gives a rate twice, labels an account otherwise, or has a row whose day is not at midnight or
    /// whose rate is not an exact decimal, is `PROVIDER_UNEXPECTED_RESPONSE`.
    pub async fn fetch(&self, from: Date) -> Result<Vec<PublishedRate>, ProviderError> {
        let mut rows = self.rows.clone();
        rows.set_query(None);
        rows.query_pairs_mut()
            .append_pair(
                "$select",
                "tipoentidad,codigoentidad,fechacorte,uca,subcuenta,descripcion,tasa",
            )
            .append_pair("$where", &condition(from))
            .append_pair("$limit", &ROWS.to_string());
        self.client.get(&rows, read).await
    }
}

#[async_trait]
impl BankRateSource for BankRatesProvider {
    fn institutions(&self) -> Vec<Institution> {
        ENTITIES.map(|(_, _, institution)| institution).to_vec()
    }

    async fn rates(&self, from: Date) -> Result<Vec<PublishedRate>, IndicatorsError> {
        let read = self.fetch(from).await;
        read.map_err(|error| IndicatorsError::BankRatesFailed(error.into()))
    }
}

/// Names the source's host alone: a URL's user, path and query can hold a key.
impl fmt::Debug for BankRatesProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BankRatesProvider")
            .field("host", &self.rows.host_str().unwrap_or_default())
            .finish_non_exhaustive()
    }
}

/// The rows asked for: the days, without which the source takes half a minute, the entities and the
/// accounts.
fn condition(from: Date) -> String {
    let banks = codes_of(BANK);
    let companies = codes_of(FINANCING_COMPANY);
    let terms = joined(CDT_TERMS.map(|term| term.account()));
    format!(
        "fechacorte>='{from}T00:00:00.000' \
         and ((tipoentidad={BANK} and codigoentidad in({banks})) \
         or (tipoentidad={FINANCING_COMPANY} and codigoentidad in({companies}))) \
         and ((uca={CDTS} and subcuenta in({terms})) \
         or (uca={SAVINGS} and subcuenta={ACTIVE_SAVINGS}))"
    )
}

fn codes_of(kind: u16) -> String {
    let of_kind = ENTITIES.iter().filter(|(of, ..)| *of == kind);
    joined(of_kind.map(|&(_, code, _)| code))
}

fn joined(numbers: impl IntoIterator<Item = u16>) -> String {
    let texts: Vec<String> = numbers.into_iter().map(|one| one.to_string()).collect();
    texts.join(",")
}

/// A row of the dataset as published, each member a string: the entity's type and code, the day of
/// the cut, the unit, its account and the account's label, and the rate.
#[derive(Deserialize)]
struct PublishedRow {
    tipoentidad: String,
    codigoentidad: String,
    fechacorte: String,
    uca: String,
    subcuenta: String,
    descripcion: String,
    /// Left out by the source where it has none.
    tasa: Option<String>,
}

/// A row with its numbers read, so that one refused is refused where serde_json reads it, which
/// keeps its place in the body.
#[derive(Deserialize)]
#[serde(try_from = "PublishedRow")]
struct Row {
    entity: (u16, u16),
    account: (u16, u16),
    label: String,
    cut_date: Date,
    rate: Option<Decimal>,
}

/// A row that is not one of the dataset. serde_json keeps where it is, never this sentence.
#[derive(Debug, Error)]
#[error("not a row of the banks' rates")]
struct NotARow;

impl TryFrom<PublishedRow> for Row {
    type Error = NotARow;

    fn try_from(row: PublishedRow) -> Result<Self, Self::Error> {
        let number = |text: &str| text.parse::<u16>().map_err(|_| NotARow);
        let rate = row.tasa.as_deref().map(Decimal::from_str_exact);
        Ok(Self {
            entity: (number(&row.tipoentidad)?, number(&row.codigoentidad)?),
            account: (number(&row.uca)?, number(&row.subcuenta)?),
            label: row.descripcion,
            cut_date: Date::parse(&row.fechacorte, DAY).map_err(|_| NotARow)?,
            rate: rate.transpose().map_err(|_| NotARow)?,
        })
    }
}

/// The rates in `body`, of the banks and the accounts Barras keeps.
fn read(body: &[u8]) -> Result<Vec<PublishedRate>, Cause> {
    let rows: Vec<Row> = json(body)?;
    if rows.len() >= ROWS {
        return Err(Cause::new(Kind::RowsAtTheLimit));
    }
    let mut seen = HashSet::new();
    let mut rates = Vec::with_capacity(rows.len());
    for row in rows {
        let (Some(institution), Some((product, label))) =
            (institution_of(row.entity), product_of(row.account))
        else {
            continue;
        };
        // Another label is another account: its rate would be kept under a term it is not of (R6).
        if row.label != label {
            return Err(Cause::new(Kind::AccountRelabelled));
        }
        if !seen.insert((institution, row.account, row.cut_date)) {
            return Err(Cause::new(Kind::RateTwice));
        }
        rates.push(PublishedRate {
            institution,
            product,
            cut_date: row.cut_date,
            rate: row.rate,
        });
    }
    Ok(rates)
}

fn institution_of((kind, code): (u16, u16)) -> Option<Institution> {
    let entity = ENTITIES.iter().find(|of| (of.0, of.1) == (kind, code));
    entity.map(|&(_, _, institution)| institution)
}

/// What an account of a unit holds the rate of, and the label it must have.
fn product_of((unit, account): (u16, u16)) -> Option<(BankProduct, &'static str)> {
    match (unit, account) {
        (CDTS, _) => {
            let term = CDT_TERMS.into_iter().find(|of| of.account() == account)?;
            Some((BankProduct::Cdt(term), term.label()))
        }
        (SAVINGS, ACTIVE_SAVINGS) => Some((BankProduct::Savings, ACTIVE_SAVINGS_LABEL)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use barras_kernel::InstitutionGroup;
    use barras_kernel::fixed_code::FixedCode as _;
    use time::Duration;
    use time::macros::date;

    use super::*;

    /// As many rows of Bancolombia's savings, a day apart, each unlike the others.
    fn rows(count: u16) -> Vec<String> {
        (0..count)
            .map(|days| {
                let day = date!(2026 - 12 - 21) - Duration::days(days.into());
                row(&format!("{day}T00:00:00.000"), "0.05")
            })
            .collect()
    }

    fn row(cut: &str, rate: &str) -> String {
        format!(
            r#"{{"tipoentidad":"1","codigoentidad":"7","fechacorte":"{cut}","uca":"7",
                "subcuenta":"10","descripcion":"{ACTIVE_SAVINGS_LABEL}","tasa":"{rate}"}}"#
        )
    }

    fn read_rows(rows: &[String]) -> Result<Vec<PublishedRate>, Kind> {
        read(format!("[{}]", rows.join(",")).as_bytes()).map_err(|cause| cause.kind())
    }

    #[test]
    fn an_answer_at_the_limit_is_refused_and_one_under_it_is_read() {
        assert_eq!(read_rows(&rows(2_000)), Err(Kind::RowsAtTheLimit));
        assert_eq!(read_rows(&rows(1_999)).unwrap().len(), 1_999);
    }

    #[test]
    fn a_rate_given_twice_refuses_the_document() {
        let mut twice = rows(3);
        twice.push(row("2026-12-20T00:00:00.000", "0.06"));
        assert_eq!(read_rows(&twice), Err(Kind::RateTwice));
    }

    #[test]
    fn a_row_that_is_not_the_datasets_refuses_the_document() {
        let day = "2026-12-21T00:00:00.000";
        for refused in [
            row("2026-12-21T12:00:00.000", "9"),
            row(day, "9,5"),
            row(day, "9").replace(r#""uca":"7""#, r#""uca":"seven""#),
            row(day, "9").replace("fechacorte", "cut"),
        ] {
            let read = read_rows(&[refused]);
            assert!(matches!(read, Err(Kind::NotTheDocument { .. })), "{read:?}");
        }
    }

    #[test]
    fn a_row_without_its_rate_is_handed_over_without_one_and_the_others_read() {
        let day = "2026-12-21T00:00:00.000";
        for valueless in [
            row(day, "9").replace(r#","tasa":"9""#, ""),
            row(day, "9").replace(r#""9""#, "null"),
        ] {
            let rates = read_rows(&[valueless, row("2026-12-20T00:00:00.000", "0.05")]).unwrap();
            let rates: Vec<_> = rates.iter().map(|published| published.rate).collect();
            assert_eq!(rates, [None, Some(Decimal::new(5, 2))]);
        }
    }

    #[test]
    fn every_bank_and_wallet_but_daviplata_reports_as_one_entity_of_its_own() {
        let reports = |institution: &Institution| {
            let group = institution.group();
            let reporting = [InstitutionGroup::Bank, InstitutionGroup::NeobankOrWallet];
            *institution != Institution::Daviplata && reporting.contains(&group)
        };
        let expected: Vec<_> = Institution::ALL.iter().copied().filter(reports).collect();
        assert_eq!(
            ENTITIES.map(|(_, _, institution)| institution)[..],
            expected
        );
        let entities: HashSet<_> = ENTITIES.iter().map(|of| (of.0, of.1)).collect();
        assert_eq!(entities.len(), ENTITIES.len());
    }
}
